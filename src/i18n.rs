//! Lightweight compile-time-safe i18n module for SteamFolio.
//! Supports three built-in presets matching Steam's canonical language codes:
//! - `english` (English)
//! - `schinese` (简体中文)
//! - `tchinese` (繁體中文)

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLang {
    #[default]
    ZhCn,
    ZhTw,
    En,
}

impl UiLang {
    pub const ALL: &'static [UiLang] = &[UiLang::ZhCn, UiLang::ZhTw, UiLang::En];

    pub fn from_code(code: &str) -> Self {
        match code.trim().to_lowercase().as_str() {
            "english" | "en" | "en-us" | "en_us" => Self::En,
            "tchinese" | "zh-tw" | "zh_tw" | "zh-hk" | "zh-hant" => Self::ZhTw,
            _ => Self::ZhCn,
        }
    }

    pub fn steam_code(self) -> &'static str {
        match self {
            Self::ZhCn => "schinese",
            Self::ZhTw => "tchinese",
            Self::En => "english",
        }
    }

    pub fn country_code(self) -> &'static str {
        match self {
            Self::ZhCn => "CN",
            Self::ZhTw => "TW",
            Self::En => "US",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::ZhTw => "繁體中文",
            Self::En => "English",
        }
    }

    /// Pick the localized static string for `(简体中文, 繁體中文, English)`.
    #[inline]
    pub fn t(self, cn: &'static str, tw: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::ZhCn => cn,
            Self::ZhTw => tw,
            Self::En => en,
        }
    }
}
