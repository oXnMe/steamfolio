//! High-level orchestration service shared by CLI and embedded Web UI server.

use crate::cache::MetadataCache;
use crate::categorizer::{
    audit_collection_quality, enabled_dimension_order, format_category_name_ordered,
    make_collection_id, steam_collection_cmp, CategorizationEngine, QualityAuditReport,
};
use crate::config::{get_data_dir, load_config, save_config};
use crate::enricher::{apply_ai_payload, LibraryEnricher, ProgressCb};
use crate::local_reader::{
    detect_default_steam_path, detect_steam_paths, discover_accounts, is_steam_running,
    strip_windows_verbatim_prefix, LocalSteamReader,
};
use crate::models::{AppConfig, CollectionPlan, ExistingCollection, GameRecord, SteamAccount};
use crate::steam_writer::{
    export_report_json, export_report_markdown, parse_imported_collections, SteamCollectionWriter,
};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

#[derive(Deserialize)]
struct StoredSnapshot {
    #[serde(default)]
    games: Vec<GameRecord>,
    #[serde(default)]
    existing_collections: BTreeMap<String, ExistingCollection>,
    #[serde(default)]
    diagnostics: Value,
    #[serde(default)]
    newly_added_app_ids: Vec<u64>,
}

#[derive(Serialize)]
struct StoredSnapshotRef<'a> {
    games: Vec<&'a GameRecord>,
    existing_collections: &'a BTreeMap<String, ExistingCollection>,
    diagnostics: &'a Value,
    newly_added_app_ids: Vec<u64>,
}

pub struct RuntimeState {
    pub config: AppConfig,
    pub games: BTreeMap<u64, GameRecord>,
    pub existing_collections: BTreeMap<String, ExistingCollection>,
    pub plans: Vec<CollectionPlan>,
    pub last_diagnostics: Value,
    pub newly_added_app_ids: HashSet<u64>,
}

pub struct SteamCateService {
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
    pub backup_root: PathBuf,
    pub cache: Arc<MetadataCache>,
    pub state: RwLock<RuntimeState>,
    mcp_change_tx: tokio::sync::broadcast::Sender<String>,
}

impl SteamCateService {
    /// Eagerly initialize service and restore last library snapshot synchronously
    /// (used by headless `--mcp` mode and tests).
    pub fn new(data_dir: Option<&Path>) -> Result<Self> {
        let svc = Self::new_lazy(data_dir)?;
        svc.restore_last_snapshot();
        Ok(svc)
    }

    /// Instant non-blocking initialization (< 5ms) for the GPUI desktop app so the window paints
    /// frame 1 immediately while `restore_last_snapshot()` runs on a background thread.
    pub fn new_lazy(data_dir: Option<&Path>) -> Result<Self> {
        let data_dir = get_data_dir(data_dir);
        crate::catalog::init_catalog_from_cache(&data_dir);
        let config_path = data_dir.join("config.json");
        let backup_root = data_dir.join("backups");
        let cache = Arc::new(MetadataCache::open(&data_dir.join("cache.sqlite3"))?);
        let config = load_config(&config_path);

        let (mcp_change_tx, _) = tokio::sync::broadcast::channel(64);

        Ok(Self {
            data_dir,
            config_path,
            backup_root,
            cache,
            state: RwLock::new(RuntimeState {
                config,
                games: BTreeMap::new(),
                existing_collections: BTreeMap::new(),
                plans: Vec::new(),
                last_diagnostics: json!({}),
                newly_added_app_ids: HashSet::new(),
            }),
            mcp_change_tx,
        })
    }

    /// Subscribe to live in-memory state mutations triggered by MCP tool calls (HTTP mode).
    pub fn subscribe_mcp_changes(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.mcp_change_tx.subscribe()
    }

    /// Broadcast that an MCP tool mutated service state so the live GPUI window auto-syncs immediately.
    pub fn notify_mcp_change(&self, tool_name: &str) {
        let _ = self.mcp_change_tx.send(tool_name.to_string());
    }

    /// Strongly-typed direct JSON snapshot restore (zero intermediate `serde_json::Value` DOM,
    /// zero per-game `Value::clone()`, seamlessly reads both legacy and new snapshots).
    pub fn restore_last_snapshot(&self) -> usize {
        let Some(raw) = self.cache.get_kv_raw("last_library_snapshot") else {
            return 0;
        };
        let Ok(snap) = serde_json::from_str::<StoredSnapshot>(&raw) else {
            return 0;
        };
        let mut games = BTreeMap::new();
        for rec in snap.games {
            games.insert(rec.app_id, rec);
        }
        let count = games.len();
        let cfg = self.state.read().unwrap().config.clone();
        let engine = CategorizationEngine::new(cfg);
        let plans = engine.categorize_fast(&mut games, false);

        let mut st = self.state.write().unwrap();
        st.games = games;
        st.existing_collections = snap.existing_collections;
        st.last_diagnostics = snap.diagnostics;
        st.newly_added_app_ids = snap.newly_added_app_ids.into_iter().collect();
        st.plans = plans;
        count
    }

    /// Direct typed JSON snapshot persistence (eliminates `to_api_json()` DOM tree + drops
    /// recomputable `category_reasons` before writing to SQLite).
    fn save_snapshot(&self) {
        let st = self.state.read().unwrap();
        let mut newly_added: Vec<u64> = st.newly_added_app_ids.iter().copied().collect();
        newly_added.sort_unstable();
        let snapshot = StoredSnapshotRef {
            games: st.games.values().collect(),
            existing_collections: &st.existing_collections,
            diagnostics: &st.last_diagnostics,
            newly_added_app_ids: newly_added,
        };
        if let Ok(raw) = serde_json::to_string(&snapshot) {
            let _ = self.cache.set_kv_raw("last_library_snapshot", &raw);
        }
    }

    /// On-demand classification explainability for a single inspected game (~0.03ms).
    pub fn explain_game(&self, app_id: u64) -> BTreeMap<String, String> {
        let (cfg, rec_opt) = {
            let st = self.state.read().unwrap();
            let rec = st.games.get(&app_id).cloned();
            (st.config.clone(), rec)
        };
        let Some(rec) = rec_opt else {
            return BTreeMap::new();
        };
        if !rec.category_reasons.is_empty() {
            return rec.category_reasons;
        }
        CategorizationEngine::new(cfg).explain_single_game(&rec)
    }

    pub fn get_environment(&self) -> Value {
        let st = self.state.read().unwrap();
        let detected: Vec<String> = detect_steam_paths()
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let active_path = detect_default_steam_path(&st.config.steam_path);
        let accounts = active_path
            .as_deref()
            .map(discover_accounts)
            .unwrap_or_default();

        let exe_path = std::env::current_exe()
            .ok()
            .map(|p| strip_windows_verbatim_prefix(&p.to_string_lossy()))
            .unwrap_or_default();

        json!({
            "detected_steam_paths": detected,
            "active_steam_path": active_path.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            "steam_running": is_steam_running(),
            "accounts": accounts,
            "cache_stats": self.cache.stats(),
            "loaded_game_count": st.games.len(),
            "planned_collection_count": st.plans.len(),
            "exe_path": exe_path,
            "data_dir": self.data_dir.to_string_lossy().to_string(),
            "mcp_http_enabled": st.config.mcp.http_enabled,
            "mcp_http_port": st.config.mcp.http_port,
        })
    }

    /// Reload config.json and last_library_snapshot from disk (syncs GUI after external stdio MCP edits).
    pub fn reload_from_disk(&self) -> Value {
        let fresh_cfg = load_config(&self.config_path);
        {
            let mut st = self.state.write().unwrap();
            st.config = fresh_cfg;
        }
        self.restore_last_snapshot();
        let st = self.state.read().unwrap();
        json!({
            "reloaded": true,
            "loaded_game_count": st.games.len(),
            "planned_collection_count": st.plans.len(),
        })
    }

    /// Batch-write structured game enrichment produced by an external MCP AI Agent into SQLite cache
    /// (`source = "ai"`, 90-day TTL), apply to in-memory library, recategorize, and save snapshot.
    pub fn batch_apply_agent_enrichment(&self, items: &[Value]) -> Result<Value> {
        let mut cache_batch: Vec<(u64, Value)> = Vec::new();
        let mut applied_ids: Vec<u64> = Vec::new();
        let mut skipped_ids: Vec<u64> = Vec::new();

        {
            let mut st = self.state.write().unwrap();
            for item in items {
                let Some(aid) = item.get("app_id").and_then(|v| v.as_u64()) else {
                    continue;
                };
                let payload = json!({
                    "tags": item.get("tags").cloned().unwrap_or_else(|| json!([])),
                    "series": item.get("series").and_then(|v| v.as_str()).unwrap_or(""),
                    "is_nsfw": item.get("is_nsfw").and_then(|v| v.as_bool()).unwrap_or(false),
                    "is_utility": item.get("is_utility").and_then(|v| v.as_bool()).unwrap_or(false),
                    "notes": item.get("notes").and_then(|v| v.as_str()).unwrap_or("MCP Agent 标注"),
                });
                cache_batch.push((aid, payload.clone()));
                if let Some(rec) = st.games.get_mut(&aid) {
                    apply_ai_payload(rec, &payload);
                    applied_ids.push(aid);
                } else {
                    skipped_ids.push(aid);
                }
            }
            if !st.games.is_empty() {
                let engine = CategorizationEngine::new(st.config.clone());
                st.plans = engine.categorize(&mut st.games);
            }
        }

        if !cache_batch.is_empty() {
            let _ = self.cache.set_many("ai", &cache_batch);
        }
        self.save_snapshot();

        let total_collections = self.state.read().unwrap().plans.len();
        Ok(json!({
            "applied_count": applied_ids.len(),
            "cached_count": cache_batch.len(),
            "applied_app_ids": applied_ids,
            "not_in_library_app_ids": skipped_ids,
            "total_collections": total_collections,
        }))
    }

    pub fn get_config(&self) -> AppConfig {
        self.state.read().unwrap().config.clone()
    }

    pub fn update_config_patch(&self, patch: &Value) -> Result<AppConfig> {
        let mut st = self.state.write().unwrap();
        let mut merged = serde_json::to_value(&st.config)?;
        if let (Some(base_obj), Some(patch_obj)) = (merged.as_object_mut(), patch.as_object()) {
            for (k, v) in patch_obj {
                if (k == "dimensions"
                    || k == "ai"
                    || k == "igdb"
                    || k == "open_wiki"
                    || k == "mcp"
                    || k == "sort_names")
                    && v.is_object()
                {
                    if let Some(sub_base) = base_obj.get_mut(k).and_then(|x| x.as_object_mut()) {
                        for (sk, sv) in v.as_object().unwrap() {
                            sub_base.insert(sk.clone(), sv.clone());
                        }
                        continue;
                    }
                }
                base_obj.insert(k.clone(), v.clone());
            }
        }
        let mut next_cfg: AppConfig = serde_json::from_value(merged)?;
        next_cfg.manual_add.retain(|_, v| !v.is_empty());
        next_cfg.manual_exclude.retain(|_, v| !v.is_empty());
        next_cfg
            .sort_names
            .custom_overrides
            .retain(|_, v| !v.trim().is_empty());
        save_config(&next_cfg, &self.config_path)?;
        st.config = next_cfg.clone();
        if !st.games.is_empty() {
            let engine = CategorizationEngine::new(st.config.clone());
            st.plans = engine.categorize_fast(&mut st.games, false);
        }
        Ok(next_cfg)
    }

    pub fn resolve_account(&self) -> Result<(PathBuf, SteamAccount)> {
        let cfg = self.get_config();
        let steam_path = detect_default_steam_path(&cfg.steam_path).ok_or_else(|| {
            anyhow!("未自动检测到 Steam 安装目录，请在设置或参数中指定 --steam-path。")
        })?;
        let accounts = discover_accounts(&steam_path);
        if accounts.is_empty() {
            return Err(anyhow!(
                "在 {} 下未找到任何 Steam 账号目录 (userdata)。",
                steam_path.display()
            ));
        }
        let target = cfg.steam_id64.trim();
        if !target.is_empty() {
            if let Some(found) = accounts
                .into_iter()
                .find(|a| a.steam_id64 == target || a.account_id.to_string() == target)
            {
                return Ok((steam_path, found));
            }
            return Err(anyhow!("未在本地找到指定的 Steam 账号: {}", target));
        }
        Ok((steam_path, accounts.into_iter().next().unwrap()))
    }

    pub async fn scan_and_enrich(
        &self,
        offline_only: bool,
        progress_cb: Option<ProgressCb>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Result<Value> {
        let (steam_path, account) = self.resolve_account()?;
        let cfg = self.get_config();
        let prev_app_ids: HashSet<u64> = {
            let st = self.state.read().unwrap();
            st.games.keys().copied().collect()
        };

        if let Some(cb) = &progress_cb {
            let label = if !account.persona_name.is_empty() {
                &account.persona_name
            } else {
                &account.steam_id64
            };
            cb("local", 0, 1, &format!("正在扫描本地 Steam 文件 ({})...", label));
        }

        let reader = LocalSteamReader::new(steam_path, account.clone());
        let (mut games, existing_cols, mut local_diag) = reader.read_all();

        if let Some(cb) = &progress_cb {
            cb("local", 1, 1, &format!("本地扫描完成，发现 {} 个项目", games.len()));
        }

        let enricher = LibraryEnricher::new(Arc::clone(&self.cache), cfg.clone());
        let remote_diag = if !offline_only {
            enricher
                .fetch_remote_library(
                    &mut games,
                    &account.steam_id64,
                    &cfg.steam_api_key,
                    progress_cb.as_ref(),
                )
                .await
        } else {
            json!({})
        };

        // Re-enrich newly discovered Web API apps from local appinfo.vdf!
        let remote_added = remote_diag
            .get("web_api_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            + remote_diag
                .get("public_xml_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
        if remote_added > 0 {
            let mut extra_warns = Vec::new();
            let total_appinfo = reader.enrich_from_appinfo(&mut games, &mut extra_warns);
            if let Some(sc) = local_diag
                .get_mut("source_counts")
                .and_then(|v| v.as_object_mut())
            {
                sc.insert("appinfo_enriched_total".to_string(), json!(total_appinfo));
            }
        }

        let enrich_diag = enricher
            .enrich_all(
                &mut games,
                progress_cb.as_ref(),
                cancel_flag.as_ref(),
                offline_only,
            )
            .await;

        let web_api_used = remote_diag
            .get("web_api_used")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let has_pkg_licenses = local_diag
            .pointer("/source_counts/packageinfo_licenses")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
            > 0;

        // Persist Web API owned AppIDs per account so subsequent Fast Offline Scans can still
        // accurately distinguish personally owned games vs. Steam Family shared licenses in `packageinfo.vdf`.
        let owned_kv_key = format!("owned_app_ids_{}", account.steam_id64);
        let has_ownership_truth = if web_api_used {
            let owned_list: Vec<u64> = games
                .values()
                .filter(|r| r.is_owned)
                .map(|r| r.app_id)
                .collect();
            if !owned_list.is_empty() {
                if let Ok(raw) = serde_json::to_string(&owned_list) {
                    let _ = self.cache.set_kv_raw(&owned_kv_key, &raw);
                }
            }
            true
        } else if let Some(raw) = self.cache.get_kv_raw(&owned_kv_key) {
            if let Ok(cached_owned) = serde_json::from_str::<Vec<u64>>(&raw) {
                let owned_set: HashSet<u64> = cached_owned.into_iter().collect();
                if !owned_set.is_empty() {
                    for (&aid, rec) in games.iter_mut() {
                        if owned_set.contains(&aid) {
                            rec.is_owned = true;
                        }
                    }
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };

        // Co-ownership promotion for multi-app paid packages (e.g. YOU DON'T KNOW JACK Classic Pack):
        // Valve's `GetOwnedGames` omits unplayed games lacking `common.community_hub_visible == 1`
        // (such as #260080). If another sibling inside the SAME paid permanent package is confirmed
        // `is_owned`, promote the hubless sibling to `is_owned = true`.
        if has_ownership_truth {
            if let Some(groups) = local_diag
                .get("paid_package_groups")
                .and_then(|v| v.as_array())
            {
                let mut promote_ids: Vec<u64> = Vec::new();
                for grp in groups {
                    let Some(arr) = grp.as_array() else {
                        continue;
                    };
                    let ids: Vec<u64> = arr.iter().filter_map(|v| v.as_u64()).collect();
                    let any_owned = ids
                        .iter()
                        .any(|aid| games.get(aid).map(|r| r.is_owned).unwrap_or(false));
                    if any_owned {
                        for &aid in &ids {
                            if let Some(rec) = games.get(&aid) {
                                if !rec.is_owned && !rec.has_community_hub {
                                    promote_ids.push(aid);
                                }
                            }
                        }
                    }
                }
                for aid in promote_ids {
                    if let Some(rec) = games.get_mut(&aid) {
                        rec.is_owned = true;
                    }
                }
            }
        }

        // Collect any master subscription AppIDs (e.g. EA Play `1289670`) detected either directly in
        // `packageinfo.vdf` OR via unowned `exfgls == 1` subscription titles (which Steam Families can
        // never share, proving the subscription existed locally even if its parent sub was purged).
        let mut detected_master_sub_apps: HashSet<u64> = local_diag
            .get("detected_master_sub_apps")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| v.as_u64()).collect())
            .unwrap_or_default();
        if has_ownership_truth {
            for rec in games.values() {
                if !rec.is_owned && rec.exclude_from_family_sharing {
                    if let Some(ms) = rec.master_sub_app_id {
                        detected_master_sub_apps.insert(ms);
                    }
                }
            }
        }

        // Post-enrichment Family Sharing accuracy pass (runs AFTER `is_free`, `app_type`, `is_delisted`,
        // `exfgls`, `master_sub_app_id`, `has_community_hub`, and `packageinfo.vdf` billing/license types):
        // 1. Non-games (Tools, Dedicated Servers, Editors, Modkits, Demos, Soundtracks), free items,
        //    owned games, and `common.exfgls == 1` games CANNOT be Steam Families shared games.
        // 2. Games belonging to a detected Master Subscription (e.g. expired EA Play vault `1289670`,
        //    including shut-down/retired EA titles whose `mastersubs_granting_app` was removed on shutdown
        //    like Rocket Arena #1233550) that are NOT owned are subscription remnants, NOT Family Shared.
        // 3. Games that ONLY came from FreeOnDemand / NoCost / AutoGrant / FreePromotion / `exfgls`
        //    packages (`has_paid_package == false`) are NOT Family Shared.
        // 4. Installed games with `appmanifest.LastOwner != current steam_id64` are explicitly confirmed shared.
        // 5. Uninstalled Steam Families games hold an active PAID permanent license (`has_paid_package == true`),
        //    have `has_community_hub == true` (so GetOwnedGames would have returned them if owned),
        //    are eligible (`!exclude_from_family_sharing && !is_free && !is_delisted && !is_hidden && real game`),
        //    and are absent from the current account's authoritative Web API owned set.
        let has_ea_play_detected = detected_master_sub_apps.contains(&1289670);
        let matches_detected_master_sub = |rec: &GameRecord| -> bool {
            if !has_ownership_truth || rec.is_owned {
                return false;
            }
            if rec
                .master_sub_app_id
                .map(|ms| detected_master_sub_apps.contains(&ms))
                .unwrap_or(false)
            {
                return true;
            }
            // Shut-down EA Play titles (e.g. Rocket Arena #1233550) have `mastersubs_granting_app`
            // stripped upon retirement, leaving `app_retired_publisher_request=1` + EA publisher.
            if has_ea_play_detected && rec.is_retired_by_publisher {
                let is_ea = rec
                    .publishers
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case("Electronic Arts"))
                    || rec.steam_franchises.iter().any(|f| {
                        f.eq_ignore_ascii_case("EA Originals") || f.eq_ignore_ascii_case("EA Play")
                    });
                if is_ea {
                    return true;
                }
            }
            false
        };
        let is_unowned_master_sub_remnant = |rec: &GameRecord| -> bool {
            matches_detected_master_sub(rec) && !rec.is_installed && !rec.is_hidden
        };

        for rec in games.values_mut() {
            if rec.is_non_steam
                || rec.is_free
                || rec.app_type != "game"
                || rec.is_owned
                || rec.exclude_from_family_sharing
                || crate::categorizer::detect_non_game_kind(rec).is_some()
            {
                rec.is_family_shared = false;
                continue;
            }
            let confirmed_last_owner = rec.is_installed
                && !rec.last_owner.is_empty()
                && !account.steam_id64.is_empty()
                && rec.last_owner != account.steam_id64;
            if confirmed_last_owner {
                rec.is_family_shared = true;
                continue;
            }
            if matches_detected_master_sub(rec) {
                rec.is_family_shared = false;
                continue;
            }
            if has_ownership_truth
                && rec.has_paid_package
                && rec.has_community_hub
                && !rec.is_delisted
                && !rec.is_hidden
            {
                rec.is_family_shared = true;
            } else {
                rec.is_family_shared = false;
            }
        }

        // Option A (enabled by default via `exclude_unowned_history`): prune unowned historical
        // localconfig-only entries (expired free weekends, removed demos, refunded titles, and
        // expired EA Play / Master Subscription vault leftovers) when authoritative ownership/license
        // sources (`steam_web_api` or `packageinfo.vdf`) are available.
        let mut unowned_history_filtered = 0usize;
        if cfg.exclude_unowned_history && (has_ownership_truth || has_pkg_licenses) {
            let before_hist = games.len();
            games.retain(|_, rec| {
                if is_unowned_master_sub_remnant(rec) {
                    return false;
                }
                rec.is_owned
                    || rec.is_installed
                    || rec.is_non_steam
                    || rec.is_hidden
                    || rec.is_family_shared
                    || rec
                        .sources
                        .iter()
                        .any(|s| s == "packageinfo.vdf" || s == "cloud_collection")
            });
            unowned_history_filtered = before_hist.saturating_sub(games.len());
        }

        // Prune dead ghost IDs left over in localconfig/sharedconfig (e.g. expired demos/DLCs/removed betas)
        // that are NOT owned via Web API, NOT licensed in packageinfo, NOT installed, NOT hidden,
        // have 0 playtime, and have no valid name / are pure DLC/config.
        let before_prune = games.len();
        games.retain(|_, rec| {
            if rec.is_non_steam
                || rec.is_installed
                || rec.is_hidden
                || rec.is_owned
                || rec.playtime_minutes > 0
                || rec.sources.iter().any(|s| s == "packageinfo.vdf" || s == "cloud_collection")
            {
                return true;
            }
            if matches!(rec.app_type.as_str(), "dlc" | "config" | "guide" | "advertising") {
                return false;
            }
            if rec.name.is_empty() && rec.localized_name.is_empty() {
                return false;
            }
            true
        });
        let ghosts_filtered = before_prune.saturating_sub(games.len());

        if let Some(cb) = &progress_cb {
            cb("categorize", 0, 1, "正在执行多维智能分类与系列聚合...");
        }

        let engine = CategorizationEngine::new(cfg);
        let plans = engine.categorize_fast(&mut games, false);

        let total_games = games.len();
        let total_collections = plans.len();
        let newly_added_app_ids: HashSet<u64> = if prev_app_ids.is_empty() {
            HashSet::new()
        } else {
            games
                .keys()
                .copied()
                .filter(|id| !prev_app_ids.contains(id))
                .collect()
        };
        let newly_added_count = newly_added_app_ids.len();
        let diagnostics = json!({
            "account": account,
            "local": local_diag,
            "remote": remote_diag,
            "enrich": enrich_diag,
            "ghosts_filtered": ghosts_filtered,
            "unowned_history_filtered": unowned_history_filtered,
            "newly_added_count": newly_added_count,
            "total_games": total_games,
            "total_collections": total_collections,
        });

        {
            let mut st = self.state.write().unwrap();
            st.games = games;
            st.existing_collections = existing_cols;
            st.plans = plans;
            st.last_diagnostics = diagnostics.clone();
            st.newly_added_app_ids = newly_added_app_ids;
        }
        self.save_snapshot();

        if let Some(cb) = &progress_cb {
            cb(
                "done",
                1,
                1,
                &format!("完成！共读取 {} 个项目，生成 {} 个分类。", total_games, total_collections),
            );
        }

        Ok(diagnostics)
    }

    pub async fn run_igdb_only(
        &self,
        progress_cb: Option<ProgressCb>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Result<Value> {
        let (cfg, mut games) = {
            let st = self.state.read().unwrap();
            if st.games.is_empty() {
                return Err(anyhow!("请先扫描游戏库再拉取 IGDB 元数据。"));
            }
            if st.config.igdb.client_id.trim().is_empty()
                || st.config.igdb.client_secret.trim().is_empty()
            {
                return Err(anyhow!("请先填写 Twitch Client ID 与 Client Secret。"));
            }
            (st.config.clone(), st.games.clone())
        };

        let enricher = LibraryEnricher::new(Arc::clone(&self.cache), cfg.clone());
        let mut warnings = Vec::new();
        let count = enricher
            .enrich_with_igdb(
                &mut games,
                &cfg.igdb,
                progress_cb.as_ref(),
                cancel_flag.as_ref(),
                &mut warnings,
            )
            .await;

        let engine = CategorizationEngine::new(cfg);
        let plans = engine.categorize_fast(&mut games, false);
        let total_collections = plans.len();

        {
            let mut st = self.state.write().unwrap();
            st.games = games;
            st.plans = plans;
        }
        self.save_snapshot();

        Ok(json!({
            "igdb_enriched": count,
            "warnings": warnings,
            "total_collections": total_collections,
        }))
    }

    pub async fn run_wiki_only(
        &self,
        progress_cb: Option<ProgressCb>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Result<Value> {
        let (cfg, mut games) = {
            let st = self.state.read().unwrap();
            if st.games.is_empty() {
                return Err(anyhow!("请先扫描游戏库再拉取 Wikidata / PCGamingWiki 元数据。"));
            }
            (st.config.clone(), st.games.clone())
        };

        let enricher = LibraryEnricher::new(Arc::clone(&self.cache), cfg.clone());
        let mut warnings = Vec::new();
        let mut wiki_cfg = cfg.open_wiki.clone();
        if !wiki_cfg.use_wikidata && !wiki_cfg.use_pcgamingwiki && !wiki_cfg.use_vndb {
            wiki_cfg.use_wikidata = true;
            wiki_cfg.use_pcgamingwiki = true;
            wiki_cfg.use_vndb = true;
        }
        let count = if wiki_cfg.use_wikidata || wiki_cfg.use_pcgamingwiki {
            enricher
                .enrich_with_open_wiki(
                    &mut games,
                    &wiki_cfg,
                    progress_cb.as_ref(),
                    cancel_flag.as_ref(),
                    &mut warnings,
                )
                .await
        } else {
            0
        };
        let vndb_count = if wiki_cfg.use_vndb {
            enricher
                .enrich_with_vndb(
                    &mut games,
                    progress_cb.as_ref(),
                    cancel_flag.as_ref(),
                    &mut warnings,
                )
                .await
        } else {
            0
        };

        let engine = CategorizationEngine::new(cfg);
        let plans = engine.categorize_fast(&mut games, false);
        let total_collections = plans.len();

        {
            let mut st = self.state.write().unwrap();
            st.games = games;
            st.plans = plans;
        }
        self.save_snapshot();

        Ok(json!({
            "wiki_enriched": count,
            "vndb_enriched": vndb_count,
            "warnings": warnings,
            "total_collections": total_collections,
        }))
    }

    pub async fn run_ai_fallback_only(
        &self,
        progress_cb: Option<ProgressCb>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Result<Value> {
        let (cfg, mut games) = {
            let st = self.state.read().unwrap();
            if st.games.is_empty() {
                return Err(anyhow!("请先扫描游戏库再运行 AI 分类。"));
            }
            if st.config.ai.api_key.trim().is_empty() {
                return Err(anyhow!("请先配置 AI 接口的 API Key。"));
            }
            (st.config.clone(), st.games.clone())
        };

        let enricher = LibraryEnricher::new(Arc::clone(&self.cache), cfg.clone());
        let mut warnings = Vec::new();
        let count = enricher
            .enrich_with_ai(
                &mut games,
                &cfg.ai,
                progress_cb.as_ref(),
                cancel_flag.as_ref(),
                &mut warnings,
            )
            .await;

        let engine = CategorizationEngine::new(cfg);
        let plans = engine.categorize_fast(&mut games, false);
        let total_collections = plans.len();

        {
            let mut st = self.state.write().unwrap();
            st.games = games;
            st.plans = plans;
        }
        self.save_snapshot();

        Ok(json!({
            "ai_enriched": count,
            "warnings": warnings,
            "total_collections": total_collections,
        }))
    }

    pub fn recategorize(&self) -> usize {
        let mut st = self.state.write().unwrap();
        let engine = CategorizationEngine::new(st.config.clone());
        st.plans = engine.categorize(&mut st.games);
        st.plans.len()
    }

    pub fn library_payload(&self) -> Value {
        let st = self.state.read().unwrap();
        let mut games_vec: Vec<&GameRecord> = st.games.values().collect();
        games_vec.sort_by(|a, b| {
            b.playtime_minutes
                .cmp(&a.playtime_minutes)
                .then_with(|| a.display_name().to_lowercase().cmp(&b.display_name().to_lowercase()))
        });

        let stats = json!({
            "total": st.games.len(),
            "visible_games": st.games.values().filter(|g| g.app_type == "game" && !g.is_hidden && !g.is_non_steam).count(),
            "soundtracks": st.games.values().filter(|g| g.app_type == "music").count(),
            "software_tools": st.games.values().filter(|g| matches!(g.app_type.as_str(), "application" | "tool")).count(),
            "installed": st.games.values().filter(|g| g.is_installed).count(),
            "unplayed": st.games.values().filter(|g| g.playtime_minutes == 0 && g.app_type == "game" && !g.is_hidden).count(),
            "delisted": st.games.values().filter(|g| g.is_delisted).count(),
            "family_shared": st.games.values().filter(|g| g.is_family_shared).count(),
            "non_steam": st.games.values().filter(|g| g.is_non_steam).count(),
            "hidden": st.games.values().filter(|g| g.is_hidden).count(),
            "chinese": st.games.values().filter(|g| g.has_chinese()).count(),
            "perfect_achievements": st.games.values().filter(|g| g.is_perfect_achievements()).count(),
            "newly_added": st.newly_added_app_ids.len(),
            "collections_count": st.plans.len(),
        });

        json!({
            "stats": stats,
            "collections": st.plans.iter().map(|p| p.to_api_json()).collect::<Vec<_>>(),
            "games": games_vec.into_iter().map(|g| g.to_api_json()).collect::<Vec<_>>(),
            "diagnostics": st.last_diagnostics,
        })
    }

    fn get_writer(&self) -> Result<SteamCollectionWriter> {
        let (steam_path, account) = self.resolve_account()?;
        let userdata_dir = if !account.userdata_path.is_empty() {
            PathBuf::from(&account.userdata_path)
        } else {
            steam_path.join("userdata").join(account.account_id.to_string())
        };
        Ok(SteamCollectionWriter::new(
            &userdata_dir,
            &self.backup_root,
            account.account_id,
        ))
    }

    pub fn preview_sort_names(&self, clear_managed_only: bool) -> Result<Value> {
        let writer = self.get_writer()?;
        let (games, sort_cfg) = {
            let st = self.state.read().unwrap();
            (st.games.clone(), st.config.sort_names.clone())
        };
        writer.preview_sort_names_diff(&games, &sort_cfg, clear_managed_only)
    }

    pub fn apply_sort_names(&self, force: bool, clear_managed_only: bool) -> Result<Value> {
        self.apply_sort_names_with_sync(force, clear_managed_only, false)
    }

    pub fn apply_sort_names_with_sync(
        &self,
        force: bool,
        clear_managed_only: bool,
        sync_to_cloud: bool,
    ) -> Result<Value> {
        let writer = self.get_writer()?;
        let (games, sort_cfg) = {
            let st = self.state.read().unwrap();
            (st.games.clone(), st.config.sort_names.clone())
        };
        let (result, next_managed) = writer.apply_sort_names_with_sync(
            &games,
            &sort_cfg,
            force,
            clear_managed_only,
            sync_to_cloud,
        )?;

        // Persist updated managed_app_ids and refresh in-memory `steam_sort_as`
        let fresh_sa = crate::local_reader::parse_cloud_sort_names(&writer.cloud_ns3_path)
            .map(|(m, _)| m)
            .unwrap_or_default();
        {
            let mut st = self.state.write().unwrap();
            st.config.sort_names.managed_app_ids = next_managed;
            let _ = save_config(&st.config, &self.config_path);
            for rec in st.games.values_mut() {
                rec.steam_sort_as = fresh_sa.get(&rec.app_id).cloned().unwrap_or_default();
            }
        }
        self.save_snapshot();
        Ok(result)
    }

    pub fn preview_diff(&self, replace_manual: bool) -> Result<Value> {
        let writer = self.get_writer()?;
        let plans = self.state.read().unwrap().plans.clone();
        writer.preview_diff(&plans, replace_manual)
    }

    pub fn apply_to_steam(&self, replace_manual: bool, force: bool) -> Result<Value> {
        self.apply_to_steam_checked_with_sync(replace_manual, force, false, None)
    }

    pub fn apply_to_steam_with_sync(
        &self,
        replace_manual: bool,
        force: bool,
        sync_to_cloud: bool,
    ) -> Result<Value> {
        self.apply_to_steam_checked_with_sync(replace_manual, force, sync_to_cloud, None)
    }

    pub fn apply_to_steam_checked(
        &self,
        replace_manual: bool,
        force: bool,
        expected_plan_hash: Option<&str>,
    ) -> Result<Value> {
        self.apply_to_steam_checked_with_sync(replace_manual, force, false, expected_plan_hash)
    }

    pub fn apply_to_steam_checked_with_sync(
        &self,
        replace_manual: bool,
        force: bool,
        sync_to_cloud: bool,
        expected_plan_hash: Option<&str>,
    ) -> Result<Value> {
        let writer = self.get_writer()?;
        let plans = self.state.read().unwrap().plans.clone();
        writer.apply_with_hash_and_sync(
            &plans,
            replace_manual,
            force,
            sync_to_cloud,
            expected_plan_hash,
            "apply",
        )
    }

    /// Run quantitative quality audit (Jaccard overlap, bloat, fragments, oversized genres)
    /// over the currently loaded library and planned collections.
    pub fn audit_collection_quality(
        &self,
        dimension_filter: Option<&str>,
        overlap_threshold: f64,
        fragment_max_count: usize,
    ) -> QualityAuditReport {
        let st = self.state.read().unwrap();
        audit_collection_quality(
            &st.games,
            &st.plans,
            dimension_filter,
            overlap_threshold,
            fragment_max_count,
        )
    }

    pub fn clear_managed_in_steam(&self, force: bool) -> Result<Value> {
        self.clear_managed_in_steam_with_sync(force, false)
    }

    pub fn clear_managed_in_steam_with_sync(
        &self,
        force: bool,
        sync_to_cloud: bool,
    ) -> Result<Value> {
        let writer = self.get_writer()?;
        writer.clear_managed_with_sync(force, sync_to_cloud)
    }

    pub fn list_backups(&self) -> Vec<Value> {
        self.get_writer()
            .map(|w| w.list_backups())
            .unwrap_or_default()
    }

    pub fn current_user_backup_dir(&self) -> PathBuf {
        let dir = self
            .get_writer()
            .map(|w| w.backup_dir)
            .unwrap_or_else(|_| self.backup_root.clone());
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    pub fn delete_backup(&self, backup_id: &str) -> Result<Value> {
        let writer = self.get_writer()?;
        writer.delete_backup(backup_id)
    }

    pub fn rollback_backup(&self, backup_id: &str, force: bool) -> Result<Value> {
        self.rollback_backup_with_sync(backup_id, force, false)
    }

    pub fn rollback_backup_with_sync(
        &self,
        backup_id: &str,
        force: bool,
        sync_to_cloud: bool,
    ) -> Result<Value> {
        let writer = self.get_writer()?;
        writer.rollback_with_sync(backup_id, force, sync_to_cloud)
    }

    /// Clear all local metadata caches (SQLite store/Wiki/IGDB/reviews/achievements/SteamSpy/AI)
    /// and downloaded localized cover artwork cache while preserving config, manual rules & backups.
    pub fn clear_all_caches(&self) -> Result<Value> {
        let deleted_rows = self.cache.clear_source(None)?;
        let artwork_dir = self.data_dir.join("artwork_cache");
        let artwork_cleared = if artwork_dir.exists() {
            std::fs::remove_dir_all(&artwork_dir).is_ok()
        } else {
            false
        };
        Ok(json!({
            "deleted_metadata_rows": deleted_rows,
            "artwork_cache_cleared": artwork_cleared,
        }))
    }

    pub fn export_reports(&self, fmt: &str, output_path: Option<&Path>) -> Result<PathBuf> {
        let st = self.state.read().unwrap();
        if fmt == "json" {
            let target = output_path
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| self.data_dir.join("steamfolio_collections.json"));
            export_report_json(&st.games, &st.plans, &target)
        } else {
            let target = output_path
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| self.data_dir.join("steamfolio_collections.md"));
            export_report_markdown(&st.games, &st.plans, &target)
        }
    }

    /// Import shared collections from a `.json` or `.md` file:
    /// Replaces current planned collections with the imported collections, matches each AppID against
    /// the current user's owned library, and places any owned games not present in the imported file
    /// into an explicit uncategorized (`待分类`) collection.
    pub fn import_collections_from_file(&self, path: &Path) -> Result<Value> {
        let (fmt, imported) = parse_imported_collections(path)?;
        let source_file = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("imported")
            .to_string();

        let (matched_games, unmatched_games, imported_collections, skipped_empty_collections) = {
            let mut st = self.state.write().unwrap();
            if st.games.is_empty() {
                return Err(anyhow!("当前尚未扫描 Steam 游戏库，请先扫描游戏库后再导入分类文件"));
            }

            let cfg = st.config.clone();
            let owned_ids: std::collections::HashSet<u64> = st.games.keys().copied().collect();
            for rec in st.games.values_mut() {
                rec.assigned_categories.clear();
                rec.category_reasons.clear();
            }

            let mut matched_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();
            let mut by_name: BTreeMap<String, CollectionPlan> = BTreeMap::new();
            let mut skipped_empty: usize = 0;

            for col in imported {
                let mut matched_app_ids: Vec<u64> = col
                    .app_ids
                    .into_iter()
                    .filter(|aid| owned_ids.contains(aid))
                    .collect();
                matched_app_ids.sort_unstable();
                matched_app_ids.dedup();
                if matched_app_ids.is_empty() {
                    skipped_empty += 1;
                    continue;
                }

                let reason = format!("来自导入分类文件「{}」", source_file);
                for &aid in &matched_app_ids {
                    matched_ids.insert(aid);
                    if let Some(rec) = st.games.get_mut(&aid) {
                        if !rec.assigned_categories.contains(&col.name) {
                            rec.assigned_categories.push(col.name.clone());
                        }
                        rec.category_reasons
                            .entry(col.name.clone())
                            .or_insert_with(|| reason.clone());
                    }
                }

                let entry = by_name.entry(col.name.clone()).or_insert_with(|| CollectionPlan {
                    collection_id: col.collection_id,
                    name: col.name,
                    dimension: col.dimension,
                    app_ids: Vec::new(),
                    description: reason,
                });
                entry.app_ids.extend(matched_app_ids);
                entry.app_ids.sort_unstable();
                entry.app_ids.dedup();
            }

            // Place all owned games not present in the imported file into `待分类`
            let mut unmatched_app_ids: Vec<u64> = st
                .games
                .keys()
                .copied()
                .filter(|aid| !matched_ids.contains(aid))
                .collect();
            unmatched_app_ids.sort_unstable();

            let unmatched_count = unmatched_app_ids.len();
            if !unmatched_app_ids.is_empty() {
                let enabled_order = enabled_dimension_order(&cfg);
                let bucket_name = format_category_name_ordered(
                    "special",
                    "import_uncategorized",
                    "待分类 / 导入未匹配",
                    &cfg.naming_style,
                    &enabled_order,
                    cfg.sub_item_logical_order,
                );
                let bucket_id = make_collection_id("special", "import_uncategorized");
                let reason = format!("导入文件「{}」中未包含此 AppID，已归入待分类", source_file);
                for &aid in &unmatched_app_ids {
                    if let Some(rec) = st.games.get_mut(&aid) {
                        if !rec.assigned_categories.contains(&bucket_name) {
                            rec.assigned_categories.push(bucket_name.clone());
                        }
                        rec.category_reasons
                            .insert(bucket_name.clone(), reason.clone());
                    }
                }
                by_name.insert(
                    bucket_name.clone(),
                    CollectionPlan {
                        collection_id: bucket_id,
                        name: bucket_name,
                        dimension: "special".to_string(),
                        app_ids: unmatched_app_ids,
                        description: reason,
                    },
                );
            }

            let mut new_plans: Vec<CollectionPlan> = by_name.into_values().collect();
            new_plans.sort_by(|a, b| steam_collection_cmp(&a.name, &b.name));
            let col_count = new_plans.len();
            st.plans = new_plans;
            (matched_ids.len(), unmatched_count, col_count, skipped_empty)
        };

        self.save_snapshot();

        Ok(json!({
            "format": fmt,
            "source_file": source_file,
            "imported_collections": imported_collections,
            "matched_games": matched_games,
            "unmatched_games": unmatched_games,
            "skipped_empty_collections": skipped_empty_collections,
        }))
    }
}
