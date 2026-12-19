# Java 自动安装与运行环境管理 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 为 CraftShelf 增加完整的 Java 运行时自动安装、自定义安装目录、托管卸载及多触点缺 Java 自动提示安装闭环。

**Architecture:** 后端新增 `java_installer.rs` 负责 Eclipse Adoptium (Temurin) 绿色版 ZIP 解析与安装，按现有 `download_mirror` 设置在清华 TUNA 镜像与 Adoptium 官方源之间自动回退，采用强制 SHA-256 校验、Zip-Slip 安全解压、`.craftshelf-managed-java` 标记与相对路径 SQLite 托管记录；前端在运行环境页升级为完整管理器，并在启动探测、版本卡片、启动游戏与加载器安装四处接入统一引导弹窗。

**Tech Stack:** Rust (Tauri 2, reqwest, rusqlite, sha2, zip, walkdir, tokio), React 19, TypeScript, Zustand, Tailwind CSS, Lucide Icons.

**Spec:** [2026-12-19-java-auto-install-design.md](file:///e:/LocalWorkspace/我的世界/docs/superpowers/specs/2026-12-19-java-auto-install-design.md)

## Global Constraints

- 仅下载绿色免安装 `.zip`（不调用 `.msi`，不请求 UAC 管理员权限，不写系统环境变量或注册表）。
- 支持主版本 `8 | 11 | 17 | 21 | 25`，包类型 `jre`（默认）与 `jdk`；默认安装根目录为 `<data_dir>/runtimes`，允许自定义目录。
- 始终在所选根目录下创建专属子目录 `temurin-{major}-{image_type}-{arch}` 并写入 `.craftshelf-managed-java` 标记文件；位于 `<data_dir>/runtimes/` 内时 DB 存相对路径，外部自定义目录存规范化绝对路径。
- 强制 SHA-256 校验（Fail-Closed）：首选源缺失/非法 `.sha256.txt` 或校验失败时自动回退备选源；所有源均无有效校验和则拒绝安装。
- HTTP 复用 `detect_windows_system_proxy()`；元数据超时 25s，大文件流式下载使用 `read_timeout(45s)` 且不设总时长超时；下载与解压均支持协作取消（取消不触发备选镜像重试）。
- 不改变 `.minecraft/runtime` 与 `官方启动器内置` 的现有排除逻辑。

## Review Focus

1. **非法/不可写自定义安装目录与盘符根目录防护**：相对路径或不可写目录必须在下载前报错拒绝；卸载必须拒绝无 `.craftshelf-managed-java` 标记的目录或磁盘根目录（覆盖于 Task 3）。
2. **覆盖重装失败/取消时保护已有可用 Java**：目标 `install_dir` 已存在旧版本时，下载失败、哈希不匹配、解压取消或新包校验失败不得破坏原目录（覆盖于 Task 3）。
3. **Windows ARM64 请求 Java 8 架构回退**：当宿主机为 `arm64` 且目标主版本无 `arm64` 构建时自动回退 `x64` 并返回真实 `arch = "x64"`（覆盖于 Task 3）。
4. **并发安装互斥与中途取消清理**：同一时刻仅允许一个 Java 安装任务，重复发起直接返回明确错误；取消立即中止并清理 `.zip.tmp` 与 staging 目录，且不触发第二镜像回退（覆盖于 Task 3 & Task 4）。
5. **便携目录跨盘复制后的隔离识别与卸载**：将含 `CraftShelfData/runtimes/` 的便携目录从 `D:\` 拷至 `E:\`（且 `D:\` 仍存在）时，探测与卸载必须仅作用于 `E:\`，绝不删除 `D:\`（覆盖于 Task 2 & Task 3）。

---

## File Structure

- **Create**:
  - `src-tauri/src/core/java_installer.rs` — 镜像解析（TUNA HTML / `.sha256.txt` / Adoptium API v3）、流式下载校验、安全解压、原子安装、协作取消与安全卸载核心。
  - `src/components/modals/InstallJavaModal.tsx` — 完整在线安装 Java 弹窗（版本卡片、JRE/JDK、自定义安装目录、实时进度与取消）。
  - `src/components/modals/MissingJavaModal.tsx` — 统一缺 Java 引导弹窗（启动游戏续接、首次无 Java 温和提醒、快捷目录微调）。
- **Modify**:
  - `src-tauri/src/error.rs` — 新增 `AppError::Cancelled(String)` 变体。
  - `src-tauri/src/models.rs` — 扩展 `AppConfig`、`JavaRuntime`，新增 `ManagedJavaRecord`、`RemoteJavaRelease`、`InstallJavaRequest`、`InstallJavaResult`。
  - `src-tauri/src/db/mod.rs` & `src-tauri/src/db/queries.rs` — 新增 `managed_javas` 表及 CRUD、`java_install_dir` 配置读取、`default_java_path` 前缀重映射。
  - `src-tauri/src/core/mod.rs` — 导出 `pub mod java_installer;`。
  - `src-tauri/src/core/env_detector.rs` — 新增 `detect_java_runtimes_with_managed`、托管路径相对/绝对解析与 `<data_dir>/runtimes` 标记兜底发现，为所有 `JavaRuntime` 填充 `install_dir`。
  - `src-tauri/src/core/storage.rs` — `migrate_data_directory_with_db` 同步复制 `runtimes/` 并重映射指向旧 `runtimes/` 的 `default_java_path`。
  - `src-tauri/src/core/game_launcher.rs` & `src-tauri/src/core/version_installer.rs` & `src-tauri/src/commands/versions.rs` — 传入 `data_dir` 使启动与加载器安装能识别托管 Java。
  - `src-tauri/src/lib.rs` & `src-tauri/src/commands/env.rs` — `AppState` 增加取消令牌互斥锁，新增并注册 5 个 Tauri 命令。
  - `src/types/index.ts`, `src/api/tauri.ts`, `src/store/useAppStore.ts`, `src/App.tsx` — 前端类型、IPC 封装、状态管理、自动探测与启动拦截逻辑。
  - `src/components/EnvironmentView.tsx`, `src/components/VersionsView.tsx`, `src/components/modals/InstallVersionModal.tsx` — 管理器 UI、快捷安装入口与加载器缺 Java 提示。

---

### Task 1: Backend Error, Models & SQLite `managed_javas` Persistence

**Files:**
- Modify: `src-tauri/src/error.rs`
- Modify: `src-tauri/src/models.rs`
- Modify: `src-tauri/src/db/mod.rs`
- Modify: `src-tauri/src/db/queries.rs`
- Modify: `src-tauri/src/core/env_detector.rs` (populate new `JavaRuntime` fields)
- Test: `src-tauri/src/tests.rs`

**Interfaces:**
- Produces:
  - `AppError::Cancelled(String)` in `src-tauri/src/error.rs`
  - `AppConfig.java_install_dir: Option<String>`
  - `JavaRuntime.managed_id: Option<String>`, `JavaRuntime.install_dir: Option<String>`
  - `ManagedJavaRecord { id, major_version, full_version, image_type, arch, vendor, install_dir, java_exe_path, installed_at }`
  - `RemoteJavaRelease`, `InstallJavaRequest`, `InstallJavaResult` (exact fields per Spec §5.1, `#[serde(rename_all = "camelCase")]`)
  - `Database::list_managed_javas(&self) -> AppResult<Vec<ManagedJavaRecord>>`
  - `Database::upsert_managed_java(&self, rec: &ManagedJavaRecord) -> AppResult<()>`
  - `Database::find_managed_java_by_id(&self, id: &str) -> AppResult<Option<ManagedJavaRecord>>`
  - `Database::delete_managed_java_by_id(&self, id: &str) -> AppResult<usize>`
  - `Database::delete_managed_java_by_install_dir(&self, stored_dir: &str) -> AppResult<usize>`

- [ ] **Step 1: Write the failing DB persistence test in `src-tauri/src/tests.rs`**

```rust
#[test]
fn test_managed_javas_db_crud_and_config_java_install_dir() {
    let tmp = TempDir::new().unwrap();
    let db = Database::open(&tmp.path().join("test.db")).unwrap();

    let cfg0 = db.get_config(&tmp.path().to_string_lossy()).unwrap();
    assert_eq!(cfg0.java_install_dir, None);

    db.set_setting("java_install_dir", Some(r"D:\JavaRuntimes")).unwrap();
    let cfg1 = db.get_config(&tmp.path().to_string_lossy()).unwrap();
    assert_eq!(cfg1.java_install_dir.as_deref(), Some(r"D:\JavaRuntimes"));

    let rec = crate::models::ManagedJavaRecord {
        id: "mj-21".into(),
        major_version: 21,
        full_version: "21.0.6+7".into(),
        image_type: "jre".into(),
        arch: "x64".into(),
        vendor: "Eclipse Adoptium".into(),
        install_dir: "runtimes/temurin-21-jre-x64".into(),
        java_exe_path: "runtimes/temurin-21-jre-x64/bin/java.exe".into(),
        installed_at: "2026-12-19T00:00:00Z".into(),
    };
    db.upsert_managed_java(&rec).unwrap();
    let list = db.list_managed_javas().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].full_version, "21.0.6+7");

    // Reinstall at same install_dir updates in-place via ON CONFLICT(install_dir)
    let mut updated = rec.clone();
    updated.id = "mj-21-new".into();
    updated.full_version = "21.0.7+6".into();
    db.upsert_managed_java(&updated).unwrap();
    let list2 = db.list_managed_javas().unwrap();
    assert_eq!(list2.len(), 1);
    assert_eq!(list2[0].id, "mj-21-new");
    assert_eq!(list2[0].full_version, "21.0.7+6");

    assert_eq!(db.delete_managed_java_by_id("mj-21-new").unwrap(), 1);
    assert!(db.list_managed_javas().unwrap().is_empty());
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test --manifest-path src-tauri/Cargo.toml test_managed_javas_db_crud_and_config_java_install_dir`
Expected: FAIL (missing `ManagedJavaRecord`, `java_install_dir`, DB methods).

- [ ] **Step 3: Implement error variant, model structs, SQLite table & queries**

1. `src-tauri/src/error.rs`: add `#[error("已取消: {0}")] Cancelled(String)`.
2. `src-tauri/src/models.rs`: add `java_install_dir: Option<String>` to `AppConfig`; add `managed_id: Option<String>` and `install_dir: Option<String>` to `JavaRuntime`; define `ManagedJavaRecord`, `RemoteJavaRelease`, `InstallJavaRequest`, `InstallJavaResult` matching Spec §5.1.
3. `src-tauri/src/db/mod.rs`: add `CREATE TABLE IF NOT EXISTS managed_javas (...)` in `migrate()`.
4. `src-tauri/src/db/queries.rs`: include `'java_install_dir'` in `get_config()` query; implement `list_managed_javas`, `upsert_managed_java` (using `ON CONFLICT(install_dir) DO UPDATE`), `find_managed_java_by_id`, `delete_managed_java_by_id`, `delete_managed_java_by_install_dir`.
5. `src-tauri/src/core/env_detector.rs`: populate `managed_id: None` and `install_dir: home_dir.map(display_path)` in `probe_java_executable`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test --manifest-path src-tauri/Cargo.toml test_managed_javas_db_crud_and_config_java_install_dir`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/error.rs src-tauri/src/models.rs src-tauri/src/db/mod.rs src-tauri/src/db/queries.rs src-tauri/src/core/env_detector.rs src-tauri/src/tests.rs
git commit -m "feat(java): add managed_javas schema, models, and DB queries"
```

---

### Task 2: Managed Runtime Detection, Portable Resolution & Data Migration

**Files:**
- Modify: `src-tauri/src/core/env_detector.rs`
- Modify: `src-tauri/src/core/storage.rs`
- Modify: `src-tauri/src/core/game_launcher.rs`
- Modify: `src-tauri/src/core/version_installer.rs`
- Modify: `src-tauri/src/commands/versions.rs`
- Test: `src-tauri/src/core/env_detector.rs` & `src-tauri/src/tests.rs`

**Interfaces:**
- Consumes: `ManagedJavaRecord`, `Database::list_managed_javas` (Task 1)
- Produces:
  - `pub const MANAGED_JAVA_SOURCE: &str = "CraftShelf 托管";`
  - `pub const MANAGED_JAVA_MARKER: &str = ".craftshelf-managed-java";`
  - `pub fn resolve_managed_path(data_dir: &Path, stored: &str) -> PathBuf`
  - `pub fn to_stored_managed_path(data_dir: &Path, abs_path: &Path) -> String`
  - `pub fn detect_java_runtimes_with_managed(custom_paths: &[String], managed: &[ManagedJavaRecord], data_dir: &Path) -> Vec<JavaRuntime>`
  - `pub(crate) fn pick_best_java(db: &Database, data_dir: &Path, mc_version: &str, explicit_java: Option<&str>, doc: &Value) -> AppResult<JavaRuntime>`
  - Updated `migrate_data_directory_with_db` copying `<current_dir>/runtimes` and rebasing `settings.default_java_path` when inside `<current_dir>/runtimes`.

- [ ] **Step 1: Write failing tests for managed detection, portable copy isolation, and migration**

In `src-tauri/src/core/env_detector.rs` (`detection_regressions` mod):
```rust
#[test]
fn managed_relative_path_resolves_per_data_dir_and_discovers_marker() -> std::io::Result<()> {
    let old_dir = tempfile::tempdir()?;
    let new_dir = tempfile::tempdir()?;
    for root in [old_dir.path(), new_dir.path()] {
        let rt_dir = root.join("runtimes").join("temurin-21-jre-x64");
        fs::create_dir_all(rt_dir.join("bin"))?;
        fs::write(rt_dir.join("release"), "JAVA_VERSION=\"21.0.6\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\nOS_ARCH=\"amd64\"")?;
        fs::write(rt_dir.join("bin").join(JAVA_BIN), b"dummy")?;
        fs::write(rt_dir.join(MANAGED_JAVA_MARKER), r#"{"managedId":"mj-21"}"#)?;
    }
    let stored_rel = to_stored_managed_path(old_dir.path(), &old_dir.path().join("runtimes").join("temurin-21-jre-x64"));
    assert_eq!(stored_rel, "runtimes/temurin-21-jre-x64");

    // Same relative DB record loaded under new_dir must point to new_dir, never old_dir
    let rec = crate::models::ManagedJavaRecord {
        id: "mj-21".into(),
        major_version: 21,
        full_version: "21.0.6".into(),
        image_type: "jre".into(),
        arch: "x64".into(),
        vendor: "Eclipse Adoptium".into(),
        install_dir: stored_rel,
        java_exe_path: format!("runtimes/temurin-21-jre-x64/bin/{JAVA_BIN}"),
        installed_at: "2026-12-19T00:00:00Z".into(),
    };
    let detected = detect_java_runtimes_with_managed(&[], &[rec], new_dir.path());
    let managed = detected.iter().find(|r| r.source == MANAGED_JAVA_SOURCE).unwrap();
    assert_eq!(managed.managed_id.as_deref(), Some("mj-21"));
    assert!(Path::new(&managed.path).starts_with(fs::canonicalize(new_dir.path()).map(|p| PathBuf::from(display_path(&p))).unwrap()));
    assert!(!managed.path.to_lowercase().contains(&old_dir.path().to_string_lossy().to_lowercase()));

    // Marker-only fallback discovery under <data_dir>/runtimes even with empty DB list
    let fallback = detect_java_runtimes_with_managed(&[], &[], new_dir.path());
    assert!(fallback.iter().any(|r| r.source == MANAGED_JAVA_SOURCE && r.managed_id.as_deref() == Some("mj-21")));
    Ok(())
}
```

In `src-tauri/src/tests.rs`:
```rust
#[test]
fn test_migrate_data_dir_copies_runtimes_and_rebases_default_java() {
    let base = TempDir::new().unwrap();
    let old_data = base.path().join("old_data");
    let new_data = base.path().join("new_data");
    let app_data = base.path().join("app_data");
    let ext_java = base.path().join("external_java").join("bin").join("java.exe");
    fs::create_dir_all(old_data.join("vault").join("blobs")).unwrap();
    fs::create_dir_all(old_data.join("runtimes").join("temurin-21-jre-x64").join("bin")).unwrap();
    fs::write(old_data.join("runtimes").join("temurin-21-jre-x64").join("bin").join("java.exe"), b"bin").unwrap();
    fs::write(old_data.join("runtimes").join("temurin-21-jre-x64").join(".craftshelf-managed-java"), b"{}").unwrap();
    fs::create_dir_all(ext_java.parent().unwrap()).unwrap();
    fs::write(&ext_java, b"ext").unwrap();

    let db = Database::open(&old_data.join("craftshelf.db")).unwrap();
    let old_default = old_data.join("runtimes").join("temurin-21-jre-x64").join("bin").join("java.exe");
    db.set_setting("default_java_path", Some(&old_default.to_string_lossy())).unwrap();
    db.upsert_managed_java(&crate::models::ManagedJavaRecord {
        id: "ext-1".into(),
        major_version: 17,
        full_version: "17.0.14".into(),
        image_type: "jre".into(),
        arch: "x64".into(),
        vendor: "Eclipse Adoptium".into(),
        install_dir: base.path().join("external_java").to_string_lossy().to_string(),
        java_exe_path: ext_java.to_string_lossy().to_string(),
        installed_at: "2026-12-19T00:00:00Z".into(),
    }).unwrap();

    crate::core::storage::migrate_data_directory_with_db(Some(&db), &old_data, &app_data, &new_data, false).unwrap();
    assert!(new_data.join("runtimes").join("temurin-21-jre-x64").join("bin").join("java.exe").is_file());

    let migrated_db = Database::open(&new_data.join("craftshelf.db")).unwrap();
    let new_default = migrated_db.get_setting("default_java_path").unwrap().unwrap();
    assert!(new_default.starts_with(&new_data.to_string_lossy().to_string()));
    let ext_row = migrated_db.find_managed_java_by_id("ext-1").unwrap().unwrap();
    assert_eq!(ext_row.java_exe_path, ext_java.to_string_lossy());
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --manifest-path src-tauri/Cargo.toml managed_relative_path_resolves_per_data_dir`
Expected: FAIL (missing `MANAGED_JAVA_SOURCE`, `detect_java_runtimes_with_managed`, etc.).

- [ ] **Step 3: Implement managed detection, path helpers, migration copy/rebase, and call-site updates**

1. `src-tauri/src/core/env_detector.rs`:
   - Add `MANAGED_JAVA_SOURCE`, `MANAGED_JAVA_MARKER`, `resolve_managed_path`, `to_stored_managed_path` (normalize separators to `/` when storing relative path under `data_dir`).
   - Add `MANAGED_JAVA_SOURCE` to `metadata_only` inside `probe_java_executable`.
   - Implement `detect_java_runtimes_with_managed(custom_paths, managed, data_dir)` keeping `detect_java_runtimes(custom_paths)` as a thin wrapper passing `&[]` and `Path::new("")`.
   - Include candidates from `managed` records (resolved via `resolve_managed_path`) with `managed_id = Some(rec.id)`, then scan `data_dir.join("runtimes")` (max depth 1 subdir) for `MANAGED_JAVA_MARKER` (reading `managedId` from JSON if present) so copied portable runtimes are always discovered and deduplicated before system paths.
2. `src-tauri/src/core/storage.rs`:
   - In `migrate_data_directory_with_db`, after copying `vault/`, call `copy_dir_all(&current_dir.join("runtimes"), &target_dir.join("runtimes"))?`.
   - Open `Database::open(&target_db)` after snapshot copy and if `settings.default_java_path` starts with `current_dir.join("runtimes")` (compared via `normalize_path_for_compare`), replace that prefix with `target_dir.join("runtimes")` and save it; leave external paths unchanged.
3. `src-tauri/src/core/game_launcher.rs`, `src-tauri/src/core/version_installer.rs`, `src-tauri/src/commands/versions.rs`:
   - Thread `data_dir: &Path` into `pick_best_java`, `install_new_version`, and `list_installed_versions` so they call `detect_java_runtimes_with_managed(&db.list_custom_javas()?, &db.list_managed_javas()?, data_dir)`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --manifest-path src-tauri/Cargo.toml managed_relative_path_resolves_per_data_dir` and `cargo test --manifest-path src-tauri/Cargo.toml test_migrate_data_dir_copies_runtimes_and_rebases_default_java`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/core/env_detector.rs src-tauri/src/core/storage.rs src-tauri/src/core/game_launcher.rs src-tauri/src/core/version_installer.rs src-tauri/src/commands/versions.rs src-tauri/src/tests.rs
git commit -m "feat(java): integrate managed runtime detection and data dir migration"
```

---

### Task 3: Java Auto-Installer Core (`java_installer.rs`) — Mirrors, Verification, Extraction, Cancel & Uninstall

**Files:**
- Create: `src-tauri/src/core/java_installer.rs`
- Modify: `src-tauri/src/core/mod.rs`
- Test: `src-tauri/src/core/java_installer.rs` (inline `#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes:
  - `AppError::Cancelled`, `ManagedJavaRecord`, `RemoteJavaRelease`, `InstallJavaRequest`, `InstallJavaResult`, `ProgressEvent`, `JavaRuntime`
  - `env_detector::{MANAGED_JAVA_MARKER, MANAGED_JAVA_SOURCE, probe_java_executable, resolve_managed_path, to_stored_managed_path, detect_java_runtimes_with_managed, display_path}`
  - `version_scanner::safe_join_under`, `version_installer::{TempFile, StagingDir}`
  - `marketplace::detect_windows_system_proxy`, `game_launcher::RunningGameRegistry`
- Produces:
  - `pub const SUPPORTED_JAVA_MAJORS: [u32; 5] = [21, 17, 8, 11, 25];`
  - `pub fn validate_major_version(major: u32) -> AppResult<u32>`
  - `pub fn validate_image_type(image_type: &str) -> AppResult<&'static str>`
  - `pub fn default_java_install_root(data_dir: &Path) -> PathBuf`
  - `pub fn effective_java_install_root(db: &Database, data_dir: &Path, override_dir: Option<&str>) -> AppResult<PathBuf>`
  - `pub async fn fetch_remote_java_releases(mirror: &str, image_type: &str) -> AppResult<Vec<RemoteJavaRelease>>`
  - `pub async fn install_java_runtime<F>(db: &Database, data_dir: &Path, running_games: &RunningGameRegistry, mirror: &str, req: &InstallJavaRequest, cancel_flag: Arc<AtomicBool>, on_progress: F) -> AppResult<InstallJavaResult> where F: Fn(ProgressEvent) + Send + Sync`
  - `pub fn uninstall_managed_java(db: &Database, data_dir: &Path, running_games: &RunningGameRegistry, managed_id: Option<&str>, install_dir: &str) -> AppResult<Vec<JavaRuntime>>`

- [ ] **Step 1: Write unit tests covering parsers, security, cancellation, rollback, and uninstall in `src-tauri/src/core/java_installer.rs`**

Add `pub mod java_installer;` in `src-tauri/src/core/mod.rs` and create `src-tauri/src/core/java_installer.rs` with failing test stubs asserting:
1. `test_parse_tuna_directory_and_sha256_txt`: parses realistic TUNA HTML listing containing `.msi`, `.zip`, `.zip.sha256.txt`, `.sig` for multiple versions (`21.0.5_11` vs `21.0.6_7`, and `8u432b06` vs `8u442b06`), picks latest `.zip`, derives `full_version`, and validates `parse_sha256_txt` accepts valid 64-hex and rejects malformed/empty content.
2. `test_parse_adoptium_assets_json`: parses Adoptium v3 JSON array selecting `.zip` binary (`package.link`, `package.checksum`, `package.size`, `version.openjdk_version`) and rejects entries lacking valid 64-hex `checksum` (fail-closed).
3. `test_arch_candidates_arm64_falls_back_to_x64`: `candidate_arches_for_host("aarch64", 8)` yields `["x64"]` (or `["arm64", "x64"]` with `x64` fallback), while `candidate_arches_for_host("x86_64", 21)` yields `["x64"]`.
4. `test_extract_zip_strips_top_dir_and_rejects_zip_slip`: valid Temurin-style ZIP (`jdk-21.0.6+7-jre/bin/java.exe`, `jdk-21.0.6+7-jre/release`) extracts directly to `<staging>/bin/java.exe`; malicious ZIP (`../escape.txt` or `/abs/bad.txt`) returns `Err(AppError::InvalidInput(_))`.
5. `test_extract_zip_respects_cancel_flag`: pre-set `AtomicBool(true)` returns `Err(AppError::Cancelled(_))` without extracting files.
6. `test_atomic_swap_preserves_existing_runtime_on_failure_and_replaces_on_success`: verifies replacing an existing `install_dir` swaps cleanly and leaves old dir untouched if staging validation fails.
7. `test_uninstall_security_and_cross_drive_isolation`:
   - Rejects unmarked directory (no `.craftshelf-managed-java`) and drive root.
   - Rejects directory not registered in `managed_javas` and outside `<data_dir>/runtimes`.
   - Portable copy test: two dirs (`dir_a/runtimes/temurin-21-jre-x64` and `dir_b/runtimes/temurin-21-jre-x64`) with same `managed_id`; calling `uninstall_managed_java` under `data_dir = dir_b` with `install_dir = dir_b/...` deletes ONLY `dir_b` and leaves `dir_a` untouched.
   - Clears `settings.default_java_path` when it pointed into the uninstalled directory.
8. `test_effective_install_root_rejects_relative_path`: relative `override_dir` like `"./java"` returns `Err(AppError::InvalidInput(_))`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --manifest-path src-tauri/Cargo.toml java_installer::tests`
Expected: FAIL (unimplemented functions).

- [ ] **Step 3: Implement `src-tauri/src/core/java_installer.rs`**

Implement all functions per Spec §5.2–§5.4:
- **Clients**: `build_metadata_client()` (`connect_timeout(15s)`, `timeout(25s)`, system proxy) and `build_download_client()` (`connect_timeout(15s)`, `read_timeout(45s)`, no total timeout, system proxy).
- **Source resolvers**:
  - `resolve_from_tuna(client, major, image_type, arch) -> AppResult<RemoteJavaRelease>` (parses TUNA HTML `href`s, picks newest `.zip` via numeric version tuple key, fetches `{file_name}.sha256.txt`, fail-closed if missing/invalid 64-hex).
  - `resolve_from_adoptium_api(client, major, image_type, arch) -> AppResult<RemoteJavaRelease>` (queries `https://api.adoptium.net/v3/assets/latest/{major}/hotspot?os=windows&architecture={arch}&image_type={image_type}&vendor=eclipse`, fail-closed if no `.zip` or invalid 64-hex `checksum`).
  - `fetch_remote_java_releases(mirror, image_type)`: resolves `SUPPORTED_JAVA_MAJORS` concurrently with `futures_util::stream::iter(...).buffer_unordered(5)`, ordering TUNA first when `mirror == "bmclapi"` and Adoptium first when `mirror == "official"`, falling back to the secondary source and `arm64 -> x64` arch fallback per major; skips individual failures unless all fail.
- **Install pipeline (`install_java_runtime`)**:
  - Validate `major_version`, `image_type`, and `effective_java_install_root` (absolute path, create_dir_all, write-probe test).
  - Compute `install_dir = root.join(format!("temurin-{major}-{image_type}-{arch}"))`; reject if any running game's `java_path` is inside `install_dir`.
  - Try sources in mirror priority order (`[Primary, Secondary]`):
    - Resolve release (must include valid 64-hex SHA-256).
    - Stream download to `TempFile` in `root` while hashing SHA-256 incrementally, checking `cancel_flag` every chunk (if cancelled -> return `AppError::Cancelled` immediately without fallback!), emitting `task-progress` (`task: "install-java"`, `5..=80`, throttled every 150ms).
    - Compare computed SHA-256 against expected (case-insensitive). Mismatch -> error and try next source.
    - Extract ZIP into `StagingDir` in `root` (strip single common top-level directory, `safe_join_under` Zip-Slip check, `cancel_flag` per entry, emit `80..=95`), write `.craftshelf-managed-java` JSON marker (`managedId`, `majorVersion`, `fullVersion`, `imageType`, `arch`, `installedAt`).
    - Probe `<staging>/bin/java.exe` via `env_detector::probe_java_executable(..., MANAGED_JAVA_SOURCE)` to confirm valid runtime.
    - Atomic backup-and-swap `staging -> install_dir` (restore backup on rename failure).
    - Upsert `managed_javas` (storing relative path via `to_stored_managed_path` when inside `data_dir`), optionally update `settings.java_install_dir` and `settings.default_java_path`, emit 100%, return `InstallJavaResult`.
- **Uninstall (`uninstall_managed_java`)**:
  - Enforce all 5 safety checks from Spec §5.4 (target ownership match via DB or direct child of `<data_dir>/runtimes` with marker, running-game occupancy check, non-root + marker file check before `remove_dir_all`, DB row deletion, clear `default_java_path` if pointing inside `install_dir`), return `detect_java_runtimes_with_managed`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test --manifest-path src-tauri/Cargo.toml java_installer::tests`
Expected: PASS (all 8+ tests pass).

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/core/java_installer.rs src-tauri/src/core/mod.rs
git commit -m "feat(java): implement Adoptium/TUNA auto-installer, verification, cancel, and safe uninstall"
```

---

### Task 4: Tauri Commands & `AppState` Install Lock / Cancel Registry

**Files:**
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/src/commands/env.rs`
- Test: `src-tauri/src/tests.rs` (verify full Rust test suite & install guard behavior)

**Interfaces:**
- Consumes: `java_installer::{fetch_remote_java_releases, install_java_runtime, uninstall_managed_java, effective_java_install_root}`, `env_detector::detect_java_runtimes_with_managed`
- Produces (Tauri invoke commands):
  - `fetch_remote_java_releases(image_type: Option<String>) -> AppResult<Vec<RemoteJavaRelease>>`
  - `install_java_runtime(req: InstallJavaRequest) -> AppResult<InstallJavaResult>`
  - `cancel_java_install() -> AppResult<bool>`
  - `uninstall_managed_java(managed_id: Option<String>, install_dir: String) -> AppResult<Vec<JavaRuntime>>`
  - `set_java_install_dir(path: Option<String>) -> AppResult<AppConfig>`

- [ ] **Step 1: Add `java_install_cancel` lock to `AppState` and implement commands**

1. `src-tauri/src/lib.rs`:
   - Add `pub java_install_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>` to `AppState` (initialized to `Arc::new(Mutex::new(None))`).
   - Register the 5 new commands in `tauri::generate_handler![...]`.
2. `src-tauri/src/commands/env.rs`:
   - Update `scan_java_runtimes` and `add_custom_java` to load `managed_javas` + `state.storage.data_dir()` and call `env_detector::detect_java_runtimes_with_managed`.
   - Implement `fetch_remote_java_releases` reading `download_mirror` (default `"bmclapi"`).
   - Implement `install_java_runtime` using an RAII `InstallSlotGuard` that acquires `state.java_install_cancel` (returning `AppError::InvalidInput("当前已有 Java 安装任务正在进行，请等待完成或先取消")` if `Some`), stores a fresh `Arc<AtomicBool>`, emits `"task-progress"` via `app.emit`, and clears the slot to `None` on drop.
   - Implement `cancel_java_install` setting `flag.store(true, Ordering::Relaxed)` if a task is active and returning `Ok(true)` / `Ok(false)`.
   - Implement `uninstall_managed_java` running on `spawn_blocking` and delegating to `java_installer::uninstall_managed_java`.
   - Implement `set_java_install_dir` validating non-empty absolute path (creating directory if needed + verifying writable) or clearing to `None` (reset to default), returning updated `AppConfig`.

- [ ] **Step 2: Run full Rust test suite**

Run: `cargo test --manifest-path src-tauri/Cargo.toml`
Expected: PASS (0 failures, 0 compiler errors).

- [ ] **Step 3: Commit**

```bash
git add src-tauri/src/lib.rs src-tauri/src/commands/env.rs
git commit -m "feat(java): expose Java auto-install, cancel, uninstall, and dir commands"
```

---

### Task 5: Frontend Types, API Bindings & Zustand Store Auto-Detect / Launch Interception

**Files:**
- Modify: `src/types/index.ts`
- Modify: `src/api/tauri.ts`
- Modify: `src/store/useAppStore.ts`

**Interfaces:**
- Consumes: Tauri commands from Task 4
- Produces:
  - Types in `src/types/index.ts`: `AppConfig.javaInstallDir`, `JavaRuntime.managedId`, `JavaRuntime.installDir`, `RemoteJavaRelease`, `InstallJavaRequest`, `InstallJavaResult`, `MissingJavaPrompt`
  - API helpers in `src/api/tauri.ts`: `fetchRemoteJavaReleases`, `installJavaRuntime`, `cancelJavaInstall`, `uninstallManagedJava`, `setJavaInstallDir`
  - Store state & actions in `src/store/useAppStore.ts`:
    - `installingJava: boolean`
    - `showInstallJavaModal: boolean`
    - `installJavaInitialMajor: number | null`
    - `missingJavaPrompt: MissingJavaPrompt | null`
    - `openInstallJavaModal: (initialMajor?: number | null) => void`
    - `closeInstallJavaModal: () => void`
    - `dismissMissingJavaPrompt: (suppressFutureStartup?: boolean) => void`
    - `installJavaRuntime: (req: InstallJavaRequest) => Promise<InstallJavaResult | null>`
    - `cancelJavaInstall: () => Promise<void>`
    - `uninstallManagedJava: (managedId: string | null, installDir: string) => Promise<boolean>`
    - `setJavaInstallDir: (path: string | null) => Promise<boolean>`

- [ ] **Step 1: Update `src/types/index.ts` and `src/api/tauri.ts`**

Add the new fields and interfaces matching Rust `camelCase` JSON serialization, plus `MissingJavaPrompt`:
```ts
export interface MissingJavaPrompt {
  reason: "startup" | "launch";
  requiredMajor: number;
  recommendedMajor: number;
  versionId?: string;
  mcVersion?: string;
  message: string;
  pendingLaunch?: LaunchGameRequest;
}
```
Wire all 5 new `invoke(...)` methods in `src/api/tauri.ts`.

- [ ] **Step 2: Update `src/store/useAppStore.ts`**

1. Implement `installJavaRuntime`, `cancelJavaInstall`, `uninstallManagedJava`, `setJavaInstallDir`, modal open/close & prompt dismiss actions (refreshing `javaRuntimes`, `config`, and `installedVersions` after install/uninstall; suppressing error toast when cancelled and showing `info` toast `"已取消 Java 安装"` instead).
2. Helper `isUsableJava(rt: JavaRuntime)`: returns `rt.valid && rt.source !== ".minecraft 内置" && rt.source !== "官方启动器内置"`.
3. In `refreshEnvironment`: after `refreshInstalledVersions` completes on the **first** environment scan of the session (`!hasCheckedInitialJava`), set `hasCheckedInitialJava: true`; if `javaRuntimes.filter(isUsableJava).length === 0` and `localStorage.getItem("craftshelf_suppress_no_java_prompt") !== "1"`, open `missingJavaPrompt` with `reason: "startup"`, recommending the most-common `javaCompat.recommendedMajor` among `installedVersions` (or `21` if none).
4. In `launchGameVersion(req)`:
   - Before invoking `api.launchGame(req)`, if `!req.javaPath`, look up the matching version in `installedVersions` (`id === req.versionId && normalizePathForCompare(rootPath) === normalizePathForCompare(req.rootPath)`). If `ver && ver.javaCompat.status !== "ok"`, set `missingJavaPrompt` with `reason: "launch"`, `pendingLaunch: req`, `requiredMajor`, `recommendedMajor`, `versionId`, `mcVersion`, `message` and return early without error toast.
   - As a fallback if `api.launchGame` still rejects with a missing-Java error string (`缺少兼容环境` or `建议使用 Java 8`), open `missingJavaPrompt` instead of only showing an error toast.
5. Also ensure `config` merge in `refreshEnvironment` preserves `javaInstallDir: freshConfig.javaInstallDir`.

- [ ] **Step 3: Verify TypeScript compiles cleanly**

Run: `npx tsc --noEmit`
Expected: PASS (0 type errors).

- [ ] **Step 4: Commit**

```bash
git add src/types/index.ts src/api/tauri.ts src/store/useAppStore.ts
git commit -m "feat(java): add frontend types, IPC bindings, and store auto-detect/launch hooks"
```

---

### Task 6: Frontend Modals (`InstallJavaModal.tsx` & `MissingJavaModal.tsx`) & `App.tsx` Wiring

**Files:**
- Create: `src/components/modals/InstallJavaModal.tsx`
- Create: `src/components/modals/MissingJavaModal.tsx`
- Modify: `src/App.tsx`

**Interfaces:**
- Consumes: store actions/state from Task 5, `api.fetchRemoteJavaReleases`, `api.pickFolder`, `useEscapeKey`, `formatBytes`, `joinPath`, `Tooltip`.
- Produces:
  - `InstallJavaModal({ initialMajor, onClose, onInstalled })`
  - `MissingJavaModal({ prompt, onClose })`

- [ ] **Step 1: Create `src/components/modals/InstallJavaModal.tsx`**

Follow existing CraftShelf modal conventions (`InstallVersionModal` / `SettingsModal` backdrop, `.card`, `.btn`, `useEscapeKey(onClose, installing)`):
- Fetches `api.fetchRemoteJavaReleases(imageType)` on mount and when `imageType` (`"jre" | "jdk"`) changes; shows loading skeleton and retry on failure.
- Displays 3 primary cards (**Java 21**, **Java 17**, **Java 8**) with MC version hint, latest `fullVersion`, `fileSize` (via `formatBytes`), `arch` badge, and local status badge (`已托管` / `本机已有`).
- Collapsible section「更多 LTS 版本」for **Java 11** and **Java 25**.
- Install root directory picker:
  - Defaults to `config.javaInstallDir ?? joinPath(config.dataDir, "runtimes")`.
  - Buttons: 「选择目录」(`api.pickFolder`), 「恢复默认」.
  - Checkbox: 「将此目录设为默认 Java 安装目录」(`saveAsDefaultDir`, auto-checked when user picks a different directory).
  - Live target folder preview: `joinPath(effectiveRoot, "temurin-${major}-${imageType}-${arch}")`.
- Progress bar reading global `progress` when `progress?.task === "install-java"`, paired with explicit **「取消安装」** button calling `cancelJavaInstall()`.
- Error callout with retry button on failure.

- [ ] **Step 2: Create `src/components/modals/MissingJavaModal.tsx`**

- Renders tailored content for `prompt.reason === "launch"` vs `"startup"`:
  - `launch`: Title `启动「${prompt.versionId}」需要 Java ${prompt.recommendedMajor}`, explains compatibility requirement, primary CTA **「一键安装 Java ${prompt.recommendedMajor} 并启动」** (installs JRE, refreshes, closes prompt, then automatically calls `launchGameVersion(prompt.pendingLaunch)`).
  - `startup`: Title `未检测到本机 Java 运行环境`, primary CTA **「一键安装 Java ${prompt.recommendedMajor}（推荐）」**, includes checkbox `启动时不再自动提醒` wired to `dismissMissingJavaPrompt(suppress)`.
- Inline expandable/compact install directory row allowing users to change the target folder right inside the prompt (`api.pickFolder`), plus secondary button **「选择其他版本 / 完整选项」** (closes prompt and calls `openInstallJavaModal(prompt.recommendedMajor)`).
- While installing: displays live progress bar (`progress.task === "install-java"`) and **「取消安装」** button; disables accidental backdrop/Escape dismissal while installing.

- [ ] **Step 3: Mount both modals globally in `src/App.tsx`**

Read `showInstallJavaModal`, `installJavaInitialMajor`, `closeInstallJavaModal`, `missingJavaPrompt`, `dismissMissingJavaPrompt` from `useAppStore` and render `<InstallJavaModal />` and `<MissingJavaModal />` alongside existing modals.

- [ ] **Step 4: Verify TypeScript compiles cleanly**

Run: `npx tsc --noEmit`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/components/modals/InstallJavaModal.tsx src/components/modals/MissingJavaModal.tsx src/App.tsx
git commit -m "feat(java): add InstallJavaModal and MissingJavaModal"
```

---

### Task 7: Integrate Manager UI into `EnvironmentView`, `VersionsView` & `InstallVersionModal`, Then Full Verification

**Files:**
- Modify: `src/components/EnvironmentView.tsx`
- Modify: `src/components/VersionsView.tsx`
- Modify: `src/components/modals/InstallVersionModal.tsx`

**Interfaces:**
- Consumes: store actions (`openInstallJavaModal`, `uninstallManagedJava`, `setJavaInstallDir`) and `javaRuntimes` / `config` from Task 5 & 6.

- [ ] **Step 1: Upgrade Java section in `src/components/EnvironmentView.tsx`**

1. Card header actions: add primary/accent button **「在线安装 Java」** calling `openInstallJavaModal(null)` alongside 「手动添加 Java」 and 「恢复自动选择」.
2. Add compact default Java install directory bar directly below the Java card header showing `config?.javaInstallDir ?? joinPath(config.dataDir, "runtimes")` (with `默认` / `自定义` badge), plus 「更改目录」「打开目录」「恢复默认」 buttons.
3. For each `rt` in `javaRuntimes`:
   - Highlight `"CraftShelf 托管"` badge with `badge-accent`.
   - Add 「打开所在目录」 icon button (`api.openFolderInExplorer(rt.installDir ?? ...)`).
   - When `rt.managedId || rt.source === "CraftShelf 托管"`: add 「卸载」 trash icon button with inline 2-step confirmation (`卸载此 Java？ [确认卸载] [取消]`, matching `VersionsView` delete pattern) calling `uninstallManagedJava(rt.managedId, rt.installDir)`.
4. Empty state: make **「一键在线安装 Java」** the primary CTA alongside 「手动添加 Java」.

- [ ] **Step 2: Add quick-install button to `src/components/VersionsView.tsx`**

On the Java compat indicator bar (lines ~584–604), when `ver.javaCompat.status !== "ok"`, render a compact button on the right side:
- Label: `安装 Java ${ver.javaCompat.recommendedMajor}`
- On click: `openInstallJavaModal(ver.javaCompat.recommendedMajor)`.

- [ ] **Step 3: Add Forge/NeoForge missing-Java callout in `src/components/modals/InstallVersionModal.tsx`**

Compute required Java major for `selectedMc` (21 for `1.20.5+`/`1.21+`, 17 for `1.18–1.20.4`, 16/17 for `1.17`, 8 for `<= 1.16.5`). When `loaderKind === "forge" || loaderKind === "neoforge"` and no usable runtime in `javaRuntimes` satisfies it (Java 8 exact for `<= 1.16.5`, `>= req` otherwise), render an amber `.callout` warning with an inline button **「先一键安装 Java {req}」** calling `openInstallJavaModal(req)`.

- [ ] **Step 4: Run full backend tests & frontend production build**

Run:
- `cargo test --manifest-path src-tauri/Cargo.toml`
- `npm run build`
Expected: Both exit 0 with all Rust unit/integration tests passing and Vite/TypeScript production bundle succeeding with zero errors.

- [ ] **Step 5: Commit**

```bash
git add src/components/EnvironmentView.tsx src/components/VersionsView.tsx src/components/modals/InstallVersionModal.tsx
git commit -m "feat(java): wire Java manager UI and missing-Java quick-install triggers"
```
