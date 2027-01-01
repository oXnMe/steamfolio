//! Lightweight Streamable HTTP MCP server (`POST /mcp`).
//! Runs in the background alongside the native GPUI desktop window when enabled,
//! sharing live in-memory `SteamCateService` state with the GUI.
//!
//! Security:
//! - Binds strictly to loopback (`127.0.0.1`)
//! - Validates `Host` (loopback-only) and `Origin` (absent or loopback-only) on every request
//!   to block DNS-rebinding and cross-site browser requests while remaining 100% zero-config
//!   for local MCP clients (Cursor / Antigravity / Windsurf / Cline / curl).

use crate::service::SteamCateService;
use anyhow::Result;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

#[derive(Clone)]
struct McpHttpState {
    service: Arc<SteamCateService>,
}

/// Returns `true` if a `Host` header value refers strictly to a loopback address
/// (`127.0.0.1`, `localhost`, or `[::1]`, with optional `:port`).
pub fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    let host_only = if let Some(rest) = h.strip_prefix('[') {
        match rest.split_once(']') {
            Some((ipv6, port_part)) => {
                if !port_part.is_empty()
                    && !port_part
                        .strip_prefix(':')
                        .map(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                        .unwrap_or(false)
                {
                    return false;
                }
                ipv6
            }
            None => return false,
        }
    } else if let Some((name, port)) = h.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            name
        } else {
            h.as_str()
        }
    } else {
        h.as_str()
    };
    matches!(host_only, "127.0.0.1" | "localhost" | "::1")
}

/// Returns `true` if an `Origin` header value is a loopback HTTP origin (`http://127.0.0.1[:port]`,
/// `http://localhost[:port]`, `http://[::1][:port]`, or https equivalents).
pub fn is_loopback_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    else {
        return false;
    };
    if rest.contains('/') || rest.contains('@') || rest.contains('?') || rest.contains('#') {
        return false;
    }
    is_loopback_host(rest)
}

/// Validate `Host` and `Origin` headers to defend against DNS rebinding and cross-origin browser attacks.
fn validate_local_request_headers(headers: &HeaderMap) -> Result<(), &'static str> {
    if let Some(host_val) = headers.get(header::HOST) {
        let host_str = host_val.to_str().map_err(|_| "Invalid Host header")?;
        if !is_loopback_host(host_str) {
            return Err("Forbidden Host header: only loopback (127.0.0.1 / localhost) is allowed");
        }
    }
    if let Some(origin_val) = headers.get(header::ORIGIN) {
        let origin_str = origin_val.to_str().map_err(|_| "Invalid Origin header")?;
        if !is_loopback_origin(origin_str) {
            return Err("Forbidden Origin header: cross-origin requests are blocked");
        }
    }
    Ok(())
}

/// Build an Axum router serving the Streamable HTTP MCP endpoint at `POST /mcp`.
pub fn build_mcp_router(service: Arc<SteamCateService>) -> Router {
    Router::new()
        .route("/mcp", post(api_mcp_http))
        .with_state(McpHttpState { service })
}

async fn api_mcp_http(
    State(st): State<McpHttpState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(reason) = validate_local_request_headers(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "jsonrpc": "2.0",
                "error": { "code": -32003, "message": reason }
            })),
        )
            .into_response();
    }

    if let Some(arr) = body.as_array() {
        let mut responses = Vec::new();
        for item in arr {
            if let Some(resp) = crate::mcp::handle_mcp_jsonrpc(&st.service, item.clone()).await {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return (StatusCode::OK, Json(Value::Array(responses))).into_response();
    }
    match crate::mcp::handle_mcp_jsonrpc(&st.service, body).await {
        Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

struct RunningMcpServer {
    port: u16,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

/// Hot-reloadable lifecycle manager for the local Streamable HTTP MCP server.
/// Allows starting, stopping, and changing ports live at runtime from the Settings UI.
pub struct McpHttpManager {
    service: Arc<SteamCateService>,
    runtime: Arc<tokio::runtime::Runtime>,
    running: Mutex<Option<RunningMcpServer>>,
}

impl McpHttpManager {
    pub fn new(service: Arc<SteamCateService>, runtime: Arc<tokio::runtime::Runtime>) -> Self {
        Self {
            service,
            runtime,
            running: Mutex::new(None),
        }
    }

    /// Returns the currently bound port if the HTTP MCP server is actively listening.
    pub fn running_port(&self) -> Option<u16> {
        self.running
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|r| r.port))
    }

    /// Synchronize the live HTTP MCP listener with the desired `(enabled, port)` config.
    pub fn sync_config(&self, enabled: bool, port: u16) -> Result<Option<u16>> {
        let mut guard = self
            .running
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP 服务状态锁异常"))?;

        // Fast path: already in the desired state
        if enabled && port > 0 {
            if let Some(ref cur) = *guard {
                if cur.port == port && !cur.join_handle.is_finished() {
                    return Ok(Some(port));
                }
            }
        } else if guard.is_none() {
            return Ok(None);
        }

        // Stop any existing server first so the old socket is released cleanly
        if let Some(mut prev) = guard.take() {
            if let Some(tx) = prev.shutdown_tx.take() {
                let _ = tx.send(());
            }
            let jh = prev.join_handle;
            let _ = self.runtime.block_on(async move {
                let _ = tokio::time::timeout(std::time::Duration::from_millis(400), jh).await;
            });
        }

        if !enabled || port == 0 {
            return Ok(None);
        }

        let router = build_mcp_router(Arc::clone(&self.service));
        let (tx, rx) = oneshot::channel::<()>();
        let listener = self
            .runtime
            .block_on(async move { TcpListener::bind(("127.0.0.1", port)).await })
            .map_err(|e| anyhow::anyhow!("无法绑定本机 MCP HTTP 端口 127.0.0.1:{}: {}", port, e))?;

        let join_handle = self.runtime.spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        *guard = Some(RunningMcpServer {
            port,
            shutdown_tx: Some(tx),
            join_handle,
        });
        Ok(Some(port))
    }
}

/// Bind a dedicated fixed-port Streamable HTTP MCP endpoint (`http://127.0.0.1:{port}/mcp`)
/// sharing the live in-memory `SteamCateService` with the GPUI window.
pub async fn spawn_mcp_http_server(service: Arc<SteamCateService>, port: u16) -> Result<String> {
    let router = build_mcp_router(service);
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let url = format!("http://127.0.0.1:{}/mcp", port);
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(url)
}
