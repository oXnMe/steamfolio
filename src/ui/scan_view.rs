//! Step 1: Scan Library view — Obsidian Vault Workspace with hero KPIs, proportional composition bar,
//! crisp Lucide vector icons, and non-blocking hydration skeleton.

use super::theme::{
    accent_border, accent_color, accent_tint, card, composition_bar, danger_color, elevated_color,
    hairline, kpi_tile, muted_color, ok_color, pill, purple_color, recessed_well, section_header,
    status_dot, subtle_color, svg_icon, text_bright, text_color, warn_color, PillTone, RADIUS_MD,
    RADIUS_SM,
};
use super::{ActiveTab, SteamFolioApp};
use crate::enricher::ProbeState;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    div, img, prelude::*, px, rgb, rgba, Context, FontWeight, IntoElement, ObjectFit, Window,
};
use serde_json::json;

impl SteamFolioApp {
    pub fn render_scan_tab(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.ui_lang();
        let active_path = if !self.config.steam_path.trim().is_empty() {
            self.config.steam_path.clone()
        } else if !self.active_steam_path.is_empty() {
            self.active_steam_path.clone()
        } else {
            lang.t(
                "未检测到，请点击右侧「修改路径」手动指定",
                "未偵測到，請點擊右側「修改路徑」手動指定",
                "Not detected — click Change Path on the right",
            )
            .into()
        };

        let selected_id = if !self.config.steam_id64.trim().is_empty() {
            self.config.steam_id64.clone()
        } else {
            self.accounts
                .first()
                .map(|a| a.steam_id64.clone())
                .unwrap_or_default()
        };

        let has_api = !self.config.steam_api_key.trim().is_empty();
        let has_wiki_wd = self.config.open_wiki.enabled && self.config.open_wiki.use_wikidata;
        let has_wiki_pcgw = self.config.open_wiki.enabled && self.config.open_wiki.use_pcgamingwiki;
        let has_wiki_vndb = self.config.open_wiki.enabled && self.config.open_wiki.use_vndb;
        let has_igdb_keys = !self.config.igdb.client_id.trim().is_empty()
            && !self.config.igdb.client_secret.trim().is_empty();
        let has_igdb_enabled = self.config.igdb.enabled;

        // Structured live connectivity rows for the 4 real metadata sources
        // Connectivity badge ALWAYS reflects real network reachability independent of enable switch!
        let render_source_row = |id: &'static str,
                                 name: &'static str,
                                 subtitle: String,
                                 tags: Vec<(&'static str, PillTone)>| {
            let probe = self
                .probe_states
                .get(id)
                .cloned()
                .unwrap_or(ProbeState::Idle);

            let (dot_col, badge_text, badge_tone) = match probe {
                ProbeState::Online(ms) => (
                    ok_color(),
                    format!("{} · {}ms", lang.t("已连通", "已連通", "Online"), ms),
                    PillTone::Ok,
                ),
                ProbeState::Checking => (
                    accent_color(),
                    lang.t("检测中...", "偵測中...", "Testing...").into(),
                    PillTone::Accent,
                ),
                ProbeState::Blocked(code) => (
                    warn_color(),
                    format!("{} ({})", lang.t("受限", "受限", "Blocked"), code),
                    PillTone::Warn,
                ),
                ProbeState::Error(msg) => (
                    danger_color(),
                    format!("{} · {}", lang.t("不可达", "無法連線", "Unreachable"), msg),
                    PillTone::Danger,
                ),
                ProbeState::Disabled | ProbeState::Idle => (
                    subtle_color(),
                    lang.t("待检测", "待偵測", "Pending").into(),
                    PillTone::Muted,
                ),
            };

            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(RADIUS_SM)
                .bg(rgba(0xffffff05))
                .border_1()
                .border_color(hairline())
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(9.0))
                        .child(status_dot(dot_col))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.0))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(text_bright())
                                                .child(name),
                                        )
                                        .children(
                                            tags.into_iter().map(|(lbl, tone)| pill(lbl, tone)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_color())
                                        .truncate()
                                        .child(subtitle),
                                ),
                        ),
                )
                .child(div().flex_shrink_0().child(pill(badge_text, badge_tone)))
        };

        // Left Column: Account Picker + Data Source Matrix + Scan Actions
        let left_card = card()
            .flex_1()
            .min_w_0()
            .gap(px(14.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div().flex_1().min_w_0().child(section_header(
                            IconName::CircleUser,
                            lang.t("选择 Steam 账号并扫描", "選擇 Steam 帳號並掃描", "Select Steam Account & Scan"),
                            format!("{}{}", lang.t("路径：", "路徑：", "Path: "), active_path),
                        )),
                    )
                    .child(
                        h_flex()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .child(
                                Button::new("scan-refresh-env")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label(lang.t("重新检测", "重新偵測", "Redetect"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_env();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("scan-edit-path")
                                    .ghost()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(lang.t("修改路径", "修改路徑", "Path"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_tab(ActiveTab::Settings, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(7.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_color())
                            .child(lang.t(
                                "本地已发现账号（点击切换后重新扫描即可）",
                                "本機已發現帳號（點擊切換後重新掃描即可）",
                                "Detected local Steam accounts (click to switch, then re-scan)",
                            )),
                    )
                    .child(if self.snapshot_loading && self.accounts.is_empty() {
                        v_flex()
                            .gap(px(8.0))
                            .child(Skeleton::new().w_full().h(px(56.0)).rounded(RADIUS_MD))
                            .into_any_element()
                    } else if self.accounts.is_empty() {
                        recessed_well()
                            .p(px(16.0))
                            .text_xs()
                            .text_color(muted_color())
                            .child(lang.t(
                                "未检测到本地 Steam 账号，请点击右上角「修改路径」检查 Steam 安装目录。",
                                "未偵測到本機 Steam 帳號，請點擊右上角「修改路徑」檢查 Steam 安裝目錄。",
                                "No local Steam accounts detected. Click Path above to verify your Steam folder.",
                            ))
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap(px(7.0))
                            .max_h(px(210.0))
                            .overflow_y_scrollbar()
                            .children(self.accounts.iter().enumerate().map(|(i, acc)| {
                                let is_active = acc.steam_id64 == selected_id;
                                let sid = acc.steam_id64.clone();
                                let persona = if !acc.persona_name.is_empty() {
                                    acc.persona_name.clone()
                                } else if !acc.account_name.is_empty() {
                                    acc.account_name.clone()
                                } else {
                                    format!(
                                        "{} {}",
                                        lang.t("账号", "帳號", "Account"),
                                        acc.account_id
                                    )
                                };
                                let initial = persona
                                    .chars()
                                    .next()
                                    .unwrap_or('S')
                                    .to_uppercase()
                                    .to_string();
                                let avatar_el = if let Some(Some(p)) =
                                    self.avatar_paths.get(&acc.steam_id64)
                                {
                                    img(p.clone())
                                        .size(px(40.0))
                                        .rounded_full()
                                        .border_2()
                                        .border_color(if is_active {
                                            accent_color()
                                        } else {
                                            rgba(0xffffff22).into()
                                        })
                                        .object_fit(ObjectFit::Cover)
                                        .into_any_element()
                                } else {
                                    div()
                                        .size(px(40.0))
                                        .rounded_full()
                                        .bg(elevated_color())
                                        .border_2()
                                        .border_color(accent_border())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(accent_color())
                                        .child(initial)
                                        .into_any_element()
                                };
                                let sub = if !acc.account_name.is_empty() {
                                    format!("{} · {}", acc.account_name, acc.steam_id64)
                                } else {
                                    acc.steam_id64.clone()
                                };

                                h_flex()
                                    .id(("acc-card", i))
                                    .items_center()
                                    .gap(px(12.0))
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .rounded(RADIUS_MD)
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if is_active {
                                        accent_border()
                                    } else {
                                        hairline()
                                    })
                                    .bg(if is_active {
                                        accent_tint()
                                    } else {
                                        rgba(0x070b13b8).into()
                                    })
                                    .hover(|s| s.border_color(accent_border()))
                                    .child(avatar_el)
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(text_bright())
                                                            .truncate()
                                                            .child(persona),
                                                    )
                                                    .when(acc.most_recent, |el| {
                                                        el.child(pill(
                                                            lang.t("最近登录", "最近登入", "Recent"),
                                                            PillTone::Ok,
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted_color())
                                                    .truncate()
                                                    .child(sub),
                                            ),
                                    )
                                    .when(is_active, |el| {
                                        el.child(svg_icon(IconName::CircleCheck, 16.0, accent_color()))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.apply_config_patch(
                                            json!({ "steam_id64": sid }),
                                            None,
                                            window,
                                            cx,
                                        );
                                    }))
                            }))
                            .into_any_element()
                    }),
            )
            // Live Metadata Sources Connectivity Panel (Steam · Wikidata · PCGamingWiki · IGDB)
            .child(
                recessed_well()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_color())
                                    .child(lang.t(
                                        "数据源连接状态",
                                        "資料來源連線狀態",
                                        "Metadata Sources & Connectivity",
                                    )),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        Button::new("btn-probe-sources")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::RefreshCw)
                                            .label(if self.probing_sources {
                                                lang.t("检测中...", "偵測中...", "Testing...")
                                            } else {
                                                lang.t("测试连通性", "測試連通性", "Test Connection")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.spawn_probe_sources(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("goto-settings-src")
                                            .link()
                                            .xsmall()
                                            .icon(IconName::Settings)
                                            .label(lang.t("配置", "設定", "Configure"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.switch_tab(ActiveTab::Settings, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(render_source_row(
                                "steam",
                                "Steam",
                                lang.t(
                                    "本地 VDF + 商店批量接口（含封面素材与社区标签）",
                                    "本機 VDF + 商店批次介面（含封面素材與社群標籤）",
                                    "Local VDF + Store Batch API (covers & community tags)",
                                )
                                .into(),
                                vec![if has_api {
                                    (
                                        lang.t("Web API Key 已配置", "Web API Key 已設定", "Web API Key Set"),
                                        PillTone::Ok,
                                    )
                                } else {
                                    (
                                        lang.t("Web API Key 未配置", "Web API Key 未設定", "Web API Key Missing"),
                                        PillTone::Warn,
                                    )
                                }],
                            ))
                            .child(render_source_row(
                                "wikidata",
                                "Wikidata",
                                lang.t(
                                    "免密钥 SPARQL 官方系列与标准题材库",
                                    "免金鑰 SPARQL 官方系列與標準題材庫",
                                    "Keyless SPARQL official franchises & curated genres",
                                )
                                .into(),
                                vec![if has_wiki_wd {
                                    (lang.t("已启用", "已啟用", "Enabled"), PillTone::Accent)
                                } else {
                                    (lang.t("未启用", "未啟用", "Disabled"), PillTone::Muted)
                                }],
                            ))
                            .child(render_source_row(
                                "pcgamingwiki",
                                "PCGamingWiki",
                                lang.t(
                                    "PC / 独立游戏补充库（偶发 Cloudflare 防护受限）",
                                    "PC / 獨立遊戲補充庫（偶發 Cloudflare 防護受限）",
                                    "PC & indie supplement (subject to Cloudflare checks)",
                                )
                                .into(),
                                vec![if has_wiki_pcgw {
                                    (lang.t("已启用", "已啟用", "Enabled"), PillTone::Accent)
                                } else {
                                    (lang.t("未启用", "未啟用", "Disabled"), PillTone::Muted)
                                }],
                            ))
                            .child(render_source_row(
                                "vndb",
                                "VNDB",
                                lang.t(
                                    "免密钥视觉小说 / Galgame 库（自动补全原厂社团与题材）",
                                    "免金鑰視覺小說 / Galgame 庫（自動補全原廠社團與題材）",
                                    "Keyless visual novel database (canonical VN studios & genres)",
                                )
                                .into(),
                                vec![if has_wiki_vndb {
                                    (lang.t("已启用", "已啟用", "Enabled"), PillTone::Accent)
                                } else {
                                    (lang.t("未启用", "未啟用", "Disabled"), PillTone::Muted)
                                }],
                            ))
                            .child(render_source_row(
                                "igdb",
                                "IGDB",
                                lang.t(
                                    "Twitch 权威游戏库增强（系列 / 题材 / 视角）",
                                    "Twitch 權威遊戲庫增強（系列 / 題材 / 視角）",
                                    "Twitch editorial game database (franchises & genres)",
                                )
                                .into(),
                                vec![
                                    if has_igdb_keys {
                                        (
                                            lang.t("Twitch 密钥已配置", "Twitch 金鑰已設定", "Twitch Key Set"),
                                            PillTone::Ok,
                                        )
                                    } else {
                                        (
                                            lang.t("Twitch 密钥未配置", "Twitch 金鑰未設定", "Twitch Key Missing"),
                                            PillTone::Warn,
                                        )
                                    },
                                    if has_igdb_enabled {
                                        (lang.t("已启用", "已啟用", "Enabled"), PillTone::Accent)
                                    } else {
                                        (lang.t("未启用", "未啟用", "Disabled"), PillTone::Muted)
                                    },
                                ],
                            ))
                            .child({
                                let cstat = crate::catalog::catalog_status();
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .px(px(10.0))
                                    .py(px(8.0))
                                    .rounded(RADIUS_SM)
                                    .bg(accent_tint())
                                    .border_1()
                                    .border_color(accent_border())
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(svg_icon(IconName::BookOpen, 14.0, accent_color()))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.0))
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(text_bright())
                                                                    .child(lang.t(
                                                                        "分类规则库",
                                                                        "分類規則庫",
                                                                        "Catalog Rules",
                                                                    )),
                                                            )
                                                            .child(pill(
                                                                format!(
                                                                    "v{} · {} {} · {} {}",
                                                                    cstat.version,
                                                                    cstat.series_count,
                                                                    lang.t("系列", "系列", "series"),
                                                                    cstat.studios_count,
                                                                    lang.t("厂牌", "廠牌", "studios"),
                                                                ),
                                                                PillTone::Accent,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted_color())
                                                            .truncate()
                                                            .child(lang.t(
                                                                "社区共创系列词典、厂商族谱与 AppID 纠偏，支持在线诊断判定路径",
                                                                "社群共創系列詞典、廠商族譜與 AppID 糾偏，支援線上診斷判定路徑",
                                                                "Community series, studio tree & AppID overrides with online diagnostics",
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div().flex_shrink_0().child(
                                            Button::new("scan-open-catalog")
                                                .secondary()
                                                .xsmall()
                                                .icon(IconName::ExternalLink)
                                                .label(lang.t("规则库", "規則庫", "Catalog"))
                                                .on_click(|_, _, _| {
                                                    let _ = open::that(
                                                        crate::catalog::CATALOG_PORTAL_URL,
                                                    );
                                                }),
                                        ),
                                    )
                            }),
                    ),
            )
            // Primary & Sub Scan Actions (disabled during active background scan to prevent double-submit)
            .child({
                let is_busy = self.task_progress.lock().unwrap().running;
                v_flex()
                    .gap(px(9.0))
                    .mt_auto()
                    .child(
                        Button::new("btn-scan-full")
                            .primary()
                            .w_full()
                            .disabled(is_busy)
                            .icon(IconName::Play)
                            .label(if is_busy {
                                lang.t("正在执行任务中...", "正在執行任務中...", "Task Running...")
                            } else {
                                lang.t(
                                    "开始完整扫描与元数据补全",
                                    "開始完整掃描與中繼資料補全",
                                    "Start Full Scan & Metadata Enrichment",
                                )
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_bg_task("scan_full", window, cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(7.0))
                            .child(
                                Button::new("btn-scan-offline")
                                    .secondary()
                                    .small()
                                    .flex_1()
                                    .disabled(is_busy)
                                    .icon(IconName::HardDrive)
                                    .label(lang.t("极速离线扫描", "極速離線掃描", "Fast Offline Scan"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_bg_task("scan_offline", window, cx);
                                    })),
                            )
                            .when(self.config.open_wiki.enabled, |el| {
                                el.child(
                                    Button::new("btn-wiki-quick")
                                        .ghost()
                                        .small()
                                        .flex_1()
                                        .disabled(is_busy)
                                        .icon(IconName::BookOpen)
                                        .label(lang.t("补拉 Wiki / VNDB", "補拉 Wiki / VNDB", "Enrich Wiki / VNDB"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_bg_task("wiki", window, cx);
                                        })),
                                )
                            })
                            .when(self.config.igdb.enabled, |el| {
                                el.child(
                                    Button::new("btn-igdb-quick")
                                        .ghost()
                                        .small()
                                        .flex_1()
                                        .disabled(is_busy)
                                        .icon(IconName::Globe)
                                        .label(lang.t("补拉 IGDB", "補拉 IGDB", "Enrich IGDB"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_bg_task("igdb", window, cx);
                                        })),
                                )
                            }),
                    )
            });

        // Right Column: 4 Hero KPIs + Proportional Composition Bar + Diagnostics Console + Single CTA
        let is_busy_right = self.task_progress.lock().unwrap().running;
        let right_card = card()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::ChartPie,
                        lang.t("游戏库扫描概览", "遊戲庫掃描概覽", "Library Scan Overview"),
                        self.cache_summary.clone(),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("btn-clear-cache")
                                .ghost()
                                .small()
                                .disabled(is_busy_right)
                                .icon(IconName::Delete)
                                .label(lang.t("清理缓存", "清理快取", "Clear Cache"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_clear_cache_dialog(window, cx);
                                })),
                        ),
                    ),
            )
            .child(if self.snapshot_loading {
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(Skeleton::new().flex_1().h(px(68.0)).rounded(RADIUS_MD))
                            .child(Skeleton::new().flex_1().h(px(68.0)).rounded(RADIUS_MD))
                            .child(Skeleton::new().flex_1().h(px(68.0)).rounded(RADIUS_MD))
                            .child(Skeleton::new().flex_1().h(px(68.0)).rounded(RADIUS_MD)),
                    )
                    .child(Skeleton::new().w_full().h(px(74.0)).rounded(RADIUS_MD))
                    .into_any_element()
            } else {
                v_flex()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(kpi_tile(
                                self.stats.total.to_string(),
                                lang.t("库项目总计", "庫項目總計", "Total Items"),
                                text_bright(),
                            ))
                            .child(kpi_tile(
                                self.stats.visible_games.to_string(),
                                lang.t("可见游戏", "可見遊戲", "Visible Games"),
                                ok_color(),
                            ))
                            .child(kpi_tile(
                                self.stats.collections_count.to_string(),
                                lang.t("生成分类数", "產生分類數", "Collections"),
                                accent_color(),
                            ))
                            .child(kpi_tile(
                                self.stats.installed.to_string(),
                                lang.t("本地已安装", "本機已安裝", "Installed"),
                                rgb(0x38bdf8).into(),
                            )),
                    )
                    .child({
                        let comp_segments = [
                            (lang.t("可见游戏", "可見遊戲", "Games"), self.stats.visible_games, ok_color()),
                            (lang.t("家庭共享", "家庭共享", "Family"), self.stats.family_shared, rgb(0xfb923c).into()),
                            (lang.t("已隐藏", "已隱藏", "Hidden"), self.stats.hidden, subtle_color()),
                            (lang.t("原声音轨", "原聲音軌", "OST"), self.stats.soundtracks, purple_color()),
                            (lang.t("软件/工具", "軟體/工具", "Tools"), self.stats.software_tools, rgb(0xe879a8).into()),
                            (lang.t("已下架", "已下架", "Delisted"), self.stats.delisted, warn_color()),
                        ];
                        let total_str = match lang {
                            crate::i18n::UiLang::ZhCn => format!("共 {} 项", self.stats.total),
                            crate::i18n::UiLang::ZhTw => format!("共 {} 項", self.stats.total),
                            crate::i18n::UiLang::En => format!("{} total", self.stats.total),
                        };
                        composition_bar(
                            lang.t("库结构构成分布", "庫結構組成分布", "Library Composition"),
                            total_str,
                            &comp_segments,
                        )
                    })
                    .into_any_element()
            })
            .child(
                recessed_well()
                    .flex_1()
                    .min_h(px(130.0))
                    .p(px(12.0))
                    .overflow_y_scrollbar()
                    .text_xs()
                    .text_color(muted_color())
                    .child(self.diagnostics_text.clone()),
            )
            .when(self.stats.total > 0, |el| {
                el.child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(14.0))
                        .py(px(11.0))
                        .rounded(RADIUS_MD)
                        .bg(rgba(0x34d39914))
                        .border_1()
                        .border_color(rgba(0x34d39945))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(svg_icon(IconName::CircleCheck, 16.0, ok_color())),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(rgb(0xd1fae5))
                                        .child(lang.t(
                                            "扫描就绪，可进入「预览与整理」查看 Steam 侧边栏排序与游戏详情。",
                                            "掃描就緒，可進入「預覽與整理」檢視 Steam 側邊欄排序與遊戲詳情。",
                                            "Ready — inspect sidebar sorting & game details in Preview.",
                                        )),
                                ),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                Button::new("btn-scan-next")
                                    .primary()
                                    .small()
                                    .icon(IconName::ArrowRight)
                                    .label(lang.t("预览与整理", "預覽與整理", "Open Preview"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_tab(ActiveTab::Library, cx);
                                    })),
                            ),
                        ),
                )
            });

        h_flex()
            .size_full()
            .gap(px(16.0))
            .items_stretch()
            .child(left_card)
            .child(right_card)
    }
}
