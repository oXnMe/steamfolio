//! Step 3: Apply to Steam, Dry-Run Diff Preview, Export & Backups Rollback view — Obsidian Vault design.

use super::theme::{
    card, danger_color, elevated_color, empty_box, hairline, muted_color, ok_color, pill,
    recessed_well, section_header, status_dot, text_bright, text_color, warn_color,
    warning_banner, PillTone, RADIUS_MD,
};
use super::{ActiveTab, SteamFolioApp};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, IconName, Sizable as _, WindowExt as _};
use gpui_kit::{div, prelude::*, px, rgba, uniform_list, Context, FontWeight, IntoElement, Window};

impl SteamFolioApp {
    pub fn render_apply_tab(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.ui_lang();
        let entity = cx.entity().clone();
        let has_games = !self.all_games.is_empty();

        let diff_list = if let Some(ref err) = self.diff.error {
            empty_box(err.clone()).into_any_element()
        } else if self.diff.items.is_empty() {
            empty_box("暂无变更项").into_any_element()
        } else {
            let count = self.diff.items.len();
            let e = entity.clone();
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .size_full()
                .child(
                    uniform_list("diff-vlist", count, move |range, _, cx| {
                        let app = e.read(cx);
                        let mut out = Vec::with_capacity(range.len());
                        for idx in range {
                            let Some(item) = app.diff.items.get(idx) else {
                                continue;
                            };
                            let (badge_txt, tone) = match item.action.as_str() {
                                "create" => ("新增", PillTone::Ok),
                                "update" => ("更新", PillTone::Accent),
                                "delete" => ("移除", PillTone::Danger),
                                "preserve_manual" => ("保留手动", PillTone::Warn),
                                _ => ("无变化", PillTone::Muted),
                            };
                            out.push(
                                h_flex()
                                    .h(px(36.0))
                                    .w_full()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(10.0))
                                    .border_b_1()
                                    .border_color(hairline())
                                    .hover(|s| s.bg(rgba(0xffffff05)))
                                    .child(div().w(px(76.0)).child(pill(badge_txt, tone)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(text_color())
                                            .child(item.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .w(px(160.0))
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(item.detail.clone()),
                                    )
                                    .into_any_element(),
                            );
                        }
                        out
                    })
                    .size_full()
                    .track_scroll(&self.diff_scroll),
                )
                .child(Scrollbar::vertical(&self.diff_scroll))
                .into_any_element()
        };

        let left_card = card()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(11.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        gpui_kit::assets::IconName::HardDriveUpload,
                        lang.t("写入前变更预览（Dry-Run Diff）", "寫入前變更預覽（Dry-Run Diff）", "Pre-Write Diff Preview (Dry-Run)"),
                        lang.t(
                            "核对即将写入 Steam 的全部收藏夹变更，原有手动分类默认 100% 保护",
                            "核對即將寫入 Steam 的全部收藏夾變更，原有手動分類預設 100% 保護",
                            "Review all Steam collection changes before writing; manual collections are preserved by default",
                        ),
                    ))
                    .child(
                        Button::new("btn-refresh-diff")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label(lang.t("重新计算", "重新計算", "Recalculate"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_env();
                                this.refresh_diff();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(pill(format!("新增 {}", self.diff.create), PillTone::Ok))
                    .child(pill(format!("更新 {}", self.diff.update), PillTone::Accent))
                    .child(pill(format!("清理旧自动 {}", self.diff.delete), PillTone::Danger))
                    .child(pill(format!("保留手动 {}", self.diff.preserve_manual), PillTone::Warn)),
            )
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
                            .w_full()
                            .px(px(10.0))
                            .py(px(7.0))
                            .bg(elevated_color())
                            .border_b_1()
                            .border_color(hairline())
                            .gap(px(10.0))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted_color())
                            .child(div().w(px(76.0)).child("动作"))
                            .child(div().flex_1().child("收藏夹名称"))
                            .child(div().w(px(160.0)).child("变更详情")),
                    )
                    .child(diff_list),
            )
            .child(
                v_flex()
                    .gap(px(7.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(text_color())
                                    .child("强制写入（忽略 Steam 正在运行的检查，不推荐）"),
                            )
                            .child(
                                Switch::new("sw-force-write")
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
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(text_color())
                                    .child("同时清空原有的非本工具手动分类（默认关闭，保护手动分类）"),
                            )
                            .child(
                                Switch::new("sw-replace-manual")
                                    .small()
                                    .checked(self.replace_manual)
                                    .on_click(cx.listener(|this, checked, _, cx| {
                                        this.replace_manual = *checked;
                                        this.refresh_diff();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Pre-Flight Readiness Strip (clear icon+dot+text status before clicking Write)
            .child({
                let has_steam_ok = !self.active_steam_path.is_empty();
                let proc_ok = !self.steam_running || self.force_write;
                recessed_well()
                    .px(px(10.0))
                    .py(px(7.0))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(12.0))
                    .text_xs()
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_dot(if has_steam_ok { ok_color() } else { danger_color() }))
                            .child(
                                div()
                                    .text_color(if has_steam_ok { text_color() } else { muted_color() })
                                    .child(if has_steam_ok {
                                        lang.t("Steam 路径已就绪", "Steam 路徑已就緒", "Steam Path Ready")
                                    } else {
                                        lang.t("未检测到 Steam", "未偵測到 Steam", "Steam Missing")
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_dot(if proc_ok { ok_color() } else { warn_color() }))
                            .child(
                                div()
                                    .text_color(if proc_ok { text_color() } else { muted_color() })
                                    .child(if !self.steam_running {
                                        lang.t("Steam 未运行", "Steam 未執行", "Steam Closed")
                                    } else if self.force_write {
                                        lang.t("强制写入已开启", "強制寫入已開啟", "Force Write On")
                                    } else {
                                        lang.t("请先退出 Steam", "請先結束 Steam", "Close Steam First")
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(status_dot(if has_games { ok_color() } else { warn_color() }))
                            .child(
                                div()
                                    .text_color(if has_games { text_color() } else { muted_color() })
                                    .child(if has_games {
                                        format!(
                                            "{} {}",
                                            self.all_games.len(),
                                            lang.t("项已就绪", "項已就緒", "items ready")
                                        )
                                    } else {
                                        lang.t("尚未扫描游戏库", "尚未掃描遊戲庫", "Not Scanned").into()
                                    }),
                            ),
                    )
            })
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        Button::new("btn-apply-steam")
                            .primary()
                            .w_full()
                            .icon(gpui_kit::assets::IconName::HardDriveUpload)
                            .label(lang.t(
                                "自动备份并写入 Steam 客户端",
                                "自動備份並寫入 Steam 用戶端",
                                "Backup & Apply Collections to Steam",
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.refresh_env();
                                cx.notify();
                                if this.active_steam_path.is_empty() {
                                    window.push_notification(
                                        Notification::warning(lang.t(
                                            "未检测到本地 Steam 安装目录，请先在「设置」中指定 Steam 路径后再写入。",
                                            "未偵測到本機 Steam 安裝目錄，請先在「設定」中指定 Steam 路徑後再寫入。",
                                            "Steam installation not detected — configure your Steam path in Settings first.",
                                        )),
                                        cx,
                                    );
                                    return;
                                }
                                if this.all_games.is_empty() {
                                    window.push_notification(
                                        Notification::warning(lang.t(
                                            "当前尚未扫描游戏库，请先前往「扫描库」读取游戏后再写入。",
                                            "目前尚未掃描遊戲庫，請先前往「掃描庫」讀取遊戲後再寫入。",
                                            "No scanned library yet — run a scan in the Scan tab first.",
                                        )),
                                        cx,
                                    );
                                    return;
                                }
                                if this.steam_running && !this.force_write {
                                    window.push_notification(
                                        Notification::warning(lang.t(
                                            "检测到 Steam 正在运行，请先完全退出 Steam 客户端后再写入（或开启上方「强制写入」开关）。",
                                            "偵測到 Steam 正在執行，請先完全結束 Steam 用戶端後再寫入（或開啟上方「強制寫入」開關）。",
                                            "Steam is currently running — close Steam completely before writing (or enable Force Write).",
                                        )),
                                        cx,
                                    );
                                    return;
                                }
                                this.open_confirm_dialog(
                                    lang.t("确认写入 Steam", "確認寫入 Steam", "Confirm Write to Steam"),
                                    lang.t(
                                        "确定自动备份并将当前分类写入 Steam 客户端吗？",
                                        "確定自動備份並將目前分類寫入 Steam 用戶端嗎？",
                                        "Create an automatic backup and write these collections to Steam?",
                                    )
                                    .into(),
                                    lang.t("确认写入", "確認寫入", "Write to Steam"),
                                    |app, window, cx| {
                                        match app
                                            .service
                                            .apply_to_steam(app.replace_manual, app.force_write)
                                        {
                                            Ok(res) => {
                                                let bid = res
                                                    .pointer("/backup/backup_id")
                                                    .and_then(|v| v.as_str())
                                                    .unwrap_or("");
                                                window.push_notification(
                                                    Notification::success(format!(
                                                        "写入成功！已备份 {}，重新打开 Steam 即可生效。",
                                                        bid
                                                    )),
                                                    cx,
                                                );
                                                app.refresh_diff();
                                                app.refresh_backups();
                                                cx.notify();
                                            }
                                            Err(e) => {
                                                window.push_notification(
                                                    Notification::error(e.to_string()),
                                                    cx,
                                                );
                                            }
                                        }
                                    },
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(7.0))
                            .child(
                                Button::new("btn-export-collections")
                                    .secondary()
                                    .small()
                                    .flex_1()
                                    .icon(IconName::FileText)
                                    .label(lang.t("导出分类", "匯出分類", "Export"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_export_dialog(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-import-collections")
                                    .secondary()
                                    .small()
                                    .flex_1()
                                    .icon(IconName::FolderOpen)
                                    .label(lang.t("导入分类", "匯入分類", "Import"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_import_with_dialog(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("btn-clear-managed")
                                    .danger()
                                    .small()
                                    .flex_1()
                                    .icon(IconName::Delete)
                                    .label(lang.t("清理自动分类", "清理自動分類", "Clear Auto"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.refresh_env();
                                        cx.notify();
                                        if this.active_steam_path.is_empty() {
                                            window.push_notification(
                                                Notification::warning(lang.t(
                                                    "未检测到本地 Steam 安装目录，无法清理自动分类。",
                                                    "未偵測到本機 Steam 安裝目錄，無法清理自動分類。",
                                                    "Steam installation not detected — configure Steam path in Settings first.",
                                                )),
                                                cx,
                                            );
                                            return;
                                        }
                                        if this.steam_running && !this.force_write {
                                            window.push_notification(
                                                Notification::warning(lang.t(
                                                    "检测到 Steam 正在运行，请先完全退出 Steam 客户端后再清理（或开启「强制写入」）。",
                                                    "偵測到 Steam 正在執行，請先完全結束 Steam 用戶端後再清理（或開啟「強制寫入」）。",
                                                    "Steam is running — close Steam completely before clearing (or enable Force Write).",
                                                )),
                                                cx,
                                            );
                                            return;
                                        }
                                        this.open_confirm_dialog(
                                            lang.t("确认清理自动分类", "確認清理自動分類", "Confirm Clear Auto Collections"),
                                            lang.t(
                                                "确定清理所有由本工具创建的自动分类吗？（您原有的手动分类会 100% 保留）",
                                                "確定清理所有由本工具建立的自動分類嗎？（您原有的手動分類會 100% 保留）",
                                                "Remove all auto-generated collections? Your manual Steam collections remain 100% intact.",
                                            )
                                            .into(),
                                            lang.t("确认清理", "確認清理", "Clear Collections"),
                                            |app, window, cx| {
                                                match app
                                                    .service
                                                    .clear_managed_in_steam(app.force_write)
                                                {
                                                    Ok(_) => {
                                                        window.push_notification(
                                                            Notification::success(
                                                                "已清理全部自动分类（已自动备份）",
                                                            ),
                                                            cx,
                                                        );
                                                        app.refresh_diff();
                                                        app.refresh_backups();
                                                        cx.notify();
                                                    }
                                                    Err(e) => window.push_notification(
                                                        Notification::error(e.to_string()),
                                                        cx,
                                                    ),
                                                }
                                            },
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            );

        // Right Column: Historical Backups & 1-Click Rollback
        let right_card = card()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .child(section_header(
                        IconName::Undo2,
                        lang.t("历史备份与一键回滚", "歷史備份與一鍵還原", "Backups & 1-Click Rollback"),
                        lang.t(
                            "每次写入或清理前都会自动完整备份 Steam 云收藏文件",
                            "每次寫入或清理前都會自動完整備份 Steam 雲端收藏檔案",
                            "Full automatic snapshot of Steam cloud collections before every write or clear",
                        ),
                    ))
                    .child(
                        h_flex()
                            .gap(px(4.0))
                            .flex_shrink_0()
                            .child(
                                Button::new("btn-open-data")
                                    .ghost()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(lang.t("备份目录", "備份目錄", "Backup Folder"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let dir = this.service.current_user_backup_dir();
                                        let _ = open::that(&dir);
                                        window.push_notification(
                                            Notification::info(format!(
                                                "{} {}",
                                                lang.t("已打开备份目录:", "已開啟備份目錄:", "Opened backups folder:"),
                                                dir.display()
                                            )),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("btn-refresh-bks")
                                    .ghost()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label("刷新")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_backups();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(if self.backups.is_empty() {
                empty_box("暂无历史备份（首次写入 Steam 时会自动创建）").into_any_element()
            } else {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.0))
                    .overflow_y_scrollbar()
                    .children(self.backups.iter().enumerate().map(|(i, bk)| {
                        let bid = bk.backup_id.clone();
                        let bid_btn = bk.backup_id.clone();
                        let bid_del = bk.backup_id.clone();
                        let created_display = bk.created_at.replace('T', " ");
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .p(px(11.0))
                            .rounded(RADIUS_MD)
                            .bg(rgba(0x070b13b8))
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
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(text_bright())
                                            .child(bid),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_color())
                                            .child(format!(
                                                "{} {} · {} {}",
                                                lang.t("动作:", "動作:", "Action:"),
                                                bk.action,
                                                lang.t("时间:", "時間:", "Time:"),
                                                created_display
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(
                                        Button::new(("bk-rb", i))
                                            .secondary()
                                            .small()
                                            .icon(IconName::Undo2)
                                            .label(lang.t("回滚此版本", "還原此版本", "Rollback"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.refresh_env();
                                                cx.notify();
                                                if this.active_steam_path.is_empty() {
                                                    window.push_notification(
                                                        Notification::warning(lang.t(
                                                            "未检测到本地 Steam 安装目录，无法回滚备份。",
                                                            "未偵測到本機 Steam 安裝目錄，無法還原備份。",
                                                            "Steam installation not detected — configure Steam path in Settings first.",
                                                        )),
                                                        cx,
                                                    );
                                                    return;
                                                }
                                                if this.steam_running && !this.force_write {
                                                    window.push_notification(
                                                        Notification::warning(lang.t(
                                                            "检测到 Steam 正在运行，请先完全退出 Steam 客户端后再回滚（或开启「强制写入」）。",
                                                            "偵測到 Steam 正在執行，請先完全結束 Steam 用戶端後再還原（或開啟「強制寫入」）。",
                                                            "Steam is running — close Steam completely before rolling back (or enable Force Write).",
                                                        )),
                                                        cx,
                                                    );
                                                    return;
                                                }
                                                let id_c = bid_btn.clone();
                                                this.open_confirm_dialog(
                                                    lang.t("确认回滚备份", "確認還原備份", "Confirm Rollback"),
                                                    format!(
                                                        "{} {} {}",
                                                        lang.t("确定回滚到备份", "確定還原到備份", "Rollback to backup"),
                                                        id_c,
                                                        lang.t("吗？回滚前会先自动备份当前状态。", "嗎？還原前會先自動備份目前狀態。", "? Current state will be backed up first.")
                                                    ),
                                                    lang.t("确认回滚", "確認還原", "Rollback"),
                                                    move |app, window, cx| {
                                                        match app
                                                            .service
                                                            .rollback_backup(&id_c, app.force_write)
                                                        {
                                                            Ok(_) => {
                                                                window.push_notification(
                                                                    Notification::success(format!(
                                                                        "已成功回滚至 {}！重启 Steam 生效。",
                                                                        id_c
                                                                    )),
                                                                    cx,
                                                                );
                                                                app.refresh_diff();
                                                                app.refresh_backups();
                                                                cx.notify();
                                                            }
                                                            Err(e) => window.push_notification(
                                                                Notification::error(e.to_string()),
                                                                cx,
                                                            ),
                                                        }
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(("bk-del", i))
                                            .danger()
                                            .small()
                                            .icon(IconName::Delete)
                                            .tooltip(lang.t("删除此备份", "刪除此備份", "Delete backup"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let id_d = bid_del.clone();
                                                this.open_confirm_dialog(
                                                    lang.t("确认删除备份", "確認刪除備份", "Delete Backup"),
                                                    format!(
                                                        "{} {} {}",
                                                        lang.t("确定永久删除备份", "確定永久刪除備份", "Permanently delete backup"),
                                                        id_d,
                                                        lang.t("吗？删除后无法恢复。", "嗎？刪除後無法恢復。", "? This cannot be undone.")
                                                    ),
                                                    lang.t("确认删除", "確認刪除", "Delete"),
                                                    move |app, window, cx| {
                                                        match app.service.delete_backup(&id_d) {
                                                            Ok(_) => {
                                                                window.push_notification(
                                                                    Notification::success(format!(
                                                                        "{} {}",
                                                                        lang.t("已删除备份", "已刪除備份", "Deleted backup"),
                                                                        id_d
                                                                    )),
                                                                    cx,
                                                                );
                                                                app.refresh_backups();
                                                                cx.notify();
                                                            }
                                                            Err(e) => window.push_notification(
                                                                Notification::error(e.to_string()),
                                                                cx,
                                                            ),
                                                        }
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                    }))
                    .into_any_element()
            });

        let has_steam = !self.active_steam_path.is_empty();
        v_flex()
            .size_full()
            .gap(px(12.0))
            .when(!has_steam, |el| {
                el.child(warning_banner(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(lang.t(
                            "未检测到本地 Steam 安装目录，无法写入 Steam 客户端，请先前往「设置」指定路径。",
                            "未偵測到本機 Steam 安裝目錄，無法寫入 Steam 用戶端，請先前往「設定」指定路徑。",
                            "Steam installation not detected — configure your Steam path in Settings before writing.",
                        ))
                        .child(
                            Button::new("apply-goto-settings")
                                .primary()
                                .xsmall()
                                .icon(IconName::Settings)
                                .label(lang.t("前往设置", "前往設定", "Open Settings"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_tab(ActiveTab::Settings, cx);
                                })),
                        ),
                ))
            })
            .when(has_steam && !has_games, |el| {
                el.child(warning_banner(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child("当前尚未扫描游戏库，请先前往「扫描库」读取游戏后再写入 Steam。")
                        .child(
                            Button::new("apply-goto-scan")
                                .primary()
                                .xsmall()
                                .icon(IconName::ArrowLeft)
                                .label("前往扫描库")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.switch_tab(ActiveTab::Scan, cx);
                                })),
                        ),
                ))
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .gap(px(16.0))
                    .child(left_card)
                    .child(right_card),
            )
    }
}
