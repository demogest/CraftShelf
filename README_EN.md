<div align="center">

# CraftShelf

**A lightweight, native, local-first Minecraft mod, preset, and instance manager for desktop**

[简体中文](README.md) | English

[![Release](https://img.shields.io/github/v/release/demogest/CraftShelf?style=flat-square&color=10b981)](https://github.com/demogest/CraftShelf/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg?style=flat-square)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20x64-0078d6?style=flat-square)](#installation--usage)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-FFC131?style=flat-square)](https://v2.tauri.app/)
[![Rust](https://img.shields.io/badge/Rust-2021-DEA584?style=flat-square)](https://www.rust-lang.org/)
[![React 19](https://img.shields.io/badge/React-19-61DAFB?style=flat-square)](https://react.dev/)

</div>

---

**CraftShelf** is a native desktop Minecraft mod manager and launcher built with **Tauri v2 + a parallel Rust engine (Rayon) + SQLite (WAL) + Content-Addressable Storage (CAS) + React 19 / Tailwind CSS v4** (currently targeting **Windows x64**).

It is designed to eliminate the friction of juggling multiple modpacks and Minecraft versions—duplicate `.jar` copies eating disk space, error-prone manual toggling, missing dependencies, loader mismatches, and slow downloads—delivering a **low-memory, zero-telemetry, local-first** workspace for mod libraries, preset switching, version installation, Java environment diagnostics, and direct game launching.

## Table of Contents

- [Key Features](#key-features)
- [Installation & Usage](#installation--usage)
- [Quick Start & Productivity Tips](#quick-start--productivity-tips)
- [Architecture & Tech Stack](#architecture--tech-stack)
- [Data Storage & Portable Mode](#data-storage--portable-mode)
- [Project Structure](#project-structure)
- [Local Development & Building](#local-development--building)
- [Version Bumping & CI/CD Releases](#version-bumping--cicd-releases)
- [Security & Privacy](#security--privacy)
- [Roadmap](ROADMAP.md)
- [License](#license)

---

## Key Features

### 1. Central CAS Deduplicated Library & Lossless Preset Switching
- **SHA-256 Content-Addressable Storage (CAS)**: Every imported or downloaded `.jar` is deduplicated by content hash in a central local store. Sharing the same mod across unlimited presets consumes zero extra disk space.
- **Exact Diff Preview & Instant Sync**: Preview every mod to be added, kept, disabled, or removed before applying a preset. On the same volume, CraftShelf uses **NTFS hardlinks** for near-instant, zero-copy syncing, falling back safely to file copies across drives.
- **Automatic Protection of Unmanaged Mods**: Before syncing, CraftShelf detects and safely ingests `.jar` files you manually dropped into the game's `mods/` folder so nothing is ever silently lost.
- **Flexible Disabling & Safe Orphan GC**: Choose between renaming disabled mods to `.disabled` or removing them from the live `mods/` folder. The Library view provides a sortable file table, clickable preset-reference popovers, and a confirmation-guarded **Orphan Mod Garbage Collector**.

### 2. Unified Marketplace, Link Import & Protocol Takeover
- **Marketplace** — Search Modrinth and CurseForge for mods, modpacks, shaders, resource packs and data packs. Filter by Minecraft version, search popular mods by Chinese name or open their MCMod entries.
- **`modrinth://` & `curseforge://` Protocol Takeover**: Registers user-scoped handlers under `HKCU\Software\Classes` without admin elevation (works for both NSIS and Portable builds), backs up any existing launcher handler for lossless restoration, and uses single-instance forwarding to prevent duplicate windows.
- **In-App Link Import (Including Datapacks)**: Paste Modrinth or CurseForge web/protocol links to resolve and install **mods, modpacks, shaders, resource packs, and datapacks** (into a specific world's `saves/<world>/datapacks/` or version-global `datapacks/`), guarded by host allowlists and cryptographic hash/size verification.
- **Cross-Search & Cross-Page Batch Install Queue**: Queue multiple mods across different queries and pages. CraftShelf automatically matches the target preset's Minecraft version and mod loader, allows per-item version overrides, resolves and deduplicates required dependencies, installs with unified progress and graceful cancellation, and runs a single directory sync at the end.
- **Mod updates and preset rollback** — Match installed files by Modrinth SHA-512 or CurseForge fingerprint and filter updates by game version and loader. Install missing dependencies in bulk, take a preset snapshot before updating and review added, removed, changed or toggled mods before restoring it.
- **Download scheduler** — The Rust scheduler supports concurrency and bandwidth limits, resumable transfers, hash verification and a retry queue. The options available depend on the download workflow.

### 3. Parallel Multi-Loader `.jar` Parser & Smart Diagnostics
- **Rayon Multi-Threaded Parsing**: Natively parses **Fabric** (`fabric.mod.json`), **Quilt** (`quilt.mod.json`), **NeoForge** (`META-INF/neoforge.mods.toml`), **Forge 1.13+** (`META-INF/mods.toml`, including `${file.jarVersion}` resolution), **Legacy Forge** (`mcmod.info`), and **Jar-in-Jar primary mods** (inspecting `META-INF/jarjar/metadata.json` for `GAMELIBRARY` wrappers so modern NeoForge libraries are not misclassified as legacy Forge), with safe fallback heuristics and background metadata cache upgrades on startup.
- **Zero-Copy Mod Icon Rendering**: Extracts native mod icons from `.jar` archives and serves them directly via the custom `modicon://` URI scheme.
- **Sinytra Connector & Multi-Loader Diagnostics**: Understands **NeoForge `provides` declarations, multiloader JARs, Sinytra Connector (Fabric-on-NeoForge bridge), and manifest aliases** to cut false positives; detects **duplicate `modId`s**, **loader mismatches** against the active preset, and **missing required dependencies**, surfacing actionable fixes in both the preset header and the mod detail drawer.

### 4. Game Versions, Loader Addons, Live Progress & Runtime Environment
- **Instance workspace and world backups** — Manage shaders, resource packs, data packs, screenshots and configuration files per instance. Saving a configuration creates a `.bak` copy. World ZIP backups live in `craftshelf_backups/saves`. Close the game and back up recent progress before restoring a ZIP over the current world.
- **Multi-Launcher Directory Discovery**: Automatically detects game roots from **PCL2, HMCL, Official `.minecraft`, PrismLauncher / MultiMC, and Modrinth App**, allowing seamless switching between multiple roots.
- **Version & Component Stack Management**: Inspects installed game versions, component stacks (**Forge / NeoForge / Fabric / Quilt / OptiFine / LiteLoader**), and version isolation; supports **BMCLAPI / Official** mirror switching, installing fresh Minecraft versions, attaching/upgrading/removing loaders and OptiFine (including offline local `.jar` installers), and deduplicated linking with mod presets.
- **Live Installer Stage Stepper & Cancellation**: Displays real-time installation stages, granular progress, expandable raw logs, and graceful cancellation across modpack, version, and Forge / NeoForge processor installations.
- **Java Discovery & Managed Auto-Install**: Scans all local Java runtimes (`JAVA_HOME`, `PATH`, Windows Registry, vendor directories, and PCL2-bundled Java), recommends JVM memory settings, diagnoses MC–Java compatibility, and supports one-click download, cancellation, and removal of managed Java runtimes from **Adoptium / Tsinghua TUNA mirror**.

### 5. Account Management & Direct Game Launching
- **Yggdrasil / Authlib-Injector sign-in** — In Accounts, choose external sign-in, connect to LittleSkin or your own provider and select a player profile. CraftShelf validates the session at launch, refreshes tokens as needed and starts the game with Authlib-Injector. Only enter your password for a provider you trust.
- **Crash diagnostics** — Local analysis combines crash reports, JVM error files, game logs and preset checks to identify Java mismatches, memory issues, missing dependencies and Mixin conflicts. Review suspect mods, relevant log lines and suggested fixes, then copy a redacted Markdown report.
- **Built-In Launcher & Live Console**: Configure global or per-version Java paths, JVM memory, and arguments; launch Minecraft directly from CraftShelf, track active game processes, inspect live stdout/stderr in the **Game Console Drawer**, and stop running instances cleanly (user-initiated stops are never misreported as crashes, and Windows `@argfile` launch files are best-effort overwritten via the owned handle and removed on process exit or after a fallback delay, while stale leftover files are only unlinked after `symlink_metadata()` regular-file checks).
- **Offline and Microsoft accounts** — Manage multiple offline profiles with cached avatars. Microsoft OAuth device sign-in is implemented. Enabling it in official builds still requires external approval.

### 6. Universal Bidirectional Modpack Import & Export
- **Three-way modpack upgrades** — Compare the installed baseline, local instance and new upstream pack from Modrinth, CurseForge or a local archive. Configuration conflicts default to keeping local changes. Accepting upstream changes backs up conflicting files first. Upgrades take a preset snapshot and retain the game and loader versions. Snapshots exclude world saves.
- **Server mod subset export** — Exclude known client-only mods and review the retained mods whose side could not be determined.
- **`.mrpack` file association** — On Windows and Linux, register or remove the association in Settings. Double-click a pack to preview the import. On macOS, use in-app import.
- **7-Format Unified Import**: Automatically detects and safely imports **CraftShelf (`.mcpreset.zip`)**, **Modrinth (`.mrpack`)**, **CurseForge (`.zip`)**, **MCBBS (HMCL / PCL2)**, **MultiMC / PrismLauncher**, **legacy HMCL (`modpack.json`)**, and **generic modpack `.zip`** archives, with CAS reuse previews, bundled-JAR priority, and one-click deploy or preset-only import.
- **5-Format Atomic Streaming Export**: Exports presets or installed game versions to **`.mrpack`** (reverse-looking up Modrinth SHA-512 hashes and mapping real project `client_side` / `server_side` env fields), **MCBBS**, **MultiMC / Prism**, **CurseForge**, and **`.mcpreset.zip`**, automatically excluding logs, caches, and sensitive files.
- **Text Modlist Export**: Copy any preset as a formatted **Markdown table** or **plain-text** mod list for documentation and sharing.

### 7. Streamlined Native Desktop UX
- **Language** — Choose Simplified Chinese, English or the system language under Settings → Appearance. Some panels and backend messages still use Chinese.
- **Virtual lists** — The library and preset views render only nearby rows or cards in long lists, keeping the focused item in view during keyboard navigation.
- **System-Aware Three-Mode Theme**: Supports **System (default) / Light / Dark** themes with a pre-paint anti-flash script and WCAG AA contrast ratios.
- **High-Density Workspace & Overlay Drawer**: Defaults to a crisp 44px compact list view (switchable to cards and persisted), paired with a 352px overlay Mod Detail Drawer that opens with zero list layout shift and supports `Esc` dismissal plus `↑` / `↓` keyboard navigation across filtered/sorted lists.
- **Native Application Context Menus**: Replaces browser WebView2 debug menus and shortcuts with tailored right-click menus across sidebar presets, mod rows, library rows, game versions, marketplace cards, inputs, and text selections.
- **6-Tab Settings & First-Run Onboarding**: Consolidates Appearance, Launch, Sync, Downloads, Storage, and Updates into one clean modal; supports window-wide drag-and-drop import for `.jar` and `.mcpreset.zip` files, plus an interactive Setup Wizard and 5-step Feature Tour.

### 8. Cryptographically Verified In-App Auto-Updater & Dual Channels
- **Ed25519 + SHA-256 + Strict Channel Verification**: Every `update-manifest.json` is verified with an **Ed25519 digital signature**, **strict release channel matching (`stable` / `ci`)**, and **SHA-256 payload checksums** prior to installation.
- **Stable & Rolling CI Update Channels**: Switch between **Stable** releases and rolling **CI (`ci-latest`)** builds under **Settings → Updates**; CI channel users receive a notice when a newer stable release is published.
- **Three Acceleration Strategies**: Supports **Auto Acceleration** (public mirror with automatic GitHub fallback), **GitHub Direct**, and **Custom Mirror** (prefix or `{url}` / `{path}` template with live latency testing).
- **NSIS & Portable In-Place Updates**: Seamlessly updates both the **Windows NSIS Installer** and **Portable ZIP** builds (performing atomic in-place binary replacement that preserves `CraftShelfData/` and `craftshelf_data_dir.txt`, with automatic rollback on failure), guarded by running-game detection and Conventional-Commit release notes.

---

## Installation & Usage

Download the latest Windows x64 release from [GitHub Releases](https://github.com/demogest/CraftShelf/releases):

| Distribution | Example Filename | Best For | Data Directory | Auto-Update Behavior |
|---|---|---|---|---|
| **Windows Installer (NSIS)** | `CraftShelf_0.5.0_x64-setup.exe` | Standard desktop installation with Start Menu shortcuts & uninstaller | `%APPDATA%\CraftShelf` (migratable in Settings) | Downloads and launches the verified installer |
| **Portable Archive (ZIP)** | `CraftShelf-Portable-v0.5.0-win-x64.zip` | USB drives, multi-PC setups, zero system-drive footprint | Local `CraftShelfData/` (via `craftshelf_data_dir.txt`) | Atomic in-place binary replacement & auto-restart |

> **System Requirements**: Windows 10 / 11 (x64) with Microsoft Edge WebView2 Runtime (pre-installed on Windows 11; available as Evergreen WebView2 Runtime for Windows 10).

### Cross-platform builds

[Cross-platform CI](.github/workflows/cross-platform.yml) targets macOS Apple Silicon (App, DMG) and Linux x64 (DEB, AppImage) for builds and tests. Linux uses XDG for protocol and file associations and requires Secret Service and `secret-tool` for credential storage. The NSIS, in-place portable update and SmartScreen instructions apply to Windows.

### Windows SmartScreen Notice
Because CraftShelf is still a small project with low visibility, SignPath Foundation declined our application for free open-source code signing. As a result, Windows executables published on GitHub Releases are currently **unsigned** (no Windows Authenticode signature), and Windows Defender SmartScreen may display a "Windows protected your PC" prompt on first launch. Click **More info**, verify the file source, and choose **Run anyway**. All official releases are built publicly from source via GitHub Actions, in-app updates remain protected by **Ed25519 signatures + SHA-256 checksums**, and you can independently verify binary integrity against `SHA256SUMS.txt` on the release page:

```powershell
Get-FileHash .\CraftShelf_0.5.0_x64-setup.exe -Algorithm SHA256
```

---

## Quick Start & Productivity Tips

1. **First-Run Setup**: Follow the onboarding wizard to auto-detect your `.minecraft` / third-party launcher roots and installed Java runtimes, or scan an existing `mods/` folder to build your first preset immediately.
2. **Drag & Drop Import**: Drop `.jar` files or `.mcpreset.zip` bundles directly onto the window to import into your CAS library or preview a preset import.
3. **Right-Click Context Menus**:
   - **Sidebar presets**: Switch/sync, edit, clone, export bundle, open folder, or delete.
   - **Mod rows**: Enable/disable, inspect details, reveal file location, or remove from preset.
   - **Marketplace cards**: Inspect versions or add directly to the batch install queue.
   - **Versions & Library rows**: Manage loaders, link presets, open directories, or clean up files.
4. **Keyboard Navigation**: While the right-hand Mod Detail Drawer is open in a preset or the Library, press `↑` / `↓` to step through the currently filtered and sorted mods, and `Esc` to close drawers or modals.

---

## Architecture & Tech Stack

```text
┌──────────────────────────────────────────────────────────────────────┐
│                   Frontend (React 19 + TypeScript)                   │
│  Zustand Store · Tailwind CSS v4 · Motion · Lucide · Driver.js       │
│  Custom Protocols: modicon://<sha256>.png  |  mcskin://<uuid>.png    │
└───────────────────────────────┬──────────────────────────────────────┘
                                │ Tauri v2 IPC (invoke / events)
┌───────────────────────────────▼──────────────────────────────────────┐
│                   Backend (Rust + Tauri v2 Core)                     │
│  commands/  → auth · config · env · launch · market · mods           │
│               presets · protocol · share · updater · versions        │
│  core/      → mod_parser (Rayon) · sync_engine (NTFS Hardlink)       │
│               marketplace (Modrinth/CF) · dep_resolver · analyzer    │
│               modpack/ (7 import / 5 export) · link_resolver         │
│               protocol_handler · version_installer (BMCLAPI)         │
│               java_installer (TUNA) · game_launcher · ms_auth        │
│               auth_crypto (DPAPI) · app_updater (Ed25519 + SHA-256)  │
└───────────────────┬───────────────────────────────┬──────────────────┘
                    │                               │
       ┌────────────▼────────────┐     ┌────────────▼────────────┐
       │  SQLite (rusqlite WAL)  │     │  CAS Storage (SHA-256)  │
       │  presets / mods / auth  │     │  objects / icons / skin │
       └─────────────────────────┘     └─────────────────────────┘
```

| Layer | Technology | Role |
|---|---|---|
| **Desktop Shell** | Tauri v2 (`tauri`, `plugin-dialog`, `plugin-opener`) | Native Windows windowing, custom URI protocols, lightweight WebView2 host |
| **Backend & Concurrency** | Rust (Edition 2021) + `rayon` | Parallel `.jar` metadata parsing, SHA-256 hashing, and sync engine |
| **Database & Storage** | `rusqlite` (bundled SQLite WAL) + Custom CAS store | Transactional metadata index, deduplicated `.jar` objects, icon & avatar cache |
| **Networking & Crypto** | `reqwest` (`rustls-tls`, HTTP/2) · `ed25519-dalek` · `sha2` · Windows DPAPI · macOS Keychain · Linux Secret Service | Streaming downloads, update manifest verification, local credential encryption |
| **Frontend & State** | React 19 + TypeScript + Vite 8 + Zustand 5 | Declarative desktop UI, reactive store, persisted workspace preferences |
| **Styling & UX** | Tailwind CSS v4 + `lucide-react` + `motion` + `driver.js` | Semantic light/dark tokens, compact lists, animations, and feature tour |

---

## Data Storage & Portable Mode

CraftShelf supports three flexible data-directory modes and includes one-click lossless migration under **Settings → Storage**:

1. **Standard Mode**: Stores data in `%APPDATA%\CraftShelf\`.
2. **Portable Mode**: When `craftshelf_data_dir.txt` next to `craftshelf.exe` contains `PORTABLE`, CraftShelf automatically creates and uses `CraftShelfData/` alongside the executable.
3. **Custom Directory Mode**: Put any absolute directory path inside `craftshelf_data_dir.txt` (or let the in-app migration tool manage it).

Directory layout:

```text
<DataDir>/
├── craftshelf.db           # Primary SQLite (WAL) database (presets, mod metadata, accounts, settings)
├── objects/                # SHA-256 content-addressable store for deduplicated .jar binaries
├── icons/                  # Extracted mod icons served via modicon://
└── avatars/                # Cached player avatars served via mcskin://
```

---

## Project Structure

```text
CraftShelf/
├── .github/
│   └── workflows/windows.yml          # Windows CI checks, signing hook & automated tag release pipeline
├── docs/
│   ├── code-signing-policy.md         # Build provenance, code-signing status & privacy policy
│   ├── configuration.md               # Layered configuration, local env & CI/CD reference
│   └── superpowers/                   # Feature design specs & implementation plans
├── LICENSE                            # MIT License
├── README.md                          # Chinese documentation
├── README_EN.md                       # English documentation (this file)
├── ROADMAP.md                         # 5-phase evolution roadmap
├── scripts/
│   ├── common.ps1                     # Toolchain discovery (MSVC / Windows SDK / Rust) & env loader
│   ├── dev.ps1                        # Local development hot-reload entry point
│   ├── build.ps1                      # Release build script (-Bundle / -Portable)
│   ├── bump-version.ps1               # One-command version bumper (-DryRun / -Commit / -Tag / -Push)
│   ├── bump-version.mjs               # Atomic 5-file version updater (UTF-8 no BOM + auto-rollback)
│   ├── check-ci-release-trigger.mjs   # Rolling CI pre-release (ci-latest) trigger evaluator
│   ├── check-version.ps1              # Multi-file version, tag & Cargo --locked consistency checker
│   ├── generate-updater-keypair.mjs   # Ed25519 updater keypair generator
│   ├── generate-changelog.mjs         # Conventional Commits changelog generator
│   ├── generate-update-manifest.mjs   # Signed update-manifest.json builder & self-verifier
│   ├── package-portable.ps1           # Whitelist-only portable ZIP packager & integrity validator
│   └── .env.local.ps1.example         # Optional local build override template (gitignored)
├── src/                               # React 19 + TypeScript + Tailwind CSS v4 frontend
│   ├── api/                           # Typed Tauri IPC wrappers
│   ├── components/
│   │   ├── layout/                    # Shared layout primitives (PageHeader, etc.)
│   │   ├── modals/                    # Batch install, Settings, Version/Java installers, Import/Export
│   │   ├── onboarding/                # First-run setup wizard & interactive feature tour
│   │   ├── settings/                  # Reusable settings form components
│   │   ├── ui/                        # ActionMenu, ContextMenu, Tooltip primitives
│   │   └── *View.tsx                  # Discover, Versions, Library, Environment & Preset views
│   ├── config/                        # Java recommendations & onboarding definitions
│   ├── hooks/                         # Custom React hooks
│   ├── store/                         # Zustand global store
│   ├── types/                         # Shared TypeScript interfaces
│   └── utils/                         # Formatting & helper utilities
└── src-tauri/                         # Tauri v2 + Rust backend
    ├── capabilities/                  # Minimal Tauri v2 capability grants
    ├── icons/                         # Application icon assets
    └── src/
        ├── commands/                  # Tauri IPC command handlers (11 domain modules)
        ├── core/                      # Core engines (parser/sync/market/modpack/protocol/install/launch/update/crypto)
        ├── db/                        # SQLite (WAL) schema & queries
        ├── error.rs                   # Unified structured error types
        ├── models.rs                  # Shared serialization models
        └── tests.rs                   # Backend unit tests
```

---

## Local Development & Building

### Prerequisites (Windows x64)
- **Node.js 22+** (with `npm`)
- **Rust stable** toolchain (recommended via `rustup`)
- **Visual Studio 2022 Build Tools** ("Desktop development with C++" + Windows 10/11 SDK)
- **PowerShell 7+** (`pwsh`)

### Setup & Optional Local Overrides

```powershell
# 1. Install frontend dependencies
npm ci

# 2. (Optional) Copy the local build config template (gitignored; leave blank for offline builds)
Copy-Item scripts/.env.local.ps1.example scripts/.env.local.ps1
```

> See [docs/configuration.md](docs/configuration.md) for full details on compile-time configuration layers, optional Microsoft OAuth setup, and GitHub Actions Secrets/Variables.

### Common Commands

```powershell
# Start local development server with hot reload (auto-loads MSVC / Windows SDK)
pwsh -File scripts/dev.ps1

# Run frontend TypeScript type-checking and Vite production build
npm run build
npm test

# Load the Windows build environment, then run Clippy and Rust tests
. ./scripts/common.ps1
Initialize-CraftShelfBuildEnv
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --all-targets
cargo test --manifest-path src-tauri/Cargo.toml --locked

# Build release executable only (fast build, no installer bundling)
pwsh -File scripts/build.ps1

# Build and package whitelist-only Portable ZIP (output in dist-portable/)
pwsh -File scripts/build.ps1 -Portable

# Build Windows NSIS installer (output in src-tauri/target/release/bundle/nsis/)
pwsh -File scripts/build.ps1 -Bundle -Bundles nsis
```

---

## Version Bumping & CI/CD Releases

CraftShelf includes zero-dependency release scripts that atomically synchronize all 5 version files (`package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`) with automatic rollback on verification failure:

```powershell
# Preview target version, affected files, and generated changelog without modifying files
pwsh -File scripts/bump-version.ps1 minor -DryRun

# Verify version consistency across all files and Cargo --locked
pwsh -File scripts/check-version.ps1

# Bump version, commit version files, and create annotated tag (patch | minor | major | X.Y.Z)
pwsh -File scripts/bump-version.ps1 minor -Commit -Tag

# Bump, commit, tag, and push to origin to trigger automated GitHub Releases
pwsh -File scripts/bump-version.ps1 minor -Push
```

Pushing a `v*` tag or pushing to `master` / `main` triggers [`.github/workflows/windows.yml`](.github/workflows/windows.yml), which runs:
- Version consistency checks and rolling `ci-latest` release trigger evaluation;
- Frontend type-checking & production build (`npm run build`), plus utility and locale tests (`npm test`);
- Rust formatting check (`cargo fmt --check`, currently non-blocking), `cargo clippy --locked --all-targets`, and `cargo test --locked`;
- NSIS installer and whitelist-only Portable ZIP packaging (verifying Authenticode signature and `Status -eq 'Valid'` when SignPath is enabled), release notes generation, Ed25519-signed `update-manifest.json`, and `SHA256SUMS.txt`;
- Tag-isolated publishing: tag pushes publish GitHub Releases with per-tag concurrency groups, while qualifying branch pushes update the `ci-latest` pre-release serially (uploading binaries before the manifest with non-cancelling concurrency to reduce partial-update windows; GitHub Release asset API calls are not cross-file atomic).

---

## Security & Privacy

- **Zero Telemetry & Local-First**: CraftShelf collects no telemetry, analytics, crash reports, or usage metrics and operates no first-party backend server. All libraries, presets, and databases remain strictly on your local machine.
- **Explicit Network Access Only**: Outbound requests are made exclusively to user-initiated or user-enabled services (Modrinth, CurseForge, Mojang/BMCLAPI, Adoptium/TUNA, your Yggdrasil provider, Authlib-Injector downloads, optional Microsoft Auth, and GitHub Releases or your chosen update mirror).
- **Credential storage** — Windows DPAPI, macOS Keychain or Linux Secret Service protects CurseForge API keys, Microsoft OAuth tokens and Yggdrasil tokens. CraftShelf refuses plaintext storage when the required service is unavailable.
- **Code Signing Status & Build Provenance**: Official Windows binaries are currently **unsigned** because SignPath Foundation declined our free open-source code signing application due to low project visibility (we may re-apply once the project grows). Every official release is built from public source on GitHub Actions and ships with `SHA256SUMS.txt` plus an Ed25519-signed `update-manifest.json` for independent verification. See [docs/code-signing-policy.md](docs/code-signing-policy.md) for full provenance and privacy details.

---

## License

Released under the [MIT License](LICENSE). Issues and pull requests are welcome!
