//! Built-in Model Context Protocol (MCP) server for SteamFolio.
//! Supports both:
//! - Standard `stdio` JSON-RPC 2.0 transport (`steamfolio --mcp`) for Cursor,
//!   Antigravity, Windsurf, Cline, etc.
//! - Streamable HTTP transport (`POST /mcp`) when the GUI app is running for live in-memory sync.

use crate::models::{CustomRule, SeriesAliasRule};
use crate::service::SteamCateService;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const SERVER_NAME: &str = "steamfolio";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "get_library_summary",
            "description": "获取当前 Steam 账号的库概况、统计数据（可见游戏、隐藏、家庭共享、已下架、本次新增、待分类等）、当前分类配置、已保存的手动微调记录摘要与全部已生成分类目录。",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "scan_library",
            "description": "扫描本地（及可选在线）Steam 游戏库并重新分类。默认 offline_only=true（毫秒级使用本地 VDF 与已缓存元数据）；传入 false 可联网补全商店与 Wikidata/PCGamingWiki 元数据。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "offline_only": {
                        "type": "boolean",
                        "description": "是否仅本地离线扫描（默认 true）",
                        "default": true
                    }
                }
            }
        },
        {
            "name": "query_games",
            "description": "分页查询游戏列表，支持按状态筛选（如待分类 uncategorized、本次新增 newly_added、家庭共享 family、已下架 delisted、非Steam non_steam、隐藏 hidden、已安装 installed、未玩 unplayed）、按分类名筛选、分层优先级关键词搜索（标题/AppID > 开发商/分类 > 标签）以及按游玩时长/最近游玩/游戏名/AppID 排序。返回精简字段以节省上下文 Token。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "filter": {
                        "type": "string",
                        "enum": ["all", "visible_games", "newly_added", "family", "uncategorized", "delisted", "non_steam", "hidden", "installed", "unplayed"],
                        "description": "筛选类型，默认 all"
                    },
                    "collection": {
                        "type": "string",
                        "description": "可选：只返回属于某分类（支持精确或子串匹配）的游戏"
                    },
                    "search": {
                        "type": "string",
                        "description": "可选：按游戏名、中文名、AppID、开发商、分类或标签关键词搜索（标题/AppID 命中优先）"
                    },
                    "sort_by": {
                        "type": "string",
                        "enum": ["playtime", "last_played", "review", "name", "app_id"],
                        "description": "排序字段：playtime（游玩时长，默认）、last_played（最近游玩）、review（好评率，无评测项始终置底）、name（游戏名）、app_id（AppID）",
                        "default": "playtime"
                    },
                    "sort_asc": {
                        "type": "boolean",
                        "description": "是否升序排列（不传时 playtime/last_played/review 默认降序，name/app_id 默认升序）"
                    },
                    "limit": {
                        "type": "integer",
                        "description": "每页返回数量（默认 50，最大 200）",
                        "default": 50
                    },
                    "offset": {
                        "type": "integer",
                        "description": "分页偏移量（默认 0）",
                        "default": 0
                    }
                }
            }
        },
        {
            "name": "list_collections",
            "description": "列出已生成的 Steam 分类，可按维度（如 series / genre / developer / special）或最大游戏数（如 max_count=3 找出碎片分类）筛选，方便 Agent 发现并合并碎片分类。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dimension": {
                        "type": "string",
                        "description": "可选维度过滤：custom / play_status / genre / multiplayer / features / reception / length / era / series / developer / special"
                    },
                    "max_count": {
                        "type": "integer",
                        "description": "可选：仅返回游戏数 <= max_count 的分类（适合排查碎片分类）"
                    },
                    "search": {
                        "type": "string",
                        "description": "可选：按分类名关键词过滤"
                    }
                }
            }
        },
        {
            "name": "batch_enrich_games",
            "description": "将 Agent 对游戏（尤其是已下架、非 Steam、缺少标签的待分类游戏）的分类标注批量写入 SteamFolio 本地缓存并立即重新分类。",
            "inputSchema": {
                "type": "object",
                "required": ["items"],
                "properties": {
                    "items": {
                        "type": "array",
                        "description": "批量游戏标注列表",
                        "items": {
                            "type": "object",
                            "required": ["app_id"],
                            "properties": {
                                "app_id": { "type": "integer", "description": "Steam AppID" },
                                "tags": {
                                    "type": "array",
                                    "items": { "type": "string" },
                                    "description": "英文标准 Steam 玩法标签，如 Roguelike, Souls-like, Metroidvania, JRPG, Visual Novel, FPS, Survival Horror, City Builder, Deckbuilding, Puzzle, Platformer, Co-op"
                                },
                                "series": { "type": "string", "description": "所属系列名称（若无则留空）" },
                                "is_nsfw": { "type": "boolean", "description": "是否为明确成人/R18内容" },
                                "is_utility": { "type": "boolean", "description": "是否为工具/软件/原声带等非游戏" },
                                "notes": { "type": "string", "description": "简短归类理由" }
                            }
                        }
                    }
                }
            }
        },
        {
            "name": "manage_collections",
            "description": "对分类执行合并/撤销合并、重命名/撤销重命名、屏蔽/取消屏蔽、添加关键词系列归并、添加自定义规则、针对单游戏添加/移动/排除一个或多个现有或自定义分类，以及重置手动微调记录，修改后立即持久保存并重算。",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["merge", "unmerge", "rename", "unrename", "ignore", "unignore", "add_series_alias", "add_custom_rule", "override_game", "reset_manual_edits"],
                        "description": "操作类型"
                    },
                    "sources": { "type": "array", "items": { "type": "string" }, "description": "merge 时要合并的源分类名列表" },
                    "target": { "type": "string", "description": "merge 后的目标分类名" },
                    "from": { "type": "string", "description": "rename / unrename / unmerge 的原分类名" },
                    "to": { "type": "string", "description": "rename 新分类名" },
                    "name": { "type": "string", "description": "ignore/unignore/unmerge/unrename 分类名，或 add_custom_rule 规则名称" },
                    "series_name": { "type": "string", "description": "add_series_alias 的目标系列名" },
                    "keywords": { "type": "array", "items": { "type": "string" }, "description": "add_series_alias 匹配的标题关键词列表" },
                    "tags_any": { "type": "array", "items": { "type": "string" }, "description": "add_custom_rule 匹配的标签列表" },
                    "developers_any": { "type": "array", "items": { "type": "string" }, "description": "add_custom_rule 匹配的开发商列表" },
                    "name_regex": { "type": "string", "description": "add_custom_rule 匹配的游戏名正则" },
                    "app_ids": { "type": "array", "items": { "type": "integer" }, "description": "add_custom_rule 指定的 AppID 列表" },
                    "app_id": { "type": "integer", "description": "override_game 目标游戏 AppID" },
                    "override_action": { "type": "string", "enum": ["add", "exclude", "move", "reset"], "description": "override_game 子操作：add（加入现有或自定义分类）、move（从 source_collection 移出或替换原分类并加入目标分类）、exclude（排除）、reset（重置该游戏微调）" },
                    "category": { "type": "string", "description": "override_game 单个目标分类名（匹配现有分类名时直接并入原分类，不生成重复自定义前缀）" },
                    "categories": { "type": "array", "items": { "type": "string" }, "description": "override_game 多个目标分类名列表（可与 category 配合用于批量 add / move / exclude）" },
                    "source_collection": { "type": "string", "description": "可选：override_action=move 时指定要移出的来源分类名；省略则移出当前已分配的其他全部分类" },
                    "scope": { "type": "string", "enum": ["all", "collections", "games"], "description": "reset_manual_edits 重置范围：all（全部，默认）、collections（仅合并/改名/屏蔽）、games（仅单游戏添加/排除）" }
                }
            }
        },
        {
            "name": "update_categorization_config",
            "description": "调整 SteamFolio 的命名风格、维度开关/排序、防碎片阈值与隔离设置，修改后立即重算分类。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "naming_style": {
                        "type": "string",
                        "enum": ["pinned_hybrid", "numbered", "emoji_sorted", "bottom_quiet", "bracket"],
                        "description": "Steam 侧边栏命名排序风格"
                    },
                    "sub_item_logical_order": { "type": "boolean", "description": "组内是否按逻辑进度编号" },
                    "dimension_order": { "type": "array", "items": { "type": "string" }, "description": "维度排序数组" },
                    "dimensions": { "type": "object", "description": "维度开关映射，如 {\"developer\": false, \"era\": false}" },
                    "max_genres_per_game": { "type": "integer" },
                    "min_series_size": { "type": "integer" },
                    "min_developer_games": { "type": "integer" },
                    "developer_aggregation_mode": {
                        "type": "string",
                        "enum": ["curated", "developers_only", "all"],
                        "description": "厂商聚合模式：curated（仅知名厂牌，默认）/ developers_only（仅开发商）/ all（开发商+发行商全量）"
                    },
                    "separate_subsidiary_studios": { "type": "boolean", "description": "是否将旗下子工作室（如 Firaxis、id Software、DICE）从母公司单独列出，默认 false 归并到母公司" },
                    "min_collection_size": { "type": "integer" },
                    "exclude_nsfw_from_general": { "type": "boolean" },
                    "exclude_tools_from_genres": { "type": "boolean" },
                    "exclude_hidden_games": { "type": "boolean" },
                    "exclude_unowned_history": { "type": "boolean" }
                }
            }
        },
        {
            "name": "audit_collection_quality",
            "description": "对当前分类方案进行量化体检：计算平均每游戏题材数、臃肿游戏数（>=4 个题材）、同维度分类两两 Jaccard 重叠度矩阵（找出高度重叠可合并的分类对）、碎片分类列表及超大分类占比。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dimension": {
                        "type": "string",
                        "description": "可选：重叠度检测维度，默认 genre；传 all 可检查全部同维度分类对",
                        "default": "genre"
                    },
                    "overlap_threshold": {
                        "type": "number",
                        "description": "Jaccard 重叠度阈值（0.0~1.0，默认 0.25，即交集/并集 >= 25%）",
                        "default": 0.25
                    },
                    "fragment_max_count": {
                        "type": "integer",
                        "description": "碎片分类最大游戏数阈值（默认 3）",
                        "default": 3
                    }
                }
            }
        },
        {
            "name": "preview_steam_diff",
            "description": "干跑预览将要写入 Steam 客户端的分类变更（新增/更新/删除/保留手动分类）、返回确定性 plan_hash，以及检测 Steam 客户端当前是否在运行。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "replace_manual": {
                        "type": "boolean",
                        "description": "是否清空用户原有手动分类（默认 false，强烈建议保持 false）",
                        "default": false
                    }
                }
            }
        },
        {
            "name": "apply_to_steam",
            "description": "自动备份当前 Steam 云收藏文件并将最新分类安全写入 Steam 客户端。若检测到 Steam 正在运行且 force=false 会拒绝写入；传入 preview_steam_diff 返回的 plan_hash 可防止计划过期误写。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "replace_manual": { "type": "boolean", "default": false },
                    "force": { "type": "boolean", "default": false },
                    "sync_to_cloud": {
                        "type": "boolean",
                        "default": false,
                        "description": "可选：是否写入 cloud-storage-namespace-1.modified.json 以同步至 Steam 云端与其他设备（默认 false，仅本机生效）"
                    },
                    "plan_hash": {
                        "type": "string",
                        "description": "可选：来自 preview_steam_diff 的 plan_hash，用于防漂移校验"
                    }
                }
            }
        },
        {
            "name": "manage_sort_names",
            "description": "管理 Steam 原生自定义排序名（cloud-storage-namespace-3.json，云同步且天然兼容 steam-sort-as-display 插件）：支持一键按英文原名/简体中文/繁體中文生成排序名并清洗 ™®© 符号、设置单游戏或系列白名单、为特定游戏/三部曲设置自定义排序名覆写、Dry-Run 预览、自动备份原子写入以及一键清除 SteamFolio 写入的排序名。",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["preview", "configure", "whitelist", "unwhitelist", "set_override", "remove_override", "apply", "clear_managed"],
                        "description": "操作类型：preview（预览变更）、configure（修改模式/清洗/保护配置）、whitelist/unwhitelist（添加或移除单游戏/系列白名单）、set_override/remove_override（设置或移除单游戏自定义排序名）、apply（写入 Steam）、clear_managed（清除 SteamFolio 写入的排序名）"
                    },
                    "enabled": {
                        "type": "boolean",
                        "description": "configure：是否启用自动批量统一排序名（默认 false；关闭时仍支持单游戏自定义覆写）"
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["english", "schinese", "tchinese"],
                        "description": "configure：目标排序名语言模式"
                    },
                    "clean_symbols": { "type": "boolean", "description": "configure：是否清洗 ™ ® © (TM) (R) 等干扰符号" },
                    "strip_leading_articles": { "type": "boolean", "description": "configure：是否移除英文前置冠词 The/A/An" },
                    "only_when_different": { "type": "boolean", "description": "configure：是否仅对有中英文差异或含干扰符号的游戏写入" },
                    "games_only": { "type": "boolean", "description": "configure：是否仅包含可见游戏" },
                    "preserve_manual_sort_names": { "type": "boolean", "description": "configure：是否保护用户在 Steam 中已手动设置的排序名" },
                    "app_ids": { "type": "array", "items": { "type": "integer" }, "description": "whitelist/unwhitelist：AppID 列表" },
                    "series": { "type": "array", "items": { "type": "string" }, "description": "whitelist/unwhitelist：系列关键词列表（如 [\"Tomb Raider\", \"古墓丽影\"]）" },
                    "app_id": { "type": "integer", "description": "set_override/remove_override：单个游戏 AppID" },
                    "sort_name": { "type": "string", "description": "set_override：自定义排序名" },
                    "overrides": { "type": "object", "description": "set_override：批量自定义排序名映射，如 {\"203160\": \"Tomb Raider 01\", \"391220\": \"Tomb Raider 02\"}" },
                    "force": { "type": "boolean", "default": false, "description": "apply/clear_managed：是否忽略 Steam 运行检测强制写入" },
                    "sync_to_cloud": { "type": "boolean", "default": false, "description": "apply/clear_managed：是否写入 cloud-storage-namespace-3.modified.json 以同步至 Steam 云端与其他设备（默认 false）" },
                    "limit": { "type": "integer", "default": 50, "description": "preview：最多返回的明细条数（默认 50，最大 200）" }
                }
            }
        }
    ])
}

/// Handle a single MCP JSON-RPC 2.0 request or notification.
/// Returns `None` for notifications (no response required).
pub async fn handle_mcp_jsonrpc(service: &Arc<SteamCateService>, req: Value) -> Option<Value> {
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = req.get("id").cloned();

    // JSON-RPC notifications have no `id`
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap();

    match method {
        "initialize" => {
            let client_ver = req
                .pointer("/params/protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": client_ver,
                    "capabilities": {
                        "tools": { "listChanged": false }
                    },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": SERVER_VERSION
                    },
                    "instructions": "SteamFolio MCP 服务：可查询用户完整 Steam 游戏库（含待分类、已下架、非 Steam 与碎片系列），通过 batch_enrich_games 为游戏补充标签/系列，通过 manage_collections 合并/重命名/屏蔽分类或添加规则，并通过 preview_steam_diff 与 apply_to_steam 安全写入 Steam。"
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": mcp_tool_definitions()
            }
        })),
        "tools/call" => {
            let tool_name = req
                .pointer("/params/name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = req
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            match execute_tool(service, tool_name, &args).await {
                Ok(data) => {
                    let is_sort_mutating = tool_name == "manage_sort_names"
                        && args.get("action").and_then(|v| v.as_str()) != Some("preview");
                    if is_mutating_tool(tool_name) || is_sort_mutating {
                        service.notify_mcp_change(tool_name);
                    }
                    let pretty = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".into());
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": pretty }],
                            "isError": false
                        }
                    }))
                }
                Err(err) => Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": format!("工具执行失败: {}", err) }],
                        "isError": true
                    }
                })),
            }
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {}", method)
            }
        })),
    }
}

fn is_mutating_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "scan_library"
            | "batch_enrich_games"
            | "manage_collections"
            | "update_categorization_config"
            | "apply_to_steam"
    )
}

async fn execute_tool(
    service: &Arc<SteamCateService>,
    tool_name: &str,
    args: &Value,
) -> Result<Value> {
    match tool_name {
        "get_library_summary" => {
            let env = service.get_environment();
            let cfg = service.get_config();
            let st = service.state.read().unwrap();
            let uncategorized_count = st
                .games
                .values()
                .filter(|g| g.assigned_categories.iter().any(|c| c.contains("待分类")))
                .count();
            let visible_games = st
                .games
                .values()
                .filter(|g| g.app_type == "game" && !g.is_hidden && !g.is_non_steam)
                .count();
            let cols: Vec<Value> = st
                .plans
                .iter()
                .map(|p| {
                    json!({
                        "name": p.name,
                        "dimension": p.dimension,
                        "count": p.app_ids.len(),
                    })
                })
                .collect();
            let col_edits_count = cfg.category_merges.len()
                + cfg.category_renames.len()
                + cfg.ignored_collections.len();
            let game_edits_count: usize = cfg.manual_add.values().map(|v| v.len()).sum::<usize>()
                + cfg.manual_exclude.values().map(|v| v.len()).sum::<usize>();
            Ok(json!({
                "steam_running": env["steam_running"],
                "active_steam_path": env["active_steam_path"],
                "stats": {
                    "total_items": st.games.len(),
                    "visible_games": visible_games,
                    "hidden": st.games.values().filter(|g| g.is_hidden).count(),
                    "installed": st.games.values().filter(|g| g.is_installed).count(),
                    "family_shared": st.games.values().filter(|g| g.is_family_shared).count(),
                    "delisted": st.games.values().filter(|g| g.is_delisted).count(),
                    "non_steam": st.games.values().filter(|g| g.is_non_steam).count(),
                    "newly_added": st.newly_added_app_ids.len(),
                    "uncategorized": uncategorized_count,
                    "collections_count": st.plans.len(),
                },
                "config_summary": {
                    "naming_style": cfg.naming_style,
                    "sub_item_logical_order": cfg.sub_item_logical_order,
                    "max_genres_per_game": cfg.max_genres_per_game,
                    "min_series_size": cfg.min_series_size,
                    "min_developer_games": cfg.min_developer_games,
                    "min_collection_size": cfg.min_collection_size,
                    "exclude_unowned_history": cfg.exclude_unowned_history,
                    "dimensions": cfg.dimensions,
                },
                "manual_edits": {
                    "total_count": col_edits_count + game_edits_count,
                    "collection_edits_count": col_edits_count,
                    "game_edits_count": game_edits_count,
                    "category_merges": cfg.category_merges,
                    "category_renames": cfg.category_renames,
                    "ignored_collections": cfg.ignored_collections,
                    "manual_add": cfg.manual_add,
                    "manual_exclude": cfg.manual_exclude,
                },
                "collections": cols,
            }))
        }

        "scan_library" => {
            let offline_only = args
                .get("offline_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            service.scan_and_enrich(offline_only, None, None).await
        }

        "query_games" => {
            let filter = args.get("filter").and_then(|v| v.as_str()).unwrap_or("all");
            let col_filter = crate::zh_conv::fold_search_text(
                args.get("collection")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim(),
            );
            let search = crate::zh_conv::fold_search_text(
                args.get("search")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim(),
            );
            let sort_by = args
                .get("sort_by")
                .and_then(|v| v.as_str())
                .unwrap_or("playtime");
            let sort_asc = args.get("sort_asc").and_then(|v| v.as_bool()).unwrap_or(
                matches!(sort_by, "name" | "app_id"),
            );
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50)
                .clamp(1, 200) as usize;
            let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;

            let st = service.state.read().unwrap();
            let mut filtered_games: Vec<(u8, &crate::models::GameRecord)> = Vec::new();

            for g in st.games.values() {
                let pass_filter = match filter {
                    "visible_games" => g.app_type == "game" && !g.is_hidden && !g.is_non_steam,
                    "newly_added" => st.newly_added_app_ids.contains(&g.app_id),
                    "family" => g.is_family_shared,
                    "uncategorized" => g.assigned_categories.iter().any(|c| c.contains("待分类")),
                    "delisted" => g.is_delisted,
                    "non_steam" => g.is_non_steam,
                    "hidden" => g.is_hidden,
                    "installed" => g.is_installed,
                    "unplayed" => g.playtime_minutes == 0 && g.app_type == "game" && !g.is_non_steam,
                    _ => true,
                };
                if !pass_filter {
                    continue;
                }
                if !col_filter.is_empty()
                    && !g
                        .assigned_categories
                        .iter()
                        .any(|c| crate::zh_conv::fold_search_text(c).contains(&col_filter))
                {
                    continue;
                }
                let tier = if search.is_empty() {
                    0u8
                } else if crate::zh_conv::fold_search_text(&g.display_name()).contains(&search)
                    || crate::zh_conv::fold_search_text(&g.name).contains(&search)
                    || crate::zh_conv::fold_search_text(&g.localized_name).contains(&search)
                    || g.app_id.to_string().contains(&search)
                {
                    0u8
                } else if g
                    .developers
                    .iter()
                    .any(|d| crate::zh_conv::fold_search_text(d).contains(&search))
                    || g.publishers
                        .iter()
                        .any(|p| crate::zh_conv::fold_search_text(p).contains(&search))
                    || g.assigned_categories
                        .iter()
                        .any(|c| crate::zh_conv::fold_search_text(c).contains(&search))
                {
                    1u8
                } else if g
                    .tags
                    .keys()
                    .any(|t| crate::zh_conv::fold_search_text(t).contains(&search))
                {
                    2u8
                } else {
                    continue;
                };
                filtered_games.push((tier, g));
            }

            filtered_games.sort_by(|(ta, a), (tb, b)| {
                let ordered = if sort_by == "review" {
                    match (a.review_positive_pct, b.review_positive_pct) {
                        (Some(pa), Some(pb)) => {
                            let ord = pa.total_cmp(&pb);
                            let dir = if sort_asc { ord } else { ord.reverse() };
                            dir.then_with(|| b.review_total.cmp(&a.review_total))
                        }
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    }
                } else {
                    let primary = match sort_by {
                        "last_played" => a
                            .last_played
                            .cmp(&b.last_played)
                            .then_with(|| a.playtime_minutes.cmp(&b.playtime_minutes)),
                        "name" => a
                            .display_name()
                            .to_lowercase()
                            .cmp(&b.display_name().to_lowercase()),
                        "app_id" => a.app_id.cmp(&b.app_id),
                        _ => a.playtime_minutes.cmp(&b.playtime_minutes),
                    };
                    if sort_asc { primary } else { primary.reverse() }
                };
                ta.cmp(tb)
                    .then(ordered)
                    .then_with(|| a.app_id.cmp(&b.app_id))
            });

            let total_matched = filtered_games.len();
            let mut matched: Vec<Value> = Vec::new();
            for (_, g) in filtered_games.into_iter().skip(offset).take(limit) {
                let mut top_tags: Vec<(&String, &i64)> = g.tags.iter().collect();
                top_tags.sort_by(|a, b| b.1.cmp(a.1));
                let tags_short: Vec<&str> =
                    top_tags.into_iter().take(8).map(|(k, _)| k.as_str()).collect();
                let last_played_date = if g.last_played > 0 {
                    chrono::DateTime::from_timestamp(g.last_played, 0)
                        .map(|dt| dt.format("%Y-%m-%d").to_string())
                } else {
                    None
                };
                matched.push(json!({
                    "app_id": g.app_id,
                    "name": g.name,
                    "localized_name": g.localized_name,
                    "steam_sort_as": g.steam_sort_as,
                    "app_type": g.app_type,
                    "playtime_hours": (g.playtime_minutes as f64 / 60.0 * 10.0).round() / 10.0,
                    "last_played": g.last_played,
                    "last_played_date": last_played_date,
                    "release_year": g.release_year,
                    "developers": g.developers,
                    "top_tags": tags_short,
                    "wiki_series": g.wiki_series,
                    "assigned_categories": g.assigned_categories,
                    "is_owned": g.is_owned,
                    "is_family_shared": g.is_family_shared,
                    "is_delisted": g.is_delisted,
                    "is_hidden": g.is_hidden,
                    "sources": g.sources,
                }));
            }

            Ok(json!({
                "total_matched": total_matched,
                "offset": offset,
                "limit": limit,
                "returned": matched.len(),
                "sort_by": sort_by,
                "sort_asc": sort_asc,
                "games": matched,
            }))
        }

        "list_collections" => {
            let dim = args
                .get("dimension")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let max_count = args.get("max_count").and_then(|v| v.as_u64()).map(|n| n as usize);
            let search = crate::zh_conv::fold_search_text(
                args.get("search")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim(),
            );

            let st = service.state.read().unwrap();
            let list: Vec<Value> = st
                .plans
                .iter()
                .filter(|p| dim.is_empty() || p.dimension == dim)
                .filter(|p| max_count.map(|m| p.app_ids.len() <= m).unwrap_or(true))
                .filter(|p| search.is_empty() || crate::zh_conv::fold_search_text(&p.name).contains(&search))
                .map(|p| {
                    let sample_names: Vec<String> = p
                        .app_ids
                        .iter()
                        .take(5)
                        .filter_map(|aid| st.games.get(aid).map(|g| g.display_name()))
                        .collect();
                    json!({
                        "name": p.name,
                        "dimension": p.dimension,
                        "count": p.app_ids.len(),
                        "sample_games": sample_names,
                    })
                })
                .collect();

            Ok(json!({
                "total": list.len(),
                "collections": list,
            }))
        }

        "batch_enrich_games" => {
            let items = args
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if items.is_empty() {
                anyhow::bail!("items 不能为空");
            }
            service.batch_apply_agent_enrichment(&items)
        }

        "manage_collections" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let cfg = service.get_config();
            match action {
                "merge" => {
                    let sources: Vec<String> = args
                        .get("sources")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                                .filter(|s| !s.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    let target = args
                        .get("target")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if sources.len() < 2 || target.is_empty() {
                        anyhow::bail!("merge 需要至少 2 个 sources 和非空 target");
                    }
                    let mut merges = cfg.category_merges;
                    for s in &sources {
                        if s != target {
                            merges.insert(s.clone(), target.to_string());
                        }
                    }
                    service.update_config_patch(&json!({ "category_merges": merges }))?;
                    Ok(json!({ "ok": true, "merged": sources, "target": target }))
                }
                "rename" => {
                    let from = args.get("from").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let to = args.get("to").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if from.is_empty() || to.is_empty() {
                        anyhow::bail!("rename 需要非空 from 和 to");
                    }
                    let mut renames = cfg.category_renames;
                    renames.insert(from.to_string(), to.to_string());
                    service.update_config_patch(&json!({ "category_renames": renames }))?;
                    Ok(json!({ "ok": true, "from": from, "to": to }))
                }
                "ignore" => {
                    let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if name.is_empty() {
                        anyhow::bail!("ignore 需要非空 name");
                    }
                    let mut ignored = cfg.ignored_collections;
                    if !ignored.iter().any(|x| x == name) {
                        ignored.push(name.to_string());
                    }
                    service.update_config_patch(&json!({ "ignored_collections": ignored }))?;
                    Ok(json!({ "ok": true, "ignored": name }))
                }
                "unignore" => {
                    let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
                    let mut ignored = cfg.ignored_collections;
                    ignored.retain(|x| x != name);
                    service.update_config_patch(&json!({ "ignored_collections": ignored }))?;
                    Ok(json!({ "ok": true, "unignored": name }))
                }
                "add_series_alias" => {
                    let series_name = args
                        .get("series_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let keywords: Vec<String> = args
                        .get("keywords")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                                .filter(|s| !s.is_empty())
                                .collect()
                        })
                        .unwrap_or_default();
                    if series_name.is_empty() || keywords.is_empty() {
                        anyhow::bail!("add_series_alias 需要非空 series_name 和 keywords");
                    }
                    let mut aliases = cfg.series_aliases;
                    aliases.push(SeriesAliasRule {
                        id: format!("mcp_sa_{}", chrono::Utc::now().timestamp_millis()),
                        series_name: series_name.to_string(),
                        keywords: keywords.clone(),
                    });
                    service.update_config_patch(&json!({ "series_aliases": aliases }))?;
                    Ok(json!({ "ok": true, "series_name": series_name, "keywords": keywords }))
                }
                "add_custom_rule" => {
                    let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if name.is_empty() {
                        anyhow::bail!("add_custom_rule 需要非空 name");
                    }
                    let str_vec = |k: &str| -> Vec<String> {
                        args.get(k)
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                                    .filter(|s| !s.is_empty())
                                    .collect()
                            })
                            .unwrap_or_default()
                    };
                    let app_ids: Vec<u64> = args
                        .get("app_ids")
                        .and_then(|v| v.as_array())
                        .map(|arr| arr.iter().filter_map(|x| x.as_u64()).collect())
                        .unwrap_or_default();
                    let mut rules = cfg.custom_rules;
                    rules.push(CustomRule {
                        id: format!("mcp_r_{}", chrono::Utc::now().timestamp_millis()),
                        name: name.to_string(),
                        enabled: true,
                        dimension: "custom".to_string(),
                        app_ids,
                        name_regex: args
                            .get("name_regex")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string(),
                        tags_any: str_vec("tags_any"),
                        developers_any: str_vec("developers_any"),
                        ..Default::default()
                    });
                    service.update_config_patch(&json!({ "custom_rules": rules }))?;
                    Ok(json!({ "ok": true, "rule_name": name }))
                }
                "unmerge" => {
                    let src = args
                        .get("from")
                        .or_else(|| args.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if src.is_empty() {
                        anyhow::bail!("unmerge 需要非空 from 或 name");
                    }
                    let mut merges = cfg.category_merges;
                    let removed = merges.remove(src).is_some();
                    service.update_config_patch(&json!({ "category_merges": merges }))?;
                    Ok(json!({ "ok": true, "unmerged": src, "removed": removed }))
                }
                "unrename" => {
                    let orig = args
                        .get("from")
                        .or_else(|| args.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if orig.is_empty() {
                        anyhow::bail!("unrename 需要非空 from 或 name");
                    }
                    let mut renames = cfg.category_renames;
                    let removed = renames.remove(orig).is_some();
                    service.update_config_patch(&json!({ "category_renames": renames }))?;
                    Ok(json!({ "ok": true, "unrenamed": orig, "removed": removed }))
                }
                "override_game" => {
                    let Some(aid) = args.get("app_id").and_then(|v| v.as_u64()) else {
                        anyhow::bail!("override_game 需要 app_id");
                    };
                    let sub = args
                        .get("override_action")
                        .and_then(|v| v.as_str())
                        .unwrap_or("add");
                    let mut targets: Vec<String> = Vec::new();
                    if let Some(cat) = args.get("category").and_then(|v| v.as_str()) {
                        let t = cat.trim();
                        if !t.is_empty() {
                            targets.push(t.to_string());
                        }
                    }
                    if let Some(arr) = args.get("categories").and_then(|v| v.as_array()) {
                        for v in arr {
                            if let Some(s) = v.as_str() {
                                let t = s.trim();
                                if !t.is_empty() && !targets.iter().any(|x| x == t) {
                                    targets.push(t.to_string());
                                }
                            }
                        }
                    }
                    let source_collection = args
                        .get("source_collection")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty());

                    let key = aid.to_string();
                    let mut manual_add = cfg.manual_add;
                    let mut manual_exclude = cfg.manual_exclude;
                    match sub {
                        "add" => {
                            if targets.is_empty() {
                                anyhow::bail!("override_game add 需要 category 或 categories");
                            }
                            let list = manual_add.entry(key.clone()).or_default();
                            for c in &targets {
                                if !list.iter().any(|x| x == c) {
                                    list.push(c.clone());
                                }
                                if let Some(ex) = manual_exclude.get_mut(&key) {
                                    ex.retain(|x| x != c);
                                }
                            }
                        }
                        "exclude" => {
                            if targets.is_empty() {
                                anyhow::bail!("override_game exclude 需要 category 或 categories");
                            }
                            let list = manual_exclude.entry(key.clone()).or_default();
                            for c in &targets {
                                if !list.iter().any(|x| x == c) {
                                    list.push(c.clone());
                                }
                                if let Some(ad) = manual_add.get_mut(&key) {
                                    ad.retain(|x| x != c);
                                }
                            }
                        }
                        "move" => {
                            if targets.is_empty() {
                                anyhow::bail!("override_game move 需要 category 或 categories");
                            }
                            let target_set: HashSet<&str> =
                                targets.iter().map(|s| s.as_str()).collect();
                            if let Some(src) = source_collection {
                                if !target_set.contains(src) {
                                    let ex_list = manual_exclude.entry(key.clone()).or_default();
                                    if !ex_list.iter().any(|x| x == src) {
                                        ex_list.push(src.to_string());
                                    }
                                    if let Some(ad) = manual_add.get_mut(&key) {
                                        ad.retain(|x| x != src);
                                    }
                                }
                            } else {
                                let current_assigned: Vec<String> = service
                                    .state
                                    .read()
                                    .unwrap()
                                    .games
                                    .get(&aid)
                                    .map(|g| g.assigned_categories.clone())
                                    .unwrap_or_default();
                                let ex_list = manual_exclude.entry(key.clone()).or_default();
                                for old_cat in current_assigned {
                                    if !target_set.contains(old_cat.as_str())
                                        && !ex_list.contains(&old_cat)
                                    {
                                        ex_list.push(old_cat);
                                    }
                                }
                                if let Some(ad) = manual_add.get_mut(&key) {
                                    ad.retain(|x| target_set.contains(x.as_str()));
                                }
                            }
                            let add_list = manual_add.entry(key.clone()).or_default();
                            for c in &targets {
                                if !add_list.iter().any(|x| x == c) {
                                    add_list.push(c.clone());
                                }
                                if let Some(ex) = manual_exclude.get_mut(&key) {
                                    ex.retain(|x| x != c);
                                }
                            }
                        }
                        "reset" => {
                            manual_add.remove(&key);
                            manual_exclude.remove(&key);
                        }
                        other => anyhow::bail!("未知 override_action: {}", other),
                    }
                    service.update_config_patch(&json!({
                        "manual_add": manual_add,
                        "manual_exclude": manual_exclude,
                    }))?;
                    Ok(json!({
                        "ok": true,
                        "app_id": aid,
                        "override_action": sub,
                        "categories": targets,
                        "source_collection": source_collection,
                    }))
                }
                "reset_manual_edits" => {
                    let scope = args
                        .get("scope")
                        .and_then(|v| v.as_str())
                        .unwrap_or("all");
                    let patch = match scope {
                        "collections" => json!({
                            "category_merges": {},
                            "category_renames": {},
                            "ignored_collections": [],
                        }),
                        "games" => json!({
                            "manual_add": {},
                            "manual_exclude": {},
                        }),
                        "all" => json!({
                            "category_merges": {},
                            "category_renames": {},
                            "ignored_collections": [],
                            "manual_add": {},
                            "manual_exclude": {},
                        }),
                        other => anyhow::bail!("未知 scope: {}（支持 all / collections / games）", other),
                    };
                    service.update_config_patch(&patch)?;
                    Ok(json!({ "ok": true, "reset_scope": scope }))
                }
                other => anyhow::bail!("未知 action: {}", other),
            }
        }

        "update_categorization_config" => {
            let allowed: HashSet<&str> = [
                "naming_style",
                "sub_item_logical_order",
                "dimension_order",
                "dimensions",
                "max_genres_per_game",
                "min_series_size",
                "min_developer_games",
                "developer_aggregation_mode",
                "separate_subsidiary_studios",
                "min_collection_size",
                "exclude_nsfw_from_general",
                "exclude_tools_from_genres",
                "exclude_hidden_games",
                "exclude_unowned_history",
            ]
            .into_iter()
            .collect();
            let mut filtered = serde_json::Map::new();
            if let Some(obj) = args.as_object() {
                for (k, v) in obj {
                    if allowed.contains(k.as_str()) {
                        match k.as_str() {
                            "naming_style" => {
                                let s = v.as_str().ok_or_else(|| {
                                    anyhow::anyhow!("naming_style 必须为字符串")
                                })?;
                                if !matches!(
                                    s,
                                    "pinned_hybrid"
                                        | "numbered"
                                        | "emoji_sorted"
                                        | "bottom_quiet"
                                        | "bracket"
                                ) {
                                    anyhow::bail!(
                                        "无效的 naming_style: {}（支持 pinned_hybrid / numbered / emoji_sorted / bottom_quiet / bracket）",
                                        s
                                    );
                                }
                            }
                            "developer_aggregation_mode" => {
                                let s = v.as_str().ok_or_else(|| {
                                    anyhow::anyhow!("developer_aggregation_mode 必须为字符串")
                                })?;
                                if !matches!(s, "curated" | "developers_only" | "all") {
                                    anyhow::bail!(
                                        "无效的 developer_aggregation_mode: {}（支持 curated / developers_only / all）",
                                        s
                                    );
                                }
                            }
                            _ => {}
                        }
                        filtered.insert(k.clone(), v.clone());
                    }
                }
            }
            let updated = service.update_config_patch(&Value::Object(filtered))?;
            let total_collections = service.state.read().unwrap().plans.len();
            Ok(json!({
                "ok": true,
                "naming_style": updated.naming_style,
                "sub_item_logical_order": updated.sub_item_logical_order,
                "total_collections": total_collections,
            }))
        }

        "audit_collection_quality" => {
            let dim = args.get("dimension").and_then(|v| v.as_str());
            let threshold = args
                .get("overlap_threshold")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.25)
                .clamp(0.05, 1.0);
            let frag_max = args
                .get("fragment_max_count")
                .and_then(|v| v.as_u64())
                .unwrap_or(3)
                .clamp(1, 20) as usize;
            let report = service.audit_collection_quality(dim, threshold, frag_max);
            Ok(serde_json::to_value(report)?)
        }

        "preview_steam_diff" => {
            let replace_manual = args
                .get("replace_manual")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            service.preview_diff(replace_manual)
        }

        "apply_to_steam" => {
            let replace_manual = args
                .get("replace_manual")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            let sync_to_cloud = args
                .get("sync_to_cloud")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let plan_hash = args
                .get("plan_hash")
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            service.apply_to_steam_checked_with_sync(replace_manual, force, sync_to_cloud, plan_hash)
        }

        "manage_sort_names" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let cfg = service.get_config();
            match action {
                "preview" => {
                    let mut diff = service.preview_sort_names(false)?;
                    let limit = args
                        .get("limit")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(50)
                        .clamp(1, 200) as usize;
                    let counts = diff
                        .get_mut("items")
                        .and_then(|v| v.as_array_mut())
                        .map(|items| {
                            let total = items.len();
                            items.truncate(limit);
                            (total, items.len())
                        });
                    if let Some((total, returned)) = counts {
                        if let Some(obj) = diff.as_object_mut() {
                            obj.insert("total_items".to_string(), json!(total));
                            obj.insert("returned_items".to_string(), json!(returned));
                        }
                    }
                    Ok(diff)
                }
                "configure" => {
                    let mut patch_map = serde_json::Map::new();
                    for k in [
                        "enabled",
                        "mode",
                        "clean_symbols",
                        "strip_leading_articles",
                        "only_when_different",
                        "games_only",
                        "preserve_manual_sort_names",
                    ] {
                        if let Some(v) = args.get(k) {
                            if k == "mode" {
                                let s = v
                                    .as_str()
                                    .ok_or_else(|| anyhow::anyhow!("mode 必须为字符串"))?;
                                if !matches!(s, "english" | "schinese" | "tchinese") {
                                    anyhow::bail!(
                                        "无效的排序名语言 mode: {}（支持 english / schinese / tchinese）",
                                        s
                                    );
                                }
                            }
                            patch_map.insert(k.to_string(), v.clone());
                        }
                    }
                    let updated =
                        service.update_config_patch(&json!({ "sort_names": patch_map }))?;
                    Ok(json!({ "ok": true, "sort_names": updated.sort_names }))
                }
                "whitelist" | "unwhitelist" => {
                    let is_add = action == "whitelist";
                    let mut wl_ids = cfg.sort_names.whitelist_app_ids;
                    let mut wl_series = cfg.sort_names.whitelist_series;

                    if let Some(aid) = args.get("app_id").and_then(|v| v.as_u64()) {
                        if is_add {
                            if !wl_ids.contains(&aid) {
                                wl_ids.push(aid);
                            }
                        } else {
                            wl_ids.retain(|&x| x != aid);
                        }
                    }
                    if let Some(arr) = args.get("app_ids").and_then(|v| v.as_array()) {
                        for aid in arr.iter().filter_map(|v| v.as_u64()) {
                            if is_add {
                                if !wl_ids.contains(&aid) {
                                    wl_ids.push(aid);
                                }
                            } else {
                                wl_ids.retain(|&x| x != aid);
                            }
                        }
                    }
                    if let Some(arr) = args.get("series").and_then(|v| v.as_array()) {
                        for s in arr.iter().filter_map(|v| v.as_str()).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                            if is_add {
                                if !wl_series.iter().any(|x| x.eq_ignore_ascii_case(s)) {
                                    wl_series.push(s.to_string());
                                }
                            } else {
                                wl_series.retain(|x| !x.eq_ignore_ascii_case(s));
                            }
                        }
                    }
                    wl_ids.sort_unstable();
                    let updated = service.update_config_patch(&json!({
                        "sort_names": {
                            "whitelist_app_ids": wl_ids,
                            "whitelist_series": wl_series,
                        }
                    }))?;
                    Ok(json!({
                        "ok": true,
                        "whitelist_app_ids": updated.sort_names.whitelist_app_ids,
                        "whitelist_series": updated.sort_names.whitelist_series,
                    }))
                }
                "set_override" => {
                    let mut ov = cfg.sort_names.custom_overrides;
                    if let (Some(aid), Some(sn)) = (
                        args.get("app_id").and_then(|v| v.as_u64()),
                        args.get("sort_name").and_then(|v| v.as_str()),
                    ) {
                        let t = sn.trim();
                        if !t.is_empty() {
                            ov.insert(aid.to_string(), t.to_string());
                        }
                    }
                    if let Some(map) = args.get("overrides").and_then(|v| v.as_object()) {
                        for (k, v) in map {
                            if let Some(s) = v.as_str().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                                ov.insert(k.trim().to_string(), s.to_string());
                            }
                        }
                    }
                    let updated = service.update_config_patch(&json!({
                        "sort_names": { "custom_overrides": ov }
                    }))?;
                    Ok(json!({
                        "ok": true,
                        "custom_overrides": updated.sort_names.custom_overrides,
                    }))
                }
                "remove_override" => {
                    let mut ov = cfg.sort_names.custom_overrides;
                    if let Some(aid) = args.get("app_id").and_then(|v| v.as_u64()) {
                        ov.remove(&aid.to_string());
                    }
                    if let Some(arr) = args.get("app_ids").and_then(|v| v.as_array()) {
                        for aid in arr.iter().filter_map(|v| v.as_u64()) {
                            ov.remove(&aid.to_string());
                        }
                    }
                    let updated = service.update_config_patch(&json!({
                        "sort_names": { "custom_overrides": ov }
                    }))?;
                    Ok(json!({
                        "ok": true,
                        "custom_overrides": updated.sort_names.custom_overrides,
                    }))
                }
                "apply" => {
                    let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                    let sync_to_cloud = args
                        .get("sync_to_cloud")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    service.apply_sort_names_with_sync(force, false, sync_to_cloud)
                }
                "clear_managed" => {
                    let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                    let sync_to_cloud = args
                        .get("sync_to_cloud")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    service.apply_sort_names_with_sync(force, true, sync_to_cloud)
                }
                other => anyhow::bail!("未知 manage_sort_names action: {}", other),
            }
        }

        other => anyhow::bail!("未知工具: {}", other),
    }
}

/// Run MCP server over standard input / standard output (newline-delimited JSON-RPC 2.0).
pub async fn run_stdio_server(service: Arc<SteamCateService>) -> Result<()> {
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin);
    let mut line = String::new();
    let mut mcp_rx = service.subscribe_mcp_changes();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break; // EOF
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_mcp_jsonrpc(&service, req).await,
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": format!("Parse error: {}", e) }
            })),
        };
        if let Some(resp) = response {
            let serialized = serde_json::to_string(&resp)?;
            stdout.write_all(serialized.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
        // Push cross-process sync notification to a running GUI window (if any) without
        // blocking the JSON-RPC response and before EOF can terminate the process.
        while let Ok(tool_name) = mcp_rx.try_recv() {
            let data_dir = service.data_dir.clone();
            let _ = tokio::task::spawn_blocking(move || {
                crate::single_instance::notify_running_gui_mcp_sync(&data_dir, &tool_name);
            })
            .await;
        }
    }
    Ok(())
}
