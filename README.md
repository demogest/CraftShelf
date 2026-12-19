# CraftShelf — 我的世界（Minecraft）原生本地 Mod 管理器

基于 **Tauri v2 + Rust 并发内核（Rayon）+ SQLite (WAL) + CAS 内容寻址去重仓库 + React 19 / Tailwind CSS v4** 构建的轻量级原生桌面 Minecraft 本地模组管理器。

## 核心特性

- **在线资源市场（CurseForge + Modrinth 聚合一体）**：支持模组、光影包、材质包聚合搜索与下载，内置 100+ 热门模组中文搜索智能联想与 MC 百科直达；支持按目标预设或游戏版本自动匹配 MC 版本/加载器、自动解析并批量安装必需前置依赖、下载后自动入库并可选即时同步游戏目录，以及基于 Modrinth SHA-512 的预设一键检查更新。
- **运行环境与启动器自动识别**：自动探测本机全部 Java 运行时（`JAVA_HOME` / `PATH` / 注册表 / 厂商目录 / PCL2 内置）、系统内存建议与 MC-Java 兼容性诊断；自动发现 **PCL2、HMCL、官方 `.minecraft`、PrismLauncher / MultiMC、Modrinth App** 多游戏根目录。
- **游戏版本与额外插件管理**：深度解析已安装游戏版本与组件栈（**Forge / NeoForge / Fabric / Quilt / OptiFine / LiteLoader**）、版本隔离与资源计数；内置 **BMCLAPI 国内加速镜像 / 官方源** 切换，支持在线新建版本、为已有版本安装/升级/移除加载器与 OptiFine（含离线本地 `.jar` 安装包附加），并与 Mod 预设一键联动。
- **多加载器 `.jar` 元数据并行解析**：支持 Fabric、Quilt、NeoForge、Forge 1.13+（自动解析 `${file.jarVersion}`）、旧版 Forge (`mcmod.info`) 及无清单文件兜底；自动提取 Mod 原生图标并通过 `modicon://` 协议零拷贝展示。
- **多预设构建与无损切换**：中央 CAS 仓库按 SHA-256 自动去重存储，多个预设共享同一模组不占双倍空间；切换前展示精准差异预览，同盘优先 NTFS 硬链接秒级同步，并自动保护收入用户手动放入游戏目录的未收录 `.jar`。
- **完整预设打包导出与分享**：支持流式导出 `.mcpreset.zip`（含 `mods/*.jar`、`manifest.json` 校验清单与中文 `README.txt`），拖入窗口即可预览复用率并一键还原；亦支持一键复制 Markdown / 纯文本模组清单。
- **智能体检**：自动检测同预设重复 `modId`、加载器与预设不匹配及缺失前置依赖。
- **现代双主题桌面体验**：支持暗黑曜石与浅色白桦双主题、卡片/列表双视图、原生窗口拖拽导入与自动探测常见 Minecraft 目录。

## 快速运行与构建

- **直接运行已编译原生程序**：双击 `src-tauri\target\release\craftshelf.exe`
- **开发模式热重载**：`pwsh -File scripts/dev.ps1`
- **重新编译发布版**：`pwsh -File scripts/build.ps1`
- **运行前端构建检查**：`npm run build`
