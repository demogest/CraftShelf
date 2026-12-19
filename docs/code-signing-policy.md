# CraftShelf Build Provenance, Code Signing Status & Privacy Policy

> **Current Status**: Official Windows releases are currently **unsigned** (no Windows Authenticode certificate). SignPath Foundation declined CraftShelf's free open-source code signing application due to low project visibility. All releases remain publicly built from source via GitHub Actions with `SHA256SUMS.txt` and Ed25519-signed in-app update manifests (`update-manifest.json`).

## 1. Project & License

- **Software**: CraftShelf (`https://github.com/demogest/CraftShelf`)
- **Open-Source License**: [MIT License](../LICENSE) (OSI-approved)
- **Windows Authenticode Status**: Currently unsigned (SignPath Foundation application declined due to low visibility; optional CI signing steps remain disabled unless `SIGNPATH_ENABLED=true` is configured in the future).

## 2. Team Roles & Governance

CraftShelf enforces clear separation between untrusted contributions and release signing authority:

- **Authors / Contributors**: Any community member may open issues or submit pull requests to the public GitHub repository. Pull requests never have access to signing credentials, release environments, or code-signing triggers.
- **Committers & Reviewers**: `demogest` and designated CraftShelf repository maintainers with write permission on `https://github.com/demogest/CraftShelf`. All code changes are reviewed before merging into the default branch (`master` / `main`).
- **Approvers / Release Managers**: Repository maintainers (`demogest`) exclusively review, tag (`v*`), and trigger official signed releases. Release publishing is additionally protected by the GitHub Actions `release` environment.

## 3. Build Provenance & Signing Scope

All officially signed Windows binaries (`craftshelf.exe` and `CraftShelf_*_x64-setup.exe`) meet the following reproducibility and provenance guarantees:

1. **Automated CI-Only Builds**: Signed artifacts are built exclusively from source on GitHub-hosted Windows runners (`windows-latest`) via [`.github/workflows/windows.yml`](../.github/workflows/windows.yml) — never uploaded from developer workstations.
2. **GitHub Artifact Provenance**: Unsigned binaries are staged directly from the Tauri build output, uploaded as a GitHub Actions workflow artifact, and submitted to SignPath via `signpath/github-action-submit-signing-request@v3` using `github-artifact-id` so SignPath independently verifies the workflow origin.
3. **End-to-End Integrity**: Signed binaries are packaged into the whitelist-only Portable archive (`CraftShelf-Portable-v*-win-x64.zip`), hashed into `SHA256SUMS.txt`, and embedded into the Ed25519-signed `update-manifest.json` before publishing to GitHub Releases.

## 4. Privacy Policy

CraftShelf is a local-first desktop Minecraft mod and instance manager. **This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.**

- **Zero Telemetry & Zero Tracking**: CraftShelf collects **no** telemetry, analytics, crash reports, advertising identifiers, or usage statistics, and operates no first-party backend server.
- **Local-Only Data Storage**: All user libraries, presets, settings, and SQLite databases remain strictly on the user's local machine. Sensitive credentials (such as a user-supplied CurseForge API key or Microsoft OAuth refresh tokens) are encrypted locally via Windows DPAPI (`CryptProtectData`).
- **Explicit External Network Connections**: Network requests are sent only to the following third-party or user-configured services when initiated or enabled by the user:

| Service | Purpose | When Contacted |
|---|---|---|
| **Modrinth** (`api.modrinth.com`, `cdn.modrinth.com`) | Search/download mods, shaders, resource packs, and check mod updates | Only on user-initiated marketplace search, download, or update check |
| **CurseForge** (`api.curseforge.com`, `edge.forgecdn.net`, `media.forgecdn.net`) | Search/download CurseForge resources using the user's own API key | Only when the user configures a CurseForge API key and triggers search/download |
| **Mojang / Loader Metadata & BMCLAPI** (`launchermeta.mojang.com`, `piston-meta.mojang.com`, `libraries.minecraft.net`, `resources.download.minecraft.net`, `bmclapi2.bangbang93.com`, Forge/NeoForge/Fabric/Quilt/OptiFine endpoints) | Install Minecraft versions, mod loaders, OptiFine, and game assets | Only on user-initiated version/loader/asset installation |
| **Adoptium / Tsinghua TUNA Mirror** (`api.adoptium.net`, `mirrors.tuna.tsinghua.edu.cn`) | Download managed Java runtimes | Only on user-initiated Java installation |
| **Microsoft OAuth / Xbox Live / Minecraft Services** (`login.microsoftonline.com`, `user.auth.xboxlive.com`, `xsts.auth.xboxlive.com`, `api.minecraftservices.com`) | Official Minecraft account authentication (opt-in compile-time feature) | Only when enabled and explicitly initiated by the user |
| **GitHub Releases & Update Mirrors** (`github.com/demogest/CraftShelf/releases`, built-in public mirrors `gh-proxy.org` / `ghfast.top`, or user-configured custom mirror) | Check for new releases and download Ed25519-signed `update-manifest.json` and SHA-256-verified installers | On manual check, or on startup when the user keeps "Auto-check for updates on startup" enabled (can be disabled in Settings) |

## 5. Contact & Security Reporting

To report a security vulnerability, signature anomaly, or policy question, please open a private security advisory or issue at `https://github.com/demogest/CraftShelf/security`.

---

## 中文摘要

- **代码签名现状**：因项目知名度较低，SignPath Foundation 暂未批准本项目的免费开源代码签名申请，当前 Windows 发行版暂未附带 Authenticode 数字签名（CI 签名步骤默认关闭）。
- **构建可信来源**：所有官方 Windows 发行产物均由 GitHub 托管的 `windows-latest` 运行器通过 `.github/workflows/windows.yml` 从公开源码自动编译生成，并附带 `SHA256SUMS.txt` 与 Ed25519 签名的 `update-manifest.json`，由仓库维护者（`demogest`）审核发布。
- **零遥测隐私承诺**：CraftShelf 不收集任何遥测、统计或隐私数据，无自建后端服务器；仅在用户主动操作或开启对应开关时访问 Modrinth、CurseForge、BMCLAPI/Mojang、Adoptium/TUNA、微软官方登录（可选）及 GitHub Releases / 更新加速镜像。
