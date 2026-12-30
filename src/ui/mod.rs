//! Native GPU-accelerated GPUI desktop interface for SteamFolio.

pub mod apply_view;
pub mod image_cache;
pub mod library_view;
pub mod rules_view;
pub mod scan_view;
pub mod settings_view;
pub mod theme;

use image_cache::LruImageCache;

use crate::enricher::{
    download_artwork_to_cache, probe_data_sources, ProbeState, ProgressCb,
};
use crate::i18n::UiLang;
use crate::local_reader::{
    build_local_game_image_index_for_lang, clean_path, detect_default_steam_path,
    find_local_avatar_path, is_steam_running, overlay_artwork_disk_cache, LocalGameImages,
};
use crate::models::{
    default_dimension_order, AppConfig, CollectionPlan, CustomRule, GameRecord, SeriesAliasRule,
    SteamAccount,
};
use crate::service::SteamCateService;
use crate::updater::{
    apply_downloaded_update_and_relaunch, check_for_update, download_update_asset, UpdateInfo,
    UpdateInstallProgress, CURRENT_VERSION,
};
use gpui::{HighlightStyle, Pixels, Point, StyledText};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Copy, Cut, Input, InputEvent, InputState, Paste, Redo, SelectAll, Undo,
};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, IconName, Sizable as _, TitleBar, WindowExt as _};
use gpui_kit::{
    actions, div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, App,
    ClipboardItem, Context, Entity, FocusHandle, Focusable, FontWeight, Image, ImageFormat,
    ImageSource, IntoElement, KeyBinding, Menu, MenuItem, MouseButton, ObjectFit, OsAction,
    PathPromptOptions, SharedString, Subscription, UniformListScrollHandle, Window,
};

actions!(
    steamfolio,
    [
        Quit,
        CloseWindow,
        Hide,
        HideOthers,
        Minimize,
        SwitchScan,
        SwitchLibrary,
        SwitchApply,
        SwitchRules,
        SwitchSettings,
        FocusSearch,
        OpenCommandPalette,
        OpenAbout,
        ReloadData,
        CancelAction,
    ]
);

/// Build all explicit OS keybindings (`KeyBinding::new` requires concrete modifiers like `cmd-` / `ctrl-`,
/// never `secondary-`). Tested on every OS in `tests/integration.rs`.
pub fn default_keybindings() -> Vec<KeyBinding> {
    #[cfg(target_os = "macos")]
    {
        vec![
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("cmd-alt-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("cmd-1", SwitchScan, None),
            KeyBinding::new("cmd-2", SwitchLibrary, None),
            KeyBinding::new("cmd-3", SwitchApply, None),
            KeyBinding::new("cmd-4", SwitchRules, None),
            KeyBinding::new("cmd-,", SwitchSettings, None),
            KeyBinding::new("cmd-f", FocusSearch, None),
            KeyBinding::new("cmd-k", OpenCommandPalette, None),
            KeyBinding::new("cmd-r", ReloadData, None),
            KeyBinding::new("escape", CancelAction, None),
        ]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![
            KeyBinding::new("alt-f4", CloseWindow, None),
            KeyBinding::new("ctrl-w", CloseWindow, None),
            KeyBinding::new("ctrl-1", SwitchScan, None),
            KeyBinding::new("ctrl-2", SwitchLibrary, None),
            KeyBinding::new("ctrl-3", SwitchApply, None),
            KeyBinding::new("ctrl-4", SwitchRules, None),
            KeyBinding::new("ctrl-,", SwitchSettings, None),
            KeyBinding::new("ctrl-f", FocusSearch, None),
            KeyBinding::new("ctrl-k", OpenCommandPalette, None),
            KeyBinding::new("ctrl-r", ReloadData, None),
            KeyBinding::new("escape", CancelAction, None),
        ]
    }
}

/// Update native OS menus (`SteamFolio`, `Edit`, `View`, `Window`) for the active UI language.
pub fn set_localized_menus(lang: UiLang, cx: &mut App) {
    cx.set_menus(vec![
        Menu::new("SteamFolio").items([
            MenuItem::action(
                lang.t("关于 SteamFolio", "關於 SteamFolio", "About SteamFolio"),
                OpenAbout,
            ),
            MenuItem::separator(),
            MenuItem::action(
                lang.t("偏好设置...", "偏好設定...", "Settings..."),
                SwitchSettings,
            ),
            MenuItem::separator(),
            MenuItem::action(
                lang.t("隐藏 SteamFolio", "隱藏 SteamFolio", "Hide SteamFolio"),
                Hide,
            ),
            MenuItem::action(
                lang.t("隐藏其他应用", "隱藏其他應用程式", "Hide Others"),
                HideOthers,
            ),
            MenuItem::separator(),
            MenuItem::action(
                lang.t("退出 SteamFolio", "結束 SteamFolio", "Quit SteamFolio"),
                Quit,
            ),
        ]),
        Menu::new(lang.t("编辑", "編輯", "Edit")).items([
            MenuItem::os_action(lang.t("撤销", "還原", "Undo"), Undo, OsAction::Undo),
            MenuItem::os_action(lang.t("重做", "重做", "Redo"), Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(lang.t("剪切", "剪下", "Cut"), Cut, OsAction::Cut),
            MenuItem::os_action(lang.t("复制", "複製", "Copy"), Copy, OsAction::Copy),
            MenuItem::os_action(lang.t("粘贴", "貼上", "Paste"), Paste, OsAction::Paste),
            MenuItem::os_action(
                lang.t("全选", "全選", "Select All"),
                SelectAll,
                OsAction::SelectAll,
            ),
        ]),
        Menu::new(lang.t("视图", "檢視", "View")).items([
            MenuItem::action(
                lang.t("1. 扫描库", "1. 掃描遊戲庫", "1. Scan Library"),
                SwitchScan,
            ),
            MenuItem::action(
                lang.t("2. 预览与整理", "2. 預覽與整理", "2. Preview & Organize"),
                SwitchLibrary,
            ),
            MenuItem::action(
                lang.t("3. 写入 Steam", "3. 寫入 Steam", "3. Apply to Steam"),
                SwitchApply,
            ),
            MenuItem::action(
                lang.t("分类规则", "分類規則", "Classification Rules"),
                SwitchRules,
            ),
            MenuItem::separator(),
            MenuItem::action(
                lang.t("命令面板...", "命令面板...", "Command Palette..."),
                OpenCommandPalette,
            ),
            MenuItem::action(
                lang.t("搜索游戏", "搜尋遊戲", "Search Games"),
                FocusSearch,
            ),
            MenuItem::action(
                lang.t("同步本地 / MCP 数据", "同步本機 / MCP 資料", "Reload Local / MCP Data"),
                ReloadData,
            ),
        ]),
        Menu::new(lang.t("窗口", "視窗", "Window")).items([
            MenuItem::action(lang.t("最小化", "最小化", "Minimize"), Minimize),
            MenuItem::action(lang.t("关闭窗口", "關閉視窗", "Close Window"), CloseWindow),
        ]),
    ]);
}

/// Register native OS menus (macOS top menu bar with Edit / View / Window) and global shortcuts
/// (`Cmd+Q`, `Cmd+W`, `Cmd+H`, `Cmd+M`, `Cmd+,`, `Cmd+1..4`, `Cmd+F`, `Cmd+K`, `Cmd+R`, `Esc`, plus Windows `Ctrl+*`).
pub fn install_app_menus_and_keybindings(lang: UiLang, cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());

    cx.bind_keys(default_keybindings());
    set_localized_menus(lang, cx);
}
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use theme::{
    accent_border, accent_color, accent_hover_tint, accent_tint, canvas_bg, danger_color,
    danger_hover_tint, deterministic_cover_gradient, dim_pill_tone, elevated_color, hairline,
    muted_color, ok_border, ok_color, ok_tint, pill, recessed_well, status_dot, subtle_color,
    svg_icon, text_bright, text_color, warn_color, PillTone, RADIUS_MD, RADIUS_SM,
};

const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/icon-64.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineSpanKind {
    Bold,
    Code,
}

/// Zero-dependency inline markdown parser for release notes (`**bold**` and `` `code` ``).
/// Returns stripped plain text plus UTF-8 byte ranges for `gpui::StyledText::with_highlights`.
pub fn parse_inline_markdown(input: &str) -> (String, Vec<(std::ops::Range<usize>, InlineSpanKind)>) {
    let mut plain = String::with_capacity(input.len());
    let mut spans = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            if let Some(rel_end) = input[i + 1..].find('`') {
                let inner = &input[i + 1..i + 1 + rel_end];
                if !inner.is_empty() {
                    let start = plain.len();
                    plain.push_str(inner);
                    let end = plain.len();
                    spans.push((start..end, InlineSpanKind::Code));
                    i += rel_end + 2;
                    continue;
                }
            }
        }
        if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            if let Some(rel_end) = input[i + 2..].find("**") {
                let inner = &input[i + 2..i + 2 + rel_end];
                if !inner.is_empty() {
                    let start = plain.len();
                    plain.push_str(inner);
                    let end = plain.len();
                    spans.push((start..end, InlineSpanKind::Bold));
                    i += rel_end + 4;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    (plain, spans)
}

fn render_inline_md(text: &str) -> StyledText {
    let (plain, spans) = parse_inline_markdown(text);
    let highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = spans
        .into_iter()
        .map(|(range, kind)| {
            let style = match kind {
                InlineSpanKind::Bold => HighlightStyle {
                    color: Some(text_bright()),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
                InlineSpanKind::Code => HighlightStyle {
                    color: Some(accent_color()),
                    background_color: Some(rgba(0x38bdf81c).into()),
                    ..Default::default()
                },
            };
            (range, style)
        })
        .collect();
    if highlights.is_empty() {
        StyledText::new(plain)
    } else {
        StyledText::new(plain).with_highlights(highlights)
    }
}

/// Lightweight zero-dependency Markdown renderer for structured CHANGELOG release notes
/// (handles `##` version headers, `###` section headings, nested `- ` / `* ` bullet lists,
/// `**bold**`, and `` `inline code` ``).
fn render_release_notes(notes: &str) -> gpui_kit::Div {
    let mut container = v_flex().w_full().gap(px(5.0));
    let mut first_section = true;

    for raw_line in notes.lines() {
        let indent_spaces: usize = raw_line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        // Version heading (`## [v1.0.6] - ...`) used when aggregating multi-version changelogs
        if let Some(ver_heading) = line.strip_prefix("## ") {
            let h = ver_heading.trim();
            let mut row = h_flex()
                .items_center()
                .gap(px(7.0))
                .pb(px(3.0))
                .border_b_1()
                .border_color(hairline())
                .child(div().size(px(7.0)).rounded_full().bg(accent_color()).flex_shrink_0())
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(text_bright())
                        .child(h.to_string()),
                );
            if !first_section {
                row = row.mt(px(10.0));
            }
            first_section = false;
            container = container.child(row);
            continue;
        }
        if let Some(heading) = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("# "))
        {
            let h = heading.trim();
            let dot_color = if h.contains("新增") || h.contains("功能") || h.to_lowercase().contains("add") {
                ok_color()
            } else if h.contains("修复") || h.contains("修復") || h.to_lowercase().contains("fix") {
                accent_color()
            } else {
                warn_color()
            };
            let mut row = h_flex()
                .items_center()
                .gap(px(7.0))
                .child(div().size(px(6.0)).rounded_full().bg(dot_color).flex_shrink_0())
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_bright())
                        .child(h.to_string()),
                );
            if !first_section {
                row = row.mt(px(6.0));
            }
            first_section = false;
            container = container.child(row);
            continue;
        }

        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            first_section = false;
            let nest_level = (indent_spaces / 2).min(3);
            let pad_left = 4.0 + (nest_level as f32) * 16.0;
            let bullet = if nest_level == 0 {
                div()
                    .mt(px(7.0))
                    .size(px(4.5))
                    .rounded_full()
                    .bg(subtle_color())
                    .flex_shrink_0()
            } else {
                div()
                    .mt(px(7.5))
                    .size(px(4.0))
                    .rounded_full()
                    .border_1()
                    .border_color(subtle_color())
                    .flex_shrink_0()
            };
            container = container.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.0))
                    .pl(px(pad_left))
                    .child(bullet)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .line_height(px(19.0))
                            .text_color(if nest_level == 0 {
                                text_color()
                            } else {
                                muted_color()
                            })
                            .child(render_inline_md(item.trim())),
                    ),
            );
            continue;
        }

        first_section = false;
        container = container.child(
            div()
                .w_full()
                .text_xs()
                .line_height(px(19.0))
                .text_color(text_color())
                .child(render_inline_md(line)),
        );
    }

    container
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Scan,
    Library,
    Apply,
    Rules,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulesSubTab {
    Dims,
    Custom,
    Edits,
    SortNames,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpMode {
    Stdio,
    Http,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameFilter {
    All,
    VisibleGames,
    NewlyAdded,
    Hidden,
    Installed,
    Unplayed,
    Delisted,
    Family,
    NonSteam,
    Uncategorized,
}

impl GameFilter {
    pub const ALL: &'static [GameFilter] = &[
        GameFilter::All,
        GameFilter::VisibleGames,
        GameFilter::NewlyAdded,
        GameFilter::Hidden,
        GameFilter::Installed,
        GameFilter::Unplayed,
        GameFilter::Delisted,
        GameFilter::Family,
        GameFilter::NonSteam,
        GameFilter::Uncategorized,
    ];

    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            GameFilter::All => lang.t("全部", "全部", "All"),
            GameFilter::VisibleGames => lang.t("可见游戏", "可見遊戲", "Visible"),
            GameFilter::NewlyAdded => lang.t("本次新增", "本次新增", "New"),
            GameFilter::Hidden => lang.t("已隐藏", "已隱藏", "Hidden"),
            GameFilter::Installed => lang.t("已安装", "已安裝", "Installed"),
            GameFilter::Unplayed => lang.t("未玩积灰", "未玩積灰", "Unplayed"),
            GameFilter::Delisted => lang.t("已下架", "已下架", "Delisted"),
            GameFilter::Family => lang.t("家庭共享", "家庭共享", "Family"),
            GameFilter::NonSteam => lang.t("非Steam", "非Steam", "Non-Steam"),
            GameFilter::Uncategorized => lang.t("待分类", "待分類", "Uncategorized"),
        }
    }

    pub fn id_slug(self) -> &'static str {
        match self {
            GameFilter::All => "all",
            GameFilter::VisibleGames => "visible",
            GameFilter::NewlyAdded => "newly-added",
            GameFilter::Hidden => "hidden",
            GameFilter::Installed => "installed",
            GameFilter::Unplayed => "unplayed",
            GameFilter::Delisted => "delisted",
            GameFilter::Family => "family",
            GameFilter::NonSteam => "nonsteam",
            GameFilter::Uncategorized => "uncat",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameSortField {
    Playtime,
    LastPlayed,
    Review,
    Name,
    AppId,
}

impl GameSortField {
    pub const ALL: &'static [GameSortField] = &[
        GameSortField::Playtime,
        GameSortField::LastPlayed,
        GameSortField::Review,
        GameSortField::Name,
        GameSortField::AppId,
    ];

    pub fn label(self, lang: UiLang) -> &'static str {
        match self {
            GameSortField::Playtime => lang.t("游戏时长", "遊戲時長", "Playtime"),
            GameSortField::LastPlayed => lang.t("最近游玩", "最近遊玩", "Recent"),
            GameSortField::Review => lang.t("好评率", "好評率", "Rating"),
            GameSortField::Name => lang.t("游戏名", "遊戲名", "Name"),
            GameSortField::AppId => "AppID",
        }
    }

    pub fn id_slug(self) -> &'static str {
        match self {
            GameSortField::Playtime => "playtime",
            GameSortField::LastPlayed => "recent",
            GameSortField::Review => "review",
            GameSortField::Name => "name",
            GameSortField::AppId => "appid",
        }
    }

    pub fn default_asc(self) -> bool {
        matches!(self, GameSortField::Name | GameSortField::AppId)
    }
}

#[derive(Debug, Clone)]
pub struct SearchHaystack {
    pub primary: Box<str>,
    pub secondary: Box<str>,
    pub tags: Box<str>,
    pub sort_name: Box<str>,
}

impl SearchHaystack {
    pub fn match_tier(&self, q: &str) -> Option<u8> {
        if self.primary.contains(q) {
            Some(0)
        } else if self.secondary.contains(q) {
            Some(1)
        } else if self.tags.contains(q) {
            Some(2)
        } else {
            None
        }
    }
}

pub fn format_last_played_date(ts: i64) -> Option<String> {
    if ts <= 0 {
        return None;
    }
    let dt = chrono::DateTime::from_timestamp(ts, 0)?.with_timezone(&chrono::Local);
    Some(dt.format("%Y-%m-%d").to_string())
}

pub const NAMING_STYLE_KEYS: &[&str] = &[
    "pinned_hybrid",
    "emoji_sorted",
    "numbered",
    "bottom_quiet",
    "bracket",
];

pub fn naming_style_label(key: &str, lang: UiLang) -> &'static str {
    match key {
        "pinned_hybrid" => lang.t("智能分层", "智慧分層", "Smart Tiers"),
        "emoji_sorted" | "emoji" => lang.t("纯净 Emoji", "純淨 Emoji", "Pure Emoji"),
        "numbered" => lang.t("序号严格分组", "序號嚴格分組", "Numbered"),
        "bottom_quiet" => lang.t("自动分类沉底", "自動分類沉底", "Sink Auto"),
        "bracket" => lang.t("简洁括号", "簡潔括號", "Brackets"),
        _ => lang.t("智能分层", "智慧分層", "Smart Tiers"),
    }
}

pub fn dim_meta_i18n(key: &str, lang: UiLang) -> (&'static str, &'static str) {
    match key {
        "play_status" => (
            lang.t("游玩状态", "遊玩狀態", "Play Status"),
            lang.t(
                "从未游玩 / 浅尝 / 正在玩 / 沉迷 / 全成就",
                "從未遊玩 / 淺嘗 / 正在玩 / 沉迷 / 全成就",
                "Unplayed / Tried / Playing / Deep / 100% Achievements",
            ),
        ),
        "genre" => (
            lang.t("精细游戏题材", "精細遊戲題材", "Fine-Grained Genres"),
            lang.t(
                "25+ 细分玩法（肉鸽 / 魂类 / 银河恶魔城 / JRPG 等）",
                "25+ 細分玩法（肉鴿 / 魂類 / 銀河惡魔城 / JRPG 等）",
                "25+ genres (Roguelike, Souls-like, Metroidvania, JRPG, etc.)",
            ),
        ),
        "multiplayer" => (
            lang.t("联机与多人", "連線與多人", "Multiplayer & Co-op"),
            lang.t(
                "纯粹单人 / 同屏分屏 / 在线合作 / PvP / MMO",
                "純粹單人 / 同螢幕分割 / 線上合作 / PvP / MMO",
                "Single-player / Local Co-op / Online Co-op / PvP / MMO",
            ),
        ),
        "features" => (
            lang.t("设备与特性", "裝置與特性", "Features & Platforms"),
            lang.t(
                "Steam Deck / 官方中文 / 手柄 / 创意工坊 / VR / macOS",
                "Steam Deck / 官方中文 / 手把 / 創意工坊 / VR / macOS",
                "Steam Deck / Chinese / Controller / Workshop / VR / macOS",
            ),
        ),
        "reception" => (
            lang.t("口碑评价", "口碑評價", "Reception & Reviews"),
            lang.t(
                "好评如潮 / 特别好评 / 神作殿堂 / 差评预警",
                "壓倒性好評 / 極度好評 / 神作殿堂 / 負評預警",
                "Overwhelmingly Positive / Very Positive / Masterpiece / Mixed",
            ),
        ),
        "length" => (
            lang.t("体量时长", "體量時長", "Game Length"),
            lang.t(
                "短篇 / 中篇 / 耐玩黑洞（依赖中位时长）",
                "短篇 / 中篇 / 耐玩黑洞（依賴中位時長）",
                "Short / Medium / Marathon (uses SteamSpy median time)",
            ),
        ),
        "era" => (
            lang.t("发行年代", "發行年代", "Release Era"),
            lang.t(
                "经典怀旧 / 黄金十年 / 近年佳作 / 2024+ 新作",
                "經典懷舊 / 黃金十年 / 近年佳作 / 2024+ 新作",
                "Classics / Golden Decade / Recent / 2024+ Releases",
            ),
        ),
        "series" => (
            lang.t("系列与 IP 聚合", "系列與 IP 聚合", "Series & Franchises"),
            lang.t(
                "自动合并同一系列多部作品（大库建议调高最少部数）",
                "自動合併同一系列多部作品（大庫建議調高最少部數）",
                "Auto-group multi-entry franchises (raise threshold for large libraries)",
            ),
        ),
        "developer" => (
            lang.t("厂商自动聚合", "廠商自動聚合", "Developers & Studios"),
            lang.t(
                "按开发商/发行商聚合（大库建议调高最少作品数）",
                "依開發商/發行商聚合（大庫建議調高最少作品數）",
                "Group by studio/publisher (raise threshold for large libraries)",
            ),
        ),
        "special" => (
            lang.t("特殊与边缘隔离", "特殊與邊緣隔離", "Special & Isolation"),
            lang.t(
                "已下架 / 家庭共享 / 非Steam / 软件工具 / R18 隔离",
                "已下架 / 家庭共享 / 非Steam / 軟體工具 / R18 隔離",
                "Delisted / Family Share / Non-Steam / Tools / R18 Isolation",
            ),
        ),
        "custom" => (
            lang.t("自定义规则", "自訂規則", "Custom Rules"),
            lang.t(
                "您手动添加的规则与单游戏置顶分类",
                "您手動新增的規則與單一遊戲置頂分類",
                "User-defined rules and manually pinned game categories",
            ),
        ),
        _ => (lang.t("其他", "其他", "Other"), ""),
    }
}

pub fn preset_patch(key: &str) -> Option<(&'static str, Value)> {
    match key {
        "clean_large" => Some((
            "精简清爽（大库推荐）",
            json!({
                "max_genres_per_game": 2,
                "min_series_size": 4,
                "min_developer_games": 8,
                "min_collection_size": 2,
                "exclude_nsfw_from_general": true,
                "exclude_tools_from_genres": true,
                "dimensions": {
                    "play_status": true, "genre": true, "multiplayer": true,
                    "features": true, "reception": false, "length": false,
                    "era": false, "series": true, "developer": false,
                    "special": true, "custom": true
                }
            }),
        )),
        "balanced" => Some((
            "均衡全能",
            json!({
                "max_genres_per_game": 3,
                "min_series_size": 3,
                "min_developer_games": 5,
                "min_collection_size": 1,
                "exclude_nsfw_from_general": true,
                "exclude_tools_from_genres": true,
                "dimensions": {
                    "play_status": true, "genre": true, "multiplayer": true,
                    "features": true, "reception": true, "length": false,
                    "era": false, "series": true, "developer": true,
                    "special": true, "custom": true
                }
            }),
        )),
        "minimal" => Some((
            "极简题材与状态",
            json!({
                "max_genres_per_game": 2,
                "min_series_size": 3,
                "min_developer_games": 5,
                "min_collection_size": 1,
                "exclude_nsfw_from_general": true,
                "exclude_tools_from_genres": true,
                "dimensions": {
                    "play_status": true, "genre": true, "multiplayer": false,
                    "features": false, "reception": false, "length": false,
                    "era": false, "series": false, "developer": false,
                    "special": true, "custom": true
                }
            }),
        )),
        "full" => Some((
            "极客全维度",
            json!({
                "max_genres_per_game": 3,
                "min_series_size": 2,
                "min_developer_games": 4,
                "min_collection_size": 1,
                "exclude_nsfw_from_general": true,
                "exclude_tools_from_genres": true,
                "dimensions": {
                    "play_status": true, "genre": true, "multiplayer": true,
                    "features": true, "reception": true, "length": true,
                    "era": true, "series": true, "developer": true,
                    "special": true, "custom": true
                }
            }),
        )),
        _ => None,
    }
}

#[derive(Debug, Clone, Default)]
pub struct TaskProgress {
    pub running: bool,
    pub stage: String,
    pub current: usize,
    pub total: usize,
    pub message: String,
    pub finished_msg: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GameContextMenuState {
    pub app_id: u64,
    pub position: Point<Pixels>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollectionPickMode {
    Add,
    Move { source_collection: Option<String> },
}

#[derive(Debug, Clone, Default)]
pub struct LibraryStats {
    pub total: usize,
    pub visible_games: usize,
    pub family_shared: usize,
    pub hidden: usize,
    pub soundtracks: usize,
    pub software_tools: usize,
    pub collections_count: usize,
    pub installed: usize,
    pub delisted: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DiffRow {
    pub action: String,
    pub name: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct DiffSummaryData {
    pub steam_running: bool,
    pub create: u64,
    pub update: u64,
    pub delete: u64,
    pub preserve_manual: u64,
    pub items: Vec<DiffRow>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SortNameDiffSummaryData {
    pub create: usize,
    pub update: usize,
    pub delete: usize,
    pub unchanged: usize,
    pub preserve_manual: usize,
    pub whitelisted: usize,
    pub items: Vec<crate::models::SortNameDiffItem>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BackupItem {
    pub backup_id: String,
    pub action: String,
    pub created_at: String,
}

pub struct SteamFolioApp {
    pub service: Arc<SteamCateService>,
    pub runtime: Arc<tokio::runtime::Runtime>,
    pub app_icon: ImageSource,
    pub focus_handle: FocusHandle,

    // Navigation
    pub active_tab: ActiveTab,
    pub rules_sub_tab: RulesSubTab,
    pub mcp_mode: McpMode,

    // Environment & Config snapshot
    pub steam_running: bool,
    pub active_steam_path: String,
    pub exe_path: String,
    pub cache_summary: String,
    pub accounts: Vec<SteamAccount>,
    pub avatar_paths: HashMap<String, Option<PathBuf>>,
    pub config: AppConfig,

    // Library snapshot & pre-filtered virtual list caches (for 120 FPS rendering!)
    pub snapshot_loading: bool,
    pub stats: LibraryStats,
    pub diagnostics_text: String,
    pub all_collections: Vec<CollectionPlan>,
    pub filtered_collections: Vec<CollectionPlan>,
    pub all_games: Vec<GameRecord>,
    pub newly_added_ids: HashSet<u64>,
    pub search_haystacks: Vec<SearchHaystack>,
    pub collection_game_indices: HashMap<String, Vec<usize>>,
    pub filtered_game_indices: Vec<usize>,
    pub game_image_cache: HashMap<u64, LocalGameImages>,
    pub cover_cache: Entity<LruImageCache>,
    pub image_index_loaded: bool,
    pub artwork_inflight: Arc<Mutex<HashSet<(u64, bool, String)>>>,
    pub artwork_sem: Arc<tokio::sync::Semaphore>,

    // Live metadata source connectivity probe status (Steam / Wikidata / PCGamingWiki / IGDB)
    pub probe_states: HashMap<&'static str, ProbeState>,
    pub probing_sources: bool,

    // Docked Game Inspector Drawer (rendered strictly below TitleBar so it NEVER intrudes or blocks App controls!)
    pub inspected_app_id: Option<u64>,
    pub inspector_add_input: Entity<InputState>,
    pub inspector_existing_search_input: Entity<InputState>,
    pub inspector_selected_existing: HashSet<String>,
    pub inspector_sort_override_input: Entity<InputState>,

    // Sort Name unification (`cloud-storage-namespace-3.json`) view state
    pub sort_diff: SortNameDiffSummaryData,
    pub sort_diff_scroll: UniformListScrollHandle,
    pub sort_diff_search_input: Entity<InputState>,
    pub sort_series_input: Entity<InputState>,

    // Right-click Game Context Menu + Searchable Add/Move Collection Picker state
    pub game_context_menu: Option<GameContextMenuState>,
    pub picker_selected_collections: HashSet<String>,
    pub clear_cache_also_reset_edits: bool,

    // Library view state
    pub selected_collection: Option<String>,
    pub game_filter: GameFilter,
    pub game_sort_field: GameSortField,
    pub game_sort_asc: bool,
    pub merge_mode: bool,
    pub merge_selected: HashSet<String>,
    pub col_scroll: UniformListScrollHandle,
    pub game_scroll: UniformListScrollHandle,
    pub diff_scroll: UniformListScrollHandle,

    // Apply view state
    pub force_write: bool,
    pub replace_manual: bool,
    pub sync_to_cloud: bool,
    pub diff: DiffSummaryData,
    pub backups: Vec<BackupItem>,

    // Rules auto-save feedback
    pub rules_status_text: String,

    // Background task tracking
    pub task_progress: Arc<Mutex<TaskProgress>>,
    pub cancel_flag: Arc<AtomicBool>,

    // Auto-update state (Direct GitHub -> gh-proxy.com -> fastly.jsdelivr.net)
    pub available_update: Option<UpdateInfo>,
    pub update_checking: bool,
    pub update_check_done: bool,
    pub update_install: Arc<Mutex<UpdateInstallProgress>>,

    // Community knowledge catalog hot-update state
    pub catalog_checking: bool,
    pub catalog_status_msg: String,

    // Persistent GPUI InputState entities
    pub col_search_input: Entity<InputState>,
    pub game_search_input: Entity<InputState>,
    pub steam_path_input: Entity<InputState>,
    pub api_key_input: Entity<InputState>,
    pub proxy_url_input: Entity<InputState>,
    pub mcp_port_input: Entity<InputState>,
    pub igdb_client_id_input: Entity<InputState>,
    pub igdb_client_secret_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SteamFolioApp {
    pub fn new(
        service: Arc<SteamCateService>,
        runtime: Arc<tokio::runtime::Runtime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = service.get_config();
        let app_icon = ImageSource::from(Arc::new(Image::from_bytes(
            ImageFormat::Png,
            APP_ICON_PNG.to_vec(),
        )));

        let init_lang = UiLang::from_code(&cfg.language);
        let col_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "筛选分类...",
                "篩選分類...",
                "Filter collections...",
            ))
        });
        let game_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "搜索游戏名 / 中文名 / AppID / 开发商 / 标签...",
                "搜尋遊戲名 / 中文名 / AppID / 開發商 / 標籤...",
                "Search title / AppID / developer / tag...",
            ))
        });
        let steam_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_lang.t(
                    "留空即自动使用已检测路径，或手动输入 Steam 安装目录覆盖",
                    "留空即自動使用已偵測路徑，或手動輸入 Steam 安裝目錄覆蓋",
                    "Leave empty to auto-detect, or enter a custom Steam folder",
                ))
                .default_value(cfg.steam_path.clone())
        });
        let api_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_lang.t(
                    "留空时合并本地 + 公开列表",
                    "留空時合併本機 + 公開清單",
                    "Leave empty to merge local + public list",
                ))
                .masked(true)
                .default_value(cfg.steam_api_key.clone())
        });
        let proxy_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_lang.t(
                    "自动系统代理，或 http://127.0.0.1:7890",
                    "自動系統代理，或 http://127.0.0.1:7890",
                    "Auto system proxy, or http://127.0.0.1:7890",
                ))
                .default_value(cfg.proxy_url.clone())
        });
        let mcp_port_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("27918")
                .default_value(cfg.mcp.http_port.to_string())
        });
        let igdb_client_id_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_lang.t(
                    "输入 Twitch Client ID",
                    "輸入 Twitch Client ID",
                    "Enter Twitch Client ID",
                ))
                .default_value(cfg.igdb.client_id.clone())
        });
        let igdb_client_secret_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(init_lang.t(
                    "输入 Client Secret",
                    "輸入 Client Secret",
                    "Enter Client Secret",
                ))
                .masked(true)
                .default_value(cfg.igdb.client_secret.clone())
        });
        let inspector_add_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "输入自定义分类名，如：年度最爱",
                "輸入自訂分類名稱，如：年度最愛",
                "Enter custom category name, e.g. Favorites",
            ))
        });
        let inspector_existing_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "搜索现有分类（点击可多选，点右侧 + 可直接加入）...",
                "搜尋現有分類（點擊可多選，點右側 + 可直接加入）...",
                "Filter existing collections (click to multi-select, + to add now)...",
            ))
        });
        let inspector_sort_override_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "输入该游戏的自定义排序名...",
                "輸入該遊戲的自訂排序名稱...",
                "Enter custom sort name...",
            ))
        });
        let sort_diff_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "搜索游戏名、AppID 或目标排序名...",
                "搜尋遊戲名稱、AppID 或目標排序名稱...",
                "Filter by game name, AppID, or target sort name...",
            ))
        });
        let sort_series_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(init_lang.t(
                "输入系列关键词（支持中英文）...",
                "輸入系列關鍵字（支援中英文）...",
                "Enter series keyword...",
            ))
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe(
            &sort_diff_search_input,
            |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.sort_diff_scroll
                        .scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(
            &inspector_existing_search_input,
            |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe(&col_search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.rebuild_filtered_collections(cx);
                this.reset_col_scroll();
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&game_search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.rebuild_filtered_games(cx);
                this.reset_game_scroll();
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&mcp_port_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));

        subs.push(cx.observe_window_activation(window, |this, _window, cx| {
            this.check_steam_running_async(cx);
        }));

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let cover_cache = LruImageCache::new(160, cx);

        let mut app = Self {
            service,
            runtime,
            app_icon,
            focus_handle,
            active_tab: ActiveTab::Scan,
            rules_sub_tab: RulesSubTab::Dims,
            mcp_mode: McpMode::Stdio,
            steam_running: false,
            active_steam_path: String::new(),
            exe_path: String::new(),
            cache_summary: init_lang.t("本地缓存: 空", "本機快取: 空", "Local cache: empty").into(),
            accounts: Vec::new(),
            avatar_paths: HashMap::new(),
            config: cfg,
            snapshot_loading: true,
            stats: LibraryStats::default(),
            diagnostics_text: init_lang
                .t(
                    "正在后台加载上次扫描缓存...",
                    "正在背景載入上次掃描快取...",
                    "Loading previous scan cache in background...",
                )
                .into(),
            all_collections: Vec::new(),
            filtered_collections: Vec::new(),
            all_games: Vec::new(),
            newly_added_ids: HashSet::new(),
            search_haystacks: Vec::new(),
            collection_game_indices: HashMap::new(),
            filtered_game_indices: Vec::new(),
            game_image_cache: HashMap::new(),
            cover_cache,
            image_index_loaded: false,
            artwork_inflight: Arc::new(Mutex::new(HashSet::new())),
            artwork_sem: Arc::new(tokio::sync::Semaphore::new(6)),
            probe_states: HashMap::new(),
            probing_sources: false,
            inspected_app_id: None,
            inspector_add_input,
            inspector_existing_search_input,
            inspector_selected_existing: HashSet::new(),
            inspector_sort_override_input,
            sort_diff: SortNameDiffSummaryData::default(),
            sort_diff_scroll: UniformListScrollHandle::new(),
            sort_diff_search_input,
            sort_series_input,
            game_context_menu: None,
            picker_selected_collections: HashSet::new(),
            clear_cache_also_reset_edits: false,
            selected_collection: None,
            game_filter: GameFilter::All,
            game_sort_field: GameSortField::Playtime,
            game_sort_asc: false,
            merge_mode: false,
            merge_selected: HashSet::new(),
            col_scroll: UniformListScrollHandle::new(),
            game_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            force_write: false,
            replace_manual: false,
            sync_to_cloud: false,
            diff: DiffSummaryData::default(),
            backups: Vec::new(),
            rules_status_text: init_lang
                .t(
                    "所有修改自动保存并即时生效",
                    "所有修改自動儲存並即時生效",
                    "All changes auto-save immediately",
                )
                .into(),
            task_progress: Arc::new(Mutex::new(TaskProgress::default())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            available_update: None,
            update_checking: false,
            update_check_done: false,
            update_install: Arc::new(Mutex::new(UpdateInstallProgress::default())),
            catalog_checking: false,
            catalog_status_msg: String::new(),
            col_search_input,
            game_search_input,
            steam_path_input,
            api_key_input,
            proxy_url_input,
            mcp_port_input,
            igdb_client_id_input,
            igdb_client_secret_input,
            _subscriptions: subs,
        };

        // Non-blocking startup: paint frame 1 immediately (< 40ms) while restoring last snapshot,
        // detecting Steam environment, and indexing local covers concurrently on background threads!
        app.spawn_initial_hydration(window, cx);
        app.spawn_steam_status_watcher(window, cx);
        app.spawn_mcp_sync_watcher(window, cx);
        app.spawn_auto_update_check(false, window, cx);
        app.spawn_catalog_update_check(false, window, cx);
        app
    }

    /// Silent startup or manual check for community knowledge catalog hot-updates
    /// (`oXnMe/steamfolio-catalog`: GitHub Raw -> jsDelivr -> gh-proxy).
    pub fn spawn_catalog_update_check(
        &mut self,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.catalog_checking {
            return;
        }
        self.catalog_checking = true;
        cx.notify();

        let data_dir = self.service.data_dir.clone();
        let proxy_url = self.config.proxy_url.clone();
        let rt = Arc::clone(&self.runtime);
        let lang = self.ui_lang();
        cx.spawn_in(window, async move |this, cx| {
            if !manual {
                cx.background_executor()
                    .timer(Duration::from_millis(1800))
                    .await;
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            rt.spawn(async move {
                let res = crate::catalog::check_and_update_catalog(&data_dir, &proxy_url).await;
                let _ = tx.send(res);
            });
            let result = rx.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.catalog_checking = false;
                match result {
                    Ok(Ok(outcome)) => {
                        app.catalog_status_msg = outcome.message.clone();
                        if outcome.updated {
                            app.apply_config_patch(json!({}), None, window, cx);
                            window.push_notification(
                                Notification::success(outcome.message),
                                cx,
                            );
                        } else if manual {
                            window.push_notification(
                                Notification::info(outcome.message),
                                cx,
                            );
                        }
                    }
                    Ok(Err(e)) => {
                        if manual {
                            app.catalog_status_msg = format!(
                                "{}: {}",
                                lang.t("检查失败", "檢查失敗", "Check failed"),
                                e
                            );
                            window.push_notification(
                                Notification::warning(app.catalog_status_msg.clone()),
                                cx,
                            );
                        }
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Automatic background update check on launch (or manual check from About dialog):
    /// 1) Direct GitHub API -> 2) gh-proxy.com -> 3) fastly.jsdelivr.net
    pub fn spawn_auto_update_check(
        &mut self,
        manual: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        cx.notify();

        let proxy_url = self.config.proxy_url.clone();
        let rt = Arc::clone(&self.runtime);
        let lang = self.ui_lang();
        cx.spawn_in(window, async move |this, cx| {
            // Defer silent startup check slightly so frame-1 hydration gets 100% priority
            if !manual {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            rt.spawn(async move {
                let res = check_for_update(CURRENT_VERSION, &proxy_url).await;
                let _ = tx.send(res);
            });
            let result = rx.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.update_checking = false;
                app.update_check_done = true;
                match result {
                    Ok(Ok(Some(info))) => {
                        app.available_update = Some(info.clone());
                        if manual {
                            app.open_update_dialog(window, cx);
                        }
                    }
                    Ok(Ok(None)) => {
                        app.available_update = None;
                        if manual {
                            window.push_notification(
                                Notification::success(lang.t(
                                    "当前已是最新版本",
                                    "目前已是最新版本",
                                    "SteamFolio is up to date",
                                )),
                                cx,
                            );
                        }
                    }
                    Ok(Err(e)) => {
                        if manual {
                            window.push_notification(
                                Notification::warning(format!(
                                    "{}: {}",
                                    lang.t("检查更新失败", "檢查更新失敗", "Update check failed"),
                                    e
                                )),
                                cx,
                            );
                        }
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Update confirmation dialog displaying version diff, mirror source, release notes, and
    /// one-click automatic download + in-place self-replacement.
    pub fn open_update_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.available_update.clone() else {
            return;
        };
        let lang = self.ui_lang();
        let entity = cx.entity().clone();
        let notes = if info.notes.trim().is_empty() {
            lang.t(
                "包含最新功能改进与问题修复。",
                "包含最新功能改進與問題修復。",
                "Includes the latest improvements and bug fixes.",
            )
            .to_string()
        } else {
            info.notes.clone()
        };
        let release_url = info.release_url.clone();
        let info_install = info.clone();
        let installing = self.update_install.lock().unwrap().active;

        window.open_dialog(cx, move |dialog, _, _| {
            let e_dl = entity.clone();
            let info_dl = info_install.clone();
            let rel_url = release_url.clone();
            dialog
                .title(lang.t("发现新版本", "發現新版本", "Update Available"))
                .w(px(560.0))
                .child(
                    v_flex()
                        .gap(px(12.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(pill(format!("v{}", CURRENT_VERSION), PillTone::Muted))
                                        .child(div().text_xs().text_color(muted_color()).child("→"))
                                        .child(pill(info.tag.clone(), PillTone::Ok)),
                                )
                                .child(pill(
                                    format!(
                                        "{}: {}",
                                        lang.t("线路", "線路", "Source"),
                                        info.source.label()
                                    ),
                                    PillTone::Accent,
                                )),
                        )
                        .child(
                            recessed_well()
                                .p(px(12.0))
                                .max_h(px(280.0))
                                .overflow_y_scrollbar()
                                .child(render_release_notes(&notes)),
                        )
                        .child(div().text_xs().text_color(muted_color()).child(lang.t(
                            "点击下方按钮将自动下载新版本并原地替换当前应用，完成后自动重启。",
                            "點擊下方按鈕將自動下載新版本並原地替換目前應用程式，完成後自動重啟。",
                            "Downloading will automatically replace the current app in place and relaunch.",
                        ))),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            Button::new("upd-open-rel")
                                .ghost()
                                .small()
                                .icon(IconName::ExternalLink)
                                .label(lang.t("查看 Release", "檢視 Release", "Release Page"))
                                .on_click(move |_, _, _| {
                                    let _ = open::that(&rel_url);
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .child(
                                    Button::new("upd-cancel")
                                        .secondary()
                                        .small()
                                        .label(lang.t("稍后", "稍後", "Later"))
                                        .on_click(|_, window, cx| {
                                            window.close_dialog(cx);
                                        }),
                                )
                                .child(
                                    Button::new("upd-install-now")
                                        .primary()
                                        .small()
                                        .disabled(installing)
                                        .icon(gpui_kit::assets::IconName::HardDriveUpload)
                                        .label(lang.t(
                                            "立即下载并更新",
                                            "立即下載並更新",
                                            "Download & Update",
                                        ))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            e_dl.update(cx, |app, cx| {
                                                app.start_self_update(info_dl.clone(), window, cx);
                                            });
                                        }),
                                ),
                        ),
                )
        });
    }

    /// Download the new release binary (Direct / gh-proxy.com auto-fallback), verify it,
    /// stage atomic in-place self-replacement, and quit cleanly so the new version relaunches.
    pub fn start_self_update(
        &mut self,
        info: UpdateInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let mut st = self.update_install.lock().unwrap();
            if st.active {
                return;
            }
            *st = UpdateInstallProgress {
                active: true,
                downloaded: 0,
                total: 0,
                stage: format!("正在连接下载 {}...", info.tag),
                error: None,
                ready_to_quit: false,
            };
        }

        let prog = Arc::clone(&self.update_install);
        let data_dir = self.service.data_dir.clone();
        let proxy_url = self.config.proxy_url.clone();
        let rt = Arc::clone(&self.runtime);
        let tag_label = info.tag.clone();

        rt.spawn(async move {
            let prog_cb = Arc::clone(&prog);
            let tag_c = tag_label.clone();
            let dl_res = download_update_asset(&info, &data_dir, &proxy_url, move |dl, tot, src| {
                let mut p = prog_cb.lock().unwrap();
                p.downloaded = dl;
                p.total = tot;
                if tot > 0 {
                    p.stage = format!(
                        "正在通过 {} 下载 {}（{:.1} / {:.1} MB）...",
                        src,
                        tag_c,
                        dl as f64 / 1_048_576.0,
                        tot as f64 / 1_048_576.0
                    );
                } else if dl > 0 {
                    p.stage = format!(
                        "正在通过 {} 下载 {}（{:.1} MB）...",
                        src,
                        tag_c,
                        dl as f64 / 1_048_576.0
                    );
                } else {
                    p.stage = format!("正在连接 {} 下载 {}...", src, tag_c);
                }
            })
            .await;

            match dl_res {
                Ok(staged_path) => {
                    {
                        let mut p = prog.lock().unwrap();
                        p.stage = format!("下载完成，正在准备替换并重启至 {}...", tag_label);
                    }
                    let dd = data_dir.clone();
                    let apply_res = tokio::task::spawn_blocking(move || {
                        apply_downloaded_update_and_relaunch(&staged_path, &dd)
                    })
                    .await
                    .unwrap_or_else(|e| Err(anyhow::anyhow!("{}", e)));

                    let mut p = prog.lock().unwrap();
                    match apply_res {
                        Ok(()) => {
                            p.ready_to_quit = true;
                            p.stage = format!("正在重启到 {}...", tag_label);
                        }
                        Err(e) => {
                            p.active = false;
                            p.error = Some(e.to_string());
                        }
                    }
                }
                Err(e) => {
                    let mut p = prog.lock().unwrap();
                    p.active = false;
                    p.error = Some(e.to_string());
                }
            }
        });

        let prog_poll = Arc::clone(&self.update_install);
        let lang = self.ui_lang();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let snap = prog_poll.lock().unwrap().clone();
                if snap.ready_to_quit {
                    let _ = this.update_in(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::success(lang.t(
                                "新版本已就绪，正在替换并自动重启...",
                                "新版本已就緒，正在替換並自動重啟...",
                                "Update ready — replacing and relaunching...",
                            )),
                            cx,
                        );
                        cx.notify();
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    let _ = cx.update(|_, cx| cx.quit());
                    break;
                }
                let done_err = !snap.active;
                let _ = this.update_in(cx, |_, window, cx| {
                    if let Some(ref err) = snap.error {
                        window.push_notification(
                            Notification::error(format!(
                                "{}: {}",
                                lang.t("自动更新失败", "自動更新失敗", "Auto-update failed"),
                                err
                            )),
                            cx,
                        );
                    }
                    cx.notify();
                });
                if done_err {
                    break;
                }
            }
        })
        .detach();

        cx.notify();
    }

    /// Push-driven zero-polling live sync for HTTP MCP mutations:
    /// Whenever an Agent invokes a mutating MCP tool over Streamable HTTP, `SteamCateService`
    /// broadcasts the tool name; rapid back-to-back calls are coalesced (~120ms) and immediately
    /// reflected in the GUI (library, sidebar, open Game Inspector, rules, diff, and backups).
    fn spawn_mcp_sync_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut rx = self.service.subscribe_mcp_changes();
        cx.spawn_in(window, async move |this, cx| {
            let bg = cx.background_executor().clone();
            loop {
                let first_tool = match rx.recv().await {
                    Ok(tool) => tool,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        "mcp_batch".to_string()
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                // Coalesce rapid Agent bursts into one smooth UI refresh
                bg.timer(Duration::from_millis(120)).await;
                let mut last_tool = first_tool;
                let mut burst_count: usize = 1;
                loop {
                    match rx.try_recv() {
                        Ok(t) => {
                            last_tool = t;
                            burst_count += 1;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(n)) => {
                            burst_count += n as usize;
                        }
                        Err(_) => break,
                    }
                }
                let alive = this
                    .update_in(cx, |app, window, cx| {
                        app.apply_live_mcp_sync(&last_tool, burst_count, window, cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// Apply live state changes mutated in-memory by HTTP MCP tools to the GPUI view.
    fn apply_live_mcp_sync(
        &mut self,
        last_tool: &str,
        burst_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config = self.service.get_config();
        self.sync_inputs_from_config(window, cx);
        self.refresh_env();
        self.refresh_library(cx);
        self.refresh_diff();
        self.refresh_backups();
        if !self.image_index_loaded && !self.all_games.is_empty() {
            self.spawn_refresh_image_index(window, cx);
        }

        let lang = self.ui_lang();
        let col_cnt = self.all_collections.len();
        let msg = if burst_count > 1 {
            match lang {
                UiLang::ZhCn => format!("已自动同步 {} 次 MCP 变更（{} 个分类）", burst_count, col_cnt),
                UiLang::ZhTw => format!("已自動同步 {} 次 MCP 變更（{} 個分類）", burst_count, col_cnt),
                UiLang::En => format!("Auto-synced {} MCP updates ({} collections)", burst_count, col_cnt),
            }
        } else {
            let tool_label = match last_tool {
                "scan_library" => lang.t("扫描游戏库", "掃描遊戲庫", "scan_library"),
                "batch_enrich_games" => lang.t("批量标注游戏", "批次標註遊戲", "batch_enrich_games"),
                "manage_collections" => lang.t("整理分类", "整理分類", "manage_collections"),
                "update_categorization_config" => lang.t("更新分类规则", "更新分類規則", "update_categorization_config"),
                "apply_to_steam" => lang.t("写入 Steam", "寫入 Steam", "apply_to_steam"),
                _ => last_tool,
            };
            match lang {
                UiLang::ZhCn => format!("已自动同步 MCP 变更：{}（{} 个分类）", tool_label, col_cnt),
                UiLang::ZhTw => format!("已自動同步 MCP 變更：{}（{} 個分類）", tool_label, col_cnt),
                UiLang::En => format!("Auto-synced MCP change: {} ({} collections)", tool_label, col_cnt),
            }
        };
        window.push_notification(Notification::info(msg), cx);
        cx.notify();
    }

    /// Ultra-lightweight event-driven + active-window-only Steam running watcher:
    /// - Instant check when window regains focus (via `observe_window_activation` above)
    /// - Gentle 3s background check ONLY while window is active (zero subprocesses, ~0.2ms -> 0.006% CPU,
    ///   and 0% CPU when window is inactive/minimized; only repaints when status actually changes!)
    fn spawn_steam_status_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let bg = cx.background_executor().clone();
            loop {
                bg.timer(Duration::from_secs(3)).await;
                let should_check = cx
                    .update(|window, _| window.is_window_active())
                    .unwrap_or(false);
                if !should_check {
                    continue;
                }
                let running = bg.spawn(async move { is_steam_running() }).await;
                let alive = this
                    .update(cx, |app, cx| {
                        if app.steam_running != running {
                            app.steam_running = running;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// One-shot off-thread Steam running check (triggered instantaneously when window regains focus).
    pub fn check_steam_running_async(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let running = cx
                .background_executor()
                .spawn(async move { is_steam_running() })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.steam_running != running {
                    app.steam_running = running;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Open native OS folder picker (macOS NSOpenPanel / Windows IFileOpenDialog) for Steam path.
    pub fn browse_steam_path(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        let prompt_rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                lang.t(
                    "选择 Steam 安装目录",
                    "選擇 Steam 安裝目錄",
                    "Select Steam Installation Folder",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt_rx.await {
                if let Some(chosen) = paths.into_iter().next() {
                    let cleaned = clean_path(&chosen).to_string_lossy().to_string();
                    let _ = this.update_in(cx, |app, window, cx| {
                        app.steam_path_input
                            .update(cx, |st, cx| st.set_value(cleaned.clone(), window, cx));
                        app.apply_config_patch(
                            json!({ "steam_path": cleaned }),
                            Some(lang.t(
                                "已选择 Steam 安装目录并更新环境",
                                "已選擇 Steam 安裝目錄並更新環境",
                                "Steam folder selected and environment refreshed",
                            )),
                            window,
                            cx,
                        );
                        app.refresh_env();
                        app.spawn_refresh_image_index(window, cx);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Clear all SQLite metadata caches + downloaded cover artwork cache, optionally also
    /// resetting all manual edits/overrides, and optionally launching a fresh full scan immediately.
    pub fn clear_caches_and_optionally_rescan(
        &mut self,
        rescan: bool,
        clear_manual_edits: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.ui_lang();
        if clear_manual_edits {
            self.inspector_selected_existing.clear();
            self.picker_selected_collections.clear();
            if let Err(e) = self.service.update_config_patch(&json!({
                "category_merges": {},
                "category_renames": {},
                "ignored_collections": [],
                "manual_add": {},
                "manual_exclude": {},
            })) {
                window.push_notification(Notification::error(e.to_string()), cx);
                return;
            }
            self.refresh_library(cx);
        }

        match self.service.clear_all_caches() {
            Ok(res) => {
                let rows = res
                    .get("deleted_metadata_rows")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if let Ok(mut guard) = self.artwork_inflight.lock() {
                    guard.clear();
                }
                self.refresh_env();
                self.spawn_refresh_image_index(window, cx);
                let title = if clear_manual_edits {
                    lang.t(
                        "已清空缓存与全部手动微调记录",
                        "已清空快取與全部手動微調紀錄",
                        "Cleared caches and all manual edits",
                    )
                } else {
                    lang.t(
                        "已清空元数据与封面缓存",
                        "已清空所有中繼資料與封面快取",
                        "Cleared metadata & artwork caches",
                    )
                };
                window.push_notification(
                    Notification::success(format!(
                        "{} ({} {})",
                        title,
                        rows,
                        lang.t("条记录", "筆紀錄", "entries"),
                    )),
                    cx,
                );
                if rescan {
                    self.start_bg_task("scan_full", window, cx);
                }
                cx.notify();
            }
            Err(e) => {
                window.push_notification(Notification::error(e.to_string()), cx);
            }
        }
    }

    /// Quantitative Collection Quality Audit dialog ("分类体检"):
    /// Shows KPI health metrics, high-Jaccard overlap pairs (with 1-click Merge), oversized genres,
    /// and small fragment collections (with 1-click jump).
    pub fn open_quality_audit_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        let report = self.service.audit_collection_quality(Some("genre"), 0.25, 3);
        let entity = cx.entity().clone();

        let kpi_box = |label: &'static str, value: String, tone: PillTone| {
            let val_color = match tone {
                PillTone::Ok => ok_color(),
                PillTone::Warn => warn_color(),
                PillTone::Accent => accent_color(),
                _ => text_bright(),
            };
            recessed_well()
                .flex_1()
                .p(px(10.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(div().text_xs().text_color(muted_color()).child(label))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .text_color(val_color)
                        .child(value),
                )
        };

        let avg_tone = if report.avg_genres_per_game <= 2.2 {
            PillTone::Ok
        } else {
            PillTone::Warn
        };
        let ov_tone = if report.overlap_pairs.is_empty() {
            PillTone::Ok
        } else {
            PillTone::Warn
        };
        let frag_tone = if report.fragment_collections.len() <= 5 {
            PillTone::Ok
        } else {
            PillTone::Warn
        };
        let uncat_tone = if report.uncategorized_count == 0 {
            PillTone::Ok
        } else {
            PillTone::Warn
        };

        let avg_str = format!("{:.2}", report.avg_genres_per_game);
        let ov_cnt = report.overlap_pairs.len().to_string();
        let frag_cnt = report.fragment_collections.len().to_string();
        let uncat_cnt = report.uncategorized_count.to_string();
        let overlaps = report.overlap_pairs.clone();
        let oversized = report.oversized_collections.clone();
        let fragments = report.fragment_collections.clone();
        let bloated = report.bloated_games_count;
        let is_healthy = overlaps.is_empty() && fragments.is_empty() && oversized.is_empty();

        window.open_dialog(cx, move |dialog, _, _| {
            let kpi_row = h_flex()
                .w_full()
                .gap(px(8.0))
                .child(kpi_box(
                    lang.t("平均题材数", "平均題材數", "Avg Genres/Game"),
                    avg_str.clone(),
                    avg_tone,
                ))
                .child(kpi_box(
                    lang.t("高重叠分类对", "高重疊分類對", "Overlap Pairs"),
                    ov_cnt.clone(),
                    ov_tone,
                ))
                .child(kpi_box(
                    lang.t("碎片分类 (≤3)", "碎片分類 (≤3)", "Fragments (≤3)"),
                    frag_cnt.clone(),
                    frag_tone,
                ))
                .child(kpi_box(
                    lang.t("待分类游戏", "待分類遊戲", "Uncategorized"),
                    uncat_cnt.clone(),
                    uncat_tone,
                ));

            let mut body = v_flex()
                .gap(px(12.0))
                .max_h(px(460.0))
                .overflow_y_scrollbar()
                .child(kpi_row);

            if bloated > 0 {
                body = body.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(RADIUS_SM)
                        .bg(rgba(0xf59e0b16))
                        .border_1()
                        .border_color(rgba(0xf59e0b44))
                        .child(svg_icon(IconName::TriangleAlert, 13.0, warn_color()))
                        .child(div().text_xs().text_color(text_color()).child(format!(
                            "{} {} {}",
                            lang.t("发现", "發現", "Found"),
                            bloated,
                            lang.t(
                                "款游戏被同时分入 ≥4 个题材分类，建议在「分类规则」中调低单游戏最大题材数。",
                                "款遊戲被同時分入 ≥4 個題材分類，建議在「分類規則」中調低單遊戲最大題材數。",
                                "games assigned to ≥4 genre collections. Consider lowering max genres per game in Rules.",
                            )
                        ))),
                );
            }

            if is_healthy {
                body = body.child(
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .p(px(14.0))
                        .rounded(RADIUS_MD)
                        .bg(ok_tint())
                        .border_1()
                        .border_color(ok_border())
                        .child(svg_icon(IconName::CircleCheck, 16.0, ok_color()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(text_bright())
                                .child(lang.t(
                                    "分类结构非常健康！未发现高重叠题材或碎片分类。",
                                    "分類結構非常健康！未發現高重疊題材或碎片分類。",
                                    "Your collection taxonomy looks healthy! No high-overlap pairs or fragments detected.",
                                )),
                        ),
                );
            }

            if !overlaps.is_empty() {
                let mut ov_list = v_flex().gap(px(6.0));
                for (idx, pair) in overlaps.iter().take(12).enumerate() {
                    let e_merge = entity.clone();
                    let col_a = pair.col_a.clone();
                    let col_b = pair.col_b.clone();
                    let pct = (pair.jaccard * 100.0).round() as u32;
                    ov_list = ov_list.child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(RADIUS_SM)
                            .bg(rgba(0x060a11cc))
                            .border_1()
                            .border_color(hairline())
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_bright())
                                            .truncate()
                                            .child(format!("{}  ↔  {}", pair.col_a, pair.col_b)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(format!(
                                                "Jaccard {}% · {} {} ({} / {})",
                                                pct,
                                                lang.t("共同游戏", "共同遊戲", "shared"),
                                                pair.intersection,
                                                pair.count_a,
                                                pair.count_b
                                            )),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("audit-merge-{}", idx)))
                                    .secondary()
                                    .xsmall()
                                    .icon(gpui_kit::assets::IconName::Merge)
                                    .label(lang.t("合并", "合併", "Merge"))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        e_merge.update(cx, |app, cx| {
                                            let mut merges = app.config.category_merges.clone();
                                            merges.insert(col_b.clone(), col_a.clone());
                                            app.apply_config_patch(
                                                json!({ "category_merges": merges }),
                                                Some(&format!("已将「{}」合并到「{}」", col_b, col_a)),
                                                window,
                                                cx,
                                            );
                                            app.open_quality_audit_dialog(window, cx);
                                        });
                                    }),
                            ),
                    );
                }
                body = body.child(
                    v_flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_bright())
                                .child(format!(
                                    "{} (Jaccard ≥ 25%)",
                                    lang.t("高重叠题材对（建议合并）", "高重疊題材對（建議合併）", "High-Overlap Genre Pairs")
                                )),
                        )
                        .child(ov_list),
                );
            }

            if !oversized.is_empty() {
                let mut os_list = h_flex().flex_wrap().gap(px(6.0));
                for item in oversized.iter().take(8) {
                    os_list = os_list.child(pill(
                        format!("{} ({} · {:.0}%)", item.name, item.count, item.share_pct),
                        PillTone::Warn,
                    ));
                }
                body = body.child(
                    v_flex()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_bright())
                                .child(lang.t(
                                    "宽泛大类提醒（占比 ≥ 35%）",
                                    "寬泛大類提醒（佔比 ≥ 35%）",
                                    "Broad Genre Alert (≥ 35% of library)",
                                )),
                        )
                        .child(os_list),
                );
            }

            if !fragments.is_empty() {
                let mut frag_wrap = h_flex().flex_wrap().gap(px(6.0));
                for (idx, frag) in fragments.iter().take(20).enumerate() {
                    let e_jump = entity.clone();
                    let fname = frag.name.clone();
                    frag_wrap = frag_wrap.child(
                        div()
                            .id(SharedString::from(format!("audit-frag-{}", idx)))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(RADIUS_SM)
                            .cursor_pointer()
                            .bg(rgba(0x060a11cc))
                            .border_1()
                            .border_color(hairline())
                            .hover(|s| s.border_color(accent_border()).bg(accent_tint()))
                            .text_xs()
                            .text_color(text_color())
                            .child(format!("{} ({})", frag.name, frag.count))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                e_jump.update(cx, |app, cx| {
                                    app.selected_collection = Some(fname.clone());
                                    app.game_filter = GameFilter::All;
                                    app.rebuild_filtered_games(cx);
                                    app.reset_game_scroll();
                                    cx.notify();
                                });
                            }),
                    );
                }
                body = body.child(
                    v_flex()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_bright())
                                .child(format!(
                                    "{} ({})",
                                    lang.t(
                                        "碎片分类（≤3 款 · 点击跳转定位）",
                                        "碎片分類（≤3 款 · 點擊跳轉定位）",
                                        "Fragment Collections (≤3 games · Click to inspect)"
                                    ),
                                    fragments.len()
                                )),
                        )
                        .child(frag_wrap),
                );
            }

            dialog
                .title(lang.t("分类质量体检", "分類品質體檢", "Collection Quality Audit"))
                .w(px(620.0))
                .child(body)
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .child(
                            Button::new("audit-close")
                                .primary()
                                .small()
                                .label(lang.t("完成", "完成", "Done"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    pub fn open_clear_cache_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_cache_also_reset_edits = false;
        let lang = self.ui_lang();
        let entity = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let e_toggle = entity.clone();
            let e_only = entity.clone();
            let e_rescan = entity.clone();
            let app_ref = entity.read(cx);
            let also_reset = app_ref.clear_cache_also_reset_edits;
            let col_edits = app_ref.config.category_merges.len()
                + app_ref.config.category_renames.len()
                + app_ref.config.ignored_collections.len();
            let game_edits: usize = app_ref.config.manual_add.values().map(|v| v.len()).sum::<usize>()
                + app_ref.config.manual_exclude.values().map(|v| v.len()).sum::<usize>();
            let total_edits = col_edits + game_edits;

            let toggle_hint = if total_edits > 0 {
                match lang {
                    UiLang::ZhCn => format!(
                        "当前共 {} 条微调（分类级 {} · 单游戏 {}），默认关闭以防误删",
                        total_edits, col_edits, game_edits
                    ),
                    UiLang::ZhTw => format!(
                        "目前共 {} 條微調（分類級 {} · 單遊戲 {}），預設關閉以防誤刪",
                        total_edits, col_edits, game_edits
                    ),
                    UiLang::En => format!(
                        "{} manual edit(s) currently saved ({} collection · {} per-game); off by default",
                        total_edits, col_edits, game_edits
                    ),
                }
            } else {
                lang.t(
                    "当前暂无手动微调记录（合并 / 改名 / 屏蔽 / 单游戏添加排除）",
                    "目前暫無手動微調紀錄（合併 / 改名 / 隱藏 / 單遊戲新增排除）",
                    "No manual edits currently saved",
                )
                .to_string()
            };

            dialog
                .title(lang.t(
                    "清理缓存并重新获取",
                    "清理快取並重新取得",
                    "Clear Cache & Re-Fetch",
                ))
                .w(px(500.0))
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(div().text_sm().text_color(text_color()).child(lang.t(
                            "将清空本地商店元数据、Wiki / IGDB / 评测缓存以及已下载的封面图缓存，以便完全重新拉取最新数据。",
                            "將清空本機商店中繼資料、Wiki / IGDB / 評論快取以及已下載的封面圖快取，以便完全重新拉取最新資料。",
                            "Clears local Store, Wiki, IGDB, Reviews metadata caches and downloaded cover artwork so everything can be fetched fresh.",
                        )))
                        .child(div().text_xs().text_color(muted_color()).child(lang.t(
                            "您的配置文件、自定义分类规则以及 Steam 历史备份将 100% 保留。",
                            "您的設定檔、自訂分類規則以及 Steam 歷史備份將 100% 保留。",
                            "Your settings, custom rules, and Steam backups are 100% preserved.",
                        )))
                        .child(
                            recessed_well()
                                .p(px(10.0))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if also_reset {
                                                    warn_color()
                                                } else {
                                                    text_bright()
                                                })
                                                .child(lang.t(
                                                    "同时清空全部手动微调记录",
                                                    "同時清空全部手動微調紀錄",
                                                    "Also reset all manual edits & overrides",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(muted_color())
                                                .child(toggle_hint),
                                        ),
                                )
                                .child(
                                    Switch::new("dlg-cc-reset-edits")
                                        .small()
                                        .checked(also_reset)
                                        .disabled(total_edits == 0)
                                        .on_click(move |checked, _, cx| {
                                            let next = *checked;
                                            e_toggle.update(cx, |this, cx| {
                                                this.clear_cache_also_reset_edits = next;
                                                cx.notify();
                                            });
                                        }),
                                ),
                        ),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            Button::new("dlg-cc-cancel")
                                .ghost()
                                .small()
                                .label(lang.t("取消", "取消", "Cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dlg-cc-only")
                                .secondary()
                                .small()
                                .icon(IconName::Delete)
                                .label(lang.t("仅清理缓存", "僅清理快取", "Clear Only"))
                                .on_click(move |_, window, cx| {
                                    e_only.update(cx, |this, cx| {
                                        let reset = this.clear_cache_also_reset_edits;
                                        this.clear_caches_and_optionally_rescan(false, reset, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dlg-cc-rescan")
                                .primary()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label(lang.t("清理并重新扫描", "清理並重新掃描", "Clear & Re-Scan"))
                                .on_click(move |_, window, cx| {
                                    e_rescan.update(cx, |this, cx| {
                                        let reset = this.clear_cache_also_reset_edits;
                                        this.clear_caches_and_optionally_rescan(true, reset, window, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }

    /// Hydrate Steam environment, last SQLite library snapshot, and local cover art index off-thread
    /// right after window creation so cold start never stalls frame 1!
    fn spawn_initial_hydration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let svc = Arc::clone(&self.service);
        cx.spawn_in(window, async move |this, cx| {
            let _loaded = cx
                .background_executor()
                .spawn(async move { svc.restore_last_snapshot() })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.snapshot_loading = false;
                app.refresh_env();
                app.refresh_library(cx);
                app.spawn_refresh_image_index(window, cx);
                app.spawn_probe_sources(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ui_lang(&self) -> UiLang {
        UiLang::from_code(&self.config.language)
    }

    /// Update all persistent InputState placeholders to match the active UI language.
    pub fn update_localized_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        self.col_search_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t("筛选分类...", "篩選分類...", "Filter collections..."),
                window,
                cx,
            );
        });
        self.game_search_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "搜索游戏名 / 中文名 / AppID / 开发商 / 标签...",
                    "搜尋遊戲名 / 中文名 / AppID / 開發商 / 標籤...",
                    "Search title / AppID / developer / tag...",
                ),
                window,
                cx,
            );
        });
        self.steam_path_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "留空即自动使用已检测路径，或手动输入 Steam 安装目录覆盖",
                    "留空即自動使用已偵測路徑，或手動輸入 Steam 安裝目錄覆蓋",
                    "Leave empty to auto-detect, or enter a custom Steam folder",
                ),
                window,
                cx,
            );
        });
        self.api_key_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "留空时合并本地 + 公开列表",
                    "留空時合併本機 + 公開清單",
                    "Leave empty to merge local + public list",
                ),
                window,
                cx,
            );
        });
        self.proxy_url_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "自动系统代理，或 http://127.0.0.1:7890",
                    "自動系統代理，或 http://127.0.0.1:7890",
                    "Auto system proxy, or http://127.0.0.1:7890",
                ),
                window,
                cx,
            );
        });
        self.igdb_client_id_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t("输入 Twitch Client ID", "輸入 Twitch Client ID", "Enter Twitch Client ID"),
                window,
                cx,
            );
        });
        self.igdb_client_secret_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t("输入 Client Secret", "輸入 Client Secret", "Enter Client Secret"),
                window,
                cx,
            );
        });
        self.inspector_add_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "输入自定义分类名，如：年度最爱",
                    "輸入自訂分類名稱，如：年度最愛",
                    "Enter custom category name, e.g. Favorites",
                ),
                window,
                cx,
            );
        });
        self.inspector_existing_search_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "搜索现有分类（点击可多选，点右侧 + 可直接加入）...",
                    "搜尋現有分類（點擊可多選，點右側 + 可直接加入）...",
                    "Filter existing collections (click to multi-select, + to add now)...",
                ),
                window,
                cx,
            );
        });
        self.inspector_sort_override_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "输入该游戏的自定义排序名...",
                    "輸入該遊戲的自訂排序名稱...",
                    "Enter custom sort name...",
                ),
                window,
                cx,
            );
        });
        self.sort_diff_search_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "搜索游戏名、AppID 或目标排序名...",
                    "搜尋遊戲名稱、AppID 或目標排序名稱...",
                    "Filter by game name, AppID, or target sort name...",
                ),
                window,
                cx,
            );
        });
        self.sort_series_input.update(cx, |st, cx| {
            st.set_placeholder(
                lang.t(
                    "输入系列关键词（支持中英文）...",
                    "輸入系列關鍵字（支援中英文）...",
                    "Enter series keyword...",
                ),
                window,
                cx,
            );
        });
    }

    /// Switch UI & Steam artwork language live (updates config, OS menus, placeholders, diagnostics, diff & artwork index).
    pub fn set_language(&mut self, lang: UiLang, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui_lang() == lang && self.config.language == lang.steam_code() {
            return;
        }
        self.apply_config_patch(
            json!({ "language": lang.steam_code() }),
            Some(lang.t(
                "已切换为简体中文（封面与界面已即时刷新）",
                "已切換為繁體中文（封面與介面已即時重新整理）",
                "Switched to English (UI & localized artwork refreshed)",
            )),
            window,
            cx,
        );
        set_localized_menus(lang, cx);
        self.update_localized_placeholders(window, cx);
        self.refresh_env();
        self.refresh_diff();
        self.image_index_loaded = false;
        self.spawn_refresh_image_index(window, cx);
        cx.notify();
    }

    /// Build the local two-slot localized cover thumbnail index (`small_capsule` + `header_image`)
    /// on a background thread (single-pass `read_dir`) and overlay SteamFolio's per-language
    /// downloaded artwork disk cache so the UI thread NEVER blocks!
    pub fn spawn_refresh_image_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sp_opt = detect_default_steam_path(&self.config.steam_path);
        let lang_code = self.ui_lang().steam_code().to_string();
        let data_dir = self.service.data_dir.clone();
        let target = self.config.steam_id64.trim();
        let ud_dir = if !target.is_empty() {
            self.accounts
                .iter()
                .find(|a| a.steam_id64 == target)
                .or_else(|| self.accounts.first())
        } else {
            self.accounts.first()
        }
        .and_then(|a| {
            if !a.userdata_path.is_empty() {
                Some(PathBuf::from(&a.userdata_path))
            } else {
                sp_opt
                    .as_ref()
                    .map(|sp| sp.join("userdata").join(a.account_id.to_string()))
            }
        });

        cx.spawn_in(window, async move |this, cx| {
            let index = cx
                .background_executor()
                .spawn(async move {
                    let mut idx = if let Some(sp) = sp_opt {
                        build_local_game_image_index_for_lang(&sp, ud_dir.as_deref(), &lang_code)
                    } else {
                        HashMap::new()
                    };
                    overlay_artwork_disk_cache(&mut idx, &data_dir, &lang_code);
                    idx
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.game_image_cache = index;
                app.image_index_loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Concurrently probe live connectivity & latency of the 4 real external metadata sources
    /// (Steam, Wikidata, PCGamingWiki, IGDB) off-thread.
    pub fn spawn_probe_sources(&mut self, cx: &mut Context<Self>) {
        if self.probing_sources {
            return;
        }
        self.probing_sources = true;
        for id in ["steam", "wikidata", "pcgamingwiki", "vndb", "igdb"] {
            self.probe_states.insert(id, ProbeState::Checking);
        }
        let cfg = self.config.clone();
        let rt = Arc::clone(&self.runtime);
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { rt.block_on(probe_data_sources(&cfg)) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.probing_sources = false;
                for r in results {
                    app.probe_states.insert(r.id, r.state);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Lazily download missing exact-slot / exact-language `small_capsule` or `header_image`
    /// artwork using already-extracted fields (ZERO re-entrant `entity.read(cx)` calls!).
    pub fn spawn_fetch_artwork_from_parts(
        entity: Entity<Self>,
        lang_code: String,
        proxy_url: String,
        data_dir: PathBuf,
        rt: Arc<tokio::runtime::Runtime>,
        inflight: Arc<Mutex<HashSet<(u64, bool, String)>>>,
        sem: Arc<tokio::sync::Semaphore>,
        items: Vec<(u64, Option<String>)>,
        is_header: bool,
        cx: &mut App,
    ) {
        if items.is_empty() {
            return;
        }
        let mut queued: Vec<(u64, Option<String>)> = Vec::new();
        {
            let mut guard = inflight.lock().unwrap();
            for (aid, url) in items {
                if guard.insert((aid, is_header, lang_code.clone())) {
                    queued.push((aid, url));
                }
            }
        }
        if queued.is_empty() {
            return;
        }

        cx.spawn(async move |cx| {
            let lang_for_fetch = lang_code.clone();
            let fetched: Vec<(u64, PathBuf)> = cx
                .background_executor()
                .spawn(async move {
                    rt.block_on(async move {
                        let client = crate::enricher::build_http_client(&proxy_url, 12);
                        let mut join_set = tokio::task::JoinSet::new();
                        for (aid, meta_url) in queued {
                            let c = client.clone();
                            let l = lang_for_fetch.clone();
                            let d = data_dir.clone();
                            let s = Arc::clone(&sem);
                            join_set.spawn(async move {
                                let Ok(_permit) = s.acquire_owned().await else {
                                    return None;
                                };
                                download_artwork_to_cache(
                                    &c,
                                    aid,
                                    &l,
                                    is_header,
                                    meta_url.as_deref(),
                                    &d,
                                )
                                .await
                                .map(|p| (aid, p))
                            });
                        }
                        let mut out = Vec::new();
                        while let Some(res) = join_set.join_next().await {
                            if let Ok(Some(pair)) = res {
                                out.push(pair);
                            }
                        }
                        out
                    })
                })
                .await;

            if !fetched.is_empty() {
                let _ = entity.update(cx, |app, cx| {
                    // Only apply if user hasn't switched language mid-flight
                    if app.ui_lang().steam_code() != lang_code {
                        return;
                    }
                    for (aid, path) in fetched {
                        let entry = app.game_image_cache.entry(aid).or_default();
                        if is_header {
                            entry.header_image = Some(path);
                            entry.header_image_exact = true;
                        } else {
                            entry.small_capsule = Some(path);
                            entry.small_capsule_exact = true;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Safe `&self` helper for spawning artwork downloads while `self` is already borrowed
    /// (e.g. inside `open_game_inspector_sheet`).
    pub fn spawn_fetch_artwork_items(
        &self,
        items: Vec<(u64, Option<String>)>,
        is_header: bool,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity().clone();
        let lang_code = self.ui_lang().steam_code().to_string();
        let proxy_url = self.config.proxy_url.clone();
        let data_dir = self.service.data_dir.clone();
        let rt = Arc::clone(&self.runtime);
        let inflight = Arc::clone(&self.artwork_inflight);
        let sem = Arc::clone(&self.artwork_sem);
        Self::spawn_fetch_artwork_from_parts(
            entity, lang_code, proxy_url, data_dir, rt, inflight, sem, items, is_header, cx,
        );
    }

    pub fn refresh_env(&mut self) {
        let env = self.service.get_environment();
        self.steam_running = env
            .get("steam_running")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.active_steam_path = env
            .get("active_steam_path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        self.exe_path = env
            .get("exe_path")
            .and_then(|v| v.as_str())
            .unwrap_or("steamfolio")
            .to_string();
        self.accounts = env
            .get("accounts")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        self.avatar_paths.clear();
        if let Some(sp) = detect_default_steam_path(&self.config.steam_path) {
            for acc in &self.accounts {
                let p = find_local_avatar_path(&sp, &acc.steam_id64);
                self.avatar_paths.insert(acc.steam_id64.clone(), p);
            }
        }

        if let Some(cs) = env.get("cache_stats").and_then(|v| v.as_object()) {
            let lang = self.ui_lang();
            let parts: Vec<String> = cs
                .iter()
                .map(|(k, v)| format!("{}:{}", k, v.as_u64().unwrap_or(0)))
                .collect();
            self.cache_summary = if parts.is_empty() {
                lang.t("本地缓存: 空", "本機快取: 空", "Local cache: empty").into()
            } else {
                format!(
                    "{}{}",
                    lang.t("本地缓存: ", "本機快取: ", "Local cache: "),
                    parts.join(" · ")
                )
            };
        }
    }

    pub fn sync_inputs_from_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = self.config.clone();
        let set_if_changed = |input: &Entity<InputState>,
                              target: String,
                              window: &mut Window,
                              cx: &mut Context<Self>| {
            if input.read(cx).value().as_ref() != target {
                input.update(cx, |st, cx| st.set_value(target, window, cx));
            }
        };
        set_if_changed(&self.steam_path_input, cfg.steam_path, window, cx);
        set_if_changed(&self.api_key_input, cfg.steam_api_key, window, cx);
        set_if_changed(&self.proxy_url_input, cfg.proxy_url, window, cx);
        set_if_changed(
            &self.mcp_port_input,
            cfg.mcp.http_port.to_string(),
            window,
            cx,
        );
        set_if_changed(&self.igdb_client_id_input, cfg.igdb.client_id, window, cx);
        set_if_changed(
            &self.igdb_client_secret_input,
            cfg.igdb.client_secret,
            window,
            cx,
        );
    }

    pub fn refresh_library(&mut self, cx: &App) {
        self.config = self.service.get_config();
        let (games, plans, diag, newly_added) = {
            let st = self.service.state.read().unwrap();
            let mut gvec: Vec<GameRecord> = st.games.values().cloned().collect();
            gvec.sort_by_cached_key(|g| {
                (
                    std::cmp::Reverse(g.playtime_minutes),
                    g.display_name().to_lowercase(),
                )
            });
            (
                gvec,
                st.plans.clone(),
                st.last_diagnostics.clone(),
                st.newly_added_app_ids.clone(),
            )
        };
        self.newly_added_ids = newly_added;

        self.stats = LibraryStats {
            total: games.len(),
            visible_games: games
                .iter()
                .filter(|g| g.app_type == "game" && !g.is_hidden && !g.is_non_steam)
                .count(),
            family_shared: games.iter().filter(|g| g.is_family_shared).count(),
            hidden: games.iter().filter(|g| g.is_hidden).count(),
            soundtracks: games.iter().filter(|g| g.app_type == "music").count(),
            software_tools: games
                .iter()
                .filter(|g| matches!(g.app_type.as_str(), "application" | "tool"))
                .count(),
            collections_count: plans.len(),
            installed: games.iter().filter(|g| g.is_installed).count(),
            delisted: games.iter().filter(|g| g.is_delisted).count(),
        };

        self.diagnostics_text = format_diagnostics(&diag, self.ui_lang());
        self.all_collections = plans;

        // Precompute zero-allocation tiered search haystacks & O(1) collection-to-game-index map
        let lang_code = self.config.language.clone();
        let mut haystacks: Vec<SearchHaystack> = Vec::with_capacity(games.len());
        let mut col_idx: HashMap<String, Vec<usize>> = HashMap::with_capacity(self.all_collections.len());
        for (i, g) in games.iter().enumerate() {
            let disp_low = g.display_name_for(&lang_code).to_lowercase();
            let disp_folded = crate::zh_conv::fold_search_text(&disp_low);
            let mut primary = String::with_capacity(disp_folded.len() + g.name.len() + 20);
            primary.push_str(&disp_folded);
            primary.push('\x1f');
            if !g.name.is_empty() {
                primary.push_str(&crate::zh_conv::fold_search_text(&g.name));
                primary.push('\x1f');
            }
            if !g.localized_name.is_empty() {
                primary.push_str(&crate::zh_conv::fold_search_text(&g.localized_name));
                primary.push('\x1f');
            }
            primary.push_str(&g.app_id.to_string());

            let mut secondary = String::with_capacity(64);
            for d in &g.developers {
                secondary.push_str(&crate::zh_conv::fold_search_text(d));
                secondary.push('\x1f');
            }
            for c in &g.assigned_categories {
                secondary.push_str(&crate::zh_conv::fold_search_text(c));
                secondary.push('\x1f');
                col_idx.entry(c.clone()).or_default().push(i);
            }

            let mut tags = String::with_capacity(64);
            for t in g.tags.keys() {
                tags.push_str(&crate::zh_conv::fold_search_text(t));
                tags.push('\x1f');
            }

            haystacks.push(SearchHaystack {
                primary: primary.into_boxed_str(),
                secondary: secondary.into_boxed_str(),
                tags: tags.into_boxed_str(),
                sort_name: disp_low.into_boxed_str(),
            });
        }

        self.all_games = games;
        self.search_haystacks = haystacks;
        self.collection_game_indices = col_idx;

        if let Some(ref sel) = self.selected_collection {
            if !self.all_collections.iter().any(|c| &c.name == sel) {
                self.selected_collection = None;
            }
        }

        self.rebuild_filtered_collections(cx);
        self.rebuild_filtered_games(cx);
    }

    pub fn reset_game_scroll(&self) {
        let mut state = self.game_scroll.0.borrow_mut();
        state
            .base_handle
            .set_offset(gpui_kit::point(px(0.0), px(0.0)));
        state.deferred_scroll_to_item = None;
    }

    pub fn reset_col_scroll(&self) {
        let mut state = self.col_scroll.0.borrow_mut();
        state
            .base_handle
            .set_offset(gpui_kit::point(px(0.0), px(0.0)));
        state.deferred_scroll_to_item = None;
    }

    pub fn rebuild_filtered_collections(&mut self, cx: &App) {
        let q = crate::zh_conv::fold_search_text(self.col_search_input.read(cx).value().trim());
        self.filtered_collections = self
            .all_collections
            .iter()
            .filter(|c| q.is_empty() || crate::zh_conv::fold_search_text(&c.name).contains(&q))
            .cloned()
            .collect();
    }

    pub fn rebuild_filtered_games(&mut self, cx: &App) {
        let q = crate::zh_conv::fold_search_text(self.game_search_input.read(cx).value().trim());
        let flt = self.game_filter;
        let sort_field = self.game_sort_field;
        let sort_asc = self.game_sort_asc;

        let check_filter = |g: &GameRecord| -> bool {
            match flt {
                GameFilter::All => true,
                GameFilter::VisibleGames => {
                    g.app_type == "game" && !g.is_hidden && !g.is_non_steam
                }
                GameFilter::NewlyAdded => self.newly_added_ids.contains(&g.app_id),
                GameFilter::Hidden => g.is_hidden,
                GameFilter::Installed => g.is_installed,
                GameFilter::Unplayed => {
                    g.playtime_minutes == 0 && g.app_type == "game" && !g.is_non_steam
                }
                GameFilter::Delisted => g.is_delisted,
                GameFilter::Family => g.is_family_shared,
                GameFilter::NonSteam => g.is_non_steam,
                GameFilter::Uncategorized => {
                    g.assigned_categories.iter().any(|c| c.contains("待分类"))
                }
            }
        };

        // O(k) fast path when a specific collection is selected instead of scanning all 10,000 games!
        let mut matched: Vec<(u8, usize)> = if let Some(sel) = self.selected_collection.as_deref() {
            if let Some(candidates) = self.collection_game_indices.get(sel) {
                candidates
                    .iter()
                    .copied()
                    .filter_map(|i| {
                        let g = self.all_games.get(i)?;
                        if !check_filter(g) {
                            return None;
                        }
                        if q.is_empty() {
                            Some((0, i))
                        } else {
                            let tier = self.search_haystacks.get(i)?.match_tier(&q)?;
                            Some((tier, i))
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            self.all_games
                .iter()
                .enumerate()
                .filter_map(|(i, g)| {
                    if !check_filter(g) {
                        return None;
                    }
                    if q.is_empty() {
                        Some((0, i))
                    } else {
                        let tier = self.search_haystacks.get(i)?.match_tier(&q)?;
                        Some((tier, i))
                    }
                })
                .collect()
        };

        let games = &self.all_games;
        let haystacks = &self.search_haystacks;
        matched.sort_by(|&(ta, ia), &(tb, ib)| {
            let tier_ord = ta.cmp(&tb);
            if tier_ord != std::cmp::Ordering::Equal {
                return tier_ord;
            }
            let ga = &games[ia];
            let gb = &games[ib];
            let directed = match sort_field {
                GameSortField::Review => {
                    // Always place games with no review score at the bottom (both desc and asc)
                    match (ga.review_positive_pct, gb.review_positive_pct) {
                        (Some(pa), Some(pb)) => {
                            let ord = pa.total_cmp(&pb);
                            let dir = if sort_asc { ord } else { ord.reverse() };
                            dir.then_with(|| gb.review_total.cmp(&ga.review_total))
                        }
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    }
                }
                _ => {
                    let primary_ord = match sort_field {
                        GameSortField::Playtime => ga.playtime_minutes.cmp(&gb.playtime_minutes),
                        GameSortField::LastPlayed => ga
                            .last_played
                            .cmp(&gb.last_played)
                            .then_with(|| ga.playtime_minutes.cmp(&gb.playtime_minutes)),
                        GameSortField::Name => haystacks[ia].sort_name.cmp(&haystacks[ib].sort_name),
                        GameSortField::AppId => ga.app_id.cmp(&gb.app_id),
                        GameSortField::Review => unreachable!(),
                    };
                    if sort_asc {
                        primary_ord
                    } else {
                        primary_ord.reverse()
                    }
                }
            };
            directed.then_with(|| haystacks[ia].sort_name.cmp(&haystacks[ib].sort_name))
        });

        self.filtered_game_indices = matched.into_iter().map(|(_, i)| i).collect();
    }

    pub fn switch_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.inspected_app_id = None;
        self.game_context_menu = None;
        if tab == ActiveTab::Apply {
            self.refresh_env();
            self.refresh_diff();
            self.refresh_backups();
        } else if tab == ActiveTab::Rules && self.rules_sub_tab == RulesSubTab::SortNames {
            self.refresh_env();
            self.refresh_sort_diff();
        }
        cx.notify();
    }

    pub fn apply_config_patch(
        &mut self,
        patch: Value,
        toast: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.service.update_config_patch(&patch) {
            Ok(next_cfg) => {
                self.config = next_cfg;
                self.refresh_library(cx);
                if self.active_tab == ActiveTab::Rules && self.rules_sub_tab == RulesSubTab::SortNames {
                    self.refresh_sort_diff();
                }
                self.rules_status_text = match self.ui_lang() {
                    UiLang::ZhCn => format!("已自动保存 · 当前共 {} 个分类", self.all_collections.len()),
                    UiLang::ZhTw => format!("已自動儲存 · 目前共 {} 個分類", self.all_collections.len()),
                    UiLang::En => format!("Auto-saved · {} collections", self.all_collections.len()),
                };
                if let Some(msg) = toast {
                    window.push_notification(Notification::success(msg.to_string()), cx);
                }
            }
            Err(e) => {
                window.push_notification(
                    Notification::error(format!(
                        "{}: {}",
                        self.ui_lang().t("保存配置失败", "儲存設定失敗", "Failed to save config"),
                        e
                    )),
                    cx,
                );
            }
        }
        cx.notify();
    }

    pub fn save_settings_inputs(
        &mut self,
        show_toast: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let steam_path = self.steam_path_input.read(cx).value().trim().to_string();
        let api_key = self.api_key_input.read(cx).value().trim().to_string();
        let proxy_url = self.proxy_url_input.read(cx).value().trim().to_string();
        let mcp_port: u16 = self
            .mcp_port_input
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(27918);
        let igdb_id = self.igdb_client_id_input.read(cx).value().trim().to_string();
        let igdb_secret = self
            .igdb_client_secret_input
            .read(cx)
            .value()
            .trim()
            .to_string();

        let unchanged = steam_path == self.config.steam_path
            && api_key == self.config.steam_api_key
            && proxy_url == self.config.proxy_url
            && mcp_port == self.config.mcp.http_port
            && igdb_id == self.config.igdb.client_id
            && igdb_secret == self.config.igdb.client_secret;
        if unchanged && !show_toast {
            return;
        }

        let patch = json!({
            "steam_path": steam_path,
            "steam_api_key": api_key,
            "proxy_url": proxy_url,
            "mcp": {
                "http_enabled": self.config.mcp.http_enabled,
                "http_port": mcp_port,
            },
            "igdb": {
                "enabled": self.config.igdb.enabled,
                "client_id": igdb_id,
                "client_secret": igdb_secret,
                "prefer_igdb_series": self.config.igdb.prefer_igdb_series,
                "prefer_igdb_genres": self.config.igdb.prefer_igdb_genres,
            }
        });
        self.apply_config_patch(
            patch,
            if show_toast {
                Some("全部设置已保存")
            } else {
                None
            },
            window,
            cx,
        );
        self.refresh_env();
        cx.notify();
    }

    pub fn start_bg_task(
        &mut self,
        kind: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Persist any typed settings first
        self.save_settings_inputs(false, window, cx);

        let task_lang = self.ui_lang();
        if kind == "igdb"
            && (self.config.igdb.client_id.trim().is_empty()
                || self.config.igdb.client_secret.trim().is_empty())
        {
            window.push_notification(
                Notification::warning(task_lang.t(
                    "请先在「设置」中填写 Twitch Client ID 和 Secret",
                    "請先在「設定」中填寫 Twitch Client ID 與 Secret",
                    "Enter your Twitch Client ID & Secret in Settings first",
                )),
                cx,
            );
            self.switch_tab(ActiveTab::Settings, cx);
            return;
        }

        {
            let mut tp = self.task_progress.lock().unwrap();
            if tp.running {
                window.push_notification(
                    Notification::warning(task_lang.t(
                        "已有后台任务正在运行中",
                        "已有背景任務正在執行中",
                        "A background task is already running",
                    )),
                    cx,
                );
                return;
            }
            tp.running = true;
            tp.stage = kind.into();
            tp.current = 0;
            tp.total = 1;
            tp.message = task_lang.t("正在启动任务...", "正在啟動任務...", "Starting task...").into();
            tp.finished_msg = None;
            tp.error = None;
        }
        self.cancel_flag.store(false, Ordering::Relaxed);

        let svc = Arc::clone(&self.service);
        let prog = Arc::clone(&self.task_progress);
        let cancel = Arc::clone(&self.cancel_flag);

        self.runtime.spawn(async move {
            let prog_cb_ref = Arc::clone(&prog);
            let cb: ProgressCb = Arc::new(move |stage, cur, total, msg| {
                let mut p = prog_cb_ref.lock().unwrap();
                p.stage = stage.to_string();
                p.current = cur;
                p.total = total.max(1);
                p.message = msg.to_string();
            });
            let res = match kind {
                "scan_full" => svc.scan_and_enrich(false, Some(cb), Some(Arc::clone(&cancel))).await,
                "scan_offline" => svc.scan_and_enrich(true, Some(cb), Some(Arc::clone(&cancel))).await,
                "wiki" => svc.run_wiki_only(Some(cb), Some(Arc::clone(&cancel))).await,
                "igdb" => svc.run_igdb_only(Some(cb), Some(Arc::clone(&cancel))).await,
                _ => Ok(json!({})),
            };
            let mut p = prog.lock().unwrap();
            p.running = false;
            match res {
                Ok(_) => {
                    if cancel.load(Ordering::Relaxed) {
                        p.finished_msg = Some("任务已取消（已拉取的元数据已自动缓存）".into());
                    } else {
                        p.finished_msg = Some(match kind {
                            "scan_full" => "完整扫描与元数据补全已完成！".into(),
                            "scan_offline" => "极速本地离线扫描已完成！".into(),
                            "wiki" => "Wikidata / PCGamingWiki 权威元数据补全完成！".into(),
                            "igdb" => "IGDB 权威元数据补全完成！".into(),
                            _ => "任务已完成".into(),
                        });
                    }
                }
                Err(e) => {
                    p.error = Some(e.to_string());
                }
            }
        });

        // Start a clean UI poll loop inside GPUI until the background task finishes
        let prog_poll = Arc::clone(&self.task_progress);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let snapshot = prog_poll.lock().unwrap().clone();
                let should_stop = !snapshot.running;
                let _ = this.update_in(cx, |app, window, cx| {
                    if should_stop {
                        app.refresh_env();
                        app.refresh_library(cx);
                        if !app.image_index_loaded {
                            app.spawn_refresh_image_index(window, cx);
                        }
                        if let Some(err) = snapshot.error.clone() {
                            window.push_notification(
                                Notification::error(format!(
                                    "{}: {}",
                                    app.ui_lang().t("任务失败", "任務失敗", "Task failed"),
                                    err
                                )),
                                cx,
                            );
                        } else if let Some(msg) = snapshot.finished_msg.clone() {
                            window.push_notification(Notification::success(msg), cx);
                        }
                    }
                    cx.notify();
                });
                if should_stop {
                    break;
                }
            }
        })
        .detach();

        cx.notify();
    }

    pub fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let res = self.service.reload_from_disk();
        self.config = self.service.get_config();
        self.sync_inputs_from_config(window, cx);
        self.update_localized_placeholders(window, cx);
        self.refresh_env();
        self.refresh_library(cx);
        let g = res.get("loaded_game_count").and_then(|v| v.as_u64()).unwrap_or(0);
        let c = res.get("planned_collection_count").and_then(|v| v.as_u64()).unwrap_or(0);
        window.push_notification(
            Notification::success(match self.ui_lang() {
                UiLang::ZhCn => format!("已同步最新本地数据（{} 项，{} 个分类）", g, c),
                UiLang::ZhTw => format!("已同步最新本機資料（{} 項，{} 個分類）", g, c),
                UiLang::En => format!("Reloaded local data ({} items, {} collections)", g, c),
            }),
            cx,
        );
        cx.notify();
    }

    pub fn refresh_sort_diff(&mut self) {
        match self.service.preview_sort_names(false) {
            Ok(v) => {
                let s = v.get("summary");
                let items: Vec<crate::models::SortNameDiffItem> = v
                    .get("items")
                    .and_then(|x| serde_json::from_value(x.clone()).ok())
                    .unwrap_or_default();
                let g = |k| {
                    s.and_then(|o| o.get(k))
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0) as usize
                };
                self.sort_diff = SortNameDiffSummaryData {
                    create: g("create"),
                    update: g("update"),
                    delete: g("delete"),
                    unchanged: g("unchanged"),
                    preserve_manual: g("preserve_manual"),
                    whitelisted: g("whitelisted"),
                    items,
                    error: None,
                };
            }
            Err(e) => {
                self.sort_diff = SortNameDiffSummaryData {
                    error: Some(e.to_string()),
                    ..Default::default()
                };
            }
        }
    }

    pub fn execute_apply_sort_names(
        &mut self,
        clear_managed_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.ui_lang();
        self.refresh_env();
        if self.active_steam_path.trim().is_empty() {
            window.push_notification(
                Notification::warning(lang.t(
                    "未检测到 Steam 安装目录，请先在「扫描库」或「设置」中指定 Steam 路径",
                    "未偵測到 Steam 安裝目錄，請先在「掃描遊戲庫」或「設定」中指定 Steam 路徑",
                    "No Steam installation detected. Please set your Steam path first.",
                )),
                cx,
            );
            cx.notify();
            return;
        }
        if self.steam_running && !self.force_write {
            window.push_notification(
                Notification::warning(lang.t(
                    "检测到 Steam 正在运行！请先完全退出 Steam 后再写入排序名（或在下方开启强制写入）",
                    "偵測到 Steam 正在執行！請先完全結束 Steam 後再寫入排序名稱（或在下方開啟強制寫入）",
                    "Steam is running! Please exit Steam before writing sort names (or enable Force Write).",
                )),
                cx,
            );
            cx.notify();
            return;
        }

        let preview = match self.service.preview_sort_names(clear_managed_only) {
            Ok(v) => v,
            Err(e) => {
                window.push_notification(Notification::error(e.to_string()), cx);
                return;
            }
        };
        let s = &preview["summary"];
        let c = s["create"].as_u64().unwrap_or(0);
        let u = s["update"].as_u64().unwrap_or(0);
        let d = s["delete"].as_u64().unwrap_or(0);
        let p = s["preserve_manual"].as_u64().unwrap_or(0);
        if c == 0 && u == 0 && d == 0 {
            window.push_notification(
                Notification::info(lang.t(
                    "当前没有需要变更的 Steam 排序名条目",
                    "目前沒有需要變更的 Steam 排序名稱條目",
                    "No Steam sort-name changes to apply",
                )),
                cx,
            );
            return;
        }

        let title = if clear_managed_only {
            lang.t(
                "清除 SteamFolio 写入的排序名",
                "清除 SteamFolio 寫入的排序名稱",
                "Clear Managed Sort Names",
            )
        } else {
            lang.t(
                "自动备份并写入 Steam 排序名",
                "自動備份並寫入 Steam 排序名稱",
                "Backup & Write Steam Sort Names",
            )
        };
        let desc = if clear_managed_only {
            match lang {
                UiLang::ZhCn => format!(
                    "将自动备份后，从 Steam 云存储 (namespace-3) 移除 {} 条由 SteamFolio 写入的排序名，并保留 {} 条你手动设置的排序名。确定继续吗？",
                    d, p
                ),
                UiLang::ZhTw => format!(
                    "將自動備份後，從 Steam 雲端儲存 (namespace-3) 移除 {} 條由 SteamFolio 寫入的排序名稱，並保留 {} 條你手動設定的排序名稱。確定繼續嗎？",
                    d, p
                ),
                UiLang::En => format!(
                    "Will create a backup, remove {} SteamFolio-managed sort name(s) from namespace-3, and preserve {} manual sort name(s). Continue?",
                    d, p
                ),
            }
        } else {
            match lang {
                UiLang::ZhCn => format!(
                    "将自动备份后写入 Steam 原生自定义排序名 (cloud-storage-namespace-3.json)：新增 {} 条、更新 {} 条、移除 {} 条，并保护 {} 条用户手动排序名。重启 Steam 后即自动云同步，确定继续吗？",
                    c, u, d, p
                ),
                UiLang::ZhTw => format!(
                    "將自動備份後寫入 Steam 原生自訂排序名稱 (cloud-storage-namespace-3.json)：新增 {} 條、更新 {} 條、移除 {} 條，並保護 {} 條使用者手動排序名稱。重啟 Steam 後即自動雲端同步，確定繼續嗎？",
                    c, u, d, p
                ),
                UiLang::En => format!(
                    "Will backup and write native Steam Custom Sort Names (namespace-3): {} create, {} update, {} delete, {} manual preserved. Syncs via Steam Cloud on next launch. Continue?",
                    c, u, d, p
                ),
            }
        };
        let confirm_lbl = if clear_managed_only {
            lang.t("确认清除", "確認清除", "Confirm Clear")
        } else {
            lang.t("确认写入", "確認寫入", "Confirm Write")
        };

        self.open_confirm_dialog(
            title,
            desc,
            confirm_lbl,
            move |app, window, cx| {
                let res = app.service.apply_sort_names_with_sync(
                    app.force_write,
                    clear_managed_only,
                    app.sync_to_cloud,
                );
                match res {
                    Ok(v) => {
                        let mutated = v["mutated_count"].as_u64().unwrap_or(0);
                        let synced = v["sync_to_cloud"].as_bool().unwrap_or(false);
                        app.config = app.service.get_config();
                        app.refresh_library(cx);
                        app.refresh_sort_diff();
                        app.refresh_backups();
                        let ok_msg = if clear_managed_only {
                            match lang {
                                UiLang::ZhCn => {
                                    if synced {
                                        format!("已清除 {} 条托管排序名并加入云同步队列（已自动备份）", mutated)
                                    } else {
                                        format!("已清除 {} 条本地托管排序名（已自动备份）", mutated)
                                    }
                                }
                                UiLang::ZhTw => {
                                    if synced {
                                        format!("已清除 {} 條託管排序名稱並加入雲端同步佇列（已自動備份）", mutated)
                                    } else {
                                        format!("已清除 {} 條本機託管排序名稱（已自動備份）", mutated)
                                    }
                                }
                                UiLang::En => {
                                    if synced {
                                        format!("Cleared {} managed sort name(s) and queued cloud sync (backup saved)", mutated)
                                    } else {
                                        format!("Cleared {} managed sort name(s) locally (backup saved)", mutated)
                                    }
                                }
                            }
                        } else {
                            match lang {
                                UiLang::ZhCn => {
                                    if synced {
                                        format!("已写入 {} 条 Steam 排序名并加入云同步队列，重启 Steam 后将同步至其他设备", mutated)
                                    } else {
                                        format!("已写入 {} 条本地 Steam 排序名，重启 Steam 即可生效（未开启跨设备云同步）", mutated)
                                    }
                                }
                                UiLang::ZhTw => {
                                    if synced {
                                        format!("已寫入 {} 條 Steam 排序名稱並加入雲端同步佇列，重啟 Steam 後將同步至其他裝置", mutated)
                                    } else {
                                        format!("已寫入 {} 條本機 Steam 排序名稱，重啟 Steam 即可生效（未開啟跨裝置雲端同步）", mutated)
                                    }
                                }
                                UiLang::En => {
                                    if synced {
                                        format!("Wrote {} Steam sort name(s) & queued cloud sync. Relaunch Steam to upload.", mutated)
                                    } else {
                                        format!("Wrote {} Steam sort name(s) locally. Relaunch Steam to apply.", mutated)
                                    }
                                }
                            }
                        };
                        window.push_notification(Notification::success(ok_msg), cx);
                        cx.notify();
                    }
                    Err(e) => {
                        window.push_notification(Notification::error(e.to_string()), cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    pub fn refresh_diff(&mut self) {
        match self.service.preview_diff(self.replace_manual) {
            Ok(v) => {
                let s = v.get("summary");
                let items = v
                    .get("items")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .map(|it| {
                                let action = it
                                    .get("action")
                                    .and_then(|a| a.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let name = it
                                    .get("name")
                                    .and_then(|a| a.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let old_c = it.get("old_count").and_then(|x| x.as_u64()).unwrap_or(0);
                                let new_c = it.get("new_count").and_then(|x| x.as_u64()).unwrap_or(0);
                                let add_n = it
                                    .get("added_app_ids")
                                    .and_then(|x| x.as_array())
                                    .map(|a| a.len())
                                    .unwrap_or(0);
                                let rem_n = it
                                    .get("removed_app_ids")
                                    .and_then(|x| x.as_array())
                                    .map(|a| a.len())
                                    .unwrap_or(0);
                                let lang = self.ui_lang();
                                let detail = match action.as_str() {
                                    "update" => format!("{} → {} (+{} / -{})", old_c, new_c, add_n, rem_n),
                                    "delete" => match lang {
                                        UiLang::ZhCn => format!("原 {} 款将软删除", old_c),
                                        UiLang::ZhTw => format!("原 {} 款將軟刪除", old_c),
                                        UiLang::En => format!("Remove {} games", old_c),
                                    },
                                    _ => match lang {
                                        UiLang::ZhCn => format!("{} 款", new_c),
                                        UiLang::ZhTw => format!("{} 款", new_c),
                                        UiLang::En => format!("{} games", new_c),
                                    },
                                };
                                DiffRow {
                                    action,
                                    name,
                                    detail,
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.diff = DiffSummaryData {
                    steam_running: v
                        .get("steam_running")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(self.steam_running),
                    create: s.and_then(|x| x.get("create")).and_then(|x| x.as_u64()).unwrap_or(0),
                    update: s.and_then(|x| x.get("update")).and_then(|x| x.as_u64()).unwrap_or(0),
                    delete: s.and_then(|x| x.get("delete")).and_then(|x| x.as_u64()).unwrap_or(0),
                    preserve_manual: s
                        .and_then(|x| x.get("preserve_manual"))
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0),
                    items,
                    error: None,
                };
            }
            Err(e) => {
                self.diff = DiffSummaryData {
                    steam_running: self.steam_running,
                    error: Some(e.to_string()),
                    ..Default::default()
                };
            }
        }
    }

    pub fn refresh_backups(&mut self) {
        self.backups = self
            .service
            .list_backups()
            .into_iter()
            .map(|b| BackupItem {
                backup_id: b
                    .get("backup_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                action: b
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-")
                    .to_string(),
                created_at: b
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-")
                    .to_string(),
            })
            .collect();
    }

    pub fn effective_dim_order(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for k in &self.config.dimension_order {
            if seen.insert(k.clone()) {
                out.push(k.clone());
            }
        }
        for k in default_dimension_order() {
            if seen.insert(k.clone()) {
                out.push(k);
            }
        }
        out
    }

    pub fn matching_preset(&self) -> Option<&'static str> {
        for key in ["clean_large", "balanced", "minimal", "full"] {
            if let Some((_, p)) = preset_patch(key) {
                let same_params = self.config.max_genres_per_game as u64
                    == p["max_genres_per_game"].as_u64().unwrap_or(0)
                    && self.config.min_series_size as u64
                        == p["min_series_size"].as_u64().unwrap_or(0)
                    && self.config.min_developer_games as u64
                        == p["min_developer_games"].as_u64().unwrap_or(0)
                    && self.config.min_collection_size as u64
                        == p["min_collection_size"].as_u64().unwrap_or(0);
                if !same_params {
                    continue;
                }
                let same_dims = p["dimensions"]
                    .as_object()
                    .map(|obj| {
                        obj.iter().all(|(dk, dv)| {
                            *self.config.dimensions.get(dk).unwrap_or(&true)
                                == dv.as_bool().unwrap_or(true)
                        })
                    })
                    .unwrap_or(false);
                if same_dims {
                    return Some(key);
                }
            }
        }
        None
    }

    pub fn naming_preview_text(&self) -> String {
        let lang = self.ui_lang();
        let logical = self.config.sub_item_logical_order;
        let sub = if logical { "1.正在游玩 (近期)" } else { "正在游玩 (近期)" };
        let sub2 = if logical { "2.全成就毕业" } else { "全成就毕业" };
        match lang {
            UiLang::En => match self.config.naming_style.as_str() {
                "numbered" => format!(
                    "Steam Sidebar Sort Preview:\n00.[Custom] Favorites\n01.[Status] {}\n02.[Genre] Roguelike\n10.[Special] Tools / Soundtracks",
                    if logical { "1.Playing (Recent)" } else { "Playing (Recent)" }
                ),
                "emoji_sorted" | "emoji" => format!(
                    "Steam Sidebar Sort Preview (strict ascending Emoji order):\n⚡ Custom｜Favorites\n✨ Status｜{}\n⭐ Genre｜Roguelike\n🔧 Special｜Tools / Soundtracks",
                    if logical { "1.Playing" } else { "Playing" }
                ),
                "bottom_quiet" => format!(
                    "Steam Sidebar Sort Preview (auto collections sink to bottom):\n(Your existing manual collections stay at the top)\n~01.[Status] {}\n~02.[Genre] Roguelike",
                    if logical { "1.Playing" } else { "Playing" }
                ),
                "bracket" => format!(
                    "Steam Sidebar Sort Preview (clean brackets):\n[Status] {}\n[Genre] Roguelike",
                    if logical { "1.Playing" } else { "Playing" }
                ),
                _ => format!(
                    "Steam Sidebar Sort Preview:\n# [Custom] Favorites   ← # pins to top\n01.[Status] {} / {}\n02.[Genre] Roguelike\n~ [Special] Tools / Soundtracks   ← ~ sinks to bottom",
                    if logical { "1.Playing" } else { "Playing" },
                    if logical { "2.100% Achievements" } else { "100% Achievements" }
                ),
            },
            UiLang::ZhTw => match self.config.naming_style.as_str() {
                "numbered" => format!(
                    "Steam 側邊欄實排順序預覽：\n00.[自定] 年度最愛\n01.[狀態] {}\n02.[題材] 肉鴿 / Roguelike\n10.[特殊] 軟體工具 / 原聲帶",
                    if logical { "1.正在遊玩 (近期)" } else { "正在遊玩 (近期)" }
                ),
                "emoji_sorted" | "emoji" => format!(
                    "Steam 側邊欄實排順序預覽（Emoji 碼點嚴格遞增）：\n⚡ 自定｜年度最愛\n✨ 狀態｜{}\n⭐ 題材｜肉鴿 / Roguelike\n🔧 特殊｜軟體工具 / 原聲帶",
                    if logical { "1.正在遊玩 (近期)" } else { "正在遊玩 (近期)" }
                ),
                "bottom_quiet" => format!(
                    "Steam 側邊欄實排順序預覽（自動分類沉底，不搶手動排位）：\n（您原有的數字 / Emoji / 英文手動分類排在最上方）\n~01.[狀態] {}\n~02.[題材] 肉鴿 / Roguelike",
                    if logical { "1.正在遊玩 (近期)" } else { "正在遊玩 (近期)" }
                ),
                "bracket" => format!(
                    "Steam 側邊欄實排順序預覽（簡潔括號）：\n[狀態] {}\n[題材] 肉鴿 / Roguelike",
                    if logical { "1.正在遊玩 (近期)" } else { "正在遊玩 (近期)" }
                ),
                _ => format!(
                    "Steam 側邊欄實排順序預覽：\n# [自定] 年度最愛   ← # 號絕對置頂\n01.[狀態] {} / {}\n02.[題材] 肉鴿 / Roguelike\n~ [特殊] 軟體工具 / 原聲帶   ← ~ 波浪號沉底",
                    if logical { "1.正在遊玩 (近期)" } else { "正在遊玩 (近期)" },
                    if logical { "2.全成就畢業" } else { "全成就畢業" }
                ),
            },
            UiLang::ZhCn => match self.config.naming_style.as_str() {
                "numbered" => format!(
                    "Steam 侧边栏实排顺序预览：\n00.[自定] 年度最爱\n01.[状态] {}\n02.[题材] 肉鸽 / Roguelike\n10.[特殊] 软件工具 / 原声带",
                    sub
                ),
                "emoji_sorted" | "emoji" => format!(
                    "Steam 侧边栏实排顺序预览（Emoji 码点严格递增）：\n⚡ 自定｜年度最爱\n✨ 状态｜{}\n⭐ 题材｜肉鸽 / Roguelike\n🔧 特殊｜软件工具 / 原声带",
                    sub
                ),
                "bottom_quiet" => format!(
                    "Steam 侧边栏实排顺序预览（自动分类沉底，不抢手动排位）：\n（你原有的数字 / Emoji / 英文手动分类排在最上方）\n~01.[状态] {}\n~02.[题材] 肉鸽 / Roguelike",
                    sub
                ),
                "bracket" => format!(
                    "Steam 侧边栏实排顺序预览（简洁括号，按中文字码点排）：\n[状态] {}\n[题材] 肉鸽 / Roguelike",
                    sub
                ),
                _ => format!(
                    "Steam 侧边栏实排顺序预览：\n# [自定] 年度最爱   ← # 号绝对置顶\n01.[状态] {} / {}\n02.[题材] 肉鸽 / Roguelike\n~ [特殊] 软件工具 / 原声带   ← ~ 波浪号沉底",
                    sub, sub2
                ),
            },
        }
    }

    pub fn mcp_stdio_json(&self) -> String {
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "steamfolio": {
                    "command": self.exe_path,
                    "args": ["--mcp"]
                }
            }
        }))
        .unwrap_or_default()
    }

    pub fn mcp_http_json(&self, cx: &App) -> String {
        let port: u16 = self
            .mcp_port_input
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(self.config.mcp.http_port);
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "steamfolio": {
                    "url": format!("http://127.0.0.1:{}/mcp", port)
                }
            }
        }))
        .unwrap_or_default()
    }

    pub fn copy_to_clipboard(&self, text: String, msg: &str, window: &mut Window, cx: &mut App) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        window.push_notification(Notification::success(msg.to_string()), cx);
    }

    // -----------------------------------------------------------------------
    // Native GPUI Dialogs
    // -----------------------------------------------------------------------

    /// Open format chooser dialog (JSON vs Markdown) before opening the native Save dialog
    /// defaulting to the user's Downloads folder.
    pub fn open_export_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        if self.all_collections.is_empty() {
            window.push_notification(
                Notification::warning(lang.t(
                    "当前暂无可导出的分类，请先扫描游戏库。",
                    "目前暫無可匯出的分類，請先掃描遊戲庫。",
                    "No collections to export yet — scan your library first.",
                )),
                cx,
            );
            return;
        }
        let entity = cx.entity().clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let e_json = entity.clone();
            let e_md = entity.clone();
            dialog
                .title(lang.t("导出分类方案", "匯出分類方案", "Export Collections"))
                .w(px(460.0))
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(div().text_sm().text_color(text_color()).child(lang.t(
                            "选择导出格式后可自选保存位置（默认打开「下载」目录），导出的文件可直接分享给他人导入使用。",
                            "選擇匯出格式後可自選儲存位置（預設開啟「下載」目錄），匯出的檔案可直接分享給他人匯入使用。",
                            "Choose a format and pick a save location (defaults to Downloads). Exported files can be shared and imported.",
                        )))
                        .child(
                            v_flex()
                                .w_full()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .id("exp-pick-json")
                                        .w_full()
                                        .p(px(12.0))
                                        .rounded(RADIUS_MD)
                                        .cursor_pointer()
                                        .bg(rgba(0x0b101ccc))
                                        .border_1()
                                        .border_color(accent_border())
                                        .hover(|s| s.bg(accent_tint()))
                                        .gap(px(5.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap(px(7.0))
                                                        .child(svg_icon(
                                                            IconName::FileText,
                                                            14.0,
                                                            accent_color(),
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(text_bright())
                                                                .child("JSON (.json)"),
                                                        ),
                                                )
                                                .child(pill(
                                                    lang.t("推荐分享", "推薦分享", "Recommended"),
                                                    PillTone::Accent,
                                                )),
                                        )
                                        .child(div().w_full().text_xs().text_color(muted_color()).child(
                                            lang.t(
                                                "体积精简、结构完整，含分类与 AppID 映射，最适合分享与导入。",
                                                "體積精簡、結構完整，含分類與 AppID 對應，最適合分享與匯入。",
                                                "Compact and lossless with exact collection IDs & AppIDs for sharing.",
                                            ),
                                        ))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            e_json.update(cx, |app, cx| {
                                                app.start_export_with_dialog("json", window, cx);
                                            });
                                        }),
                                )
                                .child(
                                    v_flex()
                                        .id("exp-pick-md")
                                        .w_full()
                                        .p(px(12.0))
                                        .rounded(RADIUS_MD)
                                        .cursor_pointer()
                                        .bg(rgba(0x0b101ccc))
                                        .border_1()
                                        .border_color(hairline())
                                        .hover(|s| s.border_color(accent_border()).bg(accent_tint()))
                                        .gap(px(5.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .gap(px(7.0))
                                                .child(svg_icon(
                                                    IconName::BookOpen,
                                                    14.0,
                                                    muted_color(),
                                                ))
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(text_bright())
                                                        .child("Markdown (.md)"),
                                                ),
                                        )
                                        .child(div().w_full().text_xs().text_color(muted_color()).child(
                                            lang.t(
                                                "人类可读的分类清单，方便发布到社区或文档，同样支持导入。",
                                                "人類可讀的分類清單，方便發佈到社群或文件，同樣支援匯入。",
                                                "Human-readable game catalog that can also be imported back.",
                                            ),
                                        ))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            e_md.update(cx, |app, cx| {
                                                app.start_export_with_dialog("markdown", window, cx);
                                            });
                                        }),
                                ),
                        ),
                )
                .footer(
                    h_flex().w_full().justify_end().child(
                        Button::new("dlg-exp-cancel")
                            .secondary()
                            .small()
                            .label(lang.t("取消", "取消", "Cancel"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    ),
                )
        });
    }

    /// Open native OS Save dialog defaulting to Downloads folder and export JSON / Markdown there.
    pub fn start_export_with_dialog(
        &self,
        fmt: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.ui_lang();
        let default_dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| self.service.data_dir.clone());
        let suggested = if fmt == "json" {
            "steamfolio_collections.json"
        } else {
            "steamfolio_collections.md"
        };
        let prompt_rx = cx.prompt_for_new_path(&default_dir, Some(suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut chosen))) = prompt_rx.await {
                if chosen.extension().is_none() {
                    chosen.set_extension(if fmt == "json" { "json" } else { "md" });
                }
                let _ = this.update_in(cx, |app, window, cx| {
                    match app.service.export_reports(fmt, Some(&chosen)) {
                        Ok(p) => {
                            let msg = match lang {
                                UiLang::ZhCn => format!("分类文件已导出：{}", p.display()),
                                UiLang::ZhTw => format!("分類檔案已匯出：{}", p.display()),
                                UiLang::En => format!("Exported collections to: {}", p.display()),
                            };
                            window.push_notification(Notification::success(msg), cx);
                        }
                        Err(e) => {
                            window.push_notification(Notification::error(e.to_string()), cx);
                        }
                    }
                });
            }
        })
        .detach();
    }

    /// Open native OS file picker to import a shared `.json` or `.md` classification file,
    /// replacing planned collections by matching owned AppIDs and routing unmatched owned games to `待分类`.
    pub fn start_import_with_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        if self.all_games.is_empty() {
            window.push_notification(
                Notification::warning(lang.t(
                    "请先在「扫描库」中扫描您的 Steam 游戏库，再导入分类文件。",
                    "請先在「掃描庫」中掃描您的 Steam 遊戲庫，再匯入分類檔案。",
                    "Scan your Steam library first before importing a collection file.",
                )),
                cx,
            );
            return;
        }
        let prompt_rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                lang.t(
                    "选择要导入的 SteamFolio 分类文件（.json / .md）",
                    "選擇要匯入的 SteamFolio 分類檔案（.json / .md）",
                    "Select a SteamFolio collection file (.json / .md)",
                )
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt_rx.await {
                if let Some(chosen) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |app, window, cx| {
                        match app.service.import_collections_from_file(&chosen) {
                            Ok(res) => {
                                app.refresh_library(cx);
                                app.refresh_diff();
                                cx.notify();
                                let cols = res
                                    .get("imported_collections")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                let matched = res
                                    .get("matched_games")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                let unmatched = res
                                    .get("unmatched_games")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0);
                                let msg = match lang {
                                    UiLang::ZhCn => format!(
                                        "导入完成：{} 个分类，匹配 {} 款游戏，{} 款未匹配已归入待分类",
                                        cols, matched, unmatched
                                    ),
                                    UiLang::ZhTw => format!(
                                        "匯入完成：{} 個分類，比對 {} 款遊戲，{} 款未比對已歸入待分類",
                                        cols, matched, unmatched
                                    ),
                                    UiLang::En => format!(
                                        "Imported {} collections: {} matched games, {} moved to Uncategorized",
                                        cols, matched, unmatched
                                    ),
                                };
                                window.push_notification(Notification::success(msg), cx);
                            }
                            Err(e) => {
                                window.push_notification(Notification::error(e.to_string()), cx);
                            }
                        }
                    });
                }
            }
        })
        .detach();
    }

    pub fn open_confirm_dialog(
        &self,
        title: &'static str,
        desc: String,
        ok_label: &'static str,
        on_confirm: impl Fn(&mut SteamFolioApp, &mut Window, &mut Context<SteamFolioApp>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.ui_lang();
        let entity = cx.entity().clone();
        let cb = Arc::new(on_confirm);
        window.open_dialog(cx, move |dialog, _, _| {
            let e_ok = entity.clone();
            let cb_ok = Arc::clone(&cb);
            let e_btn = entity.clone();
            let cb_btn = Arc::clone(&cb);
            dialog
                .title(title)
                .w(px(440.0))
                .child(div().text_sm().text_color(text_color()).child(desc.clone()))
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            Button::new("dlg-confirm-cancel")
                                .secondary()
                                .small()
                                .label(lang.t("取消", "取消", "Cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dlg-confirm-ok")
                                .primary()
                                .small()
                                .label(ok_label)
                                .on_click(move |_, window, cx| {
                                    e_btn.update(cx, |this, cx| cb_btn(this, window, cx));
                                    window.close_dialog(cx);
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    e_ok.update(cx, |this, cx| cb_ok(this, window, cx));
                    true
                })
        });
    }

    pub fn open_rename_or_merge_dialog(
        &self,
        sources: Vec<String>,
        is_merge: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.ui_lang();
        let default_target = sources.first().cloned().unwrap_or_default();
        let target_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(lang.t("输入目标分类名称", "輸入目標分類名稱", "Enter target collection name"))
                .default_value(default_target)
        });
        let entity = cx.entity().clone();
        let title = if is_merge {
            format!(
                "{} {} {}",
                lang.t("合并", "合併", "Merge"),
                sources.len(),
                lang.t("个分类", "個分類", "Collections")
            )
        } else {
            lang.t("重命名分类", "重新命名分類", "Rename Collection").into()
        };
        let hint = if is_merge {
            format!("{}{}", lang.t("将合并：", "將合併：", "Merging: "), sources.join("、"))
        } else {
            format!(
                "{}{}",
                lang.t("原名称：", "原名稱：", "Original: "),
                sources.first().cloned().unwrap_or_default()
            )
        };

        let do_submit: Arc<dyn Fn(&mut Window, &mut App) -> bool> = {
            let entity = entity.clone();
            let sources = sources.clone();
            let input_read = target_input.clone();
            Arc::new(move |window: &mut Window, cx: &mut App| {
                let target = input_read.read(cx).value().trim().to_string();
                if target.is_empty() {
                    window.push_notification(
                        Notification::warning(lang.t(
                            "请输入目标分类名称",
                            "請輸入目標分類名稱",
                            "Please enter a target collection name",
                        )),
                        cx,
                    );
                    return false;
                }
                entity.update(cx, |this, cx| {
                    if is_merge {
                        let mut merges = this.config.category_merges.clone();
                        for s in &sources {
                            if s != &target {
                                merges.insert(s.clone(), target.clone());
                            }
                        }
                        this.merge_mode = false;
                        this.merge_selected.clear();
                        this.apply_config_patch(
                            json!({ "category_merges": merges }),
                            Some(&format!("已合并为「{}」", target)),
                            window,
                            cx,
                        );
                    } else if let Some(from) = sources.first() {
                        let mut renames = this.config.category_renames.clone();
                        renames.insert(from.clone(), target.clone());
                        if this.selected_collection.as_deref() == Some(from.as_str()) {
                            this.selected_collection = Some(target.clone());
                        }
                        this.apply_config_patch(
                            json!({ "category_renames": renames }),
                            Some(&format!("已重命名为「{}」", target)),
                            window,
                            cx,
                        );
                    }
                });
                true
            })
        };

        window.open_dialog(cx, move |dialog, _, _| {
            let target_input = target_input.clone();
            let submit_ok = Arc::clone(&do_submit);
            let submit_btn = Arc::clone(&do_submit);
            dialog
                .title(title.clone())
                .w(px(440.0))
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(div().text_xs().text_color(muted_color()).child(hint.clone()))
                        .child(Input::new(&target_input).small()),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            Button::new("dlg-rm-cancel")
                                .secondary()
                                .small()
                                .label(lang.t("取消", "取消", "Cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dlg-rm-ok")
                                .primary()
                                .small()
                                .label(lang.t("确定并生效", "確定並生效", "Apply"))
                                .on_click(move |_, window, cx| {
                                    if submit_btn(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| submit_ok(window, cx))
        });
    }

    /// Open the Docked Game Inspector Drawer (rendered strictly below TitleBar so it NEVER
    /// intrudes into the TitleBar or blocks App close/minimize/tab controls) and lazily fetch
    /// the exact localized `header_image` if not already cached locally.
    pub fn open_game_inspector_sheet(
        &mut self,
        app_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.all_games.iter().find(|g| g.app_id == app_id).cloned() else {
            return;
        };
        let lang = self.ui_lang();
        self.game_context_menu = None;
        self.inspected_app_id = Some(app_id);
        self.inspector_selected_existing.clear();
        self.inspector_add_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.set_placeholder(
                lang.t(
                    "输入自定义分类名，如：年度最爱",
                    "輸入自訂分類名稱，如：年度最愛",
                    "Enter custom category name, e.g. Favorites",
                ),
                window,
                cx,
            );
        });
        self.inspector_existing_search_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.set_placeholder(
                lang.t(
                    "搜索现有分类（点击可多选，点右侧 + 可直接加入）...",
                    "搜尋現有分類（點擊可多選，點右側 + 可直接加入）...",
                    "Filter existing collections (click to multi-select, + to add now)...",
                ),
                window,
                cx,
            );
        });
        let cur_override = self
            .config
            .sort_names
            .custom_overrides
            .get(&app_id.to_string())
            .cloned()
            .unwrap_or_default();
        self.inspector_sort_override_input.update(cx, |st, cx| {
            st.set_value(cur_override, window, cx);
            st.set_placeholder(
                lang.t(
                    "输入该游戏的自定义排序名...",
                    "輸入該遊戲的自訂排序名稱...",
                    "Enter custom sort name...",
                ),
                window,
                cx,
            );
        });

        // If exact-language `header_image` isn't cached locally yet, fetch it lazily on demand!
        if !game.is_non_steam && app_id < 0x8000_0000 {
            let has_exact_header = self
                .game_image_cache
                .get(&app_id)
                .map(|imgs| imgs.header_image_exact)
                .unwrap_or(false);
            if !has_exact_header {
                let meta_url = (!game.header_image.is_empty()).then(|| game.header_image.clone());
                self.spawn_fetch_artwork_items(vec![(app_id, meta_url)], true, cx);
            }
        }
        cx.notify();
    }

    /// Add a game directly to one or more existing (or custom) collections.
    pub fn add_game_to_collections(
        &mut self,
        app_id: u64,
        targets: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            return;
        }
        let lang = self.ui_lang();
        let key = app_id.to_string();
        let mut ma = self.config.manual_add.clone();
        let mut me = self.config.manual_exclude.clone();
        let add_list = ma.entry(key.clone()).or_default();
        for cname in targets {
            let c = cname.trim();
            if c.is_empty() {
                continue;
            }
            if !add_list.iter().any(|x| x == c) {
                add_list.push(c.to_string());
            }
            if let Some(ex) = me.get_mut(&key) {
                ex.retain(|x| x != c);
            }
            self.inspector_selected_existing.remove(c);
        }
        let msg = if targets.len() == 1 {
            match lang {
                UiLang::ZhCn => format!("已添加到「{}」", targets[0]),
                UiLang::ZhTw => format!("已新增至「{}」", targets[0]),
                UiLang::En => format!("Added to \"{}\"", targets[0]),
            }
        } else {
            match lang {
                UiLang::ZhCn => format!("已添加到 {} 个现有分类", targets.len()),
                UiLang::ZhTw => format!("已新增至 {} 個現有分類", targets.len()),
                UiLang::En => format!("Added to {} existing collections", targets.len()),
            }
        };
        self.apply_config_patch(
            json!({"manual_add": ma, "manual_exclude": me}),
            Some(&msg),
            window,
            cx,
        );
    }

    /// Move a game into one or more target collections:
    /// - If `source_collection == Some(src)`: removes the game from `src` and adds it to `targets`.
    /// - If `source_collection == None` (from All Games): excludes all previously assigned
    ///   collections not in `targets` and assigns only `targets`.
    pub fn move_game_to_collections(
        &mut self,
        app_id: u64,
        source_collection: Option<&str>,
        targets: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            return;
        }
        let lang = self.ui_lang();
        let key = app_id.to_string();
        let mut ma = self.config.manual_add.clone();
        let mut me = self.config.manual_exclude.clone();
        let target_set: HashSet<&str> = targets.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if target_set.is_empty() {
            return;
        }

        if let Some(src) = source_collection {
            if !target_set.contains(src) {
                let ex_list = me.entry(key.clone()).or_default();
                if !ex_list.iter().any(|x| x == src) {
                    ex_list.push(src.to_string());
                }
                if let Some(ad) = ma.get_mut(&key) {
                    ad.retain(|x| x != src);
                }
            }
        } else {
            let current_assigned: Vec<String> = self
                .all_games
                .iter()
                .find(|g| g.app_id == app_id)
                .map(|g| g.assigned_categories.clone())
                .unwrap_or_default();
            let ex_list = me.entry(key.clone()).or_default();
            for old_cat in current_assigned {
                if !target_set.contains(old_cat.as_str()) && !ex_list.contains(&old_cat) {
                    ex_list.push(old_cat);
                }
            }
            if let Some(ad) = ma.get_mut(&key) {
                ad.retain(|x| target_set.contains(x.as_str()));
            }
        }

        let add_list = ma.entry(key.clone()).or_default();
        for cname in targets {
            let c = cname.trim();
            if c.is_empty() {
                continue;
            }
            if !add_list.iter().any(|x| x == c) {
                add_list.push(c.to_string());
            }
            if let Some(ex) = me.get_mut(&key) {
                ex.retain(|x| x != c);
            }
            self.inspector_selected_existing.remove(c);
        }

        let msg = if let Some(src) = source_collection {
            if targets.len() == 1 {
                match lang {
                    UiLang::ZhCn => format!("已从「{}」移动到「{}」", src, targets[0]),
                    UiLang::ZhTw => format!("已從「{}」移動至「{}」", src, targets[0]),
                    UiLang::En => format!("Moved from \"{}\" to \"{}\"", src, targets[0]),
                }
            } else {
                match lang {
                    UiLang::ZhCn => format!("已从「{}」移动到 {} 个分类", src, targets.len()),
                    UiLang::ZhTw => format!("已從「{}」移動至 {} 個分類", src, targets.len()),
                    UiLang::En => format!("Moved from \"{}\" to {} collections", src, targets.len()),
                }
            }
        } else if targets.len() == 1 {
            match lang {
                UiLang::ZhCn => format!("已移动到「{}」", targets[0]),
                UiLang::ZhTw => format!("已移動至「{}」", targets[0]),
                UiLang::En => format!("Moved to \"{}\"", targets[0]),
            }
        } else {
            match lang {
                UiLang::ZhCn => format!("已移动到 {} 个分类", targets.len()),
                UiLang::ZhTw => format!("已移動至 {} 個分類", targets.len()),
                UiLang::En => format!("Moved to {} collections", targets.len()),
            }
        };

        self.apply_config_patch(
            json!({"manual_add": ma, "manual_exclude": me}),
            Some(&msg),
            window,
            cx,
        );
    }

    /// Remove a game from a single collection (`manual_exclude` + strip from `manual_add`).
    pub fn remove_game_from_collection(
        &mut self,
        app_id: u64,
        collection: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.ui_lang();
        let key = app_id.to_string();
        let mut ma = self.config.manual_add.clone();
        let mut me = self.config.manual_exclude.clone();
        let ex_list = me.entry(key.clone()).or_default();
        if !ex_list.iter().any(|x| x == collection) {
            ex_list.push(collection.to_string());
        }
        if let Some(ad) = ma.get_mut(&key) {
            ad.retain(|x| x != collection);
        }
        self.inspector_selected_existing.remove(collection);
        let msg = match lang {
            UiLang::ZhCn => format!("已从「{}」移除该游戏", collection),
            UiLang::ZhTw => format!("已從「{}」移除該遊戲", collection),
            UiLang::En => format!("Removed from \"{}\"", collection),
        };
        self.apply_config_patch(
            json!({"manual_add": ma, "manual_exclude": me}),
            Some(&msg),
            window,
            cx,
        );
    }

    /// Open a sleek searchable dialog to Add or Move a game into one or more existing collections.
    pub fn open_game_collection_picker_dialog(
        &mut self,
        app_id: u64,
        mode: CollectionPickMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.all_games.iter().find(|g| g.app_id == app_id).cloned() else {
            return;
        };
        self.game_context_menu = None;
        self.picker_selected_collections.clear();

        let lang = self.ui_lang();
        let game_title = game.display_name_for(&self.config.language);
        let query_inp = cx.new(|cx| {
            InputState::new(window, cx).placeholder(lang.t(
                "搜索现有分类名...",
                "搜尋現有分類名稱...",
                "Search existing collections...",
            ))
        });
        query_inp.focus_handle(cx).focus(window, cx);
        let entity = cx.entity().clone();

        let dialog_title = match &mode {
            CollectionPickMode::Add => format!(
                "{} · {}",
                lang.t("添加到现有分类", "新增至現有分類", "Add to Existing Collection"),
                game_title
            ),
            CollectionPickMode::Move { .. } => format!(
                "{} · {}",
                lang.t("移动到现有分类", "移動至現有分類", "Move to Existing Collection"),
                game_title
            ),
        };

        window.open_dialog(cx, move |dialog, _window, cx| {
            let entity = entity.clone();
            let query_inp = query_inp.clone();
            let mode = mode.clone();
            let q = crate::zh_conv::fold_search_text(query_inp.read(cx).value().trim());

            let app = entity.read(cx);
            let live_lang = app.ui_lang();
            let assigned_set: HashSet<String> = app
                .all_games
                .iter()
                .find(|g| g.app_id == app_id)
                .map(|g| g.assigned_categories.iter().cloned().collect())
                .unwrap_or_default();
            let excluded_set: HashSet<String> = app
                .config
                .manual_exclude
                .get(&app_id.to_string())
                .map(|v| v.iter().cloned().collect())
                .unwrap_or_default();

            let is_move = matches!(mode, CollectionPickMode::Move { .. });
            let source_col = match &mode {
                CollectionPickMode::Move { source_collection } => source_collection.clone(),
                CollectionPickMode::Add => None,
            };

            let candidates: Vec<(String, usize, bool, bool, bool)> = app
                .all_collections
                .iter()
                .filter(|c| match &mode {
                    CollectionPickMode::Add => !assigned_set.contains(&c.name),
                    CollectionPickMode::Move {
                        source_collection: Some(src),
                    } => c.name != *src,
                    CollectionPickMode::Move {
                        source_collection: None,
                    } => true,
                })
                .filter(|c| {
                    q.is_empty()
                        || crate::zh_conv::fold_search_text(&c.name).contains(&q)
                        || c.dimension.to_lowercase().contains(&q)
                })
                .map(|c| {
                    let is_sel = app.picker_selected_collections.contains(&c.name);
                    let is_cur = assigned_set.contains(&c.name);
                    let was_ex = excluded_set.contains(&c.name);
                    (c.name.clone(), c.app_ids.len(), is_sel, is_cur, was_ex)
                })
                .collect();

            let selected_valid: Vec<String> = app
                .all_collections
                .iter()
                .filter(|c| app.picker_selected_collections.contains(&c.name))
                .filter(|c| match &mode {
                    CollectionPickMode::Add => !assigned_set.contains(&c.name),
                    CollectionPickMode::Move {
                        source_collection: Some(src),
                    } => c.name != *src,
                    CollectionPickMode::Move {
                        source_collection: None,
                    } => true,
                })
                .map(|c| c.name.clone())
                .collect();
            let selected_cnt = selected_valid.len();
            let has_any_cols = !app.all_collections.is_empty();

            let subtitle = match &mode {
                CollectionPickMode::Add => live_lang
                    .t(
                        "勾选 1 个或多个目标分类后点确认，或直接点右侧 + 立即加入",
                        "勾選 1 個或多個目標分類後點確認，或直接點右側 + 立即加入",
                        "Select one or more collections and confirm, or click + to add immediately",
                    )
                    .to_string(),
                CollectionPickMode::Move {
                    source_collection: Some(src),
                } => match live_lang {
                    UiLang::ZhCn => format!("将从「{}」移出，并加入所选目标分类（点右侧 → 可直接移动）", src),
                    UiLang::ZhTw => format!("將從「{}」移出，並加入所選目標分類（點右側 → 可直接移動）", src),
                    UiLang::En => format!("Removes from \"{}\" and moves into selected target(s) (or click → directly)", src),
                },
                CollectionPickMode::Move {
                    source_collection: None,
                } => match live_lang {
                    UiLang::ZhCn => format!(
                        "将移出当前已分配的其他分类（共 {} 项），仅归入所选目标分类",
                        assigned_set.len()
                    ),
                    UiLang::ZhTw => format!(
                        "將移出目前已分配的其他分類（共 {} 項），僅歸入所選目標分類",
                        assigned_set.len()
                    ),
                    UiLang::En => format!(
                        "Replaces current {} assigned collection(s) with selected target(s)",
                        assigned_set.len()
                    ),
                },
            };

            let e_confirm = entity.clone();
            let mode_confirm = mode.clone();
            let targets_confirm = selected_valid.clone();

            dialog
                .title(dialog_title.clone())
                .w(px(500.0))
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_color())
                                .child(subtitle),
                        )
                        .child(Input::new(&query_inp).small().cleanable(true))
                        .child(
                            recessed_well()
                                .p(px(6.0))
                                .max_h(px(300.0))
                                .overflow_y_scrollbar()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(if candidates.is_empty() {
                                    div()
                                        .px(px(8.0))
                                        .py(px(16.0))
                                        .text_xs()
                                        .text_color(subtle_color())
                                        .child(if !has_any_cols {
                                            live_lang.t(
                                                "暂无现有分类，请先执行扫描",
                                                "暫無現有分類，請先執行掃描",
                                                "No existing collections yet",
                                            )
                                        } else {
                                            live_lang.t(
                                                "没有可选的匹配分类",
                                                "沒有可選的符合分類",
                                                "No matching collections available",
                                            )
                                        })
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .gap(px(3.0))
                                        .children(candidates.into_iter().enumerate().map(
                                            |(idx, (cname, cnt, is_sel, is_cur, was_ex))| {
                                                let e_tog = entity.clone();
                                                let e_quick = entity.clone();
                                                let name_tog = cname.clone();
                                                let name_quick = cname.clone();
                                                let src_quick = source_col.clone();
                                                h_flex()
                                                    .id(("pick-col-row", idx))
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .px(px(8.0))
                                                    .py(px(6.0))
                                                    .rounded(RADIUS_SM)
                                                    .cursor_pointer()
                                                    .border_1()
                                                    .border_color(if is_sel {
                                                        accent_border()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .bg(if is_sel {
                                                        accent_tint()
                                                    } else {
                                                        rgba(0x070b1378).into()
                                                    })
                                                    .hover(|s| {
                                                        s.bg(if is_sel {
                                                            accent_tint()
                                                        } else {
                                                            rgba(0x162238a8).into()
                                                        })
                                                    })
                                                    .on_click(move |_, _, cx| {
                                                        e_tog.update(cx, |this, cx| {
                                                            if !this
                                                                .picker_selected_collections
                                                                .remove(&name_tog)
                                                            {
                                                                this.picker_selected_collections
                                                                    .insert(name_tog.clone());
                                                            }
                                                            cx.notify();
                                                        });
                                                    })
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .items_center()
                                                            .gap(px(8.0))
                                                            .child(if is_sel {
                                                                svg_icon(
                                                                    IconName::CircleCheck,
                                                                    14.0,
                                                                    accent_color(),
                                                                )
                                                                .into_any_element()
                                                            } else {
                                                                div()
                                                                    .w(px(13.0))
                                                                    .h(px(13.0))
                                                                    .flex_shrink_0()
                                                                    .rounded(px(3.0))
                                                                    .border_1()
                                                                    .border_color(subtle_color())
                                                                    .into_any_element()
                                                            })
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .text_xs()
                                                                    .font_weight(if is_sel {
                                                                        FontWeight::MEDIUM
                                                                    } else {
                                                                        FontWeight::NORMAL
                                                                    })
                                                                    .text_color(if is_sel {
                                                                        text_bright()
                                                                    } else {
                                                                        text_color()
                                                                    })
                                                                    .truncate()
                                                                    .child(cname),
                                                            )
                                                            .when(is_cur, |el| {
                                                                el.child(pill(
                                                                    live_lang.t("当前", "目前", "Current"),
                                                                    PillTone::Accent,
                                                                ))
                                                            })
                                                            .when(was_ex && !is_cur, |el| {
                                                                el.child(pill(
                                                                    live_lang.t("曾排除", "曾排除", "Excluded"),
                                                                    PillTone::Warn,
                                                                ))
                                                            }),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .flex_shrink_0()
                                                            .items_center()
                                                            .gap(px(5.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(subtle_color())
                                                                    .child(cnt.to_string()),
                                                            )
                                                            .child(
                                                                Button::new(("pick-col-q", idx))
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .icon(if is_move {
                                                                        IconName::ArrowRight
                                                                    } else {
                                                                        IconName::Plus
                                                                    })
                                                                    .on_click(move |_, window, cx| {
                                                                        cx.stop_propagation();
                                                                        let target = vec![name_quick.clone()];
                                                                        e_quick.update(cx, |this, cx| {
                                                                            this.picker_selected_collections.clear();
                                                                            if is_move {
                                                                                this.move_game_to_collections(
                                                                                    app_id,
                                                                                    src_quick.as_deref(),
                                                                                    &target,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            } else {
                                                                                this.add_game_to_collections(
                                                                                    app_id,
                                                                                    &target,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            }
                                                                        });
                                                                        window.close_dialog(cx);
                                                                    }),
                                                            ),
                                                    )
                                            },
                                        ))
                                        .into_any_element()
                                }),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .pt(px(4.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_color())
                                        .child(match live_lang {
                                            UiLang::ZhCn => format!("已选 {} 个分类", selected_cnt),
                                            UiLang::ZhTw => format!("已選 {} 個分類", selected_cnt),
                                            UiLang::En => format!("{} selected", selected_cnt),
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .child(
                                            Button::new("pick-col-cancel")
                                                .ghost()
                                                .small()
                                                .label(live_lang.t("取消", "取消", "Cancel"))
                                                .on_click(|_, window, cx| {
                                                    window.close_dialog(cx);
                                                }),
                                        )
                                        .child(
                                            Button::new("pick-col-ok")
                                                .primary()
                                                .small()
                                                .disabled(selected_cnt == 0)
                                                .icon(if is_move {
                                                    IconName::ArrowRight
                                                } else {
                                                    IconName::Plus
                                                })
                                                .label(if is_move {
                                                    match live_lang {
                                                        UiLang::ZhCn => format!("确认移动 ({})", selected_cnt),
                                                        UiLang::ZhTw => format!("確認移動 ({})", selected_cnt),
                                                        UiLang::En => format!("Move ({})", selected_cnt),
                                                    }
                                                } else {
                                                    match live_lang {
                                                        UiLang::ZhCn => format!("确认添加 ({})", selected_cnt),
                                                        UiLang::ZhTw => format!("確認新增 ({})", selected_cnt),
                                                        UiLang::En => format!("Add ({})", selected_cnt),
                                                    }
                                                })
                                                .on_click(move |_, window, cx| {
                                                    if targets_confirm.is_empty() {
                                                        return;
                                                    }
                                                    let targets = targets_confirm.clone();
                                                    let m = mode_confirm.clone();
                                                    e_confirm.update(cx, |this, cx| {
                                                        this.picker_selected_collections.clear();
                                                        match m {
                                                            CollectionPickMode::Add => {
                                                                this.add_game_to_collections(
                                                                    app_id, &targets, window, cx,
                                                                );
                                                            }
                                                            CollectionPickMode::Move {
                                                                source_collection,
                                                            } => {
                                                                this.move_game_to_collections(
                                                                    app_id,
                                                                    source_collection.as_deref(),
                                                                    &targets,
                                                                    window,
                                                                    cx,
                                                                );
                                                            }
                                                        }
                                                    });
                                                    window.close_dialog(cx);
                                                }),
                                        ),
                                ),
                        ),
                )
        });
    }

    /// Floating Obsidian Right-Click Context Menu for game rows in the Library list.
    fn render_game_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let menu = self.game_context_menu.as_ref()?;
        let app_id = menu.app_id;
        let game = self.all_games.iter().find(|g| g.app_id == app_id)?;
        let lang = self.ui_lang();
        let display_name = game.display_name_for(&self.config.language);
        let is_steam_game = !game.is_non_steam && app_id < 0x8000_0000;

        let current_col = self.selected_collection.clone();
        let in_current_col = current_col
            .as_ref()
            .map(|c| game.assigned_categories.iter().any(|x| x == c))
            .unwrap_or(false);

        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let menu_w = 256.0f32;
        let menu_h = if in_current_col { 268.0f32 } else { 236.0f32 };
        let raw_x: f32 = menu.position.x.into();
        let raw_y: f32 = menu.position.y.into();
        let x = raw_x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));
        let y = raw_y.clamp(48.0, (vp_h - menu_h - 8.0).max(48.0));

        let move_label: SharedString = if let Some(src) = &current_col {
            if in_current_col {
                match lang {
                    UiLang::ZhCn => "从当前分类移动到...".into(),
                    UiLang::ZhTw => "從目前分類移動至...".into(),
                    UiLang::En => "Move from Current Collection...".into(),
                }
            } else {
                let _ = src;
                lang.t("移动到现有分类...", "移動至現有分類...", "Move to Existing Collection...")
                    .into()
            }
        } else {
            lang.t("移动到现有分类...", "移動至現有分類...", "Move to Existing Collection...")
                .into()
        };

        let move_source = if in_current_col {
            current_col.clone()
        } else {
            None
        };
        let remove_source = current_col.clone();

        let menu_row = |id: &'static str, icon: IconName, label: SharedString, danger: bool| {
            h_flex()
                .id(id)
                .w_full()
                .items_center()
                .gap(px(9.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(RADIUS_SM)
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(if danger { danger_color() } else { text_color() })
                .hover(move |s| {
                    if danger {
                        s.bg(danger_hover_tint()).text_color(danger_color())
                    } else {
                        s.bg(accent_hover_tint()).text_color(text_bright())
                    }
                })
                .child(svg_icon(
                    icon,
                    14.0,
                    if danger { danger_color() } else { muted_color() },
                ))
                .child(div().flex_1().min_w_0().truncate().child(label))
        };

        Some(
            div()
                .id("game-ctx-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.game_context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.game_context_menu = None;
                        cx.notify();
                    }),
                )
                .child(
                    v_flex()
                        .id("game-ctx-card")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(menu_w))
                        .p(px(6.0))
                        .gap(px(2.0))
                        .rounded(RADIUS_MD)
                        .bg(elevated_color())
                        .border_1()
                        .border_color(accent_border())
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        // Compact Game Header
                        .child(
                            v_flex()
                                .px(px(10.0))
                                .py(px(6.0))
                                .mb(px(2.0))
                                .border_b_1()
                                .border_color(hairline())
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(text_bright())
                                        .truncate()
                                        .child(display_name),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(subtle_color())
                                        .child(format!("AppID {}", app_id)),
                                ),
                        )
                        // Add to Existing Collection...
                        .child(
                            menu_row(
                                "ctx-add-existing",
                                IconName::Plus,
                                lang.t(
                                    "添加到现有分类...",
                                    "新增至現有分類...",
                                    "Add to Existing Collection...",
                                )
                                .into(),
                                false,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_game_collection_picker_dialog(
                                    app_id,
                                    CollectionPickMode::Add,
                                    window,
                                    cx,
                                );
                            })),
                        )
                        // Move to Existing Collection...
                        .child(
                            menu_row(
                                "ctx-move-existing",
                                IconName::ArrowRight,
                                move_label,
                                false,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_game_collection_picker_dialog(
                                    app_id,
                                    CollectionPickMode::Move {
                                        source_collection: move_source.clone(),
                                    },
                                    window,
                                    cx,
                                );
                            })),
                        )
                        // Remove from current collection (when viewing a specific collection)
                        .when(in_current_col, |el| {
                            let src = remove_source.unwrap_or_default();
                            el.child(
                                menu_row(
                                    "ctx-remove-current",
                                    IconName::Minus,
                                    lang.t(
                                        "从当前分类移除",
                                        "從目前分類移除",
                                        "Remove from Current Collection",
                                    )
                                    .into(),
                                    true,
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.game_context_menu = None;
                                    this.remove_game_from_collection(app_id, &src, window, cx);
                                })),
                            )
                        })
                        .child(div().h(px(1.0)).my(px(3.0)).bg(hairline()))
                        // Inspect Details
                        .child(
                            menu_row(
                                "ctx-inspect",
                                IconName::Inspector,
                                lang.t(
                                    "查看详情与归类依据",
                                    "檢視詳情與歸類依據",
                                    "Inspect Details",
                                )
                                .into(),
                                false,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.game_context_menu = None;
                                this.open_game_inspector_sheet(app_id, window, cx);
                            })),
                        )
                        // Copy AppID
                        .child(
                            menu_row(
                                "ctx-copy-appid",
                                IconName::Copy,
                                lang.t("复制 AppID", "複製 AppID", "Copy AppID").into(),
                                false,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.game_context_menu = None;
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    app_id.to_string(),
                                ));
                                window.push_notification(
                                    Notification::success(match lang {
                                        UiLang::ZhCn => format!("已复制 AppID {}", app_id),
                                        UiLang::ZhTw => format!("已複製 AppID {}", app_id),
                                        UiLang::En => format!("Copied AppID {}", app_id),
                                    }),
                                    cx,
                                );
                                cx.notify();
                            })),
                        )
                        // View in Steam
                        .when(is_steam_game, |el| {
                            el.child(
                                menu_row(
                                    "ctx-open-steam",
                                    IconName::Play,
                                    lang.t("在 Steam 查看", "在 Steam 檢視", "View in Steam")
                                        .into(),
                                    false,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.game_context_menu = None;
                                    let _ = open::that(format!(
                                        "steam://nav/games/details/{}",
                                        app_id
                                    ));
                                    cx.notify();
                                })),
                            )
                        }),
                ),
        )
    }

    /// Docked Slide-Over Game Inspector Drawer mounted inside the main content area
    /// (flush below the 46px TitleBar and above the 26px StatusBar).
    fn render_inspector_drawer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let app_id = self.inspected_app_id?;
        let live_game = self.all_games.iter().find(|g| g.app_id == app_id)?;
        let live_lang = self.ui_lang();
        let lang_code = self.config.language.as_str();
        let reasons = self.service.explain_game(app_id);

        // Inspector Hero Banner strictly prefers localized `header_image` (460x215),
        // only falling back to `small_capsule` if no header image exists locally!
        let cover_path = self
            .game_image_cache
            .get(&app_id)
            .and_then(|imgs| imgs.header_image.as_ref().or(imgs.small_capsule.as_ref()))
            .cloned();

        let display_name = live_game.display_name_for(lang_code);
        let orig_name = if !live_game.name.is_empty() && live_game.name != display_name {
            Some(live_game.name.clone())
        } else {
            None
        };
        let hrs = if live_game.playtime_minutes > 0 {
            format!(
                "{:.1} {}",
                live_game.playtime_minutes as f64 / 60.0,
                live_lang.t("小时", "小時", "hrs")
            )
        } else {
            live_lang.t("尚未游玩", "尚未遊玩", "Unplayed").into()
        };
        let dev_str = if live_game.developers.is_empty() {
            live_lang.t("未知开发商", "未知開發商", "Unknown Developer").into()
        } else {
            live_game.developers.join(" / ")
        };
        let tags_preview: Vec<String> = live_game.tags.keys().take(10).cloned().collect();
        let sources_preview: Vec<String> = live_game.sources.clone();

        // Exact 460:215 Steam `header_image` hero proportion (~2.14:1 inside 438px drawer body)
        let hero = div()
            .relative()
            .w_full()
            .h(px(200.0))
            .flex_shrink_0()
            .rounded(RADIUS_MD)
            .overflow_hidden()
            .border_1()
            .border_color(hairline())
            .child(if let Some(p) = cover_path {
                img(p)
                    .image_cache(&self.cover_cache)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .bg(deterministic_cover_gradient(app_id))
                    .into_any_element()
            })
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.0,
                linear_color_stop(rgba(0x080c141c), 0.0),
                linear_color_stop(rgba(0x080c14f2), 1.0),
            )))
            .child(
                v_flex()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .p(px(14.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(text_bright())
                            .truncate()
                            .child(display_name.clone()),
                    )
                    .when_some(orig_name, |el, o| {
                        el.child(div().text_xs().text_color(muted_color()).truncate().child(o))
                    })
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .pt(px(2.0))
                            // Clickable AppID + inline Copy icon right on the hero badge!
                            .child(
                                h_flex()
                                    .id("ins-copy-appid-pill")
                                    .items_center()
                                    .gap(px(4.0))
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(RADIUS_SM)
                                    .bg(rgba(0x94a3b820))
                                    .border_1()
                                    .border_color(rgba(0x94a3b840))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(accent_tint()).border_color(accent_border())
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(live_lang.t(
                                            "点击复制 AppID",
                                            "點擊複製 AppID",
                                            "Click to copy AppID",
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(text_bright())
                                            .child(format!("AppID {}", app_id)),
                                    )
                                    .child(svg_icon(IconName::Copy, 11.0, muted_color()))
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            app_id.to_string(),
                                        ));
                                        window.push_notification(
                                            Notification::success(format!(
                                                "{} {}",
                                                live_lang.t("已复制 AppID", "已複製 AppID", "Copied AppID"),
                                                app_id
                                            )),
                                            cx,
                                        );
                                    }),
                            )
                            .child(pill(hrs, PillTone::Ok))
                            .when_some(live_game.release_year, |el, yr| {
                                el.child(pill(yr.to_string(), PillTone::Muted))
                            })
                            .when_some(live_game.review_positive_pct, |el, pct| {
                                el.child(pill(
                                    format!(
                                        "{} {:.0}%",
                                        live_lang.t("好评", "好評", "Positive"),
                                        pct
                                    ),
                                    PillTone::Accent,
                                ))
                            }),
                    ),
            );

        let last_played_str = format_last_played_date(live_game.last_played);
        let recent_2w_str = if live_game.playtime_2weeks_minutes > 0 {
            Some(match live_lang {
                UiLang::ZhCn => format!(
                    "近两周 {:.1} 小时",
                    live_game.playtime_2weeks_minutes as f64 / 60.0
                ),
                UiLang::ZhTw => format!(
                    "近兩週 {:.1} 小時",
                    live_game.playtime_2weeks_minutes as f64 / 60.0
                ),
                UiLang::En => format!(
                    "Past 2w: {:.1}h",
                    live_game.playtime_2weeks_minutes as f64 / 60.0
                ),
            })
        } else {
            None
        };

        let entity = cx.entity().clone();
        let e_add = entity.clone();
        let e_batch_add = entity.clone();
        let e_clear_sel = entity.clone();
        let inp_add = self.inspector_add_input.clone();
        let e_reset = entity.clone();

        // Compute available existing collections (excluding ones already assigned to this game)
        let app_key = app_id.to_string();
        let assigned_set: HashSet<&str> = live_game
            .assigned_categories
            .iter()
            .map(|s| s.as_str())
            .collect();
        let excluded_set: HashSet<&str> = self
            .config
            .manual_exclude
            .get(&app_key)
            .map(|v| v.iter().map(|s| s.as_str()).collect())
            .unwrap_or_default();
        let existing_query = crate::zh_conv::fold_search_text(
            self.inspector_existing_search_input.read(cx).value().trim(),
        );
        let total_unassigned_existing = self
            .all_collections
            .iter()
            .filter(|c| !assigned_set.contains(c.name.as_str()))
            .count();
        let available_existing: Vec<(String, usize, bool, bool)> = self
            .all_collections
            .iter()
            .filter(|c| !assigned_set.contains(c.name.as_str()))
            .filter(|c| {
                existing_query.is_empty()
                    || crate::zh_conv::fold_search_text(&c.name).contains(&existing_query)
                    || c.dimension.to_lowercase().contains(&existing_query)
            })
            .map(|c| {
                let is_sel = self.inspector_selected_existing.contains(&c.name);
                let was_ex = excluded_set.contains(c.name.as_str());
                (c.name.clone(), c.app_ids.len(), is_sel, was_ex)
            })
            .collect();
        let selected_existing_valid: Vec<String> = self
            .all_collections
            .iter()
            .filter(|c| {
                !assigned_set.contains(c.name.as_str())
                    && self.inspector_selected_existing.contains(&c.name)
            })
            .map(|c| c.name.clone())
            .collect();
        let selected_existing_count = selected_existing_valid.len();
        let has_any_collections = !self.all_collections.is_empty();

        Some(
            h_flex()
                .id("inspector-backdrop-host")
                .absolute()
                .inset_0()
                .occlude()
                // Click dimmed scrim outside drawer to dismiss
                .child(
                    div()
                        .id("inspector-scrim")
                        .flex_1()
                        .h_full()
                        .bg(rgba(0x04070d94))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.inspected_app_id = None;
                                cx.notify();
                            }),
                        ),
                )
                // Docked Obsidian Right Panel (flush below TitleBar, zero intrusion!)
                .child(
                    v_flex()
                        .id("inspector-drawer-panel")
                        .w(px(476.0))
                        .h_full()
                        .flex_shrink_0()
                        .bg(rgb(theme::PANEL_HEX))
                        .border_l_1()
                        .border_color(hairline())
                        .shadow_xl()
                        // Drawer Header
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .px(px(16.0))
                                .py(px(11.0))
                                .border_b_1()
                                .border_color(hairline())
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(svg_icon(IconName::Inspector, 15.0, accent_color()))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(text_bright())
                                                .child(format!(
                                                    "{} · #{}",
                                                    live_lang.t(
                                                        "游戏详情与归类依据",
                                                        "遊戲詳情與歸類依據",
                                                        "Game Inspector"
                                                    ),
                                                    app_id
                                                )),
                                        ),
                                )
                                .child(
                                    Button::new("ins-close-btn")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.inspected_app_id = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        // Scrollable Body
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h_0()
                                .p(px(16.0))
                                .gap(px(14.0))
                                .overflow_y_scrollbar()
                                .child(hero)
                                .when(last_played_str.is_some() || recent_2w_str.is_some(), |el| {
                                    el.child(
                                        recessed_well()
                                            .px(px(11.0))
                                            .py(px(6.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted_color())
                                                            .child(live_lang.t(
                                                                "上次游玩",
                                                                "上次遊玩",
                                                                "Last Played",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(text_bright())
                                                            .child(
                                                                last_played_str
                                                                    .clone()
                                                                    .unwrap_or_else(|| "—".into()),
                                                            ),
                                                    ),
                                            )
                                            .when_some(recent_2w_str.clone(), |row, r2w| {
                                                row.child(pill(r2w, PillTone::Accent))
                                            }),
                                    )
                                })
                                // Quick Links: Open in Steam | Store Page | SteamDB
                                .child(
                                    h_flex()
                                        .gap(px(7.0))
                                        .child(
                                            Button::new("ins-open-steam")
                                                .secondary()
                                                .small()
                                                .flex_1()
                                                .icon(IconName::Play)
                                                .label(live_lang.t("在 Steam 查看", "在 Steam 檢視", "Open in Steam"))
                                                .on_click(move |_, _, _| {
                                                    let _ = open::that(format!(
                                                        "steam://nav/games/details/{}",
                                                        app_id
                                                    ));
                                                }),
                                        )
                                        .child(
                                            Button::new("ins-open-store")
                                                .secondary()
                                                .small()
                                                .flex_1()
                                                .icon(IconName::ExternalLink)
                                                .label(live_lang.t("商店页", "商店頁", "Store Page"))
                                                .on_click(move |_, _, _| {
                                                    let _ = open::that(format!(
                                                        "https://store.steampowered.com/app/{}",
                                                        app_id
                                                    ));
                                                }),
                                        )
                                        .child(
                                            Button::new("ins-open-steamdb")
                                                .secondary()
                                                .small()
                                                .flex_1()
                                                .icon(IconName::Globe)
                                                .label("SteamDB")
                                                .on_click(move |_, _, _| {
                                                    let _ = open::that(format!(
                                                        "https://steamdb.info/app/{}/",
                                                        app_id
                                                    ));
                                                }),
                                        ),
                                )
                                // Explainable Classification Reasons List (computed on-demand in < 0.08ms!)
                                .child(
                                    v_flex()
                                        .gap(px(7.0))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(text_bright())
                                                        .child(format!(
                                                            "{} ({})",
                                                            live_lang.t(
                                                                "归类结果与判定依据",
                                                                "歸類結果與判定依據",
                                                                "Assigned Categories & Reasons"
                                                            ),
                                                            live_game.assigned_categories.len()
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_color())
                                                        .child(live_lang.t(
                                                            "点击右侧 × 可单独排除",
                                                            "點擊右側 × 可單獨排除",
                                                            "Click × to exclude",
                                                        )),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .gap(px(5.0))
                                                .children(
                                                    live_game
                                                        .assigned_categories
                                                        .iter()
                                                        .enumerate()
                                                        .map(|(i, cat)| {
                                                            let reason = reasons
                                                                .get(cat)
                                                                .cloned()
                                                                .unwrap_or_else(|| {
                                                                    live_lang
                                                                        .t(
                                                                            "按当前规则自动归入",
                                                                            "按目前規則自動歸入",
                                                                            "Matched by active rule",
                                                                        )
                                                                        .into()
                                                                });
                                                            let e_ex = entity.clone();
                                                            let cat_c = cat.clone();
                                                            h_flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(8.0))
                                                                .px(px(10.0))
                                                                .py(px(7.0))
                                                                .rounded(RADIUS_MD)
                                                                .bg(rgba(0x070b13b8))
                                                                .border_1()
                                                                .border_color(hairline())
                                                                .child(
                                                                    v_flex()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .gap(px(3.0))
                                                                        .child(h_flex().child(pill(
                                                                            cat.clone(),
                                                                            dim_pill_tone(cat),
                                                                        )))
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .text_color(muted_color())
                                                                                .child(reason),
                                                                        ),
                                                                )
                                                                .child(
                                                                    Button::new(("ins-ex", i))
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .icon(IconName::Close)
                                                                        .on_click(move |_, window, cx| {
                                                                            e_ex.update(cx, |this, cx| {
                                                                                let key = app_id.to_string();
                                                                                let mut ma = this.config.manual_add.clone();
                                                                                let mut me = this.config.manual_exclude.clone();
                                                                                let list = me.entry(key.clone()).or_default();
                                                                                if !list.contains(&cat_c) {
                                                                                    list.push(cat_c.clone());
                                                                                }
                                                                                if let Some(ad) = ma.get_mut(&key) {
                                                                                    ad.retain(|x| x != &cat_c);
                                                                                }
                                                                                this.inspector_selected_existing.remove(&cat_c);
                                                                                let msg = match live_lang {
                                                                                    UiLang::ZhCn => format!("已从该游戏排除「{}」", cat_c),
                                                                                    UiLang::ZhTw => format!("已從該遊戲排除「{}」", cat_c),
                                                                                    UiLang::En => format!("Excluded from \"{}\"", cat_c),
                                                                                };
                                                                                this.apply_config_patch(
                                                                                    json!({"manual_add": ma, "manual_exclude": me}),
                                                                                    Some(&msg),
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            });
                                                                        }),
                                                                )
                                                        }),
                                                ),
                                        ),
                                )
                                // Add to Existing Collections (Multi-Select + Quick 1-Click Add)
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap(px(6.0))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(text_bright())
                                                                .child(live_lang.t(
                                                                    "添加到现有分类",
                                                                    "新增至現有分類",
                                                                    "Add to Existing Collections",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(subtle_color())
                                                                .child(match live_lang {
                                                                    UiLang::ZhCn => format!("可选 {} 项", total_unassigned_existing),
                                                                    UiLang::ZhTw => format!("可選 {} 項", total_unassigned_existing),
                                                                    UiLang::En => format!("{} available", total_unassigned_existing),
                                                                }),
                                                        ),
                                                )
                                                .when(selected_existing_count > 0, |el| {
                                                    let batch_targets = selected_existing_valid.clone();
                                                    el.child(
                                                        h_flex()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .child(
                                                                Button::new("ins-ex-clear")
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .label(live_lang.t("清空", "清除", "Clear"))
                                                                    .on_click(move |_, _, cx| {
                                                                        e_clear_sel.update(cx, |this, cx| {
                                                                            this.inspector_selected_existing.clear();
                                                                            cx.notify();
                                                                        });
                                                                    }),
                                                            )
                                                            .child(
                                                                Button::new("ins-ex-batch-add")
                                                                    .primary()
                                                                    .xsmall()
                                                                    .icon(IconName::Plus)
                                                                    .label(match live_lang {
                                                                        UiLang::ZhCn => format!("加入所选 ({})", selected_existing_count),
                                                                        UiLang::ZhTw => format!("加入所選 ({})", selected_existing_count),
                                                                        UiLang::En => format!("Add Selected ({})", selected_existing_count),
                                                                    })
                                                                    .on_click(move |_, window, cx| {
                                                                        let targets = batch_targets.clone();
                                                                        e_batch_add.update(cx, |this, cx| {
                                                                            let key = app_id.to_string();
                                                                            let mut ma = this.config.manual_add.clone();
                                                                            let mut me = this.config.manual_exclude.clone();
                                                                            let add_list = ma.entry(key.clone()).or_default();
                                                                            let mut added_n = 0usize;
                                                                            for cname in &targets {
                                                                                if !add_list.contains(cname) {
                                                                                    add_list.push(cname.clone());
                                                                                }
                                                                                if let Some(ex) = me.get_mut(&key) {
                                                                                    ex.retain(|x| x != cname);
                                                                                }
                                                                                added_n += 1;
                                                                            }
                                                                            this.inspector_selected_existing.clear();
                                                                            let msg = match live_lang {
                                                                                UiLang::ZhCn => format!("已添加到 {} 个现有分类", added_n),
                                                                                UiLang::ZhTw => format!("已新增至 {} 個現有分類", added_n),
                                                                                UiLang::En => format!("Added to {} existing collection(s)", added_n),
                                                                            };
                                                                            this.apply_config_patch(
                                                                                json!({"manual_add": ma, "manual_exclude": me}),
                                                                                Some(&msg),
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        });
                                                                    }),
                                                            ),
                                                    )
                                                }),
                                        )
                                        .child(
                                            Input::new(&self.inspector_existing_search_input)
                                                .small()
                                                .cleanable(true),
                                        )
                                        .child(
                                            recessed_well()
                                                .p(px(6.0))
                                                .max_h(px(184.0))
                                                .overflow_y_scrollbar()
                                                .flex()
                                                .flex_col()
                                                .gap(px(3.0))
                                                .child(if available_existing.is_empty() {
                                                    div()
                                                        .px(px(8.0))
                                                        .py(px(12.0))
                                                        .text_xs()
                                                        .text_color(subtle_color())
                                                        .child(if !has_any_collections {
                                                            live_lang.t(
                                                                "暂无现有分类，请先执行扫描",
                                                                "暫無現有分類，請先執行掃描",
                                                                "No collections yet — run a scan first",
                                                            )
                                                        } else if total_unassigned_existing == 0 {
                                                            live_lang.t(
                                                                "该游戏已包含在全部现有分类中",
                                                                "該遊戲已包含在全部現有分類中",
                                                                "Already assigned to all existing collections",
                                                            )
                                                        } else {
                                                            live_lang.t(
                                                                "没有匹配的现有分类",
                                                                "沒有符合的現有分類",
                                                                "No matching existing collections",
                                                            )
                                                        })
                                                        .into_any_element()
                                                } else {
                                                    v_flex()
                                                        .gap(px(3.0))
                                                        .children(
                                                            available_existing.into_iter().enumerate().map(
                                                                |(idx, (cname, cnt, is_sel, was_ex))| {
                                                                    let e_tog = entity.clone();
                                                                    let e_qadd = entity.clone();
                                                                    let name_tog = cname.clone();
                                                                    let name_qadd = cname.clone();
                                                                    h_flex()
                                                                        .id(("ins-ex-col", idx))
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap(px(6.0))
                                                                        .px(px(8.0))
                                                                        .py(px(5.0))
                                                                        .rounded(RADIUS_SM)
                                                                        .cursor_pointer()
                                                                        .border_1()
                                                                        .border_color(if is_sel {
                                                                            accent_border()
                                                                        } else {
                                                                            rgba(0x00000000).into()
                                                                        })
                                                                        .bg(if is_sel {
                                                                            accent_tint()
                                                                        } else {
                                                                            rgba(0x070b1378).into()
                                                                        })
                                                                        .hover(|s| {
                                                                            s.bg(if is_sel {
                                                                                accent_tint()
                                                                            } else {
                                                                                rgba(0x162238a8).into()
                                                                            })
                                                                        })
                                                                        .on_click(move |_, _, cx| {
                                                                            e_tog.update(cx, |this, cx| {
                                                                                if !this
                                                                                    .inspector_selected_existing
                                                                                    .remove(&name_tog)
                                                                                {
                                                                                    this.inspector_selected_existing
                                                                                        .insert(name_tog.clone());
                                                                                }
                                                                                cx.notify();
                                                                            });
                                                                        })
                                                                        .child(
                                                                            h_flex()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .items_center()
                                                                                .gap(px(7.0))
                                                                                .child(if is_sel {
                                                                                    svg_icon(
                                                                                        IconName::CircleCheck,
                                                                                        14.0,
                                                                                        accent_color(),
                                                                                    )
                                                                                    .into_any_element()
                                                                                } else {
                                                                                    div()
                                                                                        .w(px(13.0))
                                                                                        .h(px(13.0))
                                                                                        .flex_shrink_0()
                                                                                        .rounded(px(3.0))
                                                                                        .border_1()
                                                                                        .border_color(subtle_color())
                                                                                        .into_any_element()
                                                                                })
                                                                                .child(
                                                                                    div()
                                                                                        .flex_1()
                                                                                        .min_w_0()
                                                                                        .text_xs()
                                                                                        .font_weight(if is_sel {
                                                                                            FontWeight::MEDIUM
                                                                                        } else {
                                                                                            FontWeight::NORMAL
                                                                                        })
                                                                                        .text_color(if is_sel {
                                                                                            text_bright()
                                                                                        } else {
                                                                                            text_color()
                                                                                        })
                                                                                        .truncate()
                                                                                        .child(cname),
                                                                                )
                                                                                .when(was_ex, |el| {
                                                                                    el.child(pill(
                                                                                        live_lang.t(
                                                                                            "曾排除",
                                                                                            "曾排除",
                                                                                            "Excluded",
                                                                                        ),
                                                                                        PillTone::Warn,
                                                                                    ))
                                                                                }),
                                                                        )
                                                                        .child(
                                                                            h_flex()
                                                                                .flex_shrink_0()
                                                                                .items_center()
                                                                                .gap(px(4.0))
                                                                                .child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .text_color(subtle_color())
                                                                                        .child(cnt.to_string()),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("ins-qadd", idx))
                                                                                        .ghost()
                                                                                        .xsmall()
                                                                                        .icon(IconName::Plus)
                                                                                        .on_click(move |_, window, cx| {
                                                                                            cx.stop_propagation();
                                                                                            let target = name_qadd.clone();
                                                                                            e_qadd.update(cx, |this, cx| {
                                                                                                let key = app_id.to_string();
                                                                                                let mut ma = this.config.manual_add.clone();
                                                                                                let mut me = this.config.manual_exclude.clone();
                                                                                                let add_list = ma.entry(key.clone()).or_default();
                                                                                                if !add_list.contains(&target) {
                                                                                                    add_list.push(target.clone());
                                                                                                }
                                                                                                if let Some(ex) = me.get_mut(&key) {
                                                                                                    ex.retain(|x| x != &target);
                                                                                                }
                                                                                                this.inspector_selected_existing.remove(&target);
                                                                                                let msg = match live_lang {
                                                                                                    UiLang::ZhCn => format!("已添加到「{}」", target),
                                                                                                    UiLang::ZhTw => format!("已新增至「{}」", target),
                                                                                                    UiLang::En => format!("Added to \"{}\"", target),
                                                                                                };
                                                                                                this.apply_config_patch(
                                                                                                    json!({"manual_add": ma, "manual_exclude": me}),
                                                                                                    Some(&msg),
                                                                                                    window,
                                                                                                    cx,
                                                                                                );
                                                                                            });
                                                                                        }),
                                                                                ),
                                                                        )
                                                                },
                                                            ),
                                                        )
                                                        .into_any_element()
                                                }),
                                        ),
                                )
                                // Manual Pin Input (Create New Custom Category)
                                .child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(text_bright())
                                                .child(live_lang.t(
                                                    "新建自定义置顶分类",
                                                    "新建自訂置頂分類",
                                                    "New Custom Pinned Category",
                                                )),
                                        )
                                        .child(
                                            h_flex()
                                                .gap(px(8.0))
                                                .child(div().flex_1().child(Input::new(&self.inspector_add_input).small()))
                                                .child(
                                                    Button::new("ins-add-btn")
                                                        .primary()
                                                        .small()
                                                        .icon(IconName::Plus)
                                                        .label(live_lang.t("添加", "新增", "Add"))
                                                        .on_click(move |_, window, cx| {
                                                            let cat = inp_add.read(cx).value().trim().to_string();
                                                            if cat.is_empty() {
                                                                return;
                                                            }
                                                            inp_add.update(cx, |s, cx| s.set_value("", window, cx));
                                                            e_add.update(cx, |this, cx| {
                                                                let key = app_id.to_string();
                                                                let mut ma = this.config.manual_add.clone();
                                                                let mut me = this.config.manual_exclude.clone();
                                                                let list = ma.entry(key.clone()).or_default();
                                                                if !list.contains(&cat) {
                                                                    list.push(cat.clone());
                                                                }
                                                                if let Some(ex) = me.get_mut(&key) {
                                                                    ex.retain(|x| x != &cat);
                                                                }
                                                                let msg = match live_lang {
                                                                    UiLang::ZhCn => format!("已追加「{}」", cat),
                                                                    UiLang::ZhTw => format!("已追加「{}」", cat),
                                                                    UiLang::En => format!("Added \"{}\"", cat),
                                                                };
                                                                this.apply_config_patch(
                                                                    json!({"manual_add": ma, "manual_exclude": me}),
                                                                    Some(&msg),
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                ),
                                        ),
                                )
                                // Steam Native Custom Sort Name Quick Control (`cloud-storage-namespace-3.json`)
                                .when(!live_game.is_non_steam && app_id < 0x8000_0000, |el| {
                                    let is_wl = self.config.sort_names.whitelist_app_ids.contains(&app_id);
                                    let series_wl = !is_wl
                                        && crate::steam_writer::is_game_sort_whitelisted(
                                            live_game,
                                            &self.config.sort_names,
                                        );
                                    let has_ov = self
                                        .config
                                        .sort_names
                                        .custom_overrides
                                        .get(&app_id.to_string())
                                        .map(|s| !s.trim().is_empty())
                                        .unwrap_or(false);
                                    let preview_target = crate::steam_writer::compute_desired_sort_name(
                                        live_game,
                                        &self.config.sort_names,
                                    )
                                    .map(|(t, _, _)| t);
                                    let steam_cur_sa = live_game.steam_sort_as.clone();
                                    let e_wl = entity.clone();
                                    let e_ov_save = entity.clone();
                                    let e_ov_clear = entity.clone();
                                    let inp_ov = self.inspector_sort_override_input.clone();
                                    let inp_ov_clear = self.inspector_sort_override_input.clone();

                                    el.child(
                                        recessed_well()
                                            .p(px(10.0))
                                            .flex()
                                            .flex_col()
                                            .gap(px(7.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(text_bright())
                                                            .child(live_lang.t(
                                                                "Steam 排序名 (Sort As)",
                                                                "Steam 排序名稱 (Sort As)",
                                                                "Steam Sort Name (Sort As)",
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("ins-sort-wl")
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(if is_wl {
                                                                IconName::Check
                                                            } else {
                                                                IconName::EyeOff
                                                            })
                                                            .label(if is_wl {
                                                                live_lang.t("已在白名单", "已在白名單", "Whitelisted")
                                                            } else if series_wl {
                                                                live_lang.t("系列白名单", "系列白名單", "Series WL")
                                                            } else {
                                                                live_lang.t("加入白名单", "加入白名單", "Whitelist")
                                                            })
                                                            .on_click(move |_, window, cx| {
                                                                e_wl.update(cx, |this, cx| {
                                                                    let mut wl = this.config.sort_names.whitelist_app_ids.clone();
                                                                    let added = if wl.contains(&app_id) {
                                                                        wl.retain(|&x| x != app_id);
                                                                        false
                                                                    } else {
                                                                        wl.push(app_id);
                                                                        wl.sort_unstable();
                                                                        true
                                                                    };
                                                                    let msg = if added {
                                                                        live_lang.t("已加入排序名白名单（写入时将跳过）", "已加入排序名稱白名單（寫入時將跳過）", "Added to sort-name whitelist")
                                                                    } else {
                                                                        live_lang.t("已从排序名白名单移出", "已從排序名稱白名單移出", "Removed from sort-name whitelist")
                                                                    };
                                                                    this.apply_config_patch(
                                                                        json!({"sort_names": {"whitelist_app_ids": wl}}),
                                                                        Some(msg),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                    ),
                                            )
                                            .child({
                                                let is_managed = self
                                                    .config
                                                    .sort_names
                                                    .managed_app_ids
                                                    .contains(&app_id);
                                                let next_status: String = if !self.config.sort_names.enabled && !has_ov {
                                                    live_lang
                                                        .t("未启用自动统一", "未啟用自動統一", "Auto-unify off")
                                                        .into()
                                                } else if (is_wl || series_wl)
                                                    && !has_ov
                                                {
                                                    live_lang
                                                        .t("白名单保留", "白名單保留", "Whitelisted")
                                                        .into()
                                                } else if self
                                                    .config
                                                    .sort_names
                                                    .preserve_manual_sort_names
                                                    && !steam_cur_sa.is_empty()
                                                    && !is_managed
                                                    && !has_ov
                                                {
                                                    live_lang
                                                        .t("保留手动设置", "保留手動設定", "Manual kept")
                                                        .into()
                                                } else if let Some(ref target) = preview_target {
                                                    if target == &steam_cur_sa {
                                                        live_lang
                                                            .t("已是最新", "已是最新", "Up to date")
                                                            .into()
                                                    } else {
                                                        format!(
                                                            "{} {}",
                                                            live_lang.t(
                                                                "将写入:",
                                                                "將寫入:",
                                                                "Will write:",
                                                            ),
                                                            target
                                                        )
                                                    }
                                                } else if is_managed && !steam_cur_sa.is_empty() {
                                                    live_lang
                                                        .t("将清除托管", "將清除託管", "Will clear")
                                                        .into()
                                                } else {
                                                    live_lang
                                                        .t("无需修改", "無需修改", "No change")
                                                        .into()
                                                };
                                                div()
                                                    .text_xs()
                                                    .text_color(muted_color())
                                                    .child(format!(
                                                        "{} {} · {}",
                                                        live_lang.t("Steam 当前:", "Steam 目前:", "Steam:"),
                                                        if steam_cur_sa.is_empty() {
                                                            live_lang.t("默认", "預設", "Default")
                                                        } else {
                                                            steam_cur_sa.as_str()
                                                        },
                                                        next_status,
                                                    ))
                                            })
                                            .child(
                                                h_flex()
                                                    .gap(px(6.0))
                                                    .child(div().flex_1().child(Input::new(&self.inspector_sort_override_input).small()))
                                                    .child(
                                                        Button::new("ins-sort-ov-save")
                                                            .secondary()
                                                            .small()
                                                            .label(live_lang.t("保存", "儲存", "Save"))
                                                            .on_click(move |_, window, cx| {
                                                                let val = inp_ov.read(cx).value().trim().to_string();
                                                                e_ov_save.update(cx, |this, cx| {
                                                                    let mut ov = this.config.sort_names.custom_overrides.clone();
                                                                    if val.is_empty() {
                                                                        ov.remove(&app_id.to_string());
                                                                    } else {
                                                                        ov.insert(app_id.to_string(), val.clone());
                                                                    }
                                                                    this.apply_config_patch(
                                                                        json!({"sort_names": {"custom_overrides": ov}}),
                                                                        Some(live_lang.t(
                                                                            "已保存自定义排序名（请前往「排序名统一」写入 Steam）",
                                                                            "已儲存自訂排序名稱（請前往「排序名稱統一」寫入 Steam）",
                                                                            "Saved custom sort name (apply in Sort Names tab)",
                                                                        )),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                    .when(has_ov, |b| {
                                                        b.child(
                                                            Button::new("ins-sort-ov-clr")
                                                                .ghost()
                                                                .small()
                                                                .icon(IconName::Close)
                                                                .on_click(move |_, window, cx| {
                                                                    inp_ov_clear.update(cx, |s, cx| s.set_value("", window, cx));
                                                                    e_ov_clear.update(cx, |this, cx| {
                                                                        let mut ov = this.config.sort_names.custom_overrides.clone();
                                                                        ov.remove(&app_id.to_string());
                                                                        this.apply_config_patch(
                                                                            json!({"sort_names": {"custom_overrides": ov}}),
                                                                            Some(live_lang.t(
                                                                                "已清除该游戏的自定义排序名覆写",
                                                                                "已清除該遊戲的自訂排序名稱覆寫",
                                                                                "Cleared custom sort name override",
                                                                            )),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    });
                                                                }),
                                                        )
                                                    }),
                                            ),
                                    )
                                })
                                // Metadata Facts (Developer, Tags, Sources)
                                .child(
                                    recessed_well()
                                        .p(px(11.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(7.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(muted_color())
                                                .child(format!(
                                                    "{} {}",
                                                    live_lang.t("开发商：", "開發商：", "Developer:"),
                                                    dev_str
                                                )),
                                        )
                                        .when(!tags_preview.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(4.0))
                                                    .children(tags_preview.into_iter().map(|t| {
                                                        pill(t, PillTone::Muted)
                                                    })),
                                            )
                                        })
                                        .when(!sources_preview.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(subtle_color())
                                                    .child(format!(
                                                        "{} {}",
                                                        live_lang.t("数据来源：", "資料來源：", "Sources:"),
                                                        sources_preview.join(" · ")
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex().justify_end().pt(px(4.0)).child(
                                        Button::new("ins-reset-btn")
                                            .danger()
                                            .small()
                                            .icon(IconName::RotateCw)
                                            .label(live_lang.t(
                                                "清除该游戏的全部手动微调",
                                                "清除該遊戲的全部手動微調",
                                                "Reset Manual Overrides",
                                            ))
                                            .on_click(move |_, window, cx| {
                                                e_reset.update(cx, |this, cx| {
                                                    let key = app_id.to_string();
                                                    let mut ma = this.config.manual_add.clone();
                                                    let mut me = this.config.manual_exclude.clone();
                                                    ma.remove(&key);
                                                    me.remove(&key);
                                                    this.inspector_selected_existing.clear();
                                                    this.apply_config_patch(
                                                        json!({"manual_add": ma, "manual_exclude": me}),
                                                        Some(live_lang.t(
                                                            "已恢复该游戏的默认自动分类",
                                                            "已恢復該遊戲的預設自動分類",
                                                            "Restored automatic categorization",
                                                        )),
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                                ),
                        ),
                ),
        )
    }

    /// Polished "About SteamFolio" dialog accessible from macOS menu bar, TitleBar brand logo,
    /// bottom StatusBar, and `⌘K` Command Palette. Fixed width (`540px`) + clean non-overflowing footer.
    pub fn open_about_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        let icon = self.app_icon.clone();
        let data_dir_str = self.service.data_dir.display().to_string();
        let steam_path_str = if !self.active_steam_path.is_empty() {
            self.active_steam_path.clone()
        } else {
            lang.t("未检测到", "未偵測到", "Not detected").into()
        };
        let total_games = self.stats.total;
        let total_cols = self.stats.collections_count;
        let diag_copy = format!(
            "SteamFolio v{}\nOS: {} ({})\nLanguage: {}\nSteam Path: {}\nData Dir: {}\nLibrary: {} items / {} collections",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            lang.steam_code(),
            steam_path_str,
            data_dir_str,
            total_games,
            total_cols,
        );

        let entity = cx.entity().clone();
        let avail_update = self.available_update.clone();
        let is_checking_upd = self.update_checking;
        let is_installing_upd = self.update_install.lock().unwrap().active;

        window.open_dialog(cx, move |dialog, _window, _cx| {
            let icon = icon.clone();
            let diag_copy = diag_copy.clone();
            let data_dir_str = data_dir_str.clone();
            let steam_path_str = steam_path_str.clone();
            let e_upd = entity.clone();
            let e_chk = entity.clone();
            let avail_update = avail_update.clone();
            dialog
                .title(lang.t("关于 SteamFolio", "關於 SteamFolio", "About SteamFolio"))
                .w(px(540.0))
                .footer(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted_color())
                                .child("© 2026 oXnMe · MITNC-1.0"),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    Button::new("about-copy-env")
                                        .secondary()
                                        .small()
                                        .icon(IconName::Copy)
                                        .label(lang.t("复制环境信息", "複製環境資訊", "Copy Info"))
                                        .on_click(move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                diag_copy.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success(lang.t(
                                                    "已复制环境诊断信息",
                                                    "已複製環境診斷資訊",
                                                    "Diagnostic info copied",
                                                )),
                                                cx,
                                            );
                                        }),
                                )
                                .child(
                                    Button::new("about-open-gh")
                                        .primary()
                                        .small()
                                        .icon(IconName::ExternalLink)
                                        .label(lang.t("GitHub 仓库", "GitHub 倉庫", "GitHub"))
                                        .on_click(|_, _, _| {
                                            let _ = open::that("https://github.com/oXnMe/steamfolio");
                                        }),
                                ),
                        ),
                )
                .child(
                    v_flex()
                        .gap(px(14.0))
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(14.0))
                                .child(
                                    img(icon)
                                        .size(px(60.0))
                                        .rounded(px(14.0))
                                        .border_1()
                                        .border_color(accent_border())
                                        .object_fit(ObjectFit::Cover),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(4.0))
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(
                                                    div()
                                                        .text_base()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(text_bright())
                                                        .child("SteamFolio"),
                                                )
                                                .child(pill(
                                                    format!("v{}", env!("CARGO_PKG_VERSION")),
                                                    PillTone::Accent,
                                                ))
                                                .child(if let Some(ref upd) = avail_update {
                                                    let tag_txt = upd.tag.clone();
                                                    div()
                                                        .id("about-update-pill")
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded(px(999.0))
                                                        .cursor_pointer()
                                                        .bg(ok_tint())
                                                        .border_1()
                                                        .border_color(ok_border())
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(ok_color())
                                                        .hover(|s| s.opacity(0.88))
                                                        .child(if is_installing_upd {
                                                            lang.t("正在更新...", "正在更新...", "Updating...").to_string()
                                                        } else {
                                                            format!(
                                                                "{} {} · {}",
                                                                lang.t("发现新版本", "發現新版本", "Update"),
                                                                tag_txt,
                                                                lang.t("点击更新", "點擊更新", "Install")
                                                            )
                                                        })
                                                        .on_click(move |_, window, cx| {
                                                            window.close_dialog(cx);
                                                            e_upd.update(cx, |app, cx| {
                                                                app.open_update_dialog(window, cx);
                                                            });
                                                        })
                                                        .into_any_element()
                                                } else if is_checking_upd {
                                                    pill(
                                                        lang.t("检查更新中...", "檢查更新中...", "Checking..."),
                                                        PillTone::Muted,
                                                    )
                                                    .into_any_element()
                                                } else {
                                                    div()
                                                        .id("about-check-upd")
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded(px(999.0))
                                                        .cursor_pointer()
                                                        .bg(rgba(0xffffff08))
                                                        .border_1()
                                                        .border_color(hairline())
                                                        .text_xs()
                                                        .text_color(muted_color())
                                                        .hover(|s| {
                                                            s.border_color(accent_border())
                                                                .text_color(text_bright())
                                                        })
                                                        .child(lang.t("检查更新", "檢查更新", "Check Updates"))
                                                        .on_click(move |_, window, cx| {
                                                            window.close_dialog(cx);
                                                            e_chk.update(cx, |app, cx| {
                                                                app.spawn_auto_update_check(true, window, cx);
                                                            });
                                                        })
                                                        .into_any_element()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(muted_color())
                                                .child(lang.t(
                                                    "原生 GPU 加速 Steam 游戏库多维分类器与 MCP Server",
                                                    "原生 GPU 加速 Steam 遊戲庫多維分類器與 MCP Server",
                                                    "Native GPU-Accelerated Steam Library Organizer & MCP Server",
                                                )),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_wrap()
                                                .gap(px(5.0))
                                                .pt(px(2.0))
                                                .child(pill("Rust", PillTone::Muted))
                                                .child(pill("GPUI 0.3", PillTone::Accent))
                                                .child(pill("SQLite WAL", PillTone::Muted))
                                                .child(pill("MCP 2025", PillTone::Ok))
                                                .child(pill("MITNC-1.0", PillTone::Purple)),
                                        ),
                                ),
                        )
                        .child(
                            recessed_well()
                                .p(px(12.0))
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .text_xs()
                                .text_color(muted_color())
                                .child(format!(
                                    "{} {} ({})",
                                    lang.t("运行平台：", "執行平台：", "Platform:"),
                                    std::env::consts::OS,
                                    std::env::consts::ARCH
                                ))
                                .child(format!(
                                    "{} {}",
                                    lang.t("Steam 目录：", "Steam 目錄：", "Steam Path:"),
                                    steam_path_str
                                ))
                                .child(format!(
                                    "{} {}",
                                    lang.t("配置与缓存：", "設定與快取：", "Data Dir:"),
                                    data_dir_str
                                ))
                                .child(format!(
                                    "{} MIT + NO CLAUDE License (MITNC-1.0)",
                                    lang.t("许可协议：", "授權條款：", "License:")
                                )),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .child(
                                    Button::new("about-issues")
                                        .secondary()
                                        .small()
                                        .flex_1()
                                        .icon(IconName::ExternalLink)
                                        .label(lang.t("反馈问题 / Issues", "回報問題 / Issues", "Report Issue"))
                                        .on_click(|_, _, _| {
                                            let _ = open::that(
                                                "https://github.com/oXnMe/steamfolio/issues",
                                            );
                                        }),
                                )
                                .child(
                                    Button::new("about-license")
                                        .secondary()
                                        .small()
                                        .flex_1()
                                        .icon(IconName::FileText)
                                        .label(lang.t("查看 MITNC-1.0 协议", "檢視 MITNC-1.0 條款", "View MITNC-1.0 License"))
                                        .on_click(|_, _, _| {
                                            let _ = open::that(
                                                "https://github.com/oXnMe/steamfolio/blob/main/LICENSE",
                                            );
                                        }),
                                ),
                        ),
                )
        });
    }

    /// Global `⌘K` / `Ctrl+K` Command Palette for instant jump across tabs, presets, languages, collections, and games!
    pub fn open_command_palette_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        let query_inp = cx.new(|cx| {
            InputState::new(window, cx).placeholder(lang.t(
                "输入命令、语言、分类名或游戏名（如：English / 肉鸽 / 精简 / Hades）...",
                "輸入命令、語言、分類名或遊戲名（如：English / 肉鴿 / 精簡 / Hades）...",
                "Search commands, language, collections, or games (e.g. Chinese / Roguelike / Hades)...",
            ))
        });
        query_inp.focus_handle(cx).focus(window, cx);
        let entity = cx.entity().clone();

        window.open_dialog(cx, move |dialog, _window, cx| {
            let entity = entity.clone();
            let query_inp = query_inp.clone();
            let q = crate::zh_conv::fold_search_text(query_inp.read(cx).value().trim());
            let live_lang = entity.read(cx).ui_lang();

            enum CmdAction {
                SwitchTab(ActiveTab),
                RunTask(&'static str),
                ApplyPreset(&'static str),
                SetLanguage(UiLang),
                OpenAboutDialog,
                OpenCollection(String),
                InspectGame(u64),
            }

            let mut results: Vec<(gpui_kit::component::Icon, String, String, CmdAction)> = Vec::new();
            let base_cmds: Vec<(gpui_kit::component::Icon, &'static str, &'static str, &'static str, CmdAction)> = vec![
                (IconName::HardDrive.into(), live_lang.t("切换到：1. 扫描库", "切換到：1. 掃描遊戲庫", "Go to: 1. Scan Library"), "⌘1", "scan 扫描 掃描 账号", CmdAction::SwitchTab(ActiveTab::Scan)),
                (IconName::LayoutDashboard.into(), live_lang.t("切换到：2. 预览与整理", "切換到：2. 預覽與整理", "Go to: 2. Preview & Organize"), "⌘2", "preview library 预览 預覽 整理", CmdAction::SwitchTab(ActiveTab::Library)),
                (gpui_kit::assets::IconName::HardDriveUpload.into(), live_lang.t("切换到：3. 写入 Steam", "切換到：3. 寫入 Steam", "Go to: 3. Apply to Steam"), "⌘3", "apply write 写入 寫入 备份 回滚", CmdAction::SwitchTab(ActiveTab::Apply)),
                (IconName::Settings2.into(), live_lang.t("切换到：分类规则", "切換到：分類規則", "Go to: Classification Rules"), "⌘4", "rules 规则 規則 维度 排序", CmdAction::SwitchTab(ActiveTab::Rules)),
                (IconName::Settings.into(), live_lang.t("切换到：语言、数据源与 MCP 设置", "切換到：語言、資料來源與 MCP 設定", "Go to: Settings"), "⌘,", "settings api proxy mcp wiki igdb language 设置 設定 语言", CmdAction::SwitchTab(ActiveTab::Settings)),
                (IconName::Globe.into(), "Language: English", "en", "english lang language 语言 語言 英文", CmdAction::SetLanguage(UiLang::En)),
                (IconName::Globe.into(), "语言：简体中文", "zh-CN", "chinese schinese simplified 简体 中文 语言 lang", CmdAction::SetLanguage(UiLang::ZhCn)),
                (IconName::Globe.into(), "語言：繁體中文", "zh-TW", "chinese tchinese traditional 繁体 繁體 中文 語言 lang", CmdAction::SetLanguage(UiLang::ZhTw)),
                (IconName::Info.into(), live_lang.t("关于 SteamFolio", "關於 SteamFolio", "About SteamFolio"), "Info", "about version license github 关于 關於 版本 协议", CmdAction::OpenAboutDialog),
                (IconName::Play.into(), live_lang.t("执行：完整扫描与元数据补全", "執行：完整掃描與中繼資料補全", "Run: Full Scan & Enrich"), "Action", "full scan 完整扫描 商店", CmdAction::RunTask("scan_full")),
                (IconName::HardDrive.into(), live_lang.t("执行：极速本地离线扫描", "執行：極速本機離線掃描", "Run: Fast Offline Scan"), "Action", "offline scan 离线扫描 離線", CmdAction::RunTask("scan_offline")),
                (IconName::Star.into(), live_lang.t("预设：精简清爽（千款大库推荐）", "預設：精簡清爽（千款大庫推薦）", "Preset: Clean Large Library"), "Preset", "clean large 精简 精簡 大库", CmdAction::ApplyPreset("clean_large")),
                (IconName::LayoutDashboard.into(), live_lang.t("预设：均衡全能", "預設：均衡全能", "Preset: Balanced"), "Preset", "balanced 均衡", CmdAction::ApplyPreset("balanced")),
                (IconName::Frame.into(), live_lang.t("预设：极简题材与状态", "預設：極簡題材與狀態", "Preset: Minimal"), "Preset", "minimal 极简 極簡", CmdAction::ApplyPreset("minimal")),
                (IconName::Map.into(), live_lang.t("预设：极客全维度", "預設：極客全維度", "Preset: Full Dimensions"), "Preset", "full 全维度 全維度", CmdAction::ApplyPreset("full")),
            ];

            for (icon, title, meta, kw, act) in base_cmds {
                if q.is_empty()
                    || crate::zh_conv::fold_search_text(title).contains(&q)
                    || crate::zh_conv::fold_search_text(kw).contains(&q)
                {
                    results.push((icon, title.into(), meta.into(), act));
                }
            }

            if !q.is_empty() {
                let app = entity.read(cx);
                // Top 6 matching collections
                for col in app
                    .all_collections
                    .iter()
                    .filter(|c| crate::zh_conv::fold_search_text(&c.name).contains(&q))
                    .take(6)
                {
                    results.push((
                        IconName::FolderOpen.into(),
                        col.name.clone(),
                        format!(
                            "{} · {}",
                            live_lang.t("分类", "分類", "Collection"),
                            col.app_ids.len()
                        ),
                        CmdAction::OpenCollection(col.name.clone()),
                    ));
                }
                // Top matching games prioritized by title/AppID hit first (zero-allocation haystack scan!)
                let mut added_games: Vec<usize> = Vec::new();
                for tier in 0u8..=1 {
                    for (i, hay) in app.search_haystacks.iter().enumerate() {
                        if results.len() >= 18 {
                            break;
                        }
                        let hit = if tier == 0 {
                            hay.primary.contains(&q)
                        } else {
                            hay.secondary.contains(&q) && !added_games.contains(&i)
                        };
                        if hit {
                            if let Some(g) = app.all_games.get(i) {
                                added_games.push(i);
                                results.push((
                                    IconName::Inspector.into(),
                                    g.display_name_for(&app.config.language),
                                    format!(
                                        "{} · #{}",
                                        live_lang.t("游戏", "遊戲", "Game"),
                                        g.app_id
                                    ),
                                    CmdAction::InspectGame(g.app_id),
                                ));
                            }
                        }
                    }
                }
            }

            dialog
                .title(live_lang.t("命令面板 · 快速跳转", "命令面板 · 快速跳轉", "Command Palette"))
                .w(px(560.0))
                .footer(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .text_color(muted_color())
                        .child(live_lang.t(
                            "支持模糊搜索视图、语言、预设、分类名与游戏名",
                            "支援模糊搜尋檢視、語言、預設、分類名與遊戲名",
                            "Fuzzy-search views, languages, presets, collections & games",
                        ))
                        .child(live_lang.t("Esc 关闭", "Esc 關閉", "Esc to close")),
                )
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(Input::new(&query_inp).small().cleanable(true))
                        .child(
                            v_flex()
                                .max_h(px(340.0))
                                .gap(px(3.0))
                                .overflow_y_scrollbar()
                                .children(results.into_iter().enumerate().map(|(i, (icon, label, meta, act))| {
                                    let e_run = entity.clone();
                                    h_flex()
                                        .id(("cmdp-row", i))
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(RADIUS_MD)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(accent_tint()))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(svg_icon(icon, 14.0, accent_color()))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(text_bright())
                                                        .child(label),
                                                ),
                                        )
                                        .child(div().text_xs().text_color(muted_color()).child(meta))
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            e_run.update(cx, |this, cx| match &act {
                                                CmdAction::SwitchTab(t) => this.switch_tab(*t, cx),
                                                CmdAction::RunTask(k) => this.start_bg_task(*k, window, cx),
                                                CmdAction::ApplyPreset(p) => {
                                                    if let Some((pname, patch)) = preset_patch(p) {
                                                        this.apply_config_patch(
                                                            patch,
                                                            Some(&format!("已切换为「{}」", pname)),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                }
                                                CmdAction::SetLanguage(new_lang) => {
                                                    this.set_language(*new_lang, window, cx);
                                                }
                                                CmdAction::OpenAboutDialog => {
                                                    this.open_about_dialog(window, cx);
                                                }
                                                CmdAction::OpenCollection(cname) => {
                                                    this.selected_collection = Some(cname.clone());
                                                    this.switch_tab(ActiveTab::Library, cx);
                                                    this.rebuild_filtered_games(cx);
                                                    this.reset_game_scroll();
                                                    cx.notify();
                                                }
                                                CmdAction::InspectGame(aid) => {
                                                    this.switch_tab(ActiveTab::Library, cx);
                                                    this.open_game_inspector_sheet(*aid, window, cx);
                                                }
                                            });
                                        })
                                })),
                        ),
                )
        });
    }

    pub fn open_override_game_dialog(
        &self,
        app_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = self.all_games.iter().find(|g| g.app_id == app_id).cloned() else {
            return;
        };
        let lang = self.ui_lang();
        let add_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(lang.t(
                "例如：年度最爱 / 周末和朋友玩",
                "例如：年度最愛 / 週末和朋友玩",
                "e.g. Favorites / Weekend Co-op",
            ))
        });
        let entity = cx.entity().clone();
        let title = format!(
            "{} · {} ({})",
            lang.t("微调分类", "微調分類", "Override Categories"),
            game.display_name_for(&self.config.language),
            app_id
        );

        window.open_dialog(cx, move |dialog, _, cx| {
            let entity = entity.clone();
            let add_input = add_input.clone();
            let current_cats = entity
                .read(cx)
                .all_games
                .iter()
                .find(|g| g.app_id == app_id)
                .map(|g| g.assigned_categories.clone())
                .unwrap_or_default();

            let e_add = entity.clone();
            let inp_add = add_input.clone();
            let e_reset = entity.clone();

            dialog
                .title(title.clone())
                .w(px(520.0))
                .child(
                    v_flex()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_color())
                                        .child(lang.t(
                                            "手动追加到自定义分类：",
                                            "手動追加到自訂分類：",
                                            "Manually pin to a custom category:",
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .child(div().flex_1().child(Input::new(&add_input).small()))
                                        .child(
                                            Button::new("ov-add-btn")
                                                .primary()
                                                .small()
                                                .label(lang.t("添加", "新增", "Add"))
                                                .on_click(move |_, window, cx| {
                                                    let cat = inp_add.read(cx).value().trim().to_string();
                                                    if cat.is_empty() {
                                                        return;
                                                    }
                                                    inp_add.update(cx, |s, cx| s.set_value("", window, cx));
                                                    e_add.update(cx, |this, cx| {
                                                        let key = app_id.to_string();
                                                        let mut ma = this.config.manual_add.clone();
                                                        let mut me = this.config.manual_exclude.clone();
                                                        let list = ma.entry(key.clone()).or_default();
                                                        if !list.contains(&cat) {
                                                            list.push(cat.clone());
                                                        }
                                                        if let Some(ex) = me.get_mut(&key) {
                                                            ex.retain(|x| x != &cat);
                                                        }
                                                        this.apply_config_patch(
                                                            json!({"manual_add": ma, "manual_exclude": me}),
                                                            Some(&format!("{} {}", lang.t("已追加", "已追加", "Added"), cat)),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_color())
                                        .child(lang.t(
                                            "点击下方已有分类可将其从该游戏中排除：",
                                            "點擊下方已有分類可將其從該遊戲中排除：",
                                            "Click an assigned category below to exclude it:",
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .children(current_cats.into_iter().enumerate().map(|(i, cat)| {
                                            let e_ex = entity.clone();
                                            let cat_c = cat.clone();
                                            Button::new(("ov-ex", i))
                                                .ghost()
                                                .xsmall()
                                                .label(format!("{} ×", cat))
                                                .on_click(move |_, window, cx| {
                                                    e_ex.update(cx, |this, cx| {
                                                        let key = app_id.to_string();
                                                        let mut ma = this.config.manual_add.clone();
                                                        let mut me = this.config.manual_exclude.clone();
                                                        let list = me.entry(key.clone()).or_default();
                                                        if !list.contains(&cat_c) {
                                                            list.push(cat_c.clone());
                                                        }
                                                        if let Some(ad) = ma.get_mut(&key) {
                                                            ad.retain(|x| x != &cat_c);
                                                        }
                                                        this.apply_config_patch(
                                                            json!({"manual_add": ma, "manual_exclude": me}),
                                                            Some(&format!("{} {}", lang.t("已排除", "已排除", "Excluded"), cat_c)),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                })
                                        })),
                                ),
                        )
                        .child(
                            h_flex().justify_end().pt(px(6.0)).child(
                                Button::new("ov-reset-btn")
                                    .danger()
                                    .small()
                                    .label(lang.t(
                                        "清除该游戏的全部手动微调",
                                        "清除該遊戲的全部手動微調",
                                        "Reset All Manual Overrides",
                                    ))
                                    .on_click(move |_, window, cx| {
                                        e_reset.update(cx, |this, cx| {
                                            let key = app_id.to_string();
                                            let mut ma = this.config.manual_add.clone();
                                            let mut me = this.config.manual_exclude.clone();
                                            ma.remove(&key);
                                            me.remove(&key);
                                            this.apply_config_patch(
                                                json!({"manual_add": ma, "manual_exclude": me}),
                                                Some(lang.t(
                                                    "已恢复该游戏的默认自动分类",
                                                    "已恢復該遊戲的預設自動分類",
                                                    "Restored automatic categorization for this game",
                                                )),
                                                window,
                                                cx,
                                            );
                                        });
                                        window.close_dialog(cx);
                                    }),
                            ),
                        ),
                )
        });
    }

    pub fn open_add_series_alias_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        let name_inp = cx.new(|cx| {
            InputState::new(window, cx).placeholder(lang.t(
                "例如：100 Hidden 寻物系列 / 英雄传说",
                "例如：100 Hidden 尋物系列 / 英雄傳說",
                "e.g. 100 Hidden Series / Trails",
            ))
        });
        let kw_inp = cx.new(|cx| {
            InputState::new(window, cx).placeholder(lang.t(
                "例如：100 hidden, hidden cats（英文逗号分隔）",
                "例如：100 hidden, hidden cats（英文逗號分隔）",
                "e.g. 100 hidden, hidden cats (comma-separated)",
            ))
        });
        let entity = cx.entity().clone();

        let do_submit: Arc<dyn Fn(&mut Window, &mut App) -> bool> = {
            let entity = entity.clone();
            let nr = name_inp.clone();
            let kr = kw_inp.clone();
            Arc::new(move |window: &mut Window, cx: &mut App| {
                let sname = nr.read(cx).value().trim().to_string();
                let kws: Vec<String> = kr
                    .read(cx)
                    .value()
                    .split(|c| c == ',' || c == '，')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if sname.is_empty() || kws.is_empty() {
                    window.push_notification(
                        Notification::warning(lang.t(
                            "请填写系列名称和至少一个关键词",
                            "請填寫系列名稱與至少一個關鍵字",
                            "Enter a series name and at least one keyword",
                        )),
                        cx,
                    );
                    return false;
                }
                entity.update(cx, |this, cx| {
                    let mut list = this.config.series_aliases.clone();
                    list.push(SeriesAliasRule {
                        id: format!("sa_{}", chrono::Utc::now().timestamp_millis()),
                        series_name: sname.clone(),
                        keywords: kws,
                    });
                    this.apply_config_patch(
                        json!({"series_aliases": list}),
                        Some(&format!("已添加系列归并「{}」", sname)),
                        window,
                        cx,
                    );
                });
                true
            })
        };

        window.open_dialog(cx, move |dialog, _, _| {
            let name_inp = name_inp.clone();
            let kw_inp = kw_inp.clone();
            let submit_ok = Arc::clone(&do_submit);
            let submit_btn = Arc::clone(&do_submit);
            dialog
                .title(lang.t("添加系列关键词归并", "新增系列關鍵字歸併", "Add Series Keyword Alias"))
                .w(px(460.0))
                .child(
                    v_flex()
                        .gap(px(10.0))
                        .child(
                            v_flex()
                                .gap(px(4.0))
                                .child(div().text_xs().text_color(muted_color()).child(lang.t("归并后的系列名称", "歸併後的系列名稱", "Merged Series Name")))
                                .child(Input::new(&name_inp).small()),
                        )
                        .child(
                            v_flex()
                                .gap(px(4.0))
                                .child(div().text_xs().text_color(muted_color()).child(lang.t(
                                    "标题包含的关键词（逗号分隔，不区分大小写）",
                                    "標題包含的關鍵字（逗號分隔，不區分大小寫）",
                                    "Title keywords (comma-separated, case-insensitive)",
                                )))
                                .child(Input::new(&kw_inp).small()),
                        ),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            Button::new("dlg-sa-cancel")
                                .secondary()
                                .small()
                                .label(lang.t("取消", "取消", "Cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dlg-sa-ok")
                                .primary()
                                .small()
                                .label(lang.t("保存并合并", "儲存並合併", "Save & Merge"))
                                .on_click(move |_, window, cx| {
                                    if submit_btn(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| submit_ok(window, cx))
        });
    }

    pub fn open_add_custom_rule_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.ui_lang();
        let name_inp = cx.new(|cx| InputState::new(window, cx).placeholder(lang.t("例如：魂系精选 / 周末联机", "例如：魂系精選 / 週末連線", "e.g. Souls Favorites / Co-op Night")));
        let tags_inp = cx.new(|cx| InputState::new(window, cx).placeholder(lang.t("例如：Roguelike, Co-op, Souls-like", "例如：Roguelike, Co-op, Souls-like", "e.g. Roguelike, Co-op, Souls-like")));
        let regex_inp = cx.new(|cx| InputState::new(window, cx).placeholder(lang.t("例如：Resident Evil|生化危机", "例如：Resident Evil|惡靈古堡", "e.g. Resident Evil|Biohazard")));
        let devs_inp = cx.new(|cx| InputState::new(window, cx).placeholder(lang.t("例如：Valve, FromSoftware, Capcom", "例如：Valve, FromSoftware, Capcom", "e.g. Valve, FromSoftware, Capcom")));
        let aids_inp = cx.new(|cx| InputState::new(window, cx).placeholder(lang.t("例如：1145360, 646570", "例如：1145360, 646570", "e.g. 1145360, 646570")));
        let entity = cx.entity().clone();

        let do_submit: Arc<dyn Fn(&mut Window, &mut App) -> bool> = {
            let entity = entity.clone();
            let (nr, tr, rr, dr, ar) = (
                name_inp.clone(),
                tags_inp.clone(),
                regex_inp.clone(),
                devs_inp.clone(),
                aids_inp.clone(),
            );
            Arc::new(move |window: &mut Window, cx: &mut App| {
                let name = nr.read(cx).value().trim().to_string();
                if name.is_empty() {
                    window.push_notification(
                        Notification::warning(lang.t(
                            "请输入收藏夹名称",
                            "請輸入收藏夾名稱",
                            "Please enter a collection name",
                        )),
                        cx,
                    );
                    return false;
                }
                let split_csv = |s: SharedString| -> Vec<String> {
                    s.split(|c| c == ',' || c == '，')
                        .map(|x| x.trim().to_string())
                        .filter(|x| !x.is_empty())
                        .collect()
                };
                let app_ids: Vec<u64> = ar
                    .read(cx)
                    .value()
                    .split(|c| c == ',' || c == '，')
                    .filter_map(|x| x.trim().parse::<u64>().ok())
                    .collect();
                let rule = CustomRule {
                    id: format!("r_{}", chrono::Utc::now().timestamp_millis()),
                    name: name.clone(),
                    enabled: true,
                    dimension: "custom".into(),
                    app_ids,
                    tags_any: split_csv(tr.read(cx).value()),
                    name_regex: rr.read(cx).value().trim().to_string(),
                    developers_any: split_csv(dr.read(cx).value()),
                    ..Default::default()
                };
                entity.update(cx, |this, cx| {
                    let mut rules = this.config.custom_rules.clone();
                    rules.push(rule);
                    this.apply_config_patch(
                        json!({"custom_rules": rules}),
                        Some(&format!("已添加自定义规则「{}」", name)),
                        window,
                        cx,
                    );
                });
                true
            })
        };

        window.open_dialog(cx, move |dialog, _, _| {
            let (ni, ti, ri, di, ai) = (
                name_inp.clone(),
                tags_inp.clone(),
                regex_inp.clone(),
                devs_inp.clone(),
                aids_inp.clone(),
            );
            let submit_ok = Arc::clone(&do_submit);
            let submit_btn = Arc::clone(&do_submit);
            dialog
                .title(lang.t("新建自定义分类规则", "新建自訂分類規則", "New Custom Collection Rule"))
                .w(px(500.0))
                .child(
                    v_flex()
                        .gap(px(9.0))
                        .child(v_flex().gap(px(3.0)).child(div().text_xs().text_color(muted_color()).child(lang.t("收藏夹名称（必填）", "收藏夾名稱（必填）", "Collection Name (Required)"))).child(Input::new(&ni).small()))
                        .child(v_flex().gap(px(3.0)).child(div().text_xs().text_color(muted_color()).child(lang.t("匹配任一标签（逗号分隔，可留空）", "符合任一標籤（逗號分隔，可留空）", "Match Any Tag (comma-separated, optional)"))).child(Input::new(&ti).small()))
                        .child(v_flex().gap(px(3.0)).child(div().text_xs().text_color(muted_color()).child(lang.t("匹配游戏名正则（可留空）", "符合遊戲名正則（可留空）", "Title Regex (optional)"))).child(Input::new(&ri).small()))
                        .child(v_flex().gap(px(3.0)).child(div().text_xs().text_color(muted_color()).child(lang.t("匹配开发商关键词（逗号分隔，可留空）", "符合開發商關鍵字（逗號分隔，可留空）", "Developer Keywords (comma-separated, optional)"))).child(Input::new(&di).small()))
                        .child(v_flex().gap(px(3.0)).child(div().text_xs().text_color(muted_color()).child(lang.t("指定 AppID 列表（逗号分隔，可留空）", "指定 AppID 清單（逗號分隔，可留空）", "Specific AppIDs (comma-separated, optional)"))).child(Input::new(&ai).small())),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            Button::new("dlg-cr-cancel")
                                .secondary()
                                .small()
                                .label(lang.t("取消", "取消", "Cancel"))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("dlg-cr-ok")
                                .primary()
                                .small()
                                .label(lang.t("保存规则", "儲存規則", "Save Rule"))
                                .on_click(move |_, window, cx| {
                                    if submit_btn(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .on_ok(move |_, window, cx| submit_ok(window, cx))
        });
    }

    // -----------------------------------------------------------------------
    // Titlebar, Progress Banner & Bottom StatusBar
    // -----------------------------------------------------------------------
    fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_item = |id: &'static str,
                        icon: gpui_kit::component::Icon,
                        label: &'static str,
                        badge: Option<usize>,
                        shortcut: &'static str,
                        tab: ActiveTab,
                        cx: &mut Context<Self>| {
            let active = self.active_tab == tab;
            let mut row = h_flex()
                .id(id)
                .occlude()
                .items_center()
                .gap(px(5.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(RADIUS_SM)
                .cursor_pointer()
                .border_1()
                .border_color(if active {
                    accent_border()
                } else {
                    rgba(0x00000000).into()
                })
                .bg(if active {
                    accent_tint()
                } else {
                    rgba(0x00000000).into()
                })
                .hover(|s| s.bg(rgba(0xffffff0e)).text_color(text_bright()))
                .tooltip(move |window, cx| {
                    Tooltip::new(label)
                        .key_binding(Some(Kbd::label(shortcut)))
                        .build(window, cx)
                })
                .child(svg_icon(
                    icon,
                    13.0,
                    if active { accent_color() } else { muted_color() },
                ))
                .child(
                    div()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { text_bright() } else { muted_color() })
                        .child(label),
                );
            if let Some(n) = badge {
                if n > 0 {
                    row = row.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(accent_tint())
                            .border_1()
                            .border_color(accent_border())
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(accent_color())
                            .child(n.to_string()),
                    );
                }
            }
            row.on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.switch_tab(tab, cx);
            }))
        };

        let lang = self.ui_lang();
        let cmd_kbd_label = if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" };

        TitleBar::new().h(px(44.0)).child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .pr(px(10.0))
                // Brand (clickable -> About dialog; remaining TitleBar space stays draggable)
                .child(
                    h_flex()
                        .id("tb-brand-about")
                        .occlude()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(RADIUS_SM)
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff0d)))
                        .tooltip(move |window, cx| {
                            Tooltip::new(lang.t("关于 SteamFolio", "關於 SteamFolio", "About SteamFolio"))
                                .build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_about_dialog(window, cx);
                        }))
                        .child(
                            img(self.app_icon.clone())
                                .size(px(22.0))
                                .rounded(RADIUS_SM)
                                .object_fit(ObjectFit::Cover),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(text_bright())
                                .child("SteamFolio"),
                        ),
                )
                // Center Segmented Glass Navigation Pill (occluded so 100% clickable on Windows!)
                .child(
                    recessed_well()
                        .occlude()
                        .p(px(2.0))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(nav_item(
                            "nav-scan",
                            IconName::HardDrive.into(),
                            lang.t("扫描库", "掃描庫", "Scan"),
                            None,
                            if cfg!(target_os = "macos") { "⌘1" } else { "Ctrl+1" },
                            ActiveTab::Scan,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-lib",
                            IconName::LayoutDashboard.into(),
                            lang.t("预览与整理", "預覽與整理", "Preview"),
                            Some(self.stats.total),
                            if cfg!(target_os = "macos") { "⌘2" } else { "Ctrl+2" },
                            ActiveTab::Library,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-apply",
                            gpui_kit::assets::IconName::HardDriveUpload.into(),
                            lang.t("写入 Steam", "寫入 Steam", "Apply"),
                            None,
                            if cfg!(target_os = "macos") { "⌘3" } else { "Ctrl+3" },
                            ActiveTab::Apply,
                            cx,
                        ))
                        .child(div().w(px(1.0)).h(px(14.0)).bg(hairline()).mx(px(3.0)))
                        .child(nav_item(
                            "nav-rules",
                            IconName::Settings2.into(),
                            lang.t("分类规则", "分類規則", "Rules"),
                            None,
                            if cfg!(target_os = "macos") { "⌘4" } else { "Ctrl+4" },
                            ActiveTab::Rules,
                            cx,
                        ))
                        .child(nav_item(
                            "nav-settings",
                            IconName::Settings.into(),
                            lang.t("设置", "設定", "Settings"),
                            None,
                            if cfg!(target_os = "macos") { "⌘," } else { "Ctrl+," },
                            ActiveTab::Settings,
                            cx,
                        )),
                )
                // Right: Command Palette Trigger + Compact Steam Status Dot
                .child(
                    h_flex()
                        .occlude()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            h_flex()
                                .id("tb-cmd-palette")
                                .occlude()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(RADIUS_SM)
                                .cursor_pointer()
                                .bg(rgba(0xffffff07))
                                .border_1()
                                .border_color(hairline())
                                .hover(|s| s.bg(rgba(0xffffff12)).border_color(accent_border()))
                                .child(svg_icon(IconName::Search, 12.0, muted_color()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_color())
                                        .child(lang.t("快速跳转", "快速跳轉", "Jump")),
                                )
                                .child(Kbd::label(cmd_kbd_label))
                                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_command_palette_dialog(window, cx);
                                })),
                        )
                        .child({
                            let has_steam = !self.active_steam_path.is_empty();
                            let running = self.steam_running;
                            let (bg_col, border_col, dot_col, text_col, label_txt, tip_txt) =
                                if !has_steam {
                                    (
                                        rgba(0x94a3b816),
                                        rgba(0x94a3b838),
                                        subtle_color(),
                                        muted_color(),
                                        lang.t("未检测到 Steam", "未偵測到 Steam", "Steam Not Found"),
                                        lang.t(
                                            "未检测到 Steam 安装目录，请点击前往设置手动指定路径",
                                            "未偵測到 Steam 安裝目錄，請點擊前往設定手動指定路徑",
                                            "Steam installation not detected — click to set path in Settings",
                                        ),
                                    )
                                } else if running {
                                    (
                                        rgba(0xfbbf2418),
                                        rgba(0xfbbf2444),
                                        warn_color(),
                                        rgb(0xfde68a).into(),
                                        lang.t("Steam 运行中", "Steam 執行中", "Steam Running"),
                                        lang.t(
                                            "检测到 Steam 正在运行，写入分类前请先完全退出 Steam 客户端",
                                            "偵測到 Steam 正在執行，寫入分類前請先完全結束 Steam 用戶端",
                                            "Steam is running — close Steam completely before writing collections",
                                        ),
                                    )
                                } else {
                                    (
                                        rgba(0x34d39916),
                                        rgba(0x34d39944),
                                        ok_color(),
                                        rgb(0xa7f3d0).into(),
                                        lang.t("可安全写入", "可安全寫入", "Ready to Write"),
                                        lang.t(
                                            "Steam 当前未运行，可以安全备份并写入分类",
                                            "Steam 目前未執行，可以安全備份並寫入分類",
                                            "Steam is not running — safe to backup & write collections",
                                        ),
                                    )
                                };
                            h_flex()
                                .id("tb-steam-status")
                                .occlude()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(RADIUS_SM)
                                .cursor_pointer()
                                .bg(bg_col)
                                .border_1()
                                .border_color(border_col)
                                .hover(|s| s.border_color(accent_border()))
                                .tooltip(move |window, cx| Tooltip::new(tip_txt).build(window, cx))
                                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if !has_steam {
                                        this.switch_tab(ActiveTab::Settings, cx);
                                    } else {
                                        this.refresh_env();
                                        cx.notify();
                                    }
                                }))
                                .child(status_dot(dot_col))
                                .child(div().text_xs().text_color(text_col).child(label_txt))
                        }),
                ),
        )
    }

    fn render_statusbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.ui_lang();
        let cover_cached = self.cover_cache.read(cx).len();
        let active_acc = self
            .accounts
            .iter()
            .find(|a| a.steam_id64 == self.config.steam_id64)
            .or_else(|| self.accounts.first())
            .map(|a| {
                if !a.persona_name.is_empty() {
                    a.persona_name.clone()
                } else {
                    a.steam_id64.clone()
                }
            })
            .unwrap_or_else(|| lang.t("未选择账号", "未選擇帳號", "No Account").into());

        let mcp_label = if self.config.mcp.http_enabled {
            format!("MCP :{}", self.config.mcp.http_port)
        } else {
            "MCP Stdio".into()
        };

        let next_lang = match lang {
            UiLang::ZhCn => UiLang::ZhTw,
            UiLang::ZhTw => UiLang::En,
            UiLang::En => UiLang::ZhCn,
        };

        h_flex()
            .w_full()
            .h(px(26.0))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .px(px(14.0))
            .bg(rgba(0x060a11dd))
            .border_t_1()
            .border_color(hairline())
            .text_xs()
            .text_color(muted_color())
            .child(
                h_flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(svg_icon(IconName::User, 11.0, subtle_color()))
                            .child(active_acc),
                    )
                    .child(div().w(px(1.0)).h(px(11.0)).bg(hairline()))
                    .child(format!(
                        "{} {} · {} {} · LRU {}/160",
                        self.stats.total,
                        lang.t("项", "項", "items"),
                        self.stats.collections_count,
                        lang.t("分类", "分類", "cols"),
                        cover_cached
                    )),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(status_dot(ok_color()))
                            .child(mcp_label),
                    )
                    .child(div().w(px(1.0)).h(px(11.0)).bg(hairline()))
                    .child(
                        h_flex()
                            .id("sb-lang-cycle")
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(RADIUS_SM)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff0a)).text_color(text_bright()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(format!(
                                    "{} {}",
                                    lang.t("点击切换语言 →", "點擊切換語言 →", "Switch language →"),
                                    next_lang.display_name()
                                ))
                                .build(window, cx)
                            })
                            .child(svg_icon(IconName::Globe, 11.0, subtle_color()))
                            .child(lang.display_name())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_language(next_lang, window, cx);
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(11.0)).bg(hairline()))
                    .when_some(
                        {
                            let up = self.update_install.lock().unwrap().clone();
                            if up.active {
                                let pct = if up.total > 0 {
                                    format!(" {:.0}%", (up.downloaded as f64 / up.total as f64) * 100.0)
                                } else {
                                    String::new()
                                };
                                Some((
                                    format!("{}{}", lang.t("更新中", "更新中", "Updating"), pct),
                                    true,
                                ))
                            } else {
                                self.available_update.as_ref().map(|u| {
                                    (
                                        format!(
                                            "{} {}",
                                            lang.t("新版本", "新版本", "Update"),
                                            u.tag
                                        ),
                                        false,
                                    )
                                })
                            }
                        },
                        |el, (badge_label, is_busy_upd)| {
                            el.child(
                                h_flex()
                                    .id("sb-update-badge")
                                    .items_center()
                                    .gap(px(5.0))
                                    .px(px(7.0))
                                    .py(px(1.0))
                                    .rounded(px(999.0))
                                    .cursor_pointer()
                                    .bg(ok_tint())
                                    .border_1()
                                    .border_color(ok_border())
                                    .text_color(ok_color())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .hover(|s| s.opacity(0.88))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(lang.t(
                                            "点击自动下载并替换更新",
                                            "點擊自動下載並替換更新",
                                            "Click to download and install update",
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(status_dot(ok_color()))
                                    .child(badge_label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if !is_busy_upd {
                                            this.open_update_dialog(window, cx);
                                        }
                                    })),
                            )
                        },
                    )
                    .child(
                        div()
                            .id("sb-about-btn")
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(RADIUS_SM)
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xffffff0a)).text_color(text_bright()))
                            .child(format!(
                                "v{} · {}",
                                env!("CARGO_PKG_VERSION"),
                                lang.t("关于", "關於", "About")
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_about_dialog(window, cx);
                            })),
                    ),
            )
    }

    fn render_progress_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let up = self.update_install.lock().unwrap().clone();
        if up.active {
            let pct = if up.total > 0 {
                ((up.downloaded as f32 / up.total as f32) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            return Some(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .py(px(9.0))
                    .bg(ok_tint())
                    .border_b_1()
                    .border_color(ok_border())
                    .child(status_dot(ok_color()))
                    .child(div().text_sm().text_color(text_bright()).child(up.stage))
                    .when(up.total > 0, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(ok_color())
                                .child(format!("{:.0}%", pct)),
                        )
                        .child(div().flex_1().child(Progress::new("live-update-progress").value(pct)))
                    }),
            );
        }

        let tp = self.task_progress.lock().unwrap().clone();
        if !tp.running {
            return None;
        }
        let lang = self.ui_lang();
        let pct = ((tp.current as f32 / tp.total.max(1) as f32) * 100.0).clamp(0.0, 100.0);
        Some(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(12.0))
                .px(px(16.0))
                .py(px(9.0))
                .bg(accent_tint())
                .border_b_1()
                .border_color(accent_border())
                .child(status_dot(accent_color()))
                .child(
                    div()
                        .text_sm()
                        .text_color(text_bright())
                        .child(tp.message.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(accent_color())
                        .child(format!("{:.0}%", pct)),
                )
                .child(div().flex_1().child(Progress::new("live-task-progress").value(pct)))
                .child(
                    Button::new("btn-cancel-task")
                        .danger()
                        .small()
                        .label(lang.t("取消任务", "取消任務", "Cancel"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.cancel_flag.store(true, Ordering::Relaxed);
                            window.push_notification(
                                Notification::info(lang.t(
                                    "正在取消任务...",
                                    "正在取消任務...",
                                    "Cancelling task...",
                                )),
                                cx,
                            );
                        })),
                ),
        )
    }
}

impl Focusable for SteamFolioApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SteamFolioApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.active_tab {
            ActiveTab::Scan => self.render_scan_tab(window, cx).into_any_element(),
            ActiveTab::Library => self.render_library_tab(window, cx).into_any_element(),
            ActiveTab::Apply => self.render_apply_tab(window, cx).into_any_element(),
            ActiveTab::Rules => self.render_rules_tab(window, cx).into_any_element(),
            ActiveTab::Settings => self.render_settings_tab(window, cx).into_any_element(),
        };

        v_flex()
            .id("steamfolio-root")
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus_handle.contains_focused(window, cx) {
                        this.focus_handle.focus(window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|_, _: &CloseWindow, window, _| window.remove_window()))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|this, _: &SwitchScan, _, cx| this.switch_tab(ActiveTab::Scan, cx)))
            .on_action(cx.listener(|this, _: &SwitchLibrary, _, cx| this.switch_tab(ActiveTab::Library, cx)))
            .on_action(cx.listener(|this, _: &SwitchApply, _, cx| this.switch_tab(ActiveTab::Apply, cx)))
            .on_action(cx.listener(|this, _: &SwitchRules, _, cx| this.switch_tab(ActiveTab::Rules, cx)))
            .on_action(cx.listener(|this, _: &SwitchSettings, _, cx| this.switch_tab(ActiveTab::Settings, cx)))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.switch_tab(ActiveTab::Library, cx);
                this.game_search_input.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_command_palette_dialog(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenAbout, window, cx| {
                this.open_about_dialog(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ReloadData, window, cx| {
                this.reload_from_disk(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CancelAction, _, cx| {
                if this.game_context_menu.is_some() {
                    this.game_context_menu = None;
                    cx.notify();
                } else if this.inspected_app_id.is_some() {
                    this.inspected_app_id = None;
                    cx.notify();
                } else if this.merge_mode {
                    this.merge_mode = false;
                    this.merge_selected.clear();
                    cx.notify();
                }
            }))
            .relative()
            .size_full()
            .bg(canvas_bg())
            .text_color(text_color())
            .child(self.render_titlebar(cx))
            .children(self.render_progress_banner(cx))
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(px(14.0))
                    .child(body)
                    .children(self.render_inspector_drawer(cx)),
            )
            .child(self.render_statusbar(cx))
            .children(self.render_game_context_menu(window, cx))
    }
}

fn format_diagnostics(diag: &Value, lang: UiLang) -> String {
    let Some(acc) = diag.get("account") else {
        return lang
            .t(
                "尚未执行扫描。在左侧确认账号后，点击「开始完整扫描与元数据补全」即可读取完整游戏库。",
                "尚未執行掃描。在左側確認帳號後，點擊「開始完整掃描與中繼資料補齊」即可讀取完整遊戲庫。",
                "No scan yet. Confirm your account on the left and click Start Full Scan to load your library.",
            )
            .into();
    };
    let mut lines = Vec::new();
    let persona = acc
        .get("persona_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| acc.get("account_name").and_then(|v| v.as_str()))
        .unwrap_or("-");
    let sid64 = acc.get("steam_id64").and_then(|v| v.as_str()).unwrap_or("-");
    lines.push(format!(
        "{}: {} ({})",
        lang.t("账号", "帳號", "Account"),
        persona,
        sid64
    ));

    if let Some(sc) = diag.pointer("/local/source_counts") {
        let g = |k| sc.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        lines.push(match lang {
            UiLang::ZhCn => format!(
                "本地源: 许可库(packageinfo) {} | 已安装 {} | localconfig {} | 云收藏/隐藏 {} | 非Steam {}",
                g("packageinfo_licenses"),
                g("installed_manifests"),
                g("localconfig"),
                g("cloud_collections"),
                g("shortcuts"),
            ),
            UiLang::ZhTw => format!(
                "本機來源: 授權庫(packageinfo) {} | 已安裝 {} | localconfig {} | 雲端收藏/隱藏 {} | 非Steam {}",
                g("packageinfo_licenses"),
                g("installed_manifests"),
                g("localconfig"),
                g("cloud_collections"),
                g("shortcuts"),
            ),
            UiLang::En => format!(
                "Local: Licenses {} | Installed {} | localconfig {} | Cloud/Hidden {} | Non-Steam {}",
                g("packageinfo_licenses"),
                g("installed_manifests"),
                g("localconfig"),
                g("cloud_collections"),
                g("shortcuts"),
            ),
        });
    }
    let ghosts = diag.get("ghosts_filtered").and_then(|v| v.as_u64()).unwrap_or(0);
    let unowned_hist = diag
        .get("unowned_history_filtered")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    if ghosts > 0 || unowned_hist > 0 {
        lines.push(match lang {
            UiLang::ZhCn => format!(
                "数据清洗: 过滤 {} 条无效残留 / {} 条非库内历史试玩与免费周末记录",
                ghosts, unowned_hist
            ),
            UiLang::ZhTw => format!(
                "資料清洗: 過濾 {} 筆無效殘留 / {} 筆非庫內歷史試玩與免費週末紀錄",
                ghosts, unowned_hist
            ),
            UiLang::En => format!(
                "Cleanup: Filtered {} stale ghost entries / {} unowned trial & free-weekend records",
                ghosts, unowned_hist
            ),
        });
    }
    let newly_added = diag.get("newly_added_count").and_then(|v| v.as_u64()).unwrap_or(0);
    if newly_added > 0 {
        lines.push(match lang {
            UiLang::ZhCn => format!("增量追踪: 本次扫描新入库 {} 个项目（可在预览页筛选「本次新增」）", newly_added),
            UiLang::ZhTw => format!("增量追蹤: 本次掃描新入庫 {} 個項目（可在預覽頁篩選「本次新增」）", newly_added),
            UiLang::En => format!("Incremental: {} newly added items since last scan (filter by New in Preview)", newly_added),
        });
    }
    if let Some(rem) = diag.get("remote") {
        if rem.get("web_api_used").and_then(|v| v.as_bool()).unwrap_or(false) {
            let cnt = rem.get("web_api_count").and_then(|v| v.as_u64()).unwrap_or(0);
            lines.push(match lang {
                UiLang::ZhCn => format!("在线源: Steam Web API 成功读取 {} 款拥有游戏", cnt),
                UiLang::ZhTw => format!("線上來源: Steam Web API 成功讀取 {} 款擁有遊戲", cnt),
                UiLang::En => format!("Remote: Steam Web API loaded {} owned games", cnt),
            });
        } else if rem.get("public_xml_used").and_then(|v| v.as_bool()).unwrap_or(false) {
            let cnt = rem.get("public_xml_count").and_then(|v| v.as_u64()).unwrap_or(0);
            lines.push(match lang {
                UiLang::ZhCn => format!("在线源: 公开社区列表读取 {} 款游戏", cnt),
                UiLang::ZhTw => format!("線上來源: 公開社群清單讀取 {} 款遊戲", cnt),
                UiLang::En => format!("Remote: Public community profile loaded {} games", cnt),
            });
        }
    }
    if let Some(e) = diag.get("enrich") {
        let g = |k| e.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        lines.push(match lang {
            UiLang::ZhCn => format!(
                "元数据: 商店(缓存{}/新拉{}) | SteamCMD(缓存{}/新拉{}) | Wiki(缓存{}/新拉{}) | IGDB(缓存{}/新拉{}) | 评测(缓存{}/新拉{}) | Agent(缓存{})",
                g("store_cached"),
                g("store_fetched"),
                g("steamcmd_cached"),
                g("steamcmd_fetched"),
                g("wiki_cached"),
                g("wiki_fetched"),
                g("igdb_cached"),
                g("igdb_fetched"),
                g("reviews_cached"),
                g("reviews_fetched"),
                g("ai_cached"),
            ),
            UiLang::ZhTw => format!(
                "中繼資料: 商店(快取{}/新拉{}) | SteamCMD(快取{}/新拉{}) | Wiki(快取{}/新拉{}) | IGDB(快取{}/新拉{}) | 評論(快取{}/新拉{}) | Agent(快取{})",
                g("store_cached"),
                g("store_fetched"),
                g("steamcmd_cached"),
                g("steamcmd_fetched"),
                g("wiki_cached"),
                g("wiki_fetched"),
                g("igdb_cached"),
                g("igdb_fetched"),
                g("reviews_cached"),
                g("reviews_fetched"),
                g("ai_cached"),
            ),
            UiLang::En => format!(
                "Metadata: Store ({} cached / {} new) | SteamCMD ({}/{}) | Wiki ({}/{}) | IGDB ({}/{}) | Reviews ({}/{}) | Agent ({})",
                g("store_cached"),
                g("store_fetched"),
                g("steamcmd_cached"),
                g("steamcmd_fetched"),
                g("wiki_cached"),
                g("wiki_fetched"),
                g("igdb_cached"),
                g("igdb_fetched"),
                g("reviews_cached"),
                g("reviews_fetched"),
                g("ai_cached"),
            ),
        });
    }
    let mut warns: Vec<String> = Vec::new();
    for ptr in ["/local/warnings", "/remote/warnings", "/enrich/warnings"] {
        if let Some(arr) = diag.pointer(ptr).and_then(|v| v.as_array()) {
            for w in arr.iter().take(4) {
                if let Some(s) = w.as_str() {
                    warns.push(s.to_string());
                }
            }
        }
    }
    if !warns.is_empty() {
        lines.push(format!(
            "{}:\n- {}",
            lang.t("提示/告警", "提示/警示", "Notes / Warnings"),
            warns.join("\n- ")
        ));
    }
    lines.join("\n")
}
