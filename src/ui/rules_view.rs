//! Classification Rules view — Obsidian Vault design with Lucide SVG icons, tactile Switch toggles,
//! instant auto-save, and Steam sidebar dimension ordering.

use super::theme::{
    accent_border, accent_color, accent_tint, card, divider, elevated_color, empty_box, hairline,
    muted_color, ok_color, pill, recessed_well, section_header, status_dot, subtle_color,
    svg_icon, text_bright, text_color, warn_color, PillTone, RADIUS_MD, RADIUS_SM,
};
use super::{
    dim_meta_i18n, naming_style_label, preset_patch, ActiveTab, RulesSubTab, SteamFolioApp,
    NAMING_STYLE_KEYS,
};
use crate::models::default_dimension_order;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    div, prelude::*, px, rgb, rgba, uniform_list, Context, FontWeight, IntoElement, SharedString,
    Window,
};
use serde_json::json;
use std::collections::HashMap;

impl SteamFolioApp {
    pub fn render_rules_tab(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.ui_lang();
        let col_edits_total = self.config.category_merges.len()
            + self.config.category_renames.len()
            + self.config.ignored_collections.len();
        let game_edits_total: usize = self
            .config
            .manual_add
            .values()
            .map(|v| v.len())
            .sum::<usize>()
            + self
                .config
                .manual_exclude
                .values()
                .map(|v| v.len())
                .sum::<usize>();
        let edits_total = col_edits_total + game_edits_total;

        let subtab_btn = |id: &'static str,
                          icon: IconName,
                          label: String,
                          tab: RulesSubTab,
                          cx: &mut Context<Self>| {
            let active = self.rules_sub_tab == tab;
            h_flex()
                .id(id)
                .items_center()
                .gap(px(6.0))
                .px(px(12.0))
                .py(px(5.0))
                .rounded(RADIUS_SM)
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .bg(if active { accent_tint() } else { rgba(0x00000000).into() })
                .border_1()
                .border_color(if active {
                    accent_border()
                } else {
                    rgba(0x00000000).into()
                })
                .text_color(if active { text_bright() } else { muted_color() })
                .hover(|s| s.text_color(text_bright()))
                .child(svg_icon(icon, 13.0, if active { accent_color() } else { muted_color() }))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.rules_sub_tab = tab;
                    if tab == RulesSubTab::SortNames {
                        this.refresh_env();
                        this.refresh_sort_diff();
                    }
                    cx.notify();
                }))
        };

        let header = card()
            .flex_shrink_0()
            .p(px(11.0))
            .mb(px(14.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        recessed_well()
                            .p(px(3.0))
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(subtab_btn(
                                "rst-dims",
                                IconName::Settings2,
                                lang.t("维度排序与防碎片", "維度排序與防碎片", "Dimensions & Thresholds").into(),
                                RulesSubTab::Dims,
                                cx,
                            ))
                            .child(subtab_btn(
                                "rst-custom",
                                IconName::FolderOpen,
                                lang.t("系列归并 & 自定义规则", "系列歸併 & 自訂規則", "Series Aliases & Rules").into(),
                                RulesSubTab::Custom,
                                cx,
                            ))
                            .child(subtab_btn(
                                "rst-edits",
                                IconName::Replace,
                                format!("{} ({})", lang.t("已微调记录", "已微調紀錄", "Manual Edits"), edits_total),
                                RulesSubTab::Edits,
                                cx,
                            ))
                            .child(subtab_btn(
                                "rst-sortnames",
                                IconName::SortAscending,
                                lang.t("排序名统一", "排序名稱統一", "Sort Names").into(),
                                RulesSubTab::SortNames,
                                cx,
                            )),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_shrink_0()
                            .child(pill(self.rules_status_text.clone(), PillTone::Ok))
                            .child(
                                Button::new("rules-back-lib")
                                    .secondary()
                                    .small()
                                    .icon(IconName::ArrowLeft)
                                    .label(lang.t("返回预览与整理", "返回預覽與整理", "Back to Preview"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_tab(ActiveTab::Library, cx);
                                    })),
                            ),
                    ),
            );

        let content = match self.rules_sub_tab {
            RulesSubTab::Dims => self.render_rules_dims(cx).into_any_element(),
            RulesSubTab::Custom => self.render_rules_custom(cx).into_any_element(),
            RulesSubTab::Edits => self.render_rules_edits(cx).into_any_element(),
            RulesSubTab::SortNames => self.render_rules_sort_names(cx).into_any_element(),
        };

        let is_sort_names = self.rules_sub_tab == RulesSubTab::SortNames;
        let body = if is_sort_names {
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(content)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(content)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .child(header)
            .child(body)
    }

    fn render_rules_dims(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.ui_lang();
        let mut counts_by_dim: HashMap<&str, usize> = HashMap::new();
        for c in &self.all_collections {
            *counts_by_dim.entry(c.dimension.as_str()).or_insert(0) += 1;
        }
        let order = self.effective_dim_order();
        let enabled_order = crate::categorizer::enabled_dimension_order(&self.config);
        let active_style = self.config.naming_style.as_str();
        let matched_preset = self.matching_preset();

        // Left: Naming Style + Preview + 11 Reorderable Dimension Cards
        let dim_cards = v_flex()
            .gap(px(6.0))
            .children(order.iter().enumerate().map(|(idx, key)| {
                let (title, desc) = dim_meta_i18n(key, lang);
                let cnt = counts_by_dim.get(key.as_str()).copied().unwrap_or(0);
                let enabled = *self.config.dimensions.get(key).unwrap_or(&true);
                let slot_raw = crate::categorizer::format_dimension_slot_badge(
                    key,
                    active_style,
                    &enabled_order,
                );
                let slot = match lang {
                    crate::i18n::UiLang::ZhCn => slot_raw,
                    crate::i18n::UiLang::ZhTw => slot_raw
                        .replace("置顶", "置頂")
                        .replace("沉底", "沉底"),
                    crate::i18n::UiLang::En => slot_raw
                        .replace("#置顶", "#Pin")
                        .replace("~沉底", "~Sink"),
                };
                let key_chk = key.clone();
                let order_up = order.clone();
                let order_dn = order.clone();
                let can_up = idx > 0;
                let can_dn = idx + 1 < order.len();

                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(11.0))
                    .py(px(8.0))
                    .rounded(RADIUS_MD)
                    .bg(if enabled {
                        rgba(0x070b13cc)
                    } else {
                        rgba(0x070b1366)
                    })
                    .border_1()
                    .border_color(hairline())
                    .opacity(if enabled { 1.0 } else { 0.62 })
                    .hover(|s| s.border_color(accent_border()).opacity(1.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                Switch::new(("dim-sw", idx))
                                    .small()
                                    .checked(enabled)
                                    .on_click(cx.listener(move |this, checked, window, cx| {
                                        this.apply_config_patch(
                                            json!({"dimensions": { key_chk.clone(): *checked }}),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(pill(slot, PillTone::Muted))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if enabled { text_bright() } else { muted_color() })
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .truncate()
                                            .child(desc),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .child(pill(
                                match lang {
                                    crate::i18n::UiLang::ZhCn => format!("{} 个分类", cnt),
                                    crate::i18n::UiLang::ZhTw => format!("{} 個分類", cnt),
                                    crate::i18n::UiLang::En => format!("{} cols", cnt),
                                },
                                PillTone::Muted,
                            ))
                            .child(
                                Button::new(("dim-up", idx))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::ChevronUp)
                                    .disabled(!can_up)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if idx > 0 {
                                            let mut next = order_up.clone();
                                            next.swap(idx, idx - 1);
                                            this.apply_config_patch(
                                                json!({"dimension_order": next}),
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(
                                Button::new(("dim-dn", idx))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::ChevronDown)
                                    .disabled(!can_dn)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if idx + 1 < order_dn.len() {
                                            let mut next = order_dn.clone();
                                            next.swap(idx, idx + 1);
                                            this.apply_config_patch(
                                                json!({"dimension_order": next}),
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                    )
            }));

        let left_card = card()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::SortAscending,
                        lang.t(
                            "分类维度开关与 Steam 侧边栏排序",
                            "分類維度開關與 Steam 側邊欄排序",
                            "Dimensions & Steam Sidebar Order",
                        ),
                        lang.t(
                            "切换开关或点击上下箭头决定它们在 Steam 侧边栏的顺序",
                            "切換開關或點擊上下箭頭決定它們在 Steam 側邊欄的順序",
                            "Toggle dimensions or reorder with arrows to control Steam sidebar order",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("btn-reset-dim-order")
                                .ghost()
                                .small()
                                .icon(IconName::RotateCw)
                                .label(lang.t("恢复默认", "恢復預設", "Reset"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_config_patch(
                                        json!({"dimension_order": default_dimension_order()}),
                                        Some(lang.t(
                                            "已恢复默认分类维度排序",
                                            "已恢復預設分類維度排序",
                                            "Restored default dimension order",
                                        )),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                    ),
            )
            // Naming styles selector
            .child(
                v_flex()
                    .gap(px(7.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_color())
                            .child(lang.t(
                                "Steam 侧边栏命名与排序方案（已按 Steam 客户端真实排序校准）",
                                "Steam 側邊欄命名與排序方案（已依 Steam 用戶端真實排序校準）",
                                "Steam sidebar naming & sorting style (calibrated to Steam client sort order)",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(NAMING_STYLE_KEYS.iter().map(|&k| {
                                let title = naming_style_label(k, lang);
                                let is_on = active_style == k
                                    || (k == "emoji_sorted" && active_style == "emoji");
                                div()
                                    .id(SharedString::from(format!("rs-{}", k)))
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(RADIUS_SM)
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .border_1()
                                    .border_color(if is_on {
                                        accent_border()
                                    } else {
                                        hairline()
                                    })
                                    .bg(if is_on {
                                        accent_tint()
                                    } else {
                                        rgba(0x070b13b8).into()
                                    })
                                    .text_color(if is_on { text_bright() } else { muted_color() })
                                    .hover(|s| s.text_color(text_bright()))
                                    .child(title)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_config_patch(
                                            json!({"naming_style": k}),
                                            None,
                                            window,
                                            cx,
                                        );
                                    }))
                            })),
                    )
                    .child(
                        recessed_well()
                            .p(px(10.0))
                            .text_xs()
                            .text_color(rgb(0xbae6fd))
                            .child(self.naming_preview_text()),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .pt(px(2.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(text_color())
                                    .child(lang.t(
                                        "组内按逻辑进度编号（1.正在游玩 → 2.全成就 → 8.从未游玩，避免汉字码点乱序）",
                                        "組內按邏輯進度編號（1.正在遊玩 → 2.全成就 → 8.從未遊玩，避免漢字碼點亂序）",
                                        "Number sub-items logically (1. Playing → 2. 100% → 8. Unplayed)",
                                    )),
                            )
                            .child(
                                Switch::new("sw-rules-sub-order")
                                    .small()
                                    .checked(self.config.sub_item_logical_order)
                                    .on_click(cx.listener(|this, checked, window, cx| {
                                        this.apply_config_patch(
                                            json!({"sub_item_logical_order": *checked}),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(dim_cards);

        // Right: Presets + Anti-Clutter Threshold Steppers + Isolation Switches
        let preset_card_fn = |k: &'static str,
                              icon: IconName,
                              title: &'static str,
                              desc: &'static str,
                              cx: &mut Context<Self>| {
            let is_on = matched_preset == Some(k);
            v_flex()
                .id(SharedString::from(format!("pc-{}", k)))
                .flex_1()
                .min_w_0()
                .p(px(12.0))
                .rounded(RADIUS_MD)
                .cursor_pointer()
                .border_1()
                .border_color(if is_on { accent_border() } else { hairline() })
                .bg(if is_on {
                    accent_tint()
                } else {
                    rgba(0x070b13b8).into()
                })
                .hover(|s| s.border_color(accent_border()))
                .gap(px(5.0))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(svg_icon(
                            icon,
                            14.0,
                            if is_on { accent_color() } else { muted_color() },
                        ))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(text_bright())
                                .child(title),
                        ),
                )
                .child(div().text_xs().text_color(muted_color()).child(desc))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some((pname, patch)) = preset_patch(k) {
                        this.apply_config_patch(
                            patch,
                            Some(&format!("已切换为「{}」", pname)),
                            window,
                            cx,
                        );
                    }
                }))
        };

        let stepper = |id_base: &'static str,
                       label: &'static str,
                       hint: &'static str,
                       field_key: &'static str,
                       val: usize,
                       min: usize,
                       max: usize,
                       cx: &mut Context<Self>| {
            h_flex()
                .items_center()
                .justify_between()
                .p(px(10.0))
                .rounded(RADIUS_MD)
                .bg(rgba(0x070b13b8))
                .border_1()
                .border_color(hairline())
                .child(
                    v_flex()
                        .child(div().text_xs().text_color(text_color()).child(label))
                        .child(div().text_xs().text_color(muted_color()).child(hint)),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Button::new((id_base, 0usize))
                                .secondary()
                                .xsmall()
                                .icon(IconName::Minus)
                                .disabled(val <= min)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let next = val.saturating_sub(1).max(min);
                                    this.apply_config_patch(
                                        json!({ field_key: next }),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .w(px(30.0))
                                .text_center()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(accent_color())
                                .child(val.to_string()),
                        )
                        .child(
                            Button::new((id_base, 1usize))
                                .secondary()
                                .xsmall()
                                .icon(IconName::Plus)
                                .disabled(val >= max)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let next = (val + 1).min(max);
                                    this.apply_config_patch(
                                        json!({ field_key: next }),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
        };

        let iso_row = |id: &'static str,
                       label: &'static str,
                       checked: bool,
                       on_toggle: Box<dyn Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static>| {
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .py(px(3.0))
                .child(div().flex_1().min_w_0().text_xs().text_color(text_color()).child(label))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Switch::new(id).small().checked(checked).on_click(on_toggle)),
                )
        };

        let right_col = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(14.0))
            .child(
                card()
                    .gap(px(10.0))
                    .child(section_header(
                        IconName::Star,
                        lang.t("一键场景预设", "一鍵場景預設", "Quick Presets"),
                        lang.t(
                            "快速切换整套分类粒度，再按需微调下方防碎片参数",
                            "快速切換整套分類粒度，再依需求微調下方防碎片參數",
                            "Switch overall granularity in one click, then fine-tune thresholds below",
                        ),
                    ))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(preset_card_fn(
                                "clean_large",
                                IconName::Star,
                                lang.t("精简清爽（千款大库推荐）", "精簡清爽（千款大庫推薦）", "Clean Large Library"),
                                lang.t(
                                    "保留状态、题材、联机、特性与隔离；单游戏≤2题材，同系列≥4部独立分组",
                                    "保留狀態、題材、連線、特性與隔離；單遊戲≤2題材，同系列≥4部獨立分組",
                                    "Status, genres, multiplayer, features & isolation; ≤2 genres/game, ≥4 games/series",
                                ),
                                cx,
                            ))
                            .child(preset_card_fn(
                                "balanced",
                                IconName::LayoutDashboard,
                                lang.t("均衡全能（默认推荐）", "均衡全能（預設推薦）", "Balanced (Default)"),
                                lang.t(
                                    "主流维度 + 系列/厂商聚合；同系列≥3部、同厂商≥5部独立分组",
                                    "主流維度 + 系列/廠商聚合；同系列≥3部、同廠商≥5部獨立分組",
                                    "Core dimensions + series/studio grouping (≥3 per series, ≥5 per studio)",
                                ),
                                cx,
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(preset_card_fn(
                                "minimal",
                                IconName::Frame,
                                lang.t("极简题材与状态", "極簡題材與狀態", "Minimal"),
                                lang.t(
                                    "只分「游玩状态」「精细题材」与「特殊隔离」，最清爽",
                                    "只分「遊玩狀態」「精細題材」與「特殊隔離」，最清爽",
                                    "Only Play Status, Fine-Grained Genres, and Special Isolation",
                                ),
                                cx,
                            ))
                            .child(preset_card_fn(
                                "full",
                                IconName::Map,
                                lang.t("极客全维度", "極客全維度", "Full (All 11 Dimensions)"),
                                lang.t(
                                    "开启全部 11 大维度（含口碑、年代、体量、系列、厂商）",
                                    "開啟全部 11 大維度（含口碑、年代、體量、系列、廠商）",
                                    "Enables all 11 dimensions (including reviews, era, length, series & studios)",
                                ),
                                cx,
                            )),
                    ),
            )
            .child(
                card()
                    .gap(px(10.0))
                    .child(section_header(
                        IconName::Settings2,
                        lang.t("防碎片阈值与边缘隔离", "防碎片閾值與邊緣隔離", "Anti-Clutter Thresholds & Isolation"),
                        lang.t(
                            "调整数值或切换开关后立即自动重新计算分类",
                            "調整數值或切換開關後立即自動重新計算分類",
                            "Adjust thresholds or toggles — collections recalculate automatically",
                        ),
                    ))
                    .child(stepper(
                        "st-genres",
                        lang.t("单游戏最多归入几个题材", "單遊戲最多歸入幾個題材", "Max genres per game"),
                        lang.t("推荐 2~3", "推薦 2~3", "Recommended: 2–3"),
                        "max_genres_per_game",
                        self.config.max_genres_per_game,
                        1,
                        8,
                        cx,
                    ))
                    .child(stepper(
                        "st-series",
                        lang.t("同系列至少几部才独立分组", "同系列至少幾部才獨立分組", "Min games to form a Series"),
                        lang.t("千款大库推荐 3~5", "千款大庫推薦 3~5", "Recommended: 3–5 for large libraries"),
                        "min_series_size",
                        self.config.min_series_size,
                        2,
                        20,
                        cx,
                    ))
                    .child(stepper(
                        "st-dev",
                        lang.t("同厂商至少几部才独立分组", "同廠商至少幾部才獨立分組", "Min games per Developer"),
                        lang.t("千款大库推荐 5~10", "千款大庫推薦 5~10", "Recommended: 5–10 for large libraries"),
                        "min_developer_games",
                        self.config.min_developer_games,
                        2,
                        50,
                        cx,
                    ))
                    .child({
                        let cur_mode = self.config.developer_aggregation_mode.trim().to_lowercase();
                        let active_mode = if cur_mode == "developers_only" || cur_mode == "all" {
                            cur_mode.as_str()
                        } else {
                            "curated"
                        };
                        let mode_hint = match active_mode {
                            "developers_only" => lang.t(
                                "仅按游戏开发商全量聚合（不包含发行商）",
                                "僅依遊戲開發商全量聚合（不包含發行商）",
                                "Group all developers only (excludes publishers)",
                            ),
                            "all" => lang.t(
                                "全量同时聚合所有开发商与发行商（大库分类较多）",
                                "全量同時聚合所有開發商與發行商（大庫分類較多）",
                                "Group all developers & publishers (large libraries may produce many collections)",
                            ),
                            _ => lang.t(
                                "仅聚合主流大厂与精品独立厂牌（同时查开发商+发行商，过滤喜加一小厂）",
                                "僅聚合主流大廠與精品獨立廠牌（同時查開發商+發行商，過濾喜加一小廠）",
                                "Curated major publishers & boutique studios only (cleanest for large libraries)",
                            ),
                        };
                        let modes: [(&str, &str); 3] = [
                            ("curated", lang.t("仅知名厂牌", "僅知名廠牌", "Curated")),
                            ("developers_only", lang.t("仅开发商", "僅開發商", "Devs Only")),
                            ("all", lang.t("开发商 + 发行商", "開發商 + 發行商", "Devs + Pubs")),
                        ];
                        let mut seg = h_flex().flex_wrap().gap(px(4.0));
                        for (idx, (key, lbl)) in modes.iter().enumerate() {
                            let selected = active_mode == *key;
                            let k = (*key).to_string();
                            let btn = Button::new(("dev-mode", idx))
                                .xsmall()
                                .label(*lbl)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_config_patch(
                                        json!({"developer_aggregation_mode": k}),
                                        None,
                                        window,
                                        cx,
                                    );
                                }));
                            seg = seg.child(if selected { btn.primary() } else { btn.secondary() });
                        }
                        v_flex()
                            .w_full()
                            .gap(px(8.0))
                            .p(px(10.0))
                            .rounded(RADIUS_MD)
                            .bg(rgba(0x070b13b8))
                            .border_1()
                            .border_color(hairline())
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(text_color())
                                            .child(lang.t(
                                                "厂商聚合模式",
                                                "廠商聚合模式",
                                                "Studio Aggregation Mode",
                                            )),
                                    )
                                    .child(div().flex_shrink_0().child(seg)),
                            )
                            .child(div().text_xs().text_color(muted_color()).child(mode_hint))
                    })
                    .child(stepper(
                        "st-mincol",
                        lang.t("单个分类最少几款游戏才保留", "單個分類最少幾款遊戲才保留", "Min games to keep a collection"),
                        lang.t("过滤零散小分类", "過濾零散小分類", "Filters tiny fragment collections"),
                        "min_collection_size",
                        self.config.min_collection_size,
                        1,
                        20,
                        cx,
                    ))
                    .child(divider())
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(iso_row(
                                "sw-sep-sub-studios",
                                lang.t(
                                    "旗下工作室单独列出（关闭时默认归并至母公司）",
                                    "旗下工作室單獨列出（關閉時預設歸併至母公司）",
                                    "List subsidiary studios separately (off = roll up to parent)",
                                ),
                                self.config.separate_subsidiary_studios,
                                Box::new(cx.listener(|this, checked, window, cx| {
                                    this.apply_config_patch(
                                        json!({"separate_subsidiary_studios": *checked}),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                            ))
                            .child(iso_row(
                                "sw-ex-nsfw",
                                lang.t(
                                    "成人 / R18 游戏独立隔离（不混入常规题材，不误伤主流大作）",
                                    "成人 / R18 遊戲獨立隔離（不混入常規題材，不誤傷主流大作）",
                                    "Isolate adult / R18 games from general genre collections",
                                ),
                                self.config.exclude_nsfw_from_general,
                                Box::new(cx.listener(|this, checked, window, cx| {
                                    this.apply_config_patch(
                                        json!({"exclude_nsfw_from_general": *checked}),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                            ))
                            .child(iso_row(
                                "sw-ex-tools",
                                lang.t(
                                    "软件、工具、原声带、测试服不参与游戏题材分类",
                                    "軟體、工具、原聲帶、測試服不參與遊戲題材分類",
                                    "Exclude software, tools, soundtracks & playtests from game genres",
                                ),
                                self.config.exclude_tools_from_genres,
                                Box::new(cx.listener(|this, checked, window, cx| {
                                    this.apply_config_patch(
                                        json!({"exclude_tools_from_genres": *checked}),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                            ))
                            .child(iso_row(
                                "sw-ex-hidden",
                                lang.t(
                                    "忽略 Steam 中已隐藏的游戏（不把隐藏游戏算进分类）",
                                    "忽略 Steam 中已隱藏的遊戲（不把隱藏遊戲算進分類）",
                                    "Exclude games hidden in Steam from regular collections",
                                ),
                                self.config.exclude_hidden_games,
                                Box::new(cx.listener(|this, checked, window, cx| {
                                    this.apply_config_patch(
                                        json!({"exclude_hidden_games": *checked}),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                            ))
                            .child(iso_row(
                                "sw-ex-unowned-hist",
                                lang.t(
                                    "过滤非库内历史试玩 / 免费周末 / 已移除 Demo 残留（重新扫描生效）",
                                    "過濾非庫內歷史試玩 / 免費週末 / 已移除 Demo 殘留（重新掃描生效）",
                                    "Filter unowned free-weekend & removed demo history from localconfig (re-scan to apply)",
                                ),
                                self.config.exclude_unowned_history,
                                Box::new(cx.listener(|this, checked, window, cx| {
                                    this.apply_config_patch(
                                        json!({"exclude_unowned_history": *checked}),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                            )),
                    ),
            );

        h_flex()
            .w_full()
            .gap(px(16.0))
            .items_start()
            .child(left_card)
            .child(right_col)
    }

    fn render_rules_custom(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.ui_lang();
        let cstat = crate::catalog::catalog_status();
        let src_lbl = match cstat.source.as_str() {
            "remote" => lang.t("已热更新", "已熱更新", "Live"),
            "cached" => lang.t("本地缓存", "本機快取", "Cached"),
            _ => lang.t("内置基线", "內建基線", "Bundled"),
        };

        let catalog_intro_card = card()
            .w_full()
            .p(px(14.0))
            .bg(accent_tint())
            .border_color(accent_border())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(5.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .child(svg_icon(IconName::BookOpen, 15.0, accent_color()))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_bright())
                                            .child(lang.t(
                                                "SteamFolio 社区分类规则库（自动热更新）",
                                                "SteamFolio 社群分類規則庫（自動熱更新）",
                                                "SteamFolio Community Rules Catalog (Auto Hot-Update)",
                                            )),
                                    )
                                    .child(pill(
                                        format!("v{} · {}", cstat.version, src_lbl),
                                        if cstat.source == "embedded" {
                                            PillTone::Muted
                                        } else {
                                            PillTone::Ok
                                        },
                                    ))
                                    .child(pill(
                                        format!(
                                            "{} {} · {} {} · {} {} · {} {}",
                                            cstat.series_count,
                                            lang.t("系列", "系列", "series"),
                                            cstat.studios_count,
                                            lang.t("厂牌", "廠牌", "studios"),
                                            cstat.subsidiary_count,
                                            lang.t("族谱", "族譜", "subsidiaries"),
                                            cstat.overrides_count,
                                            lang.t("AppID纠偏", "AppID糾偏", "overrides"),
                                        ),
                                        PillTone::Accent,
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .child(lang.t(
                                        "下方用于配置仅对你生效的本地规则；而全站通用的系列词典、精选厂牌、母子公司族谱与单作纠偏均由在线规则库驱动。遇到归类偏差可前往规则库查看客户端判定路径并用 Steam 一键提交纠偏。",
                                        "下方用於設定僅對你生效的本機規則；而全站通用的系列詞典、精選廠牌、母子公司族譜與單作糾偏均由線上規則庫驅動。遇到歸類偏差可前往規則庫查看用戶端判定路徑並用 Steam 一鍵提交糾偏。",
                                        "Configure personal local rules below; shared series dictionaries, studio trees, and AppID overrides are powered by the online catalog. Inspect client logic or submit fixes via Steam login.",
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                Button::new("rules-catalog-refresh")
                                    .secondary()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .disabled(self.catalog_checking)
                                    .label(if self.catalog_checking {
                                        lang.t("检查中...", "檢查中...", "Checking...")
                                    } else {
                                        lang.t("检查热更新", "檢查熱更新", "Check Update")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.spawn_catalog_update_check(true, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("rules-catalog-open")
                                    .primary()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label(lang.t(
                                        "打开规则库 & 诊断",
                                        "開啟規則庫 & 診斷",
                                        "Open Catalog & Diagnostics",
                                    ))
                                    .on_click(|_, _, _| {
                                        let _ = open::that(crate::catalog::CATALOG_PORTAL_URL);
                                    }),
                            ),
                    ),
            );

        let alias_card = card()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Replace,
                        lang.t("关键词归并系列（零正则）", "關鍵字歸併系列（零正則）", "Keyword Series Aliases"),
                        lang.t(
                            "把标题含指定关键词的游戏全部合并到同一个系列分类",
                            "把標題含指定關鍵字的遊戲全部合併到同一個系列分類",
                            "Group titles matching any keyword into one unified series",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("btn-add-sa")
                                .primary()
                                .small()
                                .icon(IconName::Plus)
                                .label(lang.t("添加归并", "新增歸併", "Add Alias"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_add_series_alias_dialog(window, cx);
                                })),
                        ),
                    ),
            )
            .child(if self.config.series_aliases.is_empty() {
                empty_box(match lang {
                    crate::i18n::UiLang::ZhCn => format!(
                        "暂无本地自定义系列归并（规则库已内置 {} 个知名系列、同厂商同前缀与 Wikidata 权威归类）",
                        cstat.series_count
                    ),
                    crate::i18n::UiLang::ZhTw => format!(
                        "暫無本機自訂系列歸併（規則庫已內建 {} 個知名系列、同廠商同前綴與 Wikidata 權威歸類）",
                        cstat.series_count
                    ),
                    crate::i18n::UiLang::En => format!(
                        "No local series aliases yet ({} curated franchises + Wikidata auto-detected)",
                        cstat.series_count
                    ),
                })
                .into_any_element()
            } else {
                v_flex()
                    .gap(px(8.0))
                    .children(self.config.series_aliases.iter().enumerate().map(|(idx, item)| {
                        h_flex()
                            .items_center()
                            .justify_between()
                            .p(px(10.0))
                            .rounded(RADIUS_MD)
                            .bg(rgba(0x070b13b8))
                            .border_1()
                            .border_color(hairline())
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_bright())
                                            .child(item.series_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(format!(
                                                "{}{}",
                                                lang.t("标题包含任一关键词：", "標題包含任一關鍵字：", "Keywords: "),
                                                item.keywords.join(" / ")
                                            )),
                                    ),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Button::new(("del-sa", idx))
                                        .danger()
                                        .xsmall()
                                        .icon(IconName::Delete)
                                        .label(lang.t("删除", "刪除", "Delete"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let mut next = this.config.series_aliases.clone();
                                            if idx < next.len() {
                                                next.remove(idx);
                                            }
                                            this.apply_config_patch(
                                                json!({"series_aliases": next}),
                                                Some(lang.t("已删除系列归并规则", "已刪除系列歸併規則", "Deleted series alias")),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                            )
                    }))
                    .into_any_element()
            });

        let custom_card = card()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::FolderOpen,
                        lang.t("自定义条件规则（专属收藏夹）", "自訂條件規則（專屬收藏夾）", "Custom Collection Rules"),
                        lang.t(
                            "按标签、开发商、游戏名关键词或 AppID 创建自定义置顶分类",
                            "依標籤、開發商、遊戲名關鍵字或 AppID 建立自訂置頂分類",
                            "Create pinned collections by tags, developers, regex, or AppIDs",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("btn-add-cr")
                                .primary()
                                .small()
                                .icon(IconName::Plus)
                                .label(lang.t("添加规则", "新增規則", "Add Rule"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_add_custom_rule_dialog(window, cx);
                                })),
                        ),
                    ),
            )
            .child(if self.config.custom_rules.is_empty() {
                empty_box(lang.t(
                    "暂无自定义规则，点击右上角「添加规则」创建。",
                    "暫無自訂規則，點擊右上角「新增規則」建立。",
                    "No custom rules yet — click Add Rule above to create one.",
                ))
                .into_any_element()
            } else {
                v_flex()
                    .gap(px(8.0))
                    .children(self.config.custom_rules.iter().enumerate().map(|(idx, r)| {
                        let mut conds = Vec::new();
                        if !r.name_regex.is_empty() {
                            conds.push(format!("{}{}", lang.t("正则:", "正則:", "Regex: "), r.name_regex));
                        }
                        if !r.tags_any.is_empty() {
                            conds.push(format!("{}{}", lang.t("任一标签:", "任一標籤:", "Tags: "), r.tags_any.join(",")));
                        }
                        if !r.developers_any.is_empty() {
                            conds.push(format!("{}{}", lang.t("开发商:", "開發商:", "Devs: "), r.developers_any.join(",")));
                        }
                        if !r.app_ids.is_empty() {
                            conds.push(format!("AppID: {}", r.app_ids.len()));
                        }
                        h_flex()
                            .items_center()
                            .justify_between()
                            .p(px(10.0))
                            .rounded(RADIUS_MD)
                            .bg(rgba(0x070b13b8))
                            .border_1()
                            .border_color(hairline())
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_bright())
                                            .child(r.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(if conds.is_empty() {
                                                lang.t("无条件", "無條件", "No conditions").into()
                                            } else {
                                                conds.join(" · ")
                                            }),
                                    ),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Button::new(("del-cr", idx))
                                        .danger()
                                        .xsmall()
                                        .icon(IconName::Delete)
                                        .label(lang.t("删除", "刪除", "Delete"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let mut next = this.config.custom_rules.clone();
                                            if idx < next.len() {
                                                next.remove(idx);
                                            }
                                            this.apply_config_patch(
                                                json!({"custom_rules": next}),
                                                Some(lang.t("已删除自定义规则", "已刪除自訂規則", "Deleted custom rule")),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                            )
                    }))
                    .into_any_element()
            });

        v_flex()
            .w_full()
            .gap(px(14.0))
            .child(catalog_intro_card)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(16.0))
                    .items_start()
                    .child(alias_card)
                    .child(custom_card),
            )
    }

    fn render_rules_edits(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.ui_lang();
        let mut col_rows: Vec<(String, PillTone, String, &'static str, String)> = Vec::new();
        for (src, target) in &self.config.category_merges {
            col_rows.push((
                lang.t("合并", "合併", "Merge").into(),
                PillTone::Accent,
                format!("{} → {}", src, target),
                "merge",
                src.clone(),
            ));
        }
        for (from, to) in &self.config.category_renames {
            col_rows.push((
                lang.t("改名", "改名", "Rename").into(),
                PillTone::Ok,
                format!("{} → {}", from, to),
                "rename",
                from.clone(),
            ));
        }
        for name in &self.config.ignored_collections {
            col_rows.push((
                lang.t("已屏蔽", "已隱藏", "Hidden").into(),
                PillTone::Danger,
                name.clone(),
                "ignore",
                name.clone(),
            ));
        }
        col_rows.sort_by(|a, b| a.2.cmp(&b.2));

        // Group per-game manual_add / manual_exclude entries by AppID
        let game_name_map: HashMap<u64, String> = self
            .all_games
            .iter()
            .map(|g| (g.app_id, g.display_name_for(&self.config.language)))
            .collect();
        let mut game_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for (k, v) in &self.config.manual_add {
            if !v.is_empty() {
                game_keys.insert(k.clone());
            }
        }
        for (k, v) in &self.config.manual_exclude {
            if !v.is_empty() {
                game_keys.insert(k.clone());
            }
        }

        // (key_str, opt_aid, display_name, adds, excludes)
        let mut game_groups: Vec<(String, Option<u64>, String, Vec<String>, Vec<String>)> =
            Vec::with_capacity(game_keys.len());
        let mut game_edits_total = 0usize;
        for key in game_keys {
            let opt_aid = key.parse::<u64>().ok();
            let title = opt_aid
                .and_then(|aid| game_name_map.get(&aid).cloned())
                .unwrap_or_else(|| format!("AppID {}", key));
            let adds = self
                .config
                .manual_add
                .get(&key)
                .cloned()
                .unwrap_or_default();
            let excludes = self
                .config
                .manual_exclude
                .get(&key)
                .cloned()
                .unwrap_or_default();
            if adds.is_empty() && excludes.is_empty() {
                continue;
            }
            game_edits_total += adds.len() + excludes.len();
            game_groups.push((key, opt_aid, title, adds, excludes));
        }
        game_groups.sort_by(|a, b| a.2.to_lowercase().cmp(&b.2.to_lowercase()).then(a.0.cmp(&b.0)));

        let col_edits_total = col_rows.len();
        let total_edits = col_edits_total + game_edits_total;
        let game_count = game_groups.len();

        let summary_bar = card().p(px(12.0)).child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(svg_icon(IconName::Undo2, 15.0, accent_color()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_bright())
                                .child(match lang {
                                    crate::i18n::UiLang::ZhCn => format!(
                                        "共 {} 条手动微调（分类级 {} 条 · 单游戏 {} 条 / {} 款游戏）",
                                        total_edits, col_edits_total, game_edits_total, game_count
                                    ),
                                    crate::i18n::UiLang::ZhTw => format!(
                                        "共 {} 條手動微調（分類級 {} 條 · 單遊戲 {} 條 / {} 款遊戲）",
                                        total_edits, col_edits_total, game_edits_total, game_count
                                    ),
                                    crate::i18n::UiLang::En => format!(
                                        "{} total manual edit(s) ({} collection · {} per-game across {} game(s))",
                                        total_edits, col_edits_total, game_edits_total, game_count
                                    ),
                                }),
                        ),
                )
                .child(
                    div().flex_shrink_0().child(
                        Button::new("btn-reset-all-edits")
                            .danger()
                            .small()
                            .icon(IconName::RotateCw)
                            .label(lang.t("全部恢复默认", "全部恢復預設", "Reset All"))
                            .disabled(total_edits == 0)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let desc = match lang {
                                    crate::i18n::UiLang::ZhCn => format!(
                                        "确定撤销全部 {} 条手动微调（含 {} 条分类合并/改名/屏蔽与 {} 条单游戏添加/排除/移动）吗？",
                                        total_edits, col_edits_total, game_edits_total
                                    ),
                                    crate::i18n::UiLang::ZhTw => format!(
                                        "確定復原全部 {} 條手動微調（含 {} 條分類合併/改名/隱藏與 {} 條單遊戲新增/排除/移動）嗎？",
                                        total_edits, col_edits_total, game_edits_total
                                    ),
                                    crate::i18n::UiLang::En => format!(
                                        "Reset all {} manual edit(s) ({} collection-level and {} per-game overrides)?",
                                        total_edits, col_edits_total, game_edits_total
                                    ),
                                };
                                this.open_confirm_dialog(
                                    lang.t("恢复全部默认分类", "恢復全部預設分類", "Reset All Manual Edits"),
                                    desc,
                                    lang.t("确认恢复", "確認恢復", "Reset All"),
                                    move |app, window, cx| {
                                        app.inspector_selected_existing.clear();
                                        app.picker_selected_collections.clear();
                                        app.apply_config_patch(
                                            json!({
                                                "category_merges": {},
                                                "category_renames": {},
                                                "ignored_collections": [],
                                                "manual_add": {},
                                                "manual_exclude": {}
                                            }),
                                            Some(lang.t(
                                                "已恢复全部默认分类与单游戏微调",
                                                "已恢復全部預設分類與單遊戲微調",
                                                "All manual edits cleared",
                                            )),
                                            window,
                                            cx,
                                        );
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    ),
                ),
        );

        // Card 1: Per-Game Manual Overrides (Add / Exclude / Move)
        let game_edits_card = card()
            .w_full()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Inspector,
                        lang.t(
                            "单游戏分类微调（手动添加 / 排除 / 移动）",
                            "單遊戲分類微調（手動新增 / 排除 / 移動）",
                            "Per-Game Manual Overrides (Add / Exclude / Move)",
                        ),
                        lang.t(
                            "在游戏详情或右键菜单执行的添加、移动与排除记录均保存在此，可单条撤销或按游戏重置",
                            "在遊戲詳情或右鍵選單執行的新增、移動與排除紀錄均儲存於此，可單條復原或按遊戲重設",
                            "Per-game additions, moves, and exclusions are tracked here and can be undone individually or per game",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("btn-reset-game-edits")
                                .secondary()
                                .small()
                                .icon(IconName::RotateCw)
                                .label(lang.t("清空单游戏微调", "清空單遊戲微調", "Clear Game Edits"))
                                .disabled(game_edits_total == 0)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let desc = match lang {
                                        crate::i18n::UiLang::ZhCn => format!(
                                            "确定清空全部 {} 款游戏的 {} 条单游戏微调（手动添加与排除）吗？分类级的合并/改名/屏蔽将保留。",
                                            game_count, game_edits_total
                                        ),
                                        crate::i18n::UiLang::ZhTw => format!(
                                            "確定清空全部 {} 款遊戲的 {} 條單遊戲微調（手動新增與排除）嗎？分類級的合併/改名/隱藏將保留。",
                                            game_count, game_edits_total
                                        ),
                                        crate::i18n::UiLang::En => format!(
                                            "Clear all {} per-game override(s) across {} game(s)? Collection merges/renames will be kept.",
                                            game_edits_total, game_count
                                        ),
                                    };
                                    this.open_confirm_dialog(
                                        lang.t("清空单游戏微调", "清空單遊戲微調", "Clear Per-Game Edits"),
                                        desc,
                                        lang.t("确认清空", "確認清空", "Clear"),
                                        move |app, window, cx| {
                                            app.inspector_selected_existing.clear();
                                            app.picker_selected_collections.clear();
                                            app.apply_config_patch(
                                                json!({
                                                    "manual_add": {},
                                                    "manual_exclude": {}
                                                }),
                                                Some(lang.t(
                                                    "已清空全部单游戏分类微调",
                                                    "已清空全部單遊戲分類微調",
                                                    "Cleared all per-game overrides",
                                                )),
                                                window,
                                                cx,
                                            );
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                    ),
            )
            .child(if game_groups.is_empty() {
                empty_box(lang.t(
                    "尚未对任何单款游戏执行手动添加、移动或排除分类",
                    "尚未對任何單款遊戲執行手動新增、移動或排除分類",
                    "No per-game manual additions, moves, or exclusions yet",
                ))
                .into_any_element()
            } else {
                v_flex()
                    .gap(px(8.0))
                    .children(game_groups.into_iter().enumerate().map(
                        |(g_idx, (key, opt_aid, title, adds, excludes))| {
                            let item_cnt = adds.len() + excludes.len();
                            let key_reset = key.clone();
                            let title_reset = title.clone();
                            let sub_rows: Vec<(bool, String)> = adds
                                .into_iter()
                                .map(|c| (true, c))
                                .chain(excludes.into_iter().map(|c| (false, c)))
                                .collect();

                            v_flex()
                                .p(px(10.0))
                                .gap(px(7.0))
                                .rounded(RADIUS_MD)
                                .bg(rgba(0x070b13b8))
                                .border_1()
                                .border_color(hairline())
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(px(7.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(text_bright())
                                                        .truncate()
                                                        .child(title),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_xs()
                                                        .text_color(subtle_color())
                                                        .child(format!("#{}", key)),
                                                )
                                                .child(
                                                    div().flex_shrink_0().child(pill(
                                                        match lang {
                                                            crate::i18n::UiLang::ZhCn => format!("{} 项", item_cnt),
                                                            crate::i18n::UiLang::ZhTw => format!("{} 項", item_cnt),
                                                            crate::i18n::UiLang::En => format!("{}", item_cnt),
                                                        },
                                                        PillTone::Muted,
                                                    )),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap(px(4.0))
                                                .when_some(opt_aid, |el, aid| {
                                                    el.child(
                                                        Button::new(("ge-inspect", g_idx))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(IconName::Inspector)
                                                            .label(lang.t("详情", "詳情", "Inspect"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.switch_tab(ActiveTab::Library, cx);
                                                                    this.open_game_inspector_sheet(
                                                                        aid, window, cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                })
                                                .child(
                                                    Button::new(("ge-reset", g_idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::RotateCw)
                                                        .label(lang.t("重置该游戏", "重設該遊戲", "Reset Game"))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                let mut ma = this.config.manual_add.clone();
                                                                let mut me = this.config.manual_exclude.clone();
                                                                ma.remove(&key_reset);
                                                                me.remove(&key_reset);
                                                                let msg = match lang {
                                                                    crate::i18n::UiLang::ZhCn => format!("已重置「{}」的全部微调", title_reset),
                                                                    crate::i18n::UiLang::ZhTw => format!("已重設「{}」的全部微調", title_reset),
                                                                    crate::i18n::UiLang::En => format!("Reset overrides for \"{}\"", title_reset),
                                                                };
                                                                this.apply_config_patch(
                                                                    json!({"manual_add": ma, "manual_exclude": me}),
                                                                    Some(&msg),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(4.0))
                                        .pl(px(4.0))
                                        .children(sub_rows.into_iter().enumerate().map(
                                            |(r_idx, (is_add, cname))| {
                                                let key_u = key.clone();
                                                let cat_u = cname.clone();
                                                h_flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.0))
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(RADIUS_SM)
                                                    .bg(rgba(0x0b122096))
                                                    .child(
                                                        h_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .items_center()
                                                            .gap(px(8.0))
                                                            .child(div().flex_shrink_0().child(pill(
                                                                if is_add {
                                                                    lang.t("+ 添加", "+ 新增", "+ Add")
                                                                } else {
                                                                    lang.t("- 排除", "- 排除", "- Exclude")
                                                                },
                                                                if is_add {
                                                                    PillTone::Ok
                                                                } else {
                                                                    PillTone::Warn
                                                                },
                                                            )))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_xs()
                                                                    .text_color(text_color())
                                                                    .child(cname),
                                                            ),
                                                    )
                                                    .child(
                                                        div().flex_shrink_0().child(
                                                            Button::new((
                                                                "ge-undo",
                                                                g_idx * 1000 + r_idx,
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(IconName::Undo2)
                                                            .label(lang.t("撤销", "復原", "Undo"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let patch = if is_add {
                                                                        let mut ma = this.config.manual_add.clone();
                                                                        if let Some(list) = ma.get_mut(&key_u) {
                                                                            list.retain(|x| x != &cat_u);
                                                                            if list.is_empty() {
                                                                                ma.remove(&key_u);
                                                                            }
                                                                        }
                                                                        json!({"manual_add": ma})
                                                                    } else {
                                                                        let mut me = this.config.manual_exclude.clone();
                                                                        if let Some(list) = me.get_mut(&key_u) {
                                                                            list.retain(|x| x != &cat_u);
                                                                            if list.is_empty() {
                                                                                me.remove(&key_u);
                                                                            }
                                                                        }
                                                                        json!({"manual_exclude": me})
                                                                    };
                                                                    this.apply_config_patch(
                                                                        patch,
                                                                        Some(lang.t(
                                                                            "已撤销该单游戏微调",
                                                                            "已復原該單遊戲微調",
                                                                            "Undid per-game override",
                                                                        )),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                    )
                                            },
                                        )),
                                )
                        },
                    ))
                    .into_any_element()
            });

        // Card 2: Collection-Level Edits (Merge / Rename / Hide)
        let col_edits_card = card()
            .w_full()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Replace,
                        lang.t(
                            "分类级调整（合并 / 重命名 / 屏蔽）",
                            "分類級調整（合併 / 重新命名 / 隱藏）",
                            "Collection-Level Edits (Merge / Rename / Hide)",
                        ),
                        lang.t(
                            "在「预览与整理」侧边栏执行的改名、屏蔽与批量合并记录均保存在此，可随时撤销",
                            "在「預覽與整理」側邊欄執行的改名、隱藏與批次合併紀錄均儲存於此，可隨時復原",
                            "Collection merges, renames, and hides performed in Preview are saved here",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("btn-reset-col-edits")
                                .secondary()
                                .small()
                                .icon(IconName::RotateCw)
                                .label(lang.t("清空分类级调整", "清空分類級調整", "Clear Collection Edits"))
                                .disabled(col_rows.is_empty())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_confirm_dialog(
                                        lang.t("清空分类级调整", "清空分類級調整", "Clear Collection Edits"),
                                        lang.t(
                                            "确定撤销全部手动合并、改名和屏蔽的分类吗？单游戏微调将保留。",
                                            "確定復原全部手動合併、改名與隱藏的分類嗎？單遊戲微調將保留。",
                                            "Undo all collection merges, renames, and hides? Per-game overrides will be kept.",
                                        )
                                        .into(),
                                        lang.t("确认清空", "確認清空", "Clear"),
                                        move |app, window, cx| {
                                            app.apply_config_patch(
                                                json!({
                                                    "category_merges": {},
                                                    "category_renames": {},
                                                    "ignored_collections": []
                                                }),
                                                Some(lang.t(
                                                    "已撤销全部分类级调整",
                                                    "已復原全部分類級調整",
                                                    "Cleared all collection-level edits",
                                                )),
                                                window,
                                                cx,
                                            );
                                        },
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                    ),
            )
            .child(if col_rows.is_empty() {
                empty_box(lang.t(
                    "尚未手动合并、改名或屏蔽任何分类",
                    "尚未手動合併、改名或隱藏任何分類",
                    "No manual merges, renames, or hidden collections yet",
                ))
                .into_any_element()
            } else {
                v_flex()
                    .gap(px(7.0))
                    .children(col_rows.into_iter().enumerate().map(|(idx, (badge, tone, text, kind, key))| {
                        h_flex()
                            .items_center()
                            .justify_between()
                            .p(px(10.0))
                            .rounded(RADIUS_MD)
                            .bg(rgba(0x070b13b8))
                            .border_1()
                            .border_color(hairline())
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_shrink_0().child(pill(badge, tone)))
                                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(text_color()).child(text)),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Button::new(("undo-ed", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Undo2)
                                        .label(lang.t("撤销", "復原", "Undo"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let patch = match kind {
                                                "merge" => {
                                                    let mut m = this.config.category_merges.clone();
                                                    m.remove(&key);
                                                    json!({"category_merges": m})
                                                }
                                                "rename" => {
                                                    let mut r = this.config.category_renames.clone();
                                                    r.remove(&key);
                                                    json!({"category_renames": r})
                                                }
                                                _ => {
                                                    let mut ig = this.config.ignored_collections.clone();
                                                    ig.retain(|x| x != &key);
                                                    json!({"ignored_collections": ig})
                                                }
                                            };
                                            this.apply_config_patch(
                                                patch,
                                                Some(lang.t("已撤销该分类调整", "已復原該分類調整", "Undid collection edit")),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                            )
                    }))
                    .into_any_element()
            });

        v_flex()
            .w_full()
            .gap(px(14.0))
            .child(summary_bar)
            .child(game_edits_card)
            .child(col_edits_card)
    }

    fn render_rules_sort_names(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.ui_lang();
        let sc = &self.config.sort_names;
        let entity = cx.entity().clone();
        let inp_series = self.sort_series_input.clone();

        let game_name_map: HashMap<u64, String> = self
            .all_games
            .iter()
            .map(|g| (g.app_id, g.display_name_for(&self.config.language)))
            .collect();

        // Top Config Card: Mode Selector + Clean/Protection Switches
        let mode_options = [
            ("english", lang.t("英文原名（推荐解决中英混排）", "英文原名（推薦解決中英混排）", "English Title (Recommended)")),
            ("schinese", lang.t("简体中文（无译名回退英文）", "簡體中文（無譯名回退英文）", "Simplified Chinese")),
            ("tchinese", lang.t("繁體中文（无译名回退简/英）", "繁體中文（無譯名回退簡/英）", "Traditional Chinese")),
        ];

        let cfg_card = card()
            .w_full()
            .flex_shrink_0()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::SortAscending,
                        lang.t(
                            "Steam 原生自定义排序名（云同步）",
                            "Steam 原生自訂排序名稱（雲端同步）",
                            "Steam Native Custom Sort Names (Cloud-Synced)",
                        ),
                        lang.t(
                            "写入 Steam 官方 cloud-storage-namespace-3.json：中文界面下也可按英文/简中/繁中统一排序，支持白名单与单游戏自定义覆写",
                            "寫入 Steam 官方 cloud-storage-namespace-3.json：中文介面下也可按英文/簡中/繁中統一排序，支援白名單與單遊戲自訂覆寫",
                            "Writes Valve's native cloud-storage-namespace-3.json (`sa`): unify library sorting with symbol cleanup, whitelists & per-game overrides",
                        ),
                    ))
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                Button::new("sn-sort-display-plugin")
                                    .ghost()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label(lang.t("标题显示插件", "標題顯示外掛", "Display Plugin"))
                                    .tooltip(lang.t(
                                        "Steam 排序名仅影响列表排序，不改变游戏显示标题；如需同时显示为标题，可配合 steam-sort-as-display 插件使用（点击前往 GitHub）",
                                        "Steam 排序名稱僅影響清單排序，不改變遊戲顯示標題；如需同時顯示為標題，可搭配 steam-sort-as-display 外掛使用（點擊前往 GitHub）",
                                        "Steam Sort As only affects sorting; to also display sort names as titles, use the steam-sort-as-display plugin (opens GitHub)",
                                    ))
                                    .on_click(|_, _, _| {
                                        let _ = open::that(
                                            "https://github.com/kuusei/steam-sort-as-display",
                                        );
                                    }),
                            )
                            .child(
                                Button::new("sn-refresh")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label(lang.t("重新计算", "重新計算", "Recalculate"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_env();
                                        this.refresh_sort_diff();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_wrap()
                            .child(
                                recessed_well()
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .border_color(if sc.enabled {
                                        accent_border()
                                    } else {
                                        hairline()
                                    })
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if sc.enabled {
                                                text_bright()
                                            } else {
                                                muted_color()
                                            })
                                            .child(lang.t(
                                                "启用自动统一排序名",
                                                "啟用自動統一排序名稱",
                                                "Enable Auto Sort Names",
                                            )),
                                    )
                                    .child(
                                        Switch::new("sn-sw-enabled")
                                            .small()
                                            .checked(sc.enabled)
                                            .on_click(cx.listener(|this, checked, window, cx| {
                                                let on = *checked;
                                                let msg = if on {
                                                    this.ui_lang().t(
                                                        "已开启排序名自动统一，可在下方预览变更",
                                                        "已開啟排序名稱自動統一，可在下方預覽變更",
                                                        "Auto sort-name unification enabled",
                                                    )
                                                } else {
                                                    this.ui_lang().t(
                                                        "已关闭排序名自动统一（单游戏自定义覆写仍可单独使用）",
                                                        "已關閉排序名稱自動統一（單遊戲自訂覆寫仍可單獨使用）",
                                                        "Auto sort-name unification disabled",
                                                    )
                                                };
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"enabled": on}}),
                                                    Some(msg),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .child(lang.t("目标语言：", "目標語言：", "Target:")),
                            )
                            .child(
                                recessed_well()
                                    .p(px(3.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .children(mode_options.into_iter().map(|(key, label)| {
                                        let is_on = sc.mode == key;
                                        div()
                                            .id(SharedString::from(format!("sn-mode-{}", key)))
                                            .px(px(10.0))
                                            .py(px(5.0))
                                            .rounded(RADIUS_SM)
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(if is_on {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .bg(if is_on {
                                                accent_tint()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .border_1()
                                            .border_color(if is_on {
                                                accent_border()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .text_color(if is_on { text_bright() } else { muted_color() })
                                            .hover(|s| s.text_color(text_bright()))
                                            .child(label)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"mode": key}}),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(px(18.0))
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.0))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().text_xs().text_color(text_color()).child(lang.t(
                                        "智能清洗干扰符号（移除 ™ ® © (TM) 与多余空格）",
                                        "智慧清洗干擾符號（移除 ™ ® © (TM) 與多餘空格）",
                                        "Strip trademark symbols (™ ® © (TM)) & extra spaces",
                                    )))
                                    .child(
                                        Switch::new("sn-sw-clean")
                                            .small()
                                            .checked(sc.clean_symbols)
                                            .on_click(cx.listener(|this, checked, window, cx| {
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"clean_symbols": *checked}}),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().text_xs().text_color(text_color()).child(lang.t(
                                        "仅写入有语言差异或含干扰符号的游戏（推荐）",
                                        "僅寫入有語言差異或含干擾符號的遊戲（推薦）",
                                        "Only write games differing from default title or containing symbols",
                                    )))
                                    .child(
                                        Switch::new("sn-sw-diff")
                                            .small()
                                            .checked(sc.only_when_different)
                                            .on_click(cx.listener(|this, checked, window, cx| {
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"only_when_different": *checked}}),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().text_xs().text_color(text_color()).child(lang.t(
                                        "仅包含可见游戏（跳过工具 / 原声带 / 已隐藏）",
                                        "僅包含可見遊戲（跳過工具 / 原聲帶 / 已隱藏）",
                                        "Visible real games only (skip tools / OSTs / hidden)",
                                    )))
                                    .child(
                                        Switch::new("sn-sw-games")
                                            .small()
                                            .checked(sc.games_only)
                                            .on_click(cx.listener(|this, checked, window, cx| {
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"games_only": *checked}}),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.0))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().text_xs().text_color(text_color()).child(lang.t(
                                        "保护 Steam 中已手动填写的排序名（默认开启）",
                                        "保護 Steam 中已手動填寫的排序名稱（預設開啟）",
                                        "Protect existing manual sort names set in Steam",
                                    )))
                                    .child(
                                        Switch::new("sn-sw-preserve")
                                            .small()
                                            .checked(sc.preserve_manual_sort_names)
                                            .on_click(cx.listener(|this, checked, window, cx| {
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"preserve_manual_sort_names": *checked}}),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(div().flex_1().text_xs().text_color(text_color()).child(lang.t(
                                        "移除英文前置冠词（The / A / An，联动显示插件建议关闭）",
                                        "移除英文前置冠詞（The / A / An，聯動顯示外掛建議關閉）",
                                        "Strip leading English articles (The / A / An; keep off for display plugins)",
                                    )))
                                    .child(
                                        Switch::new("sn-sw-articles")
                                            .small()
                                            .checked(sc.strip_leading_articles)
                                            .on_click(cx.listener(|this, checked, window, cx| {
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"strip_leading_articles": *checked}}),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            );

        // Left Column: Whitelist (Series + Single Games) & Custom Overrides
        let wl_series = sc.whitelist_series.clone();
        let wl_ids = sc.whitelist_app_ids.clone();
        let mut ov_list: Vec<(String, String)> = sc
            .custom_overrides
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        ov_list.sort_by(|a, b| a.0.cmp(&b.0));

        let left_col = card()
            .w(px(390.0))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .gap(px(12.0))
            .child(
                h_flex()
                    .flex_shrink_0()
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
                            .child(svg_icon(IconName::Star, 15.0, accent_color())),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .child(lang.t(
                                        "白名单与自定义覆写",
                                        "白名單與自訂覆寫",
                                        "Whitelists & Custom Overrides",
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .child(lang.t(
                                        "白名单内的系列或游戏将保持原排序；也可为单款游戏指定精确排序名（优先级最高）",
                                        "白名單內的系列或遊戲將保持原排序；也可為單款遊戲指定精確排序名稱（優先級最高）",
                                        "Whitelisted series or games stay untouched; per-game overrides take highest priority",
                                    )),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .pr(px(4.0))
                    .gap(px(10.0))
                    // Series Whitelist
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .child(format!(
                                        "{} ({})",
                                        lang.t("系列关键词白名单", "系列關鍵字白名單", "Series Keyword Whitelist"),
                                        wl_series.len()
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(div().flex_1().child(Input::new(&self.sort_series_input).small()))
                                    .child(
                                        Button::new("sn-add-series")
                                            .secondary()
                                            .small()
                                            .icon(IconName::Plus)
                                            .label(lang.t("添加", "新增", "Add"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let kw = inp_series.read(cx).value().trim().to_string();
                                                if kw.is_empty() {
                                                    return;
                                                }
                                                inp_series.update(cx, |s, cx| s.set_value("", window, cx));
                                                let mut next = this.config.sort_names.whitelist_series.clone();
                                                if !next.iter().any(|x| x.eq_ignore_ascii_case(&kw)) {
                                                    next.push(kw.clone());
                                                }
                                                this.apply_config_patch(
                                                    json!({"sort_names": {"whitelist_series": next}}),
                                                    Some(lang.t("已加入系列白名单", "已加入系列白名單", "Added series to whitelist")),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                            .when(!wl_series.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .children(wl_series.into_iter().enumerate().map(|(i, kw)| {
                                            let kw_del = kw.clone();
                                            Button::new(("sn-del-ser", i))
                                                .ghost()
                                                .xsmall()
                                                .label(format!("{} ×", kw))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let mut next = this.config.sort_names.whitelist_series.clone();
                                                    next.retain(|x| x != &kw_del);
                                                    this.apply_config_patch(
                                                        json!({"sort_names": {"whitelist_series": next}}),
                                                        None,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                        })),
                                )
                            }),
                    )
                    .child(divider())
                    // Single-Game Whitelist
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .child(format!(
                                        "{} ({})",
                                        lang.t("单游戏白名单", "單遊戲白名單", "Whitelisted Games"),
                                        wl_ids.len()
                                    )),
                            )
                            .child(if wl_ids.is_empty() {
                                div()
                                    .text_xs()
                                    .text_color(subtle_color())
                                    .child(lang.t(
                                        "可在右侧预览列表或游戏详情抽屉中一键加入白名单",
                                        "可在右側預覽清單或遊戲詳情抽屜中一鍵加入白名單",
                                        "Click the whitelist action in the preview table or Game Inspector",
                                    ))
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .gap(px(4.0))
                                    .children(wl_ids.into_iter().enumerate().map(|(i, aid)| {
                                        let title = game_name_map
                                            .get(&aid)
                                            .cloned()
                                            .unwrap_or_else(|| format!("AppID {}", aid));
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(RADIUS_SM)
                                            .bg(rgba(0x070b13b8))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(text_color())
                                                    .child(format!("{} (#{})", title, aid)),
                                            )
                                            .child(
                                                Button::new(("sn-del-wl", i))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Close)
                                                    .tooltip(lang.t("移出白名单", "移出白名單", "Remove from whitelist"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let mut next = this.config.sort_names.whitelist_app_ids.clone();
                                                        next.retain(|&x| x != aid);
                                                        this.apply_config_patch(
                                                            json!({"sort_names": {"whitelist_app_ids": next}}),
                                                            None,
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .child(divider())
                    // Custom Overrides
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .child(format!(
                                        "{} ({})",
                                        lang.t("自定义排序名覆写", "自訂排序名稱覆寫", "Custom Sort Name Overrides"),
                                        ov_list.len()
                                    )),
                            )
                            .child(if ov_list.is_empty() {
                                div()
                                    .text_xs()
                                    .text_color(subtle_color())
                                    .child(lang.t(
                                        "在游戏详情抽屉底部或点击右侧预览项「查看详情」，即可为单款游戏指定精确排序名",
                                        "在遊戲詳情抽屜底部或點擊右側預覽項「查看詳情」，即可為單款遊戲指定精確排序名稱",
                                        "Open any game in Inspector to set an explicit custom sort name",
                                    ))
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .gap(px(4.0))
                                    .children(ov_list.into_iter().enumerate().map(|(i, (k, val))| {
                                        let title = k
                                            .parse::<u64>()
                                            .ok()
                                            .and_then(|aid| game_name_map.get(&aid).cloned())
                                            .unwrap_or_else(|| format!("AppID {}", k));
                                        let k_del = k.clone();
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .px(px(8.0))
                                            .py(px(5.0))
                                            .rounded(RADIUS_SM)
                                            .bg(rgba(0x070b13b8))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted_color())
                                                            .truncate()
                                                            .child(format!("{} (#{})", title, k)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(ok_color())
                                                            .truncate()
                                                            .child(format!("→ {}", val)),
                                                    ),
                                            )
                                            .child(
                                                Button::new(("sn-del-ov", i))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Close)
                                                    .tooltip(lang.t("删除自定义覆写", "刪除自訂覆寫", "Remove override"))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        let mut next = this.config.sort_names.custom_overrides.clone();
                                                        next.remove(&k_del);
                                                        this.apply_config_patch(
                                                            json!({"sort_names": {"custom_overrides": next}}),
                                                            None,
                                                            window,
                                                            cx,
                                                        );
                                                    })),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    ),
            );

        // Right Column: Live Dry-Run Diff Preview + Safe Apply / Clear Managed
        let q = crate::zh_conv::fold_search_text(
            self.sort_diff_search_input.read(cx).value().trim(),
        );
        let filtered_indices: Vec<usize> = self
            .sort_diff
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| {
                q.is_empty()
                    || crate::zh_conv::fold_search_text(&it.display_name).contains(&q)
                    || crate::zh_conv::fold_search_text(&it.english_name).contains(&q)
                    || crate::zh_conv::fold_search_text(&it.new_sort_as).contains(&q)
                    || crate::zh_conv::fold_search_text(&it.old_sort_as).contains(&q)
                    || it.app_id.to_string().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        let filtered_count = filtered_indices.len();
        let managed_count = sc.managed_app_ids.len();
        let pending_changes = self.sort_diff.create + self.sort_diff.update + self.sort_diff.delete;
        let has_steam_path = !self.active_steam_path.trim().is_empty();

        let preview_list = if let Some(ref err) = self.sort_diff.error {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(empty_box(err.clone()))
                .into_any_element()
        } else if filtered_indices.is_empty() {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(empty_box(if !sc.enabled && q.is_empty() {
                    lang.t(
                        "排序名自动统一默认关闭；开启上方「启用自动统一排序名」开关即可预览并批量生成（单游戏自定义覆写仍可独立使用）",
                        "排序名稱自動統一預設關閉；開啟上方「啟用自動統一排序名稱」開關即可預覽並批次產生（單遊戲自訂覆寫仍可獨立使用）",
                        "Auto sort-name unification is off by default — toggle Enable Auto Sort Names above to preview batch changes (per-game overrides still work anytime)",
                    )
                } else {
                    lang.t(
                        "当前规则下暂无匹配的排序名变更项（请先在「扫描库」扫描游戏库）",
                        "目前規則下暫無符合的排序名稱變更項（請先在「掃描遊戲庫」掃描遊戲庫）",
                        "No matching sort-name items (scan your library first)",
                    )
                }))
                .into_any_element()
        } else {
            let e_list = entity.clone();
            let idxs = std::sync::Arc::new(filtered_indices);
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .size_full()
                .child(
                    uniform_list("sort-diff-vlist", filtered_count, move |range, _, cx| {
                        let app = e_list.read(cx);
                        let row_lang = app.ui_lang();
                        let mut out = Vec::with_capacity(range.len());
                        for r_idx in range {
                            let Some(&item_idx) = idxs.get(r_idx) else {
                                continue;
                            };
                            let Some(item) = app.sort_diff.items.get(item_idx) else {
                                continue;
                            };
                            let aid = item.app_id;
                            let (badge_txt, tone) = match item.action.as_str() {
                                "create" => (row_lang.t("新增", "新增", "Create"), PillTone::Ok),
                                "update" => (row_lang.t("更新", "更新", "Update"), PillTone::Accent),
                                "delete" => (row_lang.t("移除", "移除", "Remove"), PillTone::Danger),
                                "preserve_manual" => (row_lang.t("保留手动", "保留手動", "Manual"), PillTone::Warn),
                                "whitelisted" => (row_lang.t("白名单", "白名單", "Whitelist"), PillTone::Muted),
                                _ => (row_lang.t("无变化", "無變化", "Same"), PillTone::Muted),
                            };
                            let arrow_text = match item.action.as_str() {
                                "create" => format!("→ {}", item.new_sort_as),
                                "update" => format!("{} → {}", item.old_sort_as, item.new_sort_as),
                                "delete" => format!("{} → (清除)", item.old_sort_as),
                                "preserve_manual" => item.old_sort_as.clone(),
                                "whitelisted" => item.reason.clone(),
                                _ => item.new_sort_as.clone(),
                            };
                            let is_wl = app.config.sort_names.whitelist_app_ids.contains(&aid);
                            let wl_tip = if is_wl {
                                row_lang.t("移出白名单", "移出白名單", "Remove from whitelist")
                            } else {
                                row_lang.t(
                                    "加入白名单（保持原排序）",
                                    "加入白名單（保持原排序）",
                                    "Add to whitelist (keep original sort)",
                                )
                            };
                            let ins_tip = row_lang.t(
                                "查看游戏详情 / 自定义排序名",
                                "查看遊戲詳情 / 自訂排序名稱",
                                "Inspect game / set custom sort name",
                            );
                            let e_wl = e_list.clone();
                            let e_ins = e_list.clone();

                            out.push(
                                h_flex()
                                    .h(px(40.0))
                                    .w_full()
                                    .items_center()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .border_b_1()
                                    .border_color(hairline())
                                    .hover(|s| s.bg(rgba(0xffffff05)))
                                    .child(div().w(px(74.0)).flex_shrink_0().child(pill(badge_txt, tone)))
                                    .child(
                                        div()
                                            .w(px(185.0))
                                            .flex_shrink_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(text_bright())
                                            .child(item.display_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(if matches!(item.action.as_str(), "create" | "update") {
                                                ok_color()
                                            } else {
                                                muted_color()
                                            })
                                            .child(arrow_text),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_shrink_0()
                                            .gap(px(2.0))
                                            .child(
                                                Button::new(("sn-row-wl", r_idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(if is_wl { IconName::Check } else { IconName::EyeOff })
                                                    .tooltip(wl_tip)
                                                    .on_click(move |_, window, cx| {
                                                        e_wl.update(cx, |this, cx| {
                                                            let mut wl = this.config.sort_names.whitelist_app_ids.clone();
                                                            if wl.contains(&aid) {
                                                                wl.retain(|&x| x != aid);
                                                            } else {
                                                                wl.push(aid);
                                                                wl.sort_unstable();
                                                            }
                                                            this.apply_config_patch(
                                                                json!({"sort_names": {"whitelist_app_ids": wl}}),
                                                                None,
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    }),
                                            )
                                            .child(
                                                Button::new(("sn-row-ins", r_idx))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Inspector)
                                                    .tooltip(ins_tip)
                                                    .on_click(move |_, window, cx| {
                                                        e_ins.update(cx, |this, cx| {
                                                            this.switch_tab(ActiveTab::Library, cx);
                                                            this.open_game_inspector_sheet(aid, window, cx);
                                                        });
                                                    }),
                                            ),
                                    )
                                    .into_any_element(),
                            );
                        }
                        out
                    })
                    .size_full()
                    .track_scroll(&self.sort_diff_scroll),
                )
                .child(Scrollbar::vertical(&self.sort_diff_scroll))
                .into_any_element()
        };

        let right_col = card()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .gap(px(10.0))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(pill(format!("{} {}", lang.t("新增", "新增", "Create"), self.sort_diff.create), PillTone::Ok))
                    .child(pill(format!("{} {}", lang.t("更新", "更新", "Update"), self.sort_diff.update), PillTone::Accent))
                    .child(pill(format!("{} {}", lang.t("移除", "移除", "Remove"), self.sort_diff.delete), PillTone::Danger))
                    .child(pill(format!("{} {}", lang.t("保留手动", "保留手動", "Manual"), self.sort_diff.preserve_manual), PillTone::Warn))
                    .child(pill(format!("{} {}", lang.t("白名单", "白名單", "Whitelist"), self.sort_diff.whitelisted), PillTone::Muted)),
            )
            .child(div().flex_shrink_0().child(Input::new(&self.sort_diff_search_input).small().cleanable(true)))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_1()
                    .border_color(hairline())
                    .rounded(RADIUS_MD)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .w_full()
                            .px(px(10.0))
                            .py(px(7.0))
                            .bg(elevated_color())
                            .border_b_1()
                            .border_color(hairline())
                            .gap(px(8.0))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_color())
                            .child(div().w(px(74.0)).flex_shrink_0().child(lang.t("动作", "動作", "Action")))
                            .child(div().w(px(185.0)).flex_shrink_0().child(lang.t("游戏", "遊戲", "Game")))
                            .child(div().flex_1().min_w_0().child(lang.t("目标排序名 (sa)", "目標排序名稱 (sa)", "Target Sort Name (sa)")))
                            .child(div().w(px(58.0)).flex_shrink_0().child(lang.t("操作", "操作", "Ops"))),
                    )
                    .child(preview_list),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .flex_wrap()
                    .pt(px(2.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(status_dot(if !has_steam_path || self.steam_running {
                                warn_color()
                            } else {
                                ok_color()
                            }))
                            .child(div().text_xs().text_color(muted_color()).child(if !has_steam_path {
                                lang.t("未检测到 Steam", "未偵測到 Steam", "Steam not found")
                            } else if self.steam_running {
                                lang.t("Steam 运行中（请先退出）", "Steam 執行中（請先結束）", "Steam running (exit first)")
                            } else {
                                lang.t("可安全写入 namespace-3", "可安全寫入 namespace-3", "Safe to write namespace-3")
                            }))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .pl(px(6.0))
                                    .child(div().text_xs().text_color(subtle_color()).child(lang.t("强制写入", "強制寫入", "Force")))
                                    .child(
                                        Switch::new("sn-force-write")
                                            .small()
                                            .checked(self.force_write)
                                            .on_click(cx.listener(|this, checked, _, cx| {
                                                this.force_write = *checked;
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .id("sn-sync-cloud-wrap")
                                    .items_center()
                                    .gap(px(5.0))
                                    .pl(px(6.0))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(lang.t(
                                            "开启后将写入 .modified.json 待上传队列，重启 Steam 后自动同步至其他设备（默认关闭，仅本机生效）",
                                            "開啟後將寫入 .modified.json 待上傳佇列，重啟 Steam 後自動同步至其他裝置（預設關閉，僅本機生效）",
                                            "Queue .modified.json so Steam uploads changes to Steam Cloud across devices (off by default)",
                                        ))
                                        .build(window, cx)
                                    })
                                    .child(div().text_xs().text_color(subtle_color()).child(lang.t("云同步", "雲端同步", "Cloud Sync")))
                                    .child(
                                        Switch::new("sn-sync-cloud")
                                            .small()
                                            .checked(self.sync_to_cloud)
                                            .on_click(cx.listener(|this, checked, _, cx| {
                                                this.sync_to_cloud = *checked;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Button::new("sn-clear-managed")
                                    .danger()
                                    .small()
                                    .icon(IconName::Undo2)
                                    .disabled(managed_count == 0)
                                    .label(match lang {
                                        crate::i18n::UiLang::ZhCn => format!("清除托管 ({})", managed_count),
                                        crate::i18n::UiLang::ZhTw => format!("清除託管 ({})", managed_count),
                                        crate::i18n::UiLang::En => format!("Clear Managed ({})", managed_count),
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.execute_apply_sort_names(true, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("sn-apply-steam")
                                    .primary()
                                    .small()
                                    .icon(gpui_kit::assets::IconName::HardDriveUpload)
                                    .disabled(pending_changes == 0)
                                    .label(lang.t(
                                        "自动备份并写入排序名",
                                        "自動備份並寫入排序名稱",
                                        "Backup & Write Sort Names",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.execute_apply_sort_names(false, window, cx);
                                    })),
                            ),
                    ),
            );

        v_flex()
            .size_full()
            .min_h_0()
            .gap(px(12.0))
            .child(cfg_card)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(14.0))
                    .child(left_col)
                    .child(right_col),
            )
    }
}
