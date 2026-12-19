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
| **运行时用户配置** | CurseForge API Key | 用户在应用内填写，Windows 上通过 DPAPI (`CryptProtectData`) 加密存入 SQLite，前端仅感知 `hasCurseforgeApiKey` 布尔状态 | 否 |
| **运行时用户配置** | 微软账号刷新令牌 / MC 访问令牌 | Windows 上通过 DPAPI 加密存入 SQLite | 否 |
| **便携模式指针** | `craftshelf_data_dir.txt`（内容为 `PORTABLE`） | 便携打包脚本生成，首次启动在同目录创建 `CraftShelfData/` | 否 |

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

# 一键升级版本号（预览不改文件 / 仅更新 5 个版本文件 / 自动提交并打标签）
pwsh -File scripts/bump-version.ps1 patch -DryRun
pwsh -File scripts/bump-version.ps1 0.2.0
pwsh -File scripts/bump-version.ps1 minor -Commit -Tag

# 仅编译 release 可执行文件（快速构建）
pwsh -File scripts/build.ps1

# 编译并生成纯净白名单便携压缩包（dist-portable/CraftShelf-Portable-v<ver>-win-x64.zip）
pwsh -File scripts/build.ps1 -Portable

# 生成 Windows NSIS 安装包
pwsh -File scripts/build.ps1 -Bundle -Bundles nsis
```

> `scripts/package-portable.ps1` 始终在独立临时目录中以白名单方式组装便携包，并在压缩后二次校验 ZIP 条目，彻底杜绝运行态数据库（`.db` / `-wal` / `-shm`）或本地 `.minecraft` 混入发行包。

## 4. GitHub Actions CI/CD 配置

工作流定义位于 `.github/workflows/windows.yml`：

- **Push / Pull Request**：自动执行版本号一致性校验、`npm ci`、`npm run build`、`cargo clippy`、`cargo test --locked` 与 Tauri 无安装包编译验证。
- **手动触发（`workflow_dispatch`）**：额外构建 Windows NSIS 安装包、纯净 Portable ZIP、中文更新日志、`update-manifest.json`（若未配置 `CRAFTSHELF_UPDATER_PRIVATE_KEY` 则自动加 `--allow-unsigned` 仅作演练）及 `SHA256SUMS.txt` 并上传 Actions Artifacts。
- **发布标签（`v*`，如 `v0.1.0`）**：通过 `fetch-depth: 0` 拉取完整提交历史，校验 tag 与 `package.json` / `Cargo.toml` / `tauri.conf.json` 一致后，自动生成中文分组 Changelog 与 Ed25519 签名的 `update-manifest.json`（强制要求配置私钥，缺失即阻断），经由独立权限隔离的 `publish` job 校验 `SHA256SUMS.txt` 并以生成的 `release-notes.md` 创建 GitHub Release。

### 仓库配置（Settings → Secrets and variables → Actions）

| 名称 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `CRAFTSHELF_UPDATER_PRIVATE_KEY` | Secret | 标签发版必填 | Ed25519 PKCS#8 PEM 私钥（支持原始多行 PEM 或单行 Base64 编码 PEM），用于签名 `update-manifest.json`。推送 `v*` 标签若未配置将直接阻断发版；手动 `workflow_dispatch` 未配置时允许生成无签名演练清单 |
| `CRAFTSHELF_UPDATER_PUBLIC_KEY` | Variable 或 Secret | 否 | 可选覆盖编译期内置的 44 字符 Base64 Ed25519 验签公钥（通常仅 Fork 仓库更换密钥对时需要设置；配置后 `generate-update-manifest.mjs` 也会强制校验私钥与该公钥一致） |
| `CRAFTSHELF_UPDATER_REPO` | Variable | 否 | 可选覆盖自动更新监听的 GitHub 仓库（格式 `owner/repo`，默认 `demogest/CraftShelf`） |
| `CRAFTSHELF_MS_CLIENT_ID` | Secret 或 Variable | 否 | 已通过 Mojang 审批的 Azure 应用 Client ID（标准 UUID）。留空时自动降级为离线构建；若填写了非空但格式非法的字符串，CI 会立即阻断报错 |
| `CRAFTSHELF_MS_AUTH_ENABLED` | Variable | 否 | 设为 `true` 开启微软正版登录（当 `CRAFTSHELF_MS_CLIENT_ID` 为空时工作流会自动强制回落为 `false`） |

## 5. 应用内自动更新密钥与发布脚本

CraftShelf 自动更新使用**单文件原子签名清单 `update-manifest.json`（Ed25519 签名 + SHA-256 强校验）**，相关零依赖 Node.js 22 与 PowerShell 发布脚本均位于 `scripts/`：

0. **一键升级版本号并准备发版（`scripts/bump-version.ps1` / `scripts/bump-version.mjs`）**：
   ```powershell
   # 预览即将变更的版本号、5 个目标文件以及基于 Commit 生成的中文 Changelog（不改任何文件）
   pwsh -File scripts/bump-version.ps1 patch -DryRun

   # 升级版本号（支持 patch / minor / major / 0.2.0 / v0.2.0-beta.1），自动校验一致性与 Cargo --locked
   pwsh -File scripts/bump-version.ps1 0.2.0

   # 升级后仅暂存并提交 5 个版本文件，同时创建附注标签 v0.2.0（写文件前自动检测标签冲突）
   pwsh -File scripts/bump-version.ps1 0.2.0 -Commit -Tag

   # 一并推送当前分支与标签到 origin 触发 CI 自动发版（仅在显式传入 -Push 时推送）
   pwsh -File scripts/bump-version.ps1 0.2.0 -Push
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
   node scripts/generate-changelog.mjs --version 0.2.0 --json-out tmp/changelog.json --md-out tmp/release-notes.md
   ```
   - 未传 `--from <tag>` 时自动通过 `git describe --tags --abbrev=0 --match "v*" "<to>^"` 探测上一个发布标签（首次发版则收集全部可达非合并提交），按 Conventional Commits 规则输出结构化 JSON（供应用内更新弹窗展示）与 Markdown（供 GitHub Release 页面使用）。

3. **生成并签名 `update-manifest.json`**：
   ```powershell
   node scripts/generate-update-manifest.mjs `
     --version 0.2.0 `
     --tag v0.2.0 `
     --nsis-file path/to/CraftShelf_0.2.0_x64-setup.exe `
     --portable-file path/to/CraftShelf-Portable-v0.2.0-win-x64.zip `
     --changelog-json tmp/changelog.json `
     --private-key-file scripts/.updater-private-key.pem `
     --out tmp/update-manifest.json
   ```
   - 脚本会计算两个发行产物的真实字节大小与 SHA-256，序列化 `payload` 并使用 Ed25519 私钥签名生成 `{ schemaVersion: 1, payload, signature }` 原子信封，同时立即使用派生公钥（及可选 `CRAFTSHELF_UPDATER_PUBLIC_KEY`）执行自验签。
