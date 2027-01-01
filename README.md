<p align="center">
  <img src="assets/banner.jpg" alt="SteamFolio — Steam 游戏库多维自动分类与 MCP Server" width="100%" />
</p>

<h1 align="center">SteamFolio</h1>

<p align="center">
  面向大库的 Steam 游戏库多维自动分类桌面应用与 MCP Server<br/>
  使用 Rust 与 <a href="https://github.com/zed-industries/gpui">GPUI</a> 构建，支持 macOS (Apple Silicon) 与 Windows (x64)
</p>

<p align="center">
  <a href="https://github.com/oXnMe/steamfolio/releases/latest"><img src="https://img.shields.io/github/v/release/oXnMe/steamfolio?label=Release&style=flat-square" alt="Latest Release"/></a>
  <a href="https://db.pixsky.net/"><img src="https://img.shields.io/badge/Rules%20Catalog-db.pixsky.net-38bdf8?style=flat-square" alt="Rules Catalog"/></a>
  <a href="https://github.com/oXnMe/steamfolio/actions"><img src="https://img.shields.io/github/actions/workflow/status/oXnMe/steamfolio/build.yml?label=CI%20Build&style=flat-square" alt="CI Build"/></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MITNC--1.0-38bdf8?style=flat-square" alt="License: MITNC-1.0"/></a>
  <img src="https://img.shields.io/badge/Platform-macOS%20arm64%20%7C%20Windows%20x64-0ea5e9?style=flat-square" alt="Platforms"/>
</p>

---

## 功能概览

- **多来源读取完整游戏库与增量追踪**：融合本地 Steam 文件（`appinfo.vdf` 与 v42 分片缓存、`packageinfo.vdf`、`localconfig.vdf`、`libraryfolders.vdf`、`appmanifest_*.acf`、`cloud-storage-namespace-1.json`、`shortcuts.vdf`）以及 Steam Web API 与公开社区列表，精准识别已安装、已隐藏、已下架、未安装的家庭共享与非 Steam 项目，支持自动过滤试玩、免费周末及过期订阅等未拥有历史记录；每次重新扫描自动对比上次快照标记「本次新增」游戏，支持自动检测与手动浏览选择 Steam 目录。
- **多维度自动分类、右键精修与分类体检**：按游玩状态、题材、联机模式、特性、好评率（含神作殿堂、好评如潮、特别好评、好评、多半好评与差评预警）、系列 IP（支持厂商交叉校验、联名优先前缀、社区 Mod/重制版父应用继承与全局繁简归一）、厂商（支持「精选厂牌 / 仅开发商 / 全部」三档聚合与母子公司族谱归并）及年份等维度自动整理，支持按时长 / 最近游玩 / 好评率 / 名称 / AppID 多维排序与简繁双向分层搜索；点击任意游戏可在右侧抽屉查看判定依据，并支持通过详情抽屉多选或列表右键菜单直接添加、移动或排除任意现有分类；所有分类级与单游戏微调均在「已微调记录」统一追踪与单条撤销；内置「分类体检」量化检查同维度 Jaccard 重叠度、碎片分类与臃肿项，支持一键合并与定位。
- **社区分类规则库与热更新（[db.pixsky.net](https://db.pixsky.net/)）**：系列词典、精选厂牌、母子公司族谱、假系列黑名单与单作 AppID 精准纠偏已解耦至独立规则库（[oXnMe/steamfolio-catalog](https://github.com/oXnMe/steamfolio-catalog)），客户端内嵌离线基线并支持启动自动热更新（`db.pixsky.net → GitHub Raw → jsDelivr → gh-proxy`）；可在在线规则库浏览系列与厂牌双向关联图谱、通过 AppID 三源诊断客户端判定路径，并使用 Steam 一键登录提交补充或纠偏。
- **Steam 原生自定义排序名（云同步）**：写入 Steam 官方 `cloud-storage-namespace-3.json`（默认关闭，支持可选同步至 Steam 云端待上传队列），支持将游戏排序名一键统一为英文原名、简体中文或繁體中文并清洗 `™ / ® / ©` 等干扰符号，解决中文界面中英混排问题；提供系列关键词白名单、单游戏白名单与最高优先级的单游戏自定义覆写，默认保护 Steam 原有手动排序名，支持 Dry-Run 预览、自动备份回滚与一键清除托管项。（Steam 自定义排序名仅影响列表排序，不改变显示标题；如需同时将排序名显示为游戏标题，可配合 [steam-sort-as-display](https://github.com/kuusei/steam-sort-as-display) 插件使用。）
- **外部元数据补全与多语言素材**：默认集成免密钥的 Wikidata、VNDB（Galgame / 视觉小说原厂社团与题材补全，内置限流退避）、PCGamingWiki 以及 SteamCMD PICS 归档兜底（补全已下架/缺标签游戏）与动态 `populartags` 标签映射，亦可选配置 IGDB；界面支持简体中文、繁體中文与 English，游戏封面（`small_capsule`）与详情横幅（`header_image`）跟随所选语言优先加载并自动回退，支持按需清理缓存（可选同步清空手动微调记录）重新拉取。
- **与 Steam 客户端一致的侧边栏排序**：内置 5 套命名排序风格（`智能分层`、`纯净 Emoji`、`序号严格分组`、`自动分类沉底`、`简洁括号`），支持调整维度顺序、跳过未启用维度连续编号与组内进度编号，排序规则参考 [Keylol 实测研究](https://keylol.com/t1047959-1-1)，应用内预览顺序与 Steam 侧边栏保持一致。
- **分类方案分享、安全写回与备份管理**：支持自选保存目录导出精简 JSON / Markdown 分类方案并导入他人分享的文件（按自有 AppID 比对归类，未匹配自动归入待分类）；仅托管带有 `scate-` 前缀的自动分类，默认 100% 保护原有手动收藏夹与原生动态收藏夹（`filterSpec`）；零子进程实时监测 Steam 运行状态与活跃会话，写入前提供 Dry-Run Diff 预览、写前结构校验、自动备份与原子写入，支持回滚与删除历史备份，并通过单实例锁避免多开并发写入。
- **内置 11 工具 MCP Server 与应用内自动更新**：支持 Stdio 与 Streamable HTTP 双模式并在应用打开时自动实时同步界面，提供 11 个工具供兼容 MCP 的 Agent 查询与多维排序游戏库（含 `newly_added` / `family` 筛选与 `review` 好评率排序）、执行分类质量体检、管理单游戏与分类微调、配置并安全写入 Steam 原生自定义排序名、通过 `plan_hash` 防漂移写回收藏夹；应用启动后台自动检查更新（GitHub 免限流直连 → `gh-proxy.com` → `fastly.jsdelivr.net`），支持跨版本更新日志合并展示与一键原地替换重启。

## 安装与使用

### 下载桌面端

前往最新的 [GitHub Release](https://github.com/oXnMe/steamfolio/releases/latest)（或查看全部 [Releases](https://github.com/oXnMe/steamfolio/releases)）下载对应平台的安装包：

- **macOS (Apple Silicon)**：`SteamFolio-macOS-arm64.dmg`（打开镜像后将 `SteamFolio.app` 拖入「应用程序」）
- **Windows (x64)**：`SteamFolio-x64.exe`（下载后直接运行）

> **macOS 首次打开提示（Gatekeeper）**
> 本应用未进行 Apple Developer 付费公证签名，首次打开可能提示「无法验证开发者」或「已损坏，无法打开」，可任选以下方式放行：
> 1. **手动放行**：先尝试双击打开一次，随后进入 **「系统设置 → 隐私与安全性」**，在底部「安全性」区域点击 **「仍要打开」**（部分版本也可右键 `SteamFolio.app` 选择「打开」）。
> 2. **终端命令**：将应用拖入「应用程序」后，在终端移除下载隔离属性：
>    ```bash
>    xattr -r -d com.apple.quarantine /Applications/SteamFolio.app
>    ```

### 接入 MCP 客户端（可选）

在应用内打开 **「设置 → MCP 服务」** 可直接复制当前环境对应的配置 JSON（两种模式在应用打开时均会自动实时同步界面）：

- **Stdio 模式（推荐，应用关闭时同样可用）**
  ```json
  {
    "mcpServers": {
      "steamfolio": {
        "command": "/path/to/steamfolio",
        "args": ["--mcp"]
      }
    }
  }
  ```

- **Streamable HTTP 模式（与应用窗口实时同步状态；默认关闭，可在设置页即时开启）**
  ```json
  {
    "mcpServers": {
      "steamfolio": {
        "url": "http://127.0.0.1:27918/mcp"
      }
    }
  }
  ```

内置工具：`get_library_summary`、`scan_library`、`query_games`、`list_collections`、`batch_enrich_games`、`manage_collections`、`update_categorization_config`、`audit_collection_quality`、`preview_steam_diff`、`apply_to_steam`、`manage_sort_names`。

## 从源码构建

```bash
# 运行测试与大库性能压测
cargo test --release

# 启动桌面应用
cargo run --release

# 以无头 MCP Stdio 模式运行
cargo run --release -- --mcp

# 打包 macOS 应用与 DMG 镜像
bash scripts/bundle_macos.sh --online && bash scripts/package_dmg.sh
```

## 许可协议

本项目采用 [MITNC-1.0](LICENSE) 协议发布，详情见 [LICENSE](LICENSE)。
