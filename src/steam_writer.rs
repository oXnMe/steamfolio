//! Safe Steam cloudstorage collection writer with dry-run diff, atomic writes, automatic backups, and rollback.

use crate::categorizer::{make_collection_id, steam_collection_cmp, MANAGED_ID_PREFIX};
use crate::local_reader::{is_steam_running, parse_cloud_collections, parse_cloud_sort_names};
use crate::models::{
    CollectionDiffItem, CollectionPlan, GameRecord, SortNameConfig, SortNameDiffItem,
};
use anyhow::{anyhow, Result};
use chrono::Local;
use regex::Regex;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct SteamCollectionWriter {
    pub cloud_path: PathBuf,
    pub cloud_ns1_modified_path: PathBuf,
    pub cloud_ns3_path: PathBuf,
    pub cloud_ns3_modified_path: PathBuf,
    pub namespaces_path: PathBuf,
    pub backup_dir: PathBuf,
    pub account_id: u64,
}

impl SteamCollectionWriter {
    pub fn new(userdata_dir: &Path, backup_root: &Path, account_id: u64) -> Self {
        let cs_dir = userdata_dir.join("config").join("cloudstorage");
        Self {
            cloud_path: cs_dir.join("cloud-storage-namespace-1.json"),
            cloud_ns1_modified_path: cs_dir.join("cloud-storage-namespace-1.modified.json"),
            cloud_ns3_path: cs_dir.join("cloud-storage-namespace-3.json"),
            cloud_ns3_modified_path: cs_dir.join("cloud-storage-namespace-3.modified.json"),
            namespaces_path: cs_dir.join("cloud-storage-namespaces.json"),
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
        self.apply_with_hash_and_sync(plans, replace_manual, force, false, None, action_label)
    }

    pub fn apply_with_hash(
        &self,
        plans: &[CollectionPlan],
        replace_manual: bool,
        force: bool,
        expected_plan_hash: Option<&str>,
        action_label: &str,
    ) -> Result<Value> {
        self.apply_with_hash_and_sync(
            plans,
            replace_manual,
            force,
            false,
            expected_plan_hash,
            action_label,
        )
    }

    pub fn apply_with_hash_and_sync(
        &self,
        plans: &[CollectionPlan],
        replace_manual: bool,
        force: bool,
        sync_to_cloud: bool,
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
            if text.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&text).map_err(|e| {
                    anyhow!(
                        "写入前检测到 {} 内容损坏（无法解析 JSON: {}），已中止写入以保护原有收藏夹。",
                        self.cloud_path.display(),
                        e
                    )
                })?
            }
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
        let mut max_entry_ver: i64 = 0;
        for (idx, item) in raw_entries.iter().enumerate() {
            if let Some(arr) = item.as_array() {
                if let Some(key) = arr.first().and_then(|v| v.as_str()) {
                    index_by_key.insert(key.to_string(), idx);
                }
                if let Some(entry) = arr.get(1) {
                    max_entry_ver = max_entry_ver.max(parse_version_num(entry));
                }
            }
        }
        let mut ns_ver = read_namespace_version(&self.namespaces_path, 1).max(max_entry_ver);
        let mut modified_keys: Vec<String> = Vec::new();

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
                    ns_ver += 1;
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
                        "version": ns_ver.to_string(),
                        "is_deleted": true,
                        "conflictResolutionMethod": method,
                        "strMethodId": str_method,
                    });
                    modified_keys.push(key);
                }
            }
        }

        // 2. Upsert planned collections
        for (key, plan) in plan_by_key {
            let mut ids = plan.app_ids.clone();
            ids.sort_unstable();
            ids.dedup();
            let id_set: HashSet<u64> = ids.iter().copied().collect();

            if let Some(&idx) = index_by_key.get(&key) {
                let old_entry = &raw_entries[idx][1];
                // Safety guard: never overwrite an existing Steam dynamic collection (`filterSpec`)
                if entry_is_dynamic_collection(old_entry) {
                    return Err(anyhow!(
                        "托管 ID {} 与 Steam 动态收藏夹 (filterSpec) 冲突，已中止写入以保护原收藏夹。",
                        key
                    ));
                }
                // Preserve explicit removals in `removed[]` so Steam's `union-collections` merge
                // does not resurrect removed games from another PC's stale cloud state.
                let mut removed_set: HashSet<u64> = HashSet::new();
                if let Some(old_val_str) = old_entry.get("value").and_then(|v| v.as_str()) {
                    if let Ok(old_val) = serde_json::from_str::<Value>(old_val_str) {
                        if let Some(arr) = old_val.get("added").and_then(|v| v.as_array()) {
                            for v in arr {
                                if let Some(aid) = v.as_u64() {
                                    if !id_set.contains(&aid) {
                                        removed_set.insert(aid);
                                    }
                                }
                            }
                        }
                        if let Some(arr) = old_val.get("removed").and_then(|v| v.as_array()) {
                            for v in arr {
                                if let Some(aid) = v.as_u64() {
                                    if !id_set.contains(&aid) {
                                        removed_set.insert(aid);
                                    }
                                }
                            }
                        }
                    }
                }
                let mut removed: Vec<u64> = removed_set.into_iter().collect();
                removed.sort_unstable();
                let val_payload = serde_json::to_string(&json!({
                    "id": plan.collection_id,
                    "name": plan.name,
                    "added": ids,
                    "removed": removed,
                }))?;

                ns_ver += 1;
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
                        "version": ns_ver.to_string(),
                        "conflictResolutionMethod": "custom",
                        "strMethodId": "union-collections",
                    }
                ]);
                modified_keys.push(key);
            } else {
                let val_payload = serde_json::to_string(&json!({
                    "id": plan.collection_id,
                    "name": plan.name,
                    "added": ids,
                    "removed": [],
                }))?;
                ns_ver += 1;
                raw_entries.push(json!([
                    key,
                    {
                        "key": key,
                        "timestamp": now_ts,
                        "value": val_payload,
                        "version": ns_ver.to_string(),
                        "conflictResolutionMethod": "custom",
                        "strMethodId": "union-collections",
                    }
                ]));
                modified_keys.push(key);
            }
        }

        // Pre-write structural integrity & duplicate-key assertion so Steam never drops the namespace
        validate_cloud_entries(&raw_entries)?;
        atomic_write_json(&self.cloud_path, &Value::Array(raw_entries))?;
        // Only queue written/deleted keys in `cloud-storage-namespace-1.modified.json` when the
        // user explicitly opts in to cross-device Steam Cloud sync (`sync_to_cloud == true`).
        // Note: Do NOT bump `cloud-storage-namespaces.json` locally — Steam updates that watermark
        // itself after uploading `.modified.json` to Valve's servers.
        let modified_queued = if sync_to_cloud {
            append_modified_keys(&self.cloud_ns1_modified_path, &modified_keys)?
        } else {
            0
        };

        Ok(json!({
            "success": true,
            "cloud_path": self.cloud_path.to_string_lossy(),
            "sync_to_cloud": sync_to_cloud,
            "modified_queued": modified_queued,
            "plan_hash": diff["plan_hash"],
            "backup": backup_info,
            "summary": diff["summary"],
        }))
    }

    pub fn clear_managed(&self, force: bool) -> Result<Value> {
        self.clear_managed_with_sync(force, false)
    }

    pub fn clear_managed_with_sync(&self, force: bool, sync_to_cloud: bool) -> Result<Value> {
        self.apply_with_hash_and_sync(&[], false, force, sync_to_cloud, None, "clear_managed")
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
                let has_ns3 = dir.join("cloud-storage-namespace-3.json").exists();
                let mut obj = json!({
                    "backup_id": bid,
                    "path": dir.to_string_lossy(),
                    "has_cloud_file": has_cloud,
                    "has_ns3_file": has_ns3,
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
        self.rollback_with_sync(backup_id, force, false)
    }

    pub fn rollback_with_sync(
        &self,
        backup_id: &str,
        force: bool,
        sync_to_cloud: bool,
    ) -> Result<Value> {
        if is_steam_running() && !force {
            return Err(anyhow!(
                "检测到 Steam 客户端正在运行！请先退出 Steam 再执行回滚（或开启强制模式）。"
            ));
        }
        let trimmed_id = backup_id.trim();
        if trimmed_id.is_empty()
            || trimmed_id == "."
            || trimmed_id == ".."
            || trimmed_id.contains('/')
            || trimmed_id.contains('\\')
            || trimmed_id.contains("..")
        {
            return Err(anyhow!("非法的备份 ID: {}", backup_id));
        }
        let bak_dir = self.backup_dir.join(trimmed_id);
        let bak_ns1 = bak_dir.join("cloud-storage-namespace-1.json");
        let bak_ns3 = bak_dir.join("cloud-storage-namespace-3.json");
        if !bak_ns1.exists() && !bak_ns3.exists() {
            return Err(anyhow!("备份文件不存在: {}", bak_dir.display()));
        }

        self.create_backup("pre_rollback", &json!({ "restoring_from": trimmed_id }))?;

        if let Some(parent) = self.cloud_path.parent() {
            fs::create_dir_all(parent)?;
        }
        if bak_ns1.exists() {
            let changed_ns1 = if sync_to_cloud {
                diff_cloud_entry_keys(&self.cloud_path, &bak_ns1)
            } else {
                Vec::new()
            };
            let tmp = self.cloud_path.with_extension("json.tmp");
            fs::copy(&bak_ns1, &tmp)?;
            fs::rename(&tmp, &self.cloud_path)?;
            if sync_to_cloud && !changed_ns1.is_empty() {
                append_modified_keys(&self.cloud_ns1_modified_path, &changed_ns1)?;
            }
        }
        if bak_ns3.exists() {
            let changed_ns3 = if sync_to_cloud {
                diff_cloud_entry_keys(&self.cloud_ns3_path, &bak_ns3)
            } else {
                Vec::new()
            };
            let tmp = self.cloud_ns3_path.with_extension("json.tmp");
            fs::copy(&bak_ns3, &tmp)?;
            fs::rename(&tmp, &self.cloud_ns3_path)?;
            if sync_to_cloud && !changed_ns3.is_empty() {
                append_modified_keys(&self.cloud_ns3_modified_path, &changed_ns3)?;
            }
        }

        Ok(json!({
            "success": true,
            "restored_backup_id": backup_id,
            "cloud_path": self.cloud_path.to_string_lossy(),
            "sync_to_cloud": sync_to_cloud,
            "restored_ns1": bak_ns1.exists(),
            "restored_ns3": bak_ns3.exists(),
        }))
    }

    /// Preview Steam native Custom Sort Name (`cloud-storage-namespace-3.json`) changes without writing.
    pub fn preview_sort_names_diff(
        &self,
        games: &BTreeMap<u64, GameRecord>,
        cfg: &SortNameConfig,
        clear_managed_only: bool,
    ) -> Result<Value> {
        let (existing_sa, _) = parse_cloud_sort_names(&self.cloud_ns3_path)?;
        let managed_set: HashSet<u64> = cfg.managed_app_ids.iter().copied().collect();

        let mut all_ids: Vec<u64> = games
            .keys()
            .copied()
            .filter(|&aid| aid < 0x8000_0000)
            .collect();
        for &aid in existing_sa.keys() {
            if !games.contains_key(&aid) {
                all_ids.push(aid);
            }
        }
        all_ids.sort_unstable();
        all_ids.dedup();

        let mut items: Vec<SortNameDiffItem> = Vec::new();
        for aid in all_ids {
            let rec_opt = games.get(&aid);
            if let Some(rec) = rec_opt {
                if rec.is_non_steam || rec.app_id >= 0x8000_0000 {
                    continue;
                }
            }
            let old_sa = existing_sa.get(&aid).cloned().unwrap_or_default();
            let is_managed = managed_set.contains(&aid);
            let display_name = rec_opt
                .map(|r| r.display_name())
                .unwrap_or_else(|| format!("AppID {}", aid));
            let english_name = rec_opt
                .map(|r| r.name.clone())
                .unwrap_or_else(|| format!("AppID {}", aid));

            if clear_managed_only {
                if !old_sa.is_empty() {
                    if is_managed {
                        items.push(SortNameDiffItem {
                            app_id: aid,
                            display_name,
                            english_name,
                            old_sort_as: old_sa,
                            new_sort_as: String::new(),
                            action: "delete".to_string(),
                            reason: "清除由 SteamFolio 写入的排序名".to_string(),
                            is_custom_override: false,
                            is_managed: true,
                        });
                    } else {
                        items.push(SortNameDiffItem {
                            app_id: aid,
                            display_name,
                            english_name,
                            old_sort_as: old_sa.clone(),
                            new_sort_as: old_sa,
                            action: "preserve_manual".to_string(),
                            reason: "保留用户在 Steam 中手动设置的排序名".to_string(),
                            is_custom_override: false,
                            is_managed: false,
                        });
                    }
                }
                continue;
            }

            let Some(rec) = rec_opt else {
                // AppID present in namespace-3.json but not in current library snapshot
                if !old_sa.is_empty() && !is_managed {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa.clone(),
                        new_sort_as: old_sa,
                        action: "preserve_manual".to_string(),
                        reason: "保留 Steam 中已有排序名".to_string(),
                        is_custom_override: false,
                        is_managed: false,
                    });
                }
                continue;
            };

            let has_override = cfg
                .custom_overrides
                .get(&aid.to_string())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            let is_whitelisted = !has_override && is_game_sort_whitelisted(rec, cfg);

            // When master switch `enabled` is OFF, skip automatic generation AND do not
            // accidentally mark previously managed entries for deletion (use Clear Managed for that).
            if !cfg.enabled && !has_override {
                if !old_sa.is_empty() {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa.clone(),
                        new_sort_as: old_sa,
                        action: if is_managed { "unchanged" } else { "preserve_manual" }.to_string(),
                        reason: if is_managed {
                            "排序名自动统一未启用（保留当前托管项）".to_string()
                        } else {
                            "保留 Steam 中已有手动排序名".to_string()
                        },
                        is_custom_override: false,
                        is_managed,
                    });
                }
                continue;
            }

            if is_whitelisted {
                if !old_sa.is_empty() && is_managed {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa,
                        new_sort_as: String::new(),
                        action: "delete".to_string(),
                        reason: "已加入白名单，移除 SteamFolio 排序名".to_string(),
                        is_custom_override: false,
                        is_managed: true,
                    });
                } else if !old_sa.is_empty() {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa.clone(),
                        new_sort_as: old_sa,
                        action: "preserve_manual".to_string(),
                        reason: "白名单（保留用户手动排序名）".to_string(),
                        is_custom_override: false,
                        is_managed: false,
                    });
                } else {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: String::new(),
                        new_sort_as: String::new(),
                        action: "whitelisted".to_string(),
                        reason: "白名单跳过".to_string(),
                        is_custom_override: false,
                        is_managed: false,
                    });
                }
                continue;
            }

            if let Some((target_sa, reason, is_override)) = compute_desired_sort_name(rec, cfg) {
                if old_sa.is_empty() {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: String::new(),
                        new_sort_as: target_sa,
                        action: "create".to_string(),
                        reason: reason.to_string(),
                        is_custom_override: is_override,
                        is_managed: true,
                    });
                } else if old_sa == target_sa {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa,
                        new_sort_as: target_sa,
                        action: "unchanged".to_string(),
                        reason: reason.to_string(),
                        is_custom_override: is_override,
                        is_managed,
                    });
                } else if !is_managed && cfg.preserve_manual_sort_names && !is_override {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa.clone(),
                        new_sort_as: old_sa,
                        action: "preserve_manual".to_string(),
                        reason: "保护 Steam 中已手动设置的排序名".to_string(),
                        is_custom_override: false,
                        is_managed: false,
                    });
                } else {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa,
                        new_sort_as: target_sa,
                        action: "update".to_string(),
                        reason: reason.to_string(),
                        is_custom_override: is_override,
                        is_managed: true,
                    });
                }
            } else if !old_sa.is_empty() {
                if is_managed {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa,
                        new_sort_as: String::new(),
                        action: "delete".to_string(),
                        reason: "当前规则不再需要，清理旧托管排序名".to_string(),
                        is_custom_override: false,
                        is_managed: true,
                    });
                } else {
                    items.push(SortNameDiffItem {
                        app_id: aid,
                        display_name,
                        english_name,
                        old_sort_as: old_sa.clone(),
                        new_sort_as: old_sa,
                        action: "preserve_manual".to_string(),
                        reason: "保留 Steam 中已有手动排序名".to_string(),
                        is_custom_override: false,
                        is_managed: false,
                    });
                }
            }
        }

        let rank = |act: &str| -> u8 {
            match act {
                "create" => 0,
                "update" => 1,
                "delete" => 2,
                "preserve_manual" => 3,
                "whitelisted" => 4,
                _ => 5,
            }
        };
        items.sort_by(|a, b| {
            rank(&a.action)
                .cmp(&rank(&b.action))
                .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
                .then_with(|| a.app_id.cmp(&b.app_id))
        });

        let cnt = |act: &str| items.iter().filter(|d| d.action == act).count();
        let summary = json!({
            "create": cnt("create"),
            "update": cnt("update"),
            "delete": cnt("delete"),
            "unchanged": cnt("unchanged"),
            "preserve_manual": cnt("preserve_manual"),
            "whitelisted": cnt("whitelisted"),
        });

        Ok(json!({
            "enabled": cfg.enabled,
            "cloud_ns3_path": self.cloud_ns3_path.to_string_lossy(),
            "cloud_ns3_exists": self.cloud_ns3_path.exists(),
            "steam_running": is_steam_running(),
            "summary": summary,
            "items": items,
        }))
    }

    /// Atomically write Steam native Custom Sort Names into `cloud-storage-namespace-3.json`
    /// and bump namespace 3's monotonic version in `cloud-storage-namespaces.json` so Steam Cloud
    /// syncs all changes cleanly on next launch.
    pub fn apply_sort_names(
        &self,
        games: &BTreeMap<u64, GameRecord>,
        cfg: &SortNameConfig,
        force: bool,
        clear_managed_only: bool,
    ) -> Result<(Value, Vec<u64>)> {
        self.apply_sort_names_with_sync(games, cfg, force, clear_managed_only, false)
    }

    pub fn apply_sort_names_with_sync(
        &self,
        games: &BTreeMap<u64, GameRecord>,
        cfg: &SortNameConfig,
        force: bool,
        clear_managed_only: bool,
        sync_to_cloud: bool,
    ) -> Result<(Value, Vec<u64>)> {
        if is_steam_running() && !force {
            return Err(anyhow!(
                "检测到 Steam 客户端正在运行！为防止 Steam 退出时覆盖刚写入的排序名，请先完全退出 Steam（或勾选强制写入）。"
            ));
        }

        let diff = self.preview_sort_names_diff(games, cfg, clear_managed_only)?;
        let items: Vec<SortNameDiffItem> = serde_json::from_value(diff["items"].clone())?;

        let action_label = if clear_managed_only {
            "clear_sort_names"
        } else {
            "apply_sort_names"
        };
        let backup_info = self.create_backup(action_label, &diff["summary"])?;

        if let Some(parent) = self.cloud_ns3_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut raw_entries: Vec<Value> = if self.cloud_ns3_path.exists() {
            let text = fs::read_to_string(&self.cloud_ns3_path)?;
            if text.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&text).map_err(|e| {
                    anyhow!(
                        "写入前检测到 {} 内容损坏（无法解析 JSON: {}），已中止写入以保护原有自定义排序名。",
                        self.cloud_ns3_path.display(),
                        e
                    )
                })?
            }
        } else {
            Vec::new()
        };

        let mut index_by_key: HashMap<String, usize> = HashMap::new();
        let mut max_entry_ver: i64 = 0;
        for (idx, item) in raw_entries.iter().enumerate() {
            if let Some(arr) = item.as_array() {
                if let Some(key) = arr.first().and_then(|v| v.as_str()) {
                    index_by_key.insert(key.to_string(), idx);
                }
                if let Some(entry) = arr.get(1) {
                    max_entry_ver = max_entry_ver.max(parse_version_num(entry));
                }
            }
        }

        let mut ns_ver = read_namespace_version(&self.namespaces_path, 3).max(max_entry_ver);
        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let mut next_managed: HashSet<u64> = cfg.managed_app_ids.iter().copied().collect();
        let mut modified_keys: Vec<String> = Vec::new();
        let mut mutated = 0usize;

        for item in &items {
            let key = item.app_id.to_string();
            match item.action.as_str() {
                "create" | "update" => {
                    ns_ver += 1;
                    mutated += 1;
                    let mut existing_obj = serde_json::Map::new();
                    let mut old_ts = 0i64;
                    if let Some(&idx) = index_by_key.get(&key) {
                        let old_entry = &raw_entries[idx][1];
                        old_ts = old_entry
                            .get("timestamp")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0);
                        let is_del = old_entry
                            .get("is_deleted")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        if !is_del {
                            if let Some(val_str) = old_entry.get("value").and_then(|v| v.as_str()) {
                                if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(val_str) {
                                    existing_obj = m;
                                }
                            }
                        }
                    }
                    existing_obj.insert("sa".to_string(), Value::String(item.new_sort_as.clone()));
                    let val_str = serde_json::to_string(&Value::Object(existing_obj))?;
                    let new_row = json!([
                        key,
                        {
                            "key": key,
                            "timestamp": now_ts.max(old_ts + 1),
                            "value": val_str,
                            "version": ns_ver.to_string(),
                        }
                    ]);
                    if let Some(&idx) = index_by_key.get(&key) {
                        raw_entries[idx] = new_row;
                    } else {
                        index_by_key.insert(key.clone(), raw_entries.len());
                        raw_entries.push(new_row);
                    }
                    modified_keys.push(key);
                    next_managed.insert(item.app_id);
                }
                "delete" => {
                    next_managed.remove(&item.app_id);
                    if let Some(&idx) = index_by_key.get(&key) {
                        let old_entry = &raw_entries[idx][1];
                        let already_deleted = old_entry
                            .get("is_deleted")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        if !already_deleted {
                            ns_ver += 1;
                            mutated += 1;
                            let old_ts = old_entry
                                .get("timestamp")
                                .and_then(|v| v.as_i64())
                                .unwrap_or(0);
                            // Preserve any non-`sa` keys if Steam ever stores other customization fields here
                            let mut remaining_obj = serde_json::Map::new();
                            if let Some(val_str) = old_entry.get("value").and_then(|v| v.as_str()) {
                                if let Ok(Value::Object(mut m)) = serde_json::from_str::<Value>(val_str) {
                                    m.remove("sa");
                                    remaining_obj = m;
                                }
                            }
                            if remaining_obj.is_empty() {
                                raw_entries[idx] = json!([
                                    key,
                                    {
                                        "key": key,
                                        "timestamp": now_ts.max(old_ts + 1),
                                        "is_deleted": true,
                                        "version": ns_ver.to_string(),
                                    }
                                ]);
                            } else {
                                let val_str = serde_json::to_string(&Value::Object(remaining_obj))?;
                                raw_entries[idx] = json!([
                                    key,
                                    {
                                        "key": key,
                                        "timestamp": now_ts.max(old_ts + 1),
                                        "value": val_str,
                                        "version": ns_ver.to_string(),
                                    }
                                ]);
                            }
                            modified_keys.push(key);
                        }
                    }
                }
                "unchanged" => {
                    if item.is_managed {
                        next_managed.insert(item.app_id);
                    }
                }
                _ => {}
            }
        }

        let mut modified_queued = 0usize;
        if mutated > 0 || !self.cloud_ns3_path.exists() {
            validate_cloud_entries(&raw_entries)?;
            atomic_write_json(&self.cloud_ns3_path, &Value::Array(raw_entries))?;
            // Only queue changed AppIDs in `cloud-storage-namespace-3.modified.json` when
            // `sync_to_cloud` is explicitly enabled; Steam updates `cloud-storage-namespaces.json`
            // itself after uploading `.modified.json`.
            if sync_to_cloud && !modified_keys.is_empty() {
                modified_queued =
                    append_modified_keys(&self.cloud_ns3_modified_path, &modified_keys)?;
            }
        }

        let mut managed_vec: Vec<u64> = next_managed.into_iter().collect();
        managed_vec.sort_unstable();

        Ok((
            json!({
                "success": true,
                "cloud_ns3_path": self.cloud_ns3_path.to_string_lossy(),
                "sync_to_cloud": sync_to_cloud,
                "modified_queued": modified_queued,
                "mutated_count": mutated,
                "managed_count": managed_vec.len(),
                "backup": backup_info,
                "summary": diff["summary"],
            }),
            managed_vec,
        ))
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
        if self.cloud_ns1_modified_path.exists() {
            let _ = fs::copy(
                &self.cloud_ns1_modified_path,
                target.join("cloud-storage-namespace-1.modified.json"),
            );
        }
        let mut copied_ns3 = false;
        if self.cloud_ns3_path.exists() {
            fs::copy(
                &self.cloud_ns3_path,
                target.join("cloud-storage-namespace-3.json"),
            )?;
            copied_ns3 = true;
        }
        if self.cloud_ns3_modified_path.exists() {
            let _ = fs::copy(
                &self.cloud_ns3_modified_path,
                target.join("cloud-storage-namespace-3.modified.json"),
            );
        }
        if self.namespaces_path.exists() {
            let _ = fs::copy(
                &self.namespaces_path,
                target.join("cloud-storage-namespaces.json"),
            );
        }
        let meta = json!({
            "backup_id": stamp,
            "created_at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            "account_id": self.account_id,
            "action": action_label,
            "summary": summary,
            "has_cloud_file": copied,
            "has_ns3_file": copied_ns3,
        });
        fs::write(target.join("meta.json"), serde_json::to_string_pretty(&meta)?)?;
        Ok(meta)
    }
}

fn read_namespace_version(namespaces_path: &Path, ns_id: i64) -> i64 {
    let Ok(raw) = fs::read_to_string(namespaces_path) else {
        return 0;
    };
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) else {
        return 0;
    };
    for item in arr {
        if let Some(pair) = item.as_array() {
            if pair.len() >= 2 && pair[0].as_i64() == Some(ns_id) {
                return pair[1]
                    .as_i64()
                    .or_else(|| pair[1].as_str().and_then(|s| s.parse::<i64>().ok()))
                    .unwrap_or(0);
            }
        }
    }
    0
}

/// Append modified keys to Steam's `cloud-storage-namespace-<N>.modified.json` upload queue
/// so Steam uploads those local edits to Steam Cloud on next launch and syncs them across PCs.
fn append_modified_keys(modified_path: &Path, keys: &[String]) -> Result<usize> {
    if keys.is_empty() {
        return Ok(0);
    }
    let mut existing: Vec<String> = if modified_path.exists() {
        let raw = fs::read_to_string(modified_path)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Vec::new()
        } else {
            serde_json::from_str::<Vec<String>>(trimmed).map_err(|e| {
                anyhow!(
                    "无法解析 Steam 待上传列表 {}，已中止以防覆盖 Steam 队列: {}",
                    modified_path.display(),
                    e
                )
            })?
        }
    } else {
        Vec::new()
    };
    let mut seen: HashSet<String> = existing.iter().cloned().collect();
    let mut added = 0usize;
    for k in keys {
        if seen.insert(k.clone()) {
            existing.push(k.clone());
            added += 1;
        }
    }
    if added > 0 || !modified_path.exists() {
        let val = Value::Array(existing.into_iter().map(Value::String).collect());
        atomic_write_json(modified_path, &val)?;
    }
    Ok(keys.len())
}

/// Collect keys whose serialized entry differs between two `cloud-storage-namespace-<N>.json` files.
fn diff_cloud_entry_keys(before_path: &Path, after_path: &Path) -> Vec<String> {
    let parse_map = |p: &Path| -> HashMap<String, Value> {
        let Ok(raw) = fs::read_to_string(p) else {
            return HashMap::new();
        };
        let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) else {
            return HashMap::new();
        };
        let mut map = HashMap::new();
        for item in arr {
            if let Some(pair) = item.as_array() {
                if pair.len() >= 2 {
                    if let Some(k) = pair[0].as_str() {
                        map.insert(k.to_string(), pair[1].clone());
                    }
                }
            }
        }
        map
    };
    let before = parse_map(before_path);
    let after = parse_map(after_path);
    let mut out = Vec::new();
    for (k, v) in &after {
        if before.get(k) != Some(v) {
            out.push(k.clone());
        }
    }
    for k in before.keys() {
        if !after.contains_key(k) {
            out.push(k.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

fn has_cjk(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c))
}

/// Clean trademark symbols (`™`, `®`, `©`, `℠`, `(TM)`, `(R)`), invisible/weird whitespace,
/// and optionally leading English articles (`The `, `A `, `An `).
pub fn clean_sort_name(raw: &str, clean_symbols: bool, strip_leading_articles: bool) -> String {
    static PAREN_TM_RE: OnceLock<Regex> = OnceLock::new();
    let mut s = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\u{200B}' | '\u{FEFF}' | '\u{200E}' | '\u{200F}' => {}
            '\u{00A0}' | '\u{3000}' | '\u{2028}' | '\u{2029}' | '\r' | '\n' | '\t' => s.push(' '),
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    if clean_symbols {
        s = s
            .replace('™', "")
            .replace('®', "")
            .replace('©', "")
            .replace('℠', "");
        let tm_re = PAREN_TM_RE
            .get_or_init(|| Regex::new(r"(?i)\s*[\(（]\s*(?:tm|r|c)\s*[\)）]").unwrap());
        s = tm_re.replace_all(&s, "").into_owned();
    }
    // Collapse consecutive spaces
    let mut collapsed = String::with_capacity(s.len());
    let mut prev_space = false;
    for ch in s.trim().chars() {
        if ch == ' ' {
            if !prev_space {
                collapsed.push(' ');
            }
            prev_space = true;
        } else {
            collapsed.push(ch);
            prev_space = false;
        }
    }
    let mut out = collapsed.trim().to_string();
    if strip_leading_articles {
        let low = out.to_lowercase();
        for prefix in ["the ", "an ", "a "] {
            if low.starts_with(prefix) && out.len() > prefix.len() + 1 {
                out = out[prefix.len()..].trim().to_string();
                break;
            }
        }
    }
    out
}

/// Check if a game is whitelisted from automatic Custom Sort Name generation (by AppID or series keyword).
pub fn is_game_sort_whitelisted(rec: &GameRecord, cfg: &SortNameConfig) -> bool {
    if cfg.whitelist_app_ids.contains(&rec.app_id) {
        return true;
    }
    if cfg.whitelist_series.is_empty() {
        return false;
    }
    for kw_raw in &cfg.whitelist_series {
        let kw = kw_raw.trim().to_lowercase();
        if kw.is_empty() {
            continue;
        }
        if rec.name.to_lowercase().contains(&kw)
            || rec.localized_name.to_lowercase().contains(&kw)
            || rec.name_schinese.to_lowercase().contains(&kw)
            || rec.name_tchinese.to_lowercase().contains(&kw)
            || rec.ai_series.to_lowercase().contains(&kw)
            || rec.steam_franchises.iter().any(|s| s.to_lowercase().contains(&kw))
            || rec.wiki_series.iter().any(|s| s.to_lowercase().contains(&kw))
            || rec.igdb_collections.iter().any(|s| s.to_lowercase().contains(&kw))
            || rec.igdb_franchises.iter().any(|s| s.to_lowercase().contains(&kw))
            || rec
                .assigned_categories
                .iter()
                .any(|c| c.to_lowercase().contains(&kw))
        {
            return true;
        }
    }
    false
}

/// Compute the desired Steam `sort_as` (`sa`) for a game under `SortNameConfig`.
/// Returns `Some((target_sort_name, reason, is_custom_override))` or `None` if skipped.
pub fn compute_desired_sort_name(
    rec: &GameRecord,
    cfg: &SortNameConfig,
) -> Option<(String, &'static str, bool)> {
    if rec.is_non_steam || rec.app_id >= 0x8000_0000 {
        return None;
    }
    // Priority 1: Explicit per-game custom override (always wins!)
    if let Some(ov) = cfg.custom_overrides.get(&rec.app_id.to_string()) {
        let trimmed = ov.trim();
        if !trimmed.is_empty() {
            return Some((trimmed.to_string(), "自定义覆写排序名", true));
        }
    }
    // Master switch: automatic batch generation only runs when explicitly enabled
    if !cfg.enabled {
        return None;
    }
    // Priority 2: Scope filter (real visible games only when enabled)
    if cfg.games_only && (rec.app_type != "game" || rec.is_hidden) {
        return None;
    }
    // Priority 3: Whitelist
    if is_game_sort_whitelisted(rec, cfg) {
        return None;
    }

    // Priority 4: Target language title selection
    let raw_target: &str = match cfg.mode.as_str() {
        "schinese" => {
            if !rec.name_schinese.trim().is_empty() {
                rec.name_schinese.as_str()
            } else if !rec.localized_name.trim().is_empty() && has_cjk(&rec.localized_name) {
                rec.localized_name.as_str()
            } else if !rec.name.trim().is_empty() {
                rec.name.as_str()
            } else {
                rec.localized_name.as_str()
            }
        }
        "tchinese" => {
            if !rec.name_tchinese.trim().is_empty() {
                rec.name_tchinese.as_str()
            } else if !rec.name_schinese.trim().is_empty() {
                rec.name_schinese.as_str()
            } else if !rec.localized_name.trim().is_empty() && has_cjk(&rec.localized_name) {
                rec.localized_name.as_str()
            } else if !rec.name.trim().is_empty() {
                rec.name.as_str()
            } else {
                rec.localized_name.as_str()
            }
        }
        _ => {
            // "english" (default)
            if !rec.name.trim().is_empty() {
                rec.name.as_str()
            } else {
                rec.localized_name.as_str()
            }
        }
    };

    let cleaned = clean_sort_name(raw_target, cfg.clean_symbols, cfg.strip_leading_articles);
    if cleaned.is_empty() {
        return None;
    }

    if cfg.only_when_different {
        let differs = match cfg.mode.as_str() {
            "schinese" => {
                cleaned != rec.name
                    || (!rec.name_schinese.is_empty() && cleaned != rec.name_schinese)
                    || (!rec.localized_name.is_empty() && cleaned != rec.localized_name)
            }
            "tchinese" => {
                cleaned != rec.name
                    || (!rec.name_tchinese.is_empty() && cleaned != rec.name_tchinese)
                    || (!rec.localized_name.is_empty() && cleaned != rec.localized_name)
            }
            _ => {
                cleaned != rec.name
                    || (!rec.localized_name.is_empty() && rec.localized_name != cleaned)
                    || (!rec.name_schinese.is_empty() && rec.name_schinese != cleaned)
                    || (!rec.name_tchinese.is_empty() && rec.name_tchinese != cleaned)
            }
        };
        if !differs {
            return None;
        }
    }

    let reason = match cfg.mode.as_str() {
        "schinese" => {
            if cfg.clean_symbols && cleaned != raw_target {
                "简体中文 + 清洗干扰符号"
            } else {
                "统一简体中文排序名"
            }
        }
        "tchinese" => {
            if cfg.clean_symbols && cleaned != raw_target {
                "繁體中文 + 清洗干扰符号"
            } else {
                "统一繁體中文排序名"
            }
        }
        _ => {
            if cfg.clean_symbols && cleaned != raw_target {
                "英文原名 + 清洗干扰符号"
            } else {
                "统一英文原名排序"
            }
        }
    };

    Some((cleaned, reason, false))
}

/// Normalize ISO/RFC3339 backup timestamps (e.g. `2026-12-24T15:30:12+08:00`) into clean
/// `YYYY-MM-DD HH:MM:SS` without the literal `"T"` separator.
pub fn format_backup_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let replaced = trimmed.replace('T', " ");
    // Strip trailing fractional seconds or timezone suffix if present after HH:MM:SS (UTF-8 safe)
    if replaced.is_ascii() && replaced.len() >= 19 && replaced.as_bytes()[10] == b' ' {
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
