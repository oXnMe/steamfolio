# 更新日志 (Changelog)

本文档仅记录 SteamFolio 桌面应用与内置 MCP Server 的功能变更与问题修复。

## [v1.0.3] - 2026-12-25

### 新增
- **分类质量体检（GUI + MCP）**：在「预览与整理」顶部新增「分类体检」弹窗，并在内置 MCP Server 中新增第 10 个工具 `audit_collection_quality`，可量化统计平均每游戏题材数、臃肿游戏数、宽泛大类占比、同维度分类 Jaccard 重叠度矩阵及碎片分类，支持对高重叠分类对一键合并、点击碎片分类一键跳转定位。
- **增量入库追踪与「本次新增」筛选**：重新扫描游戏库时自动对比上次快照记录本次新增的 AppID 并持久化；「预览与整理」新增「本次新增」筛选标签（带数量角标），MCP `query_games` 新增 `filter: "newly_added"`，`get_library_summary` 同步返回新增计数。
- **下架 / 缺标签游戏兜底与动态标签映射**：联网扫描时自动通过免密钥 `api.steamcmd.net` PICS 归档接口补全已下架或缺失标签游戏的标签、开发商、发行年份与语言/平台信息（本地缓存 30 天），并自动拉取缓存 Steam 官方 `populartags` 动态补充新标签映射。

### 优化与加固
- **Steam 进程检测与写入防线加固**：Windows 同时校验注册表 `ActiveProcess\ActiveUser` 与 `steam.exe` / `steamwebhelper.exe` / `steamservice.exe`，macOS 同时检测 `steam_osx` 与 `steamwebhelper`；云收藏夹写回新增原生动态收藏夹（`filterSpec`）防覆盖/防误删守卫与写前结构/重复 Key 校验；`preview_steam_diff` 返回确定性 `plan_hash`，MCP `apply_to_steam` 支持传入 `plan_hash` 防止计划漂移误写。
- **自动更新直连与日志排版优化**：GitHub 直连检查在 REST API 触发匿名限流（HTTP 403）时优先走免限流直连通道（`releases/latest` + `raw.githubusercontent.com`），不再误降级到镜像线路；更新弹窗支持轻量富文本排版渲染分组标题、列表项、加粗与行内代码。

## [v1.0.2] - 2026-12-25

### 新增
- **应用内自动检查与一键原地更新**：启动后在后台自动检查新版本（优先直连 GitHub，直连不通时依次回退 `gh-proxy.com` 与 `fastly.jsdelivr.net`），并在右下角状态栏与「关于」窗口版本号旁高亮提示；点击即可查看更新日志、流式下载并自动校验、原子替换应用本体与重启（同时支持在「关于」窗口手动检查更新）。

## [v1.0.1] - 2026-12-25

### 修复
- 修复「预览与整理」中切换左侧分类、切换筛选条件、输入搜索词或通过 `⌘K` 跳转分类后，右侧游戏列表滚动条未自动回到顶部的问题（同时修复侧边栏筛选分类时的滚动位置残留，保留单游戏原位编辑体验）。

## [v1.0.0] - 2026-12-25

### 核心功能
- **多来源读取完整游戏库**：融合本地 Steam 数据（`appinfo.vdf` / v42 256 分片、`packageinfo.vdf`、`localconfig.vdf`、`libraryfolders.vdf`、`appmanifest_*.acf`、`cloud-storage-namespace-1.json`、`shortcuts.vdf`）与 Steam Web API / 公开社区列表，完整覆盖已安装、已隐藏、已下架、家庭共享与非 Steam 项目；支持自动检测与手动浏览 Steam 目录。
- **多维度自动分类与归类可解释**：支持游玩状态、题材、联机模式、特性、好评率、系列 IP 与发行年份等多维整理；点击任意游戏可在右侧抽屉查看每条分类的判定依据，并支持单条排除、自定义置顶、分类合并、重命名与自定义规则。
- **外部元数据补全与三语本地化**：内置免密钥 Wikidata 与 PCGamingWiki（可选 IGDB）补充系列归属与题材校正；界面支持简体中文、繁體中文与 English，游戏封面（`small_capsule`）与详情横幅（`header_image`）按所选语言优先加载并自动回退，支持按需清理缓存重新拉取。
- **与 Steam 客户端一致的侧边栏排序**：内置 5 套命名排序风格（`智能分层`、`纯净 Emoji`、`序号严格分组`、`自动分类沉底`、`简洁括号`），支持调整维度顺序、组内进度编号以及自动跳过未启用维度连续编号。
- **分类方案导出与分享导入**：支持自选保存目录（默认「下载」目录）导出精简 JSON / Markdown 分类方案，并支持导入他人分享的 `.json` / `.md` 文件（按自有 AppID 自动比对归类，未匹配游戏自动归入待分类）。
- **安全原子写回与备份管理**：仅托管带 `scate-` 前缀的自动分类，默认 100% 保护原有手动收藏夹；零子进程实时监测 Steam 运行状态，写入前提供 Dry-Run Diff 预览、自动备份、一键回滚与删除，并通过单实例锁避免多开并发写入。
- **内置 9 工具 MCP Server**：同时支持 Stdio 与 Streamable HTTP 双模式，桌面端打开时两种模式均自动实时同步界面状态。
