//! SteamFolio "Curated Obsidian Vault" Design System.
//!
//! 4-tier dark surface elevation, 3-tier radius scale, ultra-fine hairline borders,
//! subtle 1px top specular inner-highlight + elevation shadow, and Lucide SVG helpers.

use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, IconName, Theme, ThemeMode};
use gpui_kit::{
    div, linear_color_stop, linear_gradient, point, px, rgb, rgba, App, Background, BoxShadow, Div,
    FontWeight, Hsla, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _,
};

// ---------------------------------------------------------------------------
// Surface Elevation & Semantic Palette Tokens
// ---------------------------------------------------------------------------
// 4-Tier Obsidian Vault Surface & WCAG AA (>=4.5:1) Typography Palette
pub const CANVAS_HEX: u32 = 0x070a10;
pub const PANEL_HEX: u32 = 0x0d121d;
pub const CARD_HEX: u32 = 0x121827;
pub const CARD_TOP_HEX: u32 = 0x151d2f;
pub const ELEVATED_HEX: u32 = 0x192338;
pub const BORDER_HEX: u32 = 0x24314a;
pub const TEXT_HEX: u32 = 0xeaf0f9;
pub const TEXT_BRIGHT_HEX: u32 = 0xf8fafc;
pub const MUTED_HEX: u32 = 0x94a5bf;
pub const SUBTLE_HEX: u32 = 0x7385a3;

// Refined Sapphire-Cobalt Obsidian accent (restrained, cohesive, zero neon glare)
pub const ACCENT_HEX: u32 = 0x6090ff;
pub const ACCENT_STRONG_HEX: u32 = 0x3b6ef5;
pub const ACCENT_ACTIVE_HEX: u32 = 0x2b5ad6;
pub const PURPLE_HEX: u32 = 0x9d86f5;
pub const OK_HEX: u32 = 0x34c78e;
pub const WARN_HEX: u32 = 0xebb338;
pub const DANGER_HEX: u32 = 0xea6464;

// Strict 3-Tier Radius Scale (6px / 8px / 12px)
pub const RADIUS_SM: Pixels = px(6.0);
pub const RADIUS_MD: Pixels = px(8.0);
pub const RADIUS_LG: Pixels = px(12.0);

/// Canvas background (slightly translucent on macOS so `Blurred` vibrancy breathes subtly).
pub fn canvas_bg() -> Hsla {
    #[cfg(target_os = "macos")]
    {
        rgba(0x080c14eb).into()
    }
    #[cfg(not(target_os = "macos"))]
    {
        rgb(CANVAS_HEX).into()
    }
}

pub fn bg_color() -> Hsla {
    rgb(CANVAS_HEX).into()
}
pub fn panel_color() -> Hsla {
    rgb(PANEL_HEX).into()
}
pub fn card_color() -> Hsla {
    rgb(CARD_HEX).into()
}
pub fn elevated_color() -> Hsla {
    rgb(ELEVATED_HEX).into()
}
pub fn border_color() -> Hsla {
    rgba(0xffffff12).into()
}
pub fn hairline() -> Hsla {
    rgba(0xffffff11).into()
}
pub fn hairline_strong() -> Hsla {
    rgba(0xffffff20).into()
}
pub fn text_color() -> Hsla {
    rgb(TEXT_HEX).into()
}
pub fn text_bright() -> Hsla {
    rgb(TEXT_BRIGHT_HEX).into()
}
pub fn muted_color() -> Hsla {
    rgb(MUTED_HEX).into()
}
pub fn subtle_color() -> Hsla {
    rgb(SUBTLE_HEX).into()
}
pub fn accent_color() -> Hsla {
    rgb(ACCENT_HEX).into()
}
pub fn accent_tint() -> Hsla {
    rgba(0x4f7eff22).into()
}
pub fn accent_hover_tint() -> Hsla {
    rgba(0x4f7eff36).into()
}
pub fn accent_border() -> Hsla {
    rgba(0x6090ff5c).into()
}
pub fn ok_tint() -> Hsla {
    rgba(0x34c78e22).into()
}
pub fn ok_border() -> Hsla {
    rgba(0x34c78e5c).into()
}
pub fn danger_hover_tint() -> Hsla {
    rgba(0xea646436).into()
}
pub fn active_indicator_bar() -> Div {
    div()
        .w(px(3.0))
        .h(px(16.0))
        .rounded_full()
        .bg(accent_color())
        .flex_shrink_0()
}
pub fn purple_color() -> Hsla {
    rgb(PURPLE_HEX).into()
}
pub fn ok_color() -> Hsla {
    rgb(OK_HEX).into()
}
pub fn warn_color() -> Hsla {
    rgb(WARN_HEX).into()
}
pub fn danger_color() -> Hsla {
    rgb(DANGER_HEX).into()
}

/// Subtle dual-layer shadow: 1px inner top specular glass edge + soft elevation drop shadow.
pub fn card_shadows() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: rgba(0xffffff10).into(),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(0.0),
            spread_radius: px(0.0),
            inset: true,
        },
        BoxShadow {
            color: rgba(0x00000044).into(),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(24.0),
            spread_radius: px(-4.0),
            inset: false,
        },
    ]
}

pub fn card_gradient() -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgb(CARD_TOP_HEX), 0.0),
        linear_color_stop(rgb(CARD_HEX), 1.0),
    )
}

/// Configure GPUI Kit's global dark theme using `Theme::update(...)` so `theme.tokens`
/// (Button / Switch / Checkbox / Input) and `gpui_base::Theme` (Scrollbar / ResizeHandle)
/// stay 100% synced with our Curated Obsidian Vault palette.
pub fn apply_steamfolio_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = RADIUS_MD;
        theme.sheet.margin_top = px(46.0);
        theme.colors.background = bg_color();
        theme.colors.foreground = text_color();
        theme.colors.muted = elevated_color();
        theme.colors.muted_foreground = muted_color();
        theme.colors.border = rgba(0xffffff16).into();
        theme.colors.window_border = rgb(BORDER_HEX).into();
        // Refined recessed dark inputs with subtle hairline border & soft sapphire focus ring
        theme.colors.input = rgba(0x94a3b82b).into();
        theme.colors.ring = rgba(0x6090ff88).into();
        theme.colors.caret = accent_color();
        theme.colors.selection = rgba(0x3b6ef544).into();
        // Cohesive Luminous Sapphire primary controls (never glaring neon cyan)
        theme.colors.primary = rgb(ACCENT_STRONG_HEX).into();
        theme.colors.primary_hover = rgb(0x4e7eff).into();
        theme.colors.primary_active = rgb(ACCENT_ACTIVE_HEX).into();
        theme.colors.primary_foreground = rgb(0xf8fafc).into();
        theme.colors.button = rgb(0x161f30).into();
        theme.colors.button_hover = rgb(0x1e2a40).into();
        theme.colors.button_active = rgb(0x263550).into();
        theme.colors.button_foreground = text_color();
        theme.colors.button_primary = rgb(ACCENT_STRONG_HEX).into();
        theme.colors.button_primary_hover = rgb(0x4e7eff).into();
        theme.colors.button_primary_active = rgb(ACCENT_ACTIVE_HEX).into();
        theme.colors.button_primary_foreground = rgb(0xf8fafc).into();
        theme.colors.secondary = rgb(0x182133).into();
        theme.colors.secondary_hover = rgb(0x212d45).into();
        theme.colors.secondary_active = rgb(0x293754).into();
        theme.colors.secondary_foreground = text_color();
        theme.colors.button_secondary = rgb(0x182133).into();
        theme.colors.button_secondary_hover = rgb(0x212d45).into();
        theme.colors.button_secondary_active = rgb(0x293754).into();
        theme.colors.button_secondary_foreground = text_color();
        // Sleek Obsidian Switch: slate track when off, sapphire when on, pearl-white thumb!
        theme.colors.switch = rgb(0x25324a).into();
        theme.colors.switch_thumb = rgb(0xf1f5f9).into();
        theme.colors.accent = rgba(0xffffff0f).into();
        theme.colors.accent_foreground = text_bright();
        theme.colors.link = rgb(0x7ca7ff).into();
        theme.colors.link_hover = rgb(0xa3c2ff).into();
        theme.colors.link_active = accent_color();
        theme.colors.popover = rgb(0x101624).into();
        theme.colors.popover_foreground = text_color();
        theme.colors.overlay = rgba(0x04070d99).into();
        theme.colors.title_bar = {
            #[cfg(target_os = "macos")]
            {
                rgba(0x0b101cc8).into()
            }
            #[cfg(not(target_os = "macos"))]
            {
                rgb(0x0b101c).into()
            }
        };
        theme.colors.title_bar_border = hairline();
        theme.colors.scrollbar = rgba(0x00000000).into();
        theme.colors.scrollbar_thumb = rgba(0x64748b48).into();
        theme.colors.scrollbar_thumb_hover = rgba(0x6090ff78).into();
        theme.colors.success = ok_color();
        theme.colors.warning = warn_color();
        theme.colors.danger = danger_color();
        theme.colors.danger_hover = rgb(0xef4444).into();
        theme.colors.danger_foreground = rgb(0xffffff).into();
        theme.colors.button_danger = rgb(0xc93b3b).into();
        theme.colors.button_danger_hover = danger_color();
        theme.colors.button_danger_foreground = rgb(0xffffff).into();
        theme.colors.info = accent_color();
        theme.colors.progress_bar = rgb(ACCENT_STRONG_HEX).into();
    });
    let _ = cx.theme();
}

// ---------------------------------------------------------------------------
// Reusable Luxury Surface & Icon Primitives
// ---------------------------------------------------------------------------

/// Elevated obsidian card with subtle vertical depth gradient, hairline border, and specular top rim.
pub fn card() -> Div {
    div()
        .bg(card_gradient())
        .border_1()
        .border_color(hairline())
        .rounded(RADIUS_LG)
        .shadow(card_shadows())
        .p(px(16.0))
        .flex()
        .flex_col()
}

/// Recessed well container inside cards (for code snippets, diagnostics, segmented tracks).
pub fn recessed_well() -> Div {
    div()
        .bg(rgba(0x060a11cc))
        .border_1()
        .border_color(hairline())
        .rounded(RADIUS_MD)
}

/// Crisp Lucide SVG icon helper (supports both default `IconName` and `gpui_kit::assets::IconName`).
pub fn svg_icon(name: impl Into<Icon>, sz: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(sz)).text_color(color)
}

/// Minimal 6px glowing status dot.
pub fn status_dot(color: Hsla) -> Div {
    div()
        .size(px(7.0))
        .rounded_full()
        .bg(color)
        .shadow(vec![BoxShadow {
            color: color.opacity(0.45),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(6.0),
            spread_radius: px(1.0),
            inset: false,
        }])
}

/// Refined semantic pill badge (6 balanced low-glare tones).
#[derive(Clone, Copy)]
pub enum PillTone {
    Accent,
    Purple,
    Muted,
    Ok,
    Warn,
    Danger,
}

pub fn pill(label: impl Into<SharedString>, tone: PillTone) -> Div {
    let (bg, border, fg) = match tone {
        PillTone::Accent => (rgba(0x4f7eff1c), rgba(0x6090ff3d), rgb(0xa3c2ff)),
        PillTone::Purple => (rgba(0x9d86f51c), rgba(0x9d86f53d), rgb(0xd2c4ff)),
        PillTone::Muted => (rgba(0x94a3b816), rgba(0x94a3b82e), rgb(0xb4c2d8)),
        PillTone::Ok => (rgba(0x34c78e1a), rgba(0x34c78e3d), rgb(0x88e6c1)),
        PillTone::Warn => (rgba(0xebb3381a), rgba(0xebb3383d), rgb(0xf6d57a)),
        PillTone::Danger => (rgba(0xea64641a), rgba(0xea646442), rgb(0xf9b4b4)),
    };
    div()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(RADIUS_SM)
        .bg(bg)
        .border_1()
        .border_color(border)
        .whitespace_nowrap()
        .flex_shrink_0()
        .text_xs()
        .text_color(fg)
        .child(label.into())
}

/// Choose a subtle semantic pill tone based on the Steam collection's dimension/prefix.
pub fn dim_pill_tone(category_name: &str) -> PillTone {
    if category_name.starts_with('#') || category_name.contains("[自定]") || category_name.contains("自定｜") {
        PillTone::Accent
    } else if category_name.contains("[状态]") || category_name.contains("状态｜") {
        PillTone::Ok
    } else if category_name.contains("[系列]")
        || category_name.contains("系列｜")
        || category_name.contains("[厂商]")
        || category_name.contains("厂商｜")
    {
        PillTone::Purple
    } else if category_name.starts_with('~') || category_name.contains("[特殊]") || category_name.contains("特殊｜") {
        PillTone::Warn
    } else if category_name.contains("[题材]") || category_name.contains("题材｜") {
        PillTone::Accent
    } else {
        PillTone::Muted
    }
}

/// Refined Swiss-style obsidian KPI tile with tabular numeral emphasis and subtle dot indicator.
pub fn kpi_tile(
    value: impl Into<SharedString>,
    label: impl Into<SharedString>,
    accent: Hsla,
) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(108.0))
        .bg(rgba(0x070b13cc))
        .border_1()
        .border_color(hairline())
        .rounded(RADIUS_MD)
        .px(px(13.0))
        .py(px(11.0))
        .gap(px(5.0))
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::BOLD)
                .text_color(accent)
                .child(value.into()),
        )
        .child(
            h_flex()
                .items_center()
                .gap(px(6.0))
                .child(div().size(px(6.0)).rounded_full().bg(accent.opacity(0.85)).flex_shrink_0())
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_color())
                        .truncate()
                        .child(label.into()),
                ),
        )
}

/// Sleek multi-segment proportional composition bar with color-coded legend.
pub fn composition_bar(
    title: impl Into<SharedString>,
    total_label: impl Into<SharedString>,
    segments: &[(&'static str, usize, Hsla)],
) -> Div {
    let total: usize = segments.iter().map(|(_, n, _)| *n).sum();
    let mut bar = h_flex()
        .w_full()
        .h(px(8.0))
        .rounded_full()
        .overflow_hidden()
        .bg(rgba(0xffffff0a))
        .gap(px(2.0));

    if total > 0 {
        for &(_, count, color) in segments {
            if count > 0 {
                // Flex grow proportional to segment weight (min 1 so small non-zero segments remain visible)
                let weight = ((count as f32 / total as f32) * 100.0).max(1.5);
                bar = bar.child(div().h_full().flex_grow(weight).flex_basis(px(0.0)).bg(color));
            }
        }
    }

    let legend = h_flex()
        .w_full()
        .flex_wrap()
        .gap(px(14.0))
        .children(segments.iter().map(|&(name, count, color)| {
            h_flex()
                .items_center()
                .gap(px(5.0))
                .child(div().size(px(7.0)).rounded_full().bg(color))
                .child(div().text_xs().text_color(muted_color()).child(name))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_color())
                        .child(count.to_string()),
                )
        }));

    v_flex()
        .w_full()
        .gap(px(8.0))
        .p(px(12.0))
        .rounded(RADIUS_MD)
        .bg(rgba(0x070b13b8))
        .border_1()
        .border_color(hairline())
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_color())
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_color())
                        .child(total_label.into()),
                ),
        )
        .child(bar)
        .child(legend)
}

/// Deterministic tasteful dark gradient background for games missing local Steam cover art.
pub fn deterministic_cover_gradient(app_id: u64) -> Background {
    const PALETTES: &[(u32, u32)] = &[
        (0x162544, 0x0d1526),
        (0x1e1d3b, 0x101124),
        (0x112b38, 0x0a1821),
        (0x261a33, 0x130e1c),
        (0x132b29, 0x0b1718),
        (0x2b211a, 0x15110e),
    ];
    let (a, b) = PALETTES[(app_id as usize) % PALETTES.len()];
    linear_gradient(
        135.0,
        linear_color_stop(rgb(a), 0.0),
        linear_color_stop(rgb(b), 1.0),
    )
}

pub fn section_header(icon: impl Into<Icon>, title: impl Into<SharedString>, subtitle: impl Into<SharedString>) -> Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .items_start()
        .gap(px(10.0))
        .child(
            div()
                .size(px(30.0))
                .rounded(RADIUS_MD)
                .bg(accent_tint())
                .border_1()
                .border_color(rgba(0x6090ff33))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(svg_icon(icon, 15.0, accent_color())),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_bright())
                        .truncate()
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_color())
                        .truncate()
                        .child(subtitle.into()),
                ),
        )
}

pub fn field_label(text: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted_color())
        .mb(px(5.0))
        .child(text.into())
}

pub fn divider() -> Div {
    div().w_full().h(px(1.0)).bg(hairline()).my(px(10.0))
}

pub fn empty_box(text: impl Into<SharedString>) -> Div {
    v_flex()
        .w_full()
        .py(px(36.0))
        .px(px(16.0))
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .child(svg_icon(IconName::Inbox, 24.0, subtle_color()))
        .child(div().text_sm().text_color(muted_color()).child(text.into()))
}

pub fn warning_banner(content: impl IntoElement) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(RADIUS_MD)
        .bg(rgba(0xfbbf2418))
        .border_1()
        .border_color(rgba(0xfbbf244d))
        .text_xs()
        .text_color(rgb(0xfde68a))
        .child(svg_icon(IconName::TriangleAlert, 15.0, warn_color()))
        .child(div().flex_1().child(content))
}
