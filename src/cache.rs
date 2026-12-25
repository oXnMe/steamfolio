use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct MetadataCache {
    conn: Mutex<Connection>,
    #[allow(dead_code)]
    db_path: PathBuf,
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl MetadataCache {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS metadata_cache (
                source TEXT NOT NULL,
                app_id INTEGER NOT NULL,
                payload TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (source, app_id)
            );
            CREATE TABLE IF NOT EXISTS kv_store (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            ",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
            db_path: db_path.to_path_buf(),
        })
    }

    pub fn set(&self, source: &str, app_id: u64, payload: &Value) -> Result<()> {
        let raw = serde_json::to_string(payload)?;
        let ts = now_ts();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO metadata_cache (source, app_id, payload, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(source, app_id) DO UPDATE SET
                 payload = excluded.payload,
                 updated_at = excluded.updated_at",
            params![source, app_id as i64, raw, ts],
        )?;
        Ok(())
    }

    pub fn set_many(&self, source: &str, entries: &[(u64, Value)]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let ts = now_ts();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO metadata_cache (source, app_id, payload, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(source, app_id) DO UPDATE SET
                     payload = excluded.payload,
                     updated_at = excluded.updated_at",
            )?;
            for (aid, payload) in entries {
                if let Ok(raw) = serde_json::to_string(payload) {
                    let _ = stmt.execute(params![source, *aid as i64, raw, ts]);
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_many(
        &self,
        source: &str,
        app_ids: &[u64],
        max_age_seconds: Option<i64>,
    ) -> HashMap<u64, Value> {
        let mut out = HashMap::new();
        if app_ids.is_empty() {
            return out;
        }
        let now = now_ts();
        let conn = self.conn.lock().unwrap();

        for chunk in app_ids.chunks(500) {
            let placeholders: Vec<&str> = chunk.iter().map(|_| "?").collect();
            let sql = format!(
                "SELECT app_id, payload, updated_at FROM metadata_cache WHERE source = ?1 AND app_id IN ({})",
                placeholders.join(",")
            );
            let mut stmt = match conn.prepare(&sql) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut dyn_params: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() + 1);
            dyn_params.push(rusqlite::types::Value::Text(source.to_string()));
            for &aid in chunk {
                dyn_params.push(rusqlite::types::Value::Integer(aid as i64));
            }
            let rows = stmt.query_map(rusqlite::params_from_iter(dyn_params.iter()), |row| {
                let aid: i64 = row.get(0)?;
                let payload: String = row.get(1)?;
                let updated_at: i64 = row.get(2)?;
                Ok((aid as u64, payload, updated_at))
            });
            if let Ok(iter) = rows {
                for item in iter.flatten() {
                    let (aid, payload, updated_at) = item;
                    if let Some(max_age) = max_age_seconds {
                        if now - updated_at > max_age {
                            continue;
                        }
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(&payload) {
                        out.insert(aid, val);
                    }
                }
            }
        }
        out
    }

    pub fn get_kv_raw(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT value FROM kv_store WHERE key = ?1")
            .ok()?;
        stmt.query_row(params![key], |row| row.get(0)).ok()
    }

    pub fn set_kv_raw(&self, key: &str, raw: &str) -> Result<()> {
        let ts = now_ts();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO kv_store (key, value, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 value = excluded.value,
                 updated_at = excluded.updated_at",
            params![key, raw, ts],
        )?;
        Ok(())
    }

    pub fn get_kv(&self, key: &str) -> Option<Value> {
        let raw = self.get_kv_raw(key)?;
        serde_json::from_str(&raw).ok()
    }

    pub fn set_kv(&self, key: &str, value: &Value) -> Result<()> {
        let raw = serde_json::to_string(value)?;
        self.set_kv_raw(key, &raw)
    }

    pub fn stats(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        let conn = self.conn.lock().unwrap();
        if let Ok(mut stmt) = conn
            .prepare("SELECT source, COUNT(*) FROM metadata_cache GROUP BY source")
        {
            if let Ok(rows) = stmt.query_map([], |row| {
                let src: String = row.get(0)?;
                let cnt: i64 = row.get(1)?;
                Ok((src, cnt as usize))
            }) {
                for item in rows.flatten() {
                    map.insert(item.0, item.1);
                }
            }
        }
        map
    }

    pub fn clear_source(&self, source: Option<&str>) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        let deleted = match source {
            Some(s) => conn.execute("DELETE FROM metadata_cache WHERE source = ?1", params![s])?,
            None => conn.execute("DELETE FROM metadata_cache", [])?,
        };
        Ok(deleted)
    }
}
