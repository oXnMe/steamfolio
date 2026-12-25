//! Safe Steam cloudstorage collection writer with dry-run diff, atomic writes, automatic backups, and rollback.

use crate::categorizer::{make_collection_id, steam_collection_cmp, MANAGED_ID_PREFIX};
use crate::local_reader::{is_steam_running, parse_cloud_collections};
use crate::models::{CollectionDiffItem, CollectionPlan, GameRecord};
use anyhow::{anyhow, Result};
use chrono::Local;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct SteamCollectionWriter {
    pub cloud_path: PathBuf,
    pub backup_dir: PathBuf,
    pub account_id: u64,
}

impl SteamCollectionWriter {
    pub fn new(userdata_dir: &Path, backup_root: &Path, account_id: u64) -> Self {
        Self {
            cloud_path: userdata_dir
                .join("config")
                .join("cloudstorage")
                .join("cloud-storage-namespace-1.json"),
            backup_dir: backup_root.join(account_id.to_string()),
            account_id,
        }
    }

    pub fn preview_diff(&self, plans: &[CollectionPlan], replace_manual: bool) -> Result<Value> {
        let (existing, _hidden, _raw) = parse_cloud_collections(&self.cloud_path)?;
        let plan_by_id: HashMap<&str, &CollectionPlan> = plans
            .iter()
            .map(|p| (p.collection_id.as_str(), p))
            .collect();

        let mut items: Vec<CollectionDiffItem> = Vec::new();

        for (cid, col) in &existing {
            let is_managed = cid.starts_with(MANAGED_ID_PREFIX);
            let old_set: HashSet<u64> = col.added.iter().copied().collect();

            if let Some(plan) = plan_by_id.get(cid.as_str()) {
                let new_set: HashSet<u64> = plan.app_ids.iter().copied().collect();
                let mut added: Vec<u64> = new_set.difference(&old_set).copied().collect();
                let mut removed: Vec<u64> = old_set.difference(&new_set).copied().collect();
                added.sort_unstable();
                removed.sort_unstable();
                let name_changed = col.name != plan.name;
                let action = if !added.is_empty() || !removed.is_empty() || name_changed {
                    "update"
                } else {
                    "unchanged"
                };
                items.push(CollectionDiffItem {
                    collection_id: cid.clone(),
                    name: plan.name.clone(),
                    action: action.to_string(),
                    old_count: old_set.len(),
                    new_count: new_set.len(),
                    added_app_ids: added,
                    removed_app_ids: removed,
                    is_managed,
                });
            } else if is_managed || replace_manual {
                let mut removed: Vec<u64> = old_set.iter().copied().collect();
                removed.sort_unstable();
                items.push(CollectionDiffItem {
                    collection_id: cid.clone(),
                    name: col.name.clone(),
                    action: "delete".to_string(),
                    old_count: old_set.len(),
                    new_count: 0,
                    added_app_ids: Vec::new(),
                    removed_app_ids: removed,
                    is_managed,
                });
            } else {
                items.push(CollectionDiffItem {
                    collection_id: cid.clone(),
                    name: col.name.clone(),
                    action: "preserve_manual".to_string(),
                    old_count: old_set.len(),
                    new_count: old_set.len(),
                    added_app_ids: Vec::new(),
                    removed_app_ids: Vec::new(),
                    is_managed: false,
                });
            }
        }

        for plan in plans {
            if !existing.contains_key(&plan.collection_id) {
                let mut added = plan.app_ids.clone();
                added.sort_unstable();
                added.dedup();
                items.push(CollectionDiffItem {
                    collection_id: plan.collection_id.clone(),
                    name: plan.name.clone(),
                    action: "create".to_string(),
                    old_count: 0,
                    new_count: added.len(),
                    added_app_ids: added,
                    removed_app_ids: Vec::new(),
                    is_managed: true,
                });
            }
        }

        items.sort_by(|a, b| a.action.cmp(&b.action).then_with(|| steam_collection_cmp(&a.name, &b.name)));

        let count_action = |act: &str| items.iter().filter(|d| d.action == act).count();
        let summary = json!({
            "create": count_action("create"),
            "update": count_action("update"),
            "delete": count_action("delete"),
            "unchanged": count_action("unchanged"),
            "preserve_manual": count_action("preserve_manual"),
        });

        let plan_hash = compute_plan_hash(&self.cloud_path, replace_manual, &items);

        Ok(json!({
            "cloud_path": self.cloud_path.to_string_lossy(),
            "cloud_exists": self.cloud_path.exists(),
            "steam_running": is_steam_running(),
            "plan_hash": plan_hash,
            "summary": summary,
            "items": items,
        }))
    }

    pub fn apply(
        &self,
        plans: &[CollectionPlan],
        replace_manual: bool,
        force: bool,
        action_label: &str,
    ) -> Result<Value> {
        self.apply_with_hash(plans, replace_manual, force, None, action_label)
    }

    pub fn apply_with_hash(
        &self,
        plans: &[CollectionPlan],
        replace_manual: bool,
        force: bool,
        expected_plan_hash: Option<&str>,
        action_label: &str,
    ) -> Result<Value> {
        if is_steam_running() && !force {
            return Err(anyhow!(
                "检测到 Steam 客户端正在运行！为防止 Steam 退出时覆盖刚写入的分类，请先完全退出 Steam（或勾选强制写入 / --force）。"
            ));
        }

        let diff = self.preview_diff(plans, replace_manual)?;
        if let Some(expected) = expected_plan_hash {
            let trimmed = expected.trim();
            if !trimmed.is_empty() {
                let actual = diff.get("plan_hash").and_then(|v| v.as_str()).unwrap_or("");
                if actual != trimmed {
                    return Err(anyhow!(
                        "计划摘要 (plan_hash) 不匹配（期望 {}，当前 {}），分类或 Steam 本地文件已发生变化，请重新调用 preview_steam_diff 确认后再写入。",
                        trimmed,
                        actual
                    ));
                }
            }
        }
        let backup_info = self.create_backup(action_label, &diff["summary"])?;

        let mut raw_entries: Vec<Value> = if self.cloud_path.exists() {
            let text = fs::read_to_string(&self.cloud_path)?;
            serde_json::from_str(&text).unwrap_or_default()
        } else {
            if let Some(parent) = self.cloud_path.parent() {
                fs::create_dir_all(parent)?;
            }
            Vec::new()
        };

        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let plan_by_key: HashMap<String, &CollectionPlan> = plans
            .iter()
            .map(|p| (format!("user-collections.{}", p.collection_id), p))
            .collect();

        let mut index_by_key: HashMap<String, usize> = HashMap::new();
        for (idx, item) in raw_entries.iter().enumerate() {
            if let Some(key) = item.as_array().and_then(|a| a.first()).and_then(|v| v.as_str()) {
                index_by_key.insert(key.to_string(), idx);
            }
        }

        // 1. Soft-delete obsolete managed collections (or manual if replace_manual)
        for item in raw_entries.iter_mut() {
            let Some(arr) = item.as_array_mut() else {
                continue;
            };
            if arr.len() < 2 {
                continue;
            }
            let Some(key) = arr[0].as_str().map(|s| s.to_string()) else {
                continue;
            };
            if !key.starts_with("user-collections.") || key == "user-collections.hidden" {
                continue;
            }
            let cid = key.trim_start_matches("user-collections.");
            let is_managed = cid.starts_with(MANAGED_ID_PREFIX);
            if !plan_by_key.contains_key(&key) && (is_managed || replace_manual) {
                // Never soft-delete an existing Steam dynamic collection (`filterSpec`)
                if entry_is_dynamic_collection(&arr[1]) {
                    continue;
                }
                let already_deleted = arr[1]
                    .get("is_deleted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !already_deleted {
                    let old_ver = parse_version_num(&arr[1]);
                    let old_ts = arr[1].get("timestamp").and_then(|v| v.as_i64()).unwrap_or(0);
                    let method = arr[1]
                        .get("conflictResolutionMethod")
                        .and_then(|v| v.as_str())
                        .unwrap_or("custom")
                        .to_string();
                    let str_method = arr[1]
                        .get("strMethodId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("union-collections")
                        .to_string();

                    arr[1] = json!({
                        "key": key,
                        "timestamp": now_ts.max(old_ts + 1),
                        "version": (old_ver + 1).to_string(),
                        "is_deleted": true,
                        "conflictResolutionMethod": method,
                        "strMethodId": str_method,
                    });
                }
            }
        }

        // 2. Upsert planned collections
        for (key, plan) in plan_by_key {
            let mut ids = plan.app_ids.clone();
            ids.sort_unstable();
            ids.dedup();
            let val_payload = serde_json::to_string(&json!({
                "id": plan.collection_id,
                "name": plan.name,
                "added": ids,
                "removed": [],
            }))?;

            if let Some(&idx) = index_by_key.get(&key) {
                let old_entry = &raw_entries[idx][1];
                // Safety guard: never overwrite an existing Steam dynamic collection (`filterSpec`)
                if entry_is_dynamic_collection(old_entry) {
                    return Err(anyhow!(
                        "托管 ID {} 与 Steam 动态收藏夹 (filterSpec) 冲突，已中止写入以保护原收藏夹。",
                        key
                    ));
                }
                let old_ver = parse_version_num(old_entry);
                let old_ts = old_entry
                    .get("timestamp")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                raw_entries[idx] = json!([
                    key,
                    {
                        "key": key,
                        "timestamp": now_ts.max(old_ts + 1),
                        "value": val_payload,
                        "version": (old_ver + 1).to_string(),
                        "conflictResolutionMethod": "custom",
                        "strMethodId": "union-collections",
                    }
                ]);
            } else {
                raw_entries.push(json!([
                    key,
                    {
                        "key": key,
                        "timestamp": now_ts,
                        "value": val_payload,
                        "version": "1",
                        "conflictResolutionMethod": "custom",
                        "strMethodId": "union-collections",
                    }
                ]));
            }
        }

        // Pre-write structural integrity & duplicate-key assertion so Steam never drops the namespace
        validate_cloud_entries(&raw_entries)?;
        atomic_write_json(&self.cloud_path, &Value::Array(raw_entries))?;

        Ok(json!({
            "success": true,
            "cloud_path": self.cloud_path.to_string_lossy(),
            "plan_hash": diff["plan_hash"],
            "backup": backup_info,
            "summary": diff["summary"],
        }))
    }

    pub fn clear_managed(&self, force: bool) -> Result<Value> {
        self.apply(&[], false, force, "clear_managed")
    }

    pub fn list_backups(&self) -> Vec<Value> {
        if !self.backup_dir.exists() {
            return Vec::new();
        }
        let mut dirs_vec: Vec<PathBuf> = fs::read_dir(&self.backup_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        dirs_vec.sort();
        dirs_vec.reverse();

        dirs_vec
            .into_iter()
            .map(|dir| {
                let bid = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let meta_path = dir.join("meta.json");
                let has_cloud = dir.join("cloud-storage-namespace-1.json").exists();
                let mut obj = json!({
                    "backup_id": bid,
                    "path": dir.to_string_lossy(),
                    "has_cloud_file": has_cloud,
                });
                if let Ok(raw) = fs::read_to_string(&meta_path) {
                    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                        if let Some(target) = obj.as_object_mut() {
                            for (k, v) in map {
                                if k == "created_at" {
                                    if let Some(s) = v.as_str() {
                                        target.insert(k, Value::String(format_backup_timestamp(s)));
                                        continue;
                                    }
                                }
                                target.insert(k, v);
                            }
                        }
                    }
                }
                obj
            })
            .collect()
    }

    pub fn delete_backup(&self, backup_id: &str) -> Result<Value> {
        let trimmed = backup_id.trim();
        if trimmed.is_empty()
            || trimmed == "."
            || trimmed == ".."
            || trimmed.contains('/')
            || trimmed.contains('\\')
        {
            return Err(anyhow!("非法的备份 ID: {}", backup_id));
        }
        let target = self.backup_dir.join(trimmed);
        if !target.exists() || !target.is_dir() {
            return Err(anyhow!("备份目录不存在: {}", target.display()));
        }
        fs::remove_dir_all(&target)?;
        Ok(json!({
            "success": true,
            "deleted_backup_id": trimmed,
        }))
    }

    pub fn rollback(&self, backup_id: &str, force: bool) -> Result<Value> {
        if is_steam_running() && !force {
            return Err(anyhow!(
                "检测到 Steam 客户端正在运行！请先退出 Steam 再执行回滚（或开启强制模式）。"
            ));
        }
        let bak_file = self
            .backup_dir
            .join(backup_id)
            .join("cloud-storage-namespace-1.json");
        if !bak_file.exists() {
            return Err(anyhow!("备份文件不存在: {}", bak_file.display()));
        }

        let _ = self.create_backup("pre_rollback", &json!({ "restoring_from": backup_id }));

        if let Some(parent) = self.cloud_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self.cloud_path.with_extension("json.tmp");
        fs::copy(&bak_file, &tmp)?;
        fs::rename(&tmp, &self.cloud_path)?;

        Ok(json!({
            "success": true,
            "restored_backup_id": backup_id,
            "cloud_path": self.cloud_path.to_string_lossy(),
        }))
    }

    fn create_backup(&self, action_label: &str, summary: &Value) -> Result<Value> {
        let stamp = Local::now().format("%Y%m%d_%H%M%S_%3f").to_string();
        let target = self.backup_dir.join(&stamp);
        fs::create_dir_all(&target)?;

        let mut copied = false;
        if self.cloud_path.exists() {
            fs::copy(&self.cloud_path, target.join("cloud-storage-namespace-1.json"))?;
            copied = true;
        }
        let meta = json!({
            "backup_id": stamp,
            "created_at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            "account_id": self.account_id,
            "action": action_label,
            "summary": summary,
            "has_cloud_file": copied,
        });
        fs::write(target.join("meta.json"), serde_json::to_string_pretty(&meta)?)?;
        Ok(meta)
    }
}

/// Normalize ISO/RFC3339 backup timestamps (e.g. `2026-12-24T15:30:12+08:00`) into clean
/// `YYYY-MM-DD HH:MM:SS` without the literal `"T"` separator.
pub fn format_backup_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let replaced = trimmed.replace('T', " ");
    // Strip trailing fractional seconds or timezone suffix if present after HH:MM:SS
    if replaced.len() >= 19 && replaced.as_bytes()[10] == b' ' {
        replaced[..19].to_string()
    } else {
        replaced
    }
}

fn parse_version_num(entry: &Value) -> i64 {
    entry
        .get("version")
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
        })
        .unwrap_or(1)
}

fn compute_plan_hash(cloud_path: &Path, replace_manual: bool, items: &[CollectionDiffItem]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(cloud_path.to_string_lossy().as_bytes());
    hasher.update(if replace_manual { b":1:" } else { b":0:" });
    if let Ok(serialized) = serde_json::to_vec(items) {
        hasher.update(&serialized);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

fn entry_is_dynamic_collection(entry: &Value) -> bool {
    if entry.get("is_deleted").and_then(|v| v.as_bool()).unwrap_or(false) {
        return false;
    }
    let Some(val_str) = entry.get("value").and_then(|v| v.as_str()) else {
        return false;
    };
    serde_json::from_str::<Value>(val_str)
        .ok()
        .and_then(|v| v.get("filterSpec").cloned())
        .is_some()
}

fn validate_cloud_entries(entries: &[Value]) -> Result<()> {
    let mut seen_keys: HashSet<&str> = HashSet::with_capacity(entries.len());
    for (idx, item) in entries.iter().enumerate() {
        let arr = item
            .as_array()
            .ok_or_else(|| anyhow!("云存储条目 #{} 不是合法数组结构", idx))?;
        if arr.len() < 2 {
            return Err(anyhow!("云存储条目 #{} 缺少 key/value", idx));
        }
        let key = arr[0]
            .as_str()
            .ok_or_else(|| anyhow!("云存储条目 #{} 的 key 非字符串", idx))?;
        if !seen_keys.insert(key) {
            return Err(anyhow!(
                "检测到重复的云存储 key「{}」，已中止写入以防止 Steam 丢弃命名空间",
                key
            ));
        }
    }
    Ok(())
}

fn atomic_write_json(path: &Path, val: &Value) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_string(val)?;
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Sanitize inline text for Markdown/JSON exports so unusual Unicode line terminators
/// (`U+2028` Line Separator / `U+2029` Paragraph Separator) or stray newlines never break
/// formatting or trigger editor warnings in VSCode.
fn sanitize_inline_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{2028}' | '\u{2029}' | '\r' | '\n' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Escape Unicode Line/Paragraph Separators (`U+2028` / `U+2029`) in serialized JSON strings
/// as standard `\u2028` / `\u2029` escape sequences so VSCode never flags unusual line terminators.
fn escape_unusual_json_terminators(raw: String) -> String {
    if !raw.contains('\u{2028}') && !raw.contains('\u{2029}') {
        return raw;
    }
    raw.replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedCollection {
    pub collection_id: String,
    pub name: String,
    pub dimension: String,
    pub app_ids: Vec<u64>,
}

pub fn export_report_markdown(
    games: &BTreeMap<u64, GameRecord>,
    plans: &[CollectionPlan],
    output_path: &Path,
) -> Result<PathBuf> {
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut lines = vec![
        "# SteamFolio 分类方案导出".to_string(),
        String::new(),
        format!("- 生成时间: {}", Local::now().format("%Y-%m-%d %H:%M:%S")),
        format!("- 游戏/项目总数: **{}**", games.len()),
        format!("- 生成分类总数: **{}**", plans.len()),
        String::new(),
        "## 分类总览".to_string(),
        String::new(),
        "| 分类名称 | 维度 | 数量 |".to_string(),
        "| --- | --- | ---: |".to_string(),
    ];

    for p in plans {
        let safe_name = sanitize_inline_text(&p.name).replace('|', "\\|");
        lines.push(format!(
            "| {} | `{}` | {} |",
            safe_name,
            sanitize_inline_text(&p.dimension),
            p.app_ids.len()
        ));
    }
    lines.push(String::new());
    lines.push("## 各分类详情".to_string());
    lines.push(String::new());

    for p in plans {
        let safe_col = sanitize_inline_text(&p.name);
        lines.push(format!("### {} ({})", safe_col, p.app_ids.len()));
        lines.push(String::new());
        let mut items: Vec<&GameRecord> = p
            .app_ids
            .iter()
            .filter_map(|aid| games.get(aid))
            .collect();
        items.sort_by(|a, b| {
            b.playtime_minutes
                .cmp(&a.playtime_minutes)
                .then_with(|| {
                    a.display_name()
                        .to_lowercase()
                        .cmp(&b.display_name().to_lowercase())
                })
        });
        for g in items {
            let hrs = if g.playtime_minutes > 0 {
                format!("{:.1}h", g.playtime_minutes as f64 / 60.0)
            } else {
                "0h".to_string()
            };
            let safe_title = sanitize_inline_text(&g.display_name());
            let extra = g
                .category_reasons
                .get(&p.name)
                .map(|r| format!(" — *{}*", sanitize_inline_text(r)))
                .unwrap_or_default();
            lines.push(format!("- `{}` **{}** ({}){}", g.app_id, safe_title, hrs, extra));
        }
        lines.push(String::new());
    }

    fs::write(output_path, lines.join("\n"))?;
    Ok(output_path.to_path_buf())
}

/// Export a compact, human-readable, shareable JSON classification file (`steamfolio-collections-v1`).
/// Uses single-line `app_ids` arrays and a deduplicated `game_names` lookup map (~45x smaller than
/// dumping full `GameRecord` metadata) and escapes `U+2028`/`U+2029` so VSCode opens it instantaneously
/// with full highlighting and zero warnings.
pub fn export_report_json(
    games: &BTreeMap<u64, GameRecord>,
    plans: &[CollectionPlan],
    output_path: &Path,
) -> Result<PathBuf> {
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    // Collect deduplicated display names only for AppIDs referenced in exported collections
    let mut referenced_ids: BTreeMap<u64, String> = BTreeMap::new();
    for p in plans {
        for &aid in &p.app_ids {
            referenced_ids.entry(aid).or_insert_with(|| {
                games
                    .get(&aid)
                    .map(|g| sanitize_inline_text(&g.display_name()))
                    .unwrap_or_else(|| format!("App {}", aid))
            });
        }
    }

    // Format compact yet cleanly indented JSON so `app_ids` stays on 1 line per collection
    let mut out = String::with_capacity(64 * 1024);
    let generated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    out.push_str("{\n");
    out.push_str("  \"schema\": \"steamfolio-collections-v1\",\n");
    out.push_str(&format!(
        "  \"generated_at\": {},\n",
        serde_json::to_string(&generated_at)?
    ));
    out.push_str(&format!("  \"total_games\": {},\n", games.len()));
    out.push_str(&format!("  \"total_collections\": {},\n", plans.len()));
    out.push_str("  \"collections\": [\n");
    for (idx, p) in plans.iter().enumerate() {
        let mut ids = p.app_ids.clone();
        ids.sort_unstable();
        ids.dedup();
        let ids_str: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        out.push_str("    {\n");
        out.push_str(&format!(
            "      \"collection_id\": {},\n",
            serde_json::to_string(&p.collection_id)?
        ));
        out.push_str(&format!(
            "      \"name\": {},\n",
            serde_json::to_string(&sanitize_inline_text(&p.name))?
        ));
        out.push_str(&format!(
            "      \"dimension\": {},\n",
            serde_json::to_string(&sanitize_inline_text(&p.dimension))?
        ));
        out.push_str(&format!("      \"count\": {},\n", ids.len()));
        out.push_str(&format!("      \"app_ids\": [{}]\n", ids_str.join(", ")));
        if idx + 1 < plans.len() {
            out.push_str("    },\n");
        } else {
            out.push_str("    }\n");
        }
    }
    out.push_str("  ],\n");
    out.push_str("  \"game_names\": {\n");
    let total_names = referenced_ids.len();
    for (idx, (aid, name)) in referenced_ids.iter().enumerate() {
        let comma = if idx + 1 < total_names { "," } else { "" };
        out.push_str(&format!(
            "    \"{}\": {}{}\n",
            aid,
            serde_json::to_string(name)?,
            comma
        ));
    }
    out.push_str("  }\n");
    out.push_str("}\n");

    let safe = escape_unusual_json_terminators(out);
    fs::write(output_path, safe)?;
    Ok(output_path.to_path_buf())
}

/// Parse a shareable SteamFolio classification export (`.json` or `.md`) into collections + AppIDs.
pub fn parse_imported_collections(path: &Path) -> Result<(String, Vec<ImportedCollection>)> {
    let raw = fs::read_to_string(path)
        .map_err(|e| anyhow!("无法读取导入文件 {}: {}", path.display(), e))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("导入文件为空"));
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let treat_as_json = ext == "json" || trimmed.starts_with('{') || trimmed.starts_with('[');

    if treat_as_json {
        let cols = parse_imported_json(trimmed)?;
        Ok(("json".to_string(), cols))
    } else {
        let cols = parse_imported_markdown(trimmed)?;
        Ok(("markdown".to_string(), cols))
    }
}

fn normalize_imported_collection_id(raw_id: Option<&str>, dimension: &str, name: &str) -> String {
    if let Some(id) = raw_id {
        let t = id.trim();
        if t.starts_with(MANAGED_ID_PREFIX) && t.len() > MANAGED_ID_PREFIX.len() {
            return t.to_string();
        }
    }
    let dim = if dimension.trim().is_empty() {
        "imported"
    } else {
        dimension.trim()
    };
    make_collection_id(dim, name)
}

fn parse_imported_json(raw: &str) -> Result<Vec<ImportedCollection>> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| anyhow!("JSON 格式解析失败: {}", e))?;
    let arr = val
        .get("collections")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .ok_or_else(|| anyhow!("JSON 文件缺少 `collections` 数组"))?;

    let mut out = Vec::new();
    for item in arr {
        let Some(name_raw) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = sanitize_inline_text(name_raw);
        if name.is_empty() {
            continue;
        }
        let dimension = item
            .get("dimension")
            .and_then(|v| v.as_str())
            .map(sanitize_inline_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "imported".to_string());
        let cid = normalize_imported_collection_id(
            item.get("collection_id").and_then(|v| v.as_str()),
            &dimension,
            &name,
        );

        let mut app_ids = Vec::new();
        if let Some(ids) = item.get("app_ids").and_then(|v| v.as_array()) {
            for v in ids {
                if let Some(n) = v.as_u64() {
                    app_ids.push(n);
                } else if let Some(s) = v.as_str().and_then(|s| s.trim().parse::<u64>().ok()) {
                    app_ids.push(s);
                }
            }
        }
        if app_ids.is_empty() {
            if let Some(games) = item.get("games").and_then(|v| v.as_array()) {
                for g in games {
                    if let Some(n) = g.get("app_id").and_then(|v| v.as_u64()) {
                        app_ids.push(n);
                    }
                }
            }
        }
        app_ids.sort_unstable();
        app_ids.dedup();
        out.push(ImportedCollection {
            collection_id: cid,
            name,
            dimension,
            app_ids,
        });
    }

    if out.is_empty() {
        return Err(anyhow!("JSON 文件中未解析到任何有效分类"));
    }
    Ok(out)
}

/// Strip ONLY a trailing ` (<digits>)` count suffix from a Markdown `###` heading while preserving
/// parentheses that are part of the collection name itself (e.g. `4.深度沉迷 (20~100小时) (55)`).
fn strip_trailing_count_parens(heading: &str) -> String {
    let trimmed = heading.trim();
    if let Some(without_close) = trimmed.strip_suffix(')') {
        if let Some(open_idx) = without_close.rfind(" (") {
            let inside = &without_close[open_idx + 2..];
            if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit()) {
                return without_close[..open_idx].trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

fn parse_imported_markdown(raw: &str) -> Result<Vec<ImportedCollection>> {
    let mut dim_by_name: HashMap<String, String> = HashMap::new();
    let mut collections: Vec<ImportedCollection> = Vec::new();
    let mut current: Option<ImportedCollection> = None;

    for line in raw.lines() {
        let t = line.trim();

        // Optional overview table row: `| 02.[题材] 肉鸽 | `genre` | 642 |`
        if t.starts_with('|') && t.ends_with('|') && !t.contains("---") {
            let cells: Vec<&str> = t
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim())
                .collect();
            if cells.len() >= 2 && cells[0] != "分类名称" {
                let cname = sanitize_inline_text(&cells[0].replace("\\|", "|"));
                let dim = sanitize_inline_text(cells[1].trim_matches('`'));
                if !cname.is_empty() && !dim.is_empty() && dim != "维度" {
                    dim_by_name.insert(cname, dim);
                }
            }
            continue;
        }

        // Collection heading: `### <name> (<count>)`
        if let Some(rest) = t.strip_prefix("### ") {
            if let Some(mut prev) = current.take() {
                prev.app_ids.sort_unstable();
                prev.app_ids.dedup();
                collections.push(prev);
            }
            let name = sanitize_inline_text(&strip_trailing_count_parens(rest));
            if !name.is_empty() {
                let dim = dim_by_name
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| "imported".to_string());
                let cid = normalize_imported_collection_id(None, &dim, &name);
                current = Some(ImportedCollection {
                    collection_id: cid,
                    name,
                    dimension: dim,
                    app_ids: Vec::new(),
                });
            }
            continue;
        }

        // Game line under current heading: `- `2358720` **黑神话：悟空** (89.2h)`
        if let Some(ref mut col) = current {
            if let Some(rest) = t.strip_prefix("- `").or_else(|| t.strip_prefix("* `")) {
                if let Some(end_bt) = rest.find('`') {
                    if let Ok(aid) = rest[..end_bt].trim().parse::<u64>() {
                        col.app_ids.push(aid);
                    }
                }
            }
        }
    }

    if let Some(mut last) = current.take() {
        last.app_ids.sort_unstable();
        last.app_ids.dedup();
        collections.push(last);
    }

    if collections.is_empty() {
        return Err(anyhow!(
            "Markdown 文件中未解析到任何 `### 分类名` 与 `- `AppID`` 条目"
        ));
    }
    Ok(collections)
}
