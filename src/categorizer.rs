//! Comprehensive multi-dimensional Steam library categorization engine.

use crate::models::{default_dimension_order, AppConfig, CollectionPlan, CustomRule, GameRecord};
use regex::{Regex, RegexSet};
use sha1::{Digest, Sha1};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MANAGED_ID_PREFIX: &str = "scate-";

/// 11 universally-supported Emojis arranged in STRICT ASCENDING Unicode codepoint order!
/// Because Steam sorts Emoji-prefixed collections strictly by Unicode codepoint ascending,
/// assigning these by `dimension_order` guarantees exact visual order without numeric prefixes!
pub const SORTED_EMOJIS: &[&str] = &[
    "⚡", // U+26A1
    "✨", // U+2728
    "⭐", // U+2B50
    "🎮", // U+1F3AE
    "🏆", // U+1F3C6
    "🏢", // U+1F3E2
    "👥", // U+1F465
    "📅", // U+1F4C5
    "📚", // U+1F4DA
    "📦", // U+1F4E6
    "🔧", // U+1F527
];

fn dimension_bracket(dimension: &str) -> (&'static str, &'static str) {
    match dimension {
        "custom" => ("[自定]", "自定｜"),
        "play_status" => ("[状态]", "状态｜"),
        "genre" => ("[题材]", "题材｜"),
        "multiplayer" => ("[联机]", "联机｜"),
        "features" => ("[特性]", "特性｜"),
        "reception" => ("[口碑]", "口碑｜"),
        "length" => ("[体量]", "体量｜"),
        "era" => ("[年代]", "年代｜"),
        "series" => ("[系列]", "系列｜"),
        "developer" => ("[厂商]", "厂商｜"),
        "special" => ("[特殊]", "特殊｜"),
        _ => ("[其他]", "其他｜"),
    }
}

/// Exact replica of Steam Client's sidebar collection sorting algorithm (Keylol t1047959 verified):
/// 1st char tier:
///   0: `#` (0), `*` (1) — Steam's special top-pinned symbols
///   1: `0`–`9` — ASCII lexicographical
///   2: Emoji / Pictographs / Dingbats — Unicode codepoint ascending
///   3: ASCII symbols `< 'A'` or `'['..='`'` — ASCII codepoint ascending
///   4: ASCII letters `'A'..='Z'` / `'a'..='z'` — case-insensitive
///   5: ASCII symbols `'{'..='~'` — ASCII codepoint ascending
///   6: Other non-ASCII (zero-width space, CJK Chinese, etc.) — Unicode codepoint ascending
/// 2nd char onward:
///   Pure codepoint comparison (case-insensitive for ASCII letters), no `#`/`*`/Emoji boost.
pub fn steam_collection_cmp(a: &str, b: &str) -> Ordering {
    let mut ca = a.chars();
    let mut cb = b.chars();
    match (ca.next(), cb.next()) {
        (None, None) => return Ordering::Equal,
        (None, Some(_)) => return Ordering::Less,
        (Some(_), None) => return Ordering::Greater,
        (Some(fa), Some(fb)) => {
            let ord = first_char_rank(fa).cmp(&first_char_rank(fb));
            if ord != Ordering::Equal {
                return ord;
            }
        }
    }
    loop {
        match (ca.next(), cb.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(xa), Some(xb)) => {
                let ka = if xa.is_ascii_alphabetic() {
                    xa.to_ascii_uppercase() as u32
                } else {
                    xa as u32
                };
                let kb = if xb.is_ascii_alphabetic() {
                    xb.to_ascii_uppercase() as u32
                } else {
                    xb as u32
                };
                let ord = ka.cmp(&kb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn is_steam_emoji_char(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x2190..=0x21FF
            | 0x2300..=0x23FF
            | 0x2600..=0x27BF
            | 0x2B00..=0x2BFF
            | 0x1F000..=0x1FAFF
    )
}

fn first_char_rank(c: char) -> (u8, u32) {
    match c {
        '#' => (0, 0),
        '*' => (0, 1),
        '0'..='9' => (1, c as u32),
        _ if is_steam_emoji_char(c) => (2, c as u32),
        _ if c.is_ascii_alphabetic() => (4, c.to_ascii_uppercase() as u32),
        '{' | '|' | '}' | '~' => (5, c as u32),
        _ if c.is_ascii() => (3, c as u32),
        _ => (6, c as u32),
    }
}

/// Optional logical sub-item order inside naturally-ordered dimensions so Chinese Unicode order
/// never scrambles progress/quality/era progression!
fn sub_item_order(dimension: &str, slug: &str) -> Option<u8> {
    match (dimension, slug) {
        ("play_status", "playing_now") => Some(1),
        ("play_status", "perfect_100") => Some(2),
        ("play_status", "hundred_plus") => Some(3),
        ("play_status", "deep") => Some(4),
        ("play_status", "moderate") => Some(5),
        ("play_status", "tried") => Some(6),
        ("play_status", "dormant") => Some(7),
        ("play_status", "unplayed") => Some(8),

        ("reception", "masterpiece") => Some(1),
        ("reception", "overwhelmingly_pos") => Some(2),
        ("reception", "very_pos") => Some(3),
        ("reception", "positive") => Some(4),
        ("reception", "mostly_pos") => Some(5),
        ("reception", "mixed_neg") => Some(6),

        ("length", "short") => Some(1),
        ("length", "medium") => Some(2),
        ("length", "long") => Some(3),

        ("era", "latest_2024") => Some(1),
        ("era", "recent_2020_2023") => Some(2),
        ("era", "golden_2011_2019") => Some(3),
        ("era", "classic_2010") => Some(4),

        ("multiplayer", "local_coop") => Some(1),
        ("multiplayer", "online_coop") => Some(2),
        ("multiplayer", "pvp") => Some(3),
        ("multiplayer", "mmo") => Some(4),
        ("multiplayer", "singleplayer_only") => Some(5),
        _ => None,
    }
}

/// Returns the ordered list of currently-enabled dimensions (deduplicated, preserving user order
/// and appending any missing defaults). Disabled dimensions are omitted so numeric prefixes
/// (`01`, `02`, ...) and Emoji slots remain contiguous without gaps.
pub fn enabled_dimension_order(config: &AppConfig) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for k in config
        .dimension_order
        .iter()
        .cloned()
        .chain(default_dimension_order())
    {
        if seen.insert(k.clone()) && *config.dimensions.get(&k).unwrap_or(&true) {
            out.push(k);
        }
    }
    out
}

fn numeric_slot_rank(dimension: &str, naming_style: &str, enabled_order: &[String]) -> usize {
    match naming_style {
        "pinned_hybrid" => enabled_order
            .iter()
            .filter(|d| d.as_str() != "custom" && d.as_str() != "special")
            .position(|d| d == dimension)
            .map(|i| i + 1)
            .unwrap_or_else(|| {
                enabled_order
                    .iter()
                    .filter(|d| d.as_str() != "custom" && d.as_str() != "special")
                    .count()
                    + 1
            }),
        "emoji_sorted" | "emoji" => enabled_order
            .iter()
            .position(|d| d == dimension)
            .unwrap_or_else(|| if dimension == "custom" { 0 } else { enabled_order.len() }),
        _ => {
            let starts_with_custom =
                enabled_order.first().map(|s| s.as_str()) == Some("custom");
            enabled_order
                .iter()
                .position(|d| d == dimension)
                .map(|i| if starts_with_custom { i } else { i + 1 })
                .unwrap_or_else(|| {
                    if dimension == "custom" {
                        0
                    } else if starts_with_custom {
                        enabled_order.len()
                    } else {
                        enabled_order.len() + 1
                    }
                })
        }
    }
}

/// Slot badge displayed next to each dimension row in the Rules view.
/// Disabled dimensions do not occupy a numeric/emoji slot and render `—`.
pub fn format_dimension_slot_badge(
    dimension: &str,
    naming_style: &str,
    enabled_order: &[String],
) -> String {
    if !enabled_order.iter().any(|d| d == dimension) {
        return "—".into();
    }
    let rank = numeric_slot_rank(dimension, naming_style, enabled_order);
    match naming_style {
        "pinned_hybrid" => {
            if dimension == "custom" {
                "#置顶".into()
            } else if dimension == "special" {
                "~沉底".into()
            } else {
                format!("{:02}", rank)
            }
        }
        "emoji_sorted" | "emoji" => SORTED_EMOJIS
            .get(rank)
            .copied()
            .unwrap_or(*SORTED_EMOJIS.last().unwrap())
            .into(),
        "bottom_quiet" => format!("~{:02}", rank),
        "bracket" => dimension_bracket(dimension).0.into(),
        _ => format!("{:02}", rank),
    }
}

pub fn format_category_name_ordered(
    dimension: &str,
    slug: &str,
    label: &str,
    naming_style: &str,
    dim_order: &[String],
    use_sub_order: bool,
) -> String {
    let rank = numeric_slot_rank(dimension, naming_style, dim_order);
    let (bracket, emoji_tag) = dimension_bracket(dimension);
    let sub_prefix = if use_sub_order {
        sub_item_order(dimension, slug)
            .map(|n| format!("{}.", n))
            .unwrap_or_default()
    } else {
        String::new()
    };

    match naming_style {
        // Keylol-verified smart 3-tier layout:
        // `#` pins custom/favorites to the very top, `01..09` orders enabled main dimensions contiguously, `~` sinks special/R18 to bottom!
        "pinned_hybrid" => {
            if dimension == "custom" {
                format!("# {} {}", bracket, label)
            } else if dimension == "special" {
                format!("~ {} {}{}", bracket, sub_prefix, label)
            } else {
                format!("{:02}.{} {}{}", rank, bracket, sub_prefix, label)
            }
        }
        // Strict monotonic Unicode-codepoint Emojis matching enabled dimension order without numbers!
        "emoji_sorted" | "emoji" => {
            let emoji = SORTED_EMOJIS
                .get(rank)
                .copied()
                .unwrap_or(*SORTED_EMOJIS.last().unwrap());
            format!("{} {}{}{}", emoji, emoji_tag, sub_prefix, label)
        }
        // Sinks ALL auto-collections below English/Numeric/Emoji manual collections using `~` (U+007E)!
        "bottom_quiet" => {
            format!("~{:02}.{} {}{}", rank, bracket, sub_prefix, label)
        }
        "bracket" => {
            format!("{} {}{}", bracket, sub_prefix, label)
        }
        // "numbered"
        _ => {
            format!("{:02}.{} {}{}", rank, bracket, sub_prefix, label)
        }
    }
}

pub fn format_category_name(dimension: &str, label: &str, naming_style: &str) -> String {
    let default_order = default_dimension_order();
    format_category_name_ordered(dimension, "", label, naming_style, &default_order, false)
}

pub fn make_collection_id(dimension: &str, slug_key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("{}:{}", dimension, slug_key).as_bytes());
    let hash = hasher.finalize();
    let hex: String = hash.iter().take(5).map(|b| format!("{:02x}", b)).collect();
    let safe_dim: String = dimension
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(10)
        .collect();
    format!("{}{}-{}", MANAGED_ID_PREFIX, safe_dim, hex)
}

struct GenreRule {
    key: &'static str,
    label: &'static str,
    primary_tags: &'static [&'static str],
    secondary_tags: &'static [&'static str],
    store_genres: &'static [&'static str],
    base_threshold: f64,
}

const GENRE_RULES: &[GenreRule] = &[
    GenreRule {
        key: "souls_like",
        label: "魂类 / 高难动作",
        primary_tags: &["Souls-like"],
        secondary_tags: &["Dark Fantasy", "Difficult", "Boss Rush"],
        store_genres: &[],
        base_threshold: 2.8,
    },
    GenreRule {
        key: "metroidvania",
        label: "银河恶魔城",
        primary_tags: &["Metroidvania", "Roguevania"],
        secondary_tags: &["2D Platformer", "Exploration", "Side Scroller"],
        store_genres: &[],
        base_threshold: 2.8,
    },
    GenreRule {
        key: "roguelike",
        label: "肉鸽 / Roguelike",
        primary_tags: &[
            "Roguelike",
            "Roguelite",
            "Action Roguelike",
            "Traditional Roguelike",
            "Roguelike Deckbuilder",
            "Roguevania",
        ],
        secondary_tags: &["Procedural Generation", "Perma Death", "Bullet Heaven"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "jrpg",
        label: "日式角色扮演 / JRPG",
        primary_tags: &["JRPG"],
        secondary_tags: &["Anime", "Turn-Based Combat", "Party-Based RPG", "Story Rich"],
        store_genres: &[],
        base_threshold: 2.8,
    },
    GenreRule {
        key: "crpg",
        label: "欧美硬核 / CRPG",
        primary_tags: &["CRPG", "Dungeons & Dragons"],
        secondary_tags: &["Isometric", "Choices Matter", "Party-Based RPG", "Real-Time with Pause"],
        store_genres: &[],
        base_threshold: 2.8,
    },
    GenreRule {
        key: "arpg",
        label: "动作角色扮演 / ARPG",
        primary_tags: &["Action RPG", "Looter Shooter"],
        secondary_tags: &["Loot", "Hack and Slash", "Open World", "RPG"],
        store_genres: &[],
        base_threshold: 2.6,
    },
    GenreRule {
        key: "rpg_general",
        label: "角色扮演 / RPG",
        primary_tags: &["RPG", "Party-Based RPG", "Turn-Based RPG", "RPGMaker"],
        secondary_tags: &["Character Customization", "Story Rich", "Fantasy"],
        store_genres: &["RPG", "角色扮演"],
        base_threshold: 2.0,
    },
    GenreRule {
        key: "fps",
        label: "第一人称射击 / FPS",
        primary_tags: &["FPS", "Boomer Shooter", "Arena Shooter", "Hero Shooter", "Looter Shooter"],
        secondary_tags: &["First-Person", "Shooter", "Gun Customization", "Sniper"],
        store_genres: &[],
        base_threshold: 2.6,
    },
    GenreRule {
        key: "tps_shmup",
        label: "射击 / 弹幕 / 俯视角",
        primary_tags: &[
            "Third-Person Shooter",
            "Shoot 'Em Up",
            "Twin Stick Shooter",
            "Top-Down Shooter",
            "Bullet Hell",
            "On-Rails Shooter",
        ],
        secondary_tags: &["Shooter", "Arcade"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "hack_slash",
        label: "动作 / 砍杀 / 清版",
        primary_tags: &[
            "Hack and Slash",
            "Character Action Game",
            "Beat 'em up",
            "Spectacle fighter",
            "Swordplay",
        ],
        secondary_tags: &["Action", "Fast-Paced", "Martial Arts", "Ninja"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "action_adventure",
        label: "动作冒险",
        primary_tags: &["Action-Adventure", "Immersive Sim"],
        secondary_tags: &["Action", "Adventure", "Third Person", "Open World", "Exploration", "Cinematic"],
        store_genres: &["Action", "Adventure", "动作", "冒险"],
        base_threshold: 2.2,
    },
    GenreRule {
        key: "grand_strategy",
        label: "大战略 / 4X / 回合策略",
        primary_tags: &["Grand Strategy", "4X", "Turn-Based Strategy", "Wargame", "Political Sim"],
        secondary_tags: &["Strategy", "Diplomacy", "Historical", "Hex Grid"],
        store_genres: &[],
        base_threshold: 2.6,
    },
    GenreRule {
        key: "tactical_srpg",
        label: "战棋 / 回合战术",
        primary_tags: &["Turn-Based Tactics", "Tactical RPG", "Strategy RPG", "Auto Battler"],
        secondary_tags: &["Tactical", "Grid-Based Movement", "Turn-Based"],
        store_genres: &[],
        base_threshold: 2.6,
    },
    GenreRule {
        key: "rts_td",
        label: "即时战略 / 塔防",
        primary_tags: &["RTS", "Tower Defense", "Real Time Tactics", "MOBA"],
        secondary_tags: &["Strategy", "Base Building", "Real-Time"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "strategy_general",
        label: "策略 / SLG",
        primary_tags: &["Strategy"],
        secondary_tags: &["Tactical", "Turn-Based", "Resource Management", "War"],
        store_genres: &["Strategy", "策略"],
        base_threshold: 2.0,
    },
    GenreRule {
        key: "city_automation",
        label: "模拟经营 / 建造 / 自动化",
        primary_tags: &["City Builder", "Colony Sim", "Automation", "Management", "God Game", "Shop Keeper"],
        secondary_tags: &["Building", "Base Building", "Resource Management", "Economy", "Simulation"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "survival_sandbox",
        label: "生存建造 / 沙盒",
        primary_tags: &["Open World Survival Craft", "Survival", "Sandbox"],
        secondary_tags: &["Crafting", "Base Building", "Open World", "Exploration", "Zombies"],
        store_genres: &[],
        base_threshold: 2.6,
    },
    GenreRule {
        key: "card_board",
        label: "卡牌构筑 / 桌游",
        primary_tags: &[
            "Deckbuilding",
            "Roguelike Deckbuilder",
            "Card Battler",
            "Card Game",
            "Trading Card Game",
            "Board Game",
            "Tabletop",
            "Solitaire",
            "Mahjong",
        ],
        secondary_tags: &["Turn-Based", "Strategy", "Dice"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "puzzle_detective",
        label: "解谜 / 推理 / 侦探",
        primary_tags: &[
            "Puzzle",
            "Puzzle-Platformer",
            "Detective",
            "Mystery",
            "Investigation",
            "Escape Room",
            "Sokoban",
            "Logic",
            "Point & Click",
            "Hidden Object",
            "Match 3",
        ],
        secondary_tags: &["Short", "Time Manipulation", "Minimalist"],
        store_genres: &[],
        base_threshold: 2.4,
    },
    GenreRule {
        key: "platformer",
        label: "平台跳跃",
        primary_tags: &["Platformer", "2D Platformer", "3D Platformer", "Precision Platformer", "Collectathon"],
        secondary_tags: &["Side Scroller", "Parkour", "Runner"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "visual_novel",
        label: "视觉小说 / 影游 / 互动剧情",
        primary_tags: &[
            "Visual Novel",
            "Interactive Fiction",
            "Choose Your Own Adventure",
            "FMV",
            "Dating Sim",
            "Otome",
            "Text-Based",
        ],
        secondary_tags: &["Story Rich", "Multiple Endings", "Choices Matter", "Anime", "Romance"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "horror",
        label: "恐怖 / 惊悚",
        primary_tags: &["Horror", "Psychological Horror", "Survival Horror", "Jump Scare", "Lovecraftian"],
        secondary_tags: &["Dark", "Thriller", "Atmospheric", "Zombies"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "stealth",
        label: "潜行 / 刺客",
        primary_tags: &["Stealth", "Heist"],
        secondary_tags: &["Tactical", "Assassination", "Immersive Sim"],
        store_genres: &[],
        base_threshold: 2.8,
    },
    GenreRule {
        key: "fighting",
        label: "格斗竞技",
        primary_tags: &["Fighting", "2D Fighter", "3D Fighter", "Wrestling", "Boxing"],
        secondary_tags: &["Martial Arts", "Competitive", "Arcade"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "racing_sports",
        label: "竞速 / 体育",
        primary_tags: &[
            "Racing",
            "Sports",
            "Driving",
            "Automobile Sim",
            "Combat Racing",
            "Football (Soccer)",
            "Basketball",
            "Golf",
            "Tennis",
            "Skateboarding",
            "Flight",
        ],
        secondary_tags: &["Offroad", "Bikes", "Time Attack"],
        store_genres: &["Racing", "Sports", "竞速", "体育"],
        base_threshold: 2.2,
    },
    GenreRule {
        key: "rhythm_music",
        label: "音乐 / 节奏",
        primary_tags: &["Rhythm", "Music", "Music-Based Procedural Generation"],
        secondary_tags: &["Great Soundtrack", "Arcade", "Fast-Paced"],
        store_genres: &[],
        base_threshold: 2.5,
    },
    GenreRule {
        key: "cozy_farming",
        label: "休闲 / 治愈 / 种田 / 挂机",
        primary_tags: &["Cozy", "Farming Sim", "Life Sim", "Wholesome", "Idler", "Clicker", "Fishing", "Creature Collector"],
        secondary_tags: &["Casual", "Relaxing", "Cute", "Agriculture", "Crafting"],
        store_genres: &["Casual", "休闲"],
        base_threshold: 2.3,
    },
    GenreRule {
        key: "party_comedy",
        label: "派对 / 欢乐互坑",
        primary_tags: &["Party Game", "Social Deduction", "4 Player Local"],
        secondary_tags: &["Funny", "Comedy", "Local Multiplayer", "Physics"],
        store_genres: &[],
        base_threshold: 2.6,
    },
    GenreRule {
        key: "walking_narrative",
        label: "步行模拟 / 叙事艺术",
        primary_tags: &["Walking Simulator", "Narrative", "Dynamic Narration"],
        secondary_tags: &["Atmospheric", "Story Rich", "Emotional", "Short", "Experimental"],
        store_genres: &[],
        base_threshold: 2.7,
    },
    GenreRule {
        key: "simulation_general",
        label: "模拟仿真",
        primary_tags: &["Simulation", "Space Sim", "Job Simulator", "Medical Sim", "Hobby Sim"],
        secondary_tags: &["Realistic", "Physics", "Trains", "Flight"],
        store_genres: &["Simulation", "模拟"],
        base_threshold: 2.2,
    },
];

fn suppressed_parents(key: &str) -> &'static [&'static str] {
    match key {
        "jrpg" | "crpg" | "arpg" => &["rpg_general"],
        "souls_like" | "metroidvania" | "hack_slash" => &["action_adventure"],
        "grand_strategy" | "tactical_srpg" | "rts_td" => &["strategy_general"],
        "city_automation" | "cozy_farming" => &["simulation_general"],
        _ => &[],
    }
}

struct CompiledGenreRule {
    rule: &'static GenreRule,
    primary_low: Vec<String>,
    secondary_low: Vec<String>,
    store_genres_low: Vec<String>,
}

fn compiled_genre_rules() -> &'static [CompiledGenreRule] {
    static RULES: OnceLock<Vec<CompiledGenreRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        GENRE_RULES
            .iter()
            .map(|rule| CompiledGenreRule {
                rule,
                primary_low: rule.primary_tags.iter().map(|s| s.to_lowercase()).collect(),
                secondary_low: rule.secondary_tags.iter().map(|s| s.to_lowercase()).collect(),
                store_genres_low: rule.store_genres.iter().map(|s| s.to_lowercase()).collect(),
            })
            .collect()
    })
}

struct KnownSeriesDef {
    pattern: &'static str,
    name: &'static str,
    /// Authoritative developers/publishers (lowercase substrings).
    /// When non-empty and the game has developer/publisher metadata, at least one must match.
    studios: &'static [&'static str],
    /// When true, requires studio verification EVEN if the game has no studio metadata
    /// (prevents broad phrases like `"Tales of <X>"` from false-matching offline).
    strict_studio: bool,
}

fn match_known_series_checked(
    text: &str,
    creators_low: &[String],
    is_authoritative_label: bool,
) -> Option<&'static str> {
    static SET: OnceLock<(RegexSet, Vec<KnownSeriesDef>)> = OnceLock::new();
    let (set, defs) = SET.get_or_init(|| {
        let defs: Vec<KnownSeriesDef> = vec![
            KnownSeriesDef {
                pattern: r"(?i)\b(resident\s*evil|biohazard)\b|生化危机",
                name: "生化危机 / Resident Evil",
                studios: &["capcom"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bfinal\s*fantasy\b|最终幻想",
                name: "最终幻想 / Final Fantasy",
                studios: &["square enix", "squaresoft", "square"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdark\s*souls\b|黑暗之魂",
                name: "黑暗之魂 / Dark Souls",
                studios: &["fromsoftware", "bandai namco", "namco"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\belden\s*ring\b|艾尔登法环",
                name: "艾尔登法环 / Elden Ring",
                studios: &["fromsoftware", "bandai namco"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\b(yakuza|like\s*a\s*dragon)\b|人中之龙|^如龙",
                name: "如龙 / Like a Dragon",
                studios: &["sega", "ryu ga gotoku"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bpersona\b|女神异闻录",
                name: "女神异闻录 / Persona",
                studios: &["atlus", "sega", "p-studio"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bshin\s*megami\s*tensei\b|真[·・\s]?女神转生",
                name: "真·女神转生 / SMT",
                studios: &["atlus", "sega"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bthe\s*legend\s*of\s*heroes\b|\btrails\s+(in\s+the\s+sky|of\s+cold\s+steel|from\s+zero|to\s+azure|into\s+reverie|through\s+daybreak|beyond\s+the\s+horizon)\b|英雄传说|(?:空|零|碧|闪|创|黎|界|晓)之轨迹",
                name: "英雄传说 / 轨迹系列",
                studios: &["falcom", "nis america", "xseed", "clouded leopard", "marvelous", "gungho", "ph3"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bys\s*(i|ii|iii|iv|v|vi|vii|viii|ix|x|origin|memories|oath|celceta|nordics)\b|伊苏",
                name: "伊苏 / Ys",
                studios: &["falcom", "nis america", "xseed", "clouded leopard", "marvelous", "dotemu"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcivilization\b|席德[·・]梅尔的文明|^文明\s*[IVX\d]",
                name: "文明 / Civilization",
                studios: &["firaxis", "2k", "aspyr"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btotal\s*war\b|全面战争",
                name: "全面战争 / Total War",
                studios: &["creative assembly", "sega", "feral interactive"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bassassin'?s\s*creed\b|刺客信条",
                name: "刺客信条 / Assassin's Creed",
                studios: &["ubisoft"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bgrand\s*theft\s*auto\b|\bgta\b|侠盗猎车手",
                name: "侠盗猎车手 / GTA",
                studios: &["rockstar"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bthe\s*elder\s*scrolls\b|\bskyrim\b|\boblivion\b|\bmorrowind\b|上古卷轴",
                name: "上古卷轴 / Elder Scrolls",
                studios: &["bethesda", "zenimax"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bfallout\b|異塵餘生|^辐射(?:\s*[123476]|[：:]|避难所|新维加斯|$)",
                name: "辐射 / Fallout",
                studios: &["bethesda", "obsidian", "interplay", "black isle", "behaviour"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmonster\s*hunter\b|怪物猎人",
                name: "怪物猎人 / Monster Hunter",
                studios: &["capcom"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\batelier\s+\w+|炼金工房",
                name: "炼金工房 / Atelier",
                studios: &["koei tecmo", "gust"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btomb\s*raider\b|古墓丽影",
                name: "古墓丽影 / Tomb Raider",
                studios: &["crystal dynamics", "eidos", "square enix", "core design", "aspyr", "amazon"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)^doom(?:\s*(?:ii|2|3|64|eternal|vfr|the\s+dark\s+ages|\+\s*doom|\(1993\)|:\s*the\s+dark\s+ages))?$|\bdoom\s+(eternal|64|3|ii|vfr|the\s+dark\s+ages)\b|毁灭战士|毀滅戰士",
                name: "毁灭战士 / DOOM",
                studios: &["id software", "bethesda", "nightdive", "nerve"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bhalf[\s\-]*life\b|半衰期|半条命|戰慄時空|战栗时空",
                name: "半衰期 / Half-Life",
                studios: &["valve", "gearbox", "crowbar collective"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bf\.e\.a\.r\.?\b|极度恐慌|極度恐慌|戰慄突擊|战栗突击",
                name: "极度恐慌 / F.E.A.R.",
                studios: &["monolith", "warner", "day 1", "sierra", "timegate", "vivendi"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)^portal(?:\s*[12]|\s+with\s+rtx|[:\s]+(?:stories|reloaded|revolution|still\s+alive|forbidden\s+testing\s+tracks|bagley|community\s+edition))?$|\bbridge\s+constructor\s+portal\b|\baperture\s+desk\s+job\b|^传送门(?:\s*[12])?$|^傳送門(?:\s*[12])?$",
                name: "传送门 / Portal",
                studios: &["valve", "prism studios", "clockstone", "headup", "lightspeed", "nvidia"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bborderlands\b|\btiny\s*tina'?s\b|无主之地",
                name: "无主之地 / Borderlands",
                studios: &["gearbox", "2k", "telltale"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bbioshock\b|生化奇兵",
                name: "生化奇兵 / BioShock",
                studios: &["2k", "irrational", "blind squirrel"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)^metro$|\bmetro\s*(2033|last\s*light|exodus|redux|awakening)\b|^地铁[：:]|^地鐵[：:]",
                name: "地铁 / Metro",
                studios: &["4a games", "deep silver", "vertigo games"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bthe\s*witcher\b|\bgwent\b|^巫师(?:\s*[123]|之|[：:]|$)|^巫師(?:\s*[123]|之|[：:]|$)",
                name: "巫师 / The Witcher",
                studios: &["cd projekt", "spokko", "fool's theory", "atari"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\blego\b|乐高",
                name: "乐高 / LEGO",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bage\s*of\s*empires\b|\bage\s*of\s*mythology\b|帝国时代",
                name: "帝国时代 / Age of Empires",
                studios: &["xbox game studios", "microsoft", "world's edge", "forgotten empires", "relic", "ensemble"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bstar\s*wars\b|星球大战",
                name: "星球大战 / Star Wars",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bbatman\b|蝙蝠侠",
                name: "蝙蝠侠 / Batman",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdishonored\b|^耻辱(?:\s*[12]|[：:])",
                name: "耻辱 / Dishonored",
                studios: &["arkane", "bethesda"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bhitman\b|刺客任務|^杀手(?:\s*\d|[：:]|$)",
                name: "杀手 / Hitman",
                studios: &["io interactive", "square enix", "eidos", "warner bros", "feral interactive"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmetal\s*gear\b|合金装备|潜龙谍影",
                name: "合金装备 / Metal Gear",
                studios: &["konami", "kojima", "platinumgames"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdevil\s*may\s*cry\b|\bdmc:\s*devil\s*may\s*cry\b|鬼泣|惡魔獵人",
                name: "鬼泣 / Devil May Cry",
                studios: &["capcom", "ninja theory"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bstreet\s*fighter\b|街头霸王",
                name: "街头霸王 / Street Fighter",
                studios: &["capcom"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btekken\b|^铁拳(?:\s*\d|[：:]|$)",
                name: "铁拳 / Tekken",
                studios: &["bandai namco", "namco", "arika"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bguilty\s*gear\b|罪恶装备",
                name: "罪恶装备 / Guilty Gear",
                studios: &["arc system works"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmortal\s*kombat\b|真人快打",
                name: "真人快打 / Mortal Kombat",
                studios: &["netherrealm", "warner bros", "qloc", "shiver"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdivinity(?:\s*[2ii]|\s*[:：]|\s+original\s+sin|\s+dragon\s+commander)|\bbeyond\s+divinity\b|\bdivine\s+divinity\b|^神界[：:]",
                name: "神界 / Divinity",
                studios: &["larian"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bbaldur'?s\s*gate\b|博德之门",
                name: "博德之门 / Baldur's Gate",
                studios: &["larian", "beamdog", "bioware", "interplay", "atari"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bhollow\s*knight\b|空洞骑士",
                name: "空洞骑士 / Hollow Knight",
                studios: &["team cherry"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bhades\b|哈迪斯",
                name: "哈迪斯 / Hades",
                studios: &["supergiant"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bori\s+and\s+the\b|奥日|精灵与(?:萤火意志|黑暗森林)",
                name: "奥日 / Ori",
                studios: &["moon studios", "xbox game studios", "microsoft", "iam8bit"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsubnautica\b|深海迷航",
                name: "深海迷航 / Subnautica",
                studios: &["unknown worlds", "krafton"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdanganronpa\b|弹丸论破",
                name: "弹丸论破 / Danganronpa",
                studios: &["spike chunsoft"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\b(ace\s*attorney|phoenix\s*wright|apollo\s*justice)\b|逆转裁判|大逆转裁判",
                name: "逆转裁判 / Ace Attorney",
                studios: &["capcom"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsteins;?\s*gate\b|命运石之门",
                name: "命运石之门 / Steins;Gate",
                studios: &["mages", "5pb", "spike chunsoft", "nitroplus"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bzero\s*escape\b|极限脱出",
                name: "极限脱出 / Zero Escape",
                studios: &["spike chunsoft", "chunsoft"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsonic\b|索尼克",
                name: "索尼克 / Sonic",
                studios: &["sega", "sonic team"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmega\s*man\b|洛克人",
                name: "洛克人 / Mega Man",
                studios: &["capcom"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcastlevania\b|恶魔城",
                name: "恶魔城 / Castlevania",
                studios: &["konami", "mercurysteam", "digital eclipse", "m2"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bnier\b|尼尔[：:·\s]|尼尔机械纪元|尼尔人工生命",
                name: "尼尔 / NieR",
                studios: &["square enix", "platinumgames", "toylogic", "cavia"],
                strict_studio: false,
            },
            // Tales of (Bandai Namco): exact titles OR generic "Tales of ..." strictly verified by Bandai Namco!
            KnownSeriesDef {
                pattern: r"(?i)\btales\s+of\s+(arise|berseria|vesperia|symphonia|zestiria|graces|xillia|phantasia|destiny|eternia|rebirth|legendia|abyss|innocence|hearts|luminaria|crestoria|tempest|radiant)\b|破晓传奇|绯夜传奇|宵星传奇|仙乐传说|情热传说|美德传奇|无尽传说|深渊传说|宿命传说|幻想传说|永恒传说|心灵传说|圣洁传说",
                name: "传说系列 / Tales of",
                studios: &["bandai namco", "namco", "tri-crescendo", "tales studio"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btales\s+of\b|^tales$",
                name: "传说系列 / Tales of",
                studios: &["bandai namco", "namco", "tri-crescendo", "tales studio"],
                strict_studio: true,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bkingdom\s*hearts\b|王国之心",
                name: "王国之心 / Kingdom Hearts",
                studios: &["square enix"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdragon\s*quest\b|勇者斗恶龙",
                name: "勇者斗恶龙 / Dragon Quest",
                studios: &["square enix", "armor project", "koei tecmo", "artdink"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\boctopath\s*traveler\b|歧路旅人|八方旅人",
                name: "歧路旅人 / Octopath Traveler",
                studios: &["square enix", "acquire"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdisgaea\b|魔界战记",
                name: "魔界战记 / Disgaea",
                studios: &["nippon ichi", "nis america"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bxcom\b|幽浮",
                name: "幽浮 / XCOM",
                studios: &["firaxis", "2k", "microprose"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmount\s*&\s*blade\b|骑马与砍杀",
                name: "骑马与砍杀 / Mount & Blade",
                studios: &["taleworlds"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcrusader\s*kings\b|王国风云|十字军之王",
                name: "王国风云 / Crusader Kings",
                studios: &["paradox"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\beuropa\s*universalis\b|欧陆风云",
                name: "欧陆风云 / Europa Universalis",
                studios: &["paradox"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bhearts\s*of\s*iron\b|钢铁雄心",
                name: "钢铁雄心 / Hearts of Iron",
                studios: &["paradox"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcities:\s*skylines\b|城市[：:]\s*天际线",
                name: "城市：天际线 / Cities: Skylines",
                studios: &["colossal order", "paradox"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btwo\s*point\b|双点",
                name: "双点 / Two Point",
                studios: &["two point", "sega"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bpayday\b|收获日",
                name: "收获日 / PAYDAY",
                studios: &["overkill", "starbreeze", "505 games", "deep silver", "plaion"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bleft\s*4\s*dead\b|求生之路",
                name: "求生之路 / Left 4 Dead",
                studios: &["valve"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcounter[\s\-]*strike\b|反恐精英",
                name: "反恐精英 / Counter-Strike",
                studios: &["valve", "hidden path", "nexon"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcall\s*of\s*duty\b|^modern\s+warfare$|使命召唤|決勝時刻",
                name: "使命召唤 / Call of Duty",
                studios: &["activision", "infinity ward", "treyarch", "sledgehammer", "raven", "beenox", "high moon"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bbattlefield\b|战地风云|^战地\s*\d",
                name: "战地 / Battlefield",
                studios: &["electronic arts", "dice", "ea"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bfar\s*cry\b|孤岛惊魂",
                name: "孤岛惊魂 / Far Cry",
                studios: &["ubisoft", "crytek"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btom\s*clancy'?s\b|汤姆克兰西",
                name: "汤姆克兰西 / Tom Clancy's",
                studios: &["ubisoft", "red storm"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bneed\s*for\s*speed\b|极品飞车",
                name: "极品飞车 / Need for Speed",
                studios: &["electronic arts", "criterion", "ghost games", "slightly mad", "black box", "stellar"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bforza\b|极限竞速|極限競速",
                name: "极限竞速 / Forza",
                studios: &["playground games", "turn 10", "xbox game studios", "microsoft"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bwarhammer\b|战锤",
                name: "战锤 / Warhammer",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btouhou\b|东方\s*project|東方\s*project|东方(?:红魔乡|妖妖梦|永夜抄|花映塚|风神录|地灵殿|星莲船|神灵庙|辉针城|绀珠传|天空璋|鬼形兽|虹龙洞|兽王园|夜雀食堂|月神夜|幻想乡|刚欲异闻|凭依华|深秘录|心绮楼|非想天则|绯想天|萃梦想|求闻|大战争|秘封|幕华祭|雪莲华|归家|异文石)",
                name: "东方Project / Touhou",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bnekopara\b|巧克力和香子兰",
                name: "NEKOPARA",
                studios: &["neko works", "sekai project"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bs\.t\.a\.l\.k\.e\.r\.?\b|^潜行者(?:\s*2|[：:]|$)|^潛行者(?:\s*2|[：:]|$)",
                name: "潜行者 / S.T.A.L.K.E.R.",
                studios: &["gsc game world"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmafia\b|四海兄弟",
                name: "四海兄弟 / Mafia",
                studios: &["2k", "hangar 13", "illusion softworks", "2k czech"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsaints\s*row\b|黑道圣徒|黑街聖徒",
                name: "黑道圣徒 / Saints Row",
                studios: &["volition", "deep silver", "plaion", "thq"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bjust\s*cause\b|正当防卫|正當防衛",
                name: "正当防卫 / Just Cause",
                studios: &["avalanche studios", "square enix", "eidos"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bwatch\s*dogs\b|看门狗",
                name: "看门狗 / Watch Dogs",
                studios: &["ubisoft"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdeus\s*ex\b|杀出重围",
                name: "杀出重围 / Deus Ex",
                studios: &["eidos", "square enix", "ion storm"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdragon\s*age\b|龙腾世纪",
                name: "龙腾世纪 / Dragon Age",
                studios: &["bioware", "electronic arts"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmass\s*effect\b|质量效应",
                name: "质量效应 / Mass Effect",
                studios: &["bioware", "electronic arts"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdead\s*space\b|死亡空间",
                name: "死亡空间 / Dead Space",
                studios: &["visceral", "motive", "electronic arts"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsilent\s*hill\b|寂静岭",
                name: "寂静岭 / Silent Hill",
                studios: &["konami", "bloober", "neobards"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\boutlast\b|^逃生(?:\s*[12]|[：:]|试炼)",
                name: "逃生 / Outlast",
                studios: &["red barrels"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bamnesia:\s*(the\s+dark\s+descent|a\s+machine\s+for\s+pigs|rebirth|the\s+bunker)\b|^失忆症[：:]",
                name: "失忆症 / Amnesia",
                studios: &["frictional", "the chinese room"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\blittle\s*nightmares\b|小小梦魇",
                name: "小小梦魇 / Little Nightmares",
                studios: &["tarsier", "supermassive", "bandai namco"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\brisk\s*of\s*rain\b|雨中冒险",
                name: "雨中冒险 / Risk of Rain",
                studios: &["hopoo", "gearbox"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdarkest\s*dungeon\b|暗黑地牢",
                name: "暗黑地牢 / Darkest Dungeon",
                studios: &["red hook"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bfrostpunk\b|冰汽时代",
                name: "冰汽时代 / Frostpunk",
                studios: &["11 bit"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\blife\s*is\s*strange\b|奇异人生",
                name: "奇异人生 / Life is Strange",
                studios: &["dontnod", "don't nod", "deck nine", "square enix"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btrine\b|三位一体",
                name: "三位一体 / Trine",
                studios: &["frozenbyte", "thq nordic", "modus games"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bovercooked\b|胡闹厨房|煮糊了",
                name: "胡闹厨房 / Overcooked",
                studios: &["ghost town", "team17"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\ba\s*plague\s*tale\b|瘟疫传说",
                name: "瘟疫传说 / A Plague Tale",
                studios: &["asobo", "focus"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bnioh\b|仁王",
                name: "仁王 / Nioh",
                studios: &["team ninja", "koei tecmo"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdynasty\s*warriors\b|真[·・\s]?三国无双",
                name: "真·三国无双",
                studios: &["koei tecmo", "omega force"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdarksiders\b|暗黑血统",
                name: "暗黑血统 / Darksiders",
                studios: &["vigil", "gunfire", "airship syndicate", "thq nordic", "kaiko"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bwolfenstein\b|德军总部",
                name: "德军总部 / Wolfenstein",
                studios: &["machinegames", "id software", "bethesda", "arkane", "gray matter", "nerve"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bquake\b|雷神之锤",
                name: "雷神之锤 / Quake",
                studios: &["id software", "bethesda", "machinegames", "nightdive", "raven", "nerve", "saber"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bserious\s*sam\b|英雄萨姆",
                name: "英雄萨姆 / Serious Sam",
                studios: &["croteam", "devolver"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\balan\s*wake\b|心灵杀手",
                name: "心灵杀手 / Alan Wake",
                studios: &["remedy", "epic games"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdying\s*light\b|消逝的光芒",
                name: "消逝的光芒 / Dying Light",
                studios: &["techland", "warner bros"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bpathfinder(?:\s*[:：]|\s+kingmaker|\s+wrath)|\b开拓者[：:]",
                name: "开拓者 / Pathfinder",
                studios: &["owlcat", "paizo", "bkoms", "deep silver", "meta publishing"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bpillars\s*of\s*eternity\b|永恒之柱",
                name: "永恒之柱 / Pillars of Eternity",
                studios: &["obsidian", "paradox", "versus evil", "xbox game studios"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\banno\s*\d{4}\b|纪元\s*\d{4}",
                name: "纪元 / Anno",
                studios: &["ubisoft", "blue byte", "related designs"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btropico\b|海岛大亨",
                name: "海岛大亨 / Tropico",
                studios: &["kalypso", "haemimont", "limbic", "realmforge", "pop top"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcommand\s*&\s*conquer\b|命令与征服",
                name: "命令与征服 / C&C",
                studios: &["electronic arts", "westwood", "petroglyph"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bcompany\s*of\s*heroes\b|英雄连",
                name: "英雄连 / Company of Heroes",
                studios: &["relic", "sega", "feral interactive", "thq"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\btorchlight\b|火炬之光",
                name: "火炬之光 / Torchlight",
                studios: &["runic", "echtra", "perfect world", "xd"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bwe\s*were\s*here\b",
                name: "We Were Here",
                studios: &["total mayhem"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bmonster\s*train\b|怪物火车",
                name: "怪物火车 / Monster Train",
                studios: &["shiny shoe", "good shepherd", "big fan"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bhotline\s*miami\b|迈阿密热线",
                name: "迈阿密热线 / Hotline Miami",
                studios: &["dennaton", "devolver"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bblasphemous\b|神之亵渎",
                name: "神之亵渎 / Blasphemous",
                studios: &["the game kitchen", "team17"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bkingdom\s*rush\b|王国保卫战",
                name: "王国保卫战 / Kingdom Rush",
                studios: &["ironhide"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bthe\s*room\b|未上锁的房间",
                name: "未上锁的房间 / The Room",
                studios: &["fireproof"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\b100\s+hidden\b",
                name: "100 Hidden 寻物系列",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\b(100\s+\w+\s+cats|cats\s+hidden\s+in|a\s+building\s+full\s+of\s+cats|a\s+tower\s+full\s+of\s+cats)\b",
                name: "寻找猫咪 / Hidden Cats",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bzup!\s*\w*",
                name: "Zup! 系列",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bqop\b",
                name: "qop 系列",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bseek\s*girl\b",
                name: "Seek Girl",
                studios: &[],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bfive\s+nights\s+at\s+freddy'?s\b",
                name: "玩具熊的五夜后宫 / FNAF",
                studios: &["scott cawthon", "steel wool", "mega cat", "illumix"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bfears\s+to\s+fathom\b",
                name: "Fears to Fathom",
                studios: &["rayll"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsherlock\s+holmes\b|福尔摩斯",
                name: "福尔摩斯 / Sherlock Holmes",
                studios: &["frogwares", "focus", "nacon", "bigben"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bdeponia\b|德波尼亚",
                name: "德波尼亚 / Deponia",
                studios: &["daedalic"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsyberia\b|塞伯利亚",
                name: "塞伯利亚 / Syberia",
                studios: &["microids", "koalabs"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsniper\s+elite\b|狙击精英",
                name: "狙击精英 / Sniper Elite",
                studios: &["rebellion"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bworms\b|百战天虫|百戰天蟲",
                name: "百战天虫 / Worms",
                studios: &["team17"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bstronghold\b|^要塞(?:\s*[123]|[：:]|$)",
                name: "要塞 / Stronghold",
                studios: &["firefly"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\byou\s+don'?t\s+know\s+jack\b",
                name: "YOU DON'T KNOW JACK",
                studios: &["jackbox", "jellyvision"],
                strict_studio: false,
            },
            KnownSeriesDef {
                pattern: r"(?i)\bsakura\s+(swim|spirit|angels|beach|fantasy|santa|dungeon|shrine|space|nova|magical|sadist|gamer|cupid|knight|mmo|succubus|forest|alien|gym)\b",
                name: "Sakura 视觉小说系列",
                studios: &[],
                strict_studio: false,
            },
        ];
        let pats: Vec<&str> = defs.iter().map(|d| d.pattern).collect();
        (RegexSet::new(pats).unwrap(), defs)
    });

    let studio_matches = |studios: &[&str]| -> bool {
        studios.iter().any(|st| {
            let st_norm = normalize_studio_token(st);
            creators_low.iter().any(|c| c.contains(&st_norm))
        })
    };

    // When normalizing an authoritative bilingual label like "毀滅戰士 / Doom" or "刺客任務 / Hitman",
    // test both the full label and each `/`-separated part so anchored patterns (`^doom$`, `^metro$`) match.
    let mut segments: Vec<&str> = vec![text.trim()];
    if is_authoritative_label && text.contains('/') {
        for part in text.split('/') {
            let p = part.trim();
            if !p.is_empty() {
                segments.push(p);
            }
        }
    }

    let mut fallback_unverified: Option<&'static str> = None;
    for seg in segments {
        for idx in set.matches(seg).into_iter() {
            let def = &defs[idx];
            if def.studios.is_empty() {
                // Multi-publisher IP (LEGO, Star Wars, Warhammer, Touhou, etc.)
                if fallback_unverified.is_none() {
                    fallback_unverified = Some(def.name);
                }
                continue;
            }
            if !creators_low.is_empty() {
                if studio_matches(def.studios) {
                    // Studio-verified match wins immediately!
                    return Some(def.name);
                }
                // For authoritative franchise labels (e.g. Steam official "Half-Life" on a community VR mod),
                // allow canonicalizing unambiguous labels (`!strict_studio`) while still gating strict ones ("Tales").
                if is_authoritative_label && !def.strict_studio {
                    if fallback_unverified.is_none() {
                        fallback_unverified = Some(def.name);
                    }
                }
                continue;
            }
            // No creator metadata on this game (e.g. offline/minimal record)
            if def.strict_studio && !is_authoritative_label {
                continue;
            }
            if fallback_unverified.is_none() {
                fallback_unverified = Some(def.name);
            }
        }
    }
    fallback_unverified
}

/// Normalize developer/publisher strings for cross-check matching: decode HTML entities,
/// fold Traditional -> Simplified Chinese, lowercase, and collapse punctuation/hyphens
/// so `"Io-Interactive A/S"` matches `"io interactive"`, `"大宇資訊"` matches `"大宇资讯"`,
/// and `"熱脈遊戲"` matches `"热脉游戏"`.
fn normalize_studio_token(raw: &str) -> String {
    let decoded = decode_series_label(raw);
    let mut out = String::with_capacity(decoded.len());
    let mut prev_space = false;
    for ch in decoded.chars() {
        let folded = crate::zh_conv::to_simplified_char(ch).to_ascii_lowercase();
        if folded.is_alphanumeric() || !folded.is_ascii() {
            out.push(folded);
            prev_space = false;
        } else if !prev_space && !out.is_empty() {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// Decode common HTML entities found in Steam/Wiki franchise labels (e.g. `Dungeons &amp; Dragons`).
fn decode_series_label(raw: &str) -> String {
    raw.trim()
        .replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Strip common publisher/studio boilerplate suffixes to detect when a Steam `franchise` tag is
/// actually just a publisher hub (e.g. `"505 Games Official"`, `"GrabTheGames Publishing"`, `"Team17 Digital"`).
fn strip_publisher_suffixes(norm: &str) -> String {
    const SUFFIXES: &[&str] = &[
        "official",
        "publishing",
        "published",
        "presents",
        "digital",
        "interactive",
        "entertainment",
        "studios",
        "studio",
        "games",
        "game",
        "media",
        "dev",
        "inc",
        "llc",
        "ltd",
        "corp",
        "co",
        "gmbh",
        "s a",
        "a s",
        "network",
        "游戏",
        "官方",
    ];
    let mut parts: Vec<&str> = norm.split_whitespace().collect();
    while parts.len() > 1 {
        let last = *parts.last().unwrap();
        if SUFFIXES.contains(&last) {
            parts.pop();
        } else {
            break;
        }
    }
    let mut joined = parts.join(" ");
    for sfx in ["游戏", "官方"] {
        if joined.ends_with(sfx) && joined.len() > sfx.len() {
            joined = joined.trim_end_matches(sfx).trim().to_string();
        }
    }
    joined
}

/// Returns true if a Steam `franchise` label is actually a generic category or publisher hub
/// (e.g. `"505 Games Official"`, `"Team17 Digital"`, `"Fulqrum"`, `"Simulation Games"`) rather than a game series.
fn is_publisher_or_generic_steam_franchise(label: &str, rec: &GameRecord, creators_low: &[String]) -> bool {
    const GENERIC_FRANCHISES: &[&str] = &[
        "simulation games",
        "hidden object",
        "am hidden object games",
        "indie games",
        "action games",
        "puzzle games",
        "casual games",
        "vr games",
        "free games",
        "strategy games",
        "rpg games",
        "adventure games",
        "racing games",
        "sports games",
        "wb games",
    ];
    let norm = normalize_studio_token(label);
    if norm.is_empty() || GENERIC_FRANCHISES.contains(&norm.as_str()) {
        return true;
    }

    // If the game's own English or localized title already contains the franchise name
    // (e.g. "Rusty Lake Hotel" -> "Rusty Lake", "Jackbox Party Pack" -> "Jackbox"), keep it as a true series!
    let core = strip_publisher_suffixes(&norm);
    let title_norm = normalize_studio_token(&format!("{} {}", rec.name, rec.localized_name));
    if !core.is_empty() && core.chars().count() >= 3 && title_norm.contains(&core) {
        return false;
    }

    // Obvious publisher-hub phrasing when NOT in game title
    if norm.ends_with(" official")
        || norm.ends_with(" publishing")
        || norm.ends_with(" presents")
        || norm.ends_with(" digital")
        || norm.ends_with(" interactive")
        || norm.ends_with(" media")
        || norm.ends_with(" dev")
        || norm.ends_with(" inc")
        || norm.ends_with(" games")
        || norm.ends_with("游戏")
    {
        for c in creators_low {
            let c_core = strip_publisher_suffixes(c);
            if !core.is_empty()
                && !c_core.is_empty()
                && (c.contains(&core) || core.contains(&c_core) || c_core == core)
            {
                return true;
            }
        }
        // Publisher hub words like "505 Games Official", "GrabTheGames Publishing", "PsychoFlux Presents"
        // are never genuine game series names when absent from the game's title.
        if norm.ends_with(" official")
            || norm.ends_with(" publishing")
            || norm.ends_with(" presents")
            || norm.ends_with(" digital")
            || norm.ends_with(" interactive")
            || norm.ends_with(" media")
            || norm.ends_with(" dev")
            || norm.ends_with(" inc")
            || norm.ends_with("游戏")
        {
            return true;
        }
    }

    // Exact match against any developer or publisher core (e.g. "Fulqrum" <-> "Fulqrum Publishing",
    // "WB Games" <-> "WB Games" / "Warner Bros. Games") when not in title!
    if !core.is_empty() && core.chars().count() >= 3 {
        for c in creators_low {
            let c_core = strip_publisher_suffixes(c);
            if c == &norm || (!c_core.is_empty() && (c_core == core || c.starts_with(&format!("{} ", core)))) {
                return true;
            }
        }
    }

    false
}

fn match_studio_alias(text: &str) -> Option<&'static str> {
    static SET: OnceLock<(RegexSet, Vec<&'static str>)> = OnceLock::new();
    let (set, names) = SET.get_or_init(|| {
        let defs: &[(&str, &str)] = &[
            (r"(?i)^valve\b", "Valve"),
            (r"(?i)from\s*software", "FromSoftware"),
            (r"(?i)\bcapcom\b", "Capcom / 卡普空"),
            (r"(?i)\bparadox\b", "Paradox / P社"),
            (r"(?i)\bsquare\s*enix\b", "Square Enix"),
            (r"(?i)\bsega\b", "SEGA / 世嘉"),
            (r"(?i)\batlus\b", "ATLUS"),
            (r"(?i)\bubisoft\b", "Ubisoft / 育碧"),
            (r"(?i)\bbandai\s*namco\b", "Bandai Namco / 万代南梦宫"),
            (r"(?i)\bkoei\s*tecmo\b", "Koei Tecmo / 光荣特库摩"),
            (r"(?i)\bdevolver\s*digital\b", "Devolver Digital"),
            (r"(?i)\bsupergiant\s*games\b", "Supergiant Games"),
            (r"(?i)\bklei\s*entertainment\b", "Klei Entertainment"),
            (r"(?i)\blarian\s*studios\b", "Larian Studios"),
            (r"(?i)\bcd\s*projekt\s*red\b", "CD Projekt Red"),
            (r"(?i)\bbethesda\b", "Bethesda / B社"),
            (r"(?i)\brockstar\b", "Rockstar Games"),
            (r"(?i)\bobsidian\b", "Obsidian / 黑曜石"),
            (r"(?i)\barkane\b", "Arkane Studios"),
            (r"(?i)\b(nihon\s*)?falcom\b", "Nihon Falcom"),
            (r"(?i)\bspike\s*chunsoft\b", "Spike Chunsoft"),
            (r"(?i)\bannapurna\b", "Annapurna Interactive"),
            (r"(?i)\bplaystation\b|\bsony\s*(?:interactive|computer|online)\s*entertainment\b", "Sony PlayStation / 索尼"),
            (r"(?i)\bxbox\s*game\s*studios\b|\bmicrosoft\s*(?:game\s*)?studios\b", "Xbox / 微软"),
            (r"(?i)\belectronic\s*arts\b|^ea\s+(?:sports|games|originals|motive)\b", "EA"),
            (r"(?i)\b2k\b", "2K"),
            (r"(?i)\bfiraxis\b", "Firaxis Games"),
            (r"(?i)\bhangar\s*13\b", "Hangar 13"),
            (r"(?i)\bvisual\s*concepts\b", "Visual Concepts"),
            (r"(?i)\birrational\s*games\b", "Irrational Games"),
            (r"(?i)\bactivision\b", "Activision / 动视"),
            (r"(?i)\bwarner\s*bros\.?\b|\bwb\s+games\b", "Warner Bros. / 华纳"),
            (r"(?i)\bkonami\b", "Konami / 科乐美"),
            (r"(?i)\bteam17\b", "Team17"),
            (r"(?i)\bhooded\s*horse\b", "Hooded Horse"),
            (r"(?i)\bchucklefish\b", "Chucklefish"),
            (r"(?i)\braw\s*fury\b", "Raw Fury"),
            (r"(?i)\bfocus\s*(entertainment|home)\b", "Focus Entertainment"),
            (r"(?i)\bthq\s*nordic\b", "THQ Nordic"),
            (r"(?i)\bcreative\s*assembly\b", "Creative Assembly"),
            (r"(?i)\bid\s*software\b", "id Software"),
            (r"(?i)\bkojima\s*productions\b", "Kojima Productions"),
            (r"(?i)\bremedy\s*entertainment\b", "Remedy"),
            (r"(?i)\bgamera\s*games\b", "Gamera Games"),
            (r"(?i)\b505\s*games\b", "505 Games"),
            (r"(?i)\bcoffee\s*stain\b", "Coffee Stain"),
            (r"(?i)\bio[\s\-]*interactive\b", "IO Interactive"),
            (r"(?i)\bsoftstar\b|软星科技|軟星科技|大宇资讯|大宇資訊", "大宇资讯 / Softstar"),
            (r"(?i)\bdomo\b", "DOMO"),
            (r"(?i)\btraveller'?s\s+tales\b|\btt\s+(games|fusion|odyssey)\b", "TT Games / Traveller's Tales"),
            (r"(?i)\bferal\s+interactive\b", "Feral Interactive"),
            (r"(?i)\baspyr\b", "Aspyr"),
            (r"(?i)\b(?:ea\s+)?dice\b", "DICE"),
            (r"(?i)\bbioware\b", "BioWare"),
            (r"(?i)\brespawn\b", "Respawn Entertainment"),
            (r"(?i)\bmaxis\b", "Maxis"),
            (r"(?i)\bpopcap\b", "PopCap"),
            (r"(?i)\bmachinegames\b", "MachineGames"),
            (r"(?i)\btango\s*gameworks\b", "Tango Gameworks"),
            (r"(?i)\binfinity\s*ward\b", "Infinity Ward"),
            (r"(?i)\btreyarch\b", "Treyarch"),
            (r"(?i)\bsledgehammer\b", "Sledgehammer Games"),
            (r"(?i)\braven\s*software\b", "Raven Software"),
            (r"(?i)\b(?:ryu\s+ga\s+gotoku|rgg)\s+studio\b", "RGG Studio"),
            (r"(?i)\bnaughty\s*dog\b", "Naughty Dog"),
            (r"(?i)\binsomniac\s*games\b", "Insomniac Games"),
            (r"(?i)\bsanta\s*monica\s*studio\b", "Santa Monica Studio"),
            (r"(?i)\bguerrilla(?:\s+games)?\b", "Guerrilla Games"),
            (r"(?i)\bsucker\s*punch\b", "Sucker Punch"),
            (r"(?i)\bbend\s*studio\b", "Bend Studio"),
            (r"(?i)\bhousemarque\b", "Housemarque"),
            (r"(?i)\bnixxes\b", "Nixxes Software"),
            (r"(?i)\bpolyphony\s*digital\b", "Polyphony Digital"),
            (r"(?i)\bbluepoint\s*games\b", "Bluepoint Games"),
            (r"(?i)\bplayground\s*games\b", "Playground Games"),
            (r"(?i)\bturn\s*10\b", "Turn 10"),
            (r"(?i)\bninja\s*theory\b", "Ninja Theory"),
            (r"(?i)\bundead\s*labs\b", "Undead Labs"),
            (r"(?i)\bcompulsion\s*games\b", "Compulsion Games"),
            (r"(?i)\b(?:343\s*industries|halo\s*studios)\b", "343 Industries"),
            (r"(?i)\bthe\s*coalition\b", "The Coalition"),
            (r"(?i)\bmojang\b", "Mojang Studios"),
            (r"(?i)\brocksteady\b", "Rocksteady"),
            (r"(?i)\bnetherrealm\b", "NetherRealm"),
            (r"(?i)\bmonolith\s*productions\b", "Monolith Productions"),
            (r"(?i)\bgearbox\s*software\b", "Gearbox Software"),
            (r"(?i)\bcodemasters\b", "Codemasters"),
            (r"(?i)\bhumble\s*games\b", "Humble Games"),
            (r"(?i)\bcurve\s*(games|digital)\b", "Curve Games"),
            (r"(?i)\bnacon\b", "Nacon"),
            (r"(?i)\bkalypso\s*media\b", "Kalypso Media"),
            (r"(?i)\btinybuild\b", "tinyBuild"),
            // Additional curated AAA, classic & boutique indie studios/labels
            (r"(?i)\bblizzard\b", "Blizzard Entertainment"),
            (r"(?i)\bdeep\s+silver\b", "Deep Silver"),
            (r"(?i)\brebellion\b", "Rebellion"),
            (r"(?i)\btechland\b", "Techland"),
            (r"(?i)\bcrytek\b", "Crytek"),
            (r"(?i)\bgsc\s+game\s+world\b", "GSC Game World"),
            (r"(?i)\b4a\s+games\b", "4A Games"),
            (r"(?i)\bbohemia\s+interactive\b", "Bohemia Interactive"),
            (r"(?i)\bfrontier\s+developments\b", "Frontier Developments"),
            (r"(?i)\brelic\s+entertainment\b", "Relic Entertainment"),
            (r"(?i)\bdouble\s+fine\b", "Double Fine"),
            (r"(?i)\binxile\b", "inXile"),
            (r"(?i)\bnightdive\b", "Nightdive Studios"),
            (r"(?i)\bpiranha\s+bytes\b", "Piranha Bytes"),
            (r"(?i)\bflying\s+wild\s+hog\b", "Flying Wild Hog"),
            (r"(?i)\bsupermassive\b", "Supermassive Games"),
            (r"(?i)\bdontnod\b|\bdon'?t\s+nod\b", "DON'T NOD"),
            (r"(?i)\btelltale\b", "Telltale"),
            (r"(?i)\bsaber\s+interactive\b", "Saber Interactive"),
            (r"(?i)\btripwire\b", "Tripwire Interactive"),
            (r"(?i)\bcrystal\s+dynamics\b", "Crystal Dynamics"),
            (r"(?i)\beidos[\s\-]*montr[eé]al\b", "Eidos-Montréal"),
            (r"(?i)\bbeamdog\b", "Beamdog"),
            (r"(?i)\bdovetail\b", "Dovetail Games"),
            (r"(?i)\bstardock\b", "Stardock"),
            (r"(?i)\bmicroids\b", "Microids"),
            (r"(?i)\bdaedalic\b", "Daedalic Entertainment"),
            (r"(?i)\bdotemu\b", "Dotemu"),
            (r"(?i)\bprivate\s+division\b", "Private Division"),
            (r"(?i)\bastragon\b", "astragon"),
            (r"(?i)\b11\s*bit\s*studios\b", "11 bit studios"),
            (r"(?i)\bfrictional\s+games\b", "Frictional Games"),
            (r"(?i)\bfrozenbyte\b", "Frozenbyte"),
            (r"(?i)\bfirefly\s+studios\b", "Firefly Studios"),
            (r"(?i)\bavalanche\s+studios\b", "Avalanche Studios"),
            (r"(?i)\bred\s+barrels\b", "Red Barrels"),
            (r"(?i)\bwargaming\b", "Wargaming"),
            (r"(?i)\barc\s+system\s+works\b", "Arc System Works"),
            (r"(?i)\bsnk\b", "SNK"),
            (r"(?i)\bkairosoft\b|开罗|開羅", "Kairosoft / 开罗"),
            (r"(?i)\bmarvelous\b", "Marvelous"),
            (r"(?i)\bnis\s+america\b|nippon\s+ichi", "NIS America / 日本一"),
            (r"(?i)\bidea\s+factory\b|\bcompile\s+heart\b", "Idea Factory / Compile Heart"),
            (r"(?i)\bplayism\b", "PLAYISM"),
            (r"(?i)\bvisualarts/key\b", "Key / VisualArts"),
            (r"(?i)方块游戏|方塊遊戲|\bcubegame\b", "方块游戏 / CubeGame"),
            (r"(?i)\bpathea\b|帕斯亚|帕斯亞", "帕斯亚科技 / Pathea"),
            (r"(?i)\bxd\s+network\b|\bx\.d\.\s*network\b|心动网络|心動網絡", "心动 / XD"),
            (r"(?i)\baurogon\b|烛龙|燭龍", "烛龙 / Aurogon"),
            (r"(?i)\bindieark\b", "IndieArk"),
            (r"(?i)\b2p\s+games\b", "2P Games"),
            (r"(?i)\bastrolabe\s+games\b", "Astrolabe Games"),
            (r"(?i)\bspiral\s+up\s+games\b", "Spiral Up Games"),
            (r"(?i)\bgamirror\b", "Gamirror Games"),
            (r"(?i)\brusty\s+lake\b", "Rusty Lake / 绣湖"),
            (r"(?i)\bzachtronics\b", "Zachtronics"),
            (r"(?i)\bamanita\s+design\b", "Amanita Design"),
            (r"(?i)\bjackbox\b", "Jackbox Games"),
            (r"(?i)\bedmund\s+mcmillen\b", "Edmund McMillen"),
            (r"(?i)\blandfall\b", "Landfall"),
            (r"(?i)\bartifex\s+mundi\b", "Artifex Mundi"),
            (r"(?i)\bnew\s+blood\b", "New Blood Interactive"),
            (r"(?i)\bfellow\s+traveller\b", "Fellow Traveller"),
            (r"(?i)\bkepler\s+interactive\b", "Kepler Interactive"),
            (r"(?i)\bno\s+more\s+robots\b", "No More Robots"),
            (r"(?i)\bfinji\b", "Finji"),
            (r"(?i)\bplaystack\b", "Playstack"),
            (r"(?i)\bgood\s+shepherd\b", "Good Shepherd"),
            (r"(?i)\barmor\s+games\b", "Armor Games"),
            (r"(?i)\bmotion\s+twin\b", "Motion Twin"),
            (r"(?i)\bre[\s\-]*logic\b", "Re-Logic"),
            (r"(?i)\bconcernedape\b", "ConcernedApe"),
            (r"(?i)\bteam\s+cherry\b", "Team Cherry"),
            (r"(?i)\bwube\s+software\b", "Wube Software"),
            (r"(?i)\bghost\s+ship\b", "Ghost Ship Games"),
            (r"(?i)\biron\s+gate\b", "Iron Gate"),
            (r"(?i)\bmega\s+crit\b", "Mega Crit"),
            (r"(?i)\bmimimi\b", "Mimimi Games"),
            (r"(?i)\bthe\s+game\s+kitchen\b", "The Game Kitchen"),
            (r"(?i)\bcotton\s*game\b|胖布丁", "Cotton Game / 胖布丁"),
        ];
        let pats: Vec<&str> = defs.iter().map(|(p, _)| *p).collect();
        let names: Vec<&'static str> = defs.iter().map(|(_, n)| *n).collect();
        (RegexSet::new(pats).unwrap(), names)
    });
    set.matches(text).into_iter().next().map(|idx| names[idx])
}

pub fn detect_nsfw_reason(rec: &GameRecord) -> Option<&'static str> {
    if rec.ai_is_nsfw {
        return Some("AI/Agent 显式标注为成人/R18内容");
    }
    if rec.content_descriptors.contains(&3) {
        return Some("Steam 官方成人色情内容标识 (Descriptor 3)");
    }
    if rec.igdb_themes.iter().any(|t| t.eq_ignore_ascii_case("Erotic")) {
        return Some("IGDB 权威主题标注为 Erotic");
    }
    if rec.wiki_genres.iter().any(|g| {
        let low = g.to_lowercase();
        low.contains("eroge")
            || low.contains("hentai")
            || low.contains("pornograph")
            || low == "adult video game"
    }) {
        return Some("Wiki 权威题材标注为成人/R18游戏");
    }

    let tag_low: HashMap<String, i64> = rec
        .tags
        .iter()
        .map(|(k, &v)| (k.to_lowercase(), v))
        .collect();
    if tag_low.is_empty() {
        return None;
    }

    // On Steam, Valve strictly enforces `content_descriptors` (1/3/4) for games containing sexual/nudity
    // content. Mainstream all-ages games (like Cookie Clicker, AppID 1454400) are frequently brigaded
    // with meme tags like "Hentai" / "NSFW" despite having ZERO sexual content descriptors from Valve.
    // Never isolate a live Steam game solely from community meme tags when Valve declares no sexual descriptor!
    let has_sexual_descriptor =
        rec.content_descriptors.contains(&1) || rec.content_descriptors.contains(&4);
    let has_steam_meta = !rec.is_non_steam
        && !rec.is_delisted
        && rec.sources.iter().any(|s| {
            matches!(
                s.as_str(),
                "steam_store_batch" | "steam_store" | "appinfo.vdf"
            )
        });
    if has_steam_meta && !has_sexual_descriptor {
        return None;
    }

    let max_weight = tag_low.values().copied().max().unwrap_or(1).max(1);
    let mut sorted: Vec<(&String, &i64)> = tag_low.iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(a.1));
    let top4: HashSet<&str> = sorted.iter().take(4).map(|(k, _)| k.as_str()).collect();
    let mainstream_guards = [
        "open world",
        "action rpg",
        "crpg",
        "souls-like",
        "fps",
        "grand strategy",
        "cyberpunk",
        "clicker",
        "idler",
    ];
    let is_mainstream = mainstream_guards.iter().any(|g| top4.contains(g));

    // When a game has official sexual content descriptor (1 or 4) OR is delisted/non-Steam (no descriptors),
    // require explicit R18 tags to rank in top 4 AND hold >= 25% of top tag weight.
    let strong_r18_tag = |name: &str| -> bool {
        let w = tag_low.get(name).copied().unwrap_or(0);
        w > 0 && top4.contains(name) && (w as f64 / max_weight as f64) >= 0.25
    };

    if !is_mainstream
        && (strong_r18_tag("hentai")
            || strong_r18_tag("nsfw")
            || strong_r18_tag("adult content"))
    {
        return Some(if has_sexual_descriptor {
            "Steam 色情/裸露分级 + 核心 R18 标签"
        } else {
            "核心高权重 R18 标签 (无官方分级数据)"
        });
    }

    if tag_low.contains_key("sexual content")
        && tag_low.contains_key("nudity")
        && top4.contains("sexual content")
        && !is_mainstream
        && rec.content_descriptors.contains(&4)
        && (tag_low.contains_key("anime")
            || tag_low.contains_key("visual novel")
            || tag_low.contains_key("dating sim"))
    {
        return Some("Steam 频繁色情/裸露分级 (Descriptor 4) + 成人向核心标签");
    }
    None
}

pub fn detect_nsfw(rec: &GameRecord) -> bool {
    detect_nsfw_reason(rec).is_some()
}

pub fn detect_non_game_kind(rec: &GameRecord) -> Option<&'static str> {
    static RUNTIME_RE: OnceLock<Regex> = OnceLock::new();
    static DEMO_RE: OnceLock<Regex> = OnceLock::new();
    static SOUNDTRACK_RE: OnceLock<Regex> = OnceLock::new();
    static SERVER_RE: OnceLock<Regex> = OnceLock::new();

    let runtime_re = RUNTIME_RE.get_or_init(|| {
        Regex::new(r"(?i)^(proton\s|steam\s+linux\s+runtime|steamworks\s+common|steamvr|steam\s+controller|source\s+sdk)").unwrap()
    });
    let demo_re = DEMO_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(playtest|closed\s*beta|open\s*beta|beta\s*test|test\s*server|public\s*test|pts|demo|prologue|trial\s*version)\b|试玩版|测试服|体验版|序章").unwrap()
    });
    let soundtrack_re = SOUNDTRACK_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(soundtrack|original\s*score|ost|artbook|art\s*book|digital\s*art)\b|原声带|原声集|美术集").unwrap()
    });
    let server_re = SERVER_RE.get_or_init(|| {
        Regex::new(r"(?i)\b(dedicated\s*server|server\s*tool|modding\s*tool|modkit|development\s+kit|dev\s*kit|editor|sdk)\b|\btools$").unwrap()
    });

    let name_all = format!("{} {}", rec.name, rec.localized_name);

    if runtime_re.is_match(&name_all) || rec.app_type == "config" {
        return Some("runtime");
    }
    if matches!(rec.app_type.as_str(), "music" | "video") || soundtrack_re.is_match(&name_all) {
        return Some("media");
    }
    if rec.app_type == "dlc" {
        return Some("dlc");
    }
    if matches!(rec.app_type.as_str(), "demo" | "beta") || demo_re.is_match(&name_all) {
        return Some("demo_beta");
    }
    if matches!(rec.app_type.as_str(), "tool" | "application")
        || rec.ai_is_utility
        || server_re.is_match(rec.name.trim())
        || server_re.is_match(rec.localized_name.trim())
    {
        return Some("tool_software");
    }

    if !rec.tags.is_empty() {
        let mut sorted: Vec<(&String, &i64)> = rec.tags.iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(a.1));
        let top3: HashSet<&str> = sorted.iter().take(3).map(|(k, _)| k.as_str()).collect();
        let utility_tags = [
            "Utilities",
            "Software",
            "Design & Illustration",
            "Animation & Modeling",
            "Video Production",
            "Audio Production",
            "Photo Editing",
            "Web Publishing",
            "Software Training",
            "Game Development",
            "Benchmark",
        ];
        let game_guards = ["Simulation", "Strategy", "RPG", "Puzzle", "Adventure", "Action"];
        if utility_tags.iter().any(|u| top3.contains(u))
            && !game_guards.iter().any(|g| top3.contains(g))
        {
            return Some("tool_software");
        }
    }

    None
}

pub fn extract_title_stem(name: &str) -> String {
    static EDITION_RE: OnceLock<Regex> = OnceLock::new();
    static SPLIT_RE: OnceLock<Regex> = OnceLock::new();
    static TAIL_RE: OnceLock<Regex> = OnceLock::new();
    static CJK_TAIL_RE: OnceLock<Regex> = OnceLock::new();
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    static WS_RE: OnceLock<Regex> = OnceLock::new();

    let edition_re = EDITION_RE.get_or_init(|| {
        Regex::new(r"(?i)(\s*[-:–—]\s*(definitive|complete|ultimate|goty|game of the year|enhanced|remastered|director'?s\s*cut|anniversary|royal|golden|hd|deluxe|special|collector'?s|redux|legacy|standard|classic|expanded|final\s*cut|年度版|终极版|重制版|决定版|完全版|导演剪辑版).*$|\s+(definitive|complete|ultimate|goty|enhanced|remastered|hd|redux|deluxe)\s*(edition)?$|\s*\(\d{4}\)$)").unwrap()
    });
    let split_re = SPLIT_RE.get_or_init(|| Regex::new(r"\s*[:：]\s*|\s+[–—-]\s+").unwrap());
    let tail_re = TAIL_RE.get_or_init(|| {
        Regex::new(r"(?i)\s+(?:[IVX]{1,4}|\d{1,2}|zero|origins?|returns?|reborn|reloaded)$").unwrap()
    });
    let cjk_tail_re = CJK_TAIL_RE.get_or_init(|| {
        Regex::new(r"(?i)([\p{Han}]{2,})(?:\s*(?:\d{1,2}|[IVX]{1,4}|SP|XX))$").unwrap()
    });
    let num_re = NUM_RE.get_or_init(|| Regex::new(r"\s+\d+$").unwrap());
    let ws_re = WS_RE.get_or_init(|| Regex::new(r"\s+").unwrap());

    if name.trim().is_empty() {
        return String::new();
    }
    let mut s = name.replace(['™', '®', '©'], "");
    s = edition_re.replace_all(&s, "").trim().to_string();
    let parts: Vec<&str> = split_re.splitn(&s, 2).collect();
    if parts.len() > 1 && parts[0].trim().chars().count() >= 4 {
        s = parts[0].trim().to_string();
    }
    s = tail_re.replace_all(&s, "").trim().to_string();
    s = cjk_tail_re.replace(&s, "$1").trim().to_string();
    s = num_re.replace_all(&s, "").trim().to_string();
    s = ws_re.replace_all(&s, " ").trim_matches(|c| matches!(c, ' ' | '-' | ':' | '_')).to_string();
    s
}

pub fn normalize_studio(name: &str) -> String {
    static PLATFORM_RE: OnceLock<Regex> = OnceLock::new();
    static LEGAL_SUFFIX_RE: OnceLock<Regex> = OnceLock::new();
    // Strip platform porting tags like "(Mac)", "(Linux)", "(Windows)" at end of studio name
    let platform_re = PLATFORM_RE.get_or_init(|| {
        Regex::new(r"(?i)\s*\((?:mac|macos|linux|windows|steamos|pc)\)\s*$").unwrap()
    });
    // Strip ONLY trailing corporate/legal boilerplate (anchored at `$`) so middle words in
    // studio names like "GSC Game World", "The Game Kitchen", "11 bit studios" are NEVER mangled!
    let legal_re = LEGAL_SUFFIX_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:,\s*|\s+)(?:co\.?,?\s*ltd\.?|sp\.?\s*z\s*o\.?o\.?|s\.r\.l\.?|s\.a\.?|a/s|b\.v\.|k\.k\.|gmbh|llc|inc\.?|ltd\.?|corp\.?|corporation|limited|pty\.?\s*ltd\.?)\s*$",
        )
        .unwrap()
    });

    let decoded = decode_series_label(name);
    let raw = decoded.trim();
    if raw.is_empty() {
        return String::new();
    }
    let without_plat = platform_re.replace(raw, "").trim().to_string();
    let candidate = if without_plat.is_empty() {
        raw
    } else {
        without_plat.as_str()
    };
    if let Some(canonical) = match_studio_alias(candidate) {
        return canonical.to_string();
    }
    let mut cleaned = candidate.to_string();
    for _ in 0..3 {
        let next = legal_re
            .replace(&cleaned, "")
            .trim_matches(|c| matches!(c, ' ' | ',' | '.' | '-'))
            .to_string();
        if next == cleaned || next.chars().count() < 2 {
            break;
        }
        cleaned = next;
    }
    if cleaned.chars().count() >= 2 {
        cleaned
    } else {
        candidate.to_string()
    }
}

/// Returns true when a Steam developer/publisher entry is explicitly tagged as a platform port
/// (e.g. `"Feral Interactive (Mac)"`, `"Aspyr (Linux)"`, `"Virtual Programming (Linux)"`).
fn is_platform_port_studio(raw: &str) -> bool {
    static PORT_RE: OnceLock<Regex> = OnceLock::new();
    let re = PORT_RE.get_or_init(|| {
        Regex::new(r"(?i)\((?:mac|macos|linux|windows|steamos)\)\s*$").unwrap()
    });
    re.is_match(raw.trim())
}

/// First-party / internal subsidiary studios that roll up into their parent group by default
/// when `separate_subsidiary_studios == false`.
fn subsidiary_parent_group(norm_studio: &str) -> Option<&'static str> {
    match norm_studio {
        "Firaxis Games" | "Hangar 13" | "Visual Concepts" | "Irrational Games" | "Cat Daddy Games" => {
            Some("2K")
        }
        "DICE" | "BioWare" | "Respawn Entertainment" | "Maxis" | "PopCap" | "Criterion"
        | "Criterion Games" | "Motive" | "Ghost Games" | "Visceral Games" => Some("EA"),
        "id Software" | "Arkane Studios" | "MachineGames" | "Tango Gameworks"
        | "ZeniMax Online" | "ZeniMax Online Studios" => Some("Bethesda / B社"),
        "Infinity Ward" | "Treyarch" | "Sledgehammer Games" | "Raven Software" | "Beenox"
        | "High Moon Studios" | "Toys for Bob" | "Vicarious Visions" => Some("Activision / 动视"),
        "Creative Assembly" | "RGG Studio" | "ATLUS" | "Two Point Studios"
        | "Sports Interactive" => Some("SEGA / 世嘉"),
        "Naughty Dog" | "Insomniac Games" | "Santa Monica Studio" | "Guerrilla"
        | "Guerrilla Games" | "Sucker Punch" | "Sucker Punch Productions" | "Bend Studio"
        | "Housemarque" | "Nixxes" | "Nixxes Software" | "Polyphony Digital"
        | "Bluepoint Games" => Some("Sony PlayStation / 索尼"),
        "Playground Games" | "Turn 10" | "Ninja Theory" | "Undead Labs" | "Compulsion Games"
        | "343 Industries" | "Halo Studios" | "The Coalition" | "Mojang" | "Mojang Studios" => {
            Some("Xbox / 微软")
        }
        "Rocksteady" | "NetherRealm" | "Monolith Productions"
        | "TT Games / Traveller's Tales" | "Avalanche Software" => Some("Warner Bros. / 华纳"),
        "Massive Entertainment" | "RedLynx" | "Blue Byte" | "Nadeo" | "Ivory Tower" => {
            Some("Ubisoft / 育碧")
        }
        "DOMO" => Some("大宇资讯 / Softstar"),
        _ => None,
    }
}

/// Studios acquired later in their history (with earlier titles published independently or by
/// other publishers): roll up into the parent group ONLY on games actually published by that parent.
fn contextual_subsidiary_parent(norm_studio: &str, pub_norms: &[String]) -> Option<&'static str> {
    let target: &'static str = match norm_studio {
        "Codemasters" => "EA",
        "Obsidian / 黑曜石" | "inXile" | "inXile entertainment" | "Double Fine"
        | "Double Fine Productions" => "Xbox / 微软",
        "Relic" | "Relic Entertainment" | "AMPLITUDE" | "Amplitude Studios" => "SEGA / 世嘉",
        "Crystal Dynamics" | "Eidos-Montréal" | "Eidos-Montreal" => "Square Enix",
        _ => return None,
    };
    if pub_norms.iter().any(|p| p == target) {
        Some(target)
    } else {
        None
    }
}

/// Script-, case-, and punctuation-insensitive merge key for studio/developer clustering
/// and same-creator validation (`"ALAWAR"` == `"Alawar"`, `"大宇資訊"` == `"大宇资讯"`,
/// `"Io-Interactive A/S"` == `"IO Interactive A/S"`).
fn canonical_studio_key(raw: &str) -> String {
    let norm = normalize_studio(raw);
    let tok = normalize_studio_token(&norm);
    strip_publisher_suffixes(&tok)
}

pub struct CategorizationEngine {
    config: AppConfig,
}

struct CompiledCustomRule<'a> {
    rule: &'a CustomRule,
    regex: Option<Regex>,
    tags_any_low: Vec<String>,
    tags_all_low: Vec<String>,
    devs_any_low: Vec<String>,
    pubs_any_low: Vec<String>,
}

impl CategorizationEngine {
    pub fn new(config: AppConfig) -> Self {
        Self { config }
    }

    fn dim_enabled(&self, dim: &str) -> bool {
        *self.config.dimensions.get(dim).unwrap_or(&true)
    }

    /// Explain classification reasons for a single game on-demand (used by the Inspector Drawer,
    /// ~0.03 ms per game without storing 50,000 reason strings across all snapshots).
    pub fn explain_single_game(&self, rec: &GameRecord) -> BTreeMap<String, String> {
        let mut single = BTreeMap::new();
        single.insert(rec.app_id, rec.clone());
        let mut cfg = self.config.clone();
        cfg.min_collection_size = 1;
        let engine = CategorizationEngine::new(cfg);
        let _ = engine.categorize_inner(&mut single, true);
        single
            .remove(&rec.app_id)
            .map(|r| r.category_reasons)
            .unwrap_or_default()
    }

    pub fn categorize(&self, games: &mut BTreeMap<u64, GameRecord>) -> Vec<CollectionPlan> {
        self.categorize_inner(games, true)
    }

    pub fn categorize_fast(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        collect_reasons: bool,
    ) -> Vec<CollectionPlan> {
        self.categorize_inner(games, collect_reasons)
    }

    fn categorize_inner(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        collect_reasons: bool,
    ) -> Vec<CollectionPlan> {
        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let style = self.config.naming_style.as_str();
        let dim_order = enabled_dimension_order(&self.config);
        let use_sub_order = self.config.sub_item_logical_order;

        // Pre-parse manual_exclude / manual_add by u64 AppID (eliminates 50,000+ to_string() calls)
        let manual_exclude_u64: HashMap<u64, &Vec<String>> = self
            .config
            .manual_exclude
            .iter()
            .filter_map(|(k, v)| k.parse::<u64>().ok().map(|id| (id, v)))
            .collect();
        let manual_add_u64: HashMap<u64, &Vec<String>> = self
            .config
            .manual_add
            .iter()
            .filter_map(|(k, v)| k.parse::<u64>().ok().map(|id| (id, v)))
            .collect();

        // Pre-compile custom rules ONCE per categorize() pass instead of per game!
        let compiled_custom: Vec<CompiledCustomRule<'_>> = if self.dim_enabled("custom") {
            self.config
                .custom_rules
                .iter()
                .filter(|r| r.enabled)
                .map(|rule| {
                    let regex = if rule.name_regex.is_empty() {
                        None
                    } else {
                        Regex::new(&format!("(?i){}", rule.name_regex)).ok()
                    };
                    CompiledCustomRule {
                        rule,
                        regex,
                        tags_any_low: rule.tags_any.iter().map(|s| s.to_lowercase()).collect(),
                        tags_all_low: rule.tags_all.iter().map(|s| s.to_lowercase()).collect(),
                        devs_any_low: rule
                            .developers_any
                            .iter()
                            .map(|s| crate::zh_conv::fold_search_text(s))
                            .collect(),
                        pubs_any_low: rule
                            .publishers_any
                            .iter()
                            .map(|s| crate::zh_conv::fold_search_text(s))
                            .collect(),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        // Precompute (is_nsfw, non_game_kind) ONCE per game instead of 3x (main + series + developer)
        let mut game_flags: HashMap<u64, (bool, Option<&'static str>)> =
            HashMap::with_capacity(games.len());
        for rec in games.values_mut() {
            rec.assigned_categories.clear();
            rec.category_reasons.clear();
            game_flags.insert(rec.app_id, (detect_nsfw(rec), detect_non_game_kind(rec)));
        }

        let series_map = if self.dim_enabled("series") {
            self.compute_series_clusters(games, &game_flags)
        } else {
            HashMap::new()
        };
        let dev_map = if self.dim_enabled("developer") {
            self.compute_developer_clusters(games, &game_flags)
        } else {
            HashMap::new()
        };

        let mut plans: BTreeMap<String, CollectionPlan> = BTreeMap::new();
        // Cache formatted (cname, cid) per (dimension, slug, label) — eliminates ~49,800 Sha1 + format! calls
        let label_cache: RefCell<HashMap<(String, String, String), (String, String)>> =
            RefCell::new(HashMap::with_capacity(256));

        let assign = |rec: &mut GameRecord,
                      plans: &mut BTreeMap<String, CollectionPlan>,
                      dimension: &str,
                      slug: &str,
                      label: &str,
                      reason: String| {
            let (cname, cid) = {
                let mut cache = label_cache.borrow_mut();
                let key = (dimension.to_string(), slug.to_string(), label.to_string());
                if let Some(pair) = cache.get(&key) {
                    pair.clone()
                } else {
                    let pair = (
                        format_category_name_ordered(
                            dimension,
                            slug,
                            label,
                            style,
                            &dim_order,
                            use_sub_order,
                        ),
                        make_collection_id(dimension, slug),
                    );
                    cache.insert(key, pair.clone());
                    pair
                }
            };
            if let Some(excluded) = manual_exclude_u64.get(&rec.app_id) {
                if excluded.iter().any(|e| e == &cname || e == label || e == &cid) {
                    return;
                }
            }
            if !rec.assigned_categories.contains(&cname) {
                rec.assigned_categories.push(cname.clone());
                if collect_reasons {
                    rec.category_reasons.insert(cname.clone(), reason.clone());
                }
            }
            let plan = plans.entry(cid.clone()).or_insert_with(|| CollectionPlan {
                collection_id: cid,
                name: cname,
                dimension: dimension.to_string(),
                app_ids: Vec::new(),
                description: reason,
            });
            // `games` is a sorted BTreeMap<u64, GameRecord>, so app_id is monotonically non-decreasing: O(1) dedup!
            if plan.app_ids.last() != Some(&rec.app_id) {
                plan.app_ids.push(rec.app_id);
            }
        };

        for rec in games.values_mut() {
            if self.config.exclude_hidden_games && rec.is_hidden {
                continue;
            }

            let (is_nsfw, non_game_kind) = game_flags
                .get(&rec.app_id)
                .copied()
                .unwrap_or((false, None));
            let is_non_game = non_game_kind.is_some();

            // 1. Special & edge cases
            if self.dim_enabled("special") {
                if is_nsfw {
                    let reason = detect_nsfw_reason(rec)
                        .unwrap_or("检测到成人内容标识或 R18 标签");
                    assign(rec, &mut plans, "special", "nsfw_r18", "成人 / R18 隔离", reason.into());
                }
                if rec.is_non_steam {
                    assign(rec, &mut plans, "special", "non_steam", "非 Steam 游戏", "来自本地 shortcuts.vdf".into());
                }
                if rec.is_delisted {
                    assign(rec, &mut plans, "special", "delisted", "已下架 / 绝版游戏", "Steam 商店已下架或无页面".into());
                }
                if rec.is_family_shared {
                    assign(rec, &mut plans, "special", "family_shared", "家庭共享 / 借玩", "非当前账号直接拥有或由家庭共享安装".into());
                }
                if rec.is_hidden {
                    assign(rec, &mut plans, "special", "hidden", "已隐藏项目", "在 Steam 中标记为隐藏".into());
                }
                if rec.is_installed && !is_non_game {
                    assign(rec, &mut plans, "special", "installed", "已安装 / 本地可玩", "检测到本地安装清单".into());
                }
                if rec.is_free && !is_non_game {
                    assign(rec, &mut plans, "special", "free", "免费 / 喜加一", "Steam 商店免费或免费许可".into());
                }
                match non_game_kind {
                    Some("runtime") => assign(rec, &mut plans, "special", "runtime", "运行库与兼容层 (Proton/SDK)", "系统工具/兼容层".into()),
                    Some("tool_software") => assign(rec, &mut plans, "special", "software", "软件与实用工具", "应用/软件类型或实用工具标签".into()),
                    Some("demo_beta") => assign(rec, &mut plans, "special", "demo_beta", "试玩版 / 测试服 / Beta", "Demo/Playtest/测试服".into()),
                    Some("media") => assign(rec, &mut plans, "special", "media_ost", "原声带 / 视频 / 艺术集", "原声音乐或视频内容".into()),
                    Some("dlc") => assign(rec, &mut plans, "special", "dlc", "DLC / 扩展包", "扩展内容".into()),
                    _ => {}
                }
            }

            if (is_nsfw && self.config.exclude_nsfw_from_general)
                || (is_non_game && self.config.exclude_tools_from_genres)
            {
                self.apply_custom_rules(
                    rec,
                    &mut plans,
                    is_non_game,
                    &compiled_custom,
                    &assign,
                );
                continue;
            }

            // 2. Play status & progress
            if self.dim_enabled("play_status") {
                let pt = rec.playtime_minutes;
                if rec.is_perfect_achievements() {
                    let msg = format!("已解锁全部 {} 项成就", rec.achievements_total);
                    assign(rec, &mut plans, "play_status", "perfect_100", "全成就 / 白金达成", msg);
                }
                if rec.playtime_2weeks_minutes > 0
                    || (rec.last_played > 0 && (now_ts - rec.last_played) <= 30 * 86400)
                {
                    assign(rec, &mut plans, "play_status", "playing_now", "正在游玩 / 近期活跃", "近 30 天内游玩过".into());
                }
                if pt == 0 {
                    assign(rec, &mut plans, "play_status", "unplayed", "从未游玩 / 喜加一积灰", "游玩时长为 0 分钟".into());
                } else if pt < 120 {
                    assign(rec, &mut plans, "play_status", "tried", "浅尝辄止 (<2小时)", format!("游玩 {} 分钟", pt));
                } else if pt < 1200 {
                    assign(rec, &mut plans, "play_status", "moderate", "中度游玩 (2~20小时)", format!("游玩 {:.1} 小时", pt as f64 / 60.0));
                } else if pt < 6000 {
                    assign(rec, &mut plans, "play_status", "deep", "深度沉迷 (20~100小时)", format!("游玩 {:.1} 小时", pt as f64 / 60.0));
                } else {
                    assign(rec, &mut plans, "play_status", "hundred_plus", "精神时光屋 (100小时+)", format!("游玩 {:.1} 小时", pt as f64 / 60.0));
                }
                if pt > 0 && rec.last_played > 0 && (now_ts - rec.last_played) > 365 * 86400 {
                    assign(rec, &mut plans, "play_status", "dormant", "长期吃灰 (>1年未玩)", "超过一年未启动".into());
                }
            }

            // 3. Refined genres
            if self.dim_enabled("genre") {
                let matched = self.score_genres(rec);
                if !matched.is_empty() {
                    let limit = self.config.max_genres_per_game.max(1);
                    for (rule, score, why) in matched.into_iter().take(limit) {
                        assign(
                            rec,
                            &mut plans,
                            "genre",
                            rule.key,
                            rule.label,
                            format!("标签匹配 ({}, 分值 {:.1})", why, score),
                        );
                    }
                } else if self.config.include_uncategorized_bucket {
                    assign(
                        rec,
                        &mut plans,
                        "genre",
                        "uncategorized",
                        "待分类 / 信息不足",
                        "缺少足够题材标签，可开启 AI 兜底或手动归类".into(),
                    );
                }
            }

            // 4. Multiplayer & Co-op (Steam + IGDB + Wikidata/PCGW game modes)
            if self.dim_enabled("multiplayer") {
                let cats_low: HashSet<String> = rec.categories.iter().map(|c| c.to_lowercase()).collect();
                let tags_low: HashSet<String> = rec.tags.keys().map(|t| t.to_lowercase()).collect();
                let igdb_modes_low: HashSet<String> =
                    rec.igdb_game_modes.iter().map(|m| m.to_lowercase()).collect();
                let wiki_modes_low: Vec<String> =
                    rec.wiki_game_modes.iter().map(|m| m.to_lowercase()).collect();

                let has_local = [
                    "shared/split screen",
                    "shared/split screen co-op",
                    "shared/split screen pvp",
                    "remote play together",
                    "同屏/分屏合作",
                    "同屏/分屏玩家对战",
                    "同屏/分屏",
                    "远程同乐",
                ]
                .iter()
                .any(|k| cats_low.contains(*k))
                    || ["local co-op", "local multiplayer", "split screen", "4 player local"]
                        .iter()
                        .any(|k| tags_low.contains(*k))
                    || igdb_modes_low.contains("split screen")
                    || wiki_modes_low.iter().any(|m| m.contains("split") || m.contains("local"));

                let has_online_coop = ["online co-op", "co-op", "在线合作", "合作"]
                    .iter()
                    .any(|k| cats_low.contains(*k))
                    || ["online co-op", "co-op", "co-op campaign"]
                        .iter()
                        .any(|k| tags_low.contains(*k))
                    || igdb_modes_low.contains("co-operative")
                    || wiki_modes_low.iter().any(|m| m.contains("co-op") || m.contains("cooperative"));

                let has_pvp = ["online pvp", "pvp", "线上玩家对战", "玩家对战"]
                    .iter()
                    .any(|k| cats_low.contains(*k))
                    || ["pvp", "competitive", "battle royale", "moba", "esports"]
                        .iter()
                        .any(|k| tags_low.contains(*k))
                    || igdb_modes_low.contains("battle royale")
                    || wiki_modes_low.iter().any(|m| m.contains("battle royale") || m.contains("pvp"));

                let has_mmo = ["mmo", "大型多人在线"].iter().any(|k| cats_low.contains(*k))
                    || ["mmorpg", "massively multiplayer"].iter().any(|k| tags_low.contains(*k))
                    || igdb_modes_low.iter().any(|m| m.contains("massively multiplayer"))
                    || wiki_modes_low.iter().any(|m| m.contains("massively multiplayer") || m == "mmo")
                    || rec.genres.iter().any(|g| {
                        let gl = g.to_lowercase();
                        gl == "massively multiplayer" || gl == "大型多人在线"
                    });

                let has_single = cats_low.contains("single-player")
                    || cats_low.contains("单人")
                    || tags_low.contains("singleplayer")
                    || igdb_modes_low.contains("single player")
                    || wiki_modes_low.iter().any(|m| m.contains("single-player") || m.contains("single player"));

                if has_local {
                    assign(rec, &mut plans, "multiplayer", "local_coop", "本地同屏 / 远程同乐", "支持同屏/分屏或远程同乐".into());
                }
                if has_online_coop {
                    assign(rec, &mut plans, "multiplayer", "online_coop", "在线合作 / Co-op", "支持在线联机合作".into());
                }
                if has_pvp {
                    assign(rec, &mut plans, "multiplayer", "pvp", "多人竞技 / PvP", "支持玩家对抗/竞技".into());
                }
                if has_mmo {
                    assign(rec, &mut plans, "multiplayer", "mmo", "大型多人在线 / MMO", "MMO/MMORPG".into());
                }
                if has_single && !(has_online_coop || has_pvp || has_mmo) {
                    assign(rec, &mut plans, "multiplayer", "singleplayer_only", "纯粹单人", "仅单人游玩体验".into());
                }
            }

            // 5. Features & Platforms
            if self.dim_enabled("features") {
                let cats_low: HashSet<String> = rec.categories.iter().map(|c| c.to_lowercase()).collect();
                if rec.steam_deck_category == 3 {
                    assign(rec, &mut plans, "features", "deck_verified", "Steam Deck 认证", "Deck 官方绿标认证".into());
                } else if rec.steam_deck_category == 2 {
                    assign(rec, &mut plans, "features", "deck_playable", "Steam Deck 可玩", "Deck 官方黄标可玩".into());
                }
                if !rec.supported_languages.is_empty() {
                    if rec.has_chinese() {
                        assign(rec, &mut plans, "features", "chinese", "官方支持中文", "支持简体或繁体中文".into());
                    } else {
                        assign(rec, &mut plans, "features", "no_chinese", "无官方中文", "商店语言列表不含中文".into());
                    }
                }
                if rec.controller_support == "full"
                    || cats_low.contains("full controller support")
                    || cats_low.contains("完全支持控制器")
                {
                    assign(rec, &mut plans, "features", "full_controller", "完美支持手柄", "Full Controller Support".into());
                }
                if cats_low.contains("steam workshop")
                    || cats_low.contains("steam 创意工坊")
                    || rec.tags.contains_key("Moddable")
                {
                    assign(rec, &mut plans, "features", "workshop", "支持创意工坊 / Mod", "Steam Workshop 或高可塑性 Mod".into());
                }
                if rec.vr_support == "only" {
                    assign(rec, &mut plans, "features", "vr_only", "VR 专属", "需要 VR 头显".into());
                } else if rec.vr_support == "supported"
                    || rec.tags.contains_key("VR")
                    || rec
                        .igdb_perspectives
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case("Virtual Reality"))
                {
                    assign(rec, &mut plans, "features", "vr_supported", "支持 VR", "支持 VR 模式".into());
                }
                if rec.os_list.iter().any(|o| o == "macos") {
                    assign(rec, &mut plans, "features", "macos", "原生支持 macOS", "支持 macOS 平台".into());
                }
                if rec.os_list.iter().any(|o| o == "linux") {
                    assign(rec, &mut plans, "features", "linux", "原生支持 Linux", "支持 Linux 平台".into());
                }
            }

            // 6. Reception
            if self.dim_enabled("reception") {
                let pct = rec.review_positive_pct;
                let total = rec.review_total;
                let desc = rec.review_score_desc.trim();
                let desc_low = desc.to_lowercase();
                if desc_low.contains("overwhelmingly positive")
                    || desc.contains("好评如潮")
                    || desc.contains("壓倒性好評")
                    || (pct.map(|p| p >= 95.0).unwrap_or(false) && total >= 500)
                {
                    assign(
                        rec,
                        &mut plans,
                        "reception",
                        "overwhelmingly_pos",
                        "好评如潮",
                        format!("好评率 {}% ({} 评测)", pct.unwrap_or(0.0), total),
                    );
                } else if desc_low.contains("very positive")
                    || desc.contains("特别好评")
                    || desc.contains("極度好評")
                    || (pct.map(|p| p >= 80.0).unwrap_or(false) && total >= 50)
                {
                    assign(
                        rec,
                        &mut plans,
                        "reception",
                        "very_pos",
                        "特别好评",
                        format!("好评率 {}% ({} 评测)", pct.unwrap_or(0.0), total),
                    );
                } else if desc_low == "positive"
                    || desc == "好评"
                    || desc == "好評"
                    || (pct.map(|p| p >= 80.0).unwrap_or(false) && total >= 10)
                {
                    assign(
                        rec,
                        &mut plans,
                        "reception",
                        "positive",
                        "好评",
                        format!("好评率 {}% ({} 评测)", pct.unwrap_or(0.0), total),
                    );
                } else if desc_low.contains("mostly positive")
                    || desc.contains("多半好评")
                    || desc.contains("大多好評")
                    || (pct.map(|p| p >= 70.0).unwrap_or(false) && total >= 10)
                {
                    assign(
                        rec,
                        &mut plans,
                        "reception",
                        "mostly_pos",
                        "多半好评",
                        format!("好评率 {}% ({} 评测)", pct.unwrap_or(0.0), total),
                    );
                } else if total >= 30 && pct.map(|p| p < 70.0).unwrap_or(false) {
                    assign(
                        rec,
                        &mut plans,
                        "reception",
                        "mixed_neg",
                        "褒贬不一 / 差评预警",
                        format!("好评率 {}% ({} 评测)", pct.unwrap_or(0.0), total),
                    );
                }
                if rec.metacritic_score.map(|m| m >= 85).unwrap_or(false)
                    || rec.igdb_rating.map(|r| r >= 86.0).unwrap_or(false)
                    || (pct.map(|p| p >= 95.0).unwrap_or(false) && total >= 5000)
                {
                    assign(
                        rec,
                        &mut plans,
                        "reception",
                        "masterpiece",
                        "神作殿堂 (高分必玩)",
                        format!(
                            "MC {} / IGDB {} / 好评率 {}%",
                            rec.metacritic_score
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "-".into()),
                            rec.igdb_rating
                                .map(|v| format!("{:.0}", v))
                                .unwrap_or_else(|| "-".into()),
                            pct.map(|v| format!("{:.1}", v))
                                .unwrap_or_else(|| "-".into())
                        ),
                    );
                }
            }

            // 7. Length
            if self.dim_enabled("length") {
                let med = rec.median_playtime_minutes;
                if med > 0 {
                    if med < 300 {
                        assign(rec, &mut plans, "length", "short", "精致短篇 (<5小时)", format!("玩家中位时长 {:.1} 小时", med as f64 / 60.0));
                    } else if med < 1500 {
                        assign(rec, &mut plans, "length", "medium", "标准中篇 (5~25小时)", format!("玩家中位时长 {:.1} 小时", med as f64 / 60.0));
                    } else {
                        assign(rec, &mut plans, "length", "long", "鸿篇巨制 / 耐玩黑洞 (25小时+)", format!("玩家中位时长 {:.1} 小时", med as f64 / 60.0));
                    }
                } else if rec.tags.contains_key("Short") {
                    assign(rec, &mut plans, "length", "short", "精致短篇 (<5小时)", "标签包含 Short".into());
                }
            }

            // 8. Era
            if self.dim_enabled("era") {
                if let Some(yr) = rec.release_year {
                    let (slug, label) = if yr <= 2010 {
                        ("classic_2010", "经典怀旧 (2010及以前)")
                    } else if yr <= 2019 {
                        ("golden_2011_2019", "黄金十年 (2011-2019)")
                    } else if yr <= 2023 {
                        ("recent_2020_2023", "近年佳作 (2020-2023)")
                    } else {
                        ("latest_2024", "最新发售 (2024+)")
                    };
                    assign(rec, &mut plans, "era", slug, label, format!("{} 年发行", yr));
                }
            }

            // 9. Series & Developer clustering
            if let Some(sname) = series_map.get(&rec.app_id) {
                assign(
                    rec,
                    &mut plans,
                    "series",
                    &format!("s_{}", sname.to_lowercase()),
                    sname,
                    format!("自动识别为「{}」系列作品", sname),
                );
            }
            if let Some(studios) = dev_map.get(&rec.app_id) {
                for studio in studios {
                    assign(
                        rec,
                        &mut plans,
                        "developer",
                        &format!("d_{}", studio.to_lowercase()),
                        studio,
                        format!("来自厂商 {}", studio),
                    );
                }
            }

            // 10. Custom rules
            self.apply_custom_rules(
                rec,
                &mut plans,
                is_non_game,
                &compiled_custom,
                &assign,
            );
        }

        let min_sz = self.config.min_collection_size.max(1);
        let ignored_set: HashSet<&str> = self
            .config
            .ignored_collections
            .iter()
            .map(|s| s.as_str())
            .collect();

        // Apply user-configured category ignores, merges, and renames cleanly
        let mut final_plans: BTreeMap<String, CollectionPlan> = BTreeMap::new();
        let mut name_remap: HashMap<String, Option<String>> = HashMap::new();

        for mut p in plans.into_values() {
            p.app_ids.sort_unstable();
            p.app_ids.dedup();
            if p.app_ids.len() < min_sz && p.dimension != "custom" && p.dimension != "special" {
                name_remap.insert(p.name.clone(), None);
                continue;
            }
            if ignored_set.contains(p.name.as_str()) || ignored_set.contains(p.collection_id.as_str())
            {
                name_remap.insert(p.name.clone(), None);
                continue;
            }

            let orig_name = p.name.clone();
            // Resolve merge target (if this collection was merged into another name)
            let merged_name = self
                .config
                .category_merges
                .get(&p.name)
                .or_else(|| self.config.category_merges.get(&p.collection_id))
                .cloned()
                .unwrap_or_else(|| p.name.clone());

            // Resolve rename (applied after merge)
            let display_name = self
                .config
                .category_renames
                .get(&merged_name)
                .or_else(|| self.config.category_renames.get(&p.collection_id))
                .cloned()
                .unwrap_or(merged_name);

            if ignored_set.contains(display_name.as_str()) {
                name_remap.insert(orig_name, None);
                continue;
            }

            name_remap.insert(orig_name, Some(display_name.clone()));

            // Merge app_ids if two plans map to the same display_name
            let target_id = if display_name == p.name {
                p.collection_id.clone()
            } else {
                make_collection_id(&p.dimension, &format!("merged_{}", display_name.to_lowercase()))
            };

            let entry = final_plans
                .entry(display_name.clone())
                .or_insert_with(|| CollectionPlan {
                    collection_id: target_id,
                    name: display_name.clone(),
                    dimension: p.dimension.clone(),
                    app_ids: Vec::new(),
                    description: p.description.clone(),
                });
            entry.app_ids.extend(p.app_ids);
        }

        // Sync remapped/ignored category names back onto each GameRecord for UI accuracy
        if !name_remap.is_empty() {
            for rec in games.values_mut() {
                let mut next_cats = Vec::new();
                let mut next_reasons = BTreeMap::new();
                for cname in &rec.assigned_categories {
                    match name_remap.get(cname) {
                        Some(Some(mapped)) => {
                            if !next_cats.contains(mapped) {
                                next_cats.push(mapped.clone());
                            }
                            if let Some(reason) = rec.category_reasons.get(cname) {
                                next_reasons.entry(mapped.clone()).or_insert_with(|| reason.clone());
                            }
                        }
                        Some(None) => {} // Filtered or ignored
                        None => {
                            if !next_cats.contains(cname) {
                                next_cats.push(cname.clone());
                            }
                            if let Some(reason) = rec.category_reasons.get(cname) {
                                next_reasons.insert(cname.clone(), reason.clone());
                            }
                        }
                    }
                }
                rec.assigned_categories = next_cats;
                rec.category_reasons = next_reasons;
            }
        }

        // Apply per-game `manual_add` overrides AFTER `final_plans` & `name_remap`:
        // - If the target matches an EXISTING collection (by display name, collection_id, or
        //   pre-rename/pre-merge original name), add the game directly into that existing collection
        //   without creating a duplicate custom-prefixed collection!
        // - Otherwise, create/join a custom pinned collection using the active naming style
        //   (2-pass so AppID ordering never causes double-prefixing when Game B with smaller AppID
        //   picks a formatted custom collection created by Game A with larger AppID).
        if !manual_add_u64.is_empty() {
            let cid_to_name: HashMap<String, String> = final_plans
                .values()
                .map(|p| (p.collection_id.clone(), p.name.clone()))
                .collect();
            let mut add_ids: Vec<u64> = manual_add_u64.keys().copied().collect();
            add_ids.sort_unstable();

            let resolve_custom_display = |raw: &str| -> (String, String, String) {
                let slug = format!("manual_{}", raw);
                let cid = make_collection_id("custom", &slug);
                let empty_prefix = format_category_name_ordered(
                    "custom",
                    &slug,
                    "",
                    style,
                    &dim_order,
                    use_sub_order,
                );
                let formatted = if !empty_prefix.is_empty() && raw.starts_with(&empty_prefix) {
                    raw.to_string()
                } else {
                    format_category_name_ordered(
                        "custom",
                        &slug,
                        raw,
                        style,
                        &dim_order,
                        use_sub_order,
                    )
                };
                let merged = self
                    .config
                    .category_merges
                    .get(&formatted)
                    .or_else(|| self.config.category_merges.get(&cid))
                    .cloned()
                    .unwrap_or_else(|| formatted.clone());
                let display_name = self
                    .config
                    .category_renames
                    .get(&merged)
                    .or_else(|| self.config.category_renames.get(&cid))
                    .cloned()
                    .unwrap_or(merged);
                (cid, formatted, display_name)
            };

            // Pre-collect all formatted display names produced by raw custom labels so Pass 2
            // recognizes already-formatted custom collection names regardless of AppID order.
            let mut deferred_existing: Vec<(u64, String)> = Vec::new();
            let mut formatted_custom_targets: HashSet<String> = HashSet::new();
            for &aid in &add_ids {
                if let Some(labels) = manual_add_u64.get(&aid) {
                    for raw_label in *labels {
                        let raw = raw_label.trim();
                        if raw.is_empty()
                            || final_plans.contains_key(raw)
                            || cid_to_name.contains_key(raw)
                            || name_remap.contains_key(raw)
                        {
                            continue;
                        }
                        let (_, _, disp) = resolve_custom_display(raw);
                        if disp != raw {
                            formatted_custom_targets.insert(disp);
                        }
                    }
                }
            }

            // Pass 1: Process raw custom labels first (ensuring their formatted custom collections
            // exist in `final_plans`), and defer existing-collection references to Pass 2.
            for &app_id in &add_ids {
                let Some(labels) = manual_add_u64.get(&app_id) else {
                    continue;
                };
                let Some(rec) = games.get_mut(&app_id) else {
                    continue;
                };
                let excluded = manual_exclude_u64.get(&app_id);

                for raw_label in *labels {
                    let raw = raw_label.trim();
                    if raw.is_empty() {
                        continue;
                    }
                    if final_plans.contains_key(raw)
                        || cid_to_name.contains_key(raw)
                        || name_remap.contains_key(raw)
                        || formatted_custom_targets.contains(raw)
                    {
                        deferred_existing.push((app_id, raw.to_string()));
                        continue;
                    }

                    let (cid, formatted, display_name) = resolve_custom_display(raw);
                    if ignored_set.contains(display_name.as_str())
                        || ignored_set.contains(formatted.as_str())
                        || ignored_set.contains(cid.as_str())
                    {
                        continue;
                    }
                    if let Some(ex) = excluded {
                        if ex.iter().any(|e| {
                            e == raw || e == &formatted || e == &display_name || e == &cid
                        }) {
                            continue;
                        }
                    }

                    let entry = final_plans
                        .entry(display_name.clone())
                        .or_insert_with(|| CollectionPlan {
                            collection_id: cid,
                            name: display_name.clone(),
                            dimension: "custom".to_string(),
                            app_ids: Vec::new(),
                            description: "手动指定分类".to_string(),
                        });
                    if !entry.app_ids.contains(&app_id) {
                        entry.app_ids.push(app_id);
                    }
                    if !rec.assigned_categories.contains(&display_name) {
                        rec.assigned_categories.push(display_name.clone());
                    }
                    if collect_reasons {
                        rec.category_reasons
                            .entry(display_name)
                            .or_insert_with(|| "手动指定分类".to_string());
                    }
                }
            }

            // Pass 2: Attach games directly into existing collections (auto, renamed, merged, or
            // custom collections created in Pass 1).
            for (app_id, raw) in deferred_existing {
                let Some(rec) = games.get_mut(&app_id) else {
                    continue;
                };
                let excluded = manual_exclude_u64.get(&app_id);
                let target_name = if final_plans.contains_key(&raw) {
                    Some(raw.clone())
                } else if let Some(by_cid) = cid_to_name.get(&raw) {
                    Some(by_cid.clone())
                } else if let Some(Some(remapped)) = name_remap.get(&raw) {
                    final_plans.contains_key(remapped).then(|| remapped.clone())
                } else {
                    None
                };

                if let Some(target_name) = target_name {
                    let target_cid = final_plans
                        .get(&target_name)
                        .map(|p| p.collection_id.clone())
                        .unwrap_or_default();
                    if let Some(ex) = excluded {
                        if ex.iter().any(|e| e == &raw || e == &target_name || e == &target_cid) {
                            continue;
                        }
                    }
                    if let Some(plan) = final_plans.get_mut(&target_name) {
                        if !plan.app_ids.contains(&app_id) {
                            plan.app_ids.push(app_id);
                        }
                    }
                    if !rec.assigned_categories.contains(&target_name) {
                        rec.assigned_categories.push(target_name.clone());
                    }
                    if collect_reasons {
                        rec.category_reasons
                            .entry(target_name)
                            .or_insert_with(|| "手动添加到此分类".to_string());
                    }
                }
            }
        }

        let mut result: Vec<CollectionPlan> = final_plans
            .into_values()
            .map(|mut p| {
                p.app_ids.sort_unstable();
                p.app_ids.dedup();
                p
            })
            .collect();
        // Sort using Steam's exact sidebar ordering comparator (WYSIWYG!)
        result.sort_by(|a, b| steam_collection_cmp(&a.name, &b.name));
        result
    }

    fn igdb_bonus_for_rule_low(
        &self,
        g: &HashSet<String>,
        t: &HashSet<String>,
        p: &HashSet<String>,
        rule_key: &str,
    ) -> (f64, Option<&'static str>) {
        if g.is_empty() && t.is_empty() {
            return (0.0, None);
        }

        match rule_key {
            "fps" if g.contains("shooter") && p.contains("first person") => (3.6, Some("IGDB:FPS")),
            "tps_shmup" if g.contains("shooter") && !p.contains("first person") => (3.2, Some("IGDB:Shooter")),
            "hack_slash" if g.iter().any(|x| x.contains("hack and slash") || x.contains("beat 'em up")) => {
                (3.4, Some("IGDB:Hack&Slash"))
            }
            "rpg_general" if g.iter().any(|x| x.contains("role-playing")) => (2.8, Some("IGDB:RPG")),
            "grand_strategy" if g.iter().any(|x| x.contains("turn-based strategy")) => (3.2, Some("IGDB:TBS")),
            "tactical_srpg" if g.contains("tactical") => (3.2, Some("IGDB:Tactical")),
            "rts_td" if g.iter().any(|x| x.contains("real time strategy")) || g.contains("moba") => {
                (3.3, Some("IGDB:RTS"))
            }
            "strategy_general" if g.contains("strategy") => (2.5, Some("IGDB:Strategy")),
            "survival_sandbox" if t.contains("survival") || t.contains("sandbox") => (2.9, Some("IGDB:Survival/Sandbox")),
            "card_board" if g.iter().any(|x| x.contains("card & board")) => (3.5, Some("IGDB:Card&Board")),
            "puzzle_detective" if g.contains("puzzle") || g.contains("point-and-click") || t.contains("mystery") => {
                (3.2, Some("IGDB:Puzzle"))
            }
            "platformer" if g.contains("platform") => (3.3, Some("IGDB:Platformer")),
            "visual_novel" if g.contains("visual novel") => (3.8, Some("IGDB:VisualNovel")),
            "horror" if t.contains("horror") => (3.6, Some("IGDB:Horror")),
            "stealth" if t.contains("stealth") => (3.4, Some("IGDB:Stealth")),
            "fighting" if g.contains("fighting") => (3.6, Some("IGDB:Fighting")),
            "racing_sports" if g.contains("racing") || g.contains("sport") => (3.5, Some("IGDB:Racing/Sport")),
            "rhythm_music" if g.contains("music") => (3.6, Some("IGDB:Music")),
            "party_comedy" if t.contains("party") => (3.2, Some("IGDB:Party")),
            "simulation_general" if g.contains("simulator") => (2.7, Some("IGDB:Simulator")),
            "action_adventure" if g.contains("adventure") && t.contains("action") => (2.6, Some("IGDB:Action-Adv")),
            _ => (0.0, None),
        }
    }

    /// Maps authoritative Wikidata (P136) & PCGamingWiki editorial genres onto our 25 genre rules
    /// using pre-lowercased genre slices (zero allocations per rule).
    fn wiki_bonus_for_rule_low(
        &self,
        wiki_genres_low: &[String],
        rule_key: &str,
    ) -> (f64, Option<&'static str>) {
        if wiki_genres_low.is_empty() {
            return (0.0, None);
        }
        let has = |needles: &[&str]| {
            wiki_genres_low
                .iter()
                .any(|low| needles.iter().any(|n| low.contains(n)))
        };
        match rule_key {
            "souls_like" if has(&["soulslike", "souls-like"]) => (3.0, Some("Wiki:Souls-like")),
            "metroidvania" if has(&["metroidvania"]) => (3.0, Some("Wiki:Metroidvania")),
            "roguelike" if has(&["roguelike", "roguelite"]) => (3.0, Some("Wiki:Roguelike")),
            "fps_tps" if has(&["first-person shooter", "third-person shooter", "shooter", "shoot 'em up"]) => (2.6, Some("Wiki:Shooter")),
            "action_rpg" if has(&["action role-playing", "action rpg", "hack and slash"]) => (2.6, Some("Wiki:ARPG")),
            "jrpg" if has(&["jrpg", "japanese role-playing"]) => (2.8, Some("Wiki:JRPG")),
            "crpg" if has(&["crpg", "computer role-playing", "isometric role-playing"]) => (2.8, Some("Wiki:CRPG")),
            "rpg_general" if has(&["role-playing"]) => (2.2, Some("Wiki:RPG")),
            "action_adventure" if has(&["action-adventure", "action adventure"]) => (2.5, Some("Wiki:Action-Adventure")),
            "grand_strategy" if has(&["grand strategy", "4x", "turn-based strategy", "wargame"]) => (2.8, Some("Wiki:Strategy")),
            "tactical_srpg" if has(&["tactical role-playing", "turn-based tactics", "tactical"]) => (2.8, Some("Wiki:Tactical")),
            "rts_td" if has(&["real-time strategy", "tower defense", "real-time tactics", "moba"]) => (2.8, Some("Wiki:RTS/TD")),
            "strategy_general" if has(&["strategy"]) => (2.0, Some("Wiki:Strategy")),
            "city_automation" if has(&["city-building", "city building", "construction and management", "business simulation", "factory"]) => (2.8, Some("Wiki:Management")),
            "survival_sandbox" if has(&["survival game", "sandbox"]) && !has(&["survival horror"]) => (2.6, Some("Wiki:Survival/Sandbox")),
            "card_board" if has(&["deck-building", "card game", "board game", "tabletop", "collectible card"]) => (2.8, Some("Wiki:Card/Board")),
            "puzzle_detective" if has(&["puzzle", "hidden object", "point-and-click", "graphic adventure", "detective", "mystery"]) => (2.6, Some("Wiki:Puzzle")),
            "platformer" if has(&["platform"]) => (2.7, Some("Wiki:Platformer")),
            "visual_novel" if has(&["visual novel", "interactive fiction", "interactive movie", "dating sim", "otome"]) => (3.0, Some("Wiki:Visual Novel")),
            "horror" if has(&["horror", "thriller"]) => (3.0, Some("Wiki:Horror")),
            "stealth" if has(&["stealth"]) => (2.9, Some("Wiki:Stealth")),
            "fighting" if has(&["fighting", "beat 'em up"]) => (2.8, Some("Wiki:Fighting")),
            "racing_sports" if has(&["racing", "sports", "vehicular combat", "driving"]) => (2.8, Some("Wiki:Racing/Sports")),
            "rhythm_music" if has(&["rhythm", "music video game"]) => (2.9, Some("Wiki:Rhythm")),
            "life_sim" if has(&["life simulation", "farming", "social simulation", "simulation"]) => (2.2, Some("Wiki:Simulation")),
            "casual_party" if has(&["party", "casual", "minigame"]) => (2.2, Some("Wiki:Casual")),
            "action_general" if has(&["action game"]) => (1.8, Some("Wiki:Action")),
            "adventure_general" if has(&["adventure"]) => (1.8, Some("Wiki:Adventure")),
            _ => (0.0, None),
        }
    }

    fn score_genres(&self, rec: &GameRecord) -> Vec<(&'static GenreRule, f64, String)> {
        if rec.tags.is_empty()
            && rec.genres.is_empty()
            && rec.igdb_genres.is_empty()
            && rec.igdb_themes.is_empty()
            && rec.wiki_genres.is_empty()
        {
            return Vec::new();
        }
        let tag_low: HashMap<String, f64> = rec
            .tags
            .iter()
            .map(|(k, &v)| (k.to_lowercase(), v as f64))
            .collect();
        let max_weight = tag_low
            .values()
            .copied()
            .fold(1.0_f64, |acc, v| acc.max(v));
        let store_genres_low: HashSet<String> =
            rec.genres.iter().map(|g| g.to_lowercase()).collect();

        let has_igdb = !rec.igdb_genres.is_empty() || !rec.igdb_themes.is_empty();
        let (igdb_g_low, igdb_t_low, igdb_p_low) = if has_igdb && self.config.igdb.prefer_igdb_genres {
            (
                rec.igdb_genres.iter().map(|s| s.to_lowercase()).collect::<HashSet<_>>(),
                rec.igdb_themes.iter().map(|s| s.to_lowercase()).collect::<HashSet<_>>(),
                rec.igdb_perspectives.iter().map(|s| s.to_lowercase()).collect::<HashSet<_>>(),
            )
        } else {
            (HashSet::new(), HashSet::new(), HashSet::new())
        };
        let igdb_is_horror = rec
            .igdb_themes
            .iter()
            .any(|t| t.eq_ignore_ascii_case("Horror") || t.eq_ignore_ascii_case("Thriller"));

        let has_wiki = !rec.wiki_genres.is_empty();
        let wiki_genres_low: Vec<String> = if has_wiki {
            rec.wiki_genres.iter().map(|g| g.to_lowercase()).collect()
        } else {
            Vec::new()
        };
        let wiki_is_horror = wiki_genres_low
            .iter()
            .any(|low| low.contains("horror") || low.contains("thriller"));

        let mut scored: HashMap<&'static str, (&'static GenreRule, f64, Vec<String>)> = HashMap::new();

        for compiled in compiled_genre_rules() {
            let rule = compiled.rule;
            // Anti-meme-tag guard: if IGDB or Wikidata/PCGW editorial data exists & says game is NOT Horror/Thriller,
            // ignore troll "Psychological Horror" Steam user tags!
            if rule.key == "horror"
                && ((self.config.igdb.prefer_igdb_genres && has_igdb && !igdb_is_horror)
                    || (self.config.open_wiki.prefer_wiki_genres
                        && has_wiki
                        && !wiki_is_horror
                        && !igdb_is_horror))
            {
                continue;
            }

            let mut score = 0.0;
            let mut hits: Vec<String> = Vec::new();

            if self.config.igdb.prefer_igdb_genres && has_igdb {
                let (bonus, tag_opt) =
                    self.igdb_bonus_for_rule_low(&igdb_g_low, &igdb_t_low, &igdb_p_low, rule.key);
                if bonus > 0.0 {
                    score += bonus;
                    if let Some(tag) = tag_opt {
                        hits.push(tag.to_string());
                    }
                }
            }
            if self.config.open_wiki.prefer_wiki_genres && has_wiki {
                let (bonus, tag_opt) = self.wiki_bonus_for_rule_low(&wiki_genres_low, rule.key);
                if bonus > 0.0 {
                    score += bonus;
                    if let Some(tag) = tag_opt {
                        hits.push(tag.to_string());
                    }
                }
            }

            for (pt_orig, pt_low) in rule.primary_tags.iter().zip(compiled.primary_low.iter()) {
                if let Some(&w) = tag_low.get(pt_low.as_str()) {
                    let norm = if max_weight > 0.0 {
                        0.4 + 0.6 * (w / max_weight)
                    } else {
                        1.0
                    };
                    score += 3.0 * norm;
                    hits.push((*pt_orig).to_string());
                }
            }
            for (st_orig, st_low) in rule.secondary_tags.iter().zip(compiled.secondary_low.iter()) {
                if let Some(&w) = tag_low.get(st_low.as_str()) {
                    let norm = if max_weight > 0.0 {
                        0.3 + 0.7 * (w / max_weight)
                    } else {
                        1.0
                    };
                    score += 1.0 * norm;
                    if hits.len() < 3 {
                        hits.push((*st_orig).to_string());
                    }
                }
            }
            for (sg_orig, sg_low) in rule.store_genres.iter().zip(compiled.store_genres_low.iter()) {
                if store_genres_low.contains(sg_low.as_str()) {
                    score += 1.2;
                    if !hits.iter().any(|h| h == sg_orig) && hits.len() < 3 {
                        hits.push((*sg_orig).to_string());
                    }
                }
            }

            if score >= rule.base_threshold {
                scored.insert(rule.key, (rule, score, hits));
            }
        }

        let matched_keys: Vec<&'static str> = scored.keys().copied().collect();
        for k in matched_keys {
            for &drop_key in suppressed_parents(k) {
                scored.remove(drop_key);
            }
        }

        let mut ranked: Vec<(&'static GenreRule, f64, String)> = scored
            .into_values()
            .map(|(r, s, h)| (r, s, h.into_iter().take(3).collect::<Vec<_>>().join("/")))
            .collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked
    }

    fn compute_series_clusters(
        &self,
        games: &BTreeMap<u64, GameRecord>,
        game_flags: &HashMap<u64, (bool, Option<&'static str>)>,
    ) -> HashMap<u64, String> {
        const BLACKLIST: &[&str] = &[
            "the", "super", "dark", "star", "world", "project", "age", "shadow", "lost", "dead",
            "last", "final", "cyber", "hero", "heroes", "war", "king", "kingdom", "empire",
            "dragon", "space", "mini", "tiny", "pixel", "retro", "neon", "hyper", "ultra", "mega",
            "iron", "blood", "soul", "ghost", "night", "dream", "legend", "tales", "chronicles",
            "story", "quest", "adventure", "simulator", "survival", "survivors", "fantasy",
            "warriors", "knights", "dungeon", "escape", "tales of", "legend of", "chronicles of",
            "world of", "age of", "book of", "story of", "quest of", "world war", "hidden object",
        ];

        let mut buckets: HashMap<String, Vec<u64>> = HashMap::new();
        // Pass 1 resolved series per app_id: (series_name, is_strong_source).
        // `is_strong_source == true` for user alias / IGDB / Wikidata / curated known series / AI;
        // `false` for raw un-normalized Steam franchise strings.
        let mut pass1_matches: HashMap<u64, (String, bool)> = HashMap::new();
        let mut eligible_ids: Vec<u64> = Vec::new();

        for rec in games.values() {
            let (is_nsfw, non_game_kind) = game_flags
                .get(&rec.app_id)
                .copied()
                .unwrap_or((false, None));
            if non_game_kind.is_some() {
                continue;
            }
            if is_nsfw && self.config.exclude_nsfw_from_general {
                continue;
            }
            eligible_ids.push(rec.app_id);

            let combined = format!("{} {}", rec.name, rec.localized_name);
            let combined_folded = crate::zh_conv::fold_search_text(&combined);
            let creators_low: Vec<String> = rec
                .developers
                .iter()
                .chain(rec.publishers.iter())
                .map(|s| normalize_studio_token(s))
                .filter(|s| !s.is_empty())
                .collect();
            let mut matched: Option<(String, bool)> = None;

            // 0. User-defined zero-regex Series Keyword Aliases (highest priority, T2S + case-insensitive!)
            for alias in &self.config.series_aliases {
                if alias.series_name.trim().is_empty() || alias.keywords.is_empty() {
                    continue;
                }
                if alias.keywords.iter().any(|kw| {
                    let kw_f = crate::zh_conv::fold_search_text(kw.trim());
                    !kw_f.is_empty() && combined_folded.contains(&kw_f)
                }) {
                    matched = Some((alias.series_name.trim().to_string(), true));
                    break;
                }
            }

            // 1. Authoritative structured series metadata FIRST (IGDB -> Wikidata/PCGW -> Steam Franchise)!
            //    This prevents loose title keywords from hijacking games whose official franchise
            //    is already known (e.g. `Company of Heroes: Tales of Valor` -> Company of Heroes).
            if matched.is_none() && self.config.igdb.prefer_igdb_series {
                if let Some(igdb_col) = rec
                    .igdb_collections
                    .first()
                    .or_else(|| rec.igdb_franchises.first())
                {
                    let cleaned = decode_series_label(igdb_col);
                    if !cleaned.is_empty() {
                        let dual = match_known_series_checked(&cleaned, &creators_low, true)
                            .map(|s| s.to_string());
                        matched = Some((dual.unwrap_or(cleaned), true));
                    }
                }
            }
            if matched.is_none() && self.config.open_wiki.prefer_wiki_series {
                if let Some(wiki_s) = rec.wiki_series.first() {
                    let cleaned = decode_series_label(wiki_s);
                    if !cleaned.is_empty() {
                        let dual = match_known_series_checked(&cleaned, &creators_low, true)
                            .map(|s| s.to_string());
                        matched = Some((dual.unwrap_or(cleaned), true));
                    }
                }
            }
            if matched.is_none() {
                for franchise in &rec.steam_franchises {
                    let cleaned = decode_series_label(franchise);
                    if cleaned.is_empty()
                        || is_publisher_or_generic_steam_franchise(&cleaned, rec, &creators_low)
                    {
                        continue;
                    }
                    let dual = match_known_series_checked(&cleaned, &creators_low, true)
                        .map(|s| s.to_string());
                    let is_strong = dual.is_some();
                    matched = Some((dual.unwrap_or(cleaned), is_strong));
                    break;
                }
            }

            // 2. Built-in curated franchise dictionary with studio cross-validation
            //    Evaluate English and localized titles separately so `^` / `$` anchors work accurately!
            if matched.is_none() {
                for candidate in [&rec.name, &rec.localized_name, &rec.name_schinese] {
                    let trimmed = candidate.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Some(sname) = match_known_series_checked(trimmed, &creators_low, false) {
                        matched = Some((sname.to_string(), true));
                        break;
                    }
                }
            }

            // 3. AI-detected series
            if matched.is_none() && !rec.ai_series.is_empty() {
                matched = Some((rec.ai_series.clone(), true));
            }

            if let Some(pair) = matched {
                pass1_matches.insert(rec.app_id, pair);
            }
        }

        // 3.5. Steam Parent-AppID Series Inheritance (Pass 2, BEFORE min_series_size pruning):
        //      Community mods (app_type == "mod", e.g. Portal: Revolution / Half-Life 2: VR Mod)
        //      and standalone required-base remasters/packs (e.g. Portal with RTX / Sixense)
        //      declare their base game via `parent_app_id` (common.parent / mustownapptopurchase / related_items).
        //      Inheriting the base game's series groups official remasters & mods with the franchise
        //      without loosening title keywords (so unrelated `Portal Knights` stays 100% excluded).
        let mut inherited_matches: HashMap<u64, String> = HashMap::new();
        for &aid in &eligible_ids {
            let Some(rec) = games.get(&aid) else { continue };
            let can_inherit = match pass1_matches.get(&aid) {
                None => true,
                Some((_, is_strong)) => rec.app_type == "mod" && !*is_strong,
            };
            if !can_inherit {
                continue;
            }
            let mut cur_pid = rec.parent_app_id;
            let mut cur_id = aid;
            for _hop in 0..2 {
                let Some(pid) = cur_pid else { break };
                if pid == 0
                    || pid == cur_id
                    || pid == aid
                    || pid == 1289670
                    || rec.master_sub_app_id == Some(pid)
                {
                    break;
                }
                if let Some((parent_series, _)) = pass1_matches.get(&pid) {
                    inherited_matches.insert(aid, parent_series.clone());
                    break;
                }
                cur_id = pid;
                cur_pid = games.get(&pid).and_then(|p| p.parent_app_id);
            }
        }
        for (aid, sname) in inherited_matches {
            pass1_matches.insert(aid, (sname, true));
        }

        // Populate buckets from Pass 1 + Pass 2, and fall back to Pass 3 (title-stem) for remaining games.
        for &aid in &eligible_ids {
            if let Some((sname, _)) = pass1_matches.get(&aid) {
                buckets.entry(sname.clone()).or_default().push(aid);
                continue;
            }
            let Some(rec) = games.get(&aid) else { continue };
            // 4. Automatic normalized title-stem clustering
            let raw_title = if !rec.name.is_empty() {
                &rec.name
            } else {
                &rec.localized_name
            };
            let stem = extract_title_stem(raw_title);
            let low = stem.to_lowercase();
            if stem.chars().count() >= 4 && !BLACKLIST.contains(&low.as_str()) {
                buckets
                    .entry(format!("__stem__:{}", stem))
                    .or_default()
                    .push(aid);
            }
        }

        // 5. Smart same-developer 2-word prefix consolidation!
        //    Prevents fragmenting families like "Foo Bar Birds", "Foo Bar Cats", "Foo Bar Dogs"
        //    by the same studio into separate tiny 2-game series folders -> merges into "Foo Bar"!
        let stem_keys: Vec<String> = buckets
            .keys()
            .filter(|k| k.starts_with("__stem__:"))
            .cloned()
            .collect();
        let mut prefix_groups: HashMap<(String, String), Vec<String>> = HashMap::new();
        for skey in &stem_keys {
            let stem = skey.trim_start_matches("__stem__:");
            let words: Vec<&str> = stem.split_whitespace().collect();
            if words.len() >= 3 {
                let two_word = format!("{} {}", words[0], words[1]);
                let two_low = two_word.to_lowercase();
                let first_low = words[0].to_lowercase();
                if two_word.chars().count() >= 5
                    && !BLACKLIST.contains(&two_low.as_str())
                    && !matches!(first_low.as_str(), "the" | "a" | "an" | "in" | "of" | "my" | "to")
                {
                    if let Some(aids) = buckets.get(skey) {
                        if let Some(first_rec) = aids.first().and_then(|id| games.get(id)) {
                            let studio = first_rec
                                .developers
                                .first()
                                .or_else(|| first_rec.publishers.first())
                                .map(|d| canonical_studio_key(d))
                                .unwrap_or_default();
                            if !studio.is_empty() {
                                prefix_groups
                                    .entry((studio, two_low))
                                    .or_default()
                                    .push(skey.clone());
                            }
                        }
                    }
                }
            }
        }
        for ((_studio, _two_low), keys_to_merge) in prefix_groups {
            if keys_to_merge.len() >= 2 {
                // Pick clean display casing from the first stem's first two words
                let display_prefix = keys_to_merge[0]
                    .trim_start_matches("__stem__:")
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut merged_ids = Vec::new();
                for k in keys_to_merge {
                    if let Some(ids) = buckets.remove(&k) {
                        merged_ids.extend(ids);
                    }
                }
                buckets
                    .entry(format!("__stem__:{}", display_prefix))
                    .or_default()
                    .extend(merged_ids);
            }
        }

        // 5.5. Global Traditional/Simplified Chinese & case-insensitive series bucket consolidation!
        //      Automatically merges script variants like `風色幻想` + `风色幻想`, `軒轅劍` + `轩辕剑`,
        //      or `Dungeons & Dragons` + `dungeons & dragons` across Steam/Wiki/stem sources.
        let prefer_trad =
            crate::i18n::UiLang::from_code(&self.config.language) == crate::i18n::UiLang::ZhTw;

        let bucket_creators = |ids: &[u64]| -> HashSet<String> {
            let mut set = HashSet::new();
            for aid in ids {
                if let Some(r) = games.get(aid) {
                    for d in r.developers.iter().chain(r.publishers.iter()) {
                        let norm = normalize_studio_token(d);
                        if !norm.is_empty() {
                            set.insert(norm);
                        }
                    }
                }
            }
            set
        };

        let mut folded_groups: HashMap<String, Vec<(String, bool, Vec<u64>)>> = HashMap::new();
        for (raw_key, ids) in buckets {
            let (is_stem, display) = if let Some(s) = raw_key.strip_prefix("__stem__:") {
                (true, s.to_string())
            } else {
                (false, raw_key)
            };
            let mkey = crate::zh_conv::canonical_series_merge_key(&display);
            if mkey.is_empty() {
                continue;
            }
            folded_groups
                .entry(mkey)
                .or_default()
                .push((display, is_stem, ids));
        }

        let pick_best_display = |entries: &[(String, bool, Vec<u64>)]| -> String {
            entries
                .iter()
                .min_by(|(da, sa, ia), (db, sb, ib)| {
                    let ta = crate::zh_conv::traditional_char_count(da);
                    let tb = crate::zh_conv::traditional_char_count(db);
                    let script_ord = if prefer_trad { tb.cmp(&ta) } else { ta.cmp(&tb) };
                    script_ord
                        .then_with(|| sa.cmp(sb)) // authoritative (false) before stem (true)
                        .then_with(|| ib.len().cmp(&ia.len()))
                        .then_with(|| da.cmp(db))
                })
                .map(|(d, _, _)| d.clone())
                .unwrap_or_default()
        };

        let mut merged_buckets: HashMap<String, Vec<u64>> = HashMap::new();
        for (mkey, entries) in folded_groups {
            let (auth_entries, stem_entries): (Vec<_>, Vec<_>) =
                entries.into_iter().partition(|(_, is_stem, _)| !*is_stem);

            if auth_entries.is_empty() {
                // Pure stem buckets: merge all T2S/case variants into one `__stem__:` bucket
                let best_name = pick_best_display(&stem_entries);
                let mut all_ids: Vec<u64> =
                    stem_entries.into_iter().flat_map(|(_, _, ids)| ids).collect();
                all_ids.sort_unstable();
                all_ids.dedup();
                merged_buckets.insert(format!("__stem__:{}", best_name), all_ids);
            } else if stem_entries.is_empty() {
                // Pure authoritative buckets: merge all T2S/case variants
                let best_name = pick_best_display(&auth_entries);
                let mut all_ids: Vec<u64> =
                    auth_entries.into_iter().flat_map(|(_, _, ids)| ids).collect();
                all_ids.sort_unstable();
                all_ids.dedup();
                merged_buckets.insert(best_name, all_ids);
            } else {
                // Mixed authoritative + stem buckets sharing the same folded key:
                // merge stem entries that share a creator with the authoritative bucket OR have >= 3 CJK chars.
                let mut auth_ids: Vec<u64> =
                    auth_entries.iter().flat_map(|(_, _, ids)| ids.iter().copied()).collect();
                let auth_creators = bucket_creators(&auth_ids);
                let is_distinct_cjk = crate::zh_conv::cjk_char_count(&mkey) >= 3;

                let mut merged_display_pool = auth_entries;
                let mut leftover_stems: Vec<(String, bool, Vec<u64>)> = Vec::new();
                for (disp, is_stem, ids) in stem_entries {
                    let s_creators = bucket_creators(&ids);
                    let shares_creator = !auth_creators.is_empty()
                        && auth_creators.iter().any(|c| s_creators.contains(c));
                    if shares_creator || is_distinct_cjk {
                        auth_ids.extend(ids.iter().copied());
                        merged_display_pool.push((disp, is_stem, ids));
                    } else {
                        leftover_stems.push((disp, is_stem, ids));
                    }
                }
                let best_auth = pick_best_display(&merged_display_pool);
                auth_ids.sort_unstable();
                auth_ids.dedup();
                merged_buckets.insert(best_auth, auth_ids);

                if !leftover_stems.is_empty() {
                    let best_stem = pick_best_display(&leftover_stems);
                    let mut stem_ids: Vec<u64> = leftover_stems
                        .into_iter()
                        .flat_map(|(_, _, ids)| ids)
                        .collect();
                    stem_ids.sort_unstable();
                    stem_ids.dedup();
                    merged_buckets.insert(format!("__stem__:{}", best_stem), stem_ids);
                }
            }
        }

        // 5.6. Merge monolingual buckets into matching bilingual `Chinese / English` authoritative buckets
        //      when they share a creator (e.g. `風色幻想` + `风色幻想 / Wind Fantasy`), and upgrade
        //      the bilingual side's script if the absorbed monolingual bucket matches the active UI language better.
        let mut bilingual_targets: Vec<(String, String, String, HashSet<String>)> = merged_buckets
            .iter()
            .filter(|(k, _)| !k.starts_with("__stem__:") && k.contains(" / "))
            .filter_map(|(k, ids)| {
                let (left, right) = k.split_once(" / ")?;
                let lk = crate::zh_conv::canonical_series_merge_key(left);
                let rk = crate::zh_conv::canonical_series_merge_key(right);
                Some((k.clone(), lk, rk, bucket_creators(ids)))
            })
            .collect();

        let all_keys: Vec<String> = merged_buckets.keys().cloned().collect();
        for key in all_keys {
            if key.contains(" / ") {
                continue;
            }
            let disp = key.strip_prefix("__stem__:").unwrap_or(&key).to_string();
            let mkey = crate::zh_conv::canonical_series_merge_key(&disp);
            let is_cjk3 = crate::zh_conv::cjk_char_count(&mkey) >= 3;
            let is_long = mkey.chars().count() >= 5;
            if !is_cjk3 && !is_long {
                continue;
            }
            let Some(ids) = merged_buckets.get(&key) else { continue };
            let src_creators = bucket_creators(ids);
            let target_idx = bilingual_targets.iter().position(|(tk, lk, rk, t_creators)| {
                tk != &key
                    && (mkey == *lk || mkey == *rk)
                    && (is_cjk3
                        || (!src_creators.is_empty()
                            && src_creators.iter().any(|c| t_creators.contains(c))))
            });
            if let Some(idx) = target_idx {
                let (target_key, lk, _, _) = &bilingual_targets[idx];
                let old_key = target_key.clone();
                let matched_left = mkey == *lk;
                if let Some(moved_ids) = merged_buckets.remove(&key) {
                    if let Some(mut dst_ids) = merged_buckets.remove(&old_key) {
                        dst_ids.extend(moved_ids);
                        dst_ids.sort_unstable();
                        dst_ids.dedup();

                        // Prefer active UI language's script on the matched side of `left / right`
                        let mut final_key = old_key.clone();
                        if matched_left {
                            if let Some((left, right)) = old_key.split_once(" / ") {
                                let t_old = crate::zh_conv::traditional_char_count(left);
                                let t_new = crate::zh_conv::traditional_char_count(&disp);
                                let upgrade = if prefer_trad {
                                    t_new > t_old
                                } else {
                                    t_new < t_old
                                };
                                if upgrade {
                                    final_key = format!("{} / {}", disp, right);
                                }
                            }
                        }
                        if final_key != old_key {
                            bilingual_targets[idx].0 = final_key.clone();
                        }
                        let entry = merged_buckets.entry(final_key).or_default();
                        entry.extend(dst_ids);
                        entry.sort_unstable();
                        entry.dedup();
                    }
                }
            }
        }

        let buckets = merged_buckets;

        let is_zh_cn =
            crate::i18n::UiLang::from_code(&self.config.language) == crate::i18n::UiLang::ZhCn;
        let min_size = self.config.min_series_size.max(2);
        let mut out = HashMap::new();

        for (key, app_ids) in buckets {
            if app_ids.len() < min_size {
                continue;
            }
            let raw_display = if let Some(stem_name) = key.strip_prefix("__stem__:") {
                let mut seen_creators: HashSet<String> = HashSet::new();
                let mut shared_creator = false;
                let mut games_with_creators = 0usize;
                for aid in &app_ids {
                    if let Some(r) = games.get(aid) {
                        let mut per_game: HashSet<String> = HashSet::new();
                        for d in r.developers.iter().chain(r.publishers.iter()) {
                            let ckey = canonical_studio_key(d);
                            if !ckey.is_empty() && per_game.insert(ckey.clone()) {
                                if !seen_creators.insert(ckey) {
                                    shared_creator = true;
                                }
                            }
                        }
                        if !per_game.is_empty() {
                            games_with_creators += 1;
                        }
                    }
                }
                // Reject false-positive title-stem clusters when multiple games have known
                // unrelated developers/publishers and share zero creators.
                if !shared_creator && (games_with_creators >= 2 || stem_name.chars().count() < 6) {
                    continue;
                }
                stem_name.to_string()
            } else {
                key
            };
            let display = if is_zh_cn {
                crate::zh_conv::display_for_zh_cn(&raw_display)
            } else {
                raw_display
            };

            for aid in app_ids {
                out.insert(aid, display.clone());
            }
        }
        out
    }

    fn compute_developer_clusters(
        &self,
        games: &BTreeMap<u64, GameRecord>,
        game_flags: &HashMap<u64, (bool, Option<&'static str>)>,
    ) -> HashMap<u64, Vec<String>> {
        let ui_lang = crate::i18n::UiLang::from_code(&self.config.language);
        let prefer_trad = ui_lang == crate::i18n::UiLang::ZhTw;
        let is_zh_cn = ui_lang == crate::i18n::UiLang::ZhCn;
        let mode = self.config.developer_aggregation_mode.trim().to_lowercase();
        let curated_only = mode.is_empty() || mode == "curated";
        let developers_only = mode == "developers_only";
        // Group studios by script-, case-, and punctuation-insensitive `canonical_studio_key`
        // so `ALAWAR` + `Alawar`, `大宇資訊` + `大宇资讯`, and `Io-Interactive A/S` + `IO Interactive A/S`
        // unify cleanly into one developer collection!
        let mut studio_apps: HashMap<String, HashSet<u64>> = HashMap::new();
        let mut display_votes: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for rec in games.values() {
            let (is_nsfw, non_game_kind) = game_flags
                .get(&rec.app_id)
                .copied()
                .unwrap_or((false, None));
            if non_game_kind.is_some() {
                continue;
            }
            if is_nsfw && self.config.exclude_nsfw_from_general {
                continue;
            }
            // Skip platform-tagged porting entries (e.g. `Feral Interactive (Mac)`, `Aspyr (Linux)`)
            // whenever the game already has non-porting primary studios/publishers.
            fn filter_ports(list: &[String]) -> Vec<&String> {
                let has_primary = list.iter().any(|s| !is_platform_port_studio(s));
                list.iter()
                    .filter(|s| !has_primary || !is_platform_port_studio(s))
                    .collect()
            }
            let effective_devs = filter_ports(&rec.developers);
            let effective_pubs = filter_ports(&rec.publishers);
            let pub_norms: Vec<String> = effective_pubs
                .iter()
                .map(|raw| normalize_studio(raw))
                .filter(|s| !s.is_empty())
                .collect();

            let mut seen_keys = HashSet::new();
            let mut register_studio = |raw_for_check: &str, mut norm: String| {
                if norm.is_empty() {
                    return;
                }
                if curated_only {
                    // Only keep curated AAA / boutique studios (excluding porting houses Feral & Aspyr)
                    let is_curated = match_studio_alias(raw_for_check).is_some()
                        || match_studio_alias(&norm).is_some();
                    if !is_curated
                        || norm == "Feral Interactive"
                        || norm == "Aspyr"
                    {
                        return;
                    }
                }
                if !self.config.separate_subsidiary_studios {
                    if let Some(parent) = subsidiary_parent_group(&norm)
                        .or_else(|| contextual_subsidiary_parent(&norm, &pub_norms))
                    {
                        norm = parent.to_string();
                    }
                }
                let key = canonical_studio_key(&norm);
                if key.is_empty() {
                    return;
                }
                if seen_keys.insert(key.clone()) {
                    studio_apps.entry(key.clone()).or_default().insert(rec.app_id);
                    *display_votes
                        .entry(key)
                        .or_default()
                        .entry(norm)
                        .or_insert(0) += 1;
                }
            };

            if developers_only {
                if !effective_devs.is_empty() {
                    for raw in effective_devs {
                        register_studio(raw, normalize_studio(raw));
                    }
                } else {
                    for raw in effective_pubs {
                        register_studio(raw, normalize_studio(raw));
                    }
                }
            } else {
                for raw in effective_devs {
                    register_studio(raw, normalize_studio(raw));
                }
                for (raw, norm_pub) in effective_pubs
                    .iter()
                    .map(|r| (*r, normalize_studio(r)))
                    .filter(|(_, s)| !s.is_empty())
                {
                    register_studio(raw, norm_pub);
                }
            }
        }

        let is_all_caps_ascii = |s: &str| -> bool {
            let mut has_alpha = false;
            for c in s.chars() {
                if c.is_ascii_alphabetic() {
                    has_alpha = true;
                    if c.is_ascii_lowercase() {
                        return false;
                    }
                }
            }
            has_alpha
        };

        let min_cnt = self.config.min_developer_games.max(2);
        let mut out: HashMap<u64, Vec<String>> = HashMap::new();
        for (key, aids) in studio_apps {
            if aids.len() >= min_cnt {
                let best_display = display_votes
                    .get(&key)
                    .and_then(|votes| {
                        votes
                            .iter()
                            .min_by(|(da, ca), (db, cb)| {
                                let ta = crate::zh_conv::traditional_char_count(da);
                                let tb = crate::zh_conv::traditional_char_count(db);
                                let script_ord =
                                    if prefer_trad { tb.cmp(&ta) } else { ta.cmp(&tb) };
                                script_ord
                                    .then_with(|| is_all_caps_ascii(da).cmp(&is_all_caps_ascii(db)))
                                    .then_with(|| cb.cmp(ca))
                                    .then_with(|| da.cmp(db))
                            })
                            .map(|(d, _)| d.clone())
                    })
                    .unwrap_or(key);
                let final_display = if is_zh_cn {
                    crate::zh_conv::display_for_zh_cn(&best_display)
                } else {
                    best_display
                };
                for aid in aids {
                    out.entry(aid).or_default().push(final_display.clone());
                }
            }
        }
        out
    }

    fn apply_custom_rules<F>(
        &self,
        rec: &mut GameRecord,
        plans: &mut BTreeMap<String, CollectionPlan>,
        is_non_game: bool,
        compiled_custom: &[CompiledCustomRule<'_>],
        assign: &F,
    ) where
        F: Fn(&mut GameRecord, &mut BTreeMap<String, CollectionPlan>, &str, &str, &str, String),
    {
        if !compiled_custom.is_empty() {
            for crule in compiled_custom {
                if crule.rule.exclude_non_games && is_non_game {
                    continue;
                }
                if self.match_compiled_custom_rule(rec, crule) {
                    let dim = if crule.rule.dimension.is_empty() {
                        "custom"
                    } else {
                        crule.rule.dimension.as_str()
                    };
                    assign(
                        rec,
                        plans,
                        dim,
                        &format!("rule_{}", crule.rule.id),
                        &crule.rule.name,
                        format!("命中自定义规则「{}」", crule.rule.name),
                    );
                }
            }
        }
    }

    fn match_compiled_custom_rule(&self, rec: &GameRecord, crule: &CompiledCustomRule<'_>) -> bool {
        let rule = crule.rule;
        let mut has_any = false;

        if !rule.app_ids.is_empty() {
            has_any = true;
            if rule.app_ids.contains(&rec.app_id) {
                return true;
            }
            if rule.name_regex.is_empty()
                && rule.tags_any.is_empty()
                && rule.tags_all.is_empty()
                && rule.developers_any.is_empty()
                && rule.publishers_any.is_empty()
                && rule.min_playtime_minutes.is_none()
                && rule.max_playtime_minutes.is_none()
                && !rule.installed_only
            {
                return false;
            }
        }

        if !rule.name_regex.is_empty() {
            has_any = true;
            let Some(ref re) = crule.regex else {
                return false;
            };
            let hay = format!("{} {}", rec.name, rec.localized_name);
            let hay_simp = crate::zh_conv::to_simplified(&hay);
            if !re.is_match(&hay) && !re.is_match(&hay_simp) {
                return false;
            }
        }

        if !crule.tags_any_low.is_empty() || !crule.tags_all_low.is_empty() {
            let tags_low: HashSet<String> = rec
                .tags
                .keys()
                .chain(rec.genres.iter())
                .chain(rec.categories.iter())
                .map(|s| s.to_lowercase())
                .collect();

            if !crule.tags_any_low.is_empty() {
                has_any = true;
                if !crule.tags_any_low.iter().any(|t| tags_low.contains(t.as_str())) {
                    return false;
                }
            }

            if !crule.tags_all_low.is_empty() {
                has_any = true;
                if !crule.tags_all_low.iter().all(|t| tags_low.contains(t.as_str())) {
                    return false;
                }
            }
        }

        if !crule.devs_any_low.is_empty() {
            has_any = true;
            let devs_folded = crate::zh_conv::fold_search_text(&rec.developers.join(" "));
            if !crule.devs_any_low.iter().any(|d| devs_folded.contains(d.as_str())) {
                return false;
            }
        }

        if !crule.pubs_any_low.is_empty() {
            has_any = true;
            let pubs_folded = crate::zh_conv::fold_search_text(&rec.publishers.join(" "));
            if !crule.pubs_any_low.iter().any(|p| pubs_folded.contains(p.as_str())) {
                return false;
            }
        }

        if let Some(min_pt) = rule.min_playtime_minutes {
            has_any = true;
            if rec.playtime_minutes < min_pt {
                return false;
            }
        }

        if let Some(max_pt) = rule.max_playtime_minutes {
            has_any = true;
            if rec.playtime_minutes > max_pt {
                return false;
            }
        }

        if rule.installed_only {
            has_any = true;
            if !rec.is_installed {
                return false;
            }
        }

        has_any
    }
}

/// Pair of same-dimension collections with high Jaccard overlap (merge candidate).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OverlapPair {
    pub col_a: String,
    pub col_b: String,
    pub dimension: String,
    pub count_a: usize,
    pub count_b: usize,
    pub intersection: usize,
    pub union: usize,
    pub jaccard: f64,
}

/// Small collection below the healthy size threshold (fragment candidate).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FragmentCollection {
    pub name: String,
    pub dimension: String,
    pub count: usize,
}

/// Oversized genre collection covering an unusually high fraction of the library.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OversizedCollection {
    pub name: String,
    pub dimension: String,
    pub count: usize,
    pub share_pct: f64,
}

/// Quantitative health audit of the current collection taxonomy (Jaccard overlap, bloat, fragments).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct QualityAuditReport {
    pub visible_games: usize,
    pub total_collections: usize,
    pub avg_genres_per_game: f64,
    pub bloated_games_count: usize,
    pub uncategorized_count: usize,
    pub overlap_threshold: f64,
    pub fragment_max_count: usize,
    pub overlap_pairs: Vec<OverlapPair>,
    pub fragment_collections: Vec<FragmentCollection>,
    pub oversized_collections: Vec<OversizedCollection>,
}

/// Compute a fast quantitative quality audit over the current `games` and `plans`:
/// - `dimension_filter`: `None` defaults to `"genre"` for Jaccard overlap checks; `Some("all")`
///   compares every pair sharing the same dimension; `Some(dim)` scopes strictly to `dim`.
/// - `overlap_threshold`: minimum Jaccard similarity `|A∩B|/|A∪B|` (e.g. `0.25`).
/// - `fragment_max_count`: collections with `<= fragment_max_count` games (excluding `special`/`custom`).
pub fn audit_collection_quality(
    games: &BTreeMap<u64, GameRecord>,
    plans: &[CollectionPlan],
    dimension_filter: Option<&str>,
    overlap_threshold: f64,
    fragment_max_count: usize,
) -> QualityAuditReport {
    let visible_ids: HashSet<u64> = games
        .values()
        .filter(|g| g.app_type == "game" && !g.is_hidden && !g.is_non_steam)
        .map(|g| g.app_id)
        .collect();
    let visible_count = if visible_ids.is_empty() {
        games.len()
    } else {
        visible_ids.len()
    };

    let uncategorized_count = games
        .values()
        .filter(|g| g.assigned_categories.iter().any(|c| c.contains("待分类")))
        .count();

    // Count genre assignments per visible game for bloat metrics
    let mut genre_counts_per_game: HashMap<u64, usize> = HashMap::new();
    let mut oversized_collections: Vec<OversizedCollection> = Vec::new();
    let mut fragment_collections: Vec<FragmentCollection> = Vec::new();

    for plan in plans {
        if plan.dimension == "genre" {
            let mut vis_in_plan = 0usize;
            for &aid in &plan.app_ids {
                if visible_ids.is_empty() || visible_ids.contains(&aid) {
                    *genre_counts_per_game.entry(aid).or_insert(0) += 1;
                    vis_in_plan += 1;
                }
            }
            if visible_count >= 10 && vis_in_plan >= 10 {
                let share = (vis_in_plan as f64 / visible_count as f64) * 100.0;
                if share >= 35.0 {
                    oversized_collections.push(OversizedCollection {
                        name: plan.name.clone(),
                        dimension: plan.dimension.clone(),
                        count: plan.app_ids.len(),
                        share_pct: (share * 10.0).round() / 10.0,
                    });
                }
            }
        }

        if plan.app_ids.len() <= fragment_max_count
            && plan.dimension != "special"
            && plan.dimension != "custom"
        {
            fragment_collections.push(FragmentCollection {
                name: plan.name.clone(),
                dimension: plan.dimension.clone(),
                count: plan.app_ids.len(),
            });
        }
    }

    let total_genre_assignments: usize = genre_counts_per_game.values().sum();
    let avg_genres_per_game = if visible_count > 0 {
        ((total_genre_assignments as f64 / visible_count as f64) * 100.0).round() / 100.0
    } else {
        0.0
    };
    let bloated_games_count = genre_counts_per_game
        .values()
        .filter(|&&c| c >= 4)
        .count();

    // Pairwise Jaccard similarity within same dimension using sorted Vec two-pointer intersection (O(|A|+|B|))
    let target_dim = dimension_filter
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("genre");

    let scoped: Vec<(&CollectionPlan, Vec<u64>)> = plans
        .iter()
        .filter(|p| {
            if p.app_ids.len() < 2 {
                return false;
            }
            if target_dim.eq_ignore_ascii_case("all") {
                p.dimension != "special"
            } else {
                p.dimension == target_dim
            }
        })
        .map(|p| {
            let mut ids = p.app_ids.clone();
            ids.sort_unstable();
            ids.dedup();
            (p, ids)
        })
        .collect();

    let mut overlap_pairs: Vec<OverlapPair> = Vec::new();
    for i in 0..scoped.len() {
        let (pa, a) = &scoped[i];
        for (pb, b) in &scoped[i + 1..] {
            if pa.dimension != pb.dimension {
                continue;
            }
            // Fast two-pointer intersection on sorted app_ids
            let mut ia = 0usize;
            let mut ib = 0usize;
            let mut inter = 0usize;
            while ia < a.len() && ib < b.len() {
                match a[ia].cmp(&b[ib]) {
                    std::cmp::Ordering::Less => ia += 1,
                    std::cmp::Ordering::Greater => ib += 1,
                    std::cmp::Ordering::Equal => {
                        inter += 1;
                        ia += 1;
                        ib += 1;
                    }
                }
            }
            if inter < 2 {
                continue;
            }
            let union = a.len() + b.len() - inter;
            if union == 0 {
                continue;
            }
            let jaccard = inter as f64 / union as f64;
            if jaccard >= overlap_threshold {
                overlap_pairs.push(OverlapPair {
                    col_a: pa.name.clone(),
                    col_b: pb.name.clone(),
                    dimension: pa.dimension.clone(),
                    count_a: a.len(),
                    count_b: b.len(),
                    intersection: inter,
                    union,
                    jaccard: (jaccard * 1000.0).round() / 1000.0,
                });
            }
        }
    }

    overlap_pairs.sort_by(|x, y| {
        y.jaccard
            .partial_cmp(&x.jaccard)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| y.intersection.cmp(&x.intersection))
    });
    overlap_pairs.truncate(25);

    fragment_collections.sort_by(|a, b| a.count.cmp(&b.count).then_with(|| a.name.cmp(&b.name)));
    oversized_collections.sort_by(|a, b| b.count.cmp(&a.count));

    QualityAuditReport {
        visible_games: visible_count,
        total_collections: plans.len(),
        avg_genres_per_game,
        bloated_games_count,
        uncategorized_count,
        overlap_threshold,
        fragment_max_count,
        overlap_pairs,
        fragment_collections,
        oversized_collections,
    }
}
