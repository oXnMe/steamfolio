use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SteamAccount {
    pub steam_id64: String,
    pub account_id: u64,
    pub account_name: String,
    pub persona_name: String,
    pub most_recent: bool,
    pub timestamp: i64,
    pub userdata_path: String,
    pub has_cloudstorage: bool,
    pub has_localconfig: bool,
    pub avatar_url: String,
    pub has_local_avatar: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GameRecord {
    pub app_id: u64,
    pub name: String,
    pub localized_name: String,
    pub name_schinese: String,
    pub name_tchinese: String,
    pub steam_sort_as: String,
    pub app_type: String,

    // Discovery & ownership provenance
    pub sources: Vec<String>,
    pub is_owned: bool,
    pub is_family_shared: bool,
    pub exclude_from_family_sharing: bool,
    pub has_paid_package: bool,
    pub master_sub_app_id: Option<u64>,
    pub has_community_hub: bool,
    pub is_retired_by_publisher: bool,
    pub is_free: bool,
    pub is_non_steam: bool,
    pub is_installed: bool,
    pub is_hidden: bool,
    pub is_delisted: bool,
    pub install_dir: String,
    pub size_on_disk: u64,
    pub last_owner: String,
    pub shortcut_exe: String,

    // Playtime & progress
    pub playtime_minutes: u64,
    pub playtime_2weeks_minutes: u64,
    pub last_played: i64,
    pub achievements_unlocked: u32,
    pub achievements_total: u32,

    // Metadata
    pub genres: Vec<String>,
    pub categories: Vec<String>,
    pub tags: BTreeMap<String, i64>,
    pub store_tag_ids: Vec<u32>,
    pub developers: Vec<String>,
    pub publishers: Vec<String>,
    pub steam_franchises: Vec<String>,
    pub supported_languages: Vec<String>,
    pub os_list: Vec<String>,
    pub controller_support: String,
    pub steam_deck_category: u8,
    pub vr_support: String,
    pub content_descriptors: Vec<u32>,
    pub release_year: Option<i32>,
    pub release_date_str: String,
    pub metacritic_score: Option<u32>,
    pub review_score_desc: String,
    pub review_positive_pct: Option<f64>,
    pub review_total: u64,
    pub median_playtime_minutes: u64,
    pub short_description: String,
    pub small_capsule: String,
    pub header_image: String,
    pub parent_app_id: Option<u64>,

    // Existing Steam collections
    pub existing_collections: Vec<String>,

    // IGDB enrichment (editorial genres, themes, perspectives, authoritative collections/franchises)
    pub igdb_id: Option<u64>,
    pub igdb_genres: Vec<String>,
    pub igdb_themes: Vec<String>,
    pub igdb_perspectives: Vec<String>,
    pub igdb_game_modes: Vec<String>,
    pub igdb_collections: Vec<String>,
    pub igdb_franchises: Vec<String>,
    pub igdb_rating: Option<f64>,

    // Open authoritative wiki enrichment (Wikidata SPARQL P1733 + PCGamingWiki Cargo — keyless!)
    pub wiki_enriched: bool,
    pub wiki_series: Vec<String>,
    pub wiki_genres: Vec<String>,
    pub wiki_game_modes: Vec<String>,

    // AI enrichment
    pub ai_enriched: bool,
    pub ai_genres: Vec<String>,
    pub ai_series: String,
    pub ai_is_nsfw: bool,
    pub ai_is_utility: bool,
    pub ai_notes: String,

    // Computed categorization output
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assigned_categories: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub category_reasons: BTreeMap<String, String>,
}

impl Default for GameRecord {
    fn default() -> Self {
        Self {
            app_id: 0,
            name: String::new(),
            localized_name: String::new(),
            name_schinese: String::new(),
            name_tchinese: String::new(),
            steam_sort_as: String::new(),
            app_type: "game".to_string(),
            sources: Vec::new(),
            is_owned: false,
            is_family_shared: false,
            exclude_from_family_sharing: false,
            has_paid_package: false,
            master_sub_app_id: None,
            has_community_hub: true,
            is_retired_by_publisher: false,
            is_free: false,
            is_non_steam: false,
            is_installed: false,
            is_hidden: false,
            is_delisted: false,
            install_dir: String::new(),
            size_on_disk: 0,
            last_owner: String::new(),
            shortcut_exe: String::new(),
            playtime_minutes: 0,
            playtime_2weeks_minutes: 0,
            last_played: 0,
            achievements_unlocked: 0,
            achievements_total: 0,
            genres: Vec::new(),
            categories: Vec::new(),
            tags: BTreeMap::new(),
            store_tag_ids: Vec::new(),
            developers: Vec::new(),
            publishers: Vec::new(),
            steam_franchises: Vec::new(),
            supported_languages: Vec::new(),
            os_list: Vec::new(),
            controller_support: String::new(),
            steam_deck_category: 0,
            vr_support: String::new(),
            content_descriptors: Vec::new(),
            release_year: None,
            release_date_str: String::new(),
            metacritic_score: None,
            review_score_desc: String::new(),
            review_positive_pct: None,
            review_total: 0,
            median_playtime_minutes: 0,
            short_description: String::new(),
            small_capsule: String::new(),
            header_image: String::new(),
            parent_app_id: None,
            existing_collections: Vec::new(),
            igdb_id: None,
            igdb_genres: Vec::new(),
            igdb_themes: Vec::new(),
            igdb_perspectives: Vec::new(),
            igdb_game_modes: Vec::new(),
            igdb_collections: Vec::new(),
            igdb_franchises: Vec::new(),
            igdb_rating: None,
            wiki_enriched: false,
            wiki_series: Vec::new(),
            wiki_genres: Vec::new(),
            wiki_game_modes: Vec::new(),
            ai_enriched: false,
            ai_genres: Vec::new(),
            ai_series: String::new(),
            ai_is_nsfw: false,
            ai_is_utility: false,
            ai_notes: String::new(),
            assigned_categories: Vec::new(),
            category_reasons: BTreeMap::new(),
        }
    }
}

impl GameRecord {
    pub fn new(app_id: u64) -> Self {
        Self {
            app_id,
            ..Default::default()
        }
    }

    pub fn display_name(&self) -> String {
        if !self.localized_name.is_empty() {
            self.localized_name.clone()
        } else if !self.name.is_empty() {
            self.name.clone()
        } else {
            format!("App {}", self.app_id)
        }
    }

    pub fn display_name_for(&self, language: &str) -> String {
        if language.eq_ignore_ascii_case("english") || language.eq_ignore_ascii_case("en") {
            if !self.name.is_empty() {
                return self.name.clone();
            }
        }
        self.display_name()
    }

    pub fn has_chinese(&self) -> bool {
        self.supported_languages.iter().any(|lang| {
            let low = lang.to_lowercase();
            low.contains("chinese")
                || low.contains("schinese")
                || low.contains("tchinese")
                || low.contains("中文")
        })
    }

    pub fn is_perfect_achievements(&self) -> bool {
        self.achievements_total > 0 && self.achievements_unlocked >= self.achievements_total
    }

    pub fn add_source(&mut self, source: &str) {
        if !self.sources.iter().any(|s| s == source) {
            self.sources.push(source.to_string());
        }
    }

    pub fn to_api_json(&self) -> serde_json::Value {
        let mut val = serde_json::to_value(self).unwrap_or(serde_json::Value::Null);
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "display_name".to_string(),
                serde_json::Value::String(self.display_name()),
            );
            obj.insert(
                "has_chinese".to_string(),
                serde_json::Value::Bool(self.has_chinese()),
            );
            obj.insert(
                "is_perfect_achievements".to_string(),
                serde_json::Value::Bool(self.is_perfect_achievements()),
            );
        }
        val
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionPlan {
    pub collection_id: String,
    pub name: String,
    pub dimension: String,
    pub app_ids: Vec<u64>,
    pub description: String,
}

impl CollectionPlan {
    pub fn to_api_json(&self) -> serde_json::Value {
        serde_json::json!({
            "collection_id": self.collection_id,
            "name": self.name,
            "dimension": self.dimension,
            "app_ids": self.app_ids,
            "count": self.app_ids.len(),
            "description": self.description,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionDiffItem {
    pub collection_id: String,
    pub name: String,
    pub action: String, // create, update, delete, unchanged, preserve_manual
    pub old_count: usize,
    pub new_count: usize,
    pub added_app_ids: Vec<u64>,
    pub removed_app_ids: Vec<u64>,
    pub is_managed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub dimension: String,
    pub app_ids: Vec<u64>,
    pub name_regex: String,
    pub tags_any: Vec<String>,
    pub tags_all: Vec<String>,
    pub developers_any: Vec<String>,
    pub publishers_any: Vec<String>,
    pub min_playtime_minutes: Option<u64>,
    pub max_playtime_minutes: Option<u64>,
    pub installed_only: bool,
    pub exclude_non_games: bool,
}

impl Default for CustomRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            dimension: "custom".to_string(),
            app_ids: Vec::new(),
            name_regex: String::new(),
            tags_any: Vec::new(),
            tags_all: Vec::new(),
            developers_any: Vec::new(),
            publishers_any: Vec::new(),
            min_playtime_minutes: None,
            max_playtime_minutes: None,
            installed_only: false,
            exclude_non_games: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SortNameConfig {
    /// Master switch for automatic batch Steam Custom Sort Name generation (OFF by default).
    /// Explicit per-game `custom_overrides` still work even when automatic batch generation is off.
    pub enabled: bool,
    /// Target language mode for automatic Steam Custom Sort Name (`sa`):
    /// `"english"` (default), `"schinese"`, or `"tchinese"`.
    pub mode: String,
    /// Strip trademark/copyright symbols (`™`, `®`, `©`, `(TM)`, `(R)`) and normalize whitespace.
    pub clean_symbols: bool,
    /// Strip leading English articles (`The `, `A `, `An `). Off by default so titles look natural
    /// when paired with display plugins like `steam-sort-as-display`.
    pub strip_leading_articles: bool,
    /// Only write `sa` when the target sort name differs from Steam's default title (or cleans symbols).
    pub only_when_different: bool,
    /// Restrict automatic sort names to visible real Steam games (skip tools, OSTs, non-Steam, hidden).
    pub games_only: bool,
    /// Never overwrite custom sort names already set manually in Steam outside SteamFolio.
    pub preserve_manual_sort_names: bool,
    /// Single-game AppIDs skipped by automatic sort-name generation (whitelist).
    pub whitelist_app_ids: Vec<u64>,
    /// Series/franchise keywords skipped by automatic sort-name generation (e.g. "Tomb Raider", "古墓丽影").
    pub whitelist_series: Vec<String>,
    /// Per-game explicit custom sort name overrides (`"203160" -> "Tomb Raider 01"`), highest priority.
    pub custom_overrides: HashMap<String, String>,
    /// AppIDs written & managed by SteamFolio in `cloud-storage-namespace-3.json` (for safe rollback/clear).
    pub managed_app_ids: Vec<u64>,
}

impl Default for SortNameConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "english".to_string(),
            clean_symbols: true,
            strip_leading_articles: false,
            only_when_different: true,
            games_only: true,
            preserve_manual_sort_names: true,
            whitelist_app_ids: Vec::new(),
            whitelist_series: Vec::new(),
            custom_overrides: HashMap::new(),
            managed_app_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SortNameDiffItem {
    pub app_id: u64,
    pub display_name: String,
    pub english_name: String,
    pub old_sort_as: String,
    pub new_sort_as: String,
    /// `"create"` | `"update"` | `"delete"` | `"unchanged"` | `"preserve_manual"` | `"whitelisted"`
    pub action: String,
    pub reason: String,
    pub is_custom_override: bool,
    pub is_managed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AIConfig {
    pub enabled: bool,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub only_fallback: bool,
    pub batch_size: usize,
    pub timeout_seconds: u64,
}

impl Default for AIConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-5-mini".to_string(),
            only_fallback: true,
            batch_size: 20,
            timeout_seconds: 60,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub http_enabled: bool,
    pub http_port: u16,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            http_enabled: false,
            http_port: 27918,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenWikiConfig {
    pub enabled: bool,
    pub use_wikidata: bool,
    pub use_pcgamingwiki: bool,
    pub use_vndb: bool,
    pub prefer_wiki_series: bool,
    pub prefer_wiki_genres: bool,
}

impl Default for OpenWikiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            use_wikidata: true,
            use_pcgamingwiki: true,
            use_vndb: true,
            prefer_wiki_series: true,
            prefer_wiki_genres: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IgdbConfig {
    pub enabled: bool,
    pub client_id: String,
    pub client_secret: String,
    pub prefer_igdb_series: bool,
    pub prefer_igdb_genres: bool,
}

impl Default for IgdbConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            client_id: String::new(),
            client_secret: String::new(),
            prefer_igdb_series: true,
            prefer_igdb_genres: true,
        }
    }
}

pub fn default_dimension_order() -> Vec<String> {
    vec![
        "custom",
        "play_status",
        "genre",
        "multiplayer",
        "features",
        "reception",
        "length",
        "era",
        "series",
        "developer",
        "special",
    ]
    .into_iter()
    .map(|s| s.to_string())
    .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SeriesAliasRule {
    pub id: String,
    pub series_name: String,
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub steam_path: String,
    pub steam_id64: String,
    pub steam_api_key: String,
    pub proxy_url: String,
    pub language: String,
    pub naming_style: String,
    pub dimension_order: Vec<String>,
    pub sub_item_logical_order: bool,
    pub dimensions: HashMap<String, bool>,
    pub max_genres_per_game: usize,
    pub exclude_nsfw_from_general: bool,
    pub exclude_tools_from_genres: bool,
    pub exclude_hidden_games: bool,
    pub exclude_unowned_history: bool,
    pub min_series_size: usize,
    pub min_developer_games: usize,
    pub developer_aggregation_mode: String,
    pub separate_subsidiary_studios: bool,
    pub min_collection_size: usize,
    pub include_uncategorized_bucket: bool,
    pub fetch_store_metadata: bool,
    pub fetch_steamspy_median: bool,
    pub fetch_reviews: bool,
    pub fetch_achievements: bool,
    pub store_rate_limit_delay: f64,
    pub manual_add: HashMap<String, Vec<String>>,
    pub manual_exclude: HashMap<String, Vec<String>>,
    pub series_aliases: Vec<SeriesAliasRule>,
    pub category_renames: HashMap<String, String>,
    pub category_merges: HashMap<String, String>,
    pub ignored_collections: Vec<String>,
    pub custom_rules: Vec<CustomRule>,
    pub sort_names: SortNameConfig,
    pub mcp: McpConfig,
    pub open_wiki: OpenWikiConfig,
    pub igdb: IgdbConfig,
    pub ai: AIConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut dimensions = HashMap::new();
        for k in [
            "special",
            "play_status",
            "genre",
            "multiplayer",
            "features",
            "reception",
            "length",
            "era",
            "series",
            "developer",
            "custom",
        ] {
            dimensions.insert(k.to_string(), true);
        }
        Self {
            steam_path: String::new(),
            steam_id64: String::new(),
            steam_api_key: String::new(),
            proxy_url: String::new(),
            language: "schinese".to_string(),
            naming_style: "pinned_hybrid".to_string(),
            dimension_order: default_dimension_order(),
            sub_item_logical_order: true,
            dimensions,
            max_genres_per_game: 3,
            exclude_nsfw_from_general: true,
            exclude_tools_from_genres: true,
            exclude_hidden_games: false,
            exclude_unowned_history: true,
            min_series_size: 2,
            min_developer_games: 4,
            developer_aggregation_mode: "curated".to_string(),
            separate_subsidiary_studios: false,
            min_collection_size: 1,
            include_uncategorized_bucket: true,
            fetch_store_metadata: true,
            fetch_steamspy_median: false,
            fetch_reviews: true,
            fetch_achievements: false,
            store_rate_limit_delay: 0.25,
            manual_add: HashMap::new(),
            manual_exclude: HashMap::new(),
            series_aliases: Vec::new(),
            category_renames: HashMap::new(),
            category_merges: HashMap::new(),
            ignored_collections: Vec::new(),
            custom_rules: Vec::new(),
            sort_names: SortNameConfig::default(),
            mcp: McpConfig::default(),
            open_wiki: OpenWikiConfig::default(),
            igdb: IgdbConfig::default(),
            ai: AIConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExistingCollection {
    pub id: String,
    pub key: String,
    pub name: String,
    pub added: Vec<u64>,
    pub removed: Vec<u64>,
    pub timestamp: i64,
    pub version: String,
    pub is_dynamic: bool,
}
