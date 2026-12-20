use crate::core::app_config::get_curseforge_api_key;
use crate::core::fs_safety;
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::modpack::archive::{atomic_write_zip, is_disabled_jar_name, is_mod_jar_name};
use crate::core::modpack::formats::curseforge::{build_manifest_json, CurseForgeExportFile};
use crate::core::modpack::formats::mcbbs::{build_packmeta_json, McbbsAddonFile};
use crate::core::modpack::formats::mrpack::{build_index_json, MrpackExportFile};
use crate::core::modpack::formats::multimc::{build_instance_cfg, build_mmc_pack_json};
use crate::core::modpack::hash::{
    compute_sha1_and_sha512, curseforge_murmur2_file,
};
use crate::core::modpack::remote::{
    build_modrinth_env_map, lookup_curseforge_by_fingerprints, lookup_modrinth_by_sha512,
    ModrinthHashMatch,
};
use crate::core::storage::CasStorage;
use crate::core::version_scanner::{scan_installed_versions, validate_version_id};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    ExportModpackRequest, ExportModpackResult, ExportOverrideEntry, ModLoader, ModpackFormat,
    ProgressEvent, ShareManifest, ShareManifestMod, VersionExportInspect,
};
use chrono::Utc;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

const ALWAYS_EXCLUDED_TOP_NAMES: &[&str] = &[
    "mods",
    "logs",
    "crash-reports",
    "natives",
    ".fabric",
    ".cache",
    ".mixin.out",
    ".connector",
    "pcl",
    "hmcl",
    "versions",
    "libraries",
    "assets",
    "runtime",
    "usercache.json",
    "usernamecache.json",
    "launcher_accounts.json",
    "launcher_profiles.json",
    "realms_persistence.json",
    "command_history.txt",
];

fn is_forbidden_top_entry(name: &str, version_id: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if ALWAYS_EXCLUDED_TOP_NAMES.contains(&lower.as_str()) {
        return true;
    }
    if lower.ends_with(".tmp") || lower.ends_with(".log") || lower.ends_with(".lock") {
        return true;
    }
    if lower == format!("{}.jar", version_id.to_ascii_lowercase())
        || lower == format!("{}.json", version_id.to_ascii_lowercase())
        || lower == format!("{}-natives", version_id.to_ascii_lowercase())
        || lower.ends_with("-natives")
    {
        return true;
    }
    false
}

fn describe_override_entry(name: &str) -> (String, bool) {
    match name.to_ascii_lowercase().as_str() {
        "config" => ("config/（模组配置）".to_string(), true),
        "defaultconfigs" => ("defaultconfigs/（默认世界配置）".to_string(), true),
        "kubejs" => ("kubejs/（魔改脚本与资源）".to_string(), true),
        "shaderpacks" => ("shaderpacks/（光影包）".to_string(), true),
        "resourcepacks" => ("resourcepacks/（资源/材质包）".to_string(), true),
        "datapacks" => ("datapacks/（数据包）".to_string(), true),
        "options.txt" => ("options.txt（游戏基础设置）".to_string(), true),
        "optionsof.txt" => ("optionsof.txt（OptiFine 设置）".to_string(), true),
        "servers.dat" => ("servers.dat（服务器列表）".to_string(), true),
        "saves" => ("saves/（个人存档，体积较大）".to_string(), false),
        "screenshots" => ("screenshots/（游戏截图）".to_string(), false),
        "schematics" => ("schematics/（投影蓝图）".to_string(), false),
        "xaero" | "journeymap" | "voxelmap" => (format!("{name}/（小地图缓存）"), false),
        _ => (name.to_string(), false),
    }
}

fn dir_stats(path: &Path) -> (usize, u64) {
    if path.is_file() {
        let len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        return (1, len);
    }
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in WalkDir::new(path).follow_links(false).into_iter().flatten() {
        if entry.file_type().is_file() {
            count += 1;
            if let Ok(m) = entry.metadata() {
                bytes = bytes.saturating_add(m.len());
            }
        }
    }
    (count, bytes)
}

/// Inspect an installed game version directory to list mods & selectable override directories/files.
pub fn inspect_version_for_export(
    root_path: &Path,
    version_id: &str,
) -> AppResult<VersionExportInspect> {
    validate_version_id(version_id)?;
    let versions = scan_installed_versions(root_path, &[], None)?;
    let ver = versions
        .into_iter()
        .find(|v| v.id == version_id)
        .ok_or_else(|| AppError::NotFound(format!("未找到已安装的游戏版本: {version_id}")))?;

    let mut primary_loader = String::new();
    let mut primary_loader_ver = String::new();
    let mut optifine_version = None;
    for addon in &ver.addons {
        match addon.kind.to_ascii_lowercase().as_str() {
            "fabric" | "neoforge" | "forge" | "quilt" => {
                if primary_loader.is_empty() {
                    primary_loader = addon.kind.to_ascii_lowercase();
                    if addon.version != "installed" {
                        primary_loader_ver = addon.version.clone();
                    }
                }
            }
            "optifine" => {
                if addon.version != "installed" {
                    optifine_version = Some(addon.version.clone());
                }
            }
            _ => {}
        }
    }

    let mods_dir = PathBuf::from(&ver.mods_dir);
    let mut mod_count = 0usize;
    let mut enabled_mod_count = 0usize;
    let mut mods_total_bytes = 0u64;
    if let Ok(entries) = fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_string();
            if !is_mod_jar_name(&fname) {
                continue;
            }
            mod_count += 1;
            if !is_disabled_jar_name(&fname) {
                enabled_mod_count += 1;
            }
            if let Ok(m) = entry.metadata() {
                mods_total_bytes = mods_total_bytes.saturating_add(m.len());
            }
        }
    }

    let base_dir = if ver.is_isolated {
        PathBuf::from(&ver.version_dir)
    } else {
        PathBuf::from(&ver.root_path)
    };

    let mut override_entries = Vec::new();
    if let Ok(entries) = fs::read_dir(&base_dir) {
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            if is_forbidden_top_entry(&fname, version_id) {
                continue;
            }
            let p = entry.path();
            let is_dir = p.is_dir();
            if !is_dir && !p.is_file() {
                continue;
            }
            // For non-isolated shared .minecraft root, only expose well-known game config/resource items
            let (label, default_selected) = describe_override_entry(&fname);
            if !ver.is_isolated && !default_selected && !matches!(fname.to_ascii_lowercase().as_str(), "saves" | "screenshots" | "schematics") {
                continue;
            }
            let (file_count, total_bytes) = dir_stats(&p);
            if file_count == 0 {
                continue;
            }
            override_entries.push(ExportOverrideEntry {
                rel_path: fname,
                label,
                is_dir,
                file_count,
                total_bytes,
                default_selected,
            });
        }
    }

    override_entries.sort_by(|a, b| {
        b.default_selected
            .cmp(&a.default_selected)
            .then_with(|| a.rel_path.to_ascii_lowercase().cmp(&b.rel_path.to_ascii_lowercase()))
    });

    Ok(VersionExportInspect {
        version_id: ver.id,
        mc_version: ver.mc_version,
        loader: primary_loader,
        loader_version: primary_loader_ver,
        optifine_version,
        mod_count,
        enabled_mod_count,
        mods_total_bytes,
        override_entries,
    })
}

struct ExportModSource {
    file_name: String,
    disk_path: PathBuf,
    enabled: bool,
    sha256: Option<String>,
    mod_id: String,
    display_name: String,
    version: String,
    loader: ModLoader,
    file_size: u64,
}

struct ExportOverrideFile {
    /// Forward-slash relative path inside game dir (e.g. `config/sodium.json`).
    rel_path: String,
    disk_path: PathBuf,
}

fn build_mrpack_export_file(
    file_name: &str,
    matched: &ModrinthHashMatch,
    fallback_size: u64,
) -> MrpackExportFile {
    let mut hashes = BTreeMap::new();
    hashes.insert("sha1".to_string(), matched.sha1.clone());
    hashes.insert("sha512".to_string(), matched.sha512.clone());
    let env = build_modrinth_env_map(Some(&matched.client_side), Some(&matched.server_side));
    MrpackExportFile {
        path: format!("mods/{file_name}"),
        hashes,
        env,
        downloads: vec![matched.download_url.clone()],
        file_size: if matched.file_size > 0 {
            matched.file_size
        } else {
            fallback_size
        },
    }
}

/// Export a preset or installed game version into any supported modpack format.
pub async fn export_modpack<F>(
    db: Arc<Database>,
    storage: Arc<CasStorage>,
    cas_lock: Arc<RwLock<()>>,
    req: ExportModpackRequest,
    on_progress: F,
) -> AppResult<ExportModpackResult>
where
    F: Fn(ProgressEvent) + Send + Sync + 'static,
{
    let start = Instant::now();
    let format = ModpackFormat::from_export_str(&req.format).ok_or_else(|| {
        AppError::InvalidInput(format!("不支持的导出格式: {}", req.format))
    })?;
    let output_path = PathBuf::from(req.output_path.trim());
    if req.output_path.trim().is_empty() {
        return Err(AppError::InvalidInput("导出文件路径不能为空".into()));
    }

    let online_prefer = req.package_mode.eq_ignore_ascii_case("online_prefer");
    let mut warnings = Vec::new();

    on_progress(ProgressEvent::new(
        "export-modpack",
        5,
        100,
        "正在收集要打包的模组与配置文件...",
    ));

    // 1. Collect source mods and optional override files inside spawn_blocking
    let (mods_to_export, override_files, optifine_ver) = {
        let db_c = db.clone();
        let storage_c = storage.clone();
        let cas_lock_c = cas_lock.clone();
        let req_c = req.clone();
        tauri::async_runtime::spawn_blocking(move || -> AppResult<(Vec<ExportModSource>, Vec<ExportOverrideFile>, Option<String>)> {
            let _guard = cas_lock_c
                .read()
                .map_err(|_| AppError::Other("仓库锁异常".into()))?;
            collect_export_sources(&db_c, &storage_c, &req_c)
        })
        .await
        .map_err(|e| AppError::Other(format!("收集导出文件异常: {e}")))??
    };

    if format == ModpackFormat::Craftshelf && !override_files.is_empty() {
        warnings.push("CraftShelf (.mcpreset.zip) 格式仅保存模组清单与 JAR，已自动忽略覆盖配置文件。".into());
    }

    // 2. Optional online metadata lookup when `package_mode == "online_prefer"`
    let mut mrpack_remote_by_idx: HashMap<usize, MrpackExportFile> = HashMap::new();
    let mut cf_remote_by_idx: HashMap<usize, CurseForgeExportFile> = HashMap::new();

    if online_prefer && !mods_to_export.is_empty() {
        match format {
            ModpackFormat::Mrpack => {
                on_progress(ProgressEvent::new(
                    "export-modpack",
                    15,
                    100,
                    "正在反查 Modrinth 哈希以生成轻量下载清单...",
                ));
                let paths: Vec<PathBuf> = mods_to_export.iter().map(|m| m.disk_path.clone()).collect();
                let hashed: Vec<Option<(String, String, u64)>> =
                    tauri::async_runtime::spawn_blocking(move || {
                        paths
                            .par_iter()
                            .map(|p| compute_sha1_and_sha512(p).ok())
                            .collect()
                    })
                    .await
                    .unwrap_or_default();

                let sha512s: Vec<String> = hashed
                    .iter()
                    .filter_map(|opt| opt.as_ref().map(|(_, s512, _)| s512.clone()))
                    .collect();

                match lookup_modrinth_by_sha512(&sha512s).await {
                    Ok(matches) => {
                        for (idx, opt) in hashed.iter().enumerate() {
                            let Some((_, sha512, _)) = opt else { continue };
                            if let Some(m) = matches.get(&sha512.to_ascii_lowercase()) {
                                let item = &mods_to_export[idx];
                                mrpack_remote_by_idx.insert(
                                    idx,
                                    build_mrpack_export_file(&item.file_name, m, item.file_size),
                                );
                            }
                        }
                        let bundled_fallback = mods_to_export.len().saturating_sub(mrpack_remote_by_idx.len());
                        if bundled_fallback > 0 {
                            warnings.push(format!(
                                "Modrinth 轻量模式已匹配 {} 个直链模组，其余 {} 个未命中模组已自动内嵌到 overrides/mods/。",
                                mrpack_remote_by_idx.len(),
                                bundled_fallback
                            ));
                        }
                    }
                    Err(e) => {
                        warnings.push(format!(
                            "Modrinth 哈希反查失败（{e}），已自动切换为全量内嵌 JAR 离线打包。"
                        ));
                    }
                }
            }
            ModpackFormat::Curseforge => {
                if let Some(api_key) = get_curseforge_api_key(&db)? {
                    on_progress(ProgressEvent::new(
                        "export-modpack",
                        15,
                        100,
                        "正在计算 CurseForge 指纹并反查文件 ID...",
                    ));
                    let paths: Vec<PathBuf> = mods_to_export.iter().map(|m| m.disk_path.clone()).collect();
                    let fps: Vec<Option<u32>> = tauri::async_runtime::spawn_blocking(move || {
                        paths
                            .par_iter()
                            .map(|p| curseforge_murmur2_file(p).ok())
                            .collect()
                    })
                    .await
                    .unwrap_or_default();
                    let valid_fps: Vec<u32> = fps.iter().filter_map(|v| *v).collect();
                    match lookup_curseforge_by_fingerprints(&api_key, &valid_fps).await {
                        Ok(matches) => {
                            for (idx, opt) in fps.iter().enumerate() {
                                let Some(fp) = opt else { continue };
                                if let Some(m) = matches.get(fp) {
                                    cf_remote_by_idx.insert(
                                        idx,
                                        CurseForgeExportFile {
                                            project_id: m.project_id,
                                            file_id: m.file_id,
                                            required: mods_to_export[idx].enabled,
                                        },
                                    );
                                }
                            }
                            let fallback = mods_to_export.len().saturating_sub(cf_remote_by_idx.len());
                            if fallback > 0 {
                                warnings.push(format!(
                                    "CurseForge 轻量模式已匹配 {} 个在线模组，其余 {} 个未命中模组已自动内嵌到 overrides/mods/。",
                                    cf_remote_by_idx.len(),
                                    fallback
                                ));
                            }
                        }
                        Err(e) => {
                            warnings.push(format!(
                                "CurseForge 指纹反查失败（{e}），已自动切换为全量内嵌 JAR 离线打包。"
                            ));
                        }
                    }
                } else {
                    warnings.push("未配置 CurseForge API Key，已自动以离线内嵌 JAR 模式导出。".into());
                }
            }
            _ => {}
        }
    }

    // 3. Stream-write the target archive atomically
    let on_progress = Arc::new(on_progress);
    let prog_c = on_progress.clone();
    let cas_lock_c = cas_lock.clone();
    let out_c = output_path.clone();
    let req_c = req.clone();
    let (total_bytes, bundled_count, remote_count, override_count) =
        tauri::async_runtime::spawn_blocking(move || -> AppResult<(u64, usize, usize, usize)> {
            let _guard = cas_lock_c
                .read()
                .map_err(|_| AppError::Other("仓库锁异常".into()))?;
            write_export_archive(
                &out_c,
                format,
                &req_c,
                optifine_ver.as_deref(),
                &mods_to_export,
                &override_files,
                &mrpack_remote_by_idx,
                &cf_remote_by_idx,
                &*prog_c,
            )
        })
        .await
        .map_err(|e| AppError::Other(format!("写入整合包压缩文件异常: {e}")))??;

    on_progress(ProgressEvent::new(
        "export-modpack",
        100,
        100,
        "整合包导出完成",
    ));

    Ok(ExportModpackResult {
        output_path: output_path.to_string_lossy().to_string(),
        format,
        bundled_mod_count: bundled_count,
        remote_mod_count: remote_count,
        override_file_count: override_count,
        total_bytes,
        warnings,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn collect_export_sources(
    db: &Database,
    storage: &CasStorage,
    req: &ExportModpackRequest,
) -> AppResult<(Vec<ExportModSource>, Vec<ExportOverrideFile>, Option<String>)> {
    let mut mods = Vec::new();
    let mut overrides = Vec::new();
    let mut optifine_ver = None;
    let mut used_names: HashSet<String> = HashSet::new();

    if req.source_kind.eq_ignore_ascii_case("version") {
        let root_str = req
            .root_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("导出游戏版本需要指定游戏根目录".into()))?;
        let version_id = req
            .version_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("导出游戏版本需要指定版本名称".into()))?;
        validate_version_id(version_id)?;

        let root_path = PathBuf::from(root_str);
        let inspect = inspect_version_for_export(&root_path, version_id)?;
        optifine_ver = inspect.optifine_version;

        let versions = scan_installed_versions(&root_path, &[], None)?;
        let ver = versions
            .into_iter()
            .find(|v| v.id == version_id)
            .ok_or_else(|| AppError::NotFound(format!("未找到游戏版本: {version_id}")))?;
        let mods_dir = PathBuf::from(&ver.mods_dir);
        let base_dir = if ver.is_isolated {
            PathBuf::from(&ver.version_dir)
        } else {
            PathBuf::from(&ver.root_path)
        };

        if let Ok(entries) = fs::read_dir(&mods_dir) {
            let mut raw_paths: Vec<(String, PathBuf)> = entries
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    if !p.is_file() {
                        return None;
                    }
                    let fname = e.file_name().to_string_lossy().to_string();
                    if !is_mod_jar_name(&fname) {
                        return None;
                    }
                    Some((fname, p))
                })
                .collect();
            raw_paths.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));

            for (fname, path) in raw_paths {
                let enabled = !is_disabled_jar_name(&fname);
                if !req.include_disabled && !enabled {
                    continue;
                }
                let clean = fs_safety::sanitize_single_filename(&fname)?;
                if !used_names.insert(clean.to_ascii_lowercase()) {
                    continue;
                }
                let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                mods.push(ExportModSource {
                    file_name: clean.clone(),
                    disk_path: path,
                    enabled,
                    sha256: None,
                    mod_id: String::new(),
                    display_name: clean,
                    version: String::new(),
                    loader: ModLoader::Unknown,
                    file_size: size,
                });
            }
        }

        // Gather user-selected override directories/files, enforcing sensitive-file exclusions
        let mut seen_rel: HashSet<String> = HashSet::new();
        for top in &req.include_overrides {
            let top_clean = match fs_safety::sanitize_single_filename(top.trim()) {
                Ok(n) => n,
                Err(_) => continue,
            };
            if is_forbidden_top_entry(&top_clean, version_id) {
                continue;
            }
            let target = match fs_safety::safe_join(&base_dir, &top_clean) {
                Ok(p) => p,
                Err(_) => continue,
            };
            if target.is_file() {
                if seen_rel.insert(top_clean.to_ascii_lowercase()) {
                    overrides.push(ExportOverrideFile {
                        rel_path: top_clean,
                        disk_path: target,
                    });
                }
            } else if target.is_dir() {
                for entry in WalkDir::new(&target).follow_links(false).into_iter().flatten() {
                    if !entry.file_type().is_file() {
                        continue;
                    }
                    let Ok(rel_os) = entry.path().strip_prefix(&base_dir) else {
                        continue;
                    };
                    let rel_str = rel_os.to_string_lossy().replace('\\', "/");
                    let fname_lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if fname_lower.ends_with(".tmp") || fname_lower.ends_with(".lock") {
                        continue;
                    }
                    if seen_rel.insert(rel_str.to_ascii_lowercase()) {
                        overrides.push(ExportOverrideFile {
                            rel_path: rel_str,
                            disk_path: entry.path().to_path_buf(),
                        });
                    }
                }
            }
        }
    } else {
        // Preset source
        let preset_id = req
            .preset_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("导出预设需要指定 presetId".into()))?;
        let all_mods = db.get_preset_mods(preset_id)?;
        for item in all_mods {
            if !req.include_disabled && !item.enabled {
                continue;
            }
            let blob = storage.blob_path(&item.mod_hash)?;
            if !blob.is_file() {
                return Err(AppError::NotFound(format!(
                    "仓库中缺失模组文件，无法导出: {}",
                    item.file_name
                )));
            }
            let mut clean = fs_safety::sanitize_single_filename(&item.file_name)?;
            if !item.enabled && !is_disabled_jar_name(&clean) && req.format != "craftshelf" {
                clean = format!("{clean}.disabled");
            }
            let mut unique_name = clean.clone();
            if used_names.contains(&unique_name.to_ascii_lowercase()) {
                let short = item.mod_hash.get(..6).unwrap_or(&item.mod_hash);
                let mut n = 1usize;
                loop {
                    let cand = if n == 1 {
                        format!("{short}-{clean}")
                    } else {
                        format!("{short}-{n}-{clean}")
                    };
                    if !used_names.contains(&cand.to_ascii_lowercase()) {
                        unique_name = fs_safety::sanitize_single_filename(&cand)?;
                        break;
                    }
                    n += 1;
                }
            }
            used_names.insert(unique_name.to_ascii_lowercase());

            mods.push(ExportModSource {
                file_name: unique_name,
                disk_path: blob,
                enabled: item.enabled,
                sha256: Some(item.mod_hash),
                mod_id: item.mod_info.mod_id,
                display_name: item.mod_info.name,
                version: item.mod_info.version,
                loader: item.mod_info.loader,
                file_size: item.mod_info.file_size,
            });
        }
    }

    Ok((mods, overrides, optifine_ver))
}

#[allow(clippy::too_many_arguments)]
fn write_export_archive<F>(
    output_path: &Path,
    format: ModpackFormat,
    req: &ExportModpackRequest,
    optifine_version: Option<&str>,
    mods: &[ExportModSource],
    overrides: &[ExportOverrideFile],
    mrpack_remote: &HashMap<usize, MrpackExportFile>,
    cf_remote: &HashMap<usize, CurseForgeExportFile>,
    on_progress: &F,
) -> AppResult<(u64, usize, usize, usize)>
where
    F: Fn(ProgressEvent),
{
    let text_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let stored_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let total_steps = mods.len() + overrides.len() + 2;
    let mut done = 0usize;
    let emit = |done_ref: &mut usize, label: String| {
        *done_ref += 1;
        let pct = 20 + ((*done_ref).saturating_mul(75) / total_steps.max(1));
        on_progress(ProgressEvent::new(
            "export-modpack",
            pct.min(95),
            100,
            label,
        ));
    };

    let mut bundled_mod_count = 0usize;
    let mut remote_mod_count = 0usize;
    let mut override_file_count = 0usize;

    let total_bytes = atomic_write_zip(output_path, |zip| {
        match format {
            ModpackFormat::Craftshelf => {
                let mut manifest_mods = Vec::with_capacity(mods.len());
                for m in mods {
                    let (sha256, mod_id, name, version, loader, size) = if let Some(ref h) = m.sha256 {
                        (
                            h.clone(),
                            m.mod_id.clone(),
                            m.display_name.clone(),
                            m.version.clone(),
                            m.loader.clone(),
                            m.file_size,
                        )
                    } else {
                        let (h, sz) = CasStorage::hash_file(&m.disk_path)?;
                        let parsed = parse_mod_from_file(&m.disk_path, h.clone(), sz);
                        (
                            h,
                            parsed.info.mod_id,
                            parsed.info.name,
                            parsed.info.version,
                            parsed.info.loader,
                            sz,
                        )
                    };
                    manifest_mods.push(ShareManifestMod {
                        hash: sha256,
                        file_name: m.file_name.clone(),
                        enabled: m.enabled,
                        mod_id,
                        name,
                        version,
                        loader,
                        file_size: size,
                    });
                }

                let manifest = ShareManifest {
                    schema_version: 1,
                    app_name: "CraftShelf".to_string(),
                    exported_at: Utc::now().to_rfc3339(),
                    name: req.name.trim().to_string(),
                    description: req.description.trim().to_string(),
                    mc_version: req.mc_version.trim().to_string(),
                    loader: if req.loader.trim().is_empty() {
                        "mixed".to_string()
                    } else {
                        req.loader.trim().to_string()
                    },
                    accent_color: "#10B981".to_string(),
                    include_disabled: req.include_disabled,
                    mods: manifest_mods,
                };

                zip.start_file("manifest.json", text_opts)?;
                zip.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;

                zip.start_file("README.txt", text_opts)?;
                let readme = format!(
                    "CraftShelf 预设分享包 — {}\nMinecraft: {} | 加载器: {} | 模组数: {}\n拖入 CraftShelf 即可一键部署游玩或导入为预设。\n",
                    manifest.name, manifest.mc_version, manifest.loader, manifest.mods.len()
                );
                zip.write_all(readme.as_bytes())?;
                emit(&mut done, "已写入 CraftShelf 清单".to_string());

                for m in mods {
                    zip.start_file(format!("mods/{}", m.file_name), stored_opts)?;
                    let mut src = File::open(&m.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    bundled_mod_count += 1;
                    emit(&mut done, format!("正在打包 {}", m.display_name));
                }
            }

            ModpackFormat::Mrpack => {
                let mut remote_entries: Vec<MrpackExportFile> = Vec::new();
                for (idx, _m) in mods.iter().enumerate() {
                    if let Some(rf) = mrpack_remote.get(&idx) {
                        remote_entries.push(MrpackExportFile {
                            path: rf.path.clone(),
                            hashes: rf.hashes.clone(),
                            env: rf.env.clone(),
                            downloads: rf.downloads.clone(),
                            file_size: rf.file_size,
                        });
                    }
                }
                remote_mod_count = remote_entries.len();

                let index_json = build_index_json(
                    &req.name,
                    &req.pack_version,
                    &req.description,
                    &req.mc_version,
                    &req.loader,
                    req.loader_version.as_deref(),
                    &remote_entries,
                )?;
                zip.start_file("modrinth.index.json", text_opts)?;
                zip.write_all(index_json.as_bytes())?;
                emit(&mut done, "已写入 modrinth.index.json".to_string());

                for (idx, m) in mods.iter().enumerate() {
                    if mrpack_remote.contains_key(&idx) {
                        continue;
                    }
                    zip.start_file(format!("overrides/mods/{}", m.file_name), stored_opts)?;
                    let mut src = File::open(&m.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    bundled_mod_count += 1;
                    emit(&mut done, format!("正在内嵌模组 {}", m.file_name));
                }

                for ov in overrides {
                    let opts = choose_zip_opts(&ov.rel_path, text_opts, stored_opts);
                    zip.start_file(format!("overrides/{}", ov.rel_path), opts)?;
                    let mut src = File::open(&ov.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    override_file_count += 1;
                    if override_file_count % 25 == 0 {
                        emit(&mut done, format!("正在打包覆盖文件 {}", ov.rel_path));
                    }
                }
            }

            ModpackFormat::Mcbbs => {
                let mut pack_files: Vec<McbbsAddonFile> = Vec::with_capacity(mods.len() + overrides.len());

                for m in mods {
                    let (sha1, _, _) = compute_sha1_and_sha512(&m.disk_path)?;
                    pack_files.push(McbbsAddonFile {
                        file_type: "addon".to_string(),
                        force: true,
                        path: format!("mods/{}", m.file_name),
                        hash: sha1,
                    });
                    zip.start_file(format!("overrides/mods/{}", m.file_name), stored_opts)?;
                    let mut src = File::open(&m.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    bundled_mod_count += 1;
                    emit(&mut done, format!("正在内嵌模组 {}", m.file_name));
                }

                for ov in overrides {
                    let (sha1, _, _) = compute_sha1_and_sha512(&ov.disk_path)?;
                    pack_files.push(McbbsAddonFile {
                        file_type: "addon".to_string(),
                        force: true,
                        path: ov.rel_path.clone(),
                        hash: sha1,
                    });
                    let opts = choose_zip_opts(&ov.rel_path, text_opts, stored_opts);
                    zip.start_file(format!("overrides/{}", ov.rel_path), opts)?;
                    let mut src = File::open(&ov.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    override_file_count += 1;
                    if override_file_count % 25 == 0 {
                        emit(&mut done, format!("正在打包覆盖文件 {}", ov.rel_path));
                    }
                }

                let meta_json = build_packmeta_json(
                    &req.name,
                    &req.pack_version,
                    &req.author,
                    &req.description,
                    &req.mc_version,
                    &req.loader,
                    req.loader_version.as_deref(),
                    optifine_version,
                    &pack_files,
                )?;
                zip.start_file("mcbbs.packmeta", text_opts)?;
                zip.write_all(meta_json.as_bytes())?;
                emit(&mut done, "已写入 mcbbs.packmeta".to_string());
            }

            ModpackFormat::Multimc => {
                let cfg = build_instance_cfg(&req.name, &req.description);
                zip.start_file("instance.cfg", text_opts)?;
                zip.write_all(cfg.as_bytes())?;

                let mmc_json = build_mmc_pack_json(
                    &req.mc_version,
                    &req.loader,
                    req.loader_version.as_deref(),
                )?;
                zip.start_file("mmc-pack.json", text_opts)?;
                zip.write_all(mmc_json.as_bytes())?;
                emit(&mut done, "已写入 instance.cfg 与 mmc-pack.json".to_string());

                for m in mods {
                    zip.start_file(format!(".minecraft/mods/{}", m.file_name), stored_opts)?;
                    let mut src = File::open(&m.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    bundled_mod_count += 1;
                    emit(&mut done, format!("正在内嵌模组 {}", m.file_name));
                }

                for ov in overrides {
                    let opts = choose_zip_opts(&ov.rel_path, text_opts, stored_opts);
                    zip.start_file(format!(".minecraft/{}", ov.rel_path), opts)?;
                    let mut src = File::open(&ov.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    override_file_count += 1;
                    if override_file_count % 25 == 0 {
                        emit(&mut done, format!("正在打包覆盖文件 {}", ov.rel_path));
                    }
                }
            }

            ModpackFormat::Curseforge => {
                let mut cf_entries: Vec<CurseForgeExportFile> = Vec::new();
                for (idx, _) in mods.iter().enumerate() {
                    if let Some(cf) = cf_remote.get(&idx) {
                        cf_entries.push(CurseForgeExportFile {
                            project_id: cf.project_id,
                            file_id: cf.file_id,
                            required: cf.required,
                        });
                    }
                }
                remote_mod_count = cf_entries.len();

                let manifest_json = build_manifest_json(
                    &req.name,
                    &req.pack_version,
                    &req.author,
                    &req.mc_version,
                    &req.loader,
                    req.loader_version.as_deref(),
                    &cf_entries,
                )?;
                zip.start_file("manifest.json", text_opts)?;
                zip.write_all(manifest_json.as_bytes())?;
                emit(&mut done, "已写入 CurseForge manifest.json".to_string());

                for (idx, m) in mods.iter().enumerate() {
                    if cf_remote.contains_key(&idx) {
                        continue;
                    }
                    zip.start_file(format!("overrides/mods/{}", m.file_name), stored_opts)?;
                    let mut src = File::open(&m.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    bundled_mod_count += 1;
                    emit(&mut done, format!("正在内嵌模组 {}", m.file_name));
                }

                for ov in overrides {
                    let opts = choose_zip_opts(&ov.rel_path, text_opts, stored_opts);
                    zip.start_file(format!("overrides/{}", ov.rel_path), opts)?;
                    let mut src = File::open(&ov.disk_path)?;
                    std::io::copy(&mut src, zip)?;
                    override_file_count += 1;
                    if override_file_count % 25 == 0 {
                        emit(&mut done, format!("正在打包覆盖文件 {}", ov.rel_path));
                    }
                }
            }

            ModpackFormat::Hmcl | ModpackFormat::GenericZip => {
                return Err(AppError::InvalidInput("该格式仅支持导入，导出请选择 MCBBS / Modrinth / MultiMC / CurseForge 或 CraftShelf".into()));
            }
        }
        Ok(())
    })?;

    Ok((total_bytes, bundled_mod_count, remote_mod_count, override_file_count))
}

fn choose_zip_opts(
    rel_path: &str,
    deflated: SimpleFileOptions,
    stored: SimpleFileOptions,
) -> SimpleFileOptions {
    let lower = rel_path.to_ascii_lowercase();
    if lower.ends_with(".jar")
        || lower.ends_with(".zip")
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".ogg")
        || lower.ends_with(".gz")
        || lower.ends_with(".mrpack")
    {
        stored
    } else {
        deflated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::modpack::remote::normalize_modrinth_env_side;

    fn sample_match(client_side: &str, server_side: &str, file_size: u64) -> ModrinthHashMatch {
        ModrinthHashMatch {
            download_url: "https://cdn.modrinth.com/data/abc/mod.jar".to_string(),
            sha1: "1111111111111111111111111111111111111111".to_string(),
            sha512: "2".repeat(128),
            file_size,
            project_id: Some("abc".to_string()),
            client_side: client_side.to_string(),
            server_side: server_side.to_string(),
        }
    }

    #[test]
    fn test_mrpack_export_env_mapping_avoids_hardcoded_required() {
        use crate::core::modpack::remote::{
            merge_modrinth_env_side, parse_valid_modrinth_env_side,
        };
        // Client-only mod
        let client_only = build_mrpack_export_file(
            "sodium.jar",
            &sample_match("required", "unsupported", 4096),
            1024,
        );
        assert_eq!(client_only.path, "mods/sodium.jar");
        assert_eq!(client_only.env.get("client").map(String::as_str), Some("required"));
        assert_eq!(client_only.env.get("server").map(String::as_str), Some("unsupported"));
        assert_eq!(client_only.file_size, 4096);

        // Server-only mod
        let server_only = build_mrpack_export_file(
            "lithium-server.jar",
            &sample_match("unsupported", "required", 0),
            2048,
        );
        assert_eq!(server_only.env.get("client").map(String::as_str), Some("unsupported"));
        assert_eq!(server_only.env.get("server").map(String::as_str), Some("required"));
        assert_eq!(server_only.file_size, 2048); // fallback size

        // Unknown / missing / unrecognized values safely default to "optional"
        let unknown = build_mrpack_export_file(
            "mystery.jar",
            &sample_match("unknown", "invalid", 512),
            512,
        );
        assert_eq!(unknown.env.get("client").map(String::as_str), Some("optional"));
        assert_eq!(unknown.env.get("server").map(String::as_str), Some("optional"));

        assert_eq!(normalize_modrinth_env_side(None), "optional");
        assert_eq!(normalize_modrinth_env_side(Some("")), "optional");
        assert_eq!(normalize_modrinth_env_side(Some("REQUIRED")), "required");
        assert_eq!(normalize_modrinth_env_side(Some("Unsupported")), "unsupported");
        assert_eq!(normalize_modrinth_env_side(Some("optional")), "optional");

        assert_eq!(parse_valid_modrinth_env_side(None), None);
        assert_eq!(parse_valid_modrinth_env_side(Some("unknown")), None);
        assert_eq!(
            parse_valid_modrinth_env_side(Some("Required")).as_deref(),
            Some("required")
        );

        // Field-by-field merge never overwrites a valid version-level side with "optional" when project field is missing/invalid
        assert_eq!(merge_modrinth_env_side(Some("required"), None), "required");
        assert_eq!(
            merge_modrinth_env_side(Some("unsupported"), Some("unknown")),
            "unsupported"
        );
        assert_eq!(merge_modrinth_env_side(Some("required"), Some("")), "required");
        assert_eq!(
            merge_modrinth_env_side(Some("optional"), Some("required")),
            "required"
        );
        assert_eq!(
            merge_modrinth_env_side(Some("required"), Some("unsupported")),
            "unsupported"
        );
        assert_eq!(
            merge_modrinth_env_side(None, Some("unsupported")),
            "unsupported"
        );
        assert_eq!(merge_modrinth_env_side(None, None), "optional");
        assert_eq!(
            merge_modrinth_env_side(Some("invalid"), Some("bad")),
            "optional"
        );
    }
}
