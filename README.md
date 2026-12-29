<div align="center">

# CraftShelf

**轻量、原生、本地优先的 Minecraft 模组、预设与版本桌面管理器**

简体中文 | [English](README_EN.md)

[![Release](https://img.shields.io/github/v/release/demogest/CraftShelf?style=flat-square&color=10b981)](https://github.com/demogest/CraftShelf/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/Official-Windows%20x64-0078d6?style=flat-square)](#安装与使用)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-FFC131?style=flat-square)](https://v2.tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?style=flat-square)](https://www.rust-lang.org/)
[![React 19](https://img.shields.io/badge/React-19-61DAFB?style=flat-square)](https://react.dev/)

</div>

---

**CraftShelf** 是基于 **Tauri v2 + Rust 并发内核（Rayon）+ SQLite (WAL) + CAS 内容寻址去重仓库 + React 19 / Tailwind CSS v4** 构建的原生桌面 Minecraft 模组管理器与启动器（当前主要面向 **Windows x64**）。

它致力于解决多整合包与多版本共存时的典型痛点：同一模组在不同版本目录反复复制占空间、手动开关 `.jar` 易出错、前置依赖难以排查、加载器冲突难发现，以及下载与更新慢等问题——以**低内存占用、零遥测、本地优先**的方式，提供一站式模组库、预设切换、版本安装、运行环境诊断与游戏启动体验。

## 目录

- [核心特性](#核心特性)
- [安装与使用](#安装与使用)
- [快速上手与效率技巧](#快速上手与效率技巧)
- [架构与技术栈](#架构与技术栈)
- [数据存储与便携模式](#数据存储与便携模式)
- [项目结构](#项目结构)
- [本地开发与构建](#本地开发与构建)
- [版本升级与 CI/CD 发布](#版本升级与-cicd-发布)
- [安全与隐私](#安全与隐私)
- [开发路线图](ROADMAP.md)
- [开源许可](#开源许可)

---

## 核心特性

### 1. 中央 CAS 去重模组库与无损预设切换
- **SHA-256 内容寻址去重（CAS）**：所有导入与下载的 `.jar` 均按内容哈希唯一存储在本地中央仓库，多个预设引用同一模组不占双倍磁盘空间。
- **精准差异预览与秒级同步**：切换或应用预设前展示将新增、保留、禁用/移除的完整变更清单；同盘优先使用 **NTFS 硬链接**实现秒级无拷贝同步，跨盘自动安全回退为文件复制。
- **未收录模组自动保护**：同步前自动检测并收入用户手动放入游戏 `mods/` 目录的 `.jar` 文件，防止意外丢失。
- **灵活禁用策略与孤儿清理**：支持「重命名为 `.disabled`」或「从游戏目录移出」两种禁用方式；模组库支持按字段排序、点击查看每个模组的预设引用关系，并提供带预览二次确认的安全**孤儿模组垃圾回收（GC）**。

### 2. 在线资源市场、链接导入与协议接管
- **全品类市场** 在 Modrinth 与 CurseForge 搜索模组、整合包、光影包、材质包和数据包。可按游戏版本筛选，支持热门模组中文联想与 MC 百科直达。
- **`modrinth://` 与 `curseforge://` 协议接管**：免管理员权限通过 `HKCU\Software\Classes` 注册接管（安装版与便携版均适用），自动备份原有接管程序并支持无损还原，配合单实例唤醒避免多开冲突。
- **应用内链接导入（含数据包）**：支持粘贴 Modrinth / CurseForge 网页或协议链接，统一解析并下载安装**模组、整合包、光影、材质包与数据包（Datapacks，可安装至指定存档或版本全局目录）**，全链路经过域名白名单与哈希/大小校验。
- **跨搜索、跨分页批量安装队列**：在资源市场中连续勾选多个项目加入批量队列，系统自动按目标预设或游戏版本匹配最合适的 MC 版本与加载器，支持逐项覆写版本、自动解析并合并必需前置依赖、统一进度安装与随时取消，批量结束后仅执行一次目录同步。
- **双平台更新与快照回滚** 通过 Modrinth SHA-512 与 CurseForge 文件指纹匹配已安装模组，按游戏版本和加载器筛选更新。可以批量补齐前置依赖，在更新前创建预设快照，查看增删、版本与启用状态差异后再决定是否回滚。
- **统一下载调度器与任务中心（v1.1.0）** 调度器支持限速、并发控制和哈希校验。在任务中心抽屉中可查看每个任务的进度，并在支持的阶段暂停、恢复或取消任务。重启后重新下载同一文件时可从有效断点续传。启动时会清理过期的任务记录和下载目录中的续传文件，默认保留期为 7 天。
- **逐项重试** 结构化错误（`AppErrorDto`）包含错误码、错误消息和 `retryable` 标记。抽屉会显示错误码，可单独重试符合条件的失败项。
- **多镜像可达性路由（v1.1.0 之后的 `master`）** [镜像路由器](src-tauri/src/core/mirror_router.rs) 探测 Java、Minecraft 和 Maven 下载源，结合可达性、延迟与用户偏好排序。近期请求失败的站点会暂时降低优先级，备用地址仍可用于回退。

### 3. 多加载器 `.jar` 并行解析与智能体检
- **Rayon 多线程并行解析**：原生解析 **Fabric** (`fabric.mod.json`)、**Quilt** (`quilt.mod.json`)、**NeoForge** (`META-INF/neoforge.mods.toml`)、**Forge 1.13+** (`META-INF/mods.toml`，自动解析 `${file.jarVersion}`)、**Legacy Forge** (`mcmod.info`) 以及 **Jar-in-Jar 嵌套主模组**（如 `GAMELIBRARY` 封装的 NeoForge 模组，自动穿透 `META-INF/jarjar/metadata.json` 避免误判为旧版 Forge），并带无清单兜底与启动后台元数据缓存自动升级机制。
- **零拷贝原图标渲染**：自动提取 `.jar` 内置模组图标并通过自定义 `modicon://` 协议零拷贝高速渲染。
- **Sinytra Connector 与多加载器体检**：自动识别 **NeoForge `provides` 别名声明、多加载器合一 JAR、Sinytra Connector（Fabric-on-NeoForge 兼容桥）与清单别名**，显著减少跨加载器误报；实时检测当前预设中的**重复 `modId`**、**模组加载器与预设不匹配**以及**缺失必需前置依赖**，在预设顶栏与模组详情抽屉中给出清晰提示与修复入口。

### 4. 游戏版本、加载器插件、实时安装进度与运行环境管理
- **版本实例工作台与存档备份** 在实例内管理光影、材质、数据包、截图和配置文件。保存配置时自动生成 `.bak`。世界存档可单独备份为 ZIP，保存在 `craftshelf_backups/saves`。还原会替换现有存档，请先退出游戏并备份最新进度。
- **多启动器目录自动发现**：自动扫描并兼容 **PCL2、HMCL、官方 `.minecraft`、PrismLauncher / MultiMC、Modrinth App** 等游戏根目录，支持多根目录自由切换与管理。
- **完整版本与组件栈管理**：深度识别已安装版本的组件构成（**Forge / NeoForge / Fabric / Quilt / OptiFine / LiteLoader**）与版本隔离状态；内置 **BMCLAPI 国内加速镜像 / 官方源** 切换，支持在线安装全新 MC 版本、为现有版本附加/升级/移除加载器或 OptiFine（含离线本地 `.jar` 安装包），并与 Mod 预设无重复联动。
- **实时安装阶段步进器与取消**：整合包、版本与 Forge / NeoForge 补丁安装过程中展示阶段步进器、细粒度进度、可展开实时日志与一键取消，安全中止临时目录与子进程。
- **Java 运行时探测与一键托管安装**：自动探测本机全部 Java（`JAVA_HOME`、`PATH`、Windows 注册表、主流发行商目录及 PCL2 内置 Java），提供系统内存建议与 MC–Java 版本兼容性诊断；Windows 支持从 **Adoptium 及其镜像（如清华 TUNA）**在线下载、安装、取消与卸载内置托管 Java。

### 5. 账号管理与游戏直接启动
- **Yggdrasil / Authlib-Injector 外置登录** 在账号管理中选择外置登录，连接 LittleSkin 或自建认证服务器，选择游戏角色。启动时校验会话，必要时刷新令牌，再通过 Authlib-Injector 启动。密码仅用于向所选服务认证，请确认服务器可信。
- **智能崩溃诊断器** 结合崩溃报告、JVM 错误文件、游戏日志与预设体检结果，在本地识别 Java 版本不兼容、内存不足、缺失依赖和 Mixin 冲突。可查看可疑模组、关键日志与修复建议，复制脱敏的 Markdown 报告。
- **内置启动与实时控制台**：支持为版本配置独立或全局 Java、JVM 内存与启动参数，直接从 CraftShelf 启动游戏并跟踪运行进程，支持实时查看日志的**游戏控制台抽屉**与一键终止进程（主动停止不会被误判为崩溃；Windows 长命令行 `@argfile` 在进程退出或延迟兜底后经所属句柄尽力覆写并删除，启动时历史残留仅在 `symlink_metadata()` 校验为普通文件后安全移除）。
- **离线账号与微软正版登录** 支持微软 OAuth 设备码正版登录（凭证经系统安全服务加密保存，启动自动续期并缓存正版皮肤头像），同时可管理多个离线账号。

### 6. 通用整合包双向导入导出与分享
- **整合包三方差异升级** 比较原始安装基线、本地实例与上游新版。可从 Modrinth 或 CurseForge 获取新版，也可选择本地包。默认保留本地配置，逐项选择采用上游变更时会先备份冲突文件。升级前自动创建预设快照，游戏和加载器版本保持不变。预设快照不包含世界存档。
- **服务端模组子集导出** 导出时可排除已知仅客户端模组。无法确定运行端的模组会保留，并提示人工复核。
- **`.mrpack` 文件关联** Windows 与 Linux 可在设置中单独注册或解除关联，双击整合包进入导入预览。macOS 暂需从应用内导入。
- **7 格式统一导入**：自动识别并安全导入 **CraftShelf (`.mcpreset.zip`)**、**Modrinth (`.mrpack`)**、**CurseForge (`.zip`)**、**MCBBS（HMCL / PCL2）**、**MultiMC / PrismLauncher**、**旧版 HMCL (`modpack.json`)** 与**通用整合包压缩包 (`.zip`)**，支持预览本地 CAS 复用率、优先使用内嵌 JAR 与一键部署游玩 / 仅导入预设。
- **5 格式流式导出**：支持将预设或已安装版本原子流式导出为 **`.mrpack`**（在线反查 Modrinth 哈希并按项目 `client_side` / `server_side` 映射环境字段）、**MCBBS**、**MultiMC / Prism**、**CurseForge** 与 **`.mcpreset.zip`**，自动剔除日志、缓存与敏感文件。
- **文本清单导出**：支持一键复制 **Markdown 表格**或**纯文本**模组清单，便于整合包文档编写与社区分享。

### 7. 精炼现代的原生桌面体验
- **中英双语切换** 在「设置 → 外观」选择简体中文、英语或跟随系统。部分功能面板和后端提示仍使用中文。
- **虚拟列表** 模组库和预设列表只渲染可视区域附近的行或卡片，键盘移动焦点时自动滚动。
- **跟随系统三态主题**：支持**跟随系统（默认）/ 浅色白桦 / 暗黑曜石**三态主题，内置首帧防闪烁主题脚本与满足 WCAG AA 对比度规范的视觉层级。
- **高密度工作区与浮层详情**：默认 44px 紧凑列表视图（可切换卡片视图并持久化），右侧 352px 浮层模组详情抽屉打开时列表零位移，支持 `Esc` 关闭与 `↑` / `↓` 按当前筛选排序连续浏览。
- **应用原生右键菜单**：屏蔽浏览器默认调试菜单与快捷键，在侧边栏预设、模组行、模组库、游戏版本、资源卡片、文本选区与输入框全面提供一致的定制右键操作菜单。
- **6 分页设置中心与新手引导**：将「外观 / 启动 / 同步 / 下载 / 存储 / 更新」收纳至统一设置弹窗；支持窗口级拖拽导入 `.jar` / `.mcpreset.zip`，并内置首次使用配置向导与 5 步功能导览。

### 8. 应用内安全自动更新、双通道与国内加速镜像
- **Ed25519 + SHA-256 + 通道一致性校验**：所有更新清单（`update-manifest.json`）均强制经过 **Ed25519 非对称数字签名**、**通道严格匹配（`stable` / `ci`）**与产物 **SHA-256 完整性校验**，防止中间人劫持、错配镜像与文件损坏。
- **Stable 正式版 & CI 预发布双通道**：支持在「设置 → 更新」中自由切换 **正式版（Stable）** 与 **CI 测试版（通过 `ci-latest` 指针自动更新，并保留最近 10 个独立 `ci-v*` 预发布版本便于回退）**，CI 用户在更新后可收到正式版就绪提示。
- **三种下载加速策略**：支持「自动加速（公益镜像优先 + GitHub 官方回退）」「GitHub 官方直连」「自定义加速镜像站（支持前缀或 `{url}` / `{path}` 模板及实时测速）」。
- **Windows 双发行形态原地升级**：统一覆盖 **Windows NSIS 安装版**与**便携版原地原子替换**（保留 `CraftShelfData/` 与 `craftshelf_data_dir.txt`，失败自动回滚）；升级前自动检测是否有游戏正在运行，并提供基于 Conventional Commits 生成的中文分组更新日志。

---

## 安装与使用

### 平台支持矩阵

| 平台 | 支持等级 | 发行形态与限制 |
|---|---|---|
| Windows x64 | **正式发行（Official）** | NSIS 与便携 ZIP。支持 Ed25519 签名更新、DPAPI、协议和 `.mrpack` 关联。当前无 Authenticode 签名。 |
| Linux x64 | **预览构建（Preview）** | DEB、AppImage 仅作为 [CI 产物](.github/workflows/cross-platform.yml) 提供。已通过无头 Secret Service 测试，保存凭证需要 `secret-tool`。请手动安装 Java 和更新应用。 |
| macOS Apple Silicon | **验证中（Verified Build）** | 仅编译与测试（`--no-bundle`）。尚缺 `icon.icns`、文件与协议打开处理、原生 Java 自动安装、Developer ID 签名与公证。 |

### Windows 下载

请在 [GitHub Releases](https://github.com/demogest/CraftShelf/releases) 选择已发布的版本。以下文件名以 v1.1.0 为例。

| 发行形态 | 文件名示例 | 适用场景 | 数据存储位置 | 自动更新方式 |
|---|---|---|---|---|
| **Windows 安装版（NSIS）** | `CraftShelf_1.1.0_x64-setup.exe` | 常规桌面使用，需要开始菜单快捷方式与系统卸载项 | `%APPDATA%\CraftShelf`（可在设置中迁移） | 应用内下载安装包并自动拉起覆盖更新 |
| **绿色便携版（Portable ZIP）** | `CraftShelf-Portable-v1.1.0-win-x64.zip` | U 盘随身携带、多机同步、不想写入系统盘 | 同目录 `CraftShelfData/`（由 `craftshelf_data_dir.txt` 指示） | 应用内原地原子替换可执行文件并自动重启 |

> **系统要求**：Windows 10 / 11 (x64)，内置 WebView2 运行时（Windows 11 默认自带，Windows 10 若缺失可从微软官网安装 Evergreen WebView2 Runtime）。

### 首次运行提示（Windows SmartScreen）

SignPath Foundation 上次申请未获批准，Windows 发行包目前没有 Authenticode 签名，首次运行时可能出现 SmartScreen 提示。请核对下载来源，并将以下命令的结果与对应发布页的 `SHA256SUMS.txt` 比对。若不一致，请勿运行。

```powershell
Get-FileHash .\CraftShelf_1.1.0_x64-setup.exe -Algorithm SHA256
```

---

## 快速上手与效率技巧

1. **首次配置**：启动后按照引导向导自动探测本机 `.minecraft` / 启动器目录与 Java 运行时，或直接从已有 `mods/` 目录扫描生成第一个预设。
2. **拖拽导入**：将任意 `.jar` 模组文件或 `.mcpreset.zip` 分享包直接拖入应用窗口即可快速入库或预览导入。
3. **右键快捷操作**：
   - 侧边栏预设项：切换/同步、编辑、克隆、导出分享包、打开目录、删除。
   - 模组列表行：启用/禁用、查看详情、打开所在位置、从预设移除。
   - 资源市场卡片：查看版本、快速加入批量安装队列。
   - 游戏版本 / 模组库行：管理加载器、关联预设、打开文件夹或清理。
4. **键盘导航**：在模组列表或模组库打开右侧详情抽屉时，使用 `↑` / `↓` 键可在当前筛选排序后的列表中无缝切换模组，按 `Esc` 键关闭抽屉或弹窗。

---

## 架构与技术栈

```text
┌──────────────────────────────────────────────────────────────────────┐
│                   Frontend (React 19 + TypeScript)                   │
│  Zustand Store · Tailwind CSS v4 · Motion · Lucide · Driver.js       │
│  Custom Protocols: modicon://<sha256>.png  |  mcskin://<uuid>.png    │
└───────────────────────────────┬──────────────────────────────────────┘
                                │ Tauri v2 IPC (invoke / events)
┌───────────────────────────────▼──────────────────────────────────────┐
│                   Backend (Rust + Tauri v2 Core)                     │
│  commands/  → assets · auth · config · crash · downloads · env       │
│               launch · market · mods · presets · protocol · share    │
│               tasks · updater · versions                             │
│  core/      → download_scheduler/ · task_manager · mirror_router     │
│               mod_parser (Rayon) · sync_engine (NTFS hard links)     │
│               marketplace (Modrinth/CF) · dep_resolver · analyzer    │
│               modpack/ (7 imports, 5 exports) · link_resolver        │
│               protocol_handler · version_installer · java_installer  │
│               game_launcher · crash_analyzer · instance_assets       │
│               snapshots · destructive_guard · platform_capabilities  │
│               ms_auth · auth_crypto (OS) · app_updater (Ed25519)     │
└───────────────────┬───────────────────────────────┬──────────────────┘
                    │                               │
       ┌────────────▼────────────┐     ┌────────────▼────────────┐
       │  SQLite (rusqlite WAL)  │     │  CAS Storage (SHA-256)  │
       │  presets / mods / auth  │     │  objects / icons / skin │
       └─────────────────────────┘     └─────────────────────────┘
```

| 层次 | 技术选型 | 核心用途 |
|---|---|---|
| **桌面框架** | Tauri v2 (`tauri`, `plugin-dialog`, `plugin-opener`) | 原生 Windows 窗口、自定义协议、低内存 WebView2 容器 |
| **后端语言与并发** | Rust (Edition 2021) + `rayon` | 并行 `.jar` 扫描解析、SHA-256 哈希与同步引擎 |
| **数据库与存储** | `rusqlite` (bundled SQLite WAL) + 自研 CAS 目录 | 事务性元数据索引、SHA-256 去重文件仓库与图标缓存 |
| **网络与加密校验** | `reqwest` (`rustls-tls`, HTTP/2) · `ed25519-dalek` · `sha2` · Windows DPAPI · macOS Keychain · Linux Secret Service | 市场/版本/Java 流式下载、更新包验签、本地敏感密钥加密 |
| **前端框架与状态** | React 19 + TypeScript + Vite 8 + Zustand 5 | 声明式桌面 UI、响应式全局状态与持久化视图偏好 |
| **样式与交互** | Tailwind CSS v4 + `lucide-react` + `motion` + `driver.js` | 双主题 Token 系统、紧凑数据视图、动效与新手导览 |

---

## 数据存储与便携模式

CraftShelf 支持三种灵活的数据目录模式，并可在「设置 → 存储」中一键无损迁移现有数据：

1. **标准安装模式**：默认存放于 `%APPDATA%\CraftShelf\`。
2. **绿色便携模式**：当可执行文件同级目录存在 `craftshelf_data_dir.txt` 且内容为 `PORTABLE` 时，自动在同级目录创建并使用 `CraftShelfData/`。
3. **自定义目录模式**：在 `craftshelf_data_dir.txt` 中写入目标绝对路径（或通过应用内迁移功能自动生成）。

数据目录内部结构：

```text
<DataDir>/
├── craftshelf.db           # SQLite (WAL) 主数据库（预设、模组元数据、账号与设置）
├── db_backups/             # 数据库 Schema 升级前自动验证备份（保留最近 5 份）
├── vault/
│   ├── blobs/              # CAS 内容寻址仓库（按 SHA-256 去重存储的 .jar 文件）
│   └── icons/              # 提取缓存的模组图标（供 modicon:// 协议直接读取）
├── quarantine/             # CAS 健康体检隔离的损坏模组文件
├── world_backups/          # 独立世界存档备份库（默认位置，可自定义至其他目录）
├── journals/               # 整合包升级事务崩溃恢复日志与备份
├── avatars/                # 玩家皮肤头像缓存（供 mcskin:// 协议直接读取）
├── downloads/              # 断点续传清单 download-resume.json
└── tasks_state.json        # 重启后用于重试的任务记录
```

---

## 项目结构

```text
CraftShelf/
├── .github/workflows/
│   ├── windows.yml                    # Windows 构建、签名与发布
│   ├── cross-platform.yml             # Linux 与 macOS 构建和测试
│   └── security.yml                   # 持续安全扫描与依赖审计
├── docs/
│   ├── code-signing-policy.md         # 构建溯源、代码签名现状与零遥测隐私策略
│   ├── configuration.md               # 三层配置解耦、本地环境与 CI/CD 完整指南
│   └── superpowers/                   # 特性技术规格与实施计划归档
├── LICENSE                            # MIT 开源许可证
├── README.md                          # 中文项目文档（本文档）
├── README_EN.md                       # 英文项目文档
├── ROADMAP.md                         # 演进路线图
├── SECURITY.md                        # 漏洞报告、密钥轮换与审计范围
├── scripts/
│   ├── common.ps1                     # 工具链探测（MSVC / Windows SDK / Rust）与环境加载
│   ├── dev.ps1                        # 本地开发热重载入口
│   ├── build.ps1                      # 发布编译入口（支持 -Bundle / -Portable）
│   ├── bump-version.ps1               # 一键升版（支持 -DryRun / -Commit / -Tag / -Push）
│   ├── bump-version.mjs               # 5 文件原子版本同步核心（UTF-8 无 BOM + 失败回滚）
│   ├── check-ci-release-trigger.mjs   # CI 预发布版（ci-v* / ci-latest）发布触发判定
│   ├── prune-ci-releases.mjs          # 自动滚动保留最近 10 个历史 ci-v* 预发布版及清理过期标签
│   ├── check-version.ps1              # 多文件与发布标签版本号及 Cargo --locked 一致性校验
│   ├── generate-sbom.mjs              # 从 npm 与 Cargo 锁文件生成 CycloneDX 1.5 清单
│   ├── generate-updater-keypair.mjs   # Ed25519 自动更新签名密钥对生成工具
│   ├── generate-changelog.mjs         # 基于 Conventional Commits 自动生成分组更新日志
│   ├── generate-update-manifest.mjs   # 生成并自验签 update-manifest.json
│   ├── package-portable.ps1           # 白名单纯净便携包打包与 ZIP 二次校验
│   └── .env.local.ps1.example         # 本地可选编译配置模板（不入库真实凭据）
├── src/                               # React 19 + TypeScript + Tailwind CSS v4 前端
│   ├── api/                           # Tauri IPC 类型安全调用封装
│   ├── components/
│   │   ├── layout/                    # PageHeader 等共享布局原语
│   │   ├── modals/                    # 批量安装、设置中心、版本/Java 安装、导入导出等弹窗
│   │   ├── onboarding/                # 首次配置向导与功能导览
│   │   ├── settings/                  # 设置页复用表单组件
│   │   ├── ui/                        # ActionMenu、ContextMenu、Tooltip 等基础原语
│   │   ├── TaskCenterDrawer.tsx       # 任务进度、操作与失败项重试
│   │   └── *View.tsx                  # 资源市场、游戏版本、模组库、运行环境与预设工作区
│   ├── config/                        # Java 推荐配置与导览步骤
│   ├── hooks/                         # 自定义 React Hooks
│   ├── i18n/                          # 中英文翻译与语言切换
│   ├── store/                         # Zustand 全局状态管理
│   │   └── useTaskStore.ts            # 任务状态、日志与失败下载记录
│   ├── types/                         # 前后端 TypeScript 类型契约
│   └── utils/                         # 格式化与通用工具
└── src-tauri/                         # Tauri v2 + Rust 后端
    ├── capabilities/                  # Tauri v2 最小化权限声明
    ├── deny.toml                      # cargo-deny 安全公告与依赖来源策略
    ├── icons/                         # 应用图标资源
    └── src/
        ├── commands/                  # Tauri IPC 命令层（20 个 Rust 文件，含 mod.rs 和 19 个业务模块）
        ├── core/                      # 下载调度、任务管理、镜像路由、安装、启动与诊断等
        ├── db/                        # SQLite (WAL) Schema 与查询层
        ├── error.rs                   # 统一结构化错误类型
        ├── models.rs                  # 前后端共享序列化模型
        └── tests.rs                   # 后端单元测试
```

---

## 本地开发与构建

### 环境要求（Windows x64）
- **Node.js 22+**（含 `npm`）
- **Rust stable** 工具链（建议通过 `rustup` 安装）
- **Visual Studio 2022 Build Tools**（勾选「使用 C++ 的桌面开发」与 Windows 10/11 SDK）
- **PowerShell 7+**（`pwsh`）

### 安装依赖与可选本地配置

```powershell
# 1. 安装前端依赖
npm ci

# 2. （可选）复制本地编译期配置模板（已被 .gitignore 忽略，留空即可离线开发与构建）
Copy-Item scripts/.env.local.ps1.example scripts/.env.local.ps1
```

> 详细的三层配置解耦、微软登录编译开关以及 GitHub Actions Secrets/Variables 说明，请查阅 [docs/configuration.md](docs/configuration.md)。

### 常用开发与构建命令

```powershell
# 开发模式热重载（自动探测 MSVC / Windows SDK 并启动 Vite + Tauri）
pwsh -File scripts/dev.ps1

# 前端类型检查、生产构建与测试
npm run build
npm test

# 加载 Windows 构建环境，执行 Clippy 和 Rust 单元测试
. ./scripts/common.ps1
Initialize-CraftShelfBuildEnv
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets
cargo test --manifest-path src-tauri/Cargo.toml --locked

# 仅编译 Release 可执行文件（快速构建，不打包安装包）
pwsh -File scripts/build.ps1

# 编译并生成白名单纯净便携 ZIP（输出至 dist-portable/）
pwsh -File scripts/build.ps1 -Portable

# 生成 Windows NSIS 安装包（输出至 src-tauri/target/release/bundle/nsis/）
pwsh -File scripts/build.ps1 -Bundle -Bundles nsis
```

---

## 版本升级与 CI/CD 发布

CraftShelf 提供零依赖的一键版本管理脚本，可原子同步更新全部 5 个版本声明文件（`package.json`、`package-lock.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`），并在失败时自动回滚：

```powershell
# 预览目标版本、5 个待改文件与基于 Commit 生成的更新日志（不写入任何文件）
pwsh -File scripts/bump-version.ps1 minor -DryRun

# 校验当前仓库版本号一致性与 Cargo --locked 状态
pwsh -File scripts/check-version.ps1

# 升版、提交版本变更并创建附注标签（支持 patch / minor / major / 具体 SemVer）
pwsh -File scripts/bump-version.ps1 minor -Commit -Tag

# 升版、提交、打标签并推送至 origin（自动触发 GitHub Actions 构建与发布）
pwsh -File scripts/bump-version.ps1 minor -Push
```

在 `master` 上，Windows 与跨平台工作流先校验版本、审计依赖、构建前端并运行 `npm test`。`npm audit --omit=dev --audit-level=high` 或 `cargo audit` 失败会阻断构建。通过后，Rust 检查（格式、Clippy 和测试）与 Tauri 构建并行执行。发行包使用 ThinLTO，`--no-bundle` 快速编译检查关闭 LTO。

- **[Windows 构建与发布](.github/workflows/windows.yml)** 在 PR、推送到 `master` 或 `main`、推送 `v*` 标签及手动触发时运行。PR 跳过打包与签名。标签推送发布正式版；符合条件的分支推送或手动启用 CI 发布时，会发布独立的不可变预发布版 `ci-v<版本号>`（自动滚动保留最近 10 个便于回退），并将 `ci-latest` 更新为仅承载签名清单的自动更新指针。正式版与每个 `ci-v*` 预发布均包含 NSIS 安装包、便携 ZIP、CycloneDX 1.5 依赖清单（SBOM）、已签名的更新清单和 `SHA256SUMS.txt`。
- **[跨平台 CI](.github/workflows/cross-platform.yml)** 在 PR、推送 `v*` 标签或手动触发时验证 Linux x64 和 macOS Apple Silicon。标签构建和手动启用打包时上传 Linux DEB 与 AppImage 产物。macOS 因缺少 `icon.icns` 使用 `--no-bundle` 验证编译。
- **[持续安全扫描](.github/workflows/security.yml)** 由面向 `master` 或 `main` 的推送和 PR 触发，也可手动或定时运行。每日运行 npm 与 RustSec 审计、OSV-Scanner 和 [cargo-deny](src-tauri/deny.toml) 安全公告与依赖来源检查。每周用 CodeQL 对 JavaScript/TypeScript 和 Rust 做静态安全分析（SAST），用 zizmor 审计 GitHub Actions。PR 还会检查依赖变更。

---

## 安全与隐私

- **零遥测与本地优先**：CraftShelf 不收集任何遥测、统计、崩溃报告或广告标识，不运营任何自有后端服务器；所有模组库、预设和数据库完全保存在你的本地设备上。
- **最小化外网连接**：仅在你主动发起搜索、安装、更新检测或开启对应功能时访问必要的第三方源（Modrinth、CurseForge、Minecraft、Maven 与 Java 官方源及镜像（含可达性探测）、所选外置认证服务器、Authlib-Injector 下载源、可选微软官方登录、GitHub Releases 或你配置的加速镜像）。
- **本地凭证保护** CurseForge API Key、微软 OAuth 与外置登录令牌由 Windows DPAPI、macOS 钥匙串或 Linux Secret Service 保护。系统凭证服务不可用时拒绝明文存储。
- **安全问题** 请按[安全政策](SECURITY.md)私下报告漏洞。第三方镜像、退出方式与更新验签详见[签名与隐私政策](docs/code-signing-policy.md)。

---

## 开源许可

本项目基于 [MIT License](LICENSE) 开源发布。欢迎通过 Issue 反馈问题或提交 Pull Request 共同完善 CraftShelf。
