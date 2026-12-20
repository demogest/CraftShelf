# CraftShelf Build Provenance, Code Signing Status & Privacy Policy

> **Current Status**: Official Windows releases are currently **unsigned** (no Windows Authenticode certificate). SignPath Foundation declined CraftShelf's free open-source code signing application due to low project visibility. All releases remain publicly built from source via GitHub Actions with `SHA256SUMS.txt` and Ed25519-signed in-app update manifests (`update-manifest.json`).

## 1. Project & License

- **Software**: CraftShelf (`https://github.com/demogest/CraftShelf`)
- **Open-Source License**: [MIT License](../LICENSE) (OSI-approved)
- **Windows Authenticode Status**: Currently unsigned (SignPath Foundation application declined due to low visibility; optional CI signing steps remain disabled unless `SIGNPATH_ENABLED=true` is configured in the future).

## 2. Release authority and build provenance

Maintainers review changes and tag official releases. The [Windows workflow](../.github/workflows/windows.yml) runs verification on pull requests and skips packaging, signing and publishing. For eligible `v*` tag pushes, qualifying `master` or `main` pushes and manual runs, the build job stages the executable and NSIS installer on GitHub-hosted Windows runners.

The separate `sign-and-package` job uses the `release` environment for tags and `ci-release` otherwise. If SignPath is enabled, it submits the build artifact by GitHub artifact ID and verifies both returned Authenticode signatures before packaging. Currently it packages the unsigned Windows binaries.

Published stable and rolling CI updates require an Ed25519-signed `update-manifest.json` covering the installer and portable ZIP hashes. The updater also checks the channel and downloaded file digest. The release includes `SHA256SUMS.txt` for the assets, including the CycloneDX 1.5 SBOM generated from both lockfiles. The SBOM covers build and platform-specific dependencies and reports licenses where available. The manifest signature covers the update payloads only.

## 3. Privacy policy and credential protection

CraftShelf stores libraries, presets, settings and its SQLite database locally. It collects no telemetry, analytics, advertising identifiers or crash reports and operates no first-party backend.

CraftShelf protects saved CurseForge API keys, Microsoft tokens and Yggdrasil tokens through the [OS credential backend](../src-tauri/src/core/auth_crypto.rs). If the backend is unavailable, saving fails without a plaintext fallback. Moving the data directory alone may leave credentials inaccessible on another account or device.

| Platform | Backend | Stored locally by CraftShelf |
|---|---|---|
| Windows | DPAPI (`CryptProtectData`) | User-bound encrypted data |
| macOS | Keychain via `/usr/bin/security` | Reference to a Keychain item |
| Linux | Secret Service via `libsecret` / `secret-tool` | Reference to a keyring item. An unlocked service is required. |

## 4. Network disclosure and mirror controls

Requests depend on the feature used and the settings below. A contacted service or proxy can see the connecting IP address and requested URL, including resource identifiers. Automatic update checks can run at startup. Third-party games, mods and installers may make their own network requests.

| Service | Purpose and data | When contacted and how to opt out |
|---|---|---|
| Modrinth (`api.modrinth.com`, `cdn.modrinth.com`) | Search terms, project IDs, file hashes and downloads | Marketplace, modpack resolution, export lookups or mod update checks. Use local files and skip online lookups to avoid requests. |
| CurseForge (`api.curseforge.com`, `edge.forgecdn.net`, `media.forgecdn.net`) | API authentication, resource searches, fingerprints and downloads | Skip CurseForge operations and leave the API key unset to avoid authenticated queries. |
| Mojang (`launchermeta.mojang.com`, `piston-meta.mojang.com`, `libraries.minecraft.net`, `resources.download.minecraft.net`), loader repositories and BMCLAPI (`bmclapi2.bangbang93.com`) | Minecraft metadata, libraries, loaders, assets and installers | Game or loader discovery and installation. Prefer official sources in download settings. Some resources may still require a mirror. |
| Adoptium (`api.adoptium.net`) and Tsinghua TUNA (`mirrors.tuna.tsinghua.edu.cn`) | Java metadata, checksums and runtime archives | Managed Java installation. Official preference tries Adoptium first, with TUNA fallback. Select an existing local Java installation to avoid these downloads. |
| Microsoft OAuth, Xbox Live and Minecraft Services (`login.microsoftonline.com`, `user.auth.xboxlive.com`, `xsts.auth.xboxlive.com`, `api.minecraftservices.com`) | Device sign-in, token exchange, refresh and profile requests | Requires a build with Microsoft login enabled. Use an offline profile to avoid online authentication. |
| User-configured Yggdrasil API servers | The chosen provider receives the login name and password during authentication and tokens for session checks or refresh. | External sign-in and launch with that account. Only use a trusted provider. Choose an offline profile to opt out. |
| Authlib-Injector (`authlib-injector.yushi.moe`, BMCLAPI mirror at `bmclapi2.bangbang93.com/mirrors/authlib-injector/`) | Artifact metadata and the SHA-256-checked Java agent JAR | External authentication setup or launch when the agent is needed. Either source may be tried on failure. Skip external login to avoid these requests. |
| GitHub Releases (`github.com/demogest/CraftShelf/releases`), public proxies `gh-proxy.org`, `ghfast.top` and custom mirrors | Update manifests, installer or portable downloads, and mirror tests | In **Settings → Updates**, disable startup checks to prevent automatic checks. Select **GitHub Direct** to bypass public proxies for updates. Auto mode tries them before GitHub. Custom mode can also use them when fallback is enabled. |

**Download preferences** change source order. Choosing official sources does not guarantee that BMCLAPI or TUNA will never be contacted. For strict exclusion, avoid the corresponding online operations or block those hosts in your network policy. Some installations may then fail. Update mirror settings are independent of game and Java download preferences.

## 5. Security reporting

Please [report vulnerabilities privately](https://github.com/demogest/CraftShelf/security/advisories/new). See [SECURITY.md](../SECURITY.md) for response targets, key rotation and audit status.

## 中文摘要

- **签名现状** SignPath Foundation 上次申请未获批准，Windows 发行包目前没有 Authenticode 签名。正式版与滚动 CI 版的应用内更新均校验 Ed25519 清单签名、通道和文件 SHA-256。发布页提供校验和与 CycloneDX 依赖清单。
- **本地凭证** Windows 使用 DPAPI，macOS 使用钥匙串，Linux 使用 Secret Service（`secret-tool`）。系统服务不可用时拒绝明文保存。
- **联网与退出** 本应用不收集遥测。外置登录会向你选择的 Yggdrasil 服务器提交认证信息，并可能从官方或 BMCLAPI 下载 Authlib-Injector。使用离线账号可避免外置认证。游戏与 Java 的官方源优先设置仍可能回退到 BMCLAPI 或 TUNA，严格排除镜像时可使用本地资源或限制网络访问。
- **更新镜像** 自动加速及自定义回退可能访问 `gh-proxy.org`、`ghfast.top`。在「设置 → 更新」选择「GitHub 官方直连」可绕过公共更新镜像，也可关闭启动检查。
