# 更新日志 (Changelog)

本文档仅记录 SteamFolio 桌面应用与内置 MCP Server 的功能变更与问题修复。

## [v1.1.1] - 2026-12-30

### 新增与优化
- **分类规则库支持简中 / 繁中 / 英文三语展示名**：客户端现已读取规则库 `i18n`（`zh_cn` / `zh_tw` / `en`）多语言字段，切换界面语言时 `[系列]` 与 `[厂商]` 自动展示对应语言的规范名称（例如简体 `生化危机 / Resident Evil`、繁體 `惡靈古堡 / Resident Evil`、English `Resident Evil` / `Capcom`），同时保持底层匹配与合并键一致，切语言不丢手动微调。
- **同步最新规则库基线（`v2026.12.30.5`）**：内置基线更新至最新规则库版本，包含 5 类厂牌细分（主流大厂 / 精品独立 / 垂直小众 / Galgame VN / 移植商）、全量 134 系列与 192 厂牌三语名称以及结构化精简后的匹配规则。

## [v1.1.0] - 2026-12-30

### 新增与优化
- **社区分类规则库解耦与启动自动热更新**：将内置系列词典、精选厂牌表、母子公司族谱、假系列/词干黑名单及单作 AppID 精准纠偏解耦为独立规则库（[db.pixsky.net](https://db.pixsky.net/) / [oXnMe/steamfolio-catalog](https://github.com/oXnMe/steamfolio-catalog)）：
  - 客户端内嵌离线基线保证断网可用，启动或手动检查时自动按 `db.pixsky.net → GitHub Raw → jsDelivr → gh-proxy` 路线拉取最新规则并校验 `schema_version`、SHA-1 与正则编译后原子热替换，无需等待客户端发版即可生效。
  - 在「扫描游戏库」、「分类规则 → 系列归并 & 自定义规则」与「设置」三处提供规则库状态说明、手动热更新及一键跳转在线规则库与判定诊断台入口，支持玩家使用 Steam 登录零代码提交系列、厂牌或 AppID 纠偏。
- **接入免密钥 VNDB 视觉小说 / Galgame 数据源**：内置 VNDB Kana API v2 批量查询（默认开启，SQLite 缓存 30 天），按视觉小说/动漫标签、已知 VN 发行商与日文标题精准筛选候选作品，自动补全原厂社团（如 `Yuzusoft`、`Key`、`Frontwing` 等）与 `Visual Novel` 题材，并内置请求频率控制与 `Retry-After` 限流退避；扫描页「测试连通性」与设置页「免密钥权威库」同步接入 `VNDB` 探测与独立开关。
- **Galgame / 视觉小说分类与系列归并精细化**：
  - 全年龄 Steam 视觉小说不再仅因 Wikidata 标注 `eroge` 被强行隔离至 R18（仅以 Steam 官方成人描述符与强 R18 信号为准），正常参与 `[厂商]` 与常规分类；新增收录柚子社（`Yuzusoft / 柚子社`）等 20+ 家 VN 社团并防止厂商名串入 `[系列]`。
  - 增强标题词干版本后缀清洗（支持空格分隔的 `DIRECTOR'S CUT`、`Special Edition`、`导演剪辑版` 等）并收录 `死亡搁浅 / Death Stranding`，准确合并原版与导演剪辑版。
  - 新增系列「标题前缀联名优先（`priority_prefix`）」机制，`LEGO Batman` / `LEGO Star Wars` 等乐高联名作优先归入 `乐高 / LEGO`，避免被外部交叉标签拆散，同时 `Batman: Arkham` 系列仍准确保留在 `蝙蝠侠 / Batman`。

### 修复
- **设置页 MCP 工具数同步**：改为从内置 MCP 工具定义动态读取列表与数量（当前正确显示 `内置 11 工具`），避免文案与实际工具数不一致。

## [v1.0.10] - 2026-12-29

### 新增与优化
- **厂商聚合模式三选一与「旗下工作室单独列出」开关**：在「分类规则 → 基础分类」与 MCP `update_categorization_config` 中新增「厂商聚合模式」（`developer_aggregation_mode`）三档切换：
  - **仅知名厂牌（默认推荐）**：同时统计开发商与发行商，仅聚合内置 120+ 家主流大厂与精品独立厂牌（覆盖 `2K`、`EA`、`Bethesda / B社`、`Sony PlayStation / 索尼`、`Xbox / 微软`、`Activision / 动视`、`Warner Bros. / 华纳`、`大宇资讯 / Softstar` 等新旧发行商名），大幅精简大库厂商分类并过滤个人/喜加一小厂。
  - **仅开发商** / **开发商 + 发行商**：支持按需切换全量聚合粒度。
  - 新增「旗下工作室单独列出」（`separate_subsidiary_studios`，默认关闭）：关闭时第一方子工作室（如 `Firaxis` / `Hangar 13` → `2K`、`id Software` / `Arkane` → `Bethesda / B社`、`DICE` / `BioWare` → `EA`、`DOMO` → `大宇资讯 / Softstar`）自动归并至母公司，开启后单独列出；同时自动过滤 `Feral Interactive (Mac)`、`Aspyr (Linux)` 等跨平台移植商挂名。
- **全局繁简归一与双向繁简互搜**：内置 3,048 字 Unicode CLDR 繁→简映射表，彻底解决同系列/同厂商因繁简混用分裂成两个分类（如 `風色幻想` + `风色幻想`、`大宇資訊` + `大宇资讯`）的问题；简体中文模式下自动将纯繁体 Wikidata 系列/厂商名转为简体并保留含日文假名原标题（如 `龍が如く`），同步归并台译异名（`戰慄時空` → `半衰期 / Half-Life`、`戰慄突擊` → `极度恐慌 / F.E.A.R.`）；系列别名、自定义规则、界面全端搜索框及 MCP `query_games` / `list_collections` 全面支持简繁双向互搜。

### 修复
- **厂商去重、中间词保留与过期发行商修复**：修复 `normalize_studio` 误删 `GSC Game World` / `The Game Kitchen` 中间词 `Game` 以及全大写/连字符/HTML 实体导致厂商分裂的问题；修复本地 `appinfo.vdf` 过期 `extended.publisher` 与最新商店发行商叠加（如转交 2K 后残留旧 `Gearbox Publishing`）的问题；修复无空格中文续作名（如 `风色幻想3`、`三国志14`）词干提取遗漏。
- **界面细节修复**：修复「预览与整理」列表分类徽章 2 行显示时第二行底部被裁切的问题，并修复「分类规则」页长文案开关项的右侧对齐错位。

## [v1.0.9] - 2026-12-29

### 修复与优化
- **系列匹配优先级重构与厂商交叉校验**：调整系列归类顺序为「用户别名 → IGDB → Wikidata / PCGamingWiki → Steam 官方系列 → 内置词典 → 标题词干」，为内置系列词典引入开发商 / 发行商交叉校验并分离英文名与中文名匹配，解决仅凭标题关键词导致《英雄连：勇气传说》《旅人日记》《亡灵巫师》《传送门骑士》等无关游戏误入「传说系列 / Tales of」「巫师 / The Witcher」「传送门 / Portal」等系列的问题。
- **社区 Mod 与衍生重制版自动继承本体系列**：从本地 `appinfo.vdf`（`common.parent`、`extended.mustownapptopurchase`、`dlcforappid`、`associations[franchise]`）、`IStoreBrowseService`（`related_items.parent_appid`）与 `steamcmd` PICS 完整采集父级依赖 AppID，在系列阈值过滤前自动将社区 Mod（如 `Portal: Revolution`、`Portal Reloaded`、`Half-Life 2: VR Mod`）及依赖本体的衍生重制版（如 `Portal with RTX`）归入本体所属系列，兼顾完整聚合与零误判。
- **系列标签归一、HTML 实体解码与发行商假系列过滤**：标准化连字符厂商名（如 `Io-Interactive A/S`）与 Wikidata 繁简体/双语标签（如 `決勝時刻`、`刺客任務 / Hitman`、`傳送門 / Portal`、`異塵餘生`、`惡魔獵人`、`Metro`、`潜行者`、`要塞 / Stronghold`），消除同一系列因繁简/缩写分裂的现象；自动过滤 `505 Games Official`、`Fulqrum`、`Team17 Digital`、`Simulation Games` 等 Steam 发行商主页与通用题材假系列；自动解码 `Dungeons &amp; Dragons` 等系列名中的 HTML 实体。

## [v1.0.8] - 2026-12-28

### 修复与优化
- **修复跨设备 Steam 云端不同步并新增可选云同步开关**：在「写入 Steam」与「分类规则 → 排序名统一」中新增「同步变更到 Steam 云端」开关（默认关闭，仅本机生效）；开启后，写入分类、写入/清除自定义排序名或回滚备份时，自动将变更 Key 写入 Steam 原生 `cloud-storage-namespace-1.modified.json` / `cloud-storage-namespace-3.modified.json` 待上传队列，同步维护 `removed[]` 列表并保留 `cloud-storage-namespaces.json` 水位由 Steam 上传后自行递增，彻底解决单设备写入后其他电脑不同步的问题；创建备份时同步备份 `.modified.json` 文件。
- **「排序名统一」改为默认关闭**：「分类规则 → 排序名统一」顶部新增「启用自动统一排序名」总开关（默认关闭），未开启时不再默认生成批量排序变更，游戏详情抽屉状态清晰显示「未启用自动统一」（单游戏自定义覆写仍可独立使用）。
- **MCP Server 同步更新**：`apply_to_steam` 与 `manage_sort_names`（`apply` / `clear_managed`）新增 `sync_to_cloud` 参数（默认 `false`），`manage_sort_names` 的 `configure` 新增 `enabled` 开关，并补齐设置页 MCP 工具列表中的 `manage_sort_names` 展示。

## [v1.0.7] - 2026-12-27

### 新增
- **Steam 原生自定义排序名管理（云同步）**：在「分类规则 → 排序名统一」中新增 Steam 官方 `cloud-storage-namespace-3.json` 管理，支持一键将排序名统一为英文原名、简体中文或繁體中文并自动清洗 `™ / ® / © / (TM)` 等干扰符号（可选移除英文前置冠词），解决中文界面下同系列游戏中英混排问题；支持系列关键词白名单、单游戏白名单、单游戏自定义覆写、可搜索 Dry-Run Diff 预览、保护 Steam 原有手动排序名、自动备份/回滚以及一键清除托管排序名；游戏详情抽屉同步提供快捷加白与自定义覆写入口。
- **口碑评价补齐档位与好评率排序**：口碑评价维度新增「4.好评」与「5.多半好评」，按 `神作殿堂 → 好评如潮 → 特别好评 → 好评 → 多半好评 → 褒贬不一 / 差评预警` 连续编号排序并兼容中英文评测文案；「预览与整理」列表新增「好评率」升降序排序（无评测项始终置底，同分按评测数排序），切换后第 2 列动态展示分色好评率与评测总数。
- **MCP Server 升级至 11 个工具**：新增 `manage_sort_names` 工具支持排序名预览、规则配置、白名单/覆写管理、安全写入与清除托管（变更实时同步桌面端）；`query_games` 新增 `sort_by: "review"` 排序并返回 `steam_sort_as` 字段。

### 修复
- **更新日志嵌套列表排版修复**：修复应用内更新弹窗渲染多级缩进更新日志时，子列表项缩进丢失、与外层条目并排显示的问题。

## [v1.0.6] - 2026-12-26

### 新增与优化
- **MCP Server 能力全面对齐**：
  - `query_games` 新增 `sort_by`（`playtime` / `last_played` / `name` / `app_id`）与 `sort_asc` 多维排序，搜索升级为「标题/AppID > 开发商/分类 > 标签」三层优先级排序，并返回 `last_played` 与 `last_played_date`。
  - `manage_collections` 的 `override_game` 新增 `move`（支持指定 `source_collection` 移出或替换原全部分类）与多目标 `categories` 批量参数，并新增 `unmerge`、`unrename`、`reset_manual_edits`（`all` / `collections` / `games`）。
  - `get_library_summary` 补充返回 `manual_edits` 手动微调记录汇总与明细（含分类级与单游戏级统计）及 `exclude_unowned_history` 配置状态。
- **跨版本更新日志自动聚合**：应用内自动更新在跨多个版本升级时（例如 `1.0.6` → `1.0.8`），自动从 `CHANGELOG.md` 合并展示中间所有版本的更新内容，不再遗漏跳过版本的改动说明。

## [v1.0.5] - 2026-12-26

### 新增
- **手动添加到现有分类与列表右键菜单**：游戏详情抽屉新增「添加到现有分类」搜索多选器（支持勾选批量加入与单点 `+` 直加，并直接并入现有分类而不生成重复自定义前缀）；预览与整理列表新增游戏行右键菜单，支持直接「添加到现有分类...」、「移动到现有分类...」（按当前视图智能移出当前分类或替换原分类）、「从当前分类移除」、查看详情、复制 AppID 与在 Steam 查看。
- **「已微调记录」完整纳管单游戏微调与缓存清理可选重置**：「分类规则 → 已微调记录」同步统计并分区展示单游戏级（添加 / 排除 / 移动，按游戏分组，支持单条撤销、单游戏重置与一键跳转详情）与分类级（合并 / 改名 / 屏蔽）微调；「清理缓存」弹窗新增默认关闭的「同时清空全部手动微调记录」开关，日常清缓存不误删配置，需要彻底重来时可一键清空。
- **多维度排序与分层搜索**：「预览与整理」列表新增按「游戏时长 / 最近游玩 / 游戏名 / AppID」升降序切换；切至「最近游玩」时时长列动态展示「上次游玩」日期，游戏详情抽屉同步补充独立上次游玩时间栏；搜索升级为标题/AppID > 开发商/分类 > 标签三层优先级排序。
- **未拥有历史记录过滤选项**：「分类规则 → 隔离与过滤」新增「过滤未拥有历史记录（试玩 / 免费周末 / 已移除 Demo）」开关（默认开启），并支持扫描概览「库结构构成分布」直观展示家庭共享游戏数量。

### 修复与优化
- **家庭共享识别精准度大幅提升**：深度解析 `packageinfo.vdf` 账单类型（`EBillingType`）、许可类型（`ELicenseType`）、过期时间与主订阅扩展字段（含 EA Play 主订阅 `1289670`、定时试玩及停服下架 EA 作品），结合 `appinfo.vdf` `exfgls` / `mastersubs_granting_app` / `community_hub_visible` 同包归属推导与按账号持久化 Web API 拥有列表，准确发现未安装的 Steam 家庭组共享游戏，同时彻底过滤过期试玩/免费周末、过期 EA Play 订阅残留、合集包漏报自购项与已隐藏旧条目。
- **工具 / 服务器类型防覆写**：修复 `IStoreBrowseService` 对 Dedicated Server、Tools、Editor、Modkit 返回通用 `type: 0` 导致覆写 `appinfo.vdf` 中 `tool` 类型的问题，并增强非游戏工具名称识别；同步修正「未玩积灰」筛选仅统计真正的游戏，自动清理空的 `manual_add` / `manual_exclude` 配置残留键。

## [v1.0.4] - 2026-12-25

### 修复与优化
- **全界面三语本地化补全与动态切换**：补齐扫描页、预览与整理、写入 Steam、分类规则（全部 3 个子页与新建弹窗）及设置页的简体中文 / 繁體中文 / English 翻译；切换语言时即时同步刷新全部输入框占位符、缓存摘要、扫描诊断日志、Diff 详情与规则状态文案。
- **英文模式排版防截断修复**：修复长英文标题/副标题下卡片头部按钮（如 `Recalculate`、`Folder` / `Refresh`）与扫描页底部就绪按钮被挤出边界的问题，并优化写入页 Diff 动作徽章列宽。
- **视觉细节微调**：优化扫描概览顶部 KPI 与下方库结构占比条配色区分（避免非对应指标撞色），精简预览侧栏筛选输入框占位提示。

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
