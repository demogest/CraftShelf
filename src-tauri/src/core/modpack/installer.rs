use crate::core::app_config::get_curseforge_api_key;
use crate::core::env_detector::{
    check_java_requirement, detect_java_runtimes_with_managed, resolve_default_java_path,
};
use crate::core::fs_safety;
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::modpack::archive::{
    extract_entry_to_file_capped, index_zip_entries, is_disabled_jar_name, is_mod_jar_name,
    MAX_PACK_SINGLE_FILE_BYTES, MAX_PACK_TOTAL_BYTES,
};
use crate::core::modpack::detect::detect_and_parse_modpack;
use crate::core::modpack::hash::compute_file_hashes;
use crate::core::modpack::remote::{
    build_modpack_download_client, download_remote_file_verified, resolve_curseforge_files,
    DownloadJob, DownloadVerifySpec,
};
use crate::core::modpack::{
    clean_loader_version, normalize_loader_kind, sanitize_version_name, ParsedModpack,
    RemotePackFile,
};
use crate::core::storage::CasStorage;
use crate::core::version_installer::{
    fetch_single_addon_options, install_new_version, DownloadContext,
};
use crate::core::version_scanner::validate_version_id;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    CompleteManualModsResult, CreatePresetInput, InstallModpackRequest, InstallModpackResult,
    InstallVersionRequest, ManualModItem, ModpackFormat, ModpackPreview, ModpackPreviewItem,
    ProgressEvent,
};
use futures_util::stream::{self, StreamExt};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use zip::ZipArchive;

/// Preview any supported modpack archive without modifying disk or database.
pub fn preview_modpack(
    db: &Database,
    storage: &CasStorage,
    pack_path: &Path,
) -> AppResult<ModpackPreview> {
    let parsed = detect_and_parse_modpack(pack_path)?;

    let mut bundled_paths_lower: HashSet<String> =
        HashSet::with_capacity(parsed.bundled_mods.len());
    let mut mods_preview: Vec<ModpackPreviewItem> = Vec::new();
    let mut already_in_library = 0usize;
    let mut total_size = parsed.override_total_bytes;

    for b in &parsed.bundled_mods {
        bundled_paths_lower.insert(b.target_rel_path.to_ascii_lowercase());
        total_size = total_size.saturating_add(b.file_size);
        let in_lib = match b.expected_sha256.as_deref() {
            Some(h) => db.mod_exists(h)? && storage.blob_path(h)?.is_file(),
            None => false,
        };
        if in_lib {
            already_in_library += 1;
        }
        mods_preview.push(ModpackPreviewItem {
            name: b
                .display_name
                .clone()
                .unwrap_or_else(|| strip_jar_ext(&b.file_name).to_string()),
            file_name: b.file_name.clone(),
            version: b.version.clone().unwrap_or_default(),
            source_kind: "bundled".to_string(),
            enabled: b.enabled,
            file_size: b.file_size,
            already_in_library: in_lib,
        });
    }

    // Count only remote items NOT already provided by a bundled JAR in the archive
    let mut remote_mod_count = 0usize;
    let mut cf_remote_count = 0usize;
    let mut shadowed_by_bundled = 0usize;

    for rf in &parsed.remote_files {
        match rf {
            RemotePackFile::DirectUrl {
                target_rel_path,
                file_size,
                display_name,
                ..
            } => {
                if bundled_paths_lower.contains(&target_rel_path.to_ascii_lowercase()) {
                    shadowed_by_bundled += 1;
                    continue;
                }
                remote_mod_count += 1;
                total_size = total_size.saturating_add(*file_size);
                let fname = target_rel_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(target_rel_path)
                    .to_string();
                mods_preview.push(ModpackPreviewItem {
                    name: display_name
                        .clone()
                        .unwrap_or_else(|| strip_jar_ext(&fname).to_string()),
                    file_name: fname,
                    version: String::new(),
                    source_kind: "modrinth".to_string(),
                    enabled: true,
                    file_size: *file_size,
                    already_in_library: false,
                });
            }
            RemotePackFile::CurseForge {
                project_id,
                file_id,
                required,
            } => {
                remote_mod_count += 1;
                cf_remote_count += 1;
                mods_preview.push(ModpackPreviewItem {
                    name: format!("CurseForge #{project_id}"),
                    file_name: format!("cf-{project_id}-{file_id}.jar"),
                    version: format!("file {file_id}"),
                    source_kind: "curseforge".to_string(),
                    enabled: *required,
                    file_size: 0,
                    already_in_library: false,
                });
            }
        }
    }

    let has_cf_key = get_curseforge_api_key(db)?.is_some();
    let needs_curseforge_key = cf_remote_count > 0 && !has_cf_key;
    let matching_installed_packs =
        super::upgrade::find_matching_installed_modpacks(db, storage, pack_path, &parsed)?;

    let mut warnings = parsed.warnings;
    if shadowed_by_bundled > 0 {
        warnings.push(format!(
            "已检测到 {shadowed_by_bundled} 个模组同时存在于包内内置目录与在线清单中，安装时将优先使用内置 JAR。"
        ));
    }
    if needs_curseforge_key {
        warnings.push(format!(
            "该整合包包含 {cf_remote_count} 个需通过 CurseForge 接口拉取的模组，当前未配置 CurseForge API Key。你可以先配置 Key，或直接继续安装内置内容并在完成后手动补齐。"
        ));
    }

    let safe_name = sanitize_version_name(&parsed.name, "ImportedModpack");

    Ok(ModpackPreview {
        file_path: pack_path.to_string_lossy().to_string(),
        format: parsed.format,
        format_label: parsed.format.display_label().to_string(),
        name: safe_name,
        pack_version: parsed.pack_version,
        author: parsed.author,
        description: parsed.description,
        mc_version: parsed.mc_version.unwrap_or_default(),
        loader: parsed.loader.unwrap_or_default(),
        loader_version: parsed.loader_version.unwrap_or_default(),
        optifine_version: parsed.optifine_version,
        accent_color: parsed.accent_color.unwrap_or_else(|| "#10B981".to_string()),
        min_memory_mb: parsed.min_memory_mb,
        bundled_mod_count: parsed.bundled_mods.len(),
        remote_mod_count,
        already_in_library,
        override_file_count: parsed.override_file_count,
        override_total_bytes: parsed.override_total_bytes,
        total_size,
        needs_mc_confirm: parsed.needs_mc_confirm,
        needs_curseforge_key,
        warnings,
        mods: mods_preview,
        matching_installed_packs,
    })
}

/// Information recorded after Stage 1 (bundled JARs & overrides extracted).
pub(super) struct BundledExtractOutcome {
    pub(super) overrides: Vec<String>,
    bundled_mods_installed: usize,
    reused_from_library: usize,
    overrides_extracted: usize,
    installed_rel_paths: HashSet<String>,
    installed_sha256: HashSet<String>,
    installed_sha512: HashSet<String>,
    installed_sha1: HashSet<String>,
    /// `(mod_hash, file_name, enabled)` for creating linked CraftShelf preset.
    pub(super) preset_mods: Vec<(String, String, bool)>,
    notes: Vec<String>,
}

/// A remote file ready to be downloaded (after bundled-JAR filtering & CF API resolution).
#[derive(Debug, Clone)]
pub(super) struct PendingRemoteDownload {
    display_name: String,
    pub(super) target_rel_path: String,
    pub(super) is_mod_jar: bool,
    pub(super) file_name: String,
    pub(super) enabled: bool,
    pub(super) urls: Vec<String>,
    pub(super) sha512: Option<String>,
    pub(super) sha1: Option<String>,
    pub(super) md5: Option<String>,
    fingerprint: Option<u32>,
    pub(super) expected_size: Option<u64>,
    cf_project_id: Option<u64>,
    cf_file_id: Option<u64>,
    download_page_url: Option<String>,
}

fn check_cancel(flag: &AtomicBool) -> AppResult<()> {
    if flag.load(Ordering::Acquire) {
        return Err(AppError::Cancelled(
            "整合包安装已取消，未完成的版本请在游戏版本页检查".into(),
        ));
    }
    Ok(())
}

type PresetEntries = Vec<(String, String, bool)>;
type DeployCommit = (
    usize,
    Vec<String>,
    PresetEntries,
    Vec<ManualModItem>,
    Vec<String>,
);
type PresetCommit = (usize, PresetEntries, Vec<ManualModItem>, Vec<String>);

struct DownloadStage(PathBuf);
impl DownloadStage {
    fn keep(mut self) {
        self.0.clear();
    }
}

impl Drop for DownloadStage {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

pub(super) fn disk_name(name: &str, enabled: bool) -> String {
    if !enabled && !is_disabled_jar_name(name) {
        format!("{name}.disabled")
    } else {
        name.into()
    }
}

fn store_download(
    storage: &CasStorage,
    path: &Path,
    expected: &str,
) -> AppResult<(String, u64, bool)> {
    let mut file = File::open(path)?;
    storage.store_blob_from_reader(&mut file, u64::MAX, Some(expected))
}

fn commit_override(src: &Path, root: &Path, rel: &str, failed: &mut Vec<String>) -> usize {
    let result = (|| -> AppResult<()> {
        let dest = fs_safety::safe_join(root, rel)?;
        let parent = dest
            .parent()
            .ok_or_else(|| AppError::InvalidInput(rel.into()))?;
        fs::create_dir_all(parent)?;
        if fs::rename(src, &dest).is_err() {
            // Cross-volume: copy to a sibling first so a partial copy never replaces an existing file.
            let tmp = parent.join(format!(".override-{}.tmp", Uuid::new_v4()));
            if let Err(e) = fs::copy(src, &tmp).and_then(|_| fs::rename(&tmp, &dest)) {
                let _ = fs::remove_file(tmp);
                return Err(e.into());
            }
            let _ = fs::remove_file(src);
        }
        Ok(())
    })();
    match result {
        Ok(()) => 1,
        Err(e) => {
            failed.push(format!("{rel} ({e})，暂存文件: {}", src.display()));
            0
        }
    }
}

fn finish_preset(
    db: &Database,
    storage: &CasStorage,
    id: &str,
    mods: &[(String, String, bool)],
    dir: Option<&Path>,
    cancel: &AtomicBool,
) -> AppResult<crate::models::PresetSummary> {
    let result = (|| {
        for (hash, name, enabled) in mods {
            check_cancel(cancel)?;
            storage.verify_blob(hash)?;
            db.add_mod_to_preset(id, hash, name, *enabled)?;
        }
        let mut summary = db.get_preset_summary(id)?;
        check_cancel(cancel)?;
        if let Some(dir) = dir {
            // Keep activation as the final fallible step so cleanup cannot lose a previous binding.
            db.set_active_preset_for_dir(dir, id)?;
            summary.is_active_in_dir = summary
                .target_mods_dir
                .as_deref()
                .is_some_and(|target| crate::core::storage::paths_equal(Path::new(target), dir));
        }
        Ok(summary)
    })();
    if result.is_err() {
        if let Err(e) = db.delete_preset(id) {
            eprintln!("清理未完成预设 {id} 失败: {e}");
        }
    }
    result
}

/// Install a modpack either as a fully playable isolated game version (`deploy_version`)
/// or as a CraftShelf mod preset (`preset_only`), strictly prioritizing bundled JARs.
#[cfg(test)]
pub async fn install_modpack<F>(
    db: Arc<Database>,
    storage: Arc<CasStorage>,
    _lock: Arc<std::sync::RwLock<()>>,
    cancel: Arc<AtomicBool>,
    req: InstallModpackRequest,
    on_progress: F,
) -> AppResult<InstallModpackResult>
where
    F: Fn(ProgressEvent) + Send + Sync + 'static,
{
    check_cancel(&cancel)?;
    let job = DownloadJob::test(storage.data_dir());
    let result = install_managed(&job, db, storage, req, on_progress).await;
    job.finish(result)
}

pub(crate) async fn install_managed<F>(
    job: &DownloadJob,
    db: Arc<Database>,
    storage: Arc<CasStorage>,
    req: InstallModpackRequest,
    on_progress: F,
) -> AppResult<InstallModpackResult>
where
    F: Fn(ProgressEvent) + Send + Sync + 'static,
{
    job.task.wait_if_paused().await?;
    let cancel_flag = job.task.cancel_flag();
    let _pending = storage.reserve_install()?;
    check_cancel(&cancel_flag)?;
    let start = Instant::now();
    let on_progress = Arc::new(on_progress);
    let deploy_mode = !req.mode.eq_ignore_ascii_case("preset_only");
    let init_stage = if deploy_mode { "env" } else { "bundled" };
    on_progress(
        ProgressEvent::new("install-modpack", 1, 100, "正在读取并解析整合包清单...")
            .with_stage(init_stage),
    );
    let pack_path = PathBuf::from(req.file_path.trim());
    let parsed = {
        let p = pack_path.clone();
        tauri::async_runtime::spawn_blocking(move || detect_and_parse_modpack(&p))
            .await
            .map_err(|e| AppError::Other(format!("解析整合包异常: {e}")))??
    };

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled("用户已取消整合包安装".into()));
    }

    // ------------------------------------------------------------------
    // Branch 1: preset_only (no MC version installation)
    // ------------------------------------------------------------------
    if !deploy_mode {
        return install_modpack_preset_only(
            job,
            db,
            storage,
            cancel_flag,
            parsed,
            req,
            on_progress,
            start,
        )
        .await;
    }

    // ------------------------------------------------------------------
    // Branch 2: deploy_version (Install isolated MC + Loader + Bundled + Remote + Preset)
    // ------------------------------------------------------------------
    let root_str = req
        .root_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput("请先选择目标 .minecraft 游戏根目录后再部署整合包。".into())
        })?
        .to_string();
    let root_path = PathBuf::from(&root_str);
    fs::create_dir_all(&root_path)?;

    let mc_version = req.mc_version.trim().to_string();
    if mc_version.is_empty() {
        return Err(AppError::InvalidInput(
            "缺少 Minecraft 游戏版本，请在预览弹窗中选择对应版本。".into(),
        ));
    }
    validate_version_id(&mc_version)?;

    let version_name = sanitize_version_name(req.version_name.trim(), &parsed.name);
    validate_version_id(&version_name)?;

    let check_version = || -> AppResult<PathBuf> {
        let dir = crate::core::destructive_guard::validate_managed_version_dir(
            &root_path,
            &version_name,
        )?;
        crate::core::destructive_guard::ensure_version_not_running(
            &job.games,
            &root_path,
            &version_name,
            "部署整合包",
        )?;
        Ok(dir)
    };
    let target_ver_dir = check_version()?;
    if target_ver_dir.exists() {
        return Err(AppError::InvalidInput(format!(
            "游戏版本「{version_name}」已存在，请修改版本名称后重试。"
        )));
    }

    let loader_kind = req.loader_kind.as_deref().and_then(normalize_loader_kind);
    let mut loader_version = req
        .loader_version
        .as_deref()
        .map(|v| {
            loader_kind
                .as_deref()
                .map(|k| clean_loader_version(k, v, Some(&mc_version)))
                .unwrap_or_else(|| v.trim().to_string())
        })
        .filter(|s| !s.is_empty());

    let mirror = db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());

    let mut notes = Vec::new();

    // Auto-resolve loader_version when loader_kind is chosen without an explicit version
    if let Some(ref lk) = loader_kind {
        if loader_version.is_none() {
            on_progress(
                ProgressEvent::new(
                    "install-modpack",
                    2,
                    100,
                    format!("正在查询 Minecraft {mc_version} 兼容的 {lk} 推荐版本..."),
                )
                .with_stage("env"),
            );
            job.task.wait_if_paused().await?;
            let list =
                fetch_single_addon_options(&mirror, &mc_version, lk, Some(&job.scheduler)).await?;
            let picked = list
                .iter()
                .find(|o| o.recommended)
                .or_else(|| list.first())
                .ok_or_else(|| {
                    AppError::NotFound(format!(
                        "未找到适用于 Minecraft {mc_version} 的 {lk} 加载器版本，请手动检查版本与加载器组合。"
                    ))
                })?;
            loader_version = Some(picked.version.clone());
            notes.push(format!("已自动匹配 {lk} 推荐版本 {}", picked.version));
        }
    }

    if cancel_flag.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled("用户已取消整合包安装".into()));
    }

    // Stage overrides outside versions/. The version installer enters Committing
    // immediately before publishing its directory, so all pack downloads go first.
    job.task.wait_if_paused().await?;
    let ver_dir = root_path.join(format!(".craftshelf-pack-{}", Uuid::new_v4()));
    fs::create_dir(&ver_dir)?;
    let overrides = DownloadStage(ver_dir.clone());

    // Step 1: import bundled files into CAS and stage configuration overrides.
    on_progress(
        ProgressEvent::new(
            "install-modpack",
            4,
            100,
            "正在优先解压整合包内置 JAR 与覆盖配置...",
        )
        .with_stage("bundled"),
    );

    job.task.wait_if_paused().await?;
    let mut bundled_outcome = {
        let db_c = db.clone();
        let storage_c = storage.clone();
        let pack_c = pack_path.clone();
        let parsed_c = parsed.clone();
        let ver_dir_c = ver_dir.clone();

        let vname_c = version_name.clone();
        let cancel_c = cancel_flag.clone();
        let prog_c = on_progress.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _guard = storage_c.begin_write()?;
            extract_bundled_and_overrides(
                &db_c,
                &storage_c,
                &pack_c,
                &parsed_c,
                Some(&ver_dir_c),
                None,
                Some(&vname_c),
                &cancel_c,
                move |cur, tot, label, detail| {
                    let pct = 4 + ((cur.saturating_mul(20)) / tot.max(1));
                    prog_c(
                        ProgressEvent::new("install-modpack", pct.min(24), 100, label)
                            .with_stage("bundled")
                            .with_detail(detail),
                    );
                },
            )
        })
        .await
        .map_err(|e| AppError::Other(format!("解压内置文件异常: {e}")))??
    };
    notes.append(&mut bundled_outcome.notes);

    // Step 2: Resolve & download ONLY missing remote files (skipping anything satisfied by bundled JAR or local CAS)
    let mut manual_required_mods = Vec::new();
    let mut failed_files = Vec::new();
    let mut downloaded_mods = 0usize;

    if !parsed.remote_files.is_empty() && !cancel_flag.load(Ordering::Relaxed) {
        let (pending, mut cf_manuals, mut resolve_notes) = prepare_pending_remote_downloads(
            job,
            &db,
            &parsed.remote_files,
            &bundled_outcome,
            &on_progress,
        )
        .await?;
        manual_required_mods.append(&mut cf_manuals);
        notes.append(&mut resolve_notes);

        // Check local CAS Vault for any pending mod JAR with known SHA-512 / SHA-1 before downloading
        let mut to_download = Vec::new();
        if !pending.is_empty() {
            let cas_index = {
                let db_c = db.clone();
                let storage_c = storage.clone();
                let need_sha_lookup = pending.iter().any(|p| {
                    p.is_mod_jar
                        && (p.sha512.is_some() || p.sha1.is_some() || p.fingerprint.is_some())
                });
                if need_sha_lookup {
                    on_progress(
                        ProgressEvent::new(
                            "install-modpack",
                            25,
                            100,
                            "正在比对本地模组库以跳过已缓存文件...",
                        )
                        .with_stage("remote"),
                    );
                    tauri::async_runtime::spawn_blocking(move || {
                        let _guard = storage_c.begin_write()?;
                        build_cas_secondary_hash_index(&db_c, &storage_c)
                    })
                    .await
                    .map_err(|e| AppError::Other(format!("索引构建异常: {e}")))??
                } else {
                    CasSecondaryIndex::default()
                }
            };

            let _guard = storage.begin_write()?;
            for item in pending {
                check_cancel(&cancel_flag)?;
                if item.is_mod_jar {
                    let matched_sha256 = cas_index.match_remote(&item);
                    if let Some(existing_sha256) = matched_sha256 {
                        if let Ok(safe_name) = fs_safety::sanitize_single_filename(&item.file_name)
                        {
                            if db.mod_exists(existing_sha256)? {
                                storage.verify_blob(existing_sha256)?;
                                bundled_outcome.reused_from_library += 1;
                                bundled_outcome.preset_mods.push((
                                    existing_sha256.clone(),
                                    safe_name,
                                    item.enabled,
                                ));
                                continue;
                            }
                        }
                    }
                }
                to_download.push(item);
            }
        }

        // Concurrent bounded downloads for truly missing files
        if !to_download.is_empty() {
            let client = build_modpack_download_client(&job.scheduler)?;
            let dl_stage_dir = std::env::temp_dir().join(format!("modpack-dl-{}", Uuid::new_v4()));
            check_cancel(&cancel_flag)?;
            fs::create_dir(&dl_stage_dir)?;
            let stage_guard = DownloadStage(dl_stage_dir.clone());

            let total_dl = to_download.len();
            on_progress(
                ProgressEvent::new(
                    "install-modpack",
                    26,
                    100,
                    format!("准备联网补齐 {total_dl} 个缺失文件（并发下载中）..."),
                )
                .with_stage("remote"),
            );
            let completed = Arc::new(AtomicUsize::new(0));
            let dl_results: Vec<(
                PendingRemoteDownload,
                AppResult<(PathBuf, crate::core::modpack::hash::FileHashes)>,
            )> = stream::iter(to_download.into_iter().enumerate())
                .map(|(idx, item)| {
                    let client = client.clone();
                    let stage = dl_stage_dir.clone();
                    let completed = completed.clone();
                    let prog = on_progress.clone();
                    async move {
                        let tmp_dest = stage.join(format!("{idx}-{}.bin", Uuid::new_v4()));
                        let spec = DownloadVerifySpec {
                            sha512: item.sha512.clone(),
                            sha1: item.sha1.clone(),
                            md5: item.md5.clone(),
                            expected_size: item.expected_size,
                            require_zip_magic: item.is_mod_jar,
                        };
                        let res = download_remote_file_verified(
                            job,
                            &client,
                            &item.urls,
                            &tmp_dest,
                            &item.file_name,
                            &spec,
                        )
                        .await
                        .map(|h| (tmp_dest, h));
                        let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                        let pct = 26 + ((done.saturating_mul(28)) / total_dl.max(1));
                        prog(
                            ProgressEvent::new(
                                "install-modpack",
                                pct.min(54),
                                100,
                                format!(
                                    "正在下载缺失模组 [{done}/{total_dl}] {}",
                                    item.display_name
                                ),
                            )
                            .with_stage("remote")
                            .with_detail(Some(format!("[{done}/{total_dl}] {}", item.file_name))),
                        );
                        (item, res)
                    }
                })
                .buffer_unordered(crate::core::download_scheduler::MAX_CONCURRENCY)
                .collect()
                .await;
            job.task.wait_if_paused().await?;

            // Import verified blobs into CAS and stage non-mod files.
            let db_c = db.clone();
            let storage_c = storage.clone();
            let ver_dir_c = ver_dir.clone();

            let prog_commit = on_progress.clone();
            let commit_total = dl_results.len().max(1);
            prog_commit(
                ProgressEvent::new(
                    "install-modpack",
                    54,
                    100,
                    format!("正在校验并入库已下载的 {commit_total} 个文件..."),
                )
                .with_stage("remote"),
            );
            let cancel_commit = cancel_flag.clone();
            let commit_res =
                tauri::async_runtime::spawn_blocking(move || -> AppResult<DeployCommit> {
                    let _stage = stage_guard;
                    let _guard = storage_c.begin_write()?;
                    let mut dl_ok_mods = 0usize;
                    let mut dl_ok_overrides = Vec::new();
                    let mut keep_failed = false;
                    let mut new_preset_mods = Vec::new();
                    let mut new_manuals = Vec::new();
                    let mut new_failed = Vec::new();
                    let mut last_emit = Instant::now();

                    for (idx, (item, res)) in dl_results.into_iter().enumerate() {
                        check_cancel(&cancel_commit)?;
                        if last_emit.elapsed() >= Duration::from_millis(180)
                            || idx + 1 == commit_total
                        {
                            let pct = 54 + (((idx + 1).saturating_mul(4)) / commit_total).min(4);
                            prog_commit(
                                ProgressEvent::new(
                                    "install-modpack",
                                    pct,
                                    100,
                                    format!(
                                        "正在校验并入库已下载文件 [{}/{commit_total}]",
                                        idx + 1
                                    ),
                                )
                                .with_stage("remote"),
                            );
                            last_emit = Instant::now();
                        }
                        match res {
                            Ok((tmp_file, hashes)) => {
                                if item.is_mod_jar {
                                    let safe_name = match fs_safety::sanitize_single_filename(
                                        &item.file_name,
                                    ) {
                                        Ok(n) => n,
                                        Err(e) => {
                                            let _ = fs::remove_file(&tmp_file);
                                            new_failed.push(format!("{} ({e})", item.file_name));
                                            continue;
                                        }
                                    };
                                    let (sha256, size, _newly) =
                                        match store_download(&storage_c, &tmp_file, &hashes.sha256)
                                        {
                                            Ok(t) => t,
                                            Err(e) => {
                                                let _ = fs::remove_file(&tmp_file);
                                                new_failed
                                                    .push(format!("{} ({e})", item.file_name));
                                                continue;
                                            }
                                        };
                                    let _ = fs::remove_file(&tmp_file);
                                    if let Err(e) = ingest_mod_metadata_if_new(
                                        &db_c, &storage_c, &sha256, size, &safe_name,
                                    ) {
                                        new_failed.push(format!("{safe_name} ({e})"));
                                        continue;
                                    }
                                    new_preset_mods.push((sha256, safe_name, item.enabled));
                                    dl_ok_mods += 1;
                                } else {
                                    let copied = commit_override(
                                        &tmp_file,
                                        &ver_dir_c,
                                        &item.target_rel_path,
                                        &mut new_failed,
                                    );
                                    if copied == 1 {
                                        dl_ok_overrides.push(item.target_rel_path);
                                    }
                                    keep_failed |= copied == 0;
                                }
                            }
                            Err(e) => {
                                if let Some(page_url) = item.download_page_url {
                                    new_manuals.push(ManualModItem {
                                        name: item.display_name,
                                        file_name: item.file_name,
                                        project_id: item.cf_project_id,
                                        file_id: item.cf_file_id,
                                        download_page_url: page_url,
                                        reason: e.to_string(),
                                    });
                                } else {
                                    new_failed.push(format!("{} ({e})", item.file_name));
                                }
                            }
                        }
                    }
                    check_cancel(&cancel_commit)?;
                    if keep_failed {
                        _stage.keep();
                    }
                    Ok((
                        dl_ok_mods,
                        dl_ok_overrides,
                        new_preset_mods,
                        new_manuals,
                        new_failed,
                    ))
                })
                .await
                .map_err(|e| AppError::Other(format!("提交下载文件异常: {e}")))??;

            downloaded_mods += commit_res.0;
            bundled_outcome.overrides_extracted += commit_res.1.len();
            bundled_outcome.overrides.extend(commit_res.1);
            bundled_outcome.preset_mods.extend(commit_res.2);
            manual_required_mods.extend(commit_res.3);
            failed_files.extend(commit_res.4);
        }
    }

    job.task.wait_if_paused().await?;
    check_version()?;
    // Step 3: Install isolated MC version + Loader (+ optional OptiFine)
    on_progress(
        ProgressEvent::new(
            "install-modpack",
            60,
            100,
            format!("正在安装 Minecraft {mc_version} 与加载器环境..."),
        )
        .with_stage("env"),
    );

    let install_ver_req = InstallVersionRequest {
        root_path: root_str.clone(),
        version_name: version_name.clone(),
        mc_version: mc_version.clone(),
        loader_kind: loader_kind.clone(),
        loader_version: loader_version.clone(),
        optifine_version: req
            .optifine_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        isolated: true,
        create_preset: false,
    };

    let prog_for_ver = on_progress.clone();
    let ver_res = install_new_version(
        &db,
        storage.data_dir(),
        &install_ver_req,
        &mirror,
        &DownloadContext::managed(&job.scheduler, &job.task),
        move |evt| {
            let pct = 60 + ((evt.current.saturating_mul(34)) / evt.total.max(1));
            prog_for_ver(
                ProgressEvent::new("install-modpack", pct.min(94), 100, evt.label)
                    .with_stage("env")
                    .with_detail(evt.detail),
            );
        },
    )
    .await
    .map_err(|e| check_cancel(&cancel_flag).err().unwrap_or(e))?;

    notes.extend(ver_res.notes);
    let ver_dir = PathBuf::from(&ver_res.version_dir);
    let mods_dir = PathBuf::from(&ver_res.mods_dir);

    job.commit().await?;
    check_version()?;
    {
        let _guard = storage.begin_write()?;
        for (hash, name, enabled) in &bundled_outcome.preset_mods {
            let path = fs_safety::safe_join(&mods_dir, &disk_name(name, *enabled))?;
            storage.materialize_blob(hash, &path)?;
        }
        // A remote override may supersede an earlier entry at the same path.
        let mut seen = HashSet::new();
        bundled_outcome
            .overrides
            .retain(|rel| seen.insert(rel.clone()));
        let mut keep_failed = false;
        for rel in &bundled_outcome.overrides {
            let src = fs_safety::safe_join(&overrides.0, rel)?;
            if commit_override(&src, &ver_dir, rel, &mut failed_files) == 0 {
                keep_failed = true;
            }
        }
        if keep_failed {
            overrides.keep();
        }
    }

    // Step 4: Create linked CraftShelf preset (if requested)
    on_progress(
        ProgressEvent::new(
            "install-modpack",
            95,
            100,
            "正在建立关联模组预设并检查运行环境...",
        )
        .with_stage("preset"),
    );

    check_cancel(&cancel_flag)?;
    // Check Java compatibility so UI can offer "Launch Now" or "Install Java X"
    let java_compat = {
        let custom_javas = db.list_custom_javas().unwrap_or_default();
        let managed_javas = db.list_managed_javas().unwrap_or_default();
        let runtimes =
            detect_java_runtimes_with_managed(&custom_javas, &managed_javas, storage.data_dir());
        let default_java = resolve_default_java_path(&db, storage.data_dir())
            .ok()
            .flatten();
        Some(check_java_requirement(
            &mc_version,
            &runtimes,
            default_java.as_deref(),
            None,
        ))
    };

    check_cancel(&cancel_flag)?;
    let guard = storage.begin_write()?;
    let created_preset = if req.create_preset {
        check_cancel(&cancel_flag)?;
        let desired_preset_name = req
            .preset_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&version_name)
            .to_string();
        let preset_name = disambiguate_preset_name(&db, &desired_preset_name)?;
        let preset_loader = loader_kind.clone().unwrap_or_else(|| "mixed".to_string());
        let desc = if !parsed.description.trim().is_empty() {
            parsed.description.trim().to_string()
        } else {
            format!(
                "导入自 {} · 绑定游戏版本 {}",
                parsed.format.display_label(),
                version_name
            )
        };
        let preset = db.create_preset_with_target(
            &CreatePresetInput {
                name: preset_name,
                description: desc,
                mc_version: mc_version.clone(),
                loader: preset_loader,
                accent_color: parsed
                    .accent_color
                    .clone()
                    .unwrap_or_else(|| "#10B981".to_string()),
            },
            Some(&mods_dir.to_string_lossy()),
        )?;
        Some(finish_preset(
            &db,
            &storage,
            &preset.id,
            &bundled_outcome.preset_mods,
            Some(&mods_dir),
            &cancel_flag,
        )?)
    } else {
        None
    };

    let mut metadata = parsed;
    metadata.mc_version = Some(mc_version);
    metadata.loader = loader_kind;
    metadata.loader_version = loader_version;
    super::upgrade::record_install(
        &db,
        &storage,
        &pack_path,
        &metadata,
        &bundled_outcome,
        created_preset.as_ref().map(|p| p.id.clone()),
        Some(&ver_dir),
    )?;
    drop(guard);
    on_progress(
        ProgressEvent::new(
            "install-modpack",
            100,
            100,
            if failed_files.is_empty() && manual_required_mods.is_empty() {
                format!("整合包「{version_name}」部署完成")
            } else {
                format!("整合包「{version_name}」仍有失败或待补齐文件")
            },
        )
        .with_stage("preset"),
    );

    for msg in &failed_files {
        job.failure(msg);
    }
    Ok(InstallModpackResult {
        mode: "deploy_version".to_string(),
        format: metadata.format,
        version_id: Some(version_name),
        root_path: Some(root_str),
        version_dir: Some(ver_dir.to_string_lossy().to_string()),
        mods_dir: Some(mods_dir.to_string_lossy().to_string()),
        preset: created_preset,
        bundled_mods_installed: bundled_outcome.bundled_mods_installed,
        reused_from_library: bundled_outcome.reused_from_library,
        downloaded_mods,
        overrides_extracted: bundled_outcome.overrides_extracted,
        manual_required_mods,
        failed_files,
        notes,
        java_compat,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

async fn install_modpack_preset_only<F>(
    job: &DownloadJob,
    db: Arc<Database>,
    storage: Arc<CasStorage>,
    cancel_flag: Arc<AtomicBool>,
    parsed: ParsedModpack,
    req: InstallModpackRequest,
    on_progress: Arc<F>,
    start: Instant,
) -> AppResult<InstallModpackResult>
where
    F: Fn(ProgressEvent) + Send + Sync + 'static,
{
    let pack_path = PathBuf::from(req.file_path.trim());
    on_progress(
        ProgressEvent::new(
            "install-modpack",
            10,
            100,
            "正在优先导入整合包内置 JAR 到模组库...",
        )
        .with_stage("bundled"),
    );

    job.task.wait_if_paused().await?;
    let mut bundled_outcome = {
        let db_c = db.clone();
        let storage_c = storage.clone();
        let pack_c = pack_path.clone();
        let parsed_c = parsed.clone();
        let cancel_c = cancel_flag.clone();
        let prog_c = on_progress.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _guard = storage_c.begin_write()?;
            extract_bundled_and_overrides(
                &db_c,
                &storage_c,
                &pack_c,
                &parsed_c,
                None,
                None,
                None,
                &cancel_c,
                move |cur, tot, label, detail| {
                    let pct = 10 + ((cur.saturating_mul(45)) / tot.max(1));
                    prog_c(
                        ProgressEvent::new("install-modpack", pct.min(55), 100, label)
                            .with_stage("bundled")
                            .with_detail(detail),
                    );
                },
            )
        })
        .await
        .map_err(|e| AppError::Other(format!("导入内置模组异常: {e}")))??
    };

    let mut manual_required_mods = Vec::new();
    let mut failed_files = Vec::new();
    let mut notes = bundled_outcome.notes.drain(..).collect::<Vec<_>>();
    let mut downloaded_mods = 0usize;

    if req.download_remote_in_preset_mode
        && !parsed.remote_files.is_empty()
        && !cancel_flag.load(Ordering::Relaxed)
    {
        let (pending_all, mut cf_manuals, mut resolve_notes) = prepare_pending_remote_downloads(
            job,
            &db,
            &parsed.remote_files,
            &bundled_outcome,
            &on_progress,
        )
        .await?;
        manual_required_mods.append(&mut cf_manuals);
        notes.append(&mut resolve_notes);

        let pending_mods: Vec<_> = pending_all.into_iter().filter(|p| p.is_mod_jar).collect();
        let mut to_download = Vec::new();
        if !pending_mods.is_empty() {
            on_progress(
                ProgressEvent::new(
                    "install-modpack",
                    56,
                    100,
                    "正在比对本地模组库以跳过已缓存文件...",
                )
                .with_stage("remote"),
            );
            let cas_index = {
                let db_c = db.clone();
                let storage_c = storage.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let _guard = storage_c.begin_write()?;
                    build_cas_secondary_hash_index(&db_c, &storage_c)
                })
                .await
                .map_err(|e| AppError::Other(format!("索引构建异常: {e}")))??
            };
            let _guard = storage.begin_write()?;
            for item in pending_mods {
                check_cancel(&cancel_flag)?;
                let matched = cas_index.match_remote(&item);
                if let Some(existing_sha256) = matched {
                    if !db.mod_exists(existing_sha256)? {
                        to_download.push(item);
                        continue;
                    }
                    storage.verify_blob(existing_sha256)?;
                    if let Ok(safe_name) = fs_safety::sanitize_single_filename(&item.file_name) {
                        bundled_outcome.reused_from_library += 1;
                        bundled_outcome.preset_mods.push((
                            existing_sha256.clone(),
                            safe_name,
                            item.enabled,
                        ));
                        continue;
                    }
                }
                to_download.push(item);
            }
        }

        if !to_download.is_empty() {
            let client = build_modpack_download_client(&job.scheduler)?;
            let dl_stage_dir =
                std::env::temp_dir().join(format!("modpack-preset-dl-{}", Uuid::new_v4()));
            check_cancel(&cancel_flag)?;
            fs::create_dir(&dl_stage_dir)?;
            let stage_guard = DownloadStage(dl_stage_dir.clone());
            let total_dl = to_download.len();
            on_progress(
                ProgressEvent::new(
                    "install-modpack",
                    58,
                    100,
                    format!("准备联网下载 {total_dl} 个远程模组（并发下载中）..."),
                )
                .with_stage("remote"),
            );
            let completed = Arc::new(AtomicUsize::new(0));
            let dl_results: Vec<_> = stream::iter(to_download.into_iter().enumerate())
                .map(|(idx, item)| {
                    let client = client.clone();
                    let stage = dl_stage_dir.clone();
                    let completed = completed.clone();
                    let prog = on_progress.clone();
                    async move {
                        let tmp_dest = stage.join(format!("{idx}-{}.bin", Uuid::new_v4()));
                        let spec = DownloadVerifySpec {
                            sha512: item.sha512.clone(),
                            sha1: item.sha1.clone(),
                            md5: item.md5.clone(),
                            expected_size: item.expected_size,
                            require_zip_magic: true,
                        };
                        let res = download_remote_file_verified(
                            job,
                            &client,
                            &item.urls,
                            &tmp_dest,
                            &item.file_name,
                            &spec,
                        )
                        .await
                        .map(|h| (tmp_dest, h));
                        let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                        let pct = 58 + ((done.saturating_mul(32)) / total_dl.max(1));
                        prog(
                            ProgressEvent::new(
                                "install-modpack",
                                pct.min(90),
                                100,
                                format!(
                                    "正在下载远程模组 [{done}/{total_dl}] {}",
                                    item.display_name
                                ),
                            )
                            .with_stage("remote")
                            .with_detail(Some(format!("[{done}/{total_dl}] {}", item.file_name))),
                        );
                        (item, res)
                    }
                })
                .buffer_unordered(crate::core::download_scheduler::MAX_CONCURRENCY)
                .collect()
                .await;
            job.commit().await?;

            let db_c = db.clone();
            let storage_c = storage.clone();
            let prog_commit = on_progress.clone();
            let commit_total = dl_results.len().max(1);
            prog_commit(
                ProgressEvent::new(
                    "install-modpack",
                    90,
                    100,
                    format!("正在校验并入库已下载的 {commit_total} 个模组..."),
                )
                .with_stage("remote"),
            );
            let cancel_commit = cancel_flag.clone();
            let commit_res =
                tauri::async_runtime::spawn_blocking(move || -> AppResult<PresetCommit> {
                    let _stage = stage_guard;
                    let _guard = storage_c.begin_write()?;
                    let mut dl_ok = 0usize;
                    let mut p_mods = Vec::new();
                    let mut manuals = Vec::new();
                    let mut failed = Vec::new();
                    let mut last_emit = Instant::now();
                    for (idx, (item, res)) in dl_results.into_iter().enumerate() {
                        check_cancel(&cancel_commit)?;
                        if last_emit.elapsed() >= Duration::from_millis(180)
                            || idx + 1 == commit_total
                        {
                            let pct = 90 + (((idx + 1).saturating_mul(4)) / commit_total).min(4);
                            prog_commit(
                                ProgressEvent::new(
                                    "install-modpack",
                                    pct,
                                    100,
                                    format!(
                                        "正在校验并入库已下载模组 [{}/{commit_total}]",
                                        idx + 1
                                    ),
                                )
                                .with_stage("remote"),
                            );
                            last_emit = Instant::now();
                        }
                        match res {
                            Ok((tmp_file, hashes)) => {
                                let safe_name =
                                    match fs_safety::sanitize_single_filename(&item.file_name) {
                                        Ok(n) => n,
                                        Err(e) => {
                                            let _ = fs::remove_file(&tmp_file);
                                            failed.push(format!("{} ({e})", item.file_name));
                                            continue;
                                        }
                                    };
                                let (sha256, size, _) =
                                    match store_download(&storage_c, &tmp_file, &hashes.sha256) {
                                        Ok(t) => t,
                                        Err(e) => {
                                            let _ = fs::remove_file(&tmp_file);
                                            failed.push(format!("{} ({e})", item.file_name));
                                            continue;
                                        }
                                    };
                                let _ = fs::remove_file(&tmp_file);
                                if let Err(e) = ingest_mod_metadata_if_new(
                                    &db_c, &storage_c, &sha256, size, &safe_name,
                                ) {
                                    failed.push(format!("{safe_name} ({e})"));
                                    continue;
                                }
                                p_mods.push((sha256, safe_name, item.enabled));
                                dl_ok += 1;
                            }
                            Err(e) => {
                                if let Some(page_url) = item.download_page_url {
                                    manuals.push(ManualModItem {
                                        name: item.display_name,
                                        file_name: item.file_name,
                                        project_id: item.cf_project_id,
                                        file_id: item.cf_file_id,
                                        download_page_url: page_url,
                                        reason: e.to_string(),
                                    });
                                } else {
                                    failed.push(format!("{} ({e})", item.file_name));
                                }
                            }
                        }
                    }
                    Ok((dl_ok, p_mods, manuals, failed))
                })
                .await
                .map_err(|e| AppError::Other(format!("提交下载模组异常: {e}")))??;

            downloaded_mods += commit_res.0;
            bundled_outcome.preset_mods.extend(commit_res.1);
            manual_required_mods.extend(commit_res.2);
            failed_files.extend(commit_res.3);
        }
    }

    let desired_name = req
        .preset_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let v = req.version_name.trim();
            if v.is_empty() {
                None
            } else {
                Some(v)
            }
        })
        .unwrap_or(&parsed.name);
    job.commit().await?;
    let _guard = storage.begin_write()?;
    check_cancel(&cancel_flag)?;
    let preset_name = disambiguate_preset_name(&db, desired_name)?;
    let mc_ver = if !req.mc_version.trim().is_empty() {
        req.mc_version.trim().to_string()
    } else {
        parsed.mc_version.clone().unwrap_or_default()
    };
    let loader = req
        .loader_kind
        .as_deref()
        .and_then(normalize_loader_kind)
        .or(parsed.loader.clone())
        .unwrap_or_else(|| "mixed".to_string());

    on_progress(
        ProgressEvent::new("install-modpack", 96, 100, "正在创建关联模组预设...")
            .with_stage("preset"),
    );

    let preset = db.create_preset(&CreatePresetInput {
        name: preset_name,
        description: parsed.description.clone(),
        mc_version: mc_ver,
        loader,
        accent_color: parsed
            .accent_color
            .clone()
            .unwrap_or_else(|| "#10B981".to_string()),
    })?;
    let summary = finish_preset(
        &db,
        &storage,
        &preset.id,
        &bundled_outcome.preset_mods,
        None,
        &cancel_flag,
    )?;
    let mut metadata = parsed;
    metadata.mc_version = Some(summary.mc_version.clone());
    metadata.loader = normalize_loader_kind(&summary.loader);
    metadata.loader_version = req.loader_version.or(metadata.loader_version);
    super::upgrade::record_install(
        &db,
        &storage,
        &pack_path,
        &metadata,
        &bundled_outcome,
        Some(summary.id.clone()),
        None,
    )?;

    on_progress(
        ProgressEvent::new(
            "install-modpack",
            100,
            100,
            if failed_files.is_empty() && manual_required_mods.is_empty() {
                format!("预设「{}」导入完成", summary.name)
            } else {
                format!("预设「{}」仍有失败或待补齐文件", summary.name)
            },
        )
        .with_stage("preset"),
    );

    for msg in &failed_files {
        job.failure(msg);
    }
    Ok(InstallModpackResult {
        mode: "preset_only".to_string(),
        format: metadata.format,
        version_id: None,
        root_path: None,
        version_dir: None,
        mods_dir: None,
        preset: Some(summary),
        bundled_mods_installed: bundled_outcome.bundled_mods_installed,
        reused_from_library: bundled_outcome.reused_from_library,
        downloaded_mods,
        overrides_extracted: 0,
        manual_required_mods,
        failed_files,
        notes,
        java_compat: None,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// Extract bundled mod JARs (into CAS + optional `mods_dir`) and non-mod overrides (into optional `ver_dir`).
#[allow(clippy::too_many_arguments)]
pub(super) fn extract_bundled_and_overrides<F>(
    db: &Database,
    storage: &CasStorage,
    pack_path: &Path,
    parsed: &ParsedModpack,
    ver_dir: Option<&Path>,
    mods_dir: Option<&Path>,
    version_name: Option<&str>,
    cancel_flag: &AtomicBool,
    on_step: F,
) -> AppResult<BundledExtractOutcome>
where
    F: Fn(usize, usize, String, Option<String>),
{
    let file = File::open(pack_path)?;
    let mut archive = ZipArchive::new(file)?;
    let entries = index_zip_entries(&mut archive)?;

    let mut index_by_raw: HashMap<String, usize> = HashMap::with_capacity(entries.len());
    for e in &entries {
        index_by_raw.insert(e.raw_name.clone(), e.index);
    }

    let mut outcome = BundledExtractOutcome {
        overrides: Vec::new(),
        bundled_mods_installed: 0,
        reused_from_library: 0,
        overrides_extracted: 0,
        installed_rel_paths: HashSet::new(),
        installed_sha256: HashSet::new(),
        installed_sha512: HashSet::new(),
        installed_sha1: HashSet::new(),
        preset_mods: Vec::new(),
        notes: Vec::new(),
    };

    let mut total_uncompressed = 0u64;

    // 1. Handle CraftShelf `.mcpreset.zip` bundled mods (with SHA-256 verification & CAS reuse)
    if parsed.format == ModpackFormat::Craftshelf {
        let total = parsed.bundled_mods.len().max(1);
        for (idx, item) in parsed.bundled_mods.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled("用户已取消整合包安装".into()));
            }
            let safe_name = fs_safety::sanitize_single_filename(&item.file_name)?;
            let expected_hash = item.expected_sha256.as_deref();

            let final_hash = if let Some(exp) = expected_hash {
                if db.mod_exists(exp)? && storage.blob_path(exp)?.is_file() {
                    outcome.reused_from_library += 1;
                    exp.to_string()
                } else if let Some(&zip_idx) = index_by_raw.get(&item.zip_entry_name) {
                    let remaining = MAX_PACK_TOTAL_BYTES.saturating_sub(total_uncompressed);
                    let limit = MAX_PACK_SINGLE_FILE_BYTES.min(remaining);
                    let mut entry = archive.by_index(zip_idx)?;
                    let (actual_hash, actual_size, newly_stored) =
                        storage.store_blob_from_reader(&mut entry, limit, Some(exp))?;
                    total_uncompressed = total_uncompressed.saturating_add(actual_size);
                    ingest_mod_metadata_if_new(db, storage, &actual_hash, actual_size, &safe_name)?;
                    if newly_stored {
                        outcome.bundled_mods_installed += 1;
                    } else {
                        outcome.reused_from_library += 1;
                    }
                    actual_hash
                } else {
                    return Err(AppError::NotFound(format!(
                        "分享包缺少模组文件且本地库中不存在: {safe_name}"
                    )));
                }
            } else {
                continue;
            };

            let disk_name = if !item.enabled && !is_disabled_jar_name(&safe_name) {
                format!("{safe_name}.disabled")
            } else {
                safe_name.clone()
            };
            if let Some(mdir) = mods_dir {
                storage.materialize_blob(&final_hash, &mdir.join(&disk_name))?;
            }
            outcome
                .installed_rel_paths
                .insert(format!("mods/{}", safe_name.to_ascii_lowercase()));
            outcome.installed_sha256.insert(final_hash.clone());
            outcome
                .preset_mods
                .push((final_hash, safe_name.clone(), item.enabled));

            on_step(
                idx + 1,
                total,
                format!(
                    "正在处理内置模组 [{}/{total}] {}",
                    idx + 1,
                    item.display_name.as_deref().unwrap_or(&safe_name)
                ),
                Some(safe_name),
            );
        }
        return Ok(outcome);
    }

    // 2. For all other formats: walk `override_layers` in order (later layers win over earlier layers)
    let mut planned_ops: Vec<(usize, String, bool)> = Vec::new();
    let mut seen_target_order: HashMap<String, usize> = HashMap::new();

    for layer in &parsed.override_layers {
        for e in &entries {
            let rel_in_layer = if layer.archive_prefix.is_empty() {
                e.normalized.as_str()
            } else {
                let Some(rest) = e.normalized.strip_prefix(&layer.archive_prefix) else {
                    continue;
                };
                rest
            };
            if rel_in_layer.is_empty() {
                continue;
            }
            let target_rel = if layer.target_subdir.is_empty() {
                rel_in_layer.to_string()
            } else {
                format!(
                    "{}/{}",
                    layer.target_subdir.trim_end_matches('/'),
                    rel_in_layer
                )
            };

            // Never allow overrides to overwrite the freshly installed <version_name>.jar / .json
            if let Some(vname) = version_name {
                if target_rel.eq_ignore_ascii_case(&format!("{vname}.jar"))
                    || target_rel.eq_ignore_ascii_case(&format!("{vname}.json"))
                {
                    continue;
                }
            }

            let is_top_mod_jar = target_rel
                .strip_prefix("mods/")
                .or_else(|| target_rel.strip_prefix("Mods/"))
                .is_some_and(|rest| !rest.contains('/') && is_mod_jar_name(rest));

            // In preset_only mode, only extract top-level mod JARs
            if ver_dir.is_none() && !is_top_mod_jar {
                continue;
            }

            let key = target_rel.to_ascii_lowercase();
            if let Some(&prev_pos) = seen_target_order.get(&key) {
                planned_ops[prev_pos] = (e.index, target_rel, is_top_mod_jar);
            } else {
                seen_target_order.insert(key, planned_ops.len());
                planned_ops.push((e.index, target_rel, is_top_mod_jar));
            }
        }
    }

    let total = planned_ops.len().max(1);
    let need_secondary_hashes = !parsed.remote_files.is_empty();
    let mut last_step_emit = Instant::now() - Duration::from_secs(1);

    for (idx, (zip_idx, target_rel, is_top_mod_jar)) in planned_ops.into_iter().enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled("用户已取消整合包安装".into()));
        }

        if is_top_mod_jar {
            let raw_fname = target_rel
                .strip_prefix("mods/")
                .or_else(|| target_rel.strip_prefix("Mods/"))
                .unwrap_or(&target_rel);
            let safe_name = match fs_safety::sanitize_single_filename(raw_fname) {
                Ok(n) => n,
                Err(_) => continue,
            };
            let enabled = !is_disabled_jar_name(&safe_name);
            let remaining = MAX_PACK_TOTAL_BYTES.saturating_sub(total_uncompressed);
            let limit = MAX_PACK_SINGLE_FILE_BYTES.min(remaining);

            let (actual_hash, actual_size, newly_stored) = {
                let mut entry = archive.by_index(zip_idx)?;
                storage.store_blob_from_reader(&mut entry, limit, None)?
            };
            total_uncompressed = total_uncompressed.saturating_add(actual_size);
            let existed_in_db = db.mod_exists(&actual_hash)?;
            ingest_mod_metadata_if_new(db, storage, &actual_hash, actual_size, &safe_name)?;

            if newly_stored || !existed_in_db {
                outcome.bundled_mods_installed += 1;
            } else {
                outcome.reused_from_library += 1;
            }

            if let Some(mdir) = mods_dir {
                storage.materialize_blob(&actual_hash, &mdir.join(&safe_name))?;
            }

            outcome
                .installed_rel_paths
                .insert(format!("mods/{}", safe_name.to_ascii_lowercase()));
            outcome.installed_sha256.insert(actual_hash.clone());
            // Also index secondary hashes when remote entries exist so we never redownload a bundled JAR
            if need_secondary_hashes {
                if let Ok(blob_path) = storage.blob_path(&actual_hash) {
                    if let Ok(h) = compute_file_hashes(&blob_path) {
                        outcome.installed_sha512.insert(h.sha512);
                        outcome.installed_sha1.insert(h.sha1);
                    }
                }
            }
            outcome
                .preset_mods
                .push((actual_hash, safe_name.clone(), enabled));

            if idx == 0
                || last_step_emit.elapsed() >= Duration::from_millis(120)
                || idx + 1 == total
            {
                on_step(
                    idx + 1,
                    total,
                    format!("正在导入内置模组 [{}/{total}] {safe_name}", idx + 1),
                    Some(safe_name),
                );
                last_step_emit = Instant::now();
            }
        } else if let Some(vdir) = ver_dir {
            extract_entry_to_file_capped(
                &mut archive,
                zip_idx,
                vdir,
                &target_rel,
                MAX_PACK_SINGLE_FILE_BYTES,
                &mut total_uncompressed,
                MAX_PACK_TOTAL_BYTES,
            )?;
            outcome
                .installed_rel_paths
                .insert(target_rel.to_ascii_lowercase());
            outcome.overrides_extracted += 1;
            outcome.overrides.push(target_rel.clone());
            if idx == 0
                || last_step_emit.elapsed() >= Duration::from_millis(120)
                || idx + 1 == total
            {
                on_step(
                    idx + 1,
                    total,
                    format!("正在解压覆盖文件 [{}/{total}] {target_rel}", idx + 1),
                    Some(target_rel),
                );
                last_step_emit = Instant::now();
            }
        }
    }

    Ok(outcome)
}

pub(super) async fn prepare_pending_remote_downloads<F>(
    job: &DownloadJob,
    db: &Database,
    remote_files: &[RemotePackFile],
    bundled: &BundledExtractOutcome,
    on_progress: &Arc<F>,
) -> AppResult<(Vec<PendingRemoteDownload>, Vec<ManualModItem>, Vec<String>)>
where
    F: Fn(ProgressEvent),
{
    job.task.wait_if_paused().await?;
    let mut pending = Vec::new();
    let mut manuals = Vec::new();
    let mut notes = Vec::new();
    let mut skipped_by_bundled = 0usize;

    // 1. Direct URL entries (Modrinth .mrpack)
    let mut cf_pairs: Vec<(u64, u64, bool)> = Vec::new();
    for rf in remote_files {
        match rf {
            RemotePackFile::DirectUrl {
                target_rel_path,
                downloads,
                sha512,
                sha1,
                file_size,
                display_name,
            } => {
                let norm_lower = target_rel_path.to_ascii_lowercase();
                if bundled.installed_rel_paths.contains(&norm_lower)
                    || sha512
                        .as_deref()
                        .is_some_and(|h| bundled.installed_sha512.contains(&h.to_ascii_lowercase()))
                    || sha1
                        .as_deref()
                        .is_some_and(|h| bundled.installed_sha1.contains(&h.to_ascii_lowercase()))
                {
                    skipped_by_bundled += 1;
                    continue;
                }
                let fname = target_rel_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(target_rel_path)
                    .to_string();
                let is_mod_jar = target_rel_path
                    .strip_prefix("mods/")
                    .or_else(|| target_rel_path.strip_prefix("Mods/"))
                    .is_some_and(|rest| !rest.contains('/') && is_mod_jar_name(rest));
                pending.push(PendingRemoteDownload {
                    display_name: display_name.clone().unwrap_or_else(|| fname.clone()),
                    target_rel_path: target_rel_path.clone(),
                    is_mod_jar,
                    file_name: fname.clone(),
                    enabled: !is_disabled_jar_name(&fname),
                    urls: downloads.clone(),
                    sha512: sha512.clone(),
                    sha1: sha1.clone(),
                    md5: None,
                    fingerprint: None,
                    expected_size: if *file_size > 0 {
                        Some(*file_size)
                    } else {
                        None
                    },
                    cf_project_id: None,
                    cf_file_id: None,
                    download_page_url: None,
                });
            }
            RemotePackFile::CurseForge {
                project_id,
                file_id,
                required,
            } => {
                cf_pairs.push((*project_id, *file_id, *required));
            }
        }
    }

    // 2. CurseForge entries
    if !cf_pairs.is_empty() {
        let api_key = get_curseforge_api_key(db)?;
        if let Some(key) = api_key {
            on_progress(
                ProgressEvent::new(
                    "install-modpack",
                    25,
                    100,
                    format!(
                        "正在通过 CurseForge 接口解析 {} 个模组元数据...",
                        cf_pairs.len()
                    ),
                )
                .with_stage("remote"),
            );
            let id_list: Vec<(u64, u64)> = cf_pairs.iter().map(|(p, f, _)| (*p, *f)).collect();
            match resolve_curseforge_files(job, &key, &id_list).await {
                Ok(resolved_map) => {
                    for (pid, fid, required) in cf_pairs {
                        if let Some(res) = resolved_map.get(&(pid, fid)) {
                            let mod_rel_lower =
                                format!("mods/{}", res.file_name.to_ascii_lowercase());
                            if bundled.installed_rel_paths.contains(&mod_rel_lower)
                                || res
                                    .sha1
                                    .as_deref()
                                    .is_some_and(|h| bundled.installed_sha1.contains(h))
                            {
                                skipped_by_bundled += 1;
                                continue;
                            }
                            let is_jar = is_mod_jar_name(&res.file_name);
                            let target_rel = if is_jar {
                                format!("mods/{}", res.file_name)
                            } else {
                                format!("resourcepacks/{}", res.file_name)
                            };
                            pending.push(PendingRemoteDownload {
                                display_name: res.display_name.clone(),
                                target_rel_path: target_rel,
                                is_mod_jar: is_jar,
                                file_name: res.file_name.clone(),
                                enabled: required && !is_disabled_jar_name(&res.file_name),
                                urls: res.candidate_urls.clone(),
                                sha512: None,
                                sha1: res.sha1.clone(),
                                md5: res.md5.clone(),
                                fingerprint: res.fingerprint,
                                expected_size: if res.file_size > 0 {
                                    Some(res.file_size)
                                } else {
                                    None
                                },
                                cf_project_id: Some(pid),
                                cf_file_id: Some(fid),
                                download_page_url: Some(res.download_page_url.clone()),
                            });
                        } else {
                            manuals.push(ManualModItem {
                                name: format!("CurseForge #{pid}"),
                                file_name: format!("cf-{pid}-{fid}.jar"),
                                project_id: Some(pid),
                                file_id: Some(fid),
                                download_page_url: format!(
                                    "https://www.curseforge.com/projects/{pid}/files/{fid}"
                                ),
                                reason: "CurseForge 接口未返回该文件信息（可能已下架或受限）"
                                    .into(),
                            });
                        }
                    }
                }
                Err(e @ AppError::Cancelled(_)) => return Err(e),
                Err(e) => {
                    notes.push(format!(
                        "CurseForge 元数据解析失败（{e}），已转为手动补齐清单。"
                    ));
                    for (pid, fid, _) in cf_pairs {
                        manuals.push(ManualModItem {
                            name: format!("CurseForge #{pid}"),
                            file_name: format!("cf-{pid}-{fid}.jar"),
                            project_id: Some(pid),
                            file_id: Some(fid),
                            download_page_url: format!(
                                "https://www.curseforge.com/projects/{pid}/files/{fid}"
                            ),
                            reason: e.to_string(),
                        });
                    }
                }
            }
        } else {
            notes.push(format!(
                "未配置 CurseForge API Key，已跳过 {} 个远程 CurseForge 条目并生成手动补齐清单。",
                cf_pairs.len()
            ));
            for (pid, fid, _) in cf_pairs {
                manuals.push(ManualModItem {
                    name: format!("CurseForge #{pid}"),
                    file_name: format!("cf-{pid}-{fid}.jar"),
                    project_id: Some(pid),
                    file_id: Some(fid),
                    download_page_url: format!(
                        "https://www.curseforge.com/projects/{pid}/files/{fid}"
                    ),
                    reason: "尚未配置 CurseForge API Key".into(),
                });
            }
        }
    }

    if skipped_by_bundled > 0 {
        notes.push(format!(
            "已优先采用 {skipped_by_bundled} 个整合包内置 JAR，自动跳过重复联网下载。"
        ));
    }

    for item in &manuals {
        job.failure(&format!("{} ({})", item.file_name, item.reason));
    }
    Ok((pending, manuals, notes))
}

#[derive(Default)]
pub(super) struct CasSecondaryIndex {
    by_sha512: HashMap<String, String>,
    by_sha1: HashMap<String, String>,
    // Whitespace-normalized fingerprints collide. Only unique CF candidates
    // independently confirmed by size and digest are eligible for reuse.
    candidates: HashMap<(u32, u64, String), Option<String>>,
}

impl CasSecondaryIndex {
    pub(super) fn match_remote(&self, item: &PendingRemoteDownload) -> Option<&String> {
        let sha512 = item.sha512.as_ref().map(|s| s.to_ascii_lowercase());
        let sha1 = item.sha1.as_ref().map(|s| s.to_ascii_lowercase());
        match (sha512, sha1) {
            (Some(a), Some(b)) => self
                .by_sha512
                .get(&a)
                .filter(|hash| Some(*hash) == self.by_sha1.get(&b)),
            (Some(a), None) => self.by_sha512.get(&a),
            (None, Some(b)) => self.by_sha1.get(&b),
            (None, None) => {
                item.cf_project_id?;
                item.cf_file_id?;
                self.candidates
                    .get(&(
                        item.fingerprint?,
                        item.expected_size?,
                        item.md5.as_ref()?.to_ascii_lowercase(),
                    ))?
                    .as_ref()
            }
        }
    }
}

pub(super) fn build_cas_secondary_hash_index(
    db: &Database,
    storage: &CasStorage,
) -> AppResult<CasSecondaryIndex> {
    let all_mods = db.get_all_mods()?;
    let computed: Vec<(String, crate::core::modpack::hash::FileHashes)> = all_mods
        .par_iter()
        .filter_map(|m| {
            let blob = storage
                .blob_path(&m.hash)
                .map_err(|e| eprintln!("跳过本地模组 {}: {e}", m.hash))
                .ok()?;
            if !blob.is_file() {
                return None;
            }
            let hashes = compute_file_hashes(&blob).ok()?;
            Some((m.hash.clone(), hashes))
        })
        .collect();

    let mut idx = CasSecondaryIndex::default();
    for (sha256, h) in computed {
        idx.by_sha512.insert(h.sha512, sha256.clone());
        idx.by_sha1.insert(h.sha1, sha256.clone());
        idx.candidates
            .entry((h.curseforge_murmur2, h.size, h.md5))
            .and_modify(|v| *v = None)
            .or_insert(Some(sha256));
    }
    Ok(idx)
}

pub(super) fn ingest_mod_metadata_if_new(
    db: &Database,
    storage: &CasStorage,
    sha256: &str,
    size: u64,
    safe_name: &str,
) -> AppResult<()> {
    if !db.mod_exists(sha256)? {
        let blob_path = storage.blob_path(sha256)?;
        let mut parsed = parse_mod_from_file(&blob_path, sha256.to_string(), size);
        parsed.info.default_file_name = safe_name.to_string();
        if let Some(icon) = &parsed.icon_bytes {
            let _ = storage.store_icon(sha256, icon);
        }
        db.upsert_mod(&parsed.info)?;
    }
    Ok(())
}

fn disambiguate_preset_name(db: &Database, desired: &str) -> AppResult<String> {
    let existing: HashSet<String> = db
        .list_presets()?
        .into_iter()
        .map(|p| p.name.to_ascii_lowercase())
        .collect();
    if !existing.contains(&desired.to_ascii_lowercase()) {
        return Ok(desired.to_string());
    }
    for n in 2..=999 {
        let candidate = format!("{desired} ({n})");
        if !existing.contains(&candidate.to_ascii_lowercase()) {
            return Ok(candidate);
        }
    }
    Ok(format!("{desired}-{}", &Uuid::new_v4().to_string()[..6]))
}

fn strip_jar_ext(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".jar.disabled") {
        &name[..name.len() - ".jar.disabled".len()]
    } else if lower.ends_with(".jar") {
        &name[..name.len() - ".jar".len()]
    } else {
        name
    }
}

/// Complete manually downloaded mods (e.g. CurseForge third-party restricted mods) by ingesting
/// them into CAS, materializing into `<version_dir>/mods/`, and adding to the linked preset.
pub fn complete_manual_mods(
    db: &Database,
    storage: &CasStorage,
    version_dir: &Path,
    preset_id: Option<&str>,
    jar_paths: &[PathBuf],
) -> AppResult<CompleteManualModsResult> {
    let mods_dir = version_dir.join("mods");
    fs::create_dir_all(&mods_dir)?;

    let mut added_count = 0usize;
    let mut reused_count = 0usize;
    let mut failed_files = Vec::new();

    for path in jar_paths {
        if !path.is_file() {
            failed_files.push(format!("{} (文件不存在)", path.display()));
            continue;
        }
        let raw_name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) if is_mod_jar_name(n) => n,
            _ => {
                failed_files.push(format!("{} (非 .jar 模组文件)", path.display()));
                continue;
            }
        };
        let safe_name = match fs_safety::sanitize_single_filename(raw_name) {
            Ok(n) => n,
            Err(e) => {
                failed_files.push(format!("{raw_name} ({e})"));
                continue;
            }
        };
        let (sha256, size, newly_stored) = match storage.store_blob_from_file(path) {
            Ok(t) => t,
            Err(e) => {
                failed_files.push(format!("{safe_name} ({e})"));
                continue;
            }
        };
        let existed = db.mod_exists(&sha256)?;
        if let Err(e) = ingest_mod_metadata_if_new(db, storage, &sha256, size, &safe_name) {
            failed_files.push(format!("{safe_name} ({e})"));
            continue;
        }
        if let Err(e) = storage.materialize_blob(&sha256, &mods_dir.join(&safe_name)) {
            failed_files.push(format!("{safe_name} ({e})"));
            continue;
        }
        if let Some(pid) = preset_id {
            let enabled = !is_disabled_jar_name(&safe_name);
            if let Err(e) = db.add_mod_to_preset(pid, &sha256, &safe_name, enabled) {
                failed_files.push(format!("{safe_name} ({e})"));
                continue;
            }
        }
        if newly_stored || !existed {
            added_count += 1;
        } else {
            reused_count += 1;
        }
    }

    Ok(CompleteManualModsResult {
        added_count,
        reused_count,
        failed_files,
    })
}

#[cfg(test)]
mod reliability_tests {
    use super::*;
    #[test]
    fn missing_preset_reports_manual_import_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let src = tmp.path().join("manual.jar");
        fs::write(&src, b"data").unwrap();
        let result = complete_manual_mods(&db, &cas, tmp.path(), Some("missing"), &[src]).unwrap();
        assert_eq!(result.failed_files.len(), 1);
        assert_eq!(result.added_count + result.reused_count, 0);
    }

    #[test]
    fn failed_override_copy_does_not_count_or_remove_source() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("missing");
        let mut failures = Vec::new();
        assert_eq!(
            commit_override(&src, tmp.path(), "out.txt", &mut failures),
            0
        );
        assert_eq!(failures.len(), 1);
        fs::write(&src, b"payload").unwrap();
        fs::create_dir(tmp.path().join("out.txt")).unwrap();
        assert_eq!(
            commit_override(&src, tmp.path(), "out.txt", &mut failures),
            0
        );
        assert!(src.is_file());
        assert_eq!(failures.len(), 2);
        assert_eq!(
            commit_override(&src, tmp.path(), "config/ok.txt", &mut failures),
            1
        );
        assert_eq!(
            fs::read(tmp.path().join("config/ok.txt")).unwrap(),
            b"payload"
        );
    }
    #[test]
    fn fingerprint_never_overrides_missing_or_conflicting_strong_hashes() {
        let mut index = CasSecondaryIndex::default();
        index.by_sha1.insert("known".into(), "local".into());
        index.by_sha512.insert("other".into(), "different".into());
        index
            .candidates
            .insert((42, 12, "digest".into()), Some("local".into()));
        let mut item = PendingRemoteDownload {
            display_name: String::new(),
            target_rel_path: String::new(),
            is_mod_jar: true,
            file_name: "optional.jar".into(),
            enabled: false,
            urls: vec![],
            sha512: None,
            sha1: Some("missing".into()),
            md5: Some("digest".into()),
            fingerprint: Some(42),
            expected_size: Some(12),
            cf_project_id: Some(1),
            cf_file_id: Some(2),
            download_page_url: None,
        };
        assert!(index.match_remote(&item).is_none());
        item.sha1 = None;
        assert_eq!(index.match_remote(&item).unwrap(), "local");
        index.candidates.insert((42, 12, "digest".into()), None);
        assert!(index.match_remote(&item).is_none());
        index
            .candidates
            .insert((42, 12, "digest".into()), Some("local".into()));
        item.sha1 = Some("KNOWN".into());
        assert_eq!(index.match_remote(&item).unwrap(), "local");
        item.sha512 = Some("other".into());
        assert!(index.match_remote(&item).is_none());
        item.sha512 = Some("missing".into());
        assert!(index.match_remote(&item).is_none());
        assert_eq!(
            disk_name(&item.file_name, item.enabled),
            "optional.jar.disabled"
        );
        assert_eq!(
            disk_name("optional.jar.disabled", false),
            "optional.jar.disabled"
        );
    }
    #[test]
    fn cancellation_before_preset_commit_is_explicit() {
        assert!(matches!(
            check_cancel(&AtomicBool::new(true)),
            Err(AppError::Cancelled(_))
        ));
    }

    #[test]
    fn cancelled_or_failed_preset_commit_removes_partial_preset_and_keeps_binding() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&storage.db_path()).unwrap();
        let create = |name: &str| {
            db.create_preset_with_target(
                &CreatePresetInput {
                    name: name.into(),
                    description: String::new(),
                    mc_version: String::new(),
                    loader: "mixed".into(),
                    accent_color: String::new(),
                },
                tmp.path().to_str(),
            )
            .unwrap()
        };
        let previous = create("previous");
        db.set_active_preset_for_dir(tmp.path(), &previous.id)
            .unwrap();
        db.with_conn(|c| {
            c.execute_batch(
                "CREATE TRIGGER reject_active BEFORE INSERT ON dir_active_presets
                 BEGIN SELECT RAISE(ABORT,'failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        for cancelled in [true, false] {
            let preset = create("incomplete");
            let err = finish_preset(
                &db,
                &storage,
                &preset.id,
                &[],
                Some(tmp.path()),
                &AtomicBool::new(cancelled),
            )
            .unwrap_err();
            assert_eq!(matches!(err, AppError::Cancelled(_)), cancelled);
            assert_eq!(db.list_presets().unwrap().len(), 1);
            assert_eq!(
                db.get_active_preset_for_dir(tmp.path()).unwrap().as_deref(),
                Some(previous.id.as_str())
            );
        }
    }
}
