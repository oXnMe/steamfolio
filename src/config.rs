use crate::models::AppConfig;
use anyhow::Result;
use std::fs;
use std::path::{Path, PathBuf};

/// Resolve writable application data directory (config, SQLite cache, backups, exported reports).
/// Defaults to `<data_local_dir>/steamfolio`, seamlessly migrating existing `steam-cate` data on first run.
pub fn get_data_dir(base_dir: Option<&Path>) -> PathBuf {
    let dir = match base_dir {
        Some(p) => p.to_path_buf(),
        None => {
            let root = dirs::data_local_dir().unwrap_or_else(|| {
                std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
            });
            let new_dir = root.join("steamfolio");
            let legacy_dir = root.join("steam-cate");
            if !new_dir.exists() && legacy_dir.exists() {
                let _ = fs::create_dir_all(&new_dir);
                for fname in ["config.json", "cache.sqlite3"] {
                    let src = legacy_dir.join(fname);
                    let dst = new_dir.join(fname);
                    if src.exists() && !dst.exists() {
                        let _ = fs::copy(&src, &dst);
                    }
                }
            }
            new_dir
        }
    };
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn load_config(config_path: &Path) -> AppConfig {
    if !config_path.exists() {
        return AppConfig::default();
    }
    match fs::read_to_string(config_path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(config: &AppConfig, config_path: &Path) -> Result<()> {
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(config)?;
    let tmp_path = config_path.with_extension("json.tmp");
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        fs::write(&tmp_path, text)?;
    }
    fs::rename(&tmp_path, config_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(config_path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
