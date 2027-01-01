//! Decoupled, hot-updatable community knowledge catalog (`catalog.v1.json`).
//!
//! Architecture:
//! - Ships an embedded baseline (`data/catalog.v1.json`) compiled into the binary for 100% offline reliability.
//! - On startup or manual refresh, silently checks `oXnMe/steamfolio-catalog` (`dist/catalog.meta.json` &
//!   `dist/catalog.v1.json`) via GitHub Raw -> `fastly.jsdelivr.net` -> `gh-proxy.com`.
//! - Validates `schema_version`, SHA-1 digest, minimum entry counts, and regex compilation BEFORE atomically
//!   swapping the in-memory `Arc<CompiledCatalog>`, guaranteeing bad upstream data can never crash the app.

use anyhow::{anyhow, bail, Context, Result};
use regex::{Regex, RegexSet};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

pub const CATALOG_SCHEMA_VERSION: u32 = 1;
pub const CATALOG_REPO_OWNER: &str = "oXnMe";
pub const CATALOG_REPO_NAME: &str = "steamfolio-catalog";
pub const CATALOG_PORTAL_URL: &str = "https://db.pixsky.net";
pub const EMBEDDED_CATALOG_JSON: &str = include_str!("../data/catalog.v1.json");

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogData {
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub series: Vec<SeriesEntry>,
    #[serde(default)]
    pub studios: Vec<StudioEntry>,
    #[serde(default)]
    pub subsidiary_rules: Vec<SubsidiaryRule>,
    #[serde(default)]
    pub franchise_blocklist: Vec<String>,
    #[serde(default)]
    pub stem_blacklist: Vec<String>,
    #[serde(default)]
    pub appid_overrides: BTreeMap<String, AppIdOverride>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LocalizedNames {
    pub zh_cn: String,
    pub zh_tw: String,
    pub en: String,
}

impl LocalizedNames {
    pub fn for_lang(&self, lang: crate::i18n::UiLang) -> Option<&str> {
        let pick = match lang {
            crate::i18n::UiLang::ZhCn => self.zh_cn.trim(),
            crate::i18n::UiLang::ZhTw => self.zh_tw.trim(),
            crate::i18n::UiLang::En => self.en.trim(),
        };
        if pick.is_empty() {
            None
        } else {
            Some(pick)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeriesEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub i18n: Option<LocalizedNames>,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub studios: Vec<String>,
    #[serde(default)]
    pub strict_studio: bool,
    #[serde(default)]
    pub priority_prefix: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub i18n: Option<LocalizedNames>,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub category: String,
    #[serde(default = "default_true")]
    pub curated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubsidiaryRule {
    pub studio: String,
    pub parent: String,
    #[serde(default)]
    pub require_publisher_match: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppIdOverride {
    pub series: Option<String>,
    pub studios: Vec<String>,
    pub is_nsfw: Option<bool>,
    pub non_game_kind: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogMeta {
    pub schema_version: u32,
    pub version: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub series_count: usize,
    #[serde(default)]
    pub studios_count: usize,
    #[serde(default)]
    pub overrides_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogStatus {
    pub version: String,
    pub updated_at: String,
    pub source: String, // "embedded" | "cached" | "remote"
    pub series_count: usize,
    pub studios_count: usize,
    pub subsidiary_count: usize,
    pub overrides_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogUpdateOutcome {
    pub updated: bool,
    pub route: String,
    pub status: CatalogStatus,
    pub message: String,
}

pub struct CompiledSeriesDef {
    pub name: String,
    pub studios: Vec<String>,
    pub strict_studio: bool,
}

pub struct CompiledStudioDef {
    pub name: String,
    pub curated: bool,
    pub category: String,
}

pub struct CompiledCatalog {
    pub status: CatalogStatus,
    pub series_set: RegexSet,
    pub series_defs: Vec<CompiledSeriesDef>,
    pub series_i18n: HashMap<String, LocalizedNames>,
    pub priority_prefix_rules: Vec<(Regex, String)>,
    pub studio_set: RegexSet,
    pub studio_defs: Vec<CompiledStudioDef>,
    pub studio_i18n: HashMap<String, LocalizedNames>,
    pub studio_curated_map: HashMap<String, bool>,
    pub unconditional_subsidiaries: HashMap<String, String>,
    pub contextual_subsidiaries: HashMap<String, String>,
    pub franchise_blocklist: HashSet<String>,
    pub stem_blacklist: HashSet<String>,
    pub appid_overrides: HashMap<u64, AppIdOverride>,
}

fn build_combined_pattern(pattern: &str, aliases: &[String]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let p = pattern.trim();
    if !p.is_empty() {
        parts.push(p.to_string());
    }
    for alias in aliases {
        let a = alias.trim();
        if a.is_empty() {
            continue;
        }
        let esc = regex::escape(a);
        if a.is_ascii() {
            parts.push(format!(r"(?i)\b{}\b", esc));
        } else {
            parts.push(format!(r"(?i){}", esc));
        }
    }
    if parts.is_empty() {
        None
    } else if parts.len() == 1 {
        Some(parts.remove(0))
    } else {
        Some(parts.join("|"))
    }
}

impl CompiledCatalog {
    pub fn from_json(raw: &str, source: &str) -> Result<Self> {
        let data: CatalogData =
            serde_json::from_str(raw).context("解析 catalog.v1.json 失败")?;
        Self::from_data(data, source)
    }

    pub fn from_data(data: CatalogData, source: &str) -> Result<Self> {
        if data.schema_version != CATALOG_SCHEMA_VERSION {
            bail!(
                "不兼容的规则库 schema_version: {} (期望 {})",
                data.schema_version,
                CATALOG_SCHEMA_VERSION
            );
        }
        if data.series.len() < 20 || data.studios.len() < 20 {
            bail!(
                "规则库条目数异常偏少 (series={}, studios={})，拒绝加载",
                data.series.len(),
                data.studios.len()
            );
        }

        let mut series_pats: Vec<String> = Vec::with_capacity(data.series.len());
        let mut series_defs: Vec<CompiledSeriesDef> = Vec::with_capacity(data.series.len());
        let mut series_i18n: HashMap<String, LocalizedNames> = HashMap::new();
        let mut priority_prefix_rules: Vec<(Regex, String)> = Vec::new();

        for entry in &data.series {
            if entry.name.trim().is_empty() {
                continue;
            }
            if let Some(ref loc) = entry.i18n {
                series_i18n.insert(entry.name.trim().to_lowercase(), loc.clone());
            }
            if let Some(pat) = build_combined_pattern(&entry.pattern, &entry.aliases) {
                // Validate individual regex syntax so we get a clear error on a bad pattern
                Regex::new(&pat)
                    .with_context(|| format!("系列规则正则无效 ({}): {}", entry.name, pat))?;
                series_pats.push(pat);
                series_defs.push(CompiledSeriesDef {
                    name: entry.name.trim().to_string(),
                    studios: entry
                        .studios
                        .iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                    strict_studio: entry.strict_studio,
                });
            }
            if entry.priority_prefix {
                let mut prefix_alts: Vec<String> = Vec::new();
                for alias in &entry.aliases {
                    let a = alias.trim();
                    if a.is_empty() {
                        continue;
                    }
                    let esc = regex::escape(a);
                    if a.is_ascii() {
                        prefix_alts.push(format!(r"{}(?:[®™©]|\b)", esc));
                    } else {
                        prefix_alts.push(esc);
                    }
                }
                if !prefix_alts.is_empty() {
                    let pre_pat = format!(r"(?i)^(?:{})", prefix_alts.join("|"));
                    let re = Regex::new(&pre_pat).with_context(|| {
                        format!("系列前缀优先正则无效 ({}): {}", entry.name, pre_pat)
                    })?;
                    priority_prefix_rules.push((re, entry.name.trim().to_string()));
                }
            }
        }
        let series_set = RegexSet::new(&series_pats).context("编译系列 RegexSet 失败")?;

        let mut studio_pats: Vec<String> = Vec::with_capacity(data.studios.len());
        let mut studio_defs: Vec<CompiledStudioDef> = Vec::with_capacity(data.studios.len());
        let mut studio_i18n: HashMap<String, LocalizedNames> = HashMap::new();
        let mut studio_curated_map: HashMap<String, bool> = HashMap::new();
        for entry in &data.studios {
            if entry.name.trim().is_empty() {
                continue;
            }
            if let Some(ref loc) = entry.i18n {
                studio_i18n.insert(entry.name.trim().to_lowercase(), loc.clone());
            }
            if let Some(pat) = build_combined_pattern(&entry.pattern, &entry.aliases) {
                Regex::new(&pat)
                    .with_context(|| format!("厂商规则正则无效 ({}): {}", entry.name, pat))?;
                let cname = entry.name.trim().to_string();
                studio_curated_map.insert(cname.clone(), entry.curated);
                studio_pats.push(pat);
                studio_defs.push(CompiledStudioDef {
                    name: cname,
                    curated: entry.curated,
                    category: entry.category.clone(),
                });
            }
        }
        let studio_set = RegexSet::new(&studio_pats).context("编译厂商 RegexSet 失败")?;

        let mut unconditional_subsidiaries = HashMap::new();
        let mut contextual_subsidiaries = HashMap::new();
        for rule in &data.subsidiary_rules {
            let st = rule.studio.trim().to_lowercase();
            let par = rule.parent.trim().to_string();
            if st.is_empty() || par.is_empty() {
                continue;
            }
            if rule.require_publisher_match {
                contextual_subsidiaries.insert(st, par);
            } else {
                unconditional_subsidiaries.insert(st, par);
            }
        }

        let franchise_blocklist: HashSet<String> = data
            .franchise_blocklist
            .iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let stem_blacklist: HashSet<String> = data
            .stem_blacklist
            .iter()
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        let mut appid_overrides = HashMap::new();
        for (k, v) in data.appid_overrides {
            if let Ok(aid) = k.trim().parse::<u64>() {
                appid_overrides.insert(aid, v);
            }
        }

        let status = CatalogStatus {
            version: data.version,
            updated_at: data.updated_at,
            source: source.to_string(),
            series_count: series_defs.len(),
            studios_count: studio_defs.len(),
            subsidiary_count: unconditional_subsidiaries.len() + contextual_subsidiaries.len(),
            overrides_count: appid_overrides.len(),
        };

        Ok(Self {
            status,
            series_set,
            series_defs,
            series_i18n,
            priority_prefix_rules,
            studio_set,
            studio_defs,
            studio_i18n,
            studio_curated_map,
            unconditional_subsidiaries,
            contextual_subsidiaries,
            franchise_blocklist,
            stem_blacklist,
            appid_overrides,
        })
    }

    pub fn match_studio(&self, text: &str) -> Option<&CompiledStudioDef> {
        self.studio_set
            .matches(text)
            .into_iter()
            .next()
            .map(|idx| &self.studio_defs[idx])
    }

    pub fn match_priority_prefix_series(&self, title: &str) -> Option<&str> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return None;
        }
        for (re, name) in &self.priority_prefix_rules {
            if re.is_match(trimmed) {
                return Some(name.as_str());
            }
        }
        None
    }

    pub fn appid_override(&self, app_id: u64) -> Option<&AppIdOverride> {
        self.appid_overrides.get(&app_id)
    }

    pub fn localize_series_name(&self, canonical: &str, lang: crate::i18n::UiLang) -> String {
        if let Some(loc) = self.series_i18n.get(&canonical.trim().to_lowercase()) {
            if let Some(v) = loc.for_lang(lang) {
                return v.to_string();
            }
        }
        canonical.to_string()
    }

    pub fn localize_studio_name(&self, canonical: &str, lang: crate::i18n::UiLang) -> String {
        if let Some(loc) = self.studio_i18n.get(&canonical.trim().to_lowercase()) {
            if let Some(v) = loc.for_lang(lang) {
                return v.to_string();
            }
        }
        canonical.to_string()
    }
}

static ACTIVE_CATALOG: OnceLock<RwLock<Arc<CompiledCatalog>>> = OnceLock::new();

fn catalog_lock() -> &'static RwLock<Arc<CompiledCatalog>> {
    ACTIVE_CATALOG.get_or_init(|| {
        let compiled = CompiledCatalog::from_json(EMBEDDED_CATALOG_JSON, "embedded")
            .expect("embedded data/catalog.v1.json must be valid");
        RwLock::new(Arc::new(compiled))
    })
}

/// Returns the currently active compiled catalog (`Arc::clone` under read lock).
pub fn active_catalog() -> Arc<CompiledCatalog> {
    catalog_lock()
        .read()
        .map(|g| Arc::clone(&g))
        .unwrap_or_else(|e| Arc::clone(&e.into_inner()))
}

pub fn catalog_status() -> CatalogStatus {
    active_catalog().status.clone()
}

/// Compare dot-separated date/version strings like `"2026.12.30.2"` > `"2026.12.30.1"`.
pub fn is_version_newer(candidate: &str, current: &str) -> bool {
    let parse_parts = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches('v')
            .split(['.', '-', '_'])
            .filter_map(|p| p.parse::<u64>().ok())
            .collect()
    };
    let a = parse_parts(candidate);
    let b = parse_parts(current);
    if !a.is_empty() && !b.is_empty() {
        let max_len = a.len().max(b.len());
        for i in 0..max_len {
            let va = *a.get(i).unwrap_or(&0);
            let vb = *b.get(i).unwrap_or(&0);
            if va != vb {
                return va > vb;
            }
        }
        return false;
    }
    candidate.trim() > current.trim()
}

/// Load a previously downloaded cached catalog from `data_dir/catalog_cache.json` if it is
/// valid and strictly newer than the embedded baseline.
pub fn init_catalog_from_cache(data_dir: &Path) -> CatalogStatus {
    let cache_path = data_dir.join("catalog_cache.json");
    if let Ok(raw) = fs::read_to_string(&cache_path) {
        if let Ok(compiled) = CompiledCatalog::from_json(&raw, "cached") {
            let cur_ver = catalog_status().version;
            if is_version_newer(&compiled.status.version, &cur_ver) {
                if let Ok(mut w) = catalog_lock().write() {
                    let st = compiled.status.clone();
                    *w = Arc::new(compiled);
                    return st;
                }
            }
        }
    }
    catalog_status()
}

/// Validate, compile, and atomically swap the active catalog from a JSON payload.
pub fn reload_catalog_from_json(raw: &str, source: &str) -> Result<CatalogStatus> {
    let compiled = CompiledCatalog::from_json(raw, source)?;
    let st = compiled.status.clone();
    let mut w = catalog_lock()
        .write()
        .map_err(|_| anyhow!("规则库内部锁异常，无法切换规则版本"))?;
    *w = Arc::new(compiled);
    Ok(st)
}

fn sha1_hex(bytes: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(40);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn build_http_client(proxy_url: &str) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .user_agent(format!("SteamFolio/{}", env!("CARGO_PKG_VERSION")));
    let p = proxy_url.trim();
    if !p.is_empty() {
        builder = builder.proxy(reqwest::Proxy::all(p)?);
    }
    Ok(builder.build()?)
}

/// Check `db.pixsky.net` / `oXnMe/steamfolio-catalog` for a newer `catalog.v1.json`, verify digest &
/// compilation, atomically cache to `data_dir/catalog_cache.json`, and hot-swap the active catalog.
pub async fn check_and_update_catalog(
    data_dir: &Path,
    proxy_url: &str,
) -> Result<CatalogUpdateOutcome> {
    let client = build_http_client(proxy_url)?;
    let routes: [(&str, String, String); 4] = [
        (
            "db.pixsky.net",
            format!("{}/data/catalog.meta.json", CATALOG_PORTAL_URL),
            format!("{}/data/catalog.v1.json", CATALOG_PORTAL_URL),
        ),
        (
            "GitHub Raw",
            format!(
                "https://raw.githubusercontent.com/{}/{}/main/dist/catalog.meta.json",
                CATALOG_REPO_OWNER, CATALOG_REPO_NAME
            ),
            format!(
                "https://raw.githubusercontent.com/{}/{}/main/dist/catalog.v1.json",
                CATALOG_REPO_OWNER, CATALOG_REPO_NAME
            ),
        ),
        (
            "jsDelivr",
            format!(
                "https://fastly.jsdelivr.net/gh/{}/{}@main/dist/catalog.meta.json",
                CATALOG_REPO_OWNER, CATALOG_REPO_NAME
            ),
            format!(
                "https://fastly.jsdelivr.net/gh/{}/{}@main/dist/catalog.v1.json",
                CATALOG_REPO_OWNER, CATALOG_REPO_NAME
            ),
        ),
        (
            "gh-proxy",
            format!(
                "https://gh-proxy.com/https://raw.githubusercontent.com/{}/{}/main/dist/catalog.meta.json",
                CATALOG_REPO_OWNER, CATALOG_REPO_NAME
            ),
            format!(
                "https://gh-proxy.com/https://raw.githubusercontent.com/{}/{}/main/dist/catalog.v1.json",
                CATALOG_REPO_OWNER, CATALOG_REPO_NAME
            ),
        ),
    ];

    const MAX_CATALOG_BYTES: usize = 20 * 1024 * 1024;
    let current = catalog_status();
    let mut last_err = String::new();
    let mut up_to_date_outcome: Option<CatalogUpdateOutcome> = None;

    for (label, meta_url, data_url) in &routes {
        let meta = match client.get(meta_url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(text) => match serde_json::from_str::<CatalogMeta>(&text) {
                    Ok(m) => m,
                    Err(e) => {
                        last_err = format!("{} 元数据 JSON 无效: {}", label, e);
                        continue;
                    }
                },
                Err(e) => {
                    last_err = format!("{} 读取元数据失败: {}", label, e);
                    continue;
                }
            },
            Ok(resp) => {
                last_err = format!("{} 元数据 HTTP {}", label, resp.status().as_u16());
                continue;
            }
            Err(e) => {
                last_err = format!("{}: {}", label, e);
                continue;
            }
        };

        if meta.schema_version != CATALOG_SCHEMA_VERSION {
            return Ok(CatalogUpdateOutcome {
                updated: false,
                route: label.to_string(),
                status: current,
                message: format!(
                    "远端规则库格式版本 (v{}) 需要更新客户端后支持",
                    meta.schema_version
                ),
            });
        }

        if !is_version_newer(&meta.version, &current.version) {
            up_to_date_outcome = Some(CatalogUpdateOutcome {
                updated: false,
                route: label.to_string(),
                status: current.clone(),
                message: format!("分类规则库已是最新 ({})", current.version),
            });
            break;
        }

        let expected_sha1 = meta.sha1.trim();
        if expected_sha1.len() != 40 || !expected_sha1.chars().all(|c| c.is_ascii_hexdigit()) {
            last_err = format!("{} 元数据缺少有效的 SHA-1 摘要", label);
            continue;
        }

        let resp = match client.get(data_url).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                last_err = format!("{} 下载规则库 HTTP {}", label, r.status().as_u16());
                continue;
            }
            Err(e) => {
                last_err = format!("{} 下载规则库失败: {}", label, e);
                continue;
            }
        };
        if let Some(len) = resp.content_length() {
            if len as usize > MAX_CATALOG_BYTES {
                last_err = format!("{} 规则库体积超限 ({} bytes)", label, len);
                continue;
            }
        }
        let body = match resp.text().await {
            Ok(t) if t.len() <= MAX_CATALOG_BYTES => t,
            Ok(t) => {
                last_err = format!("{} 规则库体积超限 ({} bytes)", label, t.len());
                continue;
            }
            Err(e) => {
                last_err = format!("{} 读取规则库失败: {}", label, e);
                continue;
            }
        };

        let actual = sha1_hex(body.as_bytes());
        if !actual.eq_ignore_ascii_case(expected_sha1) {
            last_err = format!(
                "{} 规则库 SHA-1 校验不一致 (期望 {}, 实际 {})",
                label, expected_sha1, actual
            );
            continue;
        }

        let new_status = match reload_catalog_from_json(&body, "remote") {
            Ok(st) => st,
            Err(e) => {
                last_err = format!("{} 规则库编译校验失败: {}", label, e);
                continue;
            }
        };

        // Persist atomically to `catalog_cache.json`
        let _ = fs::create_dir_all(data_dir);
        let cache_path = data_dir.join("catalog_cache.json");
        let tmp_path = data_dir.join("catalog_cache.json.tmp");
        if fs::write(&tmp_path, &body).is_ok() {
            let _ = fs::rename(&tmp_path, &cache_path);
        }

        return Ok(CatalogUpdateOutcome {
            updated: true,
            route: label.to_string(),
            status: new_status.clone(),
            message: format!(
                "规则库已热更新至 {}（{} 系列 / {} 厂商 / {} 纠偏，经由 {}）",
                new_status.version,
                new_status.series_count,
                new_status.studios_count,
                new_status.overrides_count,
                label
            ),
        });
    }

    if let Some(outcome) = up_to_date_outcome {
        return Ok(outcome);
    }

    Err(anyhow!("所有规则库路线均失败 ({})", last_err))
}
