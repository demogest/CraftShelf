# CraftShelf — 我的世界（Minecraft）原生本地 Mod 管理器

基于 **Tauri v2 + Rust 并发内核（Rayon）+ SQLite (WAL) + CAS 内容寻址去重仓库 + React 19 / Tailwind CSS v4** 构建的轻量级原生桌面 Minecraft 本地模组管理器（当前主要支持 **Windows x64**）。

## 核心特性

- **应用内自动更新与国内加速镜像**：支持启动静默检测、标题栏新版本提示、基于 Git Commit 自动生成的中文分组更新日志展示与流式进度下载（支持随时取消与运行中游戏保护）；内置「自动加速（公益镜像优先 + 官方回退）」「GitHub 官方直连」「自定义加速镜像站（支持前缀与 `{url}` / `{path}` 模板及实时测速）」三种策略；统一覆盖 **Windows NSIS 安装版**与**便携版原地无损替换**（保留 `CraftShelfData/` 与 `craftshelf_data_dir.txt`，失败自动回滚），所有更新清单均强制执行 **Ed25519 数字签名 + SHA-256** 双重防篡改校验。
- **在线资源市场（CurseForge + Modrinth 聚合一体）**：支持模组、光影包、材质包聚合搜索与下载，内置 100+ 热门模组中文搜索智能联想与 MC 百科直达；支持按目标预设或游戏版本自动匹配 MC 版本/加载器、自动解析并批量安装必需前置依赖、下载后自动入库并可选即时同步游戏目录，以及基于 Modrinth SHA-512 的预设一键检查更新。CurseForge API Key 在本地采用 Windows DPAPI 加密存储，前端不暴露明文。
- **运行环境与启动器自动识别**：自动探测本机全部 Java 运行时（`JAVA_HOME` / `PATH` / 注册表 / 厂商目录 / PCL2 内置）、系统内存建议与 MC-Java 兼容性诊断；支持内置 Java 运行时自动下载与托管安装；自动发现 **PCL2、HMCL、官方 `.minecraft`、PrismLauncher / MultiMC、Modrinth App** 多游戏根目录。
- **游戏版本与额外插件管理**：深度解析已安装游戏版本与组件栈（**Forge / NeoForge / Fabric / Quilt / OptiFine / LiteLoader**）、版本隔离与资源计数；内置 **BMCLAPI 国内加速镜像 / 官方源** 切换，支持在线新建版本、为已有版本安装/升级/移除加载器与 OptiFine（含离线本地 `.jar` 安装包附加），并与 Mod 预设一键联动。
- **多加载器 `.jar` 元数据并行解析**：支持 Fabric、Quilt、NeoForge、Forge 1.13+（自动解析 `${file.jarVersion}`）、旧版 Forge (`mcmod.info`) 及无清单文件兜底；自动提取 Mod 原生图标并通过 `modicon://` 协议零拷贝展示。
- **多预设构建与无损切换**：中央 CAS 仓库按 SHA-256 自动去重存储，多个预设共享同一模组不占双倍空间；切换前展示精准差异预览，同盘优先 NTFS 硬链接秒级同步，并自动保护收入用户手动放入游戏目录的未收录 `.jar`。
- **完整预设打包导出与分享**：支持流式导出 `.mcpreset.zip`（含 `mods/*.jar`、`manifest.json` 校验清单与中文 `README.txt`），拖入窗口即可预览复用率并一键还原；亦支持一键复制 Markdown / 纯文本模组清单。
- **智能体检与现代双主题**：自动检测同预设重复 `modId`、加载器与预设不匹配及缺失前置依赖；支持暗黑曜石与浅色白桦双主题、卡片/列表双视图、原生窗口拖拽导入与分步引导。

## 项目结构

```text
CraftShelf/
├── .github/
│   └── workflows/windows.yml     # Windows CI 门禁与 Tag 自动构建发布流水线
├── docs/
│   ├── code-signing-policy.md    # SignPath Foundation 开源代码签名与隐私策略
│   ├── configuration.md          # 配置解耦、本地环境与 CI/CD 说明
│   └── superpowers/              # 特性设计规格与实施计划
├── LICENSE                       # MIT 开源许可证
├── scripts/
│   ├── common.ps1                     # 公共工具链探测与本地环境加载
│   ├── dev.ps1                        # 本地开发热重载入口
│   ├── build.ps1                      # 发布编译入口（支持 -Bundle / -Portable）
│   ├── bump-version.ps1               # 一键升级版本号（支持 -DryRun / -Commit / -Tag / -Push）
│   ├── bump-version.mjs               # 多文件版本更新核心脚本（UTF-8 无 BOM + 失败回滚）
│   ├── check-version.ps1              # 多文件与发布标签版本号一致性校验
│   ├── generate-updater-keypair.mjs   # Ed25519 自动更新签名密钥对生成
│   ├── generate-changelog.mjs         # 基于 Conventional Commits 生成中文更新日志
│   ├── generate-update-manifest.mjs   # 生成并签名 update-manifest.json
│   ├── package-portable.ps1           # 白名单纯净便携包打包与 ZIP 校验
│   └── .env.local.ps1.example         # 本地可选编译配置模板（不入库真实覆盖）
├── src/                          # React 19 + TypeScript + Tailwind CSS v4 前端
│   ├── api/                      # Tauri IPC 调用封装
│   ├── components/               # 视图、弹窗与引导组件
│   ├── config/                   # 静态前端配置
│   ├── hooks/                    # 自定义 Hooks
│   ├── store/                    # Zustand 全局状态
│   └── types/                    # TypeScript 契约类型
└── src-tauri/                    # Tauri v2 + Rust 后端
    ├── capabilities/             # Tauri 权限声明
    ├── icons/                    # 应用图标资源
    └── src/
        ├── commands/             # Tauri IPC 命令适配层
        ├── core/                 # 核心业务（配置/加密/市场/安装/启动/存储）
        ├── db/                   # SQLite (WAL) 数据访问层
        ├── models.rs             # 前后端共享数据模型
        └── tests.rs              # 后端单元测试
```

## 快速运行与构建

### 环境要求（Windows x64）

- **Node.js 22+** 与 **Rust stable** 工具链
- **Visual Studio 2022 Build Tools**（勾选「使用 C++ 的桌面开发」与 Windows 10/11 SDK）

### 本地配置（可选）

如需在本地覆盖微软登录编译期开关或指定工具链路径，可复制模板文件（已被 `.gitignore` 忽略，留空即可离线构建）：

```powershell
Copy-Item scripts/.env.local.ps1.example scripts/.env.local.ps1
```

详细配置分层与 GitHub Actions Secrets/Variables 说明见 [docs/configuration.md](docs/configuration.md)。

### 常用命令

- **开发模式热重载**：`pwsh -File scripts/dev.ps1`
- **仅前端类型检查与构建**：`npm run build`
- **一键升级版本号（预览 / 提交打标签 / 推送触发 CI 发布）**：
  - 预览变更与 Commit 更新日志：`pwsh -File scripts/bump-version.ps1 minor -DryRun`
  - 升版并本地提交打标签：`pwsh -File scripts/bump-version.ps1 minor -Tag`
  - 升版、提交、打标签并推送触发自动发版：`pwsh -File scripts/bump-version.ps1 minor -Push`
- **校验版本号一致性**：`pwsh -File scripts/check-version.ps1`
- **编译发布版可执行文件**：`pwsh -File scripts/build.ps1`
- **编译并生成纯净便携 ZIP**：`pwsh -File scripts/build.ps1 -Portable`
- **生成 Windows NSIS 安装包**：`pwsh -File scripts/build.ps1 -Bundle`

## 开源许可与代码签名

- **开源许可证**：本项目采用 [MIT License](LICENSE) 开源发布。
- **代码签名与隐私策略**：详见 [docs/code-signing-policy.md](docs/code-signing-policy.md)。
  > Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).
- **Windows SmartScreen 提示说明**：在 SignPath Foundation 开源代码签名审核通过并正式启用前，首次运行从 GitHub Releases 下载的安装包或便携版时，Windows Defender SmartScreen 可能会弹出「Windows 已保护你的电脑」未知发布者提示。你可以在展开「更多信息」确认文件来源后选择「仍要运行」，并可随时通过发布页附带的 `SHA256SUMS.txt` 与应用内 Ed25519 签名清单核验二进制完整性。
