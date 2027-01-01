//! Unified Settings view — Balanced 2x2 Equal-Height Obsidian Bento Grid with tactile Switch toggles
//! and Lucide SVG section headers.

use super::theme::{
    accent_border, accent_tint, card, divider, field_label, hairline, muted_color, ok_color, pill,
    recessed_well, section_header, status_dot, text_bright, text_color, warn_color, PillTone,
    RADIUS_SM,
};
use super::{ActiveTab, McpMode, SteamFolioApp};
use crate::i18n::UiLang;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::{div, prelude::*, px, rgb, rgba, Context, IntoElement, Window};
use serde_json::json;

impl SteamFolioApp {
    pub fn render_settings_tab(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.ui_lang();
        let header = card()
            .p(px(12.0))
            .mb(px(12.0))
            .gap(px(10.0))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(section_header(
                        IconName::Settings,
                        lang.t("常规、数据源与 MCP 设置", "一般、資料來源與 MCP 設定", "General, Data Sources & MCP"),
                        lang.t(
                            "界面与封面语言、Steam 路径、Web API、代理、免费 Wiki 权威库、MCP 服务与可选 IGDB",
                            "介面與封面語言、Steam 路徑、Web API、代理、免費 Wiki 權威庫、MCP 服務與可選 IGDB",
                            "UI & artwork language, Steam path, Web API, proxy, keyless Wiki, MCP Server & optional IGDB",
                        ),
                    ))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                Button::new("set-back-scan")
                                    .ghost()
                                    .small()
                                    .icon(IconName::ArrowLeft)
                                    .label(lang.t("返回扫描库", "返回掃描庫", "Back to Scan"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.switch_tab(ActiveTab::Scan, cx);
                                    })),
                            )
                            .child(
                                Button::new("set-open-dir")
                                    .ghost()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(lang.t("配置目录", "設定目錄", "Data Folder"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let dir = this.service.data_dir.clone();
                                        let _ = open::that(&dir);
                                        window.push_notification(
                                            Notification::info(format!(
                                                "{} {}",
                                                lang.t("已打开目录:", "已開啟目錄:", "Opened folder:"),
                                                dir.display()
                                            )),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("set-save-all")
                                    .primary()
                                    .small()
                                    .icon(IconName::Check)
                                    .label(lang.t("保存全部设置", "儲存全部設定", "Save All"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_settings_inputs(true, window, cx);
                                    })),
                            ),
                    ),
            )
            .child(div().w_full().h(px(1.0)).bg(hairline()))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .child(super::theme::svg_icon(
                                IconName::Globe,
                                14.0,
                                super::theme::accent_color(),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .flex_shrink_0()
                                    .child(lang.t(
                                        "界面与 Steam 素材语言",
                                        "介面與 Steam 素材語言",
                                        "Interface & Artwork Language",
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .truncate()
                                    .child(lang.t(
                                        "同步控制应用界面、商店元数据与 small_capsule / header_image 语言（缺失自动回退英文）",
                                        "同步控制應用介面、商店中繼資料與 small_capsule / header_image 語言（缺失自動回退英文）",
                                        "Controls UI copy, store metadata & localized small_capsule / header_image (falls back to English)",
                                    )),
                            ),
                    )
                    .child(
                        recessed_well()
                            .p(px(2.0))
                            .flex()
                            .items_center()
                            .gap(px(2.0))
                            .flex_shrink_0()
                            .children(UiLang::ALL.iter().map(|&opt| {
                                let active = lang == opt;
                                div()
                                    .id(gpui_kit::SharedString::from(format!(
                                        "lang-btn-{}",
                                        opt.steam_code()
                                    )))
                                    .px(px(11.0))
                                    .py(px(4.0))
                                    .rounded(RADIUS_SM)
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(if active {
                                        gpui_kit::FontWeight::SEMIBOLD
                                    } else {
                                        gpui_kit::FontWeight::NORMAL
                                    })
                                    .bg(if active {
                                        accent_tint()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        accent_border()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .text_color(if active {
                                        text_bright()
                                    } else {
                                        muted_color()
                                    })
                                    .hover(|s| s.text_color(text_bright()))
                                    .child(opt.display_name())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_language(opt, window, cx);
                                    }))
                            })),
                    ),
            )
            .child(div().w_full().h(px(1.0)).bg(hairline()))
            .child({
                let cstat = crate::catalog::catalog_status();
                let src_lbl = match cstat.source.as_str() {
                    "remote" => lang.t("远程热更", "遠端熱更", "Hot-updated"),
                    "cached" => lang.t("本地缓存", "本機快取", "Cached"),
                    _ => lang.t("内置基线", "內建基線", "Embedded"),
                };
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .child(super::theme::svg_icon(
                                IconName::BookOpen,
                                14.0,
                                super::theme::accent_color(),
                            ))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(text_bright())
                                    .flex_shrink_0()
                                    .child(lang.t(
                                        "分类规则库",
                                        "分類規則庫",
                                        "Catalog Rules",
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
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(muted_color())
                                    .truncate()
                                    .child(format!(
                                        "{} {} · {} {} · {} {}",
                                        cstat.series_count,
                                        lang.t("系列", "系列", "series"),
                                        cstat.studios_count,
                                        lang.t("厂商", "廠商", "studios"),
                                        cstat.overrides_count,
                                        lang.t("精准纠偏", "精準糾偏", "overrides"),
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                Button::new("set-catalog-check")
                                    .secondary()
                                    .xsmall()
                                    .icon(IconName::RefreshCw)
                                    .disabled(self.catalog_checking)
                                    .label(if self.catalog_checking {
                                        lang.t("检查中...", "檢查中...", "Checking...")
                                    } else {
                                        lang.t("更新规则库", "更新規則庫", "Update Rules")
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.spawn_catalog_update_check(true, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("set-catalog-contrib")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::ExternalLink)
                                    .label(lang.t(
                                        "打开规则库 (db.pixsky.net)",
                                        "開啟規則庫 (db.pixsky.net)",
                                        "Open Catalog (db.pixsky.net)",
                                    ))
                                    .on_click(|_, _, _| {
                                        let _ = open::that(crate::catalog::CATALOG_PORTAL_URL);
                                    }),
                            ),
                    )
            });

        // Helper for tactile Switch setting rows with crisp hover feedback
        let switch_row = |id: &'static str,
                          label: &'static str,
                          checked: bool,
                          on_toggle: Box<dyn Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static>| {
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(7.0))
                .py(px(5.0))
                .rounded(RADIUS_SM)
                .hover(|s| s.bg(rgba(0xffffff06)))
                .child(div().flex_1().text_xs().text_color(text_color()).child(label))
                .child(Switch::new(id).small().checked(checked).on_click(on_toggle))
        };

        // Row 1 Left: Steam Path, Web API, Proxy & Metadata Fetch Switches
        let row1_left = card()
            .flex_1()
            .min_w_0()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::HardDrive,
                        lang.t("Steam 路径、Web API 与元数据拉取", "Steam 路徑、Web API 與中繼資料拉取", "Steam Path, Web API & Metadata"),
                        lang.t("本地路径、Web API、系统代理与商店元数据缓存开关", "本機路徑、Web API、系統代理與商店中繼資料快取開關", "Local path, Web API, proxy & store metadata toggles"),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("set-redetect")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label(lang.t("重新检测", "重新偵測", "Re-detect"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.refresh_env();
                                    window.push_notification(
                                        Notification::info(lang.t(
                                            "已重新检测 Steam 环境",
                                            "已重新偵測 Steam 環境",
                                            "Re-detected Steam environment",
                                        )),
                                        cx,
                                    );
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .gap(px(5.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(lang.t(
                                                "Steam 安装路径（留空则自动使用已检测路径）",
                                                "Steam 安裝路徑（留空則自動使用已偵測路徑）",
                                                "Steam Path (leave empty for auto-detected path)",
                                            )),
                                    )
                                    .child(if !self.active_steam_path.is_empty() {
                                        h_flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .min_w_0()
                                            .child(status_dot(ok_color()))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(0x8eeac7))
                                                    .truncate()
                                                    .child(format!(
                                                        "{} {}",
                                                        lang.t("已检测：", "已偵測：", "Detected:"),
                                                        self.active_steam_path
                                                    )),
                                            )
                                    } else {
                                        h_flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(status_dot(warn_color()))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(0xfde18a))
                                                    .child(lang.t(
                                                        "未检测到，请手动填写",
                                                        "未偵測到，請手動填寫",
                                                        "Not detected — enter manually",
                                                    )),
                                            )
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.steam_path_input).small()))
                                    .child(
                                        Button::new("set-browse-steam")
                                            .secondary()
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .label(lang.t("浏览...", "瀏覽...", "Browse..."))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.browse_steam_path(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.0))
                                            .mb(px(5.0))
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted_color())
                                                            .child("Steam Web API Key"),
                                                    )
                                                    .child(if !self.config.steam_api_key.trim().is_empty() {
                                                        pill(
                                                            lang.t("已配置", "已設定", "Configured"),
                                                            PillTone::Ok,
                                                        )
                                                    } else {
                                                        pill(
                                                            lang.t("未配置", "未設定", "Not Set"),
                                                            PillTone::Warn,
                                                        )
                                                    }),
                                            )
                                            .child(
                                                Button::new("open-steam-apikey")
                                                    .link()
                                                    .xsmall()
                                                    .icon(IconName::ExternalLink)
                                                    .label(lang.t("申请", "申請", "Get Key"))
                                                    .on_click(|_, _, _| {
                                                        let _ = open::that(
                                                            "https://steamcommunity.com/dev/apikey",
                                                        );
                                                    }),
                                            ),
                                    )
                                    .child(Input::new(&self.api_key_input).small().mask_toggle()),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(field_label(lang.t(
                                        "网络代理（留空自动读取系统代理）",
                                        "網路代理（留空自動讀取系統代理）",
                                        "HTTP Proxy (leave empty for system proxy)",
                                    )))
                                    .child(Input::new(&self.proxy_url_input).small()),
                            ),
                    ),
            )
            .child(divider())
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(switch_row(
                        "sw-fetch-store",
                        lang.t(
                            "极速批量拉取 Steam 商店信息、社区标签、系列与好评率（推荐开启）",
                            "極速批次拉取 Steam 商店資訊、社群標籤、系列與好評率（推薦開啟）",
                            "Fast batch fetch Steam store info, tags, franchise & reviews (recommended)",
                        ),
                        self.config.fetch_store_metadata,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"fetch_store_metadata": *checked}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-fetch-rev",
                        lang.t(
                            "商店关闭时单独补拉好评率摘要",
                            "商店關閉時單獨補拉好評率摘要",
                            "Fetch review summary separately when store batch is off",
                        ),
                        self.config.fetch_reviews,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"fetch_reviews": *checked}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-fetch-ach",
                        lang.t(
                            "拉取已玩游戏成就进度以识别「全成就」（需填写 Web API Key）",
                            "拉取已玩遊戲成就進度以識別「全成就」（需填寫 Web API Key）",
                            "Fetch achievement progress to detect 100% completion (requires Web API Key)",
                        ),
                        self.config.fetch_achievements,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"fetch_achievements": *checked}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-fetch-spy",
                        lang.t(
                            "额外拉取 SteamSpy 玩家中位时长（可选，千款大库会增加耗时）",
                            "額外拉取 SteamSpy 玩家中位時長（可選，千款大庫會增加耗時）",
                            "Also fetch SteamSpy median playtime (optional, slower for large libraries)",
                        ),
                        self.config.fetch_steamspy_median,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"fetch_steamspy_median": *checked}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    )),
            );

        // Row 1 Right: MCP Agent Server (Dual-Tab Stdio / HTTP with fixed 158px snippet box)
        let mcp_snippet = match self.mcp_mode {
            McpMode::Stdio => self.mcp_stdio_json(),
            McpMode::Http => self.mcp_http_json(cx),
        };
        let mcp_hint = match self.mcp_mode {
            McpMode::Stdio => lang.t(
                "将下方 JSON 粘贴到任意 MCP 客户端配置文件（应用关闭也可直接使用）：",
                "將下方 JSON 貼上到任意 MCP 用戶端設定檔（應用程式關閉也可直接使用）：",
                "Paste the JSON below into any MCP client config (works even when the app is closed):",
            ),
            McpMode::Http => lang.t(
                "应用打开时实时同步 GUI 状态（开关与端口修改即时生效，仅允许本机回环访问）：",
                "應用程式開啟時即時同步 GUI 狀態（開關與連接埠修改即時生效，僅允許本機迴環存取）：",
                "Live-syncs with the open GUI (toggle & port apply live; loopback-only Host/Origin guarded):",
            ),
        };
        let mcp_tab_btn = |id: &'static str, label: &'static str, mode: McpMode, cx: &mut Context<Self>| {
            let active = self.mcp_mode == mode;
            div()
                .id(id)
                .px(px(10.0))
                .py(px(4.0))
                .rounded(RADIUS_SM)
                .cursor_pointer()
                .text_xs()
                .bg(if active { accent_tint() } else { rgba(0x00000000).into() })
                .border_1()
                .border_color(if active {
                    accent_border()
                } else {
                    rgba(0x00000000).into()
                })
                .text_color(if active { text_bright() } else { muted_color() })
                .hover(|s| s.text_color(text_bright()))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.mcp_mode = mode;
                    cx.notify();
                }))
        };

        let row1_right = card()
            .flex_1()
            .min_w_0()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Bot,
                        lang.t("MCP 服务（接入 AI Agent 智能整理 · 推荐）", "MCP 服務（接入 AI Agent 智慧整理 · 推薦）", "MCP Server (AI Agent Integration · Recommended)"),
                        lang.t(
                            "接入 Cursor / Antigravity / Windsurf / Cline 等 MCP Agent 整理待分类与碎片系列",
                            "接入 Cursor / Antigravity / Windsurf / Cline 等 MCP Agent 整理待分類與碎片系列",
                            "Connect Cursor / Antigravity / Windsurf / Cline to organize uncategorized & series collections",
                        ),
                    ))
                    .child(
                        Button::new("btn-copy-mcp")
                            .primary()
                            .small()
                            .icon(IconName::Copy)
                            .label(lang.t("复制配置", "複製設定", "Copy Config"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let (txt, msg) = match this.mcp_mode {
                                    McpMode::Stdio => (
                                        this.mcp_stdio_json(),
                                        lang.t(
                                            "已复制 Stdio MCP 配置 JSON！",
                                            "已複製 Stdio MCP 設定 JSON！",
                                            "Copied Stdio MCP config JSON!",
                                        ),
                                    ),
                                    McpMode::Http => (
                                        this.mcp_http_json(cx),
                                        lang.t(
                                            "已复制 HTTP MCP 配置 JSON！",
                                            "已複製 HTTP MCP 設定 JSON！",
                                            "Copied HTTP MCP config JSON!",
                                        ),
                                    ),
                                };
                                this.copy_to_clipboard(txt, msg, window, cx);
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
                        recessed_well()
                            .p(px(3.0))
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(mcp_tab_btn("mcp-t-stdio", lang.t("Stdio 模式（通用推荐）", "Stdio 模式（通用推薦）", "Stdio Mode (Recommended)"), McpMode::Stdio, cx))
                            .child(mcp_tab_btn("mcp-t-http", lang.t("HTTP 实时模式", "HTTP 即時模式", "HTTP Live Mode"), McpMode::Http, cx)),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().text_xs().text_color(muted_color()).child(lang.t("HTTP 端口", "HTTP 連接埠", "HTTP Port")))
                            .child(
                                Switch::new("sw-mcp-http")
                                    .small()
                                    .checked(self.config.mcp.http_enabled)
                                    .on_click(cx.listener(|this, checked, window, cx| {
                                        let port: u16 = this
                                            .mcp_port_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse()
                                            .unwrap_or(this.config.mcp.http_port);
                                        this.apply_config_patch(
                                            json!({"mcp": {"http_enabled": *checked, "http_port": port}}),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(div().w(px(74.0)).child(Input::new(&self.mcp_port_input).small())),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(5.0))
                    .child(div().text_xs().text_color(muted_color()).child(mcp_hint))
                    .child(
                        recessed_well()
                            .w_full()
                            .h(px(198.0))
                            .overflow_hidden()
                            .child(
                                div()
                                    .size_full()
                                    .p(px(12.0))
                                    .overflow_y_scrollbar()
                                    .text_xs()
                                    .text_color(rgb(0xcbd5e1))
                                    .child(mcp_snippet),
                            ),
                    ),
            )
            .child({
                let tool_names: Vec<String> = crate::mcp::mcp_tool_definitions()
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|t| {
                                t.get("name").and_then(|n| n.as_str()).map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let count = tool_names.len();
                let prefix = match lang {
                    crate::i18n::UiLang::ZhCn => format!("内置 {} 工具：", count),
                    crate::i18n::UiLang::ZhTw => format!("內建 {} 工具：", count),
                    crate::i18n::UiLang::En => format!("{} built-in tools: ", count),
                };
                div()
                    .mt_auto()
                    .text_xs()
                    .text_color(muted_color())
                    .child(format!("{}{}", prefix, tool_names.join(" · ")))
            });

        // Row 2 Left: Keyless Wikidata + PCGamingWiki
        let row2_left = card()
            .flex_1()
            .min_w_0()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::BookOpen,
                        lang.t(
                            "Wikidata + VNDB + PCGamingWiki（免密钥权威库）",
                            "Wikidata + VNDB + PCGamingWiki（免金鑰權威庫）",
                            "Wikidata + VNDB + PCGamingWiki (Keyless)",
                        ),
                        lang.t(
                            "无需任何账号或 API Key，按 Steam AppID 批量补全官方系列、题材与视觉小说社团",
                            "無需任何帳號或 API Key，按 Steam AppID 批次補齊官方系列、題材與視覺小說社團",
                            "No account or API key required — enriches franchises, genres & VN studios by AppID",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("set-run-wiki")
                                .primary()
                                .small()
                                .icon(IconName::Play)
                                .label(lang.t("立即拉取", "立即拉取", "Fetch Now"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_bg_task("wiki", window, cx);
                                })),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(switch_row(
                        "sw-wiki-en",
                        lang.t("启用公开权威库增强（扫描时自动拉取，本地缓存 30 天）", "啟用公開權威庫增強（掃描時自動拉取，本機快取 30 天）", "Enable public Wiki enrichment (cached locally for 30 days)"),
                        self.config.open_wiki.enabled,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"open_wiki": {"enabled": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-wiki-wd",
                        lang.t("查询 Wikidata 维基数据（中英文双语官方系列名与标准题材）", "查詢 Wikidata 維基資料（中英文雙語官方系列名與標準題材）", "Query Wikidata (bilingual official franchises & curated genres)"),
                        self.config.open_wiki.use_wikidata,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"open_wiki": {"use_wikidata": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-wiki-pcgw",
                        lang.t("查询 PCGamingWiki（补齐 Wikidata 未收录的 PC / 独立游戏）", "查詢 PCGamingWiki（補齊 Wikidata 未收錄的 PC / 獨立遊戲）", "Query PCGamingWiki (fills indie/PC titles missing from Wikidata)"),
                        self.config.open_wiki.use_pcgamingwiki,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"open_wiki": {"use_pcgamingwiki": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-wiki-vndb",
                        lang.t(
                            "查询 VNDB 视觉小说库（自动补全 Galgame / VN 原厂社团与视觉小说题材）",
                            "查詢 VNDB 視覺小說庫（自動補全 Galgame / VN 原廠社團與視覺小說題材）",
                            "Query VNDB (canonical Galgame / Visual Novel studios & genre)",
                        ),
                        self.config.open_wiki.use_vndb,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"open_wiki": {"use_vndb": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-wiki-series",
                        lang.t("优先使用官方系列 / Franchise（精准归并跨副标题同系列游戏）", "優先使用官方系列 / Franchise（精準歸併跨副標題同系列遊戲）", "Prefer official Franchise / Series for grouping"),
                        self.config.open_wiki.prefer_wiki_series,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"open_wiki": {"prefer_wiki_series": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-wiki-genres",
                        lang.t("融合编辑部题材，并抑制 Steam 社区恶搞的「心理恐怖」等玩梗标签", "融合編輯部題材，並抑制 Steam 社群惡搞的「心理恐怖」等玩梗標籤", "Blend curated genres & suppress Steam meme tags (e.g. fake Psychological Horror)"),
                        self.config.open_wiki.prefer_wiki_genres,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"open_wiki": {"prefer_wiki_genres": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    )),
            );

        // Row 2 Right: Optional IGDB
        let row2_right = card()
            .flex_1()
            .min_w_0()
            .gap(px(10.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Globe,
                        lang.t("IGDB 权威游戏库增强（可选 · 需 Twitch 密钥）", "IGDB 權威遊戲庫增強（可選 · 需 Twitch 金鑰）", "IGDB Database Enrichment (Optional · Twitch Key)"),
                        lang.t(
                            "已有 Twitch 开发者密钥时可额外启用；没有密钥用左侧免费 Wiki 库即可",
                            "已有 Twitch 開發者金鑰時可額外啟用；沒有金鑰用左側免費 Wiki 庫即可",
                            "Optional if you have Twitch Dev keys; otherwise keyless Wiki on the left works great",
                        ),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("set-run-igdb")
                                .secondary()
                                .small()
                                .icon(IconName::Play)
                                .label(lang.t("立即拉取", "立即拉取", "Fetch Now"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_bg_task("igdb", window, cx);
                                })),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(switch_row(
                        "sw-igdb-en",
                        lang.t("启用 IGDB 元数据增强（结果本地缓存 30 天）", "啟用 IGDB 中繼資料增強（結果本機快取 30 天）", "Enable IGDB metadata enrichment (30-day local cache)"),
                        self.config.igdb.enabled,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"igdb": {"enabled": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-igdb-ser",
                        lang.t("优先使用 IGDB 官方系列 / Franchise（精准归并系列）", "優先使用 IGDB 官方系列 / Franchise（精準歸併系列）", "Prefer IGDB official Franchise / Series"),
                        self.config.igdb.prefer_igdb_series,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"igdb": {"prefer_igdb_series": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    ))
                    .child(switch_row(
                        "sw-igdb-gen",
                        lang.t("融合 IGDB 编辑部题材，并抑制误贴的「心理恐怖」等玩梗标签", "融合 IGDB 編輯部題材，並抑制誤貼的「心理恐怖」等玩梗標籤", "Blend IGDB genres & suppress meme community tags"),
                        self.config.igdb.prefer_igdb_genres,
                        Box::new(cx.listener(|this, checked, window, cx| {
                            this.apply_config_patch(
                                json!({"igdb": {"prefer_igdb_genres": *checked}}),
                                None,
                                window,
                                cx,
                            );
                        })),
                    )),
            )
            .child(
                h_flex()
                    .mt_auto()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .mb(px(5.0))
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted_color())
                                                    .child("Twitch Client ID"),
                                            )
                                            .child(
                                                if !self.config.igdb.client_id.trim().is_empty()
                                                    && !self.config.igdb.client_secret.trim().is_empty()
                                                {
                                                    pill(
                                                        lang.t("密钥已配置", "金鑰已設定", "Keys Set"),
                                                        PillTone::Ok,
                                                    )
                                                } else {
                                                    pill(
                                                        lang.t("未配置密钥", "未設定金鑰", "Keys Missing"),
                                                        PillTone::Warn,
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        Button::new("open-twitch-console")
                                            .link()
                                            .xsmall()
                                            .icon(IconName::ExternalLink)
                                            .label(lang.t("控制台", "主控台", "Console"))
                                            .on_click(|_, _, _| {
                                                let _ = open::that(
                                                    "https://dev.twitch.tv/console/apps",
                                                );
                                            }),
                                    ),
                            )
                            .child(Input::new(&self.igdb_client_id_input).small()),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(field_label("Twitch Client Secret"))
                            .child(
                                Input::new(&self.igdb_client_secret_input)
                                    .small()
                                    .mask_toggle(),
                            ),
                    ),
            );

        v_flex()
            .size_full()
            .child(header)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(16.0))
                    .overflow_y_scrollbar()
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(16.0))
                            .items_stretch()
                            .child(row1_left)
                            .child(row1_right),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(16.0))
                            .items_stretch()
                            .child(row2_left)
                            .child(row2_right),
                    ),
            )
    }
}
