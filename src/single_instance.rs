//! Cross-platform kernel-managed Single-Instance Lock + Existing-Window Activation IPC.
//!
//! Uses Rust std `File::try_lock()` (`flock(LOCK_EX | LOCK_NB)` on macOS/Linux and
//! `LockFileEx(LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY)` on Windows) so the
//! OS kernel automatically releases the lock even if the process crashes or is force-killed
//! — zero stale lock files ever.
//!
//! A separate unlocked `.ipc` file holds the ephemeral loopback wake port + random nonce so
//! a second launch can signal the already-running GUI instance to focus/restore its window
//! without hitting Windows `ERROR_LOCK_VIOLATION` on the locked file.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LOCK_FILENAME: &str = "steamfolio.gui.lock";
const IPC_FILENAME: &str = "steamfolio.gui.ipc";

pub enum SingleInstanceAcquire {
    /// This process owns the exclusive GUI instance lock.
    Acquired(SingleInstanceGuard),
    /// Another GUI instance is already running (and was signaled to come to foreground).
    AlreadyRunning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalIpcEvent {
    /// Another GUI launch requested that the existing window be brought to foreground.
    ActivateWindow,
    /// A headless Stdio MCP process mutated on-disk state and requested a silent GUI reload.
    McpDiskSync(String),
}

/// Held for the entire lifetime of the GUI process; releasing it unlocks the OS kernel lock
/// and stops the local loopback wake-up listener.
pub struct SingleInstanceGuard {
    _lock_file: File,
    ipc_path: PathBuf,
    stop: Arc<AtomicBool>,
    listener_addr: Option<SocketAddr>,
    ipc_rx: Option<mpsc::Receiver<LocalIpcEvent>>,
}

impl SingleInstanceGuard {
    /// Take the local IPC receiver for window activation & Stdio MCP auto-sync notifications.
    pub fn take_ipc_receiver(&mut self) -> Option<mpsc::Receiver<LocalIpcEvent>> {
        self.ipc_rx.take()
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Unblock the accept() call cleanly if the listener is still waiting
        if let Some(addr) = self.listener_addr {
            let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(80));
        }
        let _ = fs::remove_file(&self.ipc_path);
        // `_lock_file` is closed automatically here, releasing the kernel lock.
    }
}

/// Acquire the exclusive GUI single-instance lock inside `data_dir`.
///
/// If another GUI instance already holds the lock, sends an authenticated wake-up signal
/// over localhost so the existing window pops to the foreground, then returns `AlreadyRunning`.
pub fn acquire_gui_single_instance(data_dir: &Path) -> std::io::Result<SingleInstanceAcquire> {
    fs::create_dir_all(data_dir)?;
    let lock_path = data_dir.join(LOCK_FILENAME);
    let ipc_path = data_dir.join(IPC_FILENAME);

    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)?;

    match lock_file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            notify_existing_instance(&ipc_path);
            return Ok(SingleInstanceAcquire::AlreadyRunning);
        }
        Err(TryLockError::Error(e)) => return Err(e),
    }

    // Generate a lightweight per-process nonce so unrelated local probes cannot trigger focus
    let now_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let nonce = format!("{:x}-{:x}", std::process::id(), now_nanos);

    let stop = Arc::new(AtomicBool::new(false));
    let (ipc_tx, ipc_rx) = mpsc::channel::<LocalIpcEvent>();

    // Best-effort loopback IPC listener (even if loopback bind fails in a strict sandbox,
    // the kernel lock on `lock_file` still enforces strict single-instance isolation!)
    let listener_addr = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => {
            let addr = listener.local_addr().ok();
            if let Some(a) = addr {
                let _ = fs::write(&ipc_path, format!("{}\n{}\n", a.port(), nonce));
                let stop_bg = Arc::clone(&stop);
                let expected_activate = format!("ACTIVATE {}", nonce);
                let expected_sync_prefix = format!("MCP_SYNC {} ", nonce);
                let _ = std::thread::Builder::new()
                    .name("steamfolio-single-instance".into())
                    .spawn(move || {
                        for stream in listener.incoming().flatten() {
                            if stop_bg.load(Ordering::SeqCst) {
                                break;
                            }
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                            let mut reader = BufReader::new(stream);
                            let mut line = String::new();
                            if reader.read_line(&mut line).is_ok() {
                                let trimmed = line.trim();
                                if trimmed == expected_activate {
                                    let _ = ipc_tx.send(LocalIpcEvent::ActivateWindow);
                                } else if let Some(tool) = trimmed.strip_prefix(&expected_sync_prefix)
                                {
                                    let tool_name = tool.trim();
                                    let _ = ipc_tx.send(LocalIpcEvent::McpDiskSync(
                                        if tool_name.is_empty() {
                                            "mcp_stdio".to_string()
                                        } else {
                                            tool_name.to_string()
                                        },
                                    ));
                                }
                            }
                        }
                    });
            }
            addr
        }
        Err(_) => None,
    };

    Ok(SingleInstanceAcquire::Acquired(SingleInstanceGuard {
        _lock_file: lock_file,
        ipc_path,
        stop,
        listener_addr,
        ipc_rx: Some(ipc_rx),
    }))
}

fn read_ipc_endpoint(ipc_path: &Path) -> Option<(SocketAddr, String)> {
    let content = fs::read_to_string(ipc_path).ok()?;
    let mut lines = content.lines();
    let port = lines.next()?.trim().parse::<u16>().ok()?;
    let nonce = lines.next()?.trim();
    if nonce.is_empty() {
        return None;
    }
    Some((SocketAddr::from(([127, 0, 0, 1], port)), nonce.to_string()))
}

fn send_ipc_line(ipc_path: &Path, build_line: impl FnOnce(&str) -> String) {
    let Some((addr, nonce)) = read_ipc_endpoint(ipc_path) else {
        return;
    };
    if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let _ = writeln!(stream, "{}", build_line(&nonce));
        let _ = stream.flush();
    }
}

fn notify_existing_instance(ipc_path: &Path) {
    send_ipc_line(ipc_path, |nonce| format!("ACTIVATE {}", nonce));
}

/// Notify an already-running GUI instance (if any) that a headless Stdio MCP process has
/// updated `config.json` / `cache.sqlite3` on disk so it silently reloads and refreshes.
/// Safe no-op (< 1ms) if no GUI window is open.
pub fn notify_running_gui_mcp_sync(data_dir: &Path, tool_name: &str) {
    let ipc_path = data_dir.join(IPC_FILENAME);
    let safe_tool: String = tool_name
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .take(64)
        .collect();
    send_ipc_line(&ipc_path, |nonce| {
        format!("MCP_SYNC {} {}", nonce, safe_tool)
    });
}
