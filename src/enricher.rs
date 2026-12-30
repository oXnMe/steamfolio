//! Async network metadata enrichers: Steam Web API, Community XML, Store API, Reviews, SteamSpy, and AI fallback.

use crate::cache::MetadataCache;
use crate::models::{AIConfig, AppConfig, GameRecord, IgdbConfig, OpenWikiConfig};
use crate::steam_tags::{resolve_tag_id, resolve_tag_id_with_extra};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Datelike};
use regex::Regex;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::sleep;

pub type ProgressCb = Arc<dyn Fn(&str, usize, usize, &str) + Send + Sync>;

const CACHE_TTL_STORE: i64 = 14 * 86400;
const CACHE_TTL_STEAMCMD: i64 = 30 * 86400;
const CACHE_TTL_POPULARTAGS: i64 = 30 * 86400;
const CACHE_TTL_REVIEWS: i64 = 7 * 86400;
const CACHE_TTL_STEAMSPY: i64 = 14 * 86400;
const CACHE_TTL_ACHIEVEMENTS: i64 = 3 * 86400;
const CACHE_TTL_IGDB: i64 = 30 * 86400;
const CACHE_TTL_WIKI: i64 = 30 * 86400;
const CACHE_TTL_VNDB: i64 = 30 * 86400;
const CACHE_TTL_AI: i64 = 90 * 86400;

const USER_AGENT: &str = "steam-cate-rs/1.0 (+https://github.com/steam-cate)";

pub fn parse_release_year(date_str: &str) -> Option<i32> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"\b(19[789]\d|20[0-3]\d)\b").unwrap());
    re.find(date_str).and_then(|m| m.as_str().parse::<i32>().ok())
}

pub fn strip_html_tags(text: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    re.replace_all(text, " ").trim().to_string()
}

pub fn format_reqwest_error(err: &reqwest::Error, redact_key: &str) -> String {
    let mut parts = vec![err.to_string()];
    let mut cur: Option<&dyn std::error::Error> = std::error::Error::source(err);
    while let Some(src) = cur {
        parts.push(src.to_string());
        cur = src.source();
    }
    let mut joined = parts.join(" -> ");
    if !redact_key.is_empty() {
        joined = joined.replace(redact_key, "***");
    }
    joined
}

pub fn build_http_client(proxy_url: &str, timeout_secs: u64) -> Client {
    let mut builder = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(timeout_secs));
    let trimmed = proxy_url.trim();
    if !trimmed.is_empty() {
        if let Ok(p) = reqwest::Proxy::all(trimmed) {
            builder = builder.proxy(p);
        }
    }
    builder.build().unwrap_or_else(|_| Client::new())
}

pub struct LibraryEnricher {
    client: Client,
    cache: Arc<MetadataCache>,
    config: AppConfig,
}

impl LibraryEnricher {
    pub fn new(cache: Arc<MetadataCache>, config: AppConfig) -> Self {
        let client = build_http_client(&config.proxy_url, 25);
        Self {
            client,
            cache,
            config,
        }
    }

    async fn get_text_with_retry(&self, url: &str, retries: usize) -> Result<(u16, String)> {
        let mut last_err = None;
        for attempt in 0..=retries {
            match self.client.get(url).send().await {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    if status == 429 && attempt < retries {
                        sleep(Duration::from_secs(8 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    if (500..600).contains(&status) && attempt < retries {
                        sleep(Duration::from_secs(2 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    let text = resp.text().await.unwrap_or_default();
                    return Ok((status, text));
                }
                Err(e) => {
                    last_err = Some(format_reqwest_error(&e, &self.config.steam_api_key));
                    if attempt < retries {
                        sleep(Duration::from_millis(1500 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(anyhow!(
            "HTTP 请求失败: {}",
            last_err.unwrap_or_else(|| "unknown error".into())
        ))
    }

    pub async fn fetch_remote_library(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        steam_id64: &str,
        api_key: &str,
        progress_cb: Option<&ProgressCb>,
    ) -> Value {
        let mut web_api_used = false;
        let mut web_api_count = 0usize;
        let mut public_xml_used = false;
        let mut public_xml_count = 0usize;
        let mut warnings: Vec<String> = Vec::new();

        if steam_id64.trim().is_empty() {
            warnings.push("未提供 SteamID64，跳过在线游戏库拉取。".to_string());
            return json!({
                "web_api_used": false,
                "web_api_count": 0,
                "public_xml_used": false,
                "public_xml_count": 0,
                "warnings": warnings,
            });
        }

        let mut owned_ids: HashSet<u64> = HashSet::new();

        if !api_key.trim().is_empty() {
            if let Some(cb) = progress_cb {
                cb("remote_library", 0, 2, "正在通过 Steam Web API 获取完整游戏库...");
            }
            match self.fetch_owned_games_web_api(steam_id64, api_key).await {
                Ok(owned_list) => {
                    web_api_used = true;
                    web_api_count = owned_list.len();
                    for item in owned_list {
                        let Some(aid) = item.get("appid").and_then(|v| v.as_u64()) else {
                            continue;
                        };
                        owned_ids.insert(aid);
                        let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
                        rec.is_owned = true;
                        rec.add_source("steam_web_api");
                        if rec.name.is_empty() {
                            if let Some(n) = item.get("name").and_then(|v| v.as_str()) {
                                rec.name = n.to_string();
                            }
                        }
                        if let Some(pt) = item.get("playtime_forever").and_then(|v| v.as_u64()) {
                            rec.playtime_minutes = rec.playtime_minutes.max(pt);
                        }
                        if let Some(pt2w) = item.get("playtime_2weeks").and_then(|v| v.as_u64()) {
                            rec.playtime_2weeks_minutes = rec.playtime_2weeks_minutes.max(pt2w);
                        }
                        if let Some(lp) = item.get("rtime_last_played").and_then(|v| v.as_i64()) {
                            if lp > 0 {
                                rec.last_played = rec.last_played.max(lp);
                            }
                        }
                    }

                    if let Some(cb) = progress_cb {
                        cb("remote_library", 1, 2, "正在获取近期游玩记录...");
                    }
                    if let Ok(recent_list) = self.fetch_recent_games_web_api(steam_id64, api_key).await
                    {
                        for item in recent_list {
                            let Some(aid) = item.get("appid").and_then(|v| v.as_u64()) else {
                                continue;
                            };
                            let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
                            rec.add_source("steam_web_api_recent");
                            if rec.name.is_empty() {
                                if let Some(n) = item.get("name").and_then(|v| v.as_str()) {
                                    rec.name = n.to_string();
                                }
                            }
                            if let Some(pt) = item.get("playtime_forever").and_then(|v| v.as_u64())
                            {
                                rec.playtime_minutes = rec.playtime_minutes.max(pt);
                            }
                            if let Some(pt2w) = item.get("playtime_2weeks").and_then(|v| v.as_u64())
                            {
                                rec.playtime_2weeks_minutes = rec.playtime_2weeks_minutes.max(pt2w);
                            }
                        }
                    }

                    if let Some(cb) = progress_cb {
                        cb(
                            "remote_library",
                            2,
                            2,
                            &format!("Steam Web API 获取完成，共 {} 款拥有游戏", web_api_count),
                        );
                    }
                }
                Err(e) => warnings.push(format!("Steam Web API 请求失败: {}", e)),
            }
        }

        if !web_api_used {
            if let Some(cb) = progress_cb {
                cb("remote_library", 0, 1, "未配置 API Key，尝试读取公开社区游戏列表...");
            }
            match self.fetch_owned_games_public_xml(steam_id64).await {
                Ok(list) if !list.is_empty() => {
                    public_xml_used = true;
                    public_xml_count = list.len();
                    for (aid, name, mins) in list {
                        let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
                        rec.is_owned = true;
                        rec.add_source("steamcommunity_xml");
                        if rec.name.is_empty() && !name.is_empty() {
                            rec.name = name;
                        }
                        if mins > 0 {
                            rec.playtime_minutes = rec.playtime_minutes.max(mins);
                        }
                    }
                    if let Some(cb) = progress_cb {
                        cb(
                            "remote_library",
                            1,
                            1,
                            &format!("公开社区游戏列表获取成功，共 {} 款", public_xml_count),
                        );
                    }
                }
                Ok(_) => warnings.push(
                    "公开社区游戏列表为空（可能是游戏详情未公开）。建议填入 Steam Web API Key 以获取 100% 完整游戏库。"
                        .to_string(),
                ),
                Err(e) => warnings.push(format!("公开社区列表读取失败: {}", e)),
            }
        }

        json!({
            "web_api_used": web_api_used,
            "web_api_count": web_api_count,
            "public_xml_used": public_xml_used,
            "public_xml_count": public_xml_count,
            "warnings": warnings,
        })
    }

    async fn fetch_owned_games_web_api(&self, steam_id64: &str, api_key: &str) -> Result<Vec<Value>> {
        let url = format!(
            "https://api.steampowered.com/IPlayerService/GetOwnedGames/v1/?key={}&steamid={}&include_appinfo=1&include_played_free_games=1&include_free_sub=1&skip_unvetted_apps=0&format=json",
            urlencoding::encode(api_key),
            urlencoding::encode(steam_id64),
        );
        let (status, body) = self.get_text_with_retry(&url, 2).await?;
        if status != 200 {
            return Err(anyhow!("HTTP {}: {}", status, &body[..body.len().min(200)]));
        }
        let parsed: Value = serde_json::from_str(&body)?;
        Ok(parsed
            .pointer("/response/games")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }

    async fn fetch_recent_games_web_api(&self, steam_id64: &str, api_key: &str) -> Result<Vec<Value>> {
        let url = format!(
            "https://api.steampowered.com/IPlayerService/GetRecentlyPlayedGames/v1/?key={}&steamid={}&count=100&format=json",
            urlencoding::encode(api_key),
            urlencoding::encode(steam_id64),
        );
        let (status, body) = self.get_text_with_retry(&url, 1).await?;
        if status != 200 {
            return Ok(Vec::new());
        }
        let parsed: Value = serde_json::from_str(&body)?;
        Ok(parsed
            .pointer("/response/games")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }

    async fn fetch_owned_games_public_xml(
        &self,
        steam_id64: &str,
    ) -> Result<Vec<(u64, String, u64)>> {
        let url = format!(
            "https://steamcommunity.com/profiles/{}/games?tab=all&xml=1",
            urlencoding::encode(steam_id64)
        );
        let (status, body) = self.get_text_with_retry(&url, 1).await?;
        if status != 200 || !body.contains("<gamesList>") {
            return Ok(Vec::new());
        }

        static GAME_RE: OnceLock<Regex> = OnceLock::new();
        static AID_RE: OnceLock<Regex> = OnceLock::new();
        static NAME_RE: OnceLock<Regex> = OnceLock::new();
        static HRS_RE: OnceLock<Regex> = OnceLock::new();

        let game_re = GAME_RE.get_or_init(|| Regex::new(r"(?s)<game>(.*?)</game>").unwrap());
        let aid_re = AID_RE.get_or_init(|| Regex::new(r"<appID>(\d+)</appID>").unwrap());
        let name_re = NAME_RE.get_or_init(|| {
            Regex::new(r"(?s)<name>(?:<!\[CDATA\[)?(.*?)(?:\]\]>)?</name>").unwrap()
        });
        let hrs_re = HRS_RE.get_or_init(|| {
            Regex::new(r"<hoursOnRecord>([\d,\.]+)</hoursOnRecord>").unwrap()
        });

        let mut results = Vec::new();
        for cap in game_re.captures_iter(&body) {
            let block = &cap[1];
            let Some(aid) = aid_re
                .captures(block)
                .and_then(|c| c[1].parse::<u64>().ok())
            else {
                continue;
            };
            let name = name_re
                .captures(block)
                .map(|c| c[1].trim().to_string())
                .unwrap_or_default();
            let mins = hrs_re
                .captures(block)
                .and_then(|c| c[1].replace(',', "").parse::<f64>().ok())
                .map(|h| (h * 60.0) as u64)
                .unwrap_or(0);
            results.push((aid, name, mins));
        }
        Ok(results)
    }

    pub async fn enrich_all(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        progress_cb: Option<&ProgressCb>,
        cancel_flag: Option<&Arc<AtomicBool>>,
        offline_only: bool,
    ) -> Value {
        let mut store_cached = 0usize;
        let mut store_fetched = 0usize;
        let mut store_delisted = 0usize;
        let mut steamcmd_cached = 0usize;
        let mut steamcmd_fetched = 0usize;
        let mut steamspy_cached = 0usize;
        let mut steamspy_fetched = 0usize;
        let mut reviews_cached = 0usize;
        let mut reviews_fetched = 0usize;
        let mut achievements_fetched = 0usize;
        let mut igdb_cached = 0usize;
        let mut igdb_fetched = 0usize;
        let mut wiki_cached = 0usize;
        let mut wiki_fetched = 0usize;
        let mut vndb_cached = 0usize;
        let mut vndb_fetched = 0usize;
        let mut ai_cached = 0usize;
        let mut ai_fetched = 0usize;
        let mut warnings: Vec<String> = Vec::new();

        let all_ids: Vec<u64> = games.keys().copied().collect();
        let browse_key = store_browse_cache_key(&self.config.language);
        let mut browse_cache = self
            .cache
            .get_many(&browse_key, &all_ids, Some(CACHE_TTL_STORE));
        // Migrate legacy asset-less `store_browse` entries seamlessly when `schinese` is selected:
        // only reuse a legacy entry if it already carries `assets` (or is marked `_delisted`).
        if browse_key == "store_browse_schinese" {
            let missing_ids: Vec<u64> = all_ids
                .iter()
                .copied()
                .filter(|id| !browse_cache.contains_key(id))
                .collect();
            if !missing_ids.is_empty() {
                let legacy = self
                    .cache
                    .get_many("store_browse", &missing_ids, Some(CACHE_TTL_STORE));
                for (aid, val) in legacy {
                    let has_assets = val.get("assets").is_some()
                        || val.get("_delisted").and_then(|v| v.as_bool()).unwrap_or(false);
                    if has_assets {
                        browse_cache.insert(aid, val);
                    }
                }
            }
        }
        let store_cache = self.cache.get_many("store", &all_ids, Some(CACHE_TTL_STORE));
        let steamcmd_cache = self
            .cache
            .get_many("steamcmd", &all_ids, Some(CACHE_TTL_STEAMCMD));
        let spy_cache = self.cache.get_many("steamspy", &all_ids, Some(CACHE_TTL_STEAMSPY));
        let rev_cache = self.cache.get_many("reviews", &all_ids, Some(CACHE_TTL_REVIEWS));
        let ach_cache = self
            .cache
            .get_many("achievements", &all_ids, Some(CACHE_TTL_ACHIEVEMENTS));
        let wiki_cache = self.cache.get_many("wiki", &all_ids, Some(CACHE_TTL_WIKI));
        let vndb_cache = self.cache.get_many("vndb", &all_ids, Some(CACHE_TTL_VNDB));
        let igdb_cache = self.cache.get_many("igdb", &all_ids, Some(CACHE_TTL_IGDB));
        let ai_cache = self.cache.get_many("ai", &all_ids, Some(CACHE_TTL_AI));

        let mut extra_tag_map = self.load_cached_populartags();
        if !offline_only && extra_tag_map.is_empty() {
            if let Ok(fetched_map) = self.fetch_and_cache_populartags().await {
                extra_tag_map = fetched_map;
            }
        }
        let extra_tags_opt = (!extra_tag_map.is_empty()).then_some(&extra_tag_map);

        for rec in games.values_mut() {
            if let Some(p) = browse_cache.get(&rec.app_id) {
                apply_store_browse_item(rec, p);
                store_cached += 1;
            } else if let Some(p) = store_cache.get(&rec.app_id) {
                apply_store_payload(rec, p);
                store_cached += 1;
            }
            if let Some(p) = steamcmd_cache.get(&rec.app_id) {
                apply_steamcmd_payload(rec, p, extra_tags_opt);
                steamcmd_cached += 1;
            }
            if let Some(p) = spy_cache.get(&rec.app_id) {
                apply_steamspy_payload(rec, p);
                steamspy_cached += 1;
            }
            if let Some(p) = rev_cache.get(&rec.app_id) {
                apply_reviews_payload(rec, p);
                reviews_cached += 1;
            }
            if let Some(p) = ach_cache.get(&rec.app_id) {
                apply_achievements_payload(rec, p);
            }
            if let Some(p) = wiki_cache.get(&rec.app_id) {
                apply_wiki_payload(rec, p);
                wiki_cached += 1;
            }
            if let Some(p) = vndb_cache.get(&rec.app_id) {
                apply_vndb_payload(rec, p);
                vndb_cached += 1;
            }
            if let Some(p) = igdb_cache.get(&rec.app_id) {
                apply_igdb_payload(rec, p);
                igdb_cached += 1;
            }
            if let Some(p) = ai_cache.get(&rec.app_id) {
                apply_ai_payload(rec, p);
                ai_cached += 1;
            }
            if let Some(extra) = extra_tags_opt {
                backfill_unresolved_tag_ids(rec, extra);
            }
        }

        if offline_only {
            return json!({
                "store_cached": store_cached,
                "store_fetched": 0,
                "store_delisted": 0,
                "steamcmd_cached": steamcmd_cached,
                "steamcmd_fetched": 0,
                "steamspy_cached": steamspy_cached,
                "steamspy_fetched": 0,
                "reviews_cached": reviews_cached,
                "reviews_fetched": 0,
                "achievements_fetched": 0,
                "wiki_cached": wiki_cached,
                "wiki_fetched": 0,
                "vndb_cached": vndb_cached,
                "vndb_fetched": 0,
                "igdb_cached": igdb_cached,
                "igdb_fetched": 0,
                "ai_cached": ai_cached,
                "ai_fetched": 0,
                "warnings": warnings,
            });
        }

        let is_cancelled = || {
            cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
        };

        let steam_ids: Vec<u64> = games
            .values()
            .filter(|r| !r.is_non_steam && r.app_id < 0x8000_0000)
            .map(|r| r.app_id)
            .collect();

        // 1. High-speed Batched Steam Store Metadata (IStoreBrowseService/GetItems/v1)
        //    Fetches 80 apps per request with 8 concurrent workers:
        //    Returns Chinese names, weighted community tags, reviews, franchises, Deck compat,
        //    supported languages, platforms, categories, and R18 descriptors in ONE shot!
        if self.config.fetch_store_metadata {
            let to_fetch: Vec<u64> = steam_ids
                .iter()
                .copied()
                .filter(|id| !browse_cache.contains_key(id))
                .collect();
            let total = to_fetch.len();
            if total > 0 {
                let batch_size = 80usize;
                let sem = Arc::new(Semaphore::new(8));
                let completed = Arc::new(AtomicUsize::new(0));
                let started_at = std::time::Instant::now();
                let mut join_set: JoinSet<Result<(Vec<u64>, Vec<Value>)>> = JoinSet::new();

                if let Some(cb) = progress_cb {
                    cb(
                        "store",
                        0,
                        total,
                        &format!("极速批量拉取商店信息/标签/好评率 (0/{})...", total),
                    );
                }

                for chunk in to_fetch.chunks(batch_size) {
                    if is_cancelled() {
                        break;
                    }
                    let chunk_vec = chunk.to_vec();
                    let client = self.client.clone();
                    let lang = self.config.language.clone();
                    let sem_clone = Arc::clone(&sem);
                    let cancel_clone = cancel_flag.cloned();

                    join_set.spawn(async move {
                        let _permit = sem_clone
                            .acquire_owned()
                            .await
                            .map_err(|e| anyhow!("semaphore error: {}", e))?;
                        if cancel_clone
                            .as_ref()
                            .map(|f| f.load(Ordering::Relaxed))
                            .unwrap_or(false)
                        {
                            return Ok((chunk_vec, Vec::new()));
                        }
                        let items = fetch_store_browse_batch(&client, &chunk_vec, &lang).await?;
                        Ok((chunk_vec, items))
                    });
                }

                while let Some(res) = join_set.join_next().await {
                    if is_cancelled() {
                        join_set.abort_all();
                        break;
                    }
                    match res {
                        Ok(Ok((requested_ids, items))) => {
                            let mut returned_ids = HashSet::new();
                            let mut cache_entries: Vec<(u64, Value)> = Vec::with_capacity(requested_ids.len());

                            for item in items {
                                let aid = item
                                    .get("appid")
                                    .and_then(|v| v.as_u64())
                                    .or_else(|| item.get("id").and_then(|v| v.as_u64()));
                                let Some(aid) = aid else {
                                    continue;
                                };
                                returned_ids.insert(aid);
                                if let Some(rec) = games.get_mut(&aid) {
                                    apply_store_browse_item(rec, &item);
                                    if rec.is_delisted {
                                        store_delisted += 1;
                                    }
                                }
                                cache_entries.push((aid, item));
                            }

                            for aid in &requested_ids {
                                if !returned_ids.contains(aid) {
                                    let delisted_val = json!({
                                        "id": aid,
                                        "appid": aid,
                                        "success": 0,
                                        "visible": false,
                                        "_delisted": true
                                    });
                                    if let Some(rec) = games.get_mut(aid) {
                                        apply_store_browse_item(rec, &delisted_val);
                                        if rec.is_delisted {
                                            store_delisted += 1;
                                        }
                                    }
                                    cache_entries.push((*aid, delisted_val));
                                }
                            }

                            let _ = self.cache.set_many(&browse_key, &cache_entries);
                            store_fetched += cache_entries.len();
                            let done_now = (completed.fetch_add(requested_ids.len(), Ordering::Relaxed)
                                + requested_ids.len())
                            .min(total);
                            let secs = started_at.elapsed().as_secs_f64().max(0.1);
                            let rate = (done_now as f64 / secs) as usize;
                            if let Some(cb) = progress_cb {
                                cb(
                                    "store",
                                    done_now,
                                    total,
                                    &format!(
                                        "极速批量拉取商店信息/标签/好评率 ({}/{} · {} 款/秒)",
                                        done_now, total, rate
                                    ),
                                );
                            }
                        }
                        Ok(Err(e)) => warnings.push(format!("商店批量接口请求失败: {}", e)),
                        Err(e) => warnings.push(format!("商店批量任务异常: {}", e)),
                    }
                }
            }
        }

        // Backfill any newly added store_tag_ids via dynamic populartags map
        if let Some(extra) = extra_tags_opt {
            for rec in games.values_mut() {
                backfill_unresolved_tag_ids(rec, extra);
            }
        }

        // 1.5. Free, keyless SteamCMD PICS fallback (https://api.steamcmd.net/v1/info/<appid>)
        //      Recovers store_tags, developers, publishers, and release year for delisted /
        //      region-locked / tag-starved games that Steam Store Browse cannot return!
        if self.config.fetch_store_metadata && !is_cancelled() {
            let to_fetch: Vec<u64> = steam_ids
                .iter()
                .copied()
                .filter(|id| {
                    !steamcmd_cache.contains_key(id)
                        && games
                            .get(id)
                            .map(|r| {
                                matches!(r.app_type.as_str(), "game" | "unknown")
                                    && (r.is_delisted || r.tags.is_empty())
                            })
                            .unwrap_or(false)
                })
                .collect();
            let total = to_fetch.len();
            if total > 0 {
                let sem = Arc::new(Semaphore::new(6));
                let mut join_set: JoinSet<(u64, Option<Value>)> = JoinSet::new();
                if let Some(cb) = progress_cb {
                    cb(
                        "steamcmd",
                        0,
                        total,
                        &format!("正在通过 SteamCMD PICS 补全下架/缺标签游戏 (0/{})...", total),
                    );
                }
                for aid in to_fetch {
                    if is_cancelled() {
                        break;
                    }
                    let client = self.client.clone();
                    let sem_clone = Arc::clone(&sem);
                    let cancel_clone = cancel_flag.cloned();
                    join_set.spawn(async move {
                        let Ok(_permit) = sem_clone.acquire_owned().await else {
                            return (aid, None);
                        };
                        if cancel_clone
                            .as_ref()
                            .map(|f| f.load(Ordering::Relaxed))
                            .unwrap_or(false)
                        {
                            return (aid, None);
                        }
                        let url = format!("https://api.steamcmd.net/v1/info/{}", aid);
                        let payload = match client.get(&url).send().await {
                            Ok(r) if r.status().is_success() => r.json::<Value>().await.ok(),
                            _ => None,
                        };
                        (aid, payload)
                    });
                }

                let mut done = 0usize;
                let mut batch_cache: Vec<(u64, Value)> = Vec::new();
                while let Some(res) = join_set.join_next().await {
                    if is_cancelled() {
                        join_set.abort_all();
                        break;
                    }
                    done += 1;
                    if let Ok((aid, Some(payload))) = res {
                        if let Some(rec) = games.get_mut(&aid) {
                            apply_steamcmd_payload(rec, &payload, extra_tags_opt);
                        }
                        batch_cache.push((aid, payload));
                        steamcmd_fetched += 1;
                    }
                    if batch_cache.len() >= 40 {
                        let _ = self.cache.set_many("steamcmd", &batch_cache);
                        batch_cache.clear();
                    }
                    if let Some(cb) = progress_cb {
                        if done % 10 == 0 || done == total {
                            cb(
                                "steamcmd",
                                done,
                                total,
                                &format!(
                                    "正在通过 SteamCMD PICS 补全下架/缺标签游戏 ({}/{})",
                                    done, total
                                ),
                            );
                        }
                    }
                }
                if !batch_cache.is_empty() {
                    let _ = self.cache.set_many("steamcmd", &batch_cache);
                }
            }
        }

        // 2. Optional SteamSpy supplement (opt-in only via `fetch_steamspy_median`, runs 6x concurrent)
        if self.config.fetch_steamspy_median {
            let to_fetch: Vec<u64> = steam_ids
                .iter()
                .copied()
                .filter(|id| {
                    !spy_cache.contains_key(id)
                        && games
                            .get(id)
                            .map(|r| {
                                !r.is_delisted
                                    && matches!(r.app_type.as_str(), "game" | "unknown")
                            })
                            .unwrap_or(false)
                })
                .collect();
            let total = to_fetch.len();
            if total > 0 {
                let sem = Arc::new(Semaphore::new(6));
                let mut join_set: JoinSet<(u64, Result<Value>)> = JoinSet::new();
                for aid in to_fetch {
                    if is_cancelled() {
                        break;
                    }
                    let client = self.client.clone();
                    let sem_clone = Arc::clone(&sem);
                    let cancel_clone = cancel_flag.cloned();
                    join_set.spawn(async move {
                        let _permit = match sem_clone.acquire_owned().await {
                            Ok(p) => p,
                            Err(e) => return (aid, Err(anyhow!("{}", e))),
                        };
                        if cancel_clone
                            .as_ref()
                            .map(|f| f.load(Ordering::Relaxed))
                            .unwrap_or(false)
                        {
                            return (aid, Ok(json!({})));
                        }
                        let url = format!("https://steamspy.com/api.php?request=appdetails&appid={}", aid);
                        let res = match client.get(&url).send().await {
                            Ok(r) if r.status().is_success() => {
                                r.json::<Value>().await.map_err(|e| anyhow!("{}", e))
                            }
                            Ok(r) => Err(anyhow!("HTTP {}", r.status().as_u16())),
                            Err(e) => Err(anyhow!("{}", e)),
                        };
                        (aid, res)
                    });
                }

                let mut done = 0usize;
                let mut batch_cache: Vec<(u64, Value)> = Vec::new();
                while let Some(res) = join_set.join_next().await {
                    if is_cancelled() {
                        join_set.abort_all();
                        break;
                    }
                    done += 1;
                    if let Ok((aid, Ok(payload))) = res {
                        if payload.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
                            if let Some(rec) = games.get_mut(&aid) {
                                apply_steamspy_payload(rec, &payload);
                            }
                            batch_cache.push((aid, payload));
                            steamspy_fetched += 1;
                        }
                    }
                    if batch_cache.len() >= 50 {
                        let _ = self.cache.set_many("steamspy", &batch_cache);
                        batch_cache.clear();
                    }
                    if let Some(cb) = progress_cb {
                        if done % 10 == 0 || done == total {
                            cb(
                                "steamspy",
                                done,
                                total,
                                &format!("并发补充 SteamSpy 中位时长 ({}/{})", done, total),
                            );
                        }
                    }
                }
                if !batch_cache.is_empty() {
                    let _ = self.cache.set_many("steamspy", &batch_cache);
                }
            }
        }

        // 3. Reviews fallback (ONLY if store_browse didn't already populate review_total)
        if self.config.fetch_reviews && !self.config.fetch_store_metadata {
            let to_fetch: Vec<u64> = steam_ids
                .iter()
                .copied()
                .filter(|id| {
                    !rev_cache.contains_key(id)
                        && games
                            .get(id)
                            .map(|r| {
                                !r.is_delisted
                                    && r.review_total == 0
                                    && matches!(r.app_type.as_str(), "game" | "application" | "unknown")
                            })
                            .unwrap_or(false)
                })
                .collect();
            let total = to_fetch.len();
            for (idx, aid) in to_fetch.into_iter().enumerate() {
                if is_cancelled() {
                    break;
                }
                let dname = games.get(&aid).map(|g| g.display_name()).unwrap_or_default();
                if let Some(cb) = progress_cb {
                    cb(
                        "reviews",
                        idx + 1,
                        total,
                        &format!("拉取好评率 ({}/{}): {}", idx + 1, total, dname),
                    );
                }
                match self.fetch_reviews_summary(aid).await {
                    Ok(payload) => {
                        let _ = self.cache.set("reviews", aid, &payload);
                        if let Some(rec) = games.get_mut(&aid) {
                            apply_reviews_payload(rec, &payload);
                        }
                        reviews_fetched += 1;
                    }
                    Err(e) => warnings.push(format!("Reviews app {} 失败: {}", aid, e)),
                }
                if idx + 1 < total {
                    sleep(Duration::from_millis(200)).await;
                }
            }
        }

        // 4. Optional Player Achievements (6x concurrent)
        if self.config.fetch_achievements
            && !self.config.steam_api_key.is_empty()
            && !self.config.steam_id64.is_empty()
        {
            let to_fetch: Vec<u64> = steam_ids
                .iter()
                .copied()
                .filter(|id| {
                    !ach_cache.contains_key(id)
                        && games
                            .get(id)
                            .map(|r| r.playtime_minutes > 0 && r.app_type == "game")
                            .unwrap_or(false)
                })
                .collect();
            let total = to_fetch.len();
            if total > 0 {
                let sem = Arc::new(Semaphore::new(6));
                let mut join_set: JoinSet<(u64, Option<Value>)> = JoinSet::new();
                for aid in to_fetch {
                    if is_cancelled() {
                        break;
                    }
                    let client = self.client.clone();
                    let sid64 = self.config.steam_id64.clone();
                    let key = self.config.steam_api_key.clone();
                    let sem_clone = Arc::clone(&sem);
                    let cancel_clone = cancel_flag.cloned();
                    join_set.spawn(async move {
                        let Ok(_permit) = sem_clone.acquire_owned().await else {
                            return (aid, None);
                        };
                        if cancel_clone
                            .as_ref()
                            .map(|f| f.load(Ordering::Relaxed))
                            .unwrap_or(false)
                        {
                            return (aid, None);
                        }
                        let url = format!(
                            "https://api.steampowered.com/ISteamUserStats/GetPlayerAchievements/v1/?key={}&steamid={}&appid={}&format=json",
                            urlencoding::encode(&key),
                            urlencoding::encode(&sid64),
                            aid
                        );
                        let payload = match client.get(&url).send().await {
                            Ok(r) if r.status().is_success() => match r.json::<Value>().await {
                                Ok(data) => {
                                    let achs = data
                                        .pointer("/playerstats/achievements")
                                        .and_then(|v| v.as_array())
                                        .cloned()
                                        .unwrap_or_default();
                                    let unlocked = achs
                                        .iter()
                                        .filter(|a| a.get("achieved").and_then(|v| v.as_i64()) == Some(1))
                                        .count();
                                    Some(json!({ "total": achs.len(), "unlocked": unlocked }))
                                }
                                Err(_) => None,
                            },
                            _ => Some(json!({ "total": 0, "unlocked": 0 })),
                        };
                        (aid, payload)
                    });
                }

                let mut done = 0usize;
                let mut batch_cache: Vec<(u64, Value)> = Vec::new();
                while let Some(res) = join_set.join_next().await {
                    if is_cancelled() {
                        join_set.abort_all();
                        break;
                    }
                    done += 1;
                    if let Ok((aid, Some(payload))) = res {
                        if let Some(rec) = games.get_mut(&aid) {
                            apply_achievements_payload(rec, &payload);
                        }
                        batch_cache.push((aid, payload));
                        achievements_fetched += 1;
                    }
                    if batch_cache.len() >= 50 {
                        let _ = self.cache.set_many("achievements", &batch_cache);
                        batch_cache.clear();
                    }
                    if let Some(cb) = progress_cb {
                        if done % 10 == 0 || done == total {
                            cb(
                                "achievements",
                                done,
                                total,
                                &format!("并发拉取成就进度 ({}/{})", done, total),
                            );
                        }
                    }
                }
                if !batch_cache.is_empty() {
                    let _ = self.cache.set_many("achievements", &batch_cache);
                }
            }
        }

        // 5. Keyless Authoritative Open Wiki DB (Wikidata SPARQL P1733 + PCGamingWiki Cargo)
        if self.config.open_wiki.enabled
            && (self.config.open_wiki.use_wikidata || self.config.open_wiki.use_pcgamingwiki)
        {
            wiki_fetched = self
                .enrich_with_open_wiki(
                    games,
                    &self.config.open_wiki,
                    progress_cb,
                    cancel_flag,
                    &mut warnings,
                )
                .await;
        }

        // 5.5. Keyless VNDB Kana API v2 (Galgame / Visual Novel studios & genres by Steam AppID)
        if self.config.open_wiki.enabled && self.config.open_wiki.use_vndb {
            vndb_fetched = self
                .enrich_with_vndb(games, progress_cb, cancel_flag, &mut warnings)
                .await;
        }

        // 6. Optional IGDB v4 Batch Metadata (authoritative collections/franchises & editorial genres/themes)
        if self.config.igdb.enabled
            && !self.config.igdb.client_id.trim().is_empty()
            && !self.config.igdb.client_secret.trim().is_empty()
        {
            igdb_fetched = self
                .enrich_with_igdb(games, &self.config.igdb, progress_cb, cancel_flag, &mut warnings)
                .await;
        }

        // 7. Optional AI fallback
        if self.config.ai.enabled && !self.config.ai.api_key.trim().is_empty() {
            ai_fetched = self
                .enrich_with_ai(games, &self.config.ai, progress_cb, cancel_flag, &mut warnings)
                .await;
        }

        json!({
            "store_cached": store_cached,
            "store_fetched": store_fetched,
            "store_delisted": store_delisted,
            "steamcmd_cached": steamcmd_cached,
            "steamcmd_fetched": steamcmd_fetched,
            "steamspy_cached": steamspy_cached,
            "steamspy_fetched": steamspy_fetched,
            "reviews_cached": reviews_cached,
            "reviews_fetched": reviews_fetched,
            "achievements_fetched": achievements_fetched,
            "wiki_cached": wiki_cached,
            "wiki_fetched": wiki_fetched,
            "vndb_cached": vndb_cached,
            "vndb_fetched": vndb_fetched,
            "igdb_cached": igdb_cached,
            "igdb_fetched": igdb_fetched,
            "ai_cached": ai_cached,
            "ai_fetched": ai_fetched,
            "warnings": warnings,
        })
    }

    fn load_cached_populartags(&self) -> HashMap<u32, String> {
        let Some(raw) = self.cache.get_kv_raw("steam_populartags_v1") else {
            return HashMap::new();
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return HashMap::new();
        };
        let ts = val.get("fetched_at").and_then(|v| v.as_i64()).unwrap_or(0);
        if chrono::Utc::now().timestamp() - ts > CACHE_TTL_POPULARTAGS {
            return HashMap::new();
        }
        val.get("tags")
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn fetch_and_cache_populartags(&self) -> Result<HashMap<u32, String>> {
        let url = "https://store.steampowered.com/tagdata/populartags/english";
        let (status, body) = self.get_text_with_retry(url, 1).await?;
        if status != 200 {
            return Err(anyhow!("populartags HTTP {}", status));
        }
        let map = parse_populartags_json(&body);
        if !map.is_empty() {
            let as_obj: serde_json::Map<String, Value> = map
                .iter()
                .map(|(k, v)| (k.to_string(), Value::String(v.clone())))
                .collect();
            let envelope = json!({
                "fetched_at": chrono::Utc::now().timestamp(),
                "tags": as_obj,
            });
            if let Ok(raw) = serde_json::to_string(&envelope) {
                let _ = self.cache.set_kv_raw("steam_populartags_v1", &raw);
            }
        }
        Ok(map)
    }

    #[allow(dead_code)]
    async fn fetch_store_appdetails(&self, app_id: u64, language: &str) -> Result<Value> {
        let url = format!(
            "https://store.steampowered.com/api/appdetails?appids={}&l={}",
            app_id,
            urlencoding::encode(language)
        );
        let (status, body) = self.get_text_with_retry(&url, 2).await?;
        if status != 200 {
            return Err(anyhow!("HTTP {}", status));
        }
        let raw: Value = serde_json::from_str(&body)?;
        let Some(entry) = raw.get(app_id.to_string()) else {
            return Ok(json!({ "_delisted": true }));
        };
        if !entry.get("success").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Ok(json!({ "_delisted": true }));
        }
        Ok(entry.get("data").cloned().unwrap_or_else(|| json!({ "_delisted": true })))
    }

    #[allow(dead_code)]
    async fn fetch_steamspy_appdetails(&self, app_id: u64) -> Result<Value> {
        let url = format!("https://steamspy.com/api.php?request=appdetails&appid={}", app_id);
        let (status, body) = self.get_text_with_retry(&url, 2).await?;
        if status != 200 {
            return Err(anyhow!("HTTP {}", status));
        }
        let data: Value = serde_json::from_str(&body)?;
        Ok(data)
    }

    async fn fetch_reviews_summary(&self, app_id: u64) -> Result<Value> {
        let url = format!(
            "https://store.steampowered.com/appreviews/{}?json=1&language=all&purchase_type=all&num_per_page=0",
            app_id
        );
        let (status, body) = self.get_text_with_retry(&url, 2).await?;
        if status != 200 {
            return Err(anyhow!("HTTP {}", status));
        }
        let data: Value = serde_json::from_str(&body)?;
        Ok(data.get("query_summary").cloned().unwrap_or_else(|| json!({})))
    }

    #[allow(dead_code)]
    async fn fetch_player_achievements(
        &self,
        steam_id64: &str,
        api_key: &str,
        app_id: u64,
    ) -> Result<Value> {
        let url = format!(
            "https://api.steampowered.com/ISteamUserStats/GetPlayerAchievements/v1/?key={}&steamid={}&appid={}&format=json",
            urlencoding::encode(api_key),
            urlencoding::encode(steam_id64),
            app_id
        );
        let (status, body) = self.get_text_with_retry(&url, 1).await?;
        if status != 200 {
            return Ok(json!({ "total": 0, "unlocked": 0 }));
        }
        let data: Value = serde_json::from_str(&body)?;
        let achs = data
            .pointer("/playerstats/achievements")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let unlocked = achs
            .iter()
            .filter(|a| a.get("achieved").and_then(|v| v.as_i64()) == Some(1))
            .count();
        Ok(json!({ "total": achs.len(), "unlocked": unlocked }))
    }

    /// Zero-config, 100% keyless authoritative game metadata enricher:
    /// 1) Wikidata SPARQL (`wdt:P1733` Steam AppID -> `P179` Series, `P8345` Franchise, `P136` Genre, `P404` Game Mode, with Chinese + English labels)
    /// 2) PCGamingWiki Cargo API (`Infobox_game` -> Series, Genres, Modes) for games missed by Wikidata
    /// Cached in SQLite (`source = "wiki"`) for 30 days.
    pub async fn enrich_with_open_wiki(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        wiki_cfg: &OpenWikiConfig,
        progress_cb: Option<&ProgressCb>,
        cancel_flag: Option<&Arc<AtomicBool>>,
        warnings: &mut Vec<String>,
    ) -> usize {
        // Prioritize visible games first, then hidden games (unless exclude_hidden_games is true)
        let mut candidate_ids: Vec<u64> = games
            .values()
            .filter(|r| {
                !r.is_non_steam
                    && r.app_id < 0x8000_0000
                    && matches!(r.app_type.as_str(), "game" | "unknown")
                    && (!self.config.exclude_hidden_games || !r.is_hidden)
            })
            .map(|r| r.app_id)
            .collect();
        candidate_ids.sort_by_key(|aid| {
            let hidden = games.get(aid).map(|g| g.is_hidden).unwrap_or(false);
            (hidden, *aid)
        });

        let cached_map = self
            .cache
            .get_many("wiki", &candidate_ids, Some(CACHE_TTL_WIKI));
        let to_fetch: Vec<u64> = candidate_ids
            .into_iter()
            .filter(|id| !cached_map.contains_key(id))
            .collect();

        if to_fetch.is_empty() {
            return 0;
        }

        let is_cancelled = || {
            cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
        };

        let mut merged_results: BTreeMap<u64, WikiRawEntry> = BTreeMap::new();
        let total_apps = to_fetch.len();

        // Phase 1: Wikidata SPARQL (120 Steam AppIDs per POST query, polite 450ms spacing)
        if wiki_cfg.use_wikidata {
            let batch_size = 120usize;
            let mut processed = 0usize;
            for chunk in to_fetch.chunks(batch_size) {
                if is_cancelled() {
                    break;
                }
                let values_clause: String = chunk
                    .iter()
                    .map(|id| format!("\"{}\"", id))
                    .collect::<Vec<_>>()
                    .join(" ");
                let sparql = format!(
                    "SELECT ?steamId \
                     (GROUP_CONCAT(DISTINCT ?seriesZh; separator=\"|\") AS ?seriesZhs) \
                     (GROUP_CONCAT(DISTINCT ?seriesEn; separator=\"|\") AS ?seriesEns) \
                     (GROUP_CONCAT(DISTINCT ?franZh; separator=\"|\") AS ?franZhs) \
                     (GROUP_CONCAT(DISTINCT ?franEn; separator=\"|\") AS ?franEns) \
                     (GROUP_CONCAT(DISTINCT ?genreEn; separator=\"|\") AS ?genreEns) \
                     (GROUP_CONCAT(DISTINCT ?modeEn; separator=\"|\") AS ?modeEns) \
                     WHERE {{ \
                       VALUES ?steamId {{ {} }} \
                       ?item wdt:P1733 ?steamId . \
                       OPTIONAL {{ ?item wdt:P179 ?s . \
                         OPTIONAL {{ ?s rdfs:label ?seriesZh . FILTER(LANG(?seriesZh) IN (\"zh\",\"zh-hans\",\"zh-cn\")) }} \
                         OPTIONAL {{ ?s rdfs:label ?seriesEn . FILTER(LANG(?seriesEn) = \"en\") }} }} \
                       OPTIONAL {{ ?item wdt:P8345 ?f . \
                         OPTIONAL {{ ?f rdfs:label ?franZh . FILTER(LANG(?franZh) IN (\"zh\",\"zh-hans\",\"zh-cn\")) }} \
                         OPTIONAL {{ ?f rdfs:label ?franEn . FILTER(LANG(?franEn) = \"en\") }} }} \
                       OPTIONAL {{ ?item wdt:P136 ?g . ?g rdfs:label ?genreEn . FILTER(LANG(?genreEn) = \"en\") }} \
                       OPTIONAL {{ ?item wdt:P404 ?m . ?m rdfs:label ?modeEn . FILTER(LANG(?modeEn) = \"en\") }} \
                     }} GROUP BY ?steamId",
                    values_clause
                );

                let mut last_err: Option<String> = None;
                let mut ok_body: Option<String> = None;
                for attempt in 0..2 {
                    match self
                        .client
                        .post("https://query.wikidata.org/sparql")
                        .header("Accept", "application/sparql-results+json")
                        .header(
                            "User-Agent",
                            "SteamCate/1.0 (https://github.com/steam-cate; desktop Steam organizer)",
                        )
                        .form(&[("query", sparql.as_str())])
                        .send()
                        .await
                    {
                        Ok(resp) => {
                            let status = resp.status().as_u16();
                            let text = resp.text().await.unwrap_or_default();
                            if status == 200 {
                                ok_body = Some(text);
                                break;
                            } else if (status == 429 || status == 503 || status == 504) && attempt == 0 {
                                sleep(Duration::from_secs(2)).await;
                                continue;
                            } else {
                                last_err = Some(format!(
                                    "Wikidata SPARQL 返回 HTTP {}: {}",
                                    status,
                                    &text[..text.len().min(120)]
                                ));
                                break;
                            }
                        }
                        Err(e) => {
                            last_err = Some(format!(
                                "Wikidata SPARQL 请求失败: {}",
                                format_reqwest_error(&e, "")
                            ));
                            if attempt == 0 {
                                sleep(Duration::from_millis(1200)).await;
                                continue;
                            }
                            break;
                        }
                    }
                }

                if let Some(body) = ok_body {
                    if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
                        for (aid, entry) in parse_wikidata_bindings(&parsed) {
                            merged_results
                                .entry(aid)
                                .and_modify(|e| e.merge_from(&entry))
                                .or_insert(entry);
                        }
                    }
                } else if let Some(err) = last_err {
                    warnings.push(err);
                }

                processed = (processed + chunk.len()).min(total_apps);
                if let Some(cb) = progress_cb {
                    let progress = if wiki_cfg.use_pcgamingwiki {
                        (processed * 60) / 100
                    } else {
                        processed
                    };
                    cb(
                        "wiki",
                        progress,
                        total_apps,
                        &format!(
                            "Wikidata 批量查询官方系列与题材 ({}/{}，已命中 {})",
                            processed,
                            total_apps,
                            merged_results.len()
                        ),
                    );
                }
                sleep(Duration::from_millis(450)).await;
            }
        }

        // Phase 2: PCGamingWiki Cargo API for games missing from Wikidata (or lacking both series & genres)
        if wiki_cfg.use_pcgamingwiki && !is_cancelled() {
            let missing_for_pcgw: Vec<u64> = to_fetch
                .iter()
                .copied()
                .filter(|aid| {
                    merged_results
                        .get(aid)
                        .map(|e| e.series.is_empty() && e.series_zh.is_empty() && e.genres.is_empty())
                        .unwrap_or(true)
                })
                .collect();

            let pcgw_total = missing_for_pcgw.len();
            let batch_size = 25usize;
            let mut done_pcgw = 0usize;

            for chunk in missing_for_pcgw.chunks(batch_size) {
                if is_cancelled() {
                    break;
                }
                let where_clause: String = chunk
                    .iter()
                    .map(|id| format!("Infobox_game.Steam_AppID HOLDS '{}'", id))
                    .collect::<Vec<_>>()
                    .join(" OR ");

                let url = format!(
                    "https://www.pcgamingwiki.com/w/api.php?action=cargoquery&format=json&tables=Infobox_game&fields=Infobox_game.Steam_AppID%3DSteam_AppID%2CInfobox_game.Series%3DSeries%2CInfobox_game.Genres%3DGenres%2CInfobox_game.Modes%3DModes&where={}&limit=100",
                    urlencoding::encode(&where_clause)
                );

                match self.client.get(&url).send().await {
                    Ok(resp) => {
                        let status = resp.status().as_u16();
                        let text = resp.text().await.unwrap_or_default();
                        if status == 200 {
                            if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                                let chunk_set: HashSet<u64> = chunk.iter().copied().collect();
                                for (aid, entry) in parse_pcgw_cargo_items(&parsed, &chunk_set) {
                                    merged_results
                                        .entry(aid)
                                        .and_modify(|e| e.merge_from(&entry))
                                        .or_insert(entry);
                                }
                            }
                        } else if status == 403 {
                            warnings.push(
                                "PCGamingWiki 触发站点防护 (HTTP 403)，已自动跳过并由 Wikidata 权威库补全（属正常现象，不影响分类）"
                                    .to_string(),
                            );
                            break;
                        } else if status == 429 || status == 503 {
                            sleep(Duration::from_secs(2)).await;
                        } else {
                            let brief = if text.trim_start().starts_with('<') {
                                "返回了 HTML 错误页".to_string()
                            } else {
                                text.chars().take(80).collect()
                            };
                            warnings.push(format!(
                                "PCGamingWiki Cargo 返回 HTTP {}: {}",
                                status, brief
                            ));
                        }
                    }
                    Err(e) => warnings.push(format!(
                        "PCGamingWiki 请求失败: {}",
                        format_reqwest_error(&e, "")
                    )),
                }

                done_pcgw = (done_pcgw + chunk.len()).min(pcgw_total);
                if let Some(cb) = progress_cb {
                    let base = if wiki_cfg.use_wikidata {
                        (total_apps * 60) / 100
                    } else {
                        0
                    };
                    let extra = ((done_pcgw as f64 / pcgw_total.max(1) as f64)
                        * (total_apps - base) as f64) as usize;
                    cb(
                        "wiki",
                        (base + extra).min(total_apps),
                        total_apps,
                        &format!(
                            "PCGamingWiki 补齐剩余游戏 ({}/{}，累计命中 {})",
                            done_pcgw,
                            pcgw_total,
                            merged_results.len()
                        ),
                    );
                }
                sleep(Duration::from_millis(320)).await;
            }
        }

        // Persist all fetched + negative-cached entries to SQLite (`source = "wiki"`)
        let mut fetched_count = 0usize;
        let mut cache_batch: Vec<(u64, Value)> = Vec::new();
        for &aid in &to_fetch {
            if let Some(entry) = merged_results.get(&aid) {
                let payload = entry.to_json();
                if let Some(rec) = games.get_mut(&aid) {
                    apply_wiki_payload(rec, &payload);
                }
                cache_batch.push((aid, payload));
                fetched_count += 1;
            } else if !is_cancelled() {
                cache_batch.push((aid, json!({ "_not_found": true })));
            }
        }
        if !cache_batch.is_empty() {
            let _ = self.cache.set_many("wiki", &cache_batch);
        }

        fetched_count
    }

    /// Keyless VNDB Kana API v2 enricher for Galgame / Visual Novel Steam games.
    /// Batches 20 Steam AppIDs per POST (`["or", ["extlink", "=", ["steam", id]], ...]`)
    /// with strict rate pacing (>=1.6s/req) and `Retry-After` / exponential backoff on HTTP 429
    /// to stay comfortably inside VNDB's request and SQL-CPU-time quotas.
    /// Cached in SQLite (`source = "vndb"`) for 30 days.
    pub async fn enrich_with_vndb(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        progress_cb: Option<&ProgressCb>,
        cancel_flag: Option<&Arc<AtomicBool>>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let mut candidate_ids: Vec<u64> = games
            .values()
            .filter(|r| {
                !r.is_non_steam
                    && r.app_id < 0x8000_0000
                    && matches!(r.app_type.as_str(), "game" | "unknown")
                    && (!self.config.exclude_hidden_games || !r.is_hidden)
                    && should_query_vndb(r)
            })
            .map(|r| r.app_id)
            .collect();
        candidate_ids.sort_by_key(|aid| {
            let hidden = games.get(aid).map(|g| g.is_hidden).unwrap_or(false);
            (hidden, *aid)
        });

        if candidate_ids.is_empty() {
            return 0;
        }

        let cached_map = self
            .cache
            .get_many("vndb", &candidate_ids, Some(CACHE_TTL_VNDB));
        let to_fetch: Vec<u64> = candidate_ids
            .into_iter()
            .filter(|id| !cached_map.contains_key(id))
            .collect();

        if to_fetch.is_empty() {
            return 0;
        }

        let is_cancelled = || {
            cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
        };

        let mut merged_results: BTreeMap<u64, Value> = BTreeMap::new();
        let mut fetched_count = 0usize;
        let total = to_fetch.len();
        let mut processed = 0usize;
        let batch_size = 20usize;
        // VNDB Kana API enforces both 200 req/5min and a 1s SQL-CPU/min throttle;
        // keep requests politely paced and adaptively slow down if 429 is ever seen.
        let mut min_interval_ms: u64 = 1600;
        let mut last_request_at: Option<std::time::Instant> = None;

        for chunk in to_fetch.chunks(batch_size) {
            if is_cancelled() {
                break;
            }

            // Enforce minimum spacing between requests
            if let Some(prev) = last_request_at {
                let elapsed_ms = prev.elapsed().as_millis() as u64;
                if elapsed_ms < min_interval_ms {
                    sleep(Duration::from_millis(min_interval_ms - elapsed_ms)).await;
                }
            }
            if is_cancelled() {
                break;
            }

            let filters: Value = if chunk.len() == 1 {
                json!(["extlink", "=", ["steam", chunk[0]]])
            } else {
                let mut arr = Vec::with_capacity(chunk.len() + 1);
                arr.push(json!("or"));
                for &aid in chunk {
                    arr.push(json!(["extlink", "=", ["steam", aid]]));
                }
                Value::Array(arr)
            };
            let body = json!({
                "filters": filters,
                "fields": "id,title,minage,extlinks{name,id},vns{id,title,developers{name,original}},producers{name,original,developer}",
                "results": 100
            });

            let mut ok_json: Option<Value> = None;
            let mut last_err: Option<String> = None;
            let backoff_secs = [5u64, 12, 25];

            for attempt in 0..=backoff_secs.len() {
                if is_cancelled() {
                    break;
                }
                last_request_at = Some(std::time::Instant::now());
                match self
                    .client
                    .post("https://api.vndb.org/kana/release")
                    .header("User-Agent", "SteamFolio/1.0 (+https://github.com/oXnMe/steamfolio)")
                    .json(&body)
                    .send()
                    .await
                {
                    Ok(resp) => {
                        let status = resp.status().as_u16();
                        let retry_after = resp
                            .headers()
                            .get(reqwest::header::RETRY_AFTER)
                            .and_then(|v| v.to_str().ok())
                            .and_then(|s| s.trim().parse::<u64>().ok())
                            .map(|s| s.clamp(2, 30));
                        let text = resp.text().await.unwrap_or_default();
                        if status == 200 {
                            if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                                ok_json = Some(parsed);
                            }
                            break;
                        } else if (status == 429 || status == 503) && attempt < backoff_secs.len() {
                            // Adaptively slow down subsequent requests after hitting VNDB throttle
                            min_interval_ms = min_interval_ms.max(3000);
                            let wait_s = retry_after.unwrap_or(backoff_secs[attempt]);
                            if let Some(cb) = progress_cb {
                                cb(
                                    "vndb",
                                    processed,
                                    total,
                                    &format!(
                                        "VNDB 触发限流 (HTTP {})，自动退避 {} 秒后重试 ({}/{})...",
                                        status, wait_s, processed, total
                                    ),
                                );
                            }
                            sleep(Duration::from_secs(wait_s)).await;
                            continue;
                        } else {
                            last_err = Some(format!("VNDB API 返回 HTTP {}", status));
                            break;
                        }
                    }
                    Err(e) => {
                        last_err = Some(format!(
                            "VNDB API 请求失败: {}",
                            format_reqwest_error(&e, "")
                        ));
                        if attempt < 2 {
                            sleep(Duration::from_millis(1200)).await;
                            continue;
                        }
                        break;
                    }
                }
            }

            if let Some(parsed) = ok_json {
                let allowed: HashSet<u64> = chunk.iter().copied().collect();
                let chunk_hits = parse_vndb_releases(&parsed, &allowed);
                let mut cache_batch: Vec<(u64, Value)> = Vec::with_capacity(chunk.len());
                for &aid in chunk {
                    if let Some(payload) = chunk_hits.get(&aid) {
                        if let Some(rec) = games.get_mut(&aid) {
                            apply_vndb_payload(rec, payload);
                        }
                        merged_results.entry(aid).or_insert_with(|| payload.clone());
                        cache_batch.push((aid, payload.clone()));
                        fetched_count += 1;
                    } else {
                        cache_batch.push((aid, json!({ "_not_found": true })));
                    }
                }
                if !cache_batch.is_empty() {
                    let _ = self.cache.set_many("vndb", &cache_batch);
                }
            } else if let Some(err) = last_err {
                // Do NOT negative-cache failed or remaining chunks so next scan can resume cleanly
                warnings.push(err);
                break;
            }

            processed = (processed + chunk.len()).min(total);
            if let Some(cb) = progress_cb {
                cb(
                    "vndb",
                    processed,
                    total,
                    &format!(
                        "VNDB 视觉小说 / Galgame 社团补全 ({}/{}，已命中 {})",
                        processed,
                        total,
                        merged_results.len()
                    ),
                );
            }
        }

        fetched_count
    }

    async fn get_igdb_token(&self, igdb: &IgdbConfig) -> Result<String> {
        let now_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let cache_key = format!("igdb_token:{}", igdb.client_id.trim());
        if let Some(cached) = self.cache.get_kv(&cache_key) {
            let exp = cached.get("expires_at").and_then(|v| v.as_i64()).unwrap_or(0);
            if exp > now_ts + 300 {
                if let Some(tok) = cached.get("access_token").and_then(|v| v.as_str()) {
                    if !tok.is_empty() {
                        return Ok(tok.to_string());
                    }
                }
            }
        }

        let resp = self
            .client
            .post("https://id.twitch.tv/oauth2/token")
            .form(&[
                ("client_id", igdb.client_id.trim()),
                ("client_secret", igdb.client_secret.trim()),
                ("grant_type", "client_credentials"),
            ])
            .send()
            .await
            .map_err(|e| anyhow!("Twitch OAuth 请求失败: {}", format_reqwest_error(&e, igdb.client_secret.trim())))?;

        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        if status != 200 {
            return Err(anyhow!(
                "Twitch OAuth 认证失败 (HTTP {}): {}",
                status,
                &text[..text.len().min(180)]
            ));
        }
        let data: Value = serde_json::from_str(&text)?;
        let token = data
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Twitch OAuth 未返回 access_token"))?
            .to_string();
        let expires_in = data.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(3600);
        let _ = self.cache.set_kv(
            &cache_key,
            &json!({ "access_token": token, "expires_at": now_ts + expires_in }),
        );
        Ok(token)
    }

    /// High-speed 2-step batched IGDB v4 enricher (200 Steam AppIDs per query, ~3.7 req/s):
    /// Step 1: `POST /v4/external_games` (`external_game_source = 1` for Steam) -> maps Steam AppID to IGDB ID
    /// Step 2: `POST /v4/games` -> fetches authoritative collections, franchises, genres, themes, perspectives, modes & rating
    pub async fn enrich_with_igdb(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        igdb: &IgdbConfig,
        progress_cb: Option<&ProgressCb>,
        cancel_flag: Option<&Arc<AtomicBool>>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let all_steam_ids: Vec<u64> = games
            .values()
            .filter(|r| !r.is_non_steam && r.app_id < 0x8000_0000 && matches!(r.app_type.as_str(), "game" | "unknown" | "demo"))
            .map(|r| r.app_id)
            .collect();
        let cached_map = self.cache.get_many("igdb", &all_steam_ids, Some(CACHE_TTL_IGDB));
        let to_fetch: Vec<u64> = all_steam_ids
            .into_iter()
            .filter(|id| !cached_map.contains_key(id))
            .collect();

        if to_fetch.is_empty() {
            return 0;
        }

        if let Some(cb) = progress_cb {
            cb("igdb", 0, to_fetch.len(), "正在认证 IGDB (Twitch OAuth)...");
        }
        let token = match self.get_igdb_token(igdb).await {
            Ok(t) => t,
            Err(e) => {
                warnings.push(e.to_string());
                return 0;
            }
        };

        let is_cancelled = || {
            cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
        };

        let batch_size = 200usize;
        let total_apps = to_fetch.len();
        let mut steam_to_igdb: BTreeMap<u64, u64> = BTreeMap::new();
        let mut igdb_to_steams: BTreeMap<u64, Vec<u64>> = BTreeMap::new();

        // Step 1: Batch map Steam AppIDs -> IGDB game IDs via /v4/external_games
        let mut processed = 0usize;
        for chunk in to_fetch.chunks(batch_size) {
            if is_cancelled() {
                break;
            }
            let uid_list: String = chunk
                .iter()
                .map(|id| format!("\"{}\"", id))
                .collect::<Vec<_>>()
                .join(",");
            let query = format!(
                "fields uid, game; where external_game_source = 1 & uid = ({}); limit 500;",
                uid_list
            );

            match self
                .client
                .post("https://api.igdb.com/v4/external_games")
                .header("Client-ID", igdb.client_id.trim())
                .bearer_auth(&token)
                .header("Content-Type", "text/plain")
                .body(query)
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    if status == 200 {
                        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(&text) {
                            for row in arr {
                                let uid = row
                                    .get("uid")
                                    .and_then(|v| v.as_str())
                                    .and_then(|s| s.parse::<u64>().ok());
                                let gid = row.get("game").and_then(|v| v.as_u64());
                                if let (Some(steam_id), Some(igdb_id)) = (uid, gid) {
                                    steam_to_igdb.insert(steam_id, igdb_id);
                                    igdb_to_steams.entry(igdb_id).or_default().push(steam_id);
                                }
                            }
                        }
                    } else {
                        warnings.push(format!(
                            "IGDB external_games 返回 HTTP {}: {}",
                            status,
                            &text[..text.len().min(120)]
                        ));
                    }
                }
                Err(e) => warnings.push(format!(
                    "IGDB external_games 请求失败: {}",
                    format_reqwest_error(&e, igdb.client_secret.trim())
                )),
            }

            processed = (processed + chunk.len()).min(total_apps);
            if let Some(cb) = progress_cb {
                cb(
                    "igdb",
                    processed / 2,
                    total_apps,
                    &format!("IGDB 批量匹配 Steam AppID ({}/{})", processed, total_apps),
                );
            }
            sleep(Duration::from_millis(270)).await;
        }

        // Negative-cache unmatched Steam AppIDs so we don't re-query them every scan
        let mut neg_entries: Vec<(u64, Value)> = Vec::new();
        for &aid in &to_fetch {
            if !steam_to_igdb.contains_key(&aid) {
                neg_entries.push((aid, json!({ "_not_found": true })));
            }
        }
        if !neg_entries.is_empty() && !is_cancelled() {
            let _ = self.cache.set_many("igdb", &neg_entries);
        }

        // Step 2: Batch fetch rich IGDB game records via /v4/games
        let igdb_ids: Vec<u64> = igdb_to_steams.keys().copied().collect();
        let mut fetched_count = 0usize;
        let mut done_igdb = 0usize;

        for chunk in igdb_ids.chunks(batch_size) {
            if is_cancelled() {
                break;
            }
            let id_list: String = chunk
                .iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let query = format!(
                "fields id, name, genres.name, themes.name, game_modes.name, player_perspectives.name, collections.name, franchises.name, aggregated_rating, total_rating, first_release_date; where id = ({}); limit 500;",
                id_list
            );

            match self
                .client
                .post("https://api.igdb.com/v4/games")
                .header("Client-ID", igdb.client_id.trim())
                .bearer_auth(&token)
                .header("Content-Type", "text/plain")
                .body(query)
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    if status == 200 {
                        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(&text) {
                            let mut cache_batch: Vec<(u64, Value)> = Vec::new();
                            for item in arr {
                                let Some(gid) = item.get("id").and_then(|v| v.as_u64()) else {
                                    continue;
                                };
                                if let Some(sids) = igdb_to_steams.get(&gid) {
                                    for &sid in sids {
                                        if let Some(rec) = games.get_mut(&sid) {
                                            apply_igdb_payload(rec, &item);
                                        }
                                        cache_batch.push((sid, item.clone()));
                                        fetched_count += 1;
                                    }
                                }
                            }
                            let _ = self.cache.set_many("igdb", &cache_batch);
                        }
                    } else {
                        warnings.push(format!(
                            "IGDB games 返回 HTTP {}: {}",
                            status,
                            &text[..text.len().min(120)]
                        ));
                    }
                }
                Err(e) => warnings.push(format!(
                    "IGDB games 请求失败: {}",
                    format_reqwest_error(&e, igdb.client_secret.trim())
                )),
            }

            done_igdb = (done_igdb + chunk.len()).min(igdb_ids.len());
            if let Some(cb) = progress_cb {
                let half = total_apps / 2;
                let progress_val = half
                    + ((done_igdb as f64 / igdb_ids.len().max(1) as f64) * (total_apps - half) as f64)
                        as usize;
                cb(
                    "igdb",
                    progress_val.min(total_apps),
                    total_apps,
                    &format!("IGDB 拉取权威系列/题材/视角 ({}/{})", done_igdb, igdb_ids.len()),
                );
            }
            sleep(Duration::from_millis(270)).await;
        }

        fetched_count
    }

    pub async fn enrich_with_ai(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        ai_config: &AIConfig,
        progress_cb: Option<&ProgressCb>,
        cancel_flag: Option<&Arc<AtomicBool>>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let candidate_ids: Vec<u64> = games
            .values()
            .filter(|r| {
                if r.ai_enriched {
                    return false;
                }
                if ai_config.only_fallback {
                    r.is_delisted
                        || r.is_non_steam
                        || (r.tags.len() < 2 && r.genres.is_empty())
                } else {
                    true
                }
            })
            .map(|r| r.app_id)
            .collect();

        if candidate_ids.is_empty() {
            return 0;
        }

        let batch_size = ai_config.batch_size.clamp(1, 30);
        let total_batches = candidate_ids.len().div_ceil(batch_size);
        let mut endpoint = ai_config.base_url.trim_end_matches('/').to_string();
        if !endpoint.ends_with("/chat/completions") {
            endpoint.push_str("/chat/completions");
        }

        let allowed_tags = [
            "Roguelike", "Souls-like", "Metroidvania", "JRPG", "CRPG", "Action RPG", "RPG",
            "FPS", "Third-Person Shooter", "Action-Adventure", "Hack and Slash", "Platformer",
            "Strategy", "Grand Strategy", "RTS", "Tower Defense", "Tactical RPG",
            "City Builder", "Automation", "Simulation", "Survival", "Sandbox",
            "Deckbuilding", "Card Game", "Puzzle", "Detective", "Visual Novel", "FMV",
            "Horror", "Stealth", "Fighting", "Racing", "Sports", "Rhythm",
            "Cozy", "Farming Sim", "Party Game", "Walking Simulator", "MMORPG", "Utilities",
        ]
        .join(", ");

        let system_prompt = format!(
            "You are a video game librarian categorizing Steam and non-Steam games. \
            Return a JSON object with key 'items' containing an array of objects:\n\
            {{\n  \"app_id\": <int>,\n  \"tags\": [<1 to 3 canonical tags strictly from: {allowed_tags}>],\n  \
            \"series\": \"<franchise name if part of a known series, else empty string>\",\n  \
            \"is_nsfw\": <true ONLY for explicit adult-only R18/Hentai games>,\n  \
            \"is_utility\": <true if software/tool/soundtrack instead of a playable game>,\n  \
            \"notes\": \"<very short Chinese explanation>\"\n}}\nReturn ONLY valid JSON."
        );

        let ai_client = build_http_client(&self.config.proxy_url, ai_config.timeout_seconds.max(15));

        let mut enriched_count = 0usize;

        for (b_idx, chunk) in candidate_ids.chunks(batch_size).enumerate() {
            if cancel_flag
                .map(|f| f.load(Ordering::Relaxed))
                .unwrap_or(false)
            {
                break;
            }
            if let Some(cb) = progress_cb {
                cb(
                    "ai",
                    b_idx + 1,
                    total_batches,
                    &format!("AI 兜底分类批次 ({}/{})", b_idx + 1, total_batches),
                );
            }

            let items_input: Vec<Value> = chunk
                .iter()
                .filter_map(|aid| games.get(aid))
                .map(|r| {
                    let existing_tags: Vec<&String> = r.tags.keys().take(6).collect();
                    let desc: String = r.short_description.chars().take(160).collect();
                    json!({
                        "app_id": r.app_id,
                        "name": r.display_name(),
                        "en_name": r.name,
                        "developers": r.developers.iter().take(2).collect::<Vec<_>>(),
                        "is_non_steam": r.is_non_steam,
                        "is_delisted": r.is_delisted,
                        "existing_tags": existing_tags,
                        "desc": desc,
                    })
                })
                .collect();

            let payload = json!({
                "model": ai_config.model,
                "temperature": 0.1,
                "response_format": { "type": "json_object" },
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": json!({ "games": items_input }).to_string() },
                ],
            });

            match ai_client
                .post(&endpoint)
                .bearer_auth(&ai_config.api_key)
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let text = resp.text().await.unwrap_or_default();
                    if status != 200 {
                        warnings.push(format!(
                            "AI 接口返回 HTTP {}: {}",
                            status,
                            &text[..text.len().min(160)]
                        ));
                        continue;
                    }
                    let Ok(parsed_resp) = serde_json::from_str::<Value>(&text) else {
                        warnings.push(format!("AI 批次 {} 响应非 JSON", b_idx + 1));
                        continue;
                    };
                    let Some(content) = parsed_resp
                        .pointer("/choices/0/message/content")
                        .and_then(|v| v.as_str())
                    else {
                        continue;
                    };
                    let cleaned = content
                        .trim()
                        .trim_start_matches("```json")
                        .trim_start_matches("```")
                        .trim_end_matches("```")
                        .trim();
                    let Ok(parsed_items) = serde_json::from_str::<Value>(cleaned) else {
                        warnings.push(format!("AI 批次 {} JSON 解析失败", b_idx + 1));
                        continue;
                    };
                    if let Some(arr) = parsed_items.get("items").and_then(|v| v.as_array()) {
                        for item in arr {
                            let Some(aid) = item.get("app_id").and_then(|v| v.as_u64()) else {
                                continue;
                            };
                            if let Some(rec) = games.get_mut(&aid) {
                                let ai_payload = json!({
                                    "tags": item.get("tags").cloned().unwrap_or_else(|| json!([])),
                                    "series": item.get("series").and_then(|v| v.as_str()).unwrap_or("").trim(),
                                    "is_nsfw": item.get("is_nsfw").and_then(|v| v.as_bool()).unwrap_or(false),
                                    "is_utility": item.get("is_utility").and_then(|v| v.as_bool()).unwrap_or(false),
                                    "notes": item.get("notes").and_then(|v| v.as_str()).unwrap_or("").trim(),
                                });
                                let _ = self.cache.set("ai", aid, &ai_payload);
                                apply_ai_payload(rec, &ai_payload);
                                enriched_count += 1;
                            }
                        }
                    }
                }
                Err(e) => warnings.push(format!("AI 批次 {} 请求失败: {}", b_idx + 1, e)),
            }
        }

        enriched_count
    }
}

async fn fetch_store_browse_batch(
    client: &Client,
    app_ids: &[u64],
    language: &str,
) -> Result<Vec<Value>> {
    let lang = crate::i18n::UiLang::from_code(language);
    let ids_json: Vec<Value> = app_ids.iter().map(|&id| json!({ "appid": id })).collect();
    let input_json = json!({
        "ids": ids_json,
        "context": {
            "language": lang.steam_code(),
            "country_code": lang.country_code()
        },
        "data_request": {
            "include_assets": true,
            "include_release": true,
            "include_platforms": true,
            "include_all_purchase_options": false,
            "include_screenshots": false,
            "include_trailers": false,
            "include_ratings": false,
            "include_tag_count": 20,
            "include_reviews": true,
            "include_basic_info": true,
            "include_supported_languages": true,
            "include_full_description": false
        }
    });
    let input_str = input_json.to_string();
    let encoded = urlencoding::encode(&input_str);
    let url = format!(
        "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json={}",
        encoded
    );

    let mut last_err = None;
    for attempt in 0..=2 {
        match client.get(&url).send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                if status == 429 && attempt < 2 {
                    sleep(Duration::from_secs(4 * (attempt as u64 + 1))).await;
                    continue;
                }
                if (500..600).contains(&status) && attempt < 2 {
                    sleep(Duration::from_secs(2 * (attempt as u64 + 1))).await;
                    continue;
                }
                let text = resp.text().await.unwrap_or_default();
                if status != 200 {
                    return Err(anyhow!("HTTP {}: {}", status, &text[..text.len().min(160)]));
                }
                let parsed: Value = serde_json::from_str(&text)?;
                let items = parsed
                    .pointer("/response/store_items")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                return Ok(items);
            }
            Err(e) => {
                last_err = Some(format_reqwest_error(&e, ""));
                if attempt < 2 {
                    sleep(Duration::from_millis(1200 * (attempt as u64 + 1))).await;
                }
            }
        }
    }
    Err(anyhow!(
        "IStoreBrowseService 请求失败: {}",
        last_err.unwrap_or_else(|| "unknown".into())
    ))
}

fn map_store_category_id(cid: u64) -> Option<&'static str> {
    match cid {
        1 => Some("Multi-player"),
        2 => Some("Single-player"),
        9 => Some("Co-op"),
        18 => Some("Partial Controller Support"),
        22 => Some("Steam Achievements"),
        23 => Some("Steam Cloud"),
        24 => Some("Shared/Split Screen"),
        28 => Some("Full controller support"),
        30 => Some("Steam Workshop"),
        36 => Some("Online PvP"),
        37 => Some("Shared/Split Screen PvP"),
        38 => Some("Online Co-op"),
        39 => Some("Shared/Split Screen Co-op"),
        44 => Some("Remote Play Together"),
        49 => Some("PvP"),
        53 => Some("VR Supported"),
        54 => Some("VR Only"),
        62 => Some("Family Sharing"),
        _ => None,
    }
}

fn map_elanguage_id(id: i64) -> Option<&'static str> {
    match id {
        0 => Some("English"),
        1 => Some("German"),
        2 => Some("French"),
        3 => Some("Italian"),
        4 => Some("Korean"),
        5 => Some("Spanish"),
        6 => Some("Simplified Chinese"),
        7 => Some("Traditional Chinese"),
        8 => Some("Russian"),
        9 => Some("Thai"),
        10 => Some("Japanese"),
        11 => Some("Portuguese"),
        12 => Some("Polish"),
        _ => None,
    }
}

/// Apply one item from Valve's high-speed batched `IStoreBrowseService/GetItems/v1` API.
pub fn apply_store_browse_item(rec: &mut GameRecord, item: &Value) {
    let Some(obj) = item.as_object() else {
        return;
    };
    let success = obj.get("success").and_then(|v| v.as_i64()).unwrap_or(0);
    let visible = obj.get("visible").and_then(|v| v.as_bool()).unwrap_or(false);
    let name = obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .unwrap_or("");

    if obj.get("_delisted").and_then(|v| v.as_bool()).unwrap_or(false)
        || (success != 1 && name.is_empty())
        || (!visible && name.is_empty())
    {
        if !rec.is_non_steam && matches!(rec.app_type.as_str(), "game" | "unknown") {
            rec.is_delisted = true;
        }
        return;
    }

    rec.add_source("steam_store_batch");

    if !name.is_empty() {
        rec.localized_name = name.to_string();
        if rec.name.is_empty() {
            rec.name = name.to_string();
        }
    }

    if let Some(t) = obj.get("type").and_then(|v| v.as_i64()) {
        let mapped = match t {
            0 => "game",
            1 => "demo",
            2 => "mod",
            3 | 7 | 8 | 9 => "video",
            4 => "dlc",
            6 => "application",
            11 => "music",
            12 => "beta",
            13 => "tool",
            _ => "",
        };
        if !mapped.is_empty() {
            // Valve's IStoreBrowseService returns `type: 0` (generic EStoreItemType_App)
            // for Tools, Dedicated Servers, Editors, and Modkits as well as Games.
            // Never downgrade an already-specific non-game `app_type` (e.g. "tool" from appinfo.vdf)
            // back to "game"!
            let is_specific_non_game = !rec.app_type.is_empty()
                && !matches!(rec.app_type.as_str(), "game" | "unknown");
            if !(mapped == "game" && is_specific_non_game) {
                rec.app_type = mapped.to_string();
            }
        }
    }

    if obj.get("is_free").and_then(|v| v.as_bool()) == Some(true) {
        rec.is_free = true;
    }

    // Weighted official tags
    if let Some(tags_arr) = obj.get("tags").and_then(|v| v.as_array()) {
        for t in tags_arr {
            if let Some(tid) = t.get("tagid").and_then(|v| v.as_u64()) {
                let tid32 = tid as u32;
                if !rec.store_tag_ids.contains(&tid32) {
                    rec.store_tag_ids.push(tid32);
                }
                let weight = t.get("weight").and_then(|v| v.as_i64()).unwrap_or(50);
                if let Some(tname) = resolve_tag_id(tid32) {
                    let cur = rec.tags.entry(tname.to_string()).or_insert(0);
                    *cur = (*cur).max(weight);
                }
            }
        }
    } else if let Some(tagids) = obj.get("tagids").and_then(|v| v.as_array()) {
        for (idx, tv) in tagids.iter().enumerate() {
            if let Some(tid) = tv.as_u64() {
                let tid32 = tid as u32;
                if !rec.store_tag_ids.contains(&tid32) {
                    rec.store_tag_ids.push(tid32);
                }
                if let Some(tname) = resolve_tag_id(tid32) {
                    let weight = (200i64 - (idx as i64) * 10).max(10);
                    let cur = rec.tags.entry(tname.to_string()).or_insert(0);
                    *cur = (*cur).max(weight);
                }
            }
        }
    }

    // Categories (player / feature / controller)
    if let Some(cats) = obj.get("categories").and_then(|v| v.as_object()) {
        for arr_key in [
            "supported_player_categoryids",
            "feature_categoryids",
            "controller_categoryids",
        ] {
            if let Some(arr) = cats.get(arr_key).and_then(|v| v.as_array()) {
                for cv in arr {
                    if let Some(cid) = cv.as_u64() {
                        if let Some(cname) = map_store_category_id(cid) {
                            let s = cname.to_string();
                            if !rec.categories.contains(&s) {
                                rec.categories.push(s);
                            }
                        }
                        match cid {
                            28 => rec.controller_support = "full".to_string(),
                            18 if rec.controller_support.is_empty() => {
                                rec.controller_support = "partial".to_string()
                            }
                            54 => rec.vr_support = "only".to_string(),
                            53 if rec.vr_support.is_empty() => {
                                rec.vr_support = "supported".to_string()
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    // Reviews summary
    if let Some(rev) = obj
        .get("reviews")
        .and_then(|v| v.get("summary_filtered"))
        .and_then(|v| v.as_object())
    {
        let total = rev.get("review_count").and_then(|v| v.as_u64()).unwrap_or(0);
        if total > 0 {
            rec.review_total = total;
            if let Some(pct) = rev.get("percent_positive").and_then(|v| v.as_f64()) {
                rec.review_positive_pct = Some(pct);
            }
        }
        if let Some(label) = rev.get("review_score_label").and_then(|v| v.as_str()) {
            if !label.trim().is_empty() {
                rec.review_score_desc = label.trim().to_string();
            }
        }
    }

    // Basic info: description, developers, publishers, official franchises
    if let Some(bi) = obj.get("basic_info").and_then(|v| v.as_object()) {
        if let Some(desc) = bi.get("short_description").and_then(|v| v.as_str()) {
            if !desc.trim().is_empty() {
                rec.short_description = strip_html_tags(desc).chars().take(400).collect();
            }
        }
        if let Some(devs) = bi.get("developers").and_then(|v| v.as_array()) {
            for d in devs {
                if let Some(s) = d.get("name").and_then(|v| v.as_str()).map(|x| x.trim()) {
                    if !s.is_empty() && !rec.developers.iter().any(|x| x == s) {
                        rec.developers.push(s.to_string());
                    }
                }
            }
        }
        if let Some(pubs) = bi.get("publishers").and_then(|v| v.as_array()) {
            let store_pubs: Vec<String> = pubs
                .iter()
                .filter_map(|p| p.get("name").and_then(|v| v.as_str()).map(|x| x.trim()))
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect();
            if !store_pubs.is_empty() {
                // Live Steam Store publishers supersede stale local `appinfo.vdf` publisher strings
                // (e.g. after IP/publisher transfer like Gearbox Publishing -> 2K).
                rec.publishers.clear();
                for s in store_pubs {
                    if !rec.publishers.iter().any(|x| x == &s) {
                        rec.publishers.push(s);
                    }
                }
            }
        }
        if let Some(franchises) = bi.get("franchises").and_then(|v| v.as_array()) {
            for f in franchises {
                if let Some(s) = f.get("name").and_then(|v| v.as_str()).map(|x| x.trim()) {
                    if !s.is_empty() && !rec.steam_franchises.iter().any(|x| x == s) {
                        rec.steam_franchises.push(s.to_string());
                    }
                }
            }
        }
    }

    // Related items: parent_appid for mods / standalone expansions / RTX remasters
    if rec.parent_app_id.is_none() {
        if let Some(pid) = obj
            .get("related_items")
            .and_then(|v| v.get("parent_appid"))
            .and_then(|v| v.as_u64())
        {
            if pid > 0
                && pid != rec.app_id
                && pid != 1289670
                && rec.master_sub_app_id != Some(pid)
            {
                rec.parent_app_id = Some(pid);
            }
        }
    }

    // Release timestamp
    if let Some(ts) = obj
        .get("release")
        .and_then(|v| v.get("steam_release_date"))
        .and_then(|v| v.as_i64())
    {
        if ts > 0 {
            if let Some(dt) = DateTime::from_timestamp(ts, 0) {
                rec.release_year = Some(dt.year());
                rec.release_date_str = dt.format("%Y-%m-%d").to_string();
            }
        }
    }

    // Platforms & Steam Deck compatibility
    if let Some(plats) = obj.get("platforms").and_then(|v| v.as_object()) {
        if plats.get("windows").and_then(|v| v.as_bool()) == Some(true)
            && !rec.os_list.iter().any(|x| x == "windows")
        {
            rec.os_list.push("windows".to_string());
        }
        if plats.get("mac").and_then(|v| v.as_bool()) == Some(true)
            && !rec.os_list.iter().any(|x| x == "macos")
        {
            rec.os_list.push("macos".to_string());
        }
        if plats.get("linux").and_then(|v| v.as_bool()) == Some(true)
            && !rec.os_list.iter().any(|x| x == "linux")
        {
            rec.os_list.push("linux".to_string());
        }
        if let Some(deck) = plats
            .get("steam_deck_compat_category")
            .and_then(|v| v.as_u64())
        {
            rec.steam_deck_category = rec.steam_deck_category.max(deck as u8);
        }
        if let Some(vr) = plats.get("vr_support").and_then(|v| v.as_object()) {
            if vr.get("vrhmd_only").and_then(|v| v.as_bool()) == Some(true) {
                rec.vr_support = "only".to_string();
            } else if vr.get("vrhmd").and_then(|v| v.as_bool()) == Some(true)
                && rec.vr_support.is_empty()
            {
                rec.vr_support = "supported".to_string();
            }
        }
    }

    // Content descriptors (R18 isolation)
    if let Some(cds) = obj.get("content_descriptorids").and_then(|v| v.as_array()) {
        for id in cds {
            if let Some(n) = id.as_u64() {
                let n32 = n as u32;
                if !rec.content_descriptors.contains(&n32) {
                    rec.content_descriptors.push(n32);
                }
            }
        }
    }

    // Localized Store Assets (`small_capsule` for list rows, `header` for detail banners)
    if let Some(assets) = obj.get("assets").and_then(|v| v.as_object()) {
        let fmt = assets
            .get("asset_url_format")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let resolve_asset_url = |key: &str| -> Option<String> {
            let fname = assets.get(key).and_then(|v| v.as_str()).map(|s| s.trim())?;
            if fname.is_empty() {
                return None;
            }
            if fname.starts_with("http://") || fname.starts_with("https://") {
                return Some(fname.to_string());
            }
            if !fmt.is_empty() && fmt.contains("${FILENAME}") {
                let rel = fmt.replace("${FILENAME}", fname);
                if rel.starts_with("http://") || rel.starts_with("https://") {
                    return Some(rel);
                }
                return Some(format!(
                    "https://shared.fastly.steamstatic.com/store_item_assets/{}",
                    rel.trim_start_matches('/')
                ));
            }
            Some(format!(
                "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{}/{}",
                rec.app_id,
                fname.trim_start_matches('/')
            ))
        };

        if let Some(u) = resolve_asset_url("small_capsule") {
            rec.small_capsule = u;
        }
        if let Some(u) = resolve_asset_url("header") {
            rec.header_image = u;
        }
    }

    // Supported languages
    if let Some(langs) = obj.get("supported_languages").and_then(|v| v.as_array()) {
        for l in langs {
            let sup = l.get("supported").and_then(|v| v.as_bool()).unwrap_or(false)
                || l.get("subtitles").and_then(|v| v.as_bool()).unwrap_or(false);
            if !sup {
                continue;
            }
            if let Some(eid) = l.get("elanguage").and_then(|v| v.as_i64()) {
                if let Some(lname) = map_elanguage_id(eid) {
                    let s = lname.to_string();
                    if !rec.supported_languages.contains(&s) {
                        rec.supported_languages.push(s);
                    }
                }
            }
        }
    }
}

pub fn apply_store_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    if obj.get("_delisted").and_then(|v| v.as_bool()).unwrap_or(false) {
        if !rec.is_non_steam && matches!(rec.app_type.as_str(), "game" | "unknown") {
            rec.is_delisted = true;
        }
        return;
    }

    rec.add_source("steam_store");

    if let Some(name) = obj.get("name").and_then(|v| v.as_str()).map(|s| s.trim()) {
        if !name.is_empty() {
            rec.localized_name = name.to_string();
            if rec.name.is_empty() {
                rec.name = name.to_string();
            }
        }
    }

    if let Some(stype) = obj.get("type").and_then(|v| v.as_str()) {
        let s = stype.trim().to_lowercase();
        if !s.is_empty() {
            let is_specific_non_game = !rec.app_type.is_empty()
                && !matches!(rec.app_type.as_str(), "game" | "unknown");
            if !(s == "game" && is_specific_non_game) {
                rec.app_type = s;
            }
        }
    }

    if obj.get("is_free").and_then(|v| v.as_bool()) == Some(true) {
        rec.is_free = true;
    }

    if let Some(desc) = obj.get("short_description").and_then(|v| v.as_str()) {
        rec.short_description = strip_html_tags(desc).chars().take(400).collect();
    }
    if let Some(img) = obj
        .get("capsule_imagev5")
        .or_else(|| obj.get("capsule_image"))
        .and_then(|v| v.as_str())
    {
        rec.small_capsule = img.to_string();
    }
    if let Some(img) = obj.get("header_image").and_then(|v| v.as_str()) {
        rec.header_image = img.to_string();
    }

    if let Some(genres) = obj.get("genres").and_then(|v| v.as_array()) {
        for g in genres {
            if let Some(desc) = g.get("description").and_then(|v| v.as_str()).map(|s| s.trim()) {
                if !desc.is_empty() && !rec.genres.iter().any(|x| x == desc) {
                    rec.genres.push(desc.to_string());
                }
            }
        }
    }

    if let Some(cats) = obj.get("categories").and_then(|v| v.as_array()) {
        for c in cats {
            if let Some(desc) = c.get("description").and_then(|v| v.as_str()).map(|s| s.trim()) {
                if !desc.is_empty() && !rec.categories.iter().any(|x| x == desc) {
                    rec.categories.push(desc.to_string());
                }
            }
            match c.get("id").and_then(|v| v.as_u64()) {
                Some(28) => rec.controller_support = "full".to_string(),
                Some(18) if rec.controller_support.is_empty() => {
                    rec.controller_support = "partial".to_string()
                }
                Some(54) => rec.vr_support = "only".to_string(),
                Some(53) if rec.vr_support.is_empty() => rec.vr_support = "supported".to_string(),
                _ => {}
            }
        }
    }

    if let Some(ctrl) = obj.get("controller_support").and_then(|v| v.as_str()) {
        if !ctrl.is_empty() {
            rec.controller_support = ctrl.to_lowercase();
        }
    }

    if let Some(devs) = obj.get("developers").and_then(|v| v.as_array()) {
        for d in devs {
            if let Some(s) = d.as_str().map(|x| x.trim()) {
                if !s.is_empty() && !rec.developers.iter().any(|x| x == s) {
                    rec.developers.push(s.to_string());
                }
            }
        }
    }

    if let Some(pubs) = obj.get("publishers").and_then(|v| v.as_array()) {
        for p in pubs {
            if let Some(s) = p.as_str().map(|x| x.trim()) {
                if !s.is_empty() && !rec.publishers.iter().any(|x| x == s) {
                    rec.publishers.push(s.to_string());
                }
            }
        }
    }

    if let Some(lang_html) = obj.get("supported_languages").and_then(|v| v.as_str()) {
        let clean = strip_html_tags(lang_html).replace('*', "");
        for part in clean.split([',', '，', '\n']) {
            let lang = part.trim();
            if !lang.is_empty() && !rec.supported_languages.iter().any(|x| x == lang) {
                rec.supported_languages.push(lang.to_string());
            }
        }
    }

    if let Some(plats) = obj.get("platforms").and_then(|v| v.as_object()) {
        if plats.get("windows").and_then(|v| v.as_bool()) == Some(true)
            && !rec.os_list.iter().any(|x| x == "windows")
        {
            rec.os_list.push("windows".to_string());
        }
        if plats.get("mac").and_then(|v| v.as_bool()) == Some(true)
            && !rec.os_list.iter().any(|x| x == "macos")
        {
            rec.os_list.push("macos".to_string());
        }
        if plats.get("linux").and_then(|v| v.as_bool()) == Some(true)
            && !rec.os_list.iter().any(|x| x == "linux")
        {
            rec.os_list.push("linux".to_string());
        }
    }

    if let Some(dstr) = obj
        .get("release_date")
        .and_then(|v| v.get("date"))
        .and_then(|v| v.as_str())
    {
        let trimmed = dstr.trim();
        if !trimmed.is_empty() {
            rec.release_date_str = trimmed.to_string();
            if let Some(yr) = parse_release_year(trimmed) {
                rec.release_year = Some(yr);
            }
        }
    }

    if let Some(score) = obj
        .get("metacritic")
        .and_then(|v| v.get("score"))
        .and_then(|v| v.as_u64())
    {
        if score > 0 {
            rec.metacritic_score = Some(score as u32);
        }
    }

    if let Some(ids) = obj
        .get("content_descriptors")
        .and_then(|v| v.get("ids"))
        .and_then(|v| v.as_array())
    {
        for id in ids {
            if let Some(n) = id.as_u64() {
                let n32 = n as u32;
                if !rec.content_descriptors.contains(&n32) {
                    rec.content_descriptors.push(n32);
                }
            }
        }
    }

    if let Some(total) = obj
        .get("achievements")
        .and_then(|v| v.get("total"))
        .and_then(|v| v.as_u64())
    {
        rec.achievements_total = rec.achievements_total.max(total as u32);
    }
}

/// Parse Steam's official `https://store.steampowered.com/tagdata/populartags/english` array
/// (`[{"tagid": 19, "name": "Action"}, ...]`) into a fast `HashMap<u32, String>`.
pub fn parse_populartags_json(raw: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return map;
    };
    for item in items {
        let tid = item
            .get("tagid")
            .and_then(|v| v.as_u64())
            .or_else(|| item.get("tagid").and_then(|v| v.as_str()?.parse::<u64>().ok()));
        let name = item.get("name").and_then(|v| v.as_str()).map(|s| s.trim());
        if let (Some(tid), Some(name)) = (tid, name) {
            if !name.is_empty() {
                map.insert(tid as u32, name.to_string());
            }
        }
    }
    map
}

/// Resolve any `store_tag_ids` on `rec` that weren't in the static table using a dynamic `populartags` map.
pub fn backfill_unresolved_tag_ids(rec: &mut GameRecord, extra: &HashMap<u32, String>) {
    for (idx, &tid) in rec.store_tag_ids.iter().enumerate() {
        if resolve_tag_id(tid).is_some() {
            continue;
        }
        if let Some(name) = extra.get(&tid) {
            let weight = (180i64 - (idx as i64) * 8).max(10);
            let cur = rec.tags.entry(name.clone()).or_insert(0);
            *cur = (*cur).max(weight);
        }
    }
}

/// Apply metadata returned by `https://api.steamcmd.net/v1/info/<appid>` (Steam PICS archive),
/// recovering `store_tags`, developers, publishers, release year, languages, and OS support
/// even for delisted or region-locked Steam apps.
pub fn apply_steamcmd_payload(
    rec: &mut GameRecord,
    data: &Value,
    extra_tags: Option<&HashMap<u32, String>>,
) {
    let aid_str = rec.app_id.to_string();
    let common = data
        .get("data")
        .and_then(|d| d.get(&aid_str))
        .and_then(|a| a.get("common"))
        .or_else(|| data.get("common"))
        .and_then(|v| v.as_object());
    let Some(common) = common else {
        return;
    };

    rec.add_source("steamcmd");

    if rec.name.is_empty() {
        if let Some(name) = common.get("name").and_then(|v| v.as_str()).map(|s| s.trim()) {
            if !name.is_empty() {
                rec.name = name.to_string();
            }
        }
    }

    if let Some(loc_map) = common.get("name_localized").and_then(|v| v.as_object()) {
        if rec.name_schinese.is_empty() {
            if let Some(zh) = loc_map
                .get("schinese")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                rec.name_schinese = zh.to_string();
            }
        }
        if rec.name_tchinese.is_empty() {
            if let Some(tw) = loc_map
                .get("tchinese")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                rec.name_tchinese = tw.to_string();
            }
        }
    }

    if let Some(t) = common.get("type").and_then(|v| v.as_str()) {
        let low = t.trim().to_lowercase();
        if !low.is_empty()
            && (rec.app_type == "unknown"
                || rec.app_type.is_empty()
                || (rec.app_type == "game" && low != "game"))
        {
            rec.app_type = low;
        }
    }

    if common.get("exfgls").and_then(|v| v.as_i64()).map(|n| n != 0).unwrap_or(false)
        || common.get("exfgls").and_then(|v| v.as_str()).map(|s| s.trim() == "1").unwrap_or(false)
    {
        rec.exclude_from_family_sharing = true;
    }

    rec.has_community_hub = common
        .get("community_hub_visible")
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok())))
        .map(|n| n != 0)
        .unwrap_or(false);

    if common
        .get("app_retired_publisher_request")
        .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok())))
        .map(|n| n != 0)
        .unwrap_or(false)
    {
        rec.is_retired_by_publisher = true;
    }

    if let Some(ms_val) = common.get("mastersubs_granting_app") {
        let parsed_ms = ms_val
            .as_u64()
            .filter(|&n| n > 1)
            .or_else(|| {
                ms_val.as_str().and_then(|s| {
                    s.split(|c: char| !c.is_ascii_digit())
                        .filter_map(|p| p.parse::<u64>().ok())
                        .find(|&n| n > 1)
                })
            })
            .or_else(|| {
                ms_val.as_object().and_then(|m| {
                    m.values()
                        .filter_map(|v| {
                            v.as_u64()
                                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
                        })
                        .find(|&n| n > 1)
                })
            });
        if let Some(ms) = parsed_ms {
            rec.master_sub_app_id = Some(ms);
        }
    }

    if rec.parent_app_id.is_none() {
        let parsed_parent = common
            .get("parent")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.trim().parse::<u64>().ok()))
            .or_else(|| {
                let ext = data
                    .get("data")
                    .and_then(|d| d.get(&aid_str))
                    .and_then(|a| a.get("extended"))
                    .or_else(|| data.get("extended"))?;
                ["mustownapptopurchase", "dlcforappid"]
                    .iter()
                    .find_map(|k| {
                        ext.get(*k).and_then(|v| {
                            v.as_u64().or_else(|| v.as_str()?.trim().parse::<u64>().ok())
                        })
                    })
            });
        if let Some(pid) = parsed_parent {
            if pid > 0
                && pid != rec.app_id
                && pid != 1289670
                && rec.master_sub_app_id != Some(pid)
            {
                rec.parent_app_id = Some(pid);
            }
        }
    }

    if let Some(dev) = common
        .get("developer")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
    {
        if !dev.is_empty() && !rec.developers.iter().any(|x| x == dev) {
            rec.developers.push(dev.to_string());
        }
    }
    if let Some(pub_name) = common
        .get("publisher")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
    {
        if !pub_name.is_empty() && !rec.publishers.iter().any(|x| x == pub_name) {
            rec.publishers.push(pub_name.to_string());
        }
    }
    if let Some(assocs) = common.get("associations").and_then(|v| v.as_object()) {
        for assoc in assocs.values() {
            let atype = assoc
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let aname = assoc
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .unwrap_or("");
            if aname.is_empty() {
                continue;
            }
            match atype.as_str() {
                "developer" if !rec.developers.iter().any(|x| x == aname) => {
                    rec.developers.push(aname.to_string());
                }
                "publisher" if !rec.publishers.iter().any(|x| x == aname) => {
                    rec.publishers.push(aname.to_string());
                }
                "franchise" if !rec.steam_franchises.iter().any(|x| x == aname) => {
                    rec.steam_franchises.push(aname.to_string());
                }
                _ => {}
            }
        }
    }

    if rec.release_year.is_none() {
        let ts = common
            .get("steam_release_date")
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse::<i64>().ok()));
        if let Some(ts) = ts {
            if ts > 0 {
                if let Some(dt) = DateTime::from_timestamp(ts, 0) {
                    rec.release_year = Some(dt.year());
                    if rec.release_date_str.is_empty() {
                        rec.release_date_str = dt.format("%Y-%m-%d").to_string();
                    }
                }
            }
        }
    }

    if let Some(store_tags) = common.get("store_tags").and_then(|v| v.as_object()) {
        let mut pairs: Vec<(usize, u32)> = store_tags
            .iter()
            .filter_map(|(k, v)| {
                let ord = k.parse::<usize>().unwrap_or(99);
                let tid = v
                    .as_u64()
                    .or_else(|| v.as_str()?.parse::<u64>().ok())? as u32;
                Some((ord, tid))
            })
            .collect();
        pairs.sort_by_key(|(ord, _)| *ord);
        for (idx, (_, tid)) in pairs.into_iter().enumerate() {
            if !rec.store_tag_ids.contains(&tid) {
                rec.store_tag_ids.push(tid);
            }
            if let Some(tname) = resolve_tag_id_with_extra(tid, extra_tags) {
                let weight = (200i64 - (idx as i64) * 10).max(10);
                let cur = rec.tags.entry(tname).or_insert(0);
                *cur = (*cur).max(weight);
            }
        }
    }

    if let Some(oslist) = common.get("oslist").and_then(|v| v.as_str()) {
        for os in oslist.split(',') {
            let trimmed = os.trim().to_lowercase();
            if matches!(trimmed.as_str(), "windows" | "macos" | "linux")
                && !rec.os_list.iter().any(|x| x == &trimmed)
            {
                rec.os_list.push(trimmed);
            }
        }
    }

    if let Some(langs) = common.get("languages").and_then(|v| v.as_object()) {
        for (lang_key, val) in langs {
            let enabled = val.as_i64() == Some(1) || val.as_str() == Some("1");
            if !enabled {
                continue;
            }
            let mapped = match lang_key.to_lowercase().as_str() {
                "schinese" => "简体中文",
                "tchinese" => "繁体中文",
                "english" => "English",
                "japanese" => "Japanese",
                _ => continue,
            };
            if !rec.supported_languages.iter().any(|x| x == mapped) {
                rec.supported_languages.push(mapped.to_string());
            }
        }
    }
}

pub fn apply_steamspy_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    rec.add_source("steamspy");
    if rec.name.is_empty() {
        if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
            rec.name = n.to_string();
        }
    }
    if let Some(tags) = obj.get("tags").and_then(|v| v.as_object()) {
        for (tname, votes) in tags {
            let v = votes.as_i64().unwrap_or(10);
            let entry = rec.tags.entry(tname.clone()).or_insert(0);
            *entry = (*entry).max(v);
        }
    }
    if let Some(med) = obj.get("median_forever").and_then(|v| v.as_u64()) {
        rec.median_playtime_minutes = rec.median_playtime_minutes.max(med);
    }
    if let Some(dev) = obj.get("developer").and_then(|v| v.as_str()) {
        for d in dev.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if !rec.developers.iter().any(|x| x == d) {
                rec.developers.push(d.to_string());
            }
        }
    }
    if let Some(pub_str) = obj.get("publisher").and_then(|v| v.as_str()) {
        for p in pub_str.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if !rec.publishers.iter().any(|x| x == p) {
                rec.publishers.push(p.to_string());
            }
        }
    }
    let price = obj.get("price").and_then(|v| v.as_str()).unwrap_or("");
    let init_price = obj.get("initialprice").and_then(|v| v.as_str()).unwrap_or("");
    if price == "0" && init_price == "0" && !rec.is_delisted {
        rec.is_free = true;
    }
}

pub fn apply_reviews_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    let total = obj.get("total_reviews").and_then(|v| v.as_u64()).unwrap_or(0);
    let pos = obj.get("total_positive").and_then(|v| v.as_u64()).unwrap_or(0);
    if total > 0 {
        rec.review_total = total;
        rec.review_positive_pct = Some(((pos as f64 / total as f64) * 1000.0).round() / 10.0);
    }
    if let Some(desc) = obj.get("review_score_desc").and_then(|v| v.as_str()) {
        if !desc.trim().is_empty() {
            rec.review_score_desc = desc.trim().to_string();
        }
    }
}

pub fn apply_achievements_payload(rec: &mut GameRecord, data: &Value) {
    let total = data.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let unlocked = data.get("unlocked").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if total > 0 {
        rec.achievements_total = total;
        rec.achievements_unlocked = unlocked;
    }
}

#[derive(Debug, Clone, Default)]
pub struct WikiRawEntry {
    pub series: Vec<String>,
    pub series_zh: Vec<String>,
    pub genres: Vec<String>,
    pub modes: Vec<String>,
    pub providers: Vec<String>,
}

impl WikiRawEntry {
    fn push_unique(vec: &mut Vec<String>, val: String) {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return;
        }
        if !vec.iter().any(|x| x.eq_ignore_ascii_case(trimmed)) {
            vec.push(trimmed.to_string());
        }
    }

    pub fn merge_from(&mut self, other: &WikiRawEntry) {
        for s in &other.series {
            Self::push_unique(&mut self.series, s.clone());
        }
        for s in &other.series_zh {
            Self::push_unique(&mut self.series_zh, s.clone());
        }
        for g in &other.genres {
            Self::push_unique(&mut self.genres, g.clone());
        }
        for m in &other.modes {
            Self::push_unique(&mut self.modes, m.clone());
        }
        for p in &other.providers {
            Self::push_unique(&mut self.providers, p.clone());
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "series": self.series,
            "series_zh": self.series_zh,
            "genres": self.genres,
            "modes": self.modes,
            "providers": self.providers,
        })
    }
}

pub fn clean_wiki_series_label(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some(rest) = s.strip_prefix("Series:").or_else(|| s.strip_prefix("series:")) {
        s = rest.trim().to_string();
    }
    for suffix in [
        " (video game series)",
        " (computer game series)",
        " (game series)",
        " (media franchise)",
        " (franchise)",
        " (series)",
        " video game series",
        " game series",
        " media franchise",
        " franchise",
        " series",
        "（电子游戏系列）",
        " (电子游戏系列)",
        "（游戏系列）",
        " (游戏系列)",
        "电子游戏系列",
        "游戏系列",
        "系列",
    ] {
        if s.to_lowercase().ends_with(&suffix.to_lowercase()) && s.len() > suffix.len() + 1 {
            let cut = s.len() - suffix.len();
            if s.is_char_boundary(cut) {
                s = s[..cut].trim().to_string();
            }
        }
    }
    let low = s.to_lowercase();
    if matches!(
        low.as_str(),
        "" | "video game" | "game" | "steam" | "indie" | "pc" | "windows"
    ) {
        return String::new();
    }
    s
}

pub fn parse_wikidata_bindings(data: &Value) -> BTreeMap<u64, WikiRawEntry> {
    let mut out: BTreeMap<u64, WikiRawEntry> = BTreeMap::new();
    let Some(bindings) = data.pointer("/results/bindings").and_then(|v| v.as_array()) else {
        return out;
    };

    let split_pipe = |row: &Value, field: &str| -> Vec<String> {
        row.get(field)
            .and_then(|v| v.get("value"))
            .and_then(|v| v.as_str())
            .map(|s| {
                s.split('|')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };

    for row in bindings {
        let Some(aid) = row
            .pointer("/steamId/value")
            .and_then(|v| v.as_str())
            .and_then(|s| s.trim().parse::<u64>().ok())
        else {
            continue;
        };
        let entry = out.entry(aid).or_default();
        WikiRawEntry::push_unique(&mut entry.providers, "wikidata".to_string());

        for raw in split_pipe(row, "seriesEns")
            .into_iter()
            .chain(split_pipe(row, "franEns"))
        {
            let cleaned = clean_wiki_series_label(&raw);
            if !cleaned.is_empty() {
                WikiRawEntry::push_unique(&mut entry.series, cleaned);
            }
        }
        for raw in split_pipe(row, "seriesZhs")
            .into_iter()
            .chain(split_pipe(row, "franZhs"))
        {
            let cleaned = clean_wiki_series_label(&raw);
            if !cleaned.is_empty() {
                WikiRawEntry::push_unique(&mut entry.series_zh, cleaned);
            }
        }
        for g in split_pipe(row, "genreEns") {
            WikiRawEntry::push_unique(&mut entry.genres, g);
        }
        for m in split_pipe(row, "modeEns") {
            WikiRawEntry::push_unique(&mut entry.modes, m);
        }
    }
    out
}

pub fn parse_pcgw_cargo_items(
    data: &Value,
    allowed_ids: &HashSet<u64>,
) -> BTreeMap<u64, WikiRawEntry> {
    let mut out: BTreeMap<u64, WikiRawEntry> = BTreeMap::new();
    let Some(items) = data.get("cargoquery").and_then(|v| v.as_array()) else {
        return out;
    };

    let split_comma = |title: &Value, key: &str| -> Vec<String> {
        title
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| {
                s.split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };

    for item in items {
        let Some(title) = item.get("title") else {
            continue;
        };
        let ids_raw = title
            .get("Steam AppID")
            .or_else(|| title.get("Steam_AppID"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let matched_ids: Vec<u64> = ids_raw
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|s| s.parse::<u64>().ok())
            .filter(|id| allowed_ids.is_empty() || allowed_ids.contains(id))
            .collect();
        if matched_ids.is_empty() {
            continue;
        }

        let series_list: Vec<String> = split_comma(title, "Series")
            .into_iter()
            .map(|s| clean_wiki_series_label(&s))
            .filter(|s| !s.is_empty())
            .collect();
        let genres_list = split_comma(title, "Genres");
        let modes_list = split_comma(title, "Modes");

        for aid in matched_ids {
            let entry = out.entry(aid).or_default();
            WikiRawEntry::push_unique(&mut entry.providers, "pcgamingwiki".to_string());
            for s in &series_list {
                WikiRawEntry::push_unique(&mut entry.series, s.clone());
            }
            for g in &genres_list {
                WikiRawEntry::push_unique(&mut entry.genres, g.clone());
            }
            for m in &modes_list {
                WikiRawEntry::push_unique(&mut entry.modes, m.clone());
            }
        }
    }
    out
}

pub fn apply_wiki_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    if obj.get("_not_found").and_then(|v| v.as_bool()).unwrap_or(false) {
        return;
    }
    rec.wiki_enriched = true;
    if let Some(provs) = obj.get("providers").and_then(|v| v.as_array()) {
        for p in provs.iter().filter_map(|v| v.as_str()) {
            rec.add_source(p);
        }
    } else {
        rec.add_source("wiki");
    }

    let get_str_vec = |key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };

    let series_en = get_str_vec("series");
    let mut series_zh = get_str_vec("series_zh");

    // Prefer Simplified Chinese Wikidata labels (zh-hans / zh-cn) ahead of Traditional (zh)
    // since GROUP_CONCAT returns language variants in arbitrary order.
    series_zh.sort_by_key(|s| crate::zh_conv::traditional_char_count(s));

    // Combine Chinese + English series labels cleanly so unknown series still display in Chinese!
    if !series_en.is_empty() && !series_zh.is_empty() {
        let zh = &series_zh[0];
        let en = &series_en[0];
        let combined = if zh.eq_ignore_ascii_case(en) {
            zh.clone()
        } else {
            format!("{} / {}", zh, en)
        };
        if !rec.wiki_series.contains(&combined) {
            rec.wiki_series.push(combined);
        }
    }
    for s in series_zh.into_iter().chain(series_en.into_iter()) {
        if !rec.wiki_series.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
            rec.wiki_series.push(s);
        }
    }
    for g in get_str_vec("genres") {
        if !rec.wiki_genres.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
            rec.wiki_genres.push(g);
        }
    }
    for m in get_str_vec("modes") {
        if !rec.wiki_game_modes.iter().any(|x| x.eq_ignore_ascii_case(&m)) {
            rec.wiki_game_modes.push(m);
        }
    }
}

/// Targeted heuristic filter so VNDB batch queries focus strictly on visual novels,
/// Galgames, anime ADV, and known VN publishers — avoiding unnecessary queries on regular
/// indie/adventure/action libraries that would quickly trigger VNDB's SQL-CPU 429 limit.
pub fn should_query_vndb(rec: &GameRecord) -> bool {
    let mut has_strong_vn_tag = false;
    let mut has_soft_vn_tag = false;
    let mut has_non_vn = false;

    for raw in rec
        .tags
        .keys()
        .chain(rec.genres.iter())
        .chain(rec.wiki_genres.iter())
        .chain(rec.igdb_genres.iter())
    {
        let low = raw.trim().to_lowercase();
        if matches!(
            low.as_str(),
            "visual novel"
                | "dating sim"
                | "otome"
                | "eroge"
                | "kinetic novel"
                | "视觉小说"
                | "視覺小說"
                | "恋爱模拟"
                | "戀愛模擬"
                | "文字冒险"
                | "文字冒險"
        ) || low.contains("visual novel")
            || low.contains("eroge")
        {
            has_strong_vn_tag = true;
        }
        if matches!(
            low.as_str(),
            "anime"
                | "choose your own adventure"
                | "interactive fiction"
                | "romance"
                | "动漫"
                | "動漫"
                | "恋爱"
                | "戀愛"
        ) {
            has_soft_vn_tag = true;
        }
        if matches!(
            low.as_str(),
            "fps"
                | "first-person shooter"
                | "racing"
                | "sports"
                | "grand strategy"
                | "city builder"
                | "battle royale"
                | "moba"
                | "real-time strategy"
                | "rts"
                | "souls-like"
                | "platformer"
                | "roguelike"
                | "roguelite"
                | "fighting"
                | "hack and slash"
                | "竞速"
                | "體育"
                | "体育"
        ) {
            has_non_vn = true;
        }
    }

    if has_strong_vn_tag {
        return true;
    }

    // Known VN studios (from catalog) or major VN localization publishers
    let cat = crate::catalog::active_catalog();
    let vn_pub_signals = [
        "nekonyan",
        "hikari field",
        "shiravune",
        "sekai project",
        "jast",
        "mangagamer",
        "denpasoft",
        "frontwing",
        "prototype",
        "visualarts",
        "kagura",
        "nekoday",
        "sakuragame",
        "entergram",
        "dramatic create",
        "bushiroad",
        "aniplex",
        "pqube",
    ];
    for creator in rec.developers.iter().chain(rec.publishers.iter()) {
        if cat
            .match_studio(creator)
            .map(|s| s.category == "vn")
            .unwrap_or(false)
        {
            return true;
        }
        let low = creator.to_lowercase();
        if vn_pub_signals.iter().any(|p| low.contains(p)) {
            return true;
        }
    }

    if has_non_vn {
        return false;
    }
    if has_soft_vn_tag {
        return true;
    }

    // Japanese Kana in title is a strong signal for untranslated / Japanese ADV titles
    [&rec.name, &rec.localized_name, &rec.name_schinese]
        .iter()
        .any(|t| t.chars().any(|c| matches!(c as u32, 0x3040..=0x30FF)))
}

pub fn parse_vndb_releases(
    data: &Value,
    allowed_ids: &HashSet<u64>,
) -> BTreeMap<u64, Value> {
    let mut out: BTreeMap<u64, Value> = BTreeMap::new();
    let Some(results) = data.get("results").and_then(|v| v.as_array()) else {
        return out;
    };

    for rel in results {
        let mut steam_ids: Vec<u64> = Vec::new();
        if let Some(extlinks) = rel.get("extlinks").and_then(|v| v.as_array()) {
            for link in extlinks {
                let is_steam = link
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.eq_ignore_ascii_case("steam"))
                    .unwrap_or(false);
                if !is_steam {
                    continue;
                }
                if let Some(aid) = link
                    .get("id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                {
                    if (allowed_ids.is_empty() || allowed_ids.contains(&aid))
                        && !steam_ids.contains(&aid)
                    {
                        steam_ids.push(aid);
                    }
                }
            }
        }
        if steam_ids.is_empty() {
            continue;
        }

        let mut developers: Vec<String> = Vec::new();
        let mut push_dev = |raw: &str| {
            let trimmed = raw.trim();
            if !trimmed.is_empty()
                && !developers.iter().any(|d| d.eq_ignore_ascii_case(trimmed))
            {
                developers.push(trimmed.to_string());
            }
        };

        let mut vn_id = String::new();
        let mut title = rel
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if let Some(vns) = rel.get("vns").and_then(|v| v.as_array()) {
            if let Some(first_vn) = vns.first() {
                if let Some(id) = first_vn.get("id").and_then(|v| v.as_str()) {
                    vn_id = id.to_string();
                }
                if let Some(t) = first_vn.get("title").and_then(|v| v.as_str()) {
                    if !t.trim().is_empty() {
                        title = t.trim().to_string();
                    }
                }
            }
            for vn in vns {
                if let Some(devs) = vn.get("developers").and_then(|v| v.as_array()) {
                    for d in devs {
                        if let Some(name) = d.get("name").and_then(|v| v.as_str()) {
                            push_dev(name);
                        }
                    }
                }
            }
        }

        if let Some(prods) = rel.get("producers").and_then(|v| v.as_array()) {
            for p in prods {
                if p.get("developer").and_then(|v| v.as_bool()).unwrap_or(false) {
                    if let Some(name) = p.get("name").and_then(|v| v.as_str()) {
                        push_dev(name);
                    }
                }
            }
        }

        let payload = json!({
            "vn_id": vn_id,
            "title": title,
            "developers": developers,
            "minage": rel.get("minage").cloned().unwrap_or(Value::Null),
        });
        for aid in steam_ids {
            out.entry(aid).or_insert_with(|| payload.clone());
        }
    }
    out
}

pub fn apply_vndb_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    if obj
        .get("_not_found")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return;
    }
    rec.add_source("vndb");
    if let Some(devs) = obj.get("developers").and_then(|v| v.as_array()) {
        for dev in devs.iter().filter_map(|v| v.as_str()) {
            let trimmed = dev.trim();
            if !trimmed.is_empty()
                && !rec
                    .developers
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(trimmed))
            {
                rec.developers.push(trimmed.to_string());
            }
        }
    }
    if !rec
        .wiki_genres
        .iter()
        .any(|g| g.eq_ignore_ascii_case("Visual Novel"))
    {
        rec.wiki_genres.push("Visual Novel".to_string());
    }
}

pub fn apply_igdb_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    if obj.get("_not_found").and_then(|v| v.as_bool()).unwrap_or(false) {
        return;
    }
    rec.add_source("igdb");
    if let Some(id) = obj.get("id").and_then(|v| v.as_u64()) {
        rec.igdb_id = Some(id);
    }
    if rec.name.is_empty() {
        if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
            rec.name = n.trim().to_string();
        }
    }

    let extract_names = |key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| {
                        x.get("name")
                            .and_then(|n| n.as_str())
                            .or_else(|| x.as_str())
                            .map(|s| s.trim().to_string())
                    })
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };

    for g in extract_names("genres") {
        if !rec.igdb_genres.contains(&g) {
            rec.igdb_genres.push(g);
        }
    }
    for t in extract_names("themes") {
        if !rec.igdb_themes.contains(&t) {
            rec.igdb_themes.push(t);
        }
    }
    for p in extract_names("player_perspectives") {
        if !rec.igdb_perspectives.contains(&p) {
            rec.igdb_perspectives.push(p);
        }
    }
    for m in extract_names("game_modes") {
        if !rec.igdb_game_modes.contains(&m) {
            rec.igdb_game_modes.push(m);
        }
    }
    for c in extract_names("collections") {
        if !rec.igdb_collections.contains(&c) {
            rec.igdb_collections.push(c);
        }
    }
    for f in extract_names("franchises") {
        if !rec.igdb_franchises.contains(&f) {
            rec.igdb_franchises.push(f);
        }
    }

    let rating = obj
        .get("aggregated_rating")
        .and_then(|v| v.as_f64())
        .or_else(|| obj.get("total_rating").and_then(|v| v.as_f64()));
    if let Some(r) = rating {
        if r > 0.0 {
            rec.igdb_rating = Some((r * 10.0).round() / 10.0);
        }
    }

    if rec.release_year.is_none() {
        if let Some(ts) = obj.get("first_release_date").and_then(|v| v.as_i64()) {
            if ts > 0 {
                if let Some(dt) = DateTime::from_timestamp(ts, 0) {
                    rec.release_year = Some(dt.year());
                    rec.release_date_str = dt.format("%Y-%m-%d").to_string();
                }
            }
        }
    }
}

pub fn apply_ai_payload(rec: &mut GameRecord, data: &Value) {
    let Some(obj) = data.as_object() else {
        return;
    };
    rec.ai_enriched = true;
    rec.add_source("ai");
    if let Some(tags) = obj.get("tags").and_then(|v| v.as_array()) {
        rec.ai_genres = tags
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        for t in &rec.ai_genres {
            let cur = rec.tags.entry(t.clone()).or_insert(0);
            *cur = (*cur).max(300);
        }
    }
    if let Some(s) = obj.get("series").and_then(|v| v.as_str()) {
        rec.ai_series = s.trim().to_string();
    }
    rec.ai_is_nsfw = obj.get("is_nsfw").and_then(|v| v.as_bool()).unwrap_or(false);
    rec.ai_is_utility = obj.get("is_utility").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(n) = obj.get("notes").and_then(|v| v.as_str()) {
        rec.ai_notes = n.trim().to_string();
    }
}

/// Per-language SQLite cache bucket key for `IStoreBrowseService` responses
/// (includes localized names + localized `assets.small_capsule` / `assets.header`).
pub fn store_browse_cache_key(language: &str) -> String {
    format!(
        "store_browse_{}",
        crate::i18n::UiLang::from_code(language).steam_code()
    )
}

/// Live connectivity status for a remote metadata source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeState {
    Idle,
    Checking,
    Online(u64),
    Blocked(String),
    Disabled,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct SourceProbeResult {
    pub id: &'static str,
    pub state: ProbeState,
}

/// Concurrently probe the 4 real external metadata sources (Steam, Wikidata, PCGamingWiki, IGDB)
/// using the user's configured proxy and a short 6-second timeout.
pub async fn probe_data_sources(config: &AppConfig) -> Vec<SourceProbeResult> {
    let client = build_http_client(&config.proxy_url, 6);

    // 1. Steam Store Batch / Web API
    let c_steam = client.clone();
    let f_steam = async move {
        let t0 = std::time::Instant::now();
        let url = "https://api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json=%7B%22ids%22%3A%5B%7B%22appid%22%3A730%7D%5D%2C%22context%22%3A%7B%22language%22%3A%22english%22%2C%22country_code%22%3A%22US%22%7D%2C%22data_request%22%3A%7B%22include_basic_info%22%3Afalse%7D%7D";
        let state = match c_steam.get(url).send().await {
            Ok(resp) if resp.status().is_success() => {
                ProbeState::Online(t0.elapsed().as_millis() as u64)
            }
            Ok(resp) => ProbeState::Blocked(format!("HTTP {}", resp.status().as_u16())),
            Err(e) => ProbeState::Error(short_net_err(&e)),
        };
        SourceProbeResult { id: "steam", state }
    };

    // 2. Wikidata SPARQL (always probe network connectivity regardless of switch)
    let c_wd = client.clone();
    let f_wd = async move {
        let t0 = std::time::Instant::now();
        let url = "https://query.wikidata.org/sparql?query=ASK%20%7B%7D&format=json";
        let state = match c_wd
            .get(url)
            .header("Accept", "application/sparql-results+json")
            .header("User-Agent", "SteamFolio/1.0 (+https://github.com/oXnMe/steamfolio)")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                ProbeState::Online(t0.elapsed().as_millis() as u64)
            }
            Ok(resp) => ProbeState::Blocked(format!("HTTP {}", resp.status().as_u16())),
            Err(e) => ProbeState::Error(short_net_err(&e)),
        };
        SourceProbeResult {
            id: "wikidata",
            state,
        }
    };

    // 3. PCGamingWiki Cargo API (always probe network connectivity regardless of switch)
    let c_pcgw = client.clone();
    let f_pcgw = async move {
        let t0 = std::time::Instant::now();
        let url = "https://www.pcgamingwiki.com/w/api.php?action=query&meta=siteinfo&format=json";
        let state = match c_pcgw
            .get(url)
            .header("User-Agent", "SteamFolio/1.0 (+https://github.com/oXnMe/steamfolio)")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                ProbeState::Online(t0.elapsed().as_millis() as u64)
            }
            Ok(resp) => ProbeState::Blocked(format!("HTTP {}", resp.status().as_u16())),
            Err(e) => ProbeState::Error(short_net_err(&e)),
        };
        SourceProbeResult {
            id: "pcgamingwiki",
            state,
        }
    };

    // 3.5. VNDB Kana API v2 (keyless visual novel / Galgame database)
    let c_vndb = client.clone();
    let f_vndb = async move {
        let t0 = std::time::Instant::now();
        let url = "https://api.vndb.org/kana/schema";
        let state = match c_vndb
            .get(url)
            .header("User-Agent", "SteamFolio/1.0 (+https://github.com/oXnMe/steamfolio)")
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                ProbeState::Online(t0.elapsed().as_millis() as u64)
            }
            Ok(resp) => ProbeState::Blocked(format!("HTTP {}", resp.status().as_u16())),
            Err(e) => ProbeState::Error(short_net_err(&e)),
        };
        SourceProbeResult { id: "vndb", state }
    };

    // 4. IGDB (ALWAYS probe connectivity regardless of `igdb.enabled`!
    //    - If Twitch keys are configured: verify Twitch OAuth token + latency
    //    - If Twitch keys are not configured: probe IGDB API edge reachability + latency)
    let c_igdb = client.clone();
    let igdb_cfg = config.igdb.clone();
    let f_igdb = async move {
        let has_keys = !igdb_cfg.client_id.trim().is_empty()
            && !igdb_cfg.client_secret.trim().is_empty();
        let t0 = std::time::Instant::now();
        let state = if has_keys {
            match c_igdb
                .post("https://id.twitch.tv/oauth2/token")
                .form(&[
                    ("client_id", igdb_cfg.client_id.trim()),
                    ("client_secret", igdb_cfg.client_secret.trim()),
                    ("grant_type", "client_credentials"),
                ])
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    ProbeState::Online(t0.elapsed().as_millis() as u64)
                }
                Ok(resp) if matches!(resp.status().as_u16(), 400 | 401 | 403) => {
                    ProbeState::Blocked(format!("Auth HTTP {}", resp.status().as_u16()))
                }
                Ok(resp) => ProbeState::Blocked(format!("HTTP {}", resp.status().as_u16())),
                Err(e) => ProbeState::Error(short_net_err(&e)),
            }
        } else {
            match c_igdb
                .get("https://api.igdb.com/v4/games")
                .header("User-Agent", "SteamFolio/1.0 (+https://github.com/oXnMe/steamfolio)")
                .send()
                .await
            {
                // IGDB API edge returns 401/403 when reachable without auth headers
                Ok(resp) if matches!(resp.status().as_u16(), 200 | 400 | 401 | 403) => {
                    ProbeState::Online(t0.elapsed().as_millis() as u64)
                }
                Ok(resp) => ProbeState::Blocked(format!("HTTP {}", resp.status().as_u16())),
                Err(e) => ProbeState::Error(short_net_err(&e)),
            }
        };
        SourceProbeResult { id: "igdb", state }
    };

    let (r1, r2, r3, r_vndb, r4) = tokio::join!(f_steam, f_wd, f_pcgw, f_vndb, f_igdb);
    vec![r1, r2, r3, r_vndb, r4]
}

fn short_net_err(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "Timeout".into()
    } else if e.is_connect() {
        "Connect Failed".into()
    } else {
        "Network Error".into()
    }
}

/// Download a localized Steam `small_capsule` or `header_image` on demand into
/// `<data_dir>/artwork_cache/<lang>/<appid>_{small|header}.jpg`, prioritizing:
/// 1) Exact URL from `IStoreBrowseService` `assets` or `appinfo.vdf`
/// 2) Localized Steam CDN path (`capsule_231x87_<lang>.jpg` or `header_<lang>.jpg`)
/// 3) English/default Steam CDN path (`capsule_231x87.jpg` or `header.jpg`)
pub async fn download_artwork_to_cache(
    client: &Client,
    app_id: u64,
    language: &str,
    is_header: bool,
    metadata_url: Option<&str>,
    data_dir: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let lang_code = crate::i18n::UiLang::from_code(language).steam_code();
    let dir = data_dir.join("artwork_cache").join(lang_code);
    let _ = std::fs::create_dir_all(&dir);
    let slot = if is_header { "header" } else { "small" };
    let target = dir.join(format!("{}_{}.jpg", app_id, slot));
    if target.exists() && target.metadata().map(|m| m.len() > 256).unwrap_or(false) {
        return Some(target);
    }

    let mut candidates: Vec<String> = Vec::with_capacity(4);
    if let Some(u) = metadata_url {
        let trimmed = u.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            candidates.push(trimmed.to_string());
        }
    }
    let base = format!(
        "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{}",
        app_id
    );
    if is_header {
        if lang_code != "english" {
            candidates.push(format!("{}/header_{}.jpg", base, lang_code));
        }
        candidates.push(format!("{}/header.jpg", base));
    } else {
        if lang_code != "english" {
            candidates.push(format!("{}/capsule_231x87_{}.jpg", base, lang_code));
        }
        candidates.push(format!("{}/capsule_231x87.jpg", base));
    }

    for url in candidates {
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                let is_img = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(|ct| ct.starts_with("image/"))
                    .unwrap_or(true);
                if !is_img {
                    continue;
                }
                if let Ok(bytes) = resp.bytes().await {
                    if bytes.len() > 256 {
                        let tmp = dir.join(format!("{}_{}.tmp", app_id, slot));
                        if std::fs::write(&tmp, &bytes).is_ok() {
                            let _ = std::fs::rename(&tmp, &target);
                            return Some(target);
                        }
                    }
                }
            }
        }
    }
    None
}
