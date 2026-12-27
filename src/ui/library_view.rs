//! Step 2: Preview & Organize view — 120 FPS GPU-accelerated resizable Steam sidebar + gallery list
//! with bounded LRU cover art cache, hover-revealed sidebar actions, dimension-colored pills, and
//! slide-over Game Inspector Drawer.

use super::theme::{
    accent_border, accent_color, accent_hover_tint, accent_tint, active_indicator_bar, card,
    danger_color, danger_hover_tint, deterministic_cover_gradient, dim_pill_tone, elevated_color,
    empty_box, hairline, muted_color, ok_color, pill, recessed_well, subtle_color, svg_icon,
    text_bright, text_color, warn_color, PillTone, RADIUS_MD, RADIUS_SM,
};
use super::{
    format_last_played_date, naming_style_label, preset_patch, ActiveTab, GameContextMenuState,
    GameFilter, GameSortField, SteamFolioApp, NAMING_STYLE_KEYS,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, IconName, Sizable as _, WindowExt as _};
use gpui_kit::{
    div, img, prelude::*, px, rgb, rgba, uniform_list, Context, FontWeight, IntoElement,
    MouseButton, ObjectFit, SharedString, Window,
};
use serde_json::json;

impl SteamFolioApp {
    pub fn render_library_tab(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.ui_lang();
        let matched_preset = self.matching_preset();
        let active_style = self.config.naming_style.as_str();
        let entity = cx.entity().clone();

        // Compact Single-Row Top Strategy Bar (Instant live preview right above the library)
        let quick_bar = card()
            .p(px(10.0))
            .mb(px(12.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .child(lang.t("预设", "預設", "Preset")),
                            )
                            .child(
                                recessed_well()
                                    .p(px(2.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children(
                                        [
                                            ("clean_large", IconName::Star, lang.t("精简大库", "精簡大庫", "Clean")),
                                            ("balanced", IconName::LayoutDashboard, lang.t("均衡", "均衡", "Balanced")),
                                            ("minimal", IconName::Frame, lang.t("极简", "極簡", "Minimal")),
                                            ("full", IconName::Map, lang.t("全维度", "全維度", "Full")),
                                        ]
                                        .into_iter()
                                        .map(|(k, icon, label)| {
                                            let is_on = matched_preset == Some(k);
                                            h_flex()
                                                .id(SharedString::from(format!("qp-{}", k)))
                                                .items_center()
                                                .gap(px(4.0))
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(RADIUS_SM)
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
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
                                                .text_color(if is_on {
                                                    text_bright()
                                                } else {
                                                    muted_color()
                                                })
                                                .hover(|s| s.text_color(text_bright()))
                                                .child(svg_icon(
                                                    icon,
                                                    12.0,
                                                    if is_on { accent_color() } else { muted_color() },
                                                ))
                                                .child(label)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    if let Some((pname, patch)) = preset_patch(k) {
                                                        this.apply_config_patch(
                                                            patch,
                                                            Some(&format!(
                                                                "已切换为「{}」，侧边栏已实时刷新",
                                                                pname
                                                            )),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                }))
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .child(lang.t("排序", "排序", "Sort")),
                            )
                            .child(
                                recessed_well()
                                    .p(px(2.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .children(NAMING_STYLE_KEYS.iter().map(|&k| {
                                        let short_label = naming_style_label(k, lang);
                                        let is_on = active_style == k
                                            || (k == "emoji_sorted" && active_style == "emoji");
                                        div()
                                            .id(SharedString::from(format!("qs-{}", k)))
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(RADIUS_SM)
                                            .cursor_pointer()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .font_weight(if is_on {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .border_1()
                                            .border_color(if is_on {
                                                accent_border()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .bg(if is_on {
                                                accent_tint()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .text_color(if is_on {
                                                text_bright()
                                            } else {
                                                muted_color()
                                            })
                                            .hover(|s| s.text_color(text_bright()))
                                            .child(short_label)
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
                                h_flex()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(
                                        Switch::new("sw-quick-sub-order")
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
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(lang.t("组内编号", "組內編號", "Sub-order")),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                Button::new("lib-reload")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .tooltip(lang.t(
                                        "重新加载本地数据",
                                        "重新載入本機資料",
                                        "Reload local data",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reload_from_disk(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("lib-quality-audit")
                                    .ghost()
                                    .small()
                                    .icon(IconName::ChartPie)
                                    .label(lang.t("分类体检", "分類體檢", "Audit"))
                                    .tooltip(lang.t(
                                        "检查题材重叠度、碎片分类与臃肿项",
                                        "檢查題材重疊度、碎片分類與臃腫項",
                                        "Audit genre overlap, fragments, and bloat",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_quality_audit_dialog(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("lib-goto-rules")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Settings2)
                                    .label(lang.t("规则", "規則", "Rules"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_tab(ActiveTab::Rules, cx);
                                    })),
                            )
                            .child(
                                Button::new("lib-goto-apply")
                                    .primary()
                                    .small()
                                    .icon(IconName::ArrowRight)
                                    .label(lang.t("写入 Steam", "寫入 Steam", "Apply to Steam"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_tab(ActiveTab::Apply, cx);
                                    })),
                            ),
                    ),
            );

        // Left Sidebar: Virtualized Steam-Sorted Collection List with Hover-Revealed Icon Actions
        let col_count_total = self.filtered_collections.len();
        let sidebar_entity = entity.clone();
        let sidebar_list = if self.all_collections.is_empty() {
            empty_box(lang.t(
                "暂无分类数据，请先在「扫描库」读取游戏库",
                "暫無分類資料，請先在「掃描遊戲庫」讀取遊戲庫",
                "No collections yet — run a scan in Scan Library first.",
            ))
            .into_any_element()
        } else {
            let item_count = col_count_total + 1; // +1 for "全部游戏"
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .size_full()
                .child(
                    uniform_list(
                        "steam-sidebar-list",
                        item_count,
                        move |range, _window, cx| {
                            let app = sidebar_entity.read(cx);
                            let mut rows = Vec::with_capacity(range.len());
                            for idx in range {
                                if idx == 0 {
                                    let active = app.selected_collection.is_none();
                                    let e = sidebar_entity.clone();
                                    rows.push(
                                        h_flex()
                                            .id("col-all")
                                            .h(px(34.0))
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .px(px(10.0))
                                            .rounded(RADIUS_MD)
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
                                            .hover(|s| s.bg(rgba(0xffffff08)))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(7.0))
                                                    .child(svg_icon(
                                                        IconName::LayoutDashboard,
                                                        13.0,
                                                        if active { accent_color() } else { muted_color() },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if active {
                                                                text_bright()
                                                            } else {
                                                                text_color()
                                                            })
                                                            .child(app.ui_lang().t("全部游戏", "全部遊戲", "All Games")),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(if active {
                                                        accent_color()
                                                    } else {
                                                        muted_color()
                                                    })
                                                    .child(app.all_games.len().to_string()),
                                            )
                                            .on_click(move |_, _, cx| {
                                                e.update(cx, |this, cx| {
                                                    this.selected_collection = None;
                                                    this.rebuild_filtered_games(cx);
                                                    this.reset_game_scroll();
                                                    cx.notify();
                                                });
                                            })
                                            .into_any_element(),
                                    );
                                    continue;
                                }
                                let Some(col) = app.filtered_collections.get(idx - 1) else {
                                    continue;
                                };
                                let cname = col.name.clone();
                                let cnt = col.app_ids.len();
                                let active = app.selected_collection.as_deref() == Some(cname.as_str());
                                let merge_mode = app.merge_mode;
                                let merge_checked = app.merge_selected.contains(&cname);
                                let e_click = sidebar_entity.clone();
                                let e_rename = sidebar_entity.clone();
                                let e_ignore = sidebar_entity.clone();
                                let cname_click = cname.clone();
                                let cname_rename = cname.clone();
                                let cname_ignore = cname.clone();

                                let col_lang = app.ui_lang();
                                let ren_tip = col_lang.t("重命名此分类", "重新命名此分類", "Rename collection");
                                let ign_tip = col_lang.t("屏蔽此分类", "隱藏此分類", "Hide collection");
                                let row = if merge_mode {
                                    h_flex()
                                        .id(("col-merge-row", idx))
                                        .h(px(34.0))
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .px(px(8.0))
                                        .rounded(RADIUS_MD)
                                        .cursor_pointer()
                                        .bg(if merge_checked {
                                            accent_tint()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff08)))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(px(7.0))
                                                .child(
                                                    div()
                                                        .size(px(15.0))
                                                        .rounded(px(4.0))
                                                        .border_1()
                                                        .border_color(if merge_checked {
                                                            accent_color()
                                                        } else {
                                                            hairline()
                                                        })
                                                        .bg(if merge_checked {
                                                            accent_color()
                                                        } else {
                                                            rgba(0x060a11cc).into()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .when(merge_checked, |el| {
                                                            el.child(svg_icon(
                                                                IconName::Check,
                                                                10.0,
                                                                rgb(0x071220).into(),
                                                            ))
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(text_color())
                                                        .child(cname.clone()),
                                                ),
                                        )
                                        .child(div().text_xs().text_color(muted_color()).child(cnt.to_string()))
                                        .on_click(move |_, _, cx| {
                                            e_click.update(cx, |this, cx| {
                                                if this.merge_selected.contains(&cname_click) {
                                                    this.merge_selected.remove(&cname_click);
                                                } else {
                                                    this.merge_selected.insert(cname_click.clone());
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .into_any_element()
                                } else {
                                    let grp_name: SharedString = format!("col-g-{}", idx).into();
                                    h_flex()
                                        .id(("col-row", idx))
                                        .group(grp_name.clone())
                                        .h(px(34.0))
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(5.0))
                                        .px(px(9.0))
                                        .rounded(RADIUS_MD)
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
                                        .hover(|s| s.bg(rgba(0xffffff08)))
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap(px(7.0))
                                                .when(active, |el| el.child(active_indicator_bar()))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_xs()
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::NORMAL
                                                        })
                                                        .text_color(if active {
                                                            text_bright()
                                                        } else {
                                                            rgb(0xcbd5e1).into()
                                                        })
                                                        .child(cname.clone()),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                // Hover-revealed sleek vector actions (clean at rest!)
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .gap(px(2.0))
                                                        .opacity(0.0)
                                                        .group_hover(grp_name, |s| s.opacity(1.0))
                                                        .child(
                                                            div()
                                                                .id(("col-ren", idx))
                                                                .p(px(3.0))
                                                                .rounded(RADIUS_SM)
                                                                .hover(|s| s.bg(accent_hover_tint()))
                                                                .tooltip(move |window, cx| {
                                                                    Tooltip::new(ren_tip)
                                                                        .build(window, cx)
                                                                })
                                                                .child(svg_icon(
                                                                    gpui_kit::assets::IconName::Pencil,
                                                                    11.0,
                                                                    muted_color(),
                                                                ))
                                                                .on_click(move |_, window, cx| {
                                                                    cx.stop_propagation();
                                                                    e_rename.update(cx, |this, cx| {
                                                                        this.open_rename_or_merge_dialog(
                                                                            vec![cname_rename.clone()],
                                                                            false,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    });
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(("col-ign", idx))
                                                                .p(px(3.0))
                                                                .rounded(RADIUS_SM)
                                                                .hover(|s| s.bg(danger_hover_tint()))
                                                                .tooltip(move |window, cx| {
                                                                    Tooltip::new(ign_tip)
                                                                        .build(window, cx)
                                                                })
                                                                .child(svg_icon(
                                                                    IconName::EyeOff,
                                                                    11.0,
                                                                    muted_color(),
                                                                ))
                                                                .on_click(move |_, window, cx| {
                                                                    cx.stop_propagation();
                                                                    e_ignore.update(cx, |this, cx| {
                                                                        let mut ignored = this
                                                                            .config
                                                                            .ignored_collections
                                                                            .clone();
                                                                        if !ignored.contains(&cname_ignore) {
                                                                            ignored.push(cname_ignore.clone());
                                                                        }
                                                                        if this.selected_collection.as_deref()
                                                                            == Some(cname_ignore.as_str())
                                                                        {
                                                                            this.selected_collection = None;
                                                                        }
                                                                        let ign_msg = match this.ui_lang() {
                                                                            crate::i18n::UiLang::ZhCn => format!("已屏蔽分类「{}」（可在分类规则中撤销）", cname_ignore),
                                                                            crate::i18n::UiLang::ZhTw => format!("已隱藏分類「{}」（可在分類規則中復原）", cname_ignore),
                                                                            crate::i18n::UiLang::En => format!("Hidden collection \"{}\" (undo in Rules)", cname_ignore),
                                                                        };
                                                                        this.apply_config_patch(
                                                                            json!({"ignored_collections": ignored}),
                                                                            Some(&ign_msg),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    });
                                                                }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .min_w(px(28.0))
                                                        .text_right()
                                                        .text_xs()
                                                        .text_color(if active {
                                                            accent_color()
                                                        } else {
                                                            subtle_color()
                                                        })
                                                        .child(cnt.to_string()),
                                                ),
                                        )
                                        .on_click(move |_, _, cx| {
                                            e_click.update(cx, |this, cx| {
                                                this.selected_collection = Some(cname_click.clone());
                                                this.rebuild_filtered_games(cx);
                                                this.reset_game_scroll();
                                                cx.notify();
                                            });
                                        })
                                        .into_any_element()
                                };
                                rows.push(row);
                            }
                            rows
                        },
                    )
                    .size_full()
                    .track_scroll(&self.col_scroll),
                )
                .child(Scrollbar::vertical(&self.col_scroll))
                .into_any_element()
        };

        let sidebar = card()
            .size_full()
            .p(px(12.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .child(format!(
                                        "{} ({})",
                                        lang.t("Steam 侧边栏", "Steam 側邊欄", "Steam Sidebar"),
                                        self.all_collections.len()
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .child(lang.t(
                                        "与客户端排序 100% 一致",
                                        "與用戶端排序 100% 一致",
                                        "Exact Steam client order",
                                    )),
                            ),
                    )
                    .child(
                        Button::new("btn-toggle-merge")
                            .ghost()
                            .xsmall()
                            .icon(gpui_kit::assets::IconName::Merge)
                            .label(if self.merge_mode {
                                lang.t("退出", "退出", "Done")
                            } else {
                                lang.t("合并", "合併", "Merge")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.merge_mode = !this.merge_mode;
                                this.merge_selected.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(Input::new(&self.col_search_input).small().cleanable(true))
            .when(self.merge_mode, |el| {
                let n = self.merge_selected.len();
                el.child(
                    v_flex()
                        .gap(px(6.0))
                        .p(px(8.0))
                        .rounded(RADIUS_MD)
                        .bg(accent_tint())
                        .border_1()
                        .border_color(accent_border())
                        .child(
                            div()
                                .text_xs()
                                .text_color(text_bright())
                                .child(match lang {
                                    crate::i18n::UiLang::ZhCn => format!("已勾选 {} 个分类（按 Esc 退出）", n),
                                    crate::i18n::UiLang::ZhTw => format!("已勾選 {} 個分類（按 Esc 退出）", n),
                                    crate::i18n::UiLang::En => format!("{} selected (press Esc to cancel)", n),
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .child(
                                    Button::new("btn-merge-go")
                                        .primary()
                                        .xsmall()
                                        .label(lang.t("合并为一个", "合併為一個", "Merge Selected"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let list: Vec<String> =
                                                this.merge_selected.iter().cloned().collect();
                                            if list.len() < 2 {
                                                window.push_notification(
                                                    gpui_kit::component::notification::Notification::warning(
                                                        lang.t(
                                                            "请至少勾选 2 个需要合并的分类",
                                                            "請至少勾選 2 個需要合併的分類",
                                                            "Select at least 2 collections to merge",
                                                        ),
                                                    ),
                                                    cx,
                                                );
                                                return;
                                            }
                                            this.open_rename_or_merge_dialog(
                                                list, true, window, cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("btn-merge-cancel")
                                        .ghost()
                                        .xsmall()
                                        .label(lang.t("取消", "取消", "Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.merge_mode = false;
                                            this.merge_selected.clear();
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .child(sidebar_list);

        // Right Main Panel: Search + Filter Chips + 120 FPS Gallery-Grade Virtual List
        let matched_count = self.filtered_game_indices.len();
        let game_entity = entity.clone();

        let game_list = if matched_count == 0 {
            empty_box(if self.all_games.is_empty() {
                lang.t(
                    "请先在「扫描库」中读取游戏库",
                    "請先在「掃描遊戲庫」中讀取遊戲庫",
                    "Please scan your library in Scan Library first.",
                )
            } else {
                lang.t(
                    "当前筛选条件下无匹配游戏",
                    "目前篩選條件下無符合遊戲",
                    "No games match the current filter.",
                )
            })
            .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .size_full()
                .child(
                    uniform_list(
                        "steam-games-vlist",
                        matched_count,
                        move |range, _window, cx| {
                            let app = game_entity.read(cx);
                            let row_lang = app.ui_lang();
                            let lang_code = app.config.language.as_str();
                            let mut rows = Vec::with_capacity(range.len());
                            let mut missing_small: Vec<(u64, Option<String>)> = Vec::new();
                            for idx in range {
                                let Some(&gidx) = app.filtered_game_indices.get(idx) else {
                                    continue;
                                };
                                let Some(g) = app.all_games.get(gidx) else {
                                    continue;
                                };
                                let aid = g.app_id;
                                let title = g.display_name_for(lang_code);
                                let by_recent = app.game_sort_field == GameSortField::LastPlayed;
                                let by_review = app.game_sort_field == GameSortField::Review;
                                let hrs = if g.playtime_minutes > 0 {
                                    format!("{:.1}h", g.playtime_minutes as f64 / 60.0)
                                } else {
                                    "—".into()
                                };
                                let col2_primary = if by_recent {
                                    format_last_played_date(g.last_played)
                                        .unwrap_or_else(|| "—".into())
                                } else if by_review {
                                    g.review_positive_pct
                                        .map(|p| format!("{:.0}%", p))
                                        .unwrap_or_else(|| "—".into())
                                } else {
                                    hrs.clone()
                                };
                                let col2_color = if by_review {
                                    match g.review_positive_pct {
                                        Some(p) if p >= 80.0 => ok_color(),
                                        Some(p) if p >= 70.0 => text_bright(),
                                        Some(p) if p >= 40.0 => warn_color(),
                                        Some(_) => danger_color(),
                                        None => subtle_color(),
                                    }
                                } else if (by_recent && g.last_played > 0)
                                    || (!by_recent && g.playtime_minutes > 0)
                                {
                                    text_bright()
                                } else {
                                    subtle_color()
                                };
                                let col2_sub = if by_recent && g.playtime_minutes > 0 {
                                    Some(hrs)
                                } else if by_review && g.review_total > 0 {
                                    let cnt = if g.review_total >= 10_000 {
                                        format!("{:.1}k", g.review_total as f64 / 1000.0)
                                    } else {
                                        g.review_total.to_string()
                                    };
                                    Some(match row_lang {
                                        crate::i18n::UiLang::ZhCn => format!("{} 评", cnt),
                                        crate::i18n::UiLang::ZhTw => format!("{} 評", cnt),
                                        crate::i18n::UiLang::En => format!("{} rev", cnt),
                                    })
                                } else {
                                    None
                                };
                                let mut sub = String::new();
                                if !g.name.is_empty() && g.name != title {
                                    sub.push_str(&format!("{} · ", g.name));
                                }
                                sub.push_str(&format!("#{}", g.app_id));
                                if let Some(yr) = g.release_year {
                                    sub.push_str(&format!(" · {}", yr));
                                }
                                if let Some(pct) = g.review_positive_pct {
                                    sub.push_str(&format!(
                                        " · {:.0}% {}",
                                        pct,
                                        row_lang.t("好评", "好評", "Positive")
                                    ));
                                }

                                let initial = title
                                    .chars()
                                    .next()
                                    .unwrap_or('G')
                                    .to_uppercase()
                                    .to_string();

                                // Exact 231:87 `small_capsule` ratio (106x40) with language-aware fallback
                                // + lazy background download when exact localized `small_capsule` is missing!
                                let img_entry = app.game_image_cache.get(&aid);
                                if !g.is_non_steam
                                    && aid < 0x8000_0000
                                    && !img_entry.map(|i| i.small_capsule_exact).unwrap_or(false)
                                {
                                    let meta_url = (!g.small_capsule.is_empty())
                                        .then(|| g.small_capsule.clone());
                                    missing_small.push((aid, meta_url));
                                }
                                let thumb_path = img_entry.and_then(|imgs| {
                                    imgs.small_capsule.as_ref().or(imgs.header_image.as_ref())
                                });
                                let thumb = if let Some(p) = thumb_path {
                                    img(p.clone())
                                        .image_cache(&app.cover_cache)
                                        .w(px(106.0))
                                        .h(px(40.0))
                                        .rounded(RADIUS_SM)
                                        .object_fit(ObjectFit::Cover)
                                        .border_1()
                                        .border_color(rgba(0xffffff1a))
                                        .into_any_element()
                                } else {
                                    div()
                                        .w(px(106.0))
                                        .h(px(40.0))
                                        .rounded(RADIUS_SM)
                                        .bg(deterministic_cover_gradient(aid))
                                        .border_1()
                                        .border_color(hairline())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgba(0xffffff44))
                                        .child(initial)
                                        .into_any_element()
                                };

                                let mut flags = Vec::new();
                                if g.is_installed {
                                    flags.push(pill(row_lang.t("已装", "已裝", "Inst"), PillTone::Ok));
                                }
                                if g.is_delisted {
                                    flags.push(pill(row_lang.t("下架", "下架", "Delist"), PillTone::Warn));
                                }
                                if g.is_family_shared {
                                    flags.push(pill(row_lang.t("共享", "共享", "Family"), PillTone::Warn));
                                }
                                if g.is_non_steam {
                                    flags.push(pill("Non-Steam", PillTone::Muted));
                                }
                                if g.is_perfect_achievements() {
                                    flags.push(pill(row_lang.t("全成就", "全成就", "100%"), PillTone::Ok));
                                }

                                // Restrained 3-pill display (color-coded by dimension) + "+N" tooltip overflow!
                                let cat_pills: Vec<_> = g
                                    .assigned_categories
                                    .iter()
                                    .take(3)
                                    .map(|c| pill(c.clone(), dim_pill_tone(c)))
                                    .collect();
                                let extra_cats = g.assigned_categories.len().saturating_sub(3);
                                let all_cats_tooltip = g.assigned_categories.join("\n");

                                let is_inspected = app.inspected_app_id == Some(aid)
                                    || app
                                        .game_context_menu
                                        .as_ref()
                                        .map(|m| m.app_id == aid)
                                        .unwrap_or(false);
                                let row_grp: SharedString = format!("game-g-{}", idx).into();
                                let e_inspect = game_entity.clone();
                                let e_ctx = game_entity.clone();
                                let e_inspect_btn = game_entity.clone();
                                rows.push(
                                    h_flex()
                                        .id(("game-row", idx))
                                        .group(row_grp.clone())
                                        .h(px(64.0))
                                        .w_full()
                                        .items_center()
                                        .gap(px(12.0))
                                        .px(px(12.0))
                                        .cursor_pointer()
                                        .bg(if is_inspected {
                                            accent_tint()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .border_b_1()
                                        .border_color(if is_inspected {
                                            accent_border()
                                        } else {
                                            hairline()
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff08)))
                                        .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
                                            cx.stop_propagation();
                                            let pos = ev.position;
                                            e_ctx.update(cx, |this, cx| {
                                                this.game_context_menu = Some(GameContextMenuState {
                                                    app_id: aid,
                                                    position: pos,
                                                });
                                                cx.notify();
                                            });
                                        })
                                        .on_click(move |_, window, cx| {
                                            e_inspect.update(cx, |this, cx| {
                                                this.open_game_inspector_sheet(aid, window, cx);
                                            });
                                        })
                                        // Col 1: small_capsule + Title + Meta
                                        .child(
                                            h_flex()
                                                .w(px(356.0))
                                                .min_w(px(270.0))
                                                .items_center()
                                                .gap(px(10.0))
                                                .when(is_inspected, |el| el.child(active_indicator_bar()))
                                                .child(thumb)
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(text_bright())
                                                                .truncate()
                                                                .child(title),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted_color())
                                                                .truncate()
                                                                .child(sub),
                                                        ),
                                                ),
                                        )
                                        // Col 2: Playtime / Last Played / Review Rating + Flags
                                        .child(
                                            v_flex()
                                                .w(px(106.0))
                                                .flex_shrink_0()
                                                .gap(px(3.0))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(col2_color)
                                                        .child(col2_primary),
                                                )
                                                .when(flags.is_empty(), |el| {
                                                    el.when_some(col2_sub.clone(), |e, sh| {
                                                        e.child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(subtle_color())
                                                                .child(sh),
                                                        )
                                                    })
                                                })
                                                .when(!flags.is_empty(), |el| {
                                                    el.child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .gap(px(3.0))
                                                            .children(flags),
                                                    )
                                                }),
                                        )
                                        // Col 3: Restrained Dimension-Colored Category Badges
                                        .child(
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(5.0))
                                                .overflow_hidden()
                                                .max_h(px(48.0))
                                                .children(cat_pills)
                                                .when(extra_cats > 0, |el| {
                                                    let tip = all_cats_tooltip.clone();
                                                    el.child(
                                                        div()
                                                            .id(("cat-more", idx))
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(tip.clone())
                                                                    .build(window, cx)
                                                            })
                                                            .child(pill(
                                                                format!("+{}", extra_cats),
                                                                PillTone::Muted,
                                                            )),
                                                    )
                                                }),
                                        )
                                        // Col 4: Inspector Drawer Trigger (calm at rest, crisp on hover/active)
                                        .child(
                                            div()
                                                .opacity(if is_inspected { 1.0 } else { 0.65 })
                                                .group_hover(row_grp, |s| s.opacity(1.0))
                                                .child(
                                                    Button::new(("gm-ov", idx))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::Inspector)
                                                        .label(row_lang.t("详情", "詳情", "Inspect"))
                                                        .on_click(move |_, window, cx| {
                                                            cx.stop_propagation();
                                                            e_inspect_btn.update(cx, |this, cx| {
                                                                this.open_game_inspector_sheet(
                                                                    aid, window, cx,
                                                                );
                                                            });
                                                        }),
                                                ),
                                        )
                                        .into_any_element(),
                                );
                            }
                            let fetch_parts = if !missing_small.is_empty() {
                                Some((
                                    app.ui_lang().steam_code().to_string(),
                                    app.config.proxy_url.clone(),
                                    app.service.data_dir.clone(),
                                    std::sync::Arc::clone(&app.runtime),
                                    std::sync::Arc::clone(&app.artwork_inflight),
                                    std::sync::Arc::clone(&app.artwork_sem),
                                ))
                            } else {
                                None
                            };
                            if let Some((lang_code, proxy_url, data_dir, rt, inflight, sem)) =
                                fetch_parts
                            {
                                SteamFolioApp::spawn_fetch_artwork_from_parts(
                                    game_entity.clone(),
                                    lang_code,
                                    proxy_url,
                                    data_dir,
                                    rt,
                                    inflight,
                                    sem,
                                    missing_small,
                                    false,
                                    cx,
                                );
                            }
                            rows
                        },
                    )
                    .size_full()
                    .track_scroll(&self.game_scroll),
                )
                .child(Scrollbar::vertical(&self.game_scroll))
                .into_any_element()
        };

        let game_panel = card()
            .size_full()
            .p(px(12.0))
            .gap(px(9.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.game_search_input).small().cleanable(true)),
                    )
                    .child(
                        recessed_well()
                            .p(px(2.0))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .flex_shrink_0()
                            .children(GameSortField::ALL.iter().map(|&sf| {
                                let is_on = self.game_sort_field == sf;
                                let arrow = if is_on {
                                    if self.game_sort_asc { " ↑" } else { " ↓" }
                                } else {
                                    ""
                                };
                                let label: SharedString =
                                    format!("{}{}", sf.label(lang), arrow).into();
                                div()
                                    .id(SharedString::from(format!("gsort-{}", sf.id_slug())))
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(RADIUS_SM)
                                    .cursor_pointer()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .font_weight(if is_on {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .border_1()
                                    .border_color(if is_on {
                                        accent_border()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .bg(if is_on {
                                        accent_tint()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .text_color(if is_on {
                                        text_bright()
                                    } else {
                                        muted_color()
                                    })
                                    .hover(|s| s.text_color(text_bright()))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.game_sort_field == sf {
                                            this.game_sort_asc = !this.game_sort_asc;
                                        } else {
                                            this.game_sort_field = sf;
                                            this.game_sort_asc = sf.default_asc();
                                        }
                                        this.rebuild_filtered_games(cx);
                                        this.reset_game_scroll();
                                        cx.notify();
                                    }))
                            })),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .flex_wrap()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(GameFilter::ALL.iter().map(|&flt| {
                                let newly_cnt = self.newly_added_ids.len();
                                let label: SharedString = if flt == GameFilter::NewlyAdded && newly_cnt > 0 {
                                    format!("{} ({})", flt.label(lang), newly_cnt).into()
                                } else {
                                    flt.label(lang).into()
                                };
                                let is_on = self.game_filter == flt;
                                div()
                                    .id(SharedString::from(format!("gf-{}", flt.id_slug())))
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if is_on {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .border_1()
                                    .border_color(if is_on {
                                        accent_border()
                                    } else {
                                        hairline()
                                    })
                                    .bg(if is_on {
                                        accent_tint()
                                    } else {
                                        rgba(0x060a11cc).into()
                                    })
                                    .text_color(if is_on {
                                        text_bright()
                                    } else {
                                        muted_color()
                                    })
                                    .hover(|s| s.border_color(accent_border()).text_color(text_bright()))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.game_filter = flt;
                                        this.rebuild_filtered_games(cx);
                                        this.reset_game_scroll();
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child({
                        let has_active_filter = self.selected_collection.is_some()
                            || self.game_filter != GameFilter::All
                            || !self.game_search_input.read(cx).value().trim().is_empty();
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .when(has_active_filter, |el| {
                                el.child(
                                    Button::new("lib-reset-filters")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .label(lang.t("重置筛选", "重設篩選", "Reset"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.selected_collection = None;
                                            this.game_filter = GameFilter::All;
                                            this.game_search_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.rebuild_filtered_games(cx);
                                            this.reset_game_scroll();
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(div().size(px(6.0)).rounded_full().bg(ok_color()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(format!(
                                                "{} {}",
                                                matched_count,
                                                lang.t(
                                                    "项 · 点击任意行查看归类依据",
                                                    "項 · 點擊任意行檢視歸類依據",
                                                    "items · Click any row to inspect"
                                                )
                                            )),
                                    ),
                            )
                    }),
            )
            // Table Header
            .child(
                h_flex()
                    .w_full()
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded_t(RADIUS_MD)
                    .bg(elevated_color())
                    .border_1()
                    .border_color(hairline())
                    .gap(px(12.0))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_color())
                    .child(
                        div()
                            .w(px(356.0))
                            .min_w(px(270.0))
                            .child(lang.t("游戏 / AppID", "遊戲 / AppID", "Game / AppID")),
                    )
                    .child(div().w(px(106.0)).flex_shrink_0().child(
                        match self.game_sort_field {
                            GameSortField::LastPlayed => {
                                lang.t("上次游玩 / 状态", "上次遊玩 / 狀態", "Last Played")
                            }
                            GameSortField::Review => {
                                lang.t("好评率 / 状态", "好評率 / 狀態", "Rating / Flags")
                            }
                            _ => lang.t("时长 / 状态", "時長 / 狀態", "Time / Flags"),
                        },
                    ))
                    .child(div().flex_1().child(lang.t(
                        "已分配分类（悬停 +N 查看全部）",
                        "已分配分類（懸停 +N 檢視全部）",
                        "Assigned Categories (hover +N for all)",
                    )))
                    .child(
                        div()
                            .w(px(64.0))
                            .text_right()
                            .child(lang.t("详情", "詳情", "Inspect")),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_x_1()
                    .border_b_1()
                    .border_color(hairline())
                    .rounded_b(RADIUS_MD)
                    .child(game_list),
            );

        v_flex()
            .size_full()
            .child(quick_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        h_resizable("lib-split")
                            .child(
                                resizable_panel()
                                    .size(px(300.0))
                                    .size_range(px(230.0)..px(440.0))
                                    .child(div().size_full().pr(px(6.0)).child(sidebar)),
                            )
                            .child(
                                resizable_panel()
                                    .child(div().size_full().pl(px(6.0)).child(game_panel)),
                            ),
                    ),
            )
    }
}
