# CraftShelf security policy

## Supported versions

| Version | Security support |
|---|---|
| 1.1.x | Supported, including reports against development builds |
| 1.0.x | Supported |
| Earlier versions | Upgrade to a supported release |

Include the commit ID for development or rolling CI builds. See [Releases](https://github.com/demogest/CraftShelf/releases) for available installers.

## Reporting a vulnerability

[Report a vulnerability privately through GitHub Security Advisories](https://github.com/demogest/CraftShelf/security/advisories/new) for `demogest/CraftShelf`. Please keep zero-day details and proof-of-concept files out of public issues, pull requests and discussions until coordinated disclosure.

Include your version, operating system, installation type, update channel, impact and minimal reproduction steps. Remove tokens, API keys, personal paths and account data from logs. For suspected update tampering, include the asset name, source and observed hash. Stop installation if verification fails.

Maintainers aim to acknowledge reports within **3 business days** and share an initial assessment or request for details within **7 business days**. These are response targets. Fix timing depends on severity and reproducibility. We will coordinate disclosure and credit with the reporter in the private advisory.

## Ed25519 updater and key rotation

Windows builds embed one Ed25519 public key at compile time. The build can set `CRAFTSHELF_UPDATER_PUBLIC_KEY` (Base64 of 32 raw bytes), otherwise [the built-in key](src-tauri/src/core/updater_config.rs) applies. The signing private key belongs only in the release signing process. A download server or mirror cannot select a new trusted key.

The [updater](src-tauri/src/core/app_updater.rs) requires a valid signature over the exact manifest payload, checks the requested channel (`stable` or `ci`) and verifies the downloaded asset against the signed SHA-256 digest before applying it. Missing or invalid signatures, channel mismatches and incorrect hashes block installation. Manual downloads have separate [Authenticode and checksum considerations](docs/code-signing-policy.md).

**Planned rotation procedure** for an uncompromised key

1. Generate a replacement key pair and publish the new public key and transition schedule. Before switching signers, implement and test a bridge release that trusts both public keys. Current clients support a single key.
2. Sign the bridge manifest with the old key using the existing envelope format. Offer the bridge on both channels and test upgrades from supported clients, including portable rollback.
3. After the announced transition window, sign new releases with the new key. Keep the old-key-signed bridge available by version for users who missed the window. Older clients must install that bridge from the verified release before continuing. Retire the old key from subsequent builds and disable its signing credentials.

If compromise is suspected, suspend affected releases, revoke signing access and publish recovery instructions through a security advisory. Require independent verification of a replacement build and key before resuming updates. A signature from the suspect key alone cannot establish trust. Never disable verification to restore compatibility.

## Independent security audit

**Scheduled in the [roadmap](ROADMAP.md), pending independent review.** The audit will be considered complete only after publication of an independent report. The planned review covers four areas.

- Ed25519 manifest verification, channel isolation, asset integrity, Windows portable replacement and rollback.
- Credential encryption and retrieval on Windows DPAPI, macOS Keychain and Linux Secret Service, including unavailable keyrings and migration.
- Content-addressable storage (CAS), ZIP extraction and `fs_safety` checks for path traversal, symlinks and writes outside the target directory.
- Modpack sources, hashes and overrides, plus the Forge/NeoForge installer trust chain from official digests and mirror fallback through processor execution.

## 中文摘要

- **支持版本** 1.1.x 和 1.0.x 接受安全报告。开发版或 CI 版请附提交号。
- **私下报告** 请通过 [GitHub 安全公告](https://github.com/demogest/CraftShelf/security/advisories/new) 提交系统、版本、安装方式、影响、复现步骤及脱敏日志。协调披露前请勿公开零日漏洞。维护者力争在 3 个工作日内确认收到，7 个工作日内初步评估或询问细节。
- **更新验签与轮换** 当前构建只内嵌一个 Ed25519 公钥。签名无效、通道不符或文件 SHA-256 校验失败时停止更新。正常轮换前需实现并测试双公钥过渡版，用旧密钥签署过渡版清单，再切换到新密钥。错过过渡期的用户可先安装经核验的过渡版。如怀疑泄密，将暂停受影响的发布，另行公告独立核验与恢复步骤。
- **独立审计** 已列入路线图，仍待开展。范围涵盖更新验签与便携版回滚、三平台凭证保护、CAS 与 ZIP 路径安全、整合包及 Forge/NeoForge 安装器信任链。独立报告发布前不宣称审计完成。
