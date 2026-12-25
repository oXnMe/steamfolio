//! Classification Rules view — Obsidian Vault design with Lucide SVG icons, tactile Switch toggles,
//! instant auto-save, and Steam sidebar dimension ordering.

use super::theme::{
    accent_border, accent_color, accent_tint, card, divider, empty_box, hairline, muted_color,
    pill, recessed_well, section_header, svg_icon, text_bright, text_color, PillTone, RADIUS_MD,
    RADIUS_SM,
};
use super::{
    dim_meta_i18n, naming_style_label, preset_patch, ActiveTab, RulesSubTab, SteamFolioApp,
    NAMING_STYLE_KEYS,
};
use crate::models::default_dimension_order;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    div, prelude::*, px, rgb, rgba, Context, FontWeight, IntoElement, SharedString, Window,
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
        let edits_total = self.config.category_merges.len()
            + self.config.category_renames.len()
            + self.config.ignored_collections.len();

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
                    cx.notify();
                }))
        };

        let header = card()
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
                            )),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(10.0))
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
        };

        v_flex()
            .size_full()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(content),
            )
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
                let slot = crate::categorizer::format_dimension_slot_badge(
                    key,
                    active_style,
                    &enabled_order,
                );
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
                            .child(pill(format!("{} 个分类", cnt), PillTone::Muted))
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
                        "分类维度开关与 Steam 侧边栏排序",
                        "切换开关或点击上下箭头决定它们在 Steam 侧边栏的顺序",
                    ))
                    .child(
                        Button::new("btn-reset-dim-order")
                            .ghost()
                            .small()
                            .icon(IconName::RotateCw)
                            .label("恢复默认")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_config_patch(
                                    json!({"dimension_order": default_dimension_order()}),
                                    Some("已恢复默认分类维度排序"),
                                    window,
                                    cx,
                                );
                            })),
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
                            .child("Steam 侧边栏命名与排序方案（已按 Steam 客户端真实排序校准）"),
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
                                    .text_xs()
                                    .text_color(text_color())
                                    .child("组内按逻辑进度编号（1.正在游玩 → 2.全成就 → 8.从未游玩，避免汉字码点乱序）"),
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
                .child(div().flex_1().text_xs().text_color(text_color()).child(label))
                .child(Switch::new(id).small().checked(checked).on_click(on_toggle))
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
                        "一键场景预设",
                        "快速切换整套分类粒度，再按需微调下方防碎片参数",
                    ))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(preset_card_fn(
                                "clean_large",
                                IconName::Star,
                                "精简清爽（千款大库推荐）",
                                "保留状态、题材、联机、特性与隔离；单游戏≤2题材，同系列≥4部独立分组",
                                cx,
                            ))
                            .child(preset_card_fn(
                                "balanced",
                                IconName::LayoutDashboard,
                                "均衡全能（默认推荐）",
                                "主流维度 + 系列/厂商聚合；同系列≥3部、同厂商≥5部独立分组",
                                cx,
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(preset_card_fn(
                                "minimal",
                                IconName::Frame,
                                "极简题材与状态",
                                "只分「游玩状态」「精细题材」与「特殊隔离」，最清爽",
                                cx,
                            ))
                            .child(preset_card_fn(
                                "full",
                                IconName::Map,
                                "极客全维度",
                                "开启全部 11 大维度（含口碑、年代、体量、系列、厂商）",
                                cx,
                            )),
                    ),
            )
            .child(
                card()
                    .gap(px(10.0))
                    .child(section_header(
                        IconName::Settings2,
                        "防碎片阈值与边缘隔离",
                        "调整数值或切换开关后立即自动重新计算分类",
                    ))
                    .child(stepper(
                        "st-genres",
                        "单游戏最多归入几个题材",
                        "推荐 2~3",
                        "max_genres_per_game",
                        self.config.max_genres_per_game,
                        1,
                        8,
                        cx,
                    ))
                    .child(stepper(
                        "st-series",
                        "同系列至少几部才独立分组",
                        "千款大库推荐 3~5",
                        "min_series_size",
                        self.config.min_series_size,
                        2,
                        20,
                        cx,
                    ))
                    .child(stepper(
                        "st-dev",
                        "同厂商至少几部才独立分组",
                        "千款大库推荐 5~10",
                        "min_developer_games",
                        self.config.min_developer_games,
                        2,
                        50,
                        cx,
                    ))
                    .child(stepper(
                        "st-mincol",
                        "单个分类最少几款游戏才保留",
                        "过滤零散小分类",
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
                                "sw-ex-nsfw",
                                "成人 / R18 游戏独立隔离（不混入常规题材，不误伤主流大作）",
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
                                "软件、工具、原声带、测试服不参与游戏题材分类",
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
                                "忽略 Steam 中已隐藏的游戏（不把隐藏游戏算进分类）",
                                self.config.exclude_hidden_games,
                                Box::new(cx.listener(|this, checked, window, cx| {
                                    this.apply_config_patch(
                                        json!({"exclude_hidden_games": *checked}),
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
                        "关键词归并系列（零正则）",
                        "把标题含指定关键词的游戏全部合并到同一个系列分类",
                    ))
                    .child(
                        Button::new("btn-add-sa")
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .label("添加归并")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_add_series_alias_dialog(window, cx);
                            })),
                    ),
            )
            .child(if self.config.series_aliases.is_empty() {
                empty_box("暂无自定义系列归并（内置已自动识别 129 个知名系列及同厂商同前缀系列）")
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
                                                "标题包含任一关键词：{}",
                                                item.keywords.join(" / ")
                                            )),
                                    ),
                            )
                            .child(
                                Button::new(("del-sa", idx))
                                    .danger()
                                    .xsmall()
                                    .icon(IconName::Delete)
                                    .label("删除")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.config.series_aliases.clone();
                                        if idx < next.len() {
                                            next.remove(idx);
                                        }
                                        this.apply_config_patch(
                                            json!({"series_aliases": next}),
                                            Some("已删除系列归并规则"),
                                            window,
                                            cx,
                                        );
                                    })),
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
                        "自定义条件规则（专属收藏夹）",
                        "按标签、开发商、游戏名关键词或 AppID 创建自定义置顶分类",
                    ))
                    .child(
                        Button::new("btn-add-cr")
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .label("添加规则")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_add_custom_rule_dialog(window, cx);
                            })),
                    ),
            )
            .child(if self.config.custom_rules.is_empty() {
                empty_box("暂无自定义规则，点击右上角「添加规则」创建。").into_any_element()
            } else {
                v_flex()
                    .gap(px(8.0))
                    .children(self.config.custom_rules.iter().enumerate().map(|(idx, r)| {
                        let mut conds = Vec::new();
                        if !r.name_regex.is_empty() {
                            conds.push(format!("正则:{}", r.name_regex));
                        }
                        if !r.tags_any.is_empty() {
                            conds.push(format!("任一标签:{}", r.tags_any.join(",")));
                        }
                        if !r.developers_any.is_empty() {
                            conds.push(format!("开发商:{}", r.developers_any.join(",")));
                        }
                        if !r.app_ids.is_empty() {
                            conds.push(format!("AppID:{}个", r.app_ids.len()));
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
                                                "无条件".into()
                                            } else {
                                                conds.join(" · ")
                                            }),
                                    ),
                            )
                            .child(
                                Button::new(("del-cr", idx))
                                    .danger()
                                    .xsmall()
                                    .icon(IconName::Delete)
                                    .label("删除")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let mut next = this.config.custom_rules.clone();
                                        if idx < next.len() {
                                            next.remove(idx);
                                        }
                                        this.apply_config_patch(
                                            json!({"custom_rules": next}),
                                            Some("已删除自定义规则"),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                    }))
                    .into_any_element()
            });

        h_flex()
            .w_full()
            .gap(px(16.0))
            .items_start()
            .child(alias_card)
            .child(custom_card)
    }

    fn render_rules_edits(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows: Vec<(String, PillTone, String, &'static str, String)> = Vec::new();
        for (src, target) in &self.config.category_merges {
            rows.push((
                "合并".into(),
                PillTone::Accent,
                format!("{} → {}", src, target),
                "merge",
                src.clone(),
            ));
        }
        for (from, to) in &self.config.category_renames {
            rows.push((
                "改名".into(),
                PillTone::Ok,
                format!("{} → {}", from, to),
                "rename",
                from.clone(),
            ));
        }
        for name in &self.config.ignored_collections {
            rows.push((
                "已屏蔽".into(),
                PillTone::Danger,
                name.clone(),
                "ignore",
                name.clone(),
            ));
        }

        card()
            .w_full()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Undo2,
                        "已手动合并 / 重命名 / 屏蔽的分类",
                        "在「预览与整理」侧边栏执行的改名、屏蔽与批量合并记录均保存在此，可随时撤销",
                    ))
                    .child(
                        Button::new("btn-reset-all-edits")
                            .danger()
                            .small()
                            .icon(IconName::RotateCw)
                            .label("全部恢复默认")
                            .disabled(rows.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_confirm_dialog(
                                    "恢复默认分类",
                                    "确定撤销全部手动合并、改名和屏蔽的分类吗？".into(),
                                    "确认恢复",
                                    |app, window, cx| {
                                        app.apply_config_patch(
                                            json!({
                                                "category_merges": {},
                                                "category_renames": {},
                                                "ignored_collections": []
                                            }),
                                            Some("已恢复所有默认分类"),
                                            window,
                                            cx,
                                        );
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .child(if rows.is_empty() {
                empty_box("尚未手动合并、改名或屏蔽任何分类").into_any_element()
            } else {
                v_flex()
                    .gap(px(7.0))
                    .children(rows.into_iter().enumerate().map(|(idx, (badge, tone, text, kind, key))| {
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
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(pill(badge, tone))
                                    .child(div().text_xs().text_color(text_color()).child(text)),
                            )
                            .child(
                                Button::new(("undo-ed", idx))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Undo2)
                                    .label("撤销")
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
                                            Some("已撤销该分类调整"),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                    }))
                    .into_any_element()
            })
    }
}
