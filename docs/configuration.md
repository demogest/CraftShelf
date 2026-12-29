# 配置解耦与 CI/CD 构建说明

CraftShelf 采用**编译期构建配置 / 运行时用户配置 / 本地开发工具链配置**三层分离设计，确保公开仓库不含任何本机路径、运行态数据库或个人密钥。

## 1. 配置分层

| 层级 | 配置项 | 来源 | 是否入库 |
|---|---|---|---|
| **编译期构建配置** | `CRAFTSHELF_MS_AUTH_ENABLED` | 本地 `scripts/.env.local.ps1` 或 GitHub Actions Variables | 否（默认 `false`） |
| **编译期构建配置** | `CRAFTSHELF_MS_CLIENT_ID` | 本地 `scripts/.env.local.ps1` 或 GitHub Actions Secrets/Variables | 否（空时自动降级为离线构建） |
| **编译期构建配置** | `CRAFTSHELF_UPDATER_PUBLIC_KEY` | 可选覆盖内置 Ed25519 验签公钥（44 字符 Base64），用于开源 Fork 或测试密钥 | 否（官方默认公钥内置于 `updater_config.rs`） |
| **编译期构建配置** | `CRAFTSHELF_UPDATER_REPO` | 可选覆盖自动更新 GitHub 仓库（`owner/repo`），默认 `demogest/CraftShelf` | 否 |
| **CI 发版签名密钥** | `CRAFTSHELF_UPDATER_PRIVATE_KEY` | 本地 `scripts/.updater-private-key.pem`（已忽略）或 GitHub Actions Secret | **绝不入库** |
| **本地工具链覆盖** | `CRAFTSHELF_MSVC_ROOT` / `CRAFTSHELF_WINDOWS_SDK_VERSION` / `CRAFTSHELF_XWIN_ROOT` | 自动探测（`vswhere` / Windows Kits），必要时在 `scripts/.env.local.ps1` 覆盖 | 否 |
| **运行时用户配置** | 自动更新偏好与加速镜像配置 | 用户在设置页配置（自动检测、内置/官方/自定义镜像、忽略版本），明文存入 SQLite `settings` 表 | 否 |
| **运行时用户配置** | CurseForge API Key | 用户在应用内填写，由 Windows DPAPI、macOS Keychain 或 Linux Secret Service 保护。前端通过 `hasCurseforgeApiKey` 判断是否已配置 | 否 |
| **运行时用户配置** | 微软刷新令牌、Minecraft 访问令牌与 Yggdrasil 登录令牌 | 由 Windows DPAPI、macOS Keychain 或 Linux Secret Service 保护 | 否 |
| **便携模式指针** | `craftshelf_data_dir.txt`（内容为 `PORTABLE`） | 便携打包脚本生成，首次启动在同目录创建 `CraftShelfData/` | 否 |

按[凭证保护政策](code-signing-policy.md#3-privacy-policy-and-credential-protection)，Windows 在 SQLite 中保存与当前用户绑定的 DPAPI 密文，macOS 和 Linux 仅保存系统凭证条目的引用。Linux 需要 `secret-tool` 和已解锁的 Secret Service。系统凭证服务不可用时，保存操作会失败，应用拒绝回退到明文存储。

## 2. 本地环境初始化

1. 复制模板文件创建本地覆盖配置（已被 `.gitignore` 忽略）：

```powershell
Copy-Item scripts/.env.local.ps1.example scripts/.env.local.ps1
```

2. 按需编辑 `scripts/.env.local.ps1`（留空即可正常进行离线模式开发和构建）。
3. **禁止**将个人 CurseForge API Key、OAuth Client Secret 或用户数据库写入环境文件或提交至 Git。

## 3. 本地构建与纯净便携打包

```powershell
# 开发模式热重载
pwsh -File scripts/dev.ps1

# 校验多文件版本号一致性
pwsh -File scripts/check-version.ps1

# 从 1.1.0 升级到 1.2.0（以下命令按需选用）
pwsh -File scripts/bump-version.ps1 minor -DryRun      # 仅预览
pwsh -File scripts/bump-version.ps1 1.2.0              # 仅更新 5 个版本文件
pwsh -File scripts/bump-version.ps1 minor -Commit -Tag # 升版、提交并创建标签

# 仅编译 release 可执行文件（快速构建）
pwsh -File scripts/build.ps1

# 编译并生成纯净白名单便携压缩包（dist-portable/CraftShelf-Portable-v<ver>-win-x64.zip）
pwsh -File scripts/build.ps1 -Portable

# 生成 Windows NSIS 安装包
pwsh -File scripts/build.ps1 -Bundle -Bundles nsis
```

> `scripts/package-portable.ps1` 始终在独立临时目录中以白名单方式组装便携包，并在压缩后二次校验 ZIP 条目，彻底杜绝运行态数据库（`.db` / `-wal` / `-shm`）或本地 `.minecraft` 混入发行包。

## 4. GitHub Actions CI/CD 配置

`master` 上的 Windows 和跨平台工作流先在 Ubuntu 上校验版本、运行 `npm ci`、`npm audit --omit=dev --audit-level=high`、`cargo audit`、`npm run build` 和 `npm test`。通过后，Rust 检查（格式、Clippy、`cargo test --locked`）与 Tauri 构建并行运行。发行包采用 [ThinLTO](../src-tauri/Cargo.toml)（8 个代码生成单元），`--no-bundle` 快速验证关闭 LTO（16 个代码生成单元）。

### [Windows 构建与发布](../.github/workflows/windows.yml)

| 触发条件 | 构建与发布行为 |
|---|---|
| Pull Request | 仅验证，跳过打包、签名与发布。 |
| 推送到 `master` 或 `main` | [触发脚本](../scripts/check-ci-release-trigger.mjs) 判定是否发布 CI 预发布版（独立 `ci-v*` 预发布 + `ci-latest` 指针）。未触发发布且同一提交已有 `v*` 标签时，跳过重复的 Windows 检查与构建。 |
| 推送 `v*` 标签（如 `v1.1.0`） | 拉取完整历史，用 `check-version.ps1 -ExpectedTag` 校验标签与仓库版本，随后构建并发布正式版。 |
| 手动运行 `workflow_dispatch` | `package_release_assets` 默认开启，生成并上传 Actions 产物。`publish_ci_release` 默认关闭，开启后会打包并发布独立 `ci-v*` 预发布版及更新 `ci-latest` 指针。两项均关闭时仅验证。 |

打包时，`build` 生成 NSIS 安装包，`sign-and-package` 等待构建和 Rust 检查通过后，打包便携 ZIP，生成 CycloneDX 1.5 SBOM、中文更新日志、`update-manifest.json` 与 `SHA256SUMS.txt`。正式版和 CI 预发布版均要求用 Ed25519 签署更新清单（CI 通道清单指向对应的 `ci-v<ci_version>` 标签）。只有手动打包且不发布时，缺少私钥才会自动添加 `--allow-unsigned`。

`publish` 和 `publish-ci` 分别负责正式版与 CI 预发布版，发布前均验证 `SHA256SUMS.txt`。`publish-ci` 会先发布不可变的 `ci-v<ci_version>` 预发布（包含安装包、便携 ZIP、SBOM、签名清单与校验和），再将 `ci-latest` 更新为仅承载 `update-manifest.json` 的轻量自动更新通道指针，最后运行 [prune-ci-releases.mjs](../scripts/prune-ci-releases.mjs) 自动滚动保留最近 10 个历史 CI 预发布版本（便于用户按版本回退）并清理更早版本及其 Git 标签。

### [Linux 与 macOS 验证](../.github/workflows/cross-platform.yml)

PR、推送 `v*` 标签或手动运行时，工作流在 Ubuntu 22.04 x64 和 macOS Apple Silicon 上验证构建。Linux 测试使用无头 Secret Service。PR 只验证编译和测试。推送标签或手动启用 `package_bundles`（默认开启）时，工作流与 Windows 流水线一致地透传并校验 `CRAFTSHELF_MS_CLIENT_ID` 与 `CRAFTSHELF_MS_AUTH_ENABLED`，Linux 会上传 DEB 与 AppImage 作为 Actions 产物。macOS 当前缺少 `src-tauri/icons/icon.icns`，自动使用 `--no-bundle`。此工作流不发布 GitHub Release。

### [持续安全扫描](../.github/workflows/security.yml)

推送到 `master` 或 `main`、向这两个分支提交 PR 或手动触发时，工作流会运行以下两组检查。PR 还会审查依赖变更，发现高危及以上漏洞时阻断。定时任务按 UTC 分组运行。

- **每日 03:17** 运行 npm 审计（生产依赖从中危起阻断，全部依赖从高危起阻断）、RustSec `cargo audit` 和 `cargo deny --manifest-path src-tauri/Cargo.toml check advisories sources`。[cargo-deny 策略](../src-tauri/deny.toml) 检查安全公告并拒绝未知注册表及 Git 来源。OSV-Scanner 扫描 npm 与 Cargo 锁文件，上传 SARIF 报告。单纯的停止维护通知仅告警，漏洞会阻断检查。
- **每周一 04:17** 运行 CodeQL SAST，分析 JavaScript/TypeScript 和 Rust，并用 zizmor 审计 GitHub Actions 工作流。

### 仓库配置（Settings → Secrets and variables → Actions）

| 名称 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `CRAFTSHELF_UPDATER_PRIVATE_KEY` | Secret | 正式版与 `ci-latest` 发布必填 | 用于签署 `update-manifest.json` 的 Ed25519 PKCS#8 PEM 私钥，支持原始多行 PEM 或单行 Base64 编码 PEM |
| `CRAFTSHELF_UPDATER_PUBLIC_KEY` | Variable 或 Secret | 否 | 可选覆盖编译期内置的 44 字符 Base64 Ed25519 验签公钥（通常仅 Fork 仓库更换密钥对时需要设置；配置后 `generate-update-manifest.mjs` 也会强制校验私钥与该公钥一致） |
| `CRAFTSHELF_UPDATER_REPO` | Variable | 否 | 可选覆盖自动更新监听的 GitHub 仓库（格式 `owner/repo`，默认 `demogest/CraftShelf`） |
| `CRAFTSHELF_MS_CLIENT_ID` | Secret 或 Variable | 否 | 已通过 Mojang 审批的 Azure 应用 Client ID（标准 UUID）。留空时自动降级为离线构建；若填写了非空但格式非法的字符串，CI 会立即阻断报错 |
| `CRAFTSHELF_MS_AUTH_ENABLED` | Variable | 否 | 设为 `true` 开启微软正版登录（当 `CRAFTSHELF_MS_CLIENT_ID` 为空时工作流会自动强制回落为 `false`） |
| `SIGNPATH_ENABLED` | Variable | 否 | 设为 `true` 启用 SignPath Foundation Windows Authenticode 代码签名（默认未启用，跳过签名步骤不影响构建） |
| `SIGNPATH_API_TOKEN` | Secret | 启用 SignPath 时必填 | SignPath CI User API Token（仅在 `SIGNPATH_ENABLED=true` 时使用） |
| `SIGNPATH_ORGANIZATION_ID` | Variable 或 Secret | 启用 SignPath 时必填 | SignPath Foundation 组织 ID（UUID） |
| `SIGNPATH_PROJECT_SLUG` | Variable | 否 | SignPath 项目 Slug（默认 `craftshelf`） |
| `SIGNPATH_SIGNING_POLICY_SLUG` | Variable | 否 | SignPath 签名策略 Slug（默认 `release-signing`） |

## 5. 应用内自动更新密钥与发布脚本

CraftShelf 自动更新使用**单文件原子签名清单 `update-manifest.json`（Ed25519 签名 + SHA-256 强校验）**，相关零依赖 Node.js 22 与 PowerShell 发布脚本均位于 `scripts/`：

0. **一键升级版本号并准备发版（`scripts/bump-version.ps1` / `scripts/bump-version.mjs`）**。以下命令各自独立，按需选用。
   ```powershell
   # 预览即将变更的版本号、5 个目标文件以及基于 Commit 生成的中文 Changelog（不改任何文件）
   pwsh -File scripts/bump-version.ps1 patch -DryRun

   # 升级版本号（支持 patch / minor / major / 1.2.0 / v1.2.0-beta.1），自动校验一致性与 Cargo --locked
   pwsh -File scripts/bump-version.ps1 1.2.0

   # 升级后仅暂存并提交 5 个版本文件，同时创建附注标签 v1.2.0（写文件前自动检测标签冲突）
   pwsh -File scripts/bump-version.ps1 1.2.0 -Commit -Tag

   # 一并推送当前分支与标签到 origin 触发 CI 自动发版（仅在显式传入 -Push 时推送）
   pwsh -File scripts/bump-version.ps1 1.2.0 -Push
   ```
   - 原子同步更新 `package.json`、`package-lock.json`（根与 `packages[""]`）、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`（仅 `[package]`）及 `src-tauri/Cargo.lock`（仅本地 `craftshelf` 包），保持 UTF-8 无 BOM 与原始换行符；写入后自动执行 `scripts/check-version.ps1`，任何步骤失败均自动回滚全部文件。
   - 默认拒绝非法、相同或降级的 SemVer 版本（确需降级或重写同版本时可显式加 `-Force`）。
   - 开关联动规则：`-Tag` 自动启用 `-Commit`；`-Push` 自动启用 `-Commit` 与 `-Tag`。

1. **生成 Ed25519 公私钥对**：
   ```powershell
   node scripts/generate-updater-keypair.mjs
   ```
   - 私钥自动写入被 `.gitignore` 忽略的 `scripts/.updater-private-key.pem`（若已存在默认拒绝覆盖，需轮换时传 `--force`）。
   - 终端会输出 44 字符 Base64 原始 32 字节**公钥**，可安全写入 `src-tauri/src/core/updater_config.rs` 的 `DEFAULT_UPDATER_PUBLIC_KEY` 或通过 `CRAFTSHELF_UPDATER_PUBLIC_KEY` 覆盖。
   - **安全要求**：切勿提交 `scripts/.updater-private-key.pem` 或任何 `*.updater-key.pem` 文件，也不要将其写入 `scripts/.env.local.ps1`；正式发版前仅需把私钥内容配置到 GitHub Actions Secret `CRAFTSHELF_UPDATER_PRIVATE_KEY`。

2. **从 Git Commit 自动生成中文分组 Changelog**：
   ```powershell
   node scripts/generate-changelog.mjs --version 1.2.0 --json-out tmp/changelog.json --md-out tmp/release-notes.md
   ```
   - 未传 `--from <tag>` 时默认查询 GitHub Releases API，自动定位最近一个已发布的正式 Release 标签（跳过草稿、预发布及构建失败未发版的本地 tag；离线或 API 不可达时回退到本地 `v*` 标签，首次发版则收集全部可达非合并提交）。
   - 自动过滤 `ci`、`chore`、`docs`、`style`、`test`、`build`、`merge` 以及仅涉及内部 scope（如 `fix(tests)`、`perf(ci)`）的提交（破坏性变更除外），输出面向用户的结构化 JSON（供应用内更新弹窗展示）与 Markdown（供 GitHub Release 页面使用）。

3. **生成并签名 `update-manifest.json`**：
   ```powershell
   node scripts/generate-update-manifest.mjs `
     --version 1.2.0 `
     --tag v1.2.0 `
     --nsis-file path/to/CraftShelf_1.2.0_x64-setup.exe `
     --portable-file path/to/CraftShelf-Portable-v1.2.0-win-x64.zip `
     --changelog-json tmp/changelog.json `
     --private-key-file scripts/.updater-private-key.pem `
     --out tmp/update-manifest.json
   ```
   - 脚本会计算两个发行产物的真实字节大小与 SHA-256，序列化 `payload` 并使用 Ed25519 私钥签名生成 `{ schemaVersion: 1, payload, signature }` 原子信封，同时立即使用派生公钥（及可选 `CRAFTSHELF_UPDATER_PUBLIC_KEY`）执行自验签。

## 6. SignPath Foundation 免费开源代码签名配置

SignPath Foundation 上次未批准申请，当前 Windows 发行包没有 Authenticode 签名。[Windows 工作流](../.github/workflows/windows.yml) 保留可选签名步骤，`SIGNPATH_ENABLED` 默认关闭。此开关不影响发布时要求的 Ed25519 更新清单签名。

### 申请前准备清单（提交至 `https://signpath.org/`）

1. **开源许可证**：仓库根目录已包含 OSI 认证的 [MIT License](../LICENSE)，且 `package.json` 与 `src-tauri/Cargo.toml` 均声明为 `MIT`。
2. **代码签名与隐私策略**：[签名政策](code-signing-policy.md) 说明当前签名状态、发布权限、构建来源与零遥测政策。
3. **README 链接**：中英文 README 均提供许可证与签名政策链接。重新申请时按要求核对致谢内容。
4. **公开 CI 构建流水线**：`.github/workflows/windows.yml` 仅在 GitHub 托管的 `windows-latest` 运行器上编译并产出待签名二进制。

### 获批后启用步骤（GitHub Actions）

1. 在 SignPath 控制台配置：
   - **GitHub Actions Connector**：关联 `demogest/CraftShelf` 仓库及 `.github/workflows/windows.yml`。
   - **Project**：创建项目（默认 Slug：`craftshelf`）。
   - **Artifact Configuration**：配置为接收 ZIP 归档（`craftshelf-unsigned-binaries`），对其中的 `craftshelf.exe` 与 `*-setup.exe` 执行 Windows Authenticode 签名并输出已签名归档。
   - **Signing Policy**：创建策略（默认 Slug：`release-signing`）及对应的 CI User 并生成 API Token。
2. 在 GitHub 仓库 `Settings → Secrets and variables → Actions` 配置：
   - Secret `SIGNPATH_API_TOKEN`：填入 SignPath CI User API Token。
   - Variable（或 Secret）`SIGNPATH_ORGANIZATION_ID`：填入 SignPath 组织 ID。
   - （可选）Variable `SIGNPATH_PROJECT_SLUG` / `SIGNPATH_SIGNING_POLICY_SLUG`：若与默认值 `craftshelf` / `release-signing` 不同则按需覆盖。
   - Variable `SIGNPATH_ENABLED`：设为 `true` 开启签名流水线。
3. 开启后，CI 会在 `Build Windows NSIS installer` 之后自动上传待签名二进制、提交 SignPath 签名、校验 Authenticode 签名并覆盖回目标路径，随后打包便携版 ZIP、生成已签名产物的 `update-manifest.json`（SHA-256 与文件大小自动同步）及 `SHA256SUMS.txt`。
