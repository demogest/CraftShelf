use crate::core::app_config::get_curseforge_api_key;
use crate::core::fs_safety;
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::modpack::archive::{atomic_write_zip, is_disabled_jar_name, is_mod_jar_name};
use crate::core::modpack::formats::curseforge::{build_manifest_json, CurseForgeExportFile};
use crate::core::modpack::formats::mcbbs::{build_packmeta_json, McbbsAddonFile};
use crate::core::modpack::formats::mrpack::{build_index_json, MrpackExportFile};
use crate::core::modpack::formats::multimc::{build_instance_cfg, build_mmc_pack_json};
use crate::core::modpack::hash::{compute_sha1_and_sha512, curseforge_murmur2_file};
use crate::core::modpack::remote::{
    build_modrinth_env_map, lookup_curseforge_by_fingerprints, lookup_modrinth_by_sha512,
    parse_valid_modrinth_env_side, ModrinthHashMatch,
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
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive};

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
            if !ver.is_isolated
                && !default_selected
                && !matches!(
                    fname.to_ascii_lowercase().as_str(),
                    "saves" | "screenshots" | "schematics"
                )
            {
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
        b.default_selected.cmp(&a.default_selected).then_with(|| {
            a.rel_path
                .to_ascii_lowercase()
                .cmp(&b.rel_path.to_ascii_lowercase())
        })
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

struct CollectedExportSources {
    mods: Vec<ExportModSource>,
    overrides: Vec<ExportOverrideFile>,
    optifine_ver: Option<String>,
    detected_loader: Option<String>,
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
    let env = build_modrinth_env_map(
        matched.client_side.as_deref(),
        matched.server_side.as_deref(),
    );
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

const MAX_DESCRIPTOR_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModSideVerdict {
    /// Confirmed client-only mod (excluded when `server_subset_only == true`).
    ClientOnly,
    /// Confirmed server-compatible mod.
    ServerCompatible,
    /// Environment cannot be determined (safely retained and flagged for manual review).
    Unknown,
}

fn read_zip_text_bounded<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_name: &str,
) -> Option<String> {
    let entry = archive.by_name(entry_name).ok()?;
    let mut text = String::new();
    entry
        .take(MAX_DESCRIPTOR_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

fn parse_env_value(raw: Option<&str>) -> ModSideVerdict {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("client") => ModSideVerdict::ClientOnly,
        Some("*" | "server" | "dedicated_server") => ModSideVerdict::ServerCompatible,
        _ => ModSideVerdict::Unknown,
    }
}

fn detect_fabric_side(text: &str) -> ModSideVerdict {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return ModSideVerdict::Unknown;
    };
    parse_env_value(val.get("environment").and_then(|v| v.as_str()))
}

fn detect_quilt_side(text: &str) -> ModSideVerdict {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return ModSideVerdict::Unknown;
    };
    let minecraft_env = val
        .get("minecraft")
        .and_then(|m| m.get("environment"))
        .and_then(|v| v.as_str());
    let verdict = parse_env_value(minecraft_env);
    if verdict != ModSideVerdict::Unknown {
        return verdict;
    }
    let loader_env = val
        .get("quilt_loader")
        .and_then(|q| q.get("environment"))
        .and_then(|v| v.as_str());
    let verdict = parse_env_value(loader_env);
    if verdict != ModSideVerdict::Unknown {
        return verdict;
    }
    parse_env_value(val.get("environment").and_then(|v| v.as_str()))
}

fn detect_forge_toml_side(text: &str) -> ModSideVerdict {
    let Ok(val) = toml::from_str::<toml::Value>(text) else {
        return ModSideVerdict::Unknown;
    };
    // Forge 1.21.x supports root-level `clientSideOnly = true`.
    // Do not infer host mod side solely from dependency `side` or `displayTest`
    // combinations; without explicit `clientSideOnly = true`, stay conservative.
    if val.get("clientSideOnly").and_then(|v| v.as_bool()) == Some(true) {
        return ModSideVerdict::ClientOnly;
    }
    ModSideVerdict::Unknown
}

fn detect_local_jar_side(path: &Path, target_loader: &str) -> ModSideVerdict {
    let Ok(file) = File::open(path) else {
        return ModSideVerdict::Unknown;
    };
    let Ok(mut archive) = ZipArchive::new(file) else {
        return ModSideVerdict::Unknown;
    };

    let loader_norm = target_loader.trim().to_ascii_lowercase();
    match loader_norm.as_str() {
        "fabric" => {
            return read_zip_text_bounded(&mut archive, "fabric.mod.json")
                .map(|text| detect_fabric_side(&text))
                .unwrap_or(ModSideVerdict::Unknown);
        }
        "quilt" => {
            if let Some(text) = read_zip_text_bounded(&mut archive, "quilt.mod.json") {
                return detect_quilt_side(&text);
            }
            if let Some(text) = read_zip_text_bounded(&mut archive, "fabric.mod.json") {
                return detect_fabric_side(&text);
            }
            return ModSideVerdict::Unknown;
        }
        "neoforge" => {
            if let Some(text) = read_zip_text_bounded(&mut archive, "META-INF/neoforge.mods.toml") {
                return detect_forge_toml_side(&text);
            }
            if let Some(text) = read_zip_text_bounded(&mut archive, "META-INF/mods.toml") {
                return detect_forge_toml_side(&text);
            }
            return ModSideVerdict::Unknown;
        }
        "forge" | "forge-legacy" => {
            return read_zip_text_bounded(&mut archive, "META-INF/mods.toml")
                .map(|text| detect_forge_toml_side(&text))
                .unwrap_or(ModSideVerdict::Unknown);
        }
        _ => {}
    }

    let mut verdicts = Vec::new();
    if let Some(text) = read_zip_text_bounded(&mut archive, "fabric.mod.json") {
        verdicts.push(detect_fabric_side(&text));
    }
    if let Some(text) = read_zip_text_bounded(&mut archive, "quilt.mod.json") {
        verdicts.push(detect_quilt_side(&text));
    }
    if let Some(text) = read_zip_text_bounded(&mut archive, "META-INF/neoforge.mods.toml") {
        verdicts.push(detect_forge_toml_side(&text));
    }
    if let Some(text) = read_zip_text_bounded(&mut archive, "META-INF/mods.toml") {
        verdicts.push(detect_forge_toml_side(&text));
    }

    let has_server = verdicts.contains(&ModSideVerdict::ServerCompatible);
    let has_client = verdicts.contains(&ModSideVerdict::ClientOnly);
    match (has_server, has_client) {
        // Conflicting loader descriptors in an unspecified target loader pack: retain conservatively.
        (true, true) => ModSideVerdict::Unknown,
        (true, false) => ModSideVerdict::ServerCompatible,
        (false, true) => ModSideVerdict::ClientOnly,
        (false, false) => ModSideVerdict::Unknown,
    }
}

fn classify_mod_side_for_server(
    local: ModSideVerdict,
    modrinth_env: Option<(Option<&str>, Option<&str>)>,
) -> ModSideVerdict {
    if let Some((cs, ss)) = modrinth_env {
        let client = parse_valid_modrinth_env_side(cs);
        let server = parse_valid_modrinth_env_side(ss);

        // Explicit conflicts between local descriptor and Modrinth metadata:
        // conservatively retain and flag as Unknown so universal mods are never dropped.
        if local == ModSideVerdict::ServerCompatible && server.as_deref() == Some("unsupported") {
            return ModSideVerdict::Unknown;
        }
        if local == ModSideVerdict::ClientOnly
            && (server.as_deref() == Some("required") || client.as_deref() == Some("unsupported"))
        {
            return ModSideVerdict::Unknown;
        }

        if local == ModSideVerdict::ClientOnly {
            return ModSideVerdict::ClientOnly;
        }
        if local == ModSideVerdict::ServerCompatible {
            return ModSideVerdict::ServerCompatible;
        }

        // local == Unknown: rely on validated Modrinth server_side metadata.
        if server.as_deref() == Some("unsupported") && client.as_deref() != Some("unsupported") {
            return ModSideVerdict::ClientOnly;
        }
        if matches!(server.as_deref(), Some("required" | "optional")) {
            return ModSideVerdict::ServerCompatible;
        }
    }
    local
}

struct ServerSubsetFilterResult {
    kept_mods: Vec<ExportModSource>,
    mrpack_remote: HashMap<usize, MrpackExportFile>,
    cf_remote: HashMap<usize, CurseForgeExportFile>,
    excluded_client_only_mods: Vec<String>,
    unknown_side_mods: Vec<String>,
    dropped_contradictory_remote_count: usize,
}

fn filter_mods_for_server_subset(
    mods: Vec<ExportModSource>,
    mut mrpack_remote: HashMap<usize, MrpackExportFile>,
    mut cf_remote: HashMap<usize, CurseForgeExportFile>,
    modrinth_sides_by_idx: &HashMap<usize, (Option<String>, Option<String>)>,
    target_loader: &str,
) -> ServerSubsetFilterResult {
    let mut kept_mods = Vec::with_capacity(mods.len());
    let mut new_mrpack_remote = HashMap::new();
    let mut new_cf_remote = HashMap::new();
    let mut excluded_client_only_mods = Vec::new();
    let mut unknown_side_mods = Vec::new();
    let mut dropped_contradictory_remote_count = 0usize;

    for (old_idx, m) in mods.into_iter().enumerate() {
        let local_verdict = detect_local_jar_side(&m.disk_path, target_loader);
        let mr_env = modrinth_sides_by_idx
            .get(&old_idx)
            .map(|(cs, ss)| (cs.as_deref(), ss.as_deref()));
        let verdict = classify_mod_side_for_server(local_verdict, mr_env);
        let remote_server_unsupported =
            parse_valid_modrinth_env_side(mr_env.and_then(|(_, ss)| ss)).as_deref()
                == Some("unsupported");

        match verdict {
            ModSideVerdict::ClientOnly => {
                excluded_client_only_mods.push(m.file_name);
            }
            ModSideVerdict::Unknown | ModSideVerdict::ServerCompatible => {
                if verdict == ModSideVerdict::Unknown {
                    unknown_side_mods.push(m.file_name.clone());
                }
                let new_idx = kept_mods.len();
                kept_mods.push(m);
                if let Some(v) = mrpack_remote.remove(&old_idx) {
                    let entry_server_unsupported = v
                        .env
                        .get("server")
                        .map(|s| s.trim().eq_ignore_ascii_case("unsupported"))
                        .unwrap_or(false);
                    // For kept mods whose Modrinth remote metadata contradicts server support,
                    // drop the remote `.mrpack` mapping so the JAR is embedded in overrides/mods/.
                    if !remote_server_unsupported && !entry_server_unsupported {
                        new_mrpack_remote.insert(new_idx, v);
                    } else {
                        dropped_contradictory_remote_count += 1;
                    }
                }
                if let Some(v) = cf_remote.remove(&old_idx) {
                    new_cf_remote.insert(new_idx, v);
                }
            }
        }
    }

    ServerSubsetFilterResult {
        kept_mods,
        mrpack_remote: new_mrpack_remote,
        cf_remote: new_cf_remote,
        excluded_client_only_mods,
        unknown_side_mods,
        dropped_contradictory_remote_count,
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
    let format = ModpackFormat::from_export_str(&req.format)
        .ok_or_else(|| AppError::InvalidInput(format!("不支持的导出格式: {}", req.format)))?;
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
    let collected = {
        let db_c = db.clone();
        let storage_c = storage.clone();
        let cas_lock_c = cas_lock.clone();
        let req_c = req.clone();
        tauri::async_runtime::spawn_blocking(move || -> AppResult<CollectedExportSources> {
            let _guard = cas_lock_c
                .read()
                .map_err(|_| AppError::Other("仓库锁异常".into()))?;
            collect_export_sources(&db_c, &storage_c, &req_c)
        })
        .await
        .map_err(|e| AppError::Other(format!("收集导出文件异常: {e}")))??
    };
    let mut mods_to_export = collected.mods;
    let override_files = collected.overrides;
    let optifine_ver = collected.optifine_ver;
    let detected_loader = collected.detected_loader;

    if format == ModpackFormat::Craftshelf && !override_files.is_empty() {
        warnings.push(
            "CraftShelf (.mcpreset.zip) 格式仅保存模组清单与 JAR，已自动忽略覆盖配置文件。".into(),
        );
    }

    // 2. Optional online metadata lookup when `package_mode == "online_prefer"`
    let mut mrpack_remote_by_idx: HashMap<usize, MrpackExportFile> = HashMap::new();
    let mut cf_remote_by_idx: HashMap<usize, CurseForgeExportFile> = HashMap::new();
    let mut modrinth_sides_by_idx: HashMap<usize, (Option<String>, Option<String>)> =
        HashMap::new();
    let mut mrpack_lookup_ok = false;
    let mut cf_lookup_ok = false;

    if online_prefer && !mods_to_export.is_empty() {
        let need_modrinth_lookup = format == ModpackFormat::Mrpack || req.server_subset_only;
        if need_modrinth_lookup {
            on_progress(ProgressEvent::new(
                "export-modpack",
                15,
                100,
                if format == ModpackFormat::Mrpack {
                    "正在反查 Modrinth 哈希以生成轻量下载清单..."
                } else {
                    "正在反查 Modrinth 适用端信息..."
                },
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
                            modrinth_sides_by_idx
                                .insert(idx, (m.client_side.clone(), m.server_side.clone()));
                            if format == ModpackFormat::Mrpack {
                                let item = &mods_to_export[idx];
                                mrpack_remote_by_idx.insert(
                                    idx,
                                    build_mrpack_export_file(&item.file_name, m, item.file_size),
                                );
                            }
                        }
                    }
                    if format == ModpackFormat::Mrpack {
                        mrpack_lookup_ok = true;
                    }
                }
                Err(e) => {
                    if format == ModpackFormat::Mrpack {
                        warnings.push(format!(
                            "Modrinth 哈希反查失败（{e}），已自动切换为全量内嵌 JAR 离线打包。"
                        ));
                    } else {
                        warnings.push(format!(
                            "Modrinth 适用端反查失败（{e}），将仅依据本地 JAR 信息筛选服务端模组。"
                        ));
                    }
                }
            }
        }

        if format == ModpackFormat::Curseforge {
            if let Some(api_key) = get_curseforge_api_key(&db)? {
                on_progress(ProgressEvent::new(
                    "export-modpack",
                    15,
                    100,
                    "正在计算 CurseForge 指纹并反查文件 ID...",
                ));
                let paths: Vec<PathBuf> =
                    mods_to_export.iter().map(|m| m.disk_path.clone()).collect();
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
                        cf_lookup_ok = true;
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
    }

    // 2.5 Optional server-only mod subset filtering
    let mut excluded_client_only_mods = Vec::new();
    let mut unknown_side_mods = Vec::new();
    let mut dropped_contradictory_remote_count = 0usize;
    if req.server_subset_only && !mods_to_export.is_empty() {
        on_progress(ProgressEvent::new(
            "export-modpack",
            18,
            100,
            "正在识别并过滤纯客户端模组...",
        ));
        let cas_lock_c = cas_lock.clone();
        let req_loader_norm = req.loader.trim().to_ascii_lowercase();
        let target_loader = if req_loader_norm.is_empty()
            || req_loader_norm == "mixed"
            || req_loader_norm == "unknown"
        {
            detected_loader.clone().unwrap_or_default()
        } else {
            req.loader.clone()
        };
        let filtered =
            tauri::async_runtime::spawn_blocking(move || -> AppResult<ServerSubsetFilterResult> {
                let _guard = cas_lock_c
                    .read()
                    .map_err(|_| AppError::Other("仓库锁异常".into()))?;
                Ok(filter_mods_for_server_subset(
                    mods_to_export,
                    mrpack_remote_by_idx,
                    cf_remote_by_idx,
                    &modrinth_sides_by_idx,
                    &target_loader,
                ))
            })
            .await
            .map_err(|e| AppError::Other(format!("筛选服务端模组异常: {e}")))??;

        mods_to_export = filtered.kept_mods;
        mrpack_remote_by_idx = filtered.mrpack_remote;
        cf_remote_by_idx = filtered.cf_remote;
        excluded_client_only_mods = filtered.excluded_client_only_mods;
        unknown_side_mods = filtered.unknown_side_mods;
        dropped_contradictory_remote_count = filtered.dropped_contradictory_remote_count;

        if !excluded_client_only_mods.is_empty() {
            warnings.push(format!(
                "已自动过滤 {} 个纯客户端模组（服务端子集导出）。",
                excluded_client_only_mods.len()
            ));
        }
        if !unknown_side_mods.is_empty() {
            warnings.push(format!(
                "有 {} 个模组无法确定适用端，已安全保留，请在服务端启动前人工核查。",
                unknown_side_mods.len()
            ));
        }
        if dropped_contradictory_remote_count > 0 {
            warnings.push(format!(
                "有 {} 个保留模组的 Modrinth 远端元数据标记为不支持服务端，已改为内嵌 JAR 到 overrides/mods/。",
                dropped_contradictory_remote_count
            ));
        }
    }

    if mrpack_lookup_ok {
        let bundled_fallback = mods_to_export
            .len()
            .saturating_sub(mrpack_remote_by_idx.len());
        let unmatched_fallback =
            bundled_fallback.saturating_sub(dropped_contradictory_remote_count);
        if unmatched_fallback > 0 {
            warnings.push(format!(
                "Modrinth 轻量模式已匹配 {} 个直链模组，其余 {} 个未命中模组已自动内嵌到 overrides/mods/。",
                mrpack_remote_by_idx.len(),
                unmatched_fallback
            ));
        }
    }
    if cf_lookup_ok {
        let fallback = mods_to_export.len().saturating_sub(cf_remote_by_idx.len());
        if fallback > 0 {
            warnings.push(format!(
                "CurseForge 轻量模式已匹配 {} 个在线模组，其余 {} 个未命中模组已自动内嵌到 overrides/mods/。",
                cf_remote_by_idx.len(),
                fallback
            ));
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
        excluded_client_only_mods,
        unknown_side_mods,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn collect_export_sources(
    db: &Database,
    storage: &CasStorage,
    req: &ExportModpackRequest,
) -> AppResult<CollectedExportSources> {
    let mut mods = Vec::new();
    let mut overrides = Vec::new();
    let mut optifine_ver = None;
    let mut detected_loader = None;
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
        if !inspect.loader.trim().is_empty() {
            detected_loader = Some(inspect.loader);
        }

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
                for entry in WalkDir::new(&target)
                    .follow_links(false)
                    .into_iter()
                    .flatten()
                {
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

    Ok(CollectedExportSources {
        mods,
        overrides,
        optifine_ver,
        detected_loader,
    })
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
                    let (sha256, mod_id, name, version, loader, size) =
                        if let Some(ref h) = m.sha256 {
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
                let mut pack_files: Vec<McbbsAddonFile> =
                    Vec::with_capacity(mods.len() + overrides.len());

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
                emit(
                    &mut done,
                    "已写入 instance.cfg 与 mmc-pack.json".to_string(),
                );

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

    Ok((
        total_bytes,
        bundled_mod_count,
        remote_mod_count,
        override_file_count,
    ))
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
            client_side: parse_valid_modrinth_env_side(Some(client_side)),
            server_side: parse_valid_modrinth_env_side(Some(server_side)),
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
        assert_eq!(
            client_only.env.get("client").map(String::as_str),
            Some("required")
        );
        assert_eq!(
            client_only.env.get("server").map(String::as_str),
            Some("unsupported")
        );
        assert_eq!(client_only.file_size, 4096);

        // Server-only mod
        let server_only = build_mrpack_export_file(
            "lithium-server.jar",
            &sample_match("unsupported", "required", 0),
            2048,
        );
        assert_eq!(
            server_only.env.get("client").map(String::as_str),
            Some("unsupported")
        );
        assert_eq!(
            server_only.env.get("server").map(String::as_str),
            Some("required")
        );
        assert_eq!(server_only.file_size, 2048); // fallback size

        // Unknown / missing / unrecognized values safely default to "optional"
        let unknown =
            build_mrpack_export_file("mystery.jar", &sample_match("unknown", "invalid", 512), 512);
        assert_eq!(
            unknown.env.get("client").map(String::as_str),
            Some("optional")
        );
        assert_eq!(
            unknown.env.get("server").map(String::as_str),
            Some("optional")
        );

        assert_eq!(normalize_modrinth_env_side(None), "optional");
        assert_eq!(normalize_modrinth_env_side(Some("")), "optional");
        assert_eq!(normalize_modrinth_env_side(Some("REQUIRED")), "required");
        assert_eq!(
            normalize_modrinth_env_side(Some("Unsupported")),
            "unsupported"
        );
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
        assert_eq!(
            merge_modrinth_env_side(Some("required"), Some("")),
            "required"
        );
        assert_eq!(
            merge_modrinth_env_side(Some("optional"), Some("required")),
            "required"
        );
        // Explicit opposite declarations must never let project-level overwrite version-level.
        assert_eq!(
            merge_modrinth_env_side(Some("required"), Some("unsupported")),
            "required"
        );
        assert_eq!(
            merge_modrinth_env_side(Some("unsupported"), Some("required")),
            "unsupported"
        );
        assert_eq!(
            merge_modrinth_env_side(Some("optional"), Some("unsupported")),
            "optional"
        );
        assert_eq!(
            merge_modrinth_env_side(Some("unsupported"), Some("optional")),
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

    fn write_test_jar(path: &Path, entry_name: &str, content: &str) {
        let f = File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        z.start_file(entry_name, opts).unwrap();
        z.write_all(content.as_bytes()).unwrap();
        z.finish().unwrap();
    }

    fn make_export_source(file_name: &str, disk_path: PathBuf) -> ExportModSource {
        ExportModSource {
            file_name: file_name.to_string(),
            disk_path,
            enabled: true,
            sha256: None,
            mod_id: file_name.to_string(),
            display_name: file_name.to_string(),
            version: "1.0.0".to_string(),
            loader: ModLoader::Fabric,
            file_size: 128,
        }
    }

    #[test]
    fn test_server_subset_filters_fabric_quilt_forge_client_only_and_keeps_unknown() {
        let tmp = tempfile::TempDir::new().unwrap();

        let fabric_client = tmp.path().join("fabric-client.jar");
        write_test_jar(
            &fabric_client,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"client_mod","environment":"client"}"#,
        );

        let fabric_universal = tmp.path().join("fabric-universal.jar");
        write_test_jar(
            &fabric_universal,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"common_mod","environment":"*"}"#,
        );

        let fabric_no_env = tmp.path().join("fabric-no-env.jar");
        write_test_jar(
            &fabric_no_env,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"mystery_mod"}"#,
        );

        let quilt_client = tmp.path().join("quilt-client.jar");
        write_test_jar(
            &quilt_client,
            "quilt.mod.json",
            r#"{"schema_version":1,"quilt_loader":{"id":"qclient"},"minecraft":{"environment":"client"}}"#,
        );

        let forge_client = tmp.path().join("forge-client.jar");
        write_test_jar(
            &forge_client,
            "META-INF/mods.toml",
            r#"
modLoader="javafml"
loaderVersion="[47,)"
clientSideOnly=true
[[mods]]
modId="fclient"
"#,
        );

        let forge_ambiguous = tmp.path().join("forge-ambiguous.jar");
        write_test_jar(
            &forge_ambiguous,
            "META-INF/mods.toml",
            r#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="fboth"
displayTest="IGNORE_ALL_VERSION"
[[dependencies.fboth]]
modId="forge"
mandatory=true
versionRange="[47,)"
side="BOTH"
"#,
        );

        let mods = vec![
            make_export_source("fabric-client.jar", fabric_client),
            make_export_source("fabric-universal.jar", fabric_universal),
            make_export_source("fabric-no-env.jar", fabric_no_env),
            make_export_source("quilt-client.jar", quilt_client),
            make_export_source("forge-client.jar", forge_client),
            make_export_source("forge-ambiguous.jar", forge_ambiguous),
        ];

        let mut mrpack_remote = HashMap::new();
        mrpack_remote.insert(
            0,
            build_mrpack_export_file(
                "fabric-client.jar",
                &sample_match("required", "unsupported", 128),
                128,
            ),
        );
        mrpack_remote.insert(
            1,
            build_mrpack_export_file(
                "fabric-universal.jar",
                &sample_match("required", "required", 128),
                128,
            ),
        );
        mrpack_remote.insert(
            2,
            build_mrpack_export_file(
                "fabric-no-env.jar",
                &sample_match("unknown", "unknown", 128),
                128,
            ),
        );

        let filtered =
            filter_mods_for_server_subset(mods, mrpack_remote, HashMap::new(), &HashMap::new(), "");
        assert_eq!(
            filtered.excluded_client_only_mods,
            vec!["fabric-client.jar", "quilt-client.jar", "forge-client.jar"]
        );
        assert_eq!(
            filtered.unknown_side_mods,
            vec!["fabric-no-env.jar", "forge-ambiguous.jar"]
        );
        let kept_names: Vec<&str> = filtered
            .kept_mods
            .iter()
            .map(|m| m.file_name.as_str())
            .collect();
        assert_eq!(
            kept_names,
            vec![
                "fabric-universal.jar",
                "fabric-no-env.jar",
                "forge-ambiguous.jar"
            ]
        );
        // Remote map indices must be remapped after excluding index 0.
        assert_eq!(
            filtered.mrpack_remote.get(&0).map(|f| f.path.as_str()),
            Some("mods/fabric-universal.jar")
        );
        assert_eq!(
            filtered.mrpack_remote.get(&1).map(|f| f.path.as_str()),
            Some("mods/fabric-no-env.jar")
        );
        assert!(!filtered.mrpack_remote.contains_key(&2));
    }

    #[test]
    fn test_server_subset_conflicts_keep_unknown_and_embed_contradictory_mrpack() {
        let tmp = tempfile::TempDir::new().unwrap();
        let universal_jar = tmp.path().join("universal-conflict.jar");
        write_test_jar(
            &universal_jar,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"uni_conflict","environment":"*"}"#,
        );
        let no_env_jar = tmp.path().join("mystery-online-client.jar");
        write_test_jar(
            &no_env_jar,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"mystery_client"}"#,
        );
        let server_req_jar = tmp.path().join("server-req.jar");
        write_test_jar(
            &server_req_jar,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"server_req"}"#,
        );
        let double_unsupported = tmp.path().join("broken-meta.jar");
        write_test_jar(
            &double_unsupported,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"broken_meta"}"#,
        );
        let client_vs_req = tmp.path().join("client-vs-required.jar");
        write_test_jar(
            &client_vs_req,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"client_vs_req","environment":"client"}"#,
        );

        let mods = vec![
            make_export_source("universal-conflict.jar", universal_jar),
            make_export_source("mystery-online-client.jar", no_env_jar),
            make_export_source("server-req.jar", server_req_jar),
            make_export_source("broken-meta.jar", double_unsupported),
            make_export_source("client-vs-required.jar", client_vs_req),
        ];

        let mut modrinth_sides = HashMap::new();
        modrinth_sides.insert(
            0,
            (
                Some("required".to_string()),
                Some("unsupported".to_string()),
            ),
        );
        modrinth_sides.insert(
            1,
            (
                Some("optional".to_string()),
                Some("unsupported".to_string()),
            ),
        );
        modrinth_sides.insert(
            2,
            (
                Some("unsupported".to_string()),
                Some("required".to_string()),
            ),
        );
        modrinth_sides.insert(
            3,
            (
                Some("unsupported".to_string()),
                Some("unsupported".to_string()),
            ),
        );
        modrinth_sides.insert(
            4,
            (Some("required".to_string()), Some("required".to_string())),
        );

        let mut mrpack_remote = HashMap::new();
        mrpack_remote.insert(
            0,
            build_mrpack_export_file(
                "universal-conflict.jar",
                &sample_match("required", "unsupported", 128),
                128,
            ),
        );
        mrpack_remote.insert(
            2,
            build_mrpack_export_file(
                "server-req.jar",
                &sample_match("unsupported", "required", 128),
                128,
            ),
        );
        mrpack_remote.insert(
            3,
            build_mrpack_export_file(
                "broken-meta.jar",
                &sample_match("unsupported", "unsupported", 128),
                128,
            ),
        );
        mrpack_remote.insert(
            4,
            build_mrpack_export_file(
                "client-vs-required.jar",
                &sample_match("required", "required", 128),
                128,
            ),
        );

        let filtered = filter_mods_for_server_subset(
            mods,
            mrpack_remote,
            HashMap::new(),
            &modrinth_sides,
            "fabric",
        );
        assert_eq!(
            filtered.excluded_client_only_mods,
            vec!["mystery-online-client.jar"]
        );
        assert_eq!(
            filtered.unknown_side_mods,
            vec![
                "universal-conflict.jar",
                "broken-meta.jar",
                "client-vs-required.jar"
            ]
        );
        let kept_names: Vec<&str> = filtered
            .kept_mods
            .iter()
            .map(|m| m.file_name.as_str())
            .collect();
        assert_eq!(
            kept_names,
            vec![
                "universal-conflict.jar",
                "server-req.jar",
                "broken-meta.jar",
                "client-vs-required.jar",
            ]
        );
        // Contradictory remote mappings (env.server == "unsupported") must be dropped so they embed.
        assert!(!filtered.mrpack_remote.contains_key(&0));
        assert_eq!(
            filtered.mrpack_remote.get(&1).map(|f| f.path.as_str()),
            Some("mods/server-req.jar")
        );
        assert!(!filtered.mrpack_remote.contains_key(&2));
        assert_eq!(
            filtered.mrpack_remote.get(&3).map(|f| f.path.as_str()),
            Some("mods/client-vs-required.jar")
        );

        // Verify the generated .mrpack archive actually embeds the retained contradictory JARs
        // instead of referencing them with env.server = "unsupported".
        let out_file = tmp.path().join("conflict-fallback.mrpack");
        let req = ExportModpackRequest {
            source_kind: "version".to_string(),
            preset_id: None,
            root_path: None,
            version_id: None,
            format: "mrpack".to_string(),
            package_mode: "online_prefer".to_string(),
            output_path: out_file.to_string_lossy().to_string(),
            name: "Conflict Fallback".to_string(),
            pack_version: "1.0.0".to_string(),
            author: "Tester".to_string(),
            description: String::new(),
            mc_version: "1.21.1".to_string(),
            loader: "fabric".to_string(),
            loader_version: Some("0.16.5".to_string()),
            include_disabled: true,
            include_overrides: vec![],
            server_subset_only: true,
        };
        let (_bytes, bundled_count, remote_count, _overrides) = write_export_archive(
            &out_file,
            ModpackFormat::Mrpack,
            &req,
            None,
            &filtered.kept_mods,
            &[],
            &filtered.mrpack_remote,
            &filtered.cf_remote,
            &|_| {},
        )
        .unwrap();
        assert_eq!(bundled_count, 2);
        assert_eq!(remote_count, 2);

        let f = File::open(&out_file).unwrap();
        let mut archive = ZipArchive::new(f).unwrap();
        let entry_names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert!(entry_names.contains(&"overrides/mods/universal-conflict.jar".to_string()));
        assert!(entry_names.contains(&"overrides/mods/broken-meta.jar".to_string()));
        assert!(!entry_names.contains(&"overrides/mods/server-req.jar".to_string()));
        assert!(!entry_names.contains(&"overrides/mods/client-vs-required.jar".to_string()));

        assert_eq!(filtered.dropped_contradictory_remote_count, 2);
        let index_text = read_zip_text_bounded(&mut archive, "modrinth.index.json").unwrap();
        let index_val: serde_json::Value = serde_json::from_str(&index_text).unwrap();
        let index_files = index_val["files"].as_array().unwrap();
        let index_paths: Vec<&str> = index_files
            .iter()
            .filter_map(|e| e["path"].as_str())
            .collect();
        assert_eq!(
            index_paths,
            vec!["mods/server-req.jar", "mods/client-vs-required.jar"]
        );
        assert!(index_files
            .iter()
            .all(|e| { e["env"]["server"].as_str() != Some("unsupported") }));
    }

    #[test]
    fn test_server_subset_preserves_unknown_modrinth_and_forge_edge_cases() {
        use crate::core::modpack::remote::merge_modrinth_env_side_opt;

        // Missing/unknown Modrinth fields must stay None (never silently coerced to "optional").
        assert_eq!(merge_modrinth_env_side_opt(None, None), None);
        assert_eq!(merge_modrinth_env_side_opt(None, Some("unknown")), None);
        assert_eq!(
            merge_modrinth_env_side_opt(Some("required"), Some("unknown")).as_deref(),
            Some("required")
        );
        assert_eq!(
            merge_modrinth_env_side_opt(Some("required"), Some("unsupported")).as_deref(),
            Some("required")
        );
        assert_eq!(
            merge_modrinth_env_side_opt(Some("unsupported"), Some("required")).as_deref(),
            Some("unsupported")
        );
        assert_eq!(
            classify_mod_side_for_server(ModSideVerdict::Unknown, Some((None, None))),
            ModSideVerdict::Unknown
        );
        assert_eq!(
            classify_mod_side_for_server(
                ModSideVerdict::Unknown,
                Some((Some("required"), Some("optional"))),
            ),
            ModSideVerdict::ServerCompatible
        );
        assert_eq!(
            classify_mod_side_for_server(
                ModSideVerdict::ServerCompatible,
                Some((Some("required"), Some("unsupported"))),
            ),
            ModSideVerdict::Unknown
        );
        assert_eq!(
            classify_mod_side_for_server(
                ModSideVerdict::ClientOnly,
                Some((Some("required"), Some("required"))),
            ),
            ModSideVerdict::Unknown
        );
        assert_eq!(
            classify_mod_side_for_server(
                ModSideVerdict::ClientOnly,
                Some((Some("unsupported"), Some("optional"))),
            ),
            ModSideVerdict::Unknown
        );
        assert_eq!(
            classify_mod_side_for_server(
                ModSideVerdict::ClientOnly,
                Some((Some("unsupported"), None)),
            ),
            ModSideVerdict::Unknown
        );

        let tmp = tempfile::TempDir::new().unwrap();

        // Forge 1.21.x root-level `clientSideOnly = true` -> ClientOnly.
        let forge_client_side_only = tmp.path().join("forge-client-side-only.jar");
        write_test_jar(
            &forge_client_side_only,
            "META-INF/mods.toml",
            r#"
clientSideOnly = true
[[mods]]
modId="fclient_121"
"#,
        );
        assert_eq!(
            detect_local_jar_side(&forge_client_side_only, "forge"),
            ModSideVerdict::ClientOnly
        );

        // NeoForge root-level `clientSideOnly = true` -> ClientOnly.
        let neoforge_client_side_only = tmp.path().join("neoforge-client-side-only.jar");
        write_test_jar(
            &neoforge_client_side_only,
            "META-INF/neoforge.mods.toml",
            r#"
clientSideOnly = true
[[mods]]
modId="nf_client"
"#,
        );
        assert_eq!(
            detect_local_jar_side(&neoforge_client_side_only, "neoforge"),
            ModSideVerdict::ClientOnly
        );

        // Forge root-level `clientSideOnly = false` without explicit server guarantee -> Unknown.
        let forge_client_side_false = tmp.path().join("forge-client-side-false.jar");
        write_test_jar(
            &forge_client_side_false,
            "META-INF/mods.toml",
            r#"
clientSideOnly = false
[[mods]]
modId="f_not_client_only"
"#,
        );
        assert_eq!(
            detect_local_jar_side(&forge_client_side_false, "forge"),
            ModSideVerdict::Unknown
        );

        // Dependency side / displayTest alone must NOT infer ServerCompatible or ClientOnly.
        let forge_implicit_both = tmp.path().join("forge-implicit-both.jar");
        write_test_jar(
            &forge_implicit_both,
            "META-INF/neoforge.mods.toml",
            r#"
[[mods]]
modId="uni_mod"
displayTest="IGNORE_ALL_VERSION"
[[dependencies.uni_mod]]
modId="minecraft"
type="required"
versionRange="[1.21,)"
[[dependencies.uni_mod]]
modId="jei"
type="optional"
side="CLIENT"
"#,
        );
        assert_eq!(
            detect_local_jar_side(&forge_implicit_both, "neoforge"),
            ModSideVerdict::Unknown
        );

        let forge_client_dep_only = tmp.path().join("forge-client-dep-only.jar");
        write_test_jar(
            &forge_client_dep_only,
            "META-INF/mods.toml",
            r#"
[[mods]]
modId="MyClientMod"
displayTest="IGNORE_ALL_VERSION"
[[dependencies.myclientmod]]
modId="forge"
mandatory=true
side="CLIENT"
[[dependencies.myclientmod]]
modId="cloth_config"
mandatory=false
side="BOTH"
"#,
        );
        assert_eq!(
            detect_local_jar_side(&forge_client_dep_only, "forge"),
            ModSideVerdict::Unknown
        );

        // Multi-loader JAR: Fabric says "client", Forge mods.toml has no clientSideOnly.
        // Target loader MUST select the matching descriptor instead of excluding Forge/NeoForge JARs.
        let multi_loader_client = tmp.path().join("multi-loader-client.jar");
        {
            let f = File::create(&multi_loader_client).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            z.start_file("fabric.mod.json", opts).unwrap();
            z.write_all(br#"{"schemaVersion":1,"id":"ml_client","environment":"client"}"#)
                .unwrap();
            z.start_file("META-INF/mods.toml", opts).unwrap();
            z.write_all(
                br#"
[[mods]]
modId="ml_client"
displayTest="NONE"
"#,
            )
            .unwrap();
            z.finish().unwrap();
        }
        assert_eq!(
            detect_local_jar_side(&multi_loader_client, "forge"),
            ModSideVerdict::Unknown
        );
        assert_eq!(
            detect_local_jar_side(&multi_loader_client, "neoforge"),
            ModSideVerdict::Unknown
        );
        assert_eq!(
            detect_local_jar_side(&multi_loader_client, "fabric"),
            ModSideVerdict::ClientOnly
        );
        assert_eq!(
            detect_local_jar_side(&multi_loader_client, ""),
            ModSideVerdict::ClientOnly
        );

        // Multi-loader JAR with explicit conflict across loaders (Fabric client, Forge clientSideOnly omitted vs
        // Quilt server "*" -> unspecified target loader stays Unknown).
        let multi_loader_conflict = tmp.path().join("multi-loader-conflict.jar");
        {
            let f = File::create(&multi_loader_conflict).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            z.start_file("fabric.mod.json", opts).unwrap();
            z.write_all(br#"{"schemaVersion":1,"id":"ml_conflict","environment":"client"}"#)
                .unwrap();
            z.start_file("quilt.mod.json", opts).unwrap();
            z.write_all(
                br#"{"schema_version":1,"quilt_loader":{"id":"ml_conflict"},"minecraft":{"environment":"*"}}"#,
            )
            .unwrap();
            z.finish().unwrap();
        }
        assert_eq!(
            detect_local_jar_side(&multi_loader_conflict, "fabric"),
            ModSideVerdict::ClientOnly
        );
        assert_eq!(
            detect_local_jar_side(&multi_loader_conflict, "quilt"),
            ModSideVerdict::ServerCompatible
        );
        assert_eq!(
            detect_local_jar_side(&multi_loader_conflict, ""),
            ModSideVerdict::Unknown
        );

        // Modrinth match with missing project side metadata must retain unknown-side mod and flag it.
        let unknown_jar = tmp.path().join("unknown-from-modrinth.jar");
        write_test_jar(
            &unknown_jar,
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"unknown_mr"}"#,
        );
        let mut mr_sides = HashMap::new();
        mr_sides.insert(0, (None, None));
        let filtered = filter_mods_for_server_subset(
            vec![make_export_source("unknown-from-modrinth.jar", unknown_jar)],
            HashMap::new(),
            HashMap::new(),
            &mr_sides,
            "fabric",
        );
        assert!(filtered.excluded_client_only_mods.is_empty());
        assert_eq!(
            filtered.unknown_side_mods,
            vec!["unknown-from-modrinth.jar"]
        );
    }

    #[test]
    fn test_export_modpack_server_subset_end_to_end_warnings_and_serde_defaults() {
        let tmp = tempfile::TempDir::new().unwrap();
        let storage = Arc::new(CasStorage::new(tmp.path().join("data")).unwrap());
        let db = Arc::new(Database::open(&storage.db_path()).unwrap());
        let cas_lock = Arc::new(RwLock::new(()));

        // Backward compatibility: omitting serverSubsetOnly defaults to false
        let legacy_req: ExportModpackRequest = serde_json::from_value(serde_json::json!({
            "sourceKind": "preset",
            "presetId": "p1",
            "rootPath": null,
            "versionId": null,
            "format": "mrpack",
            "packageMode": "bundled",
            "outputPath": "out.mrpack",
            "name": "Test",
            "packVersion": "1.0.0",
            "author": "",
            "description": "",
            "mcVersion": "1.21.1",
            "loader": "fabric",
            "loaderVersion": null,
            "includeDisabled": true
        }))
        .unwrap();
        assert!(!legacy_req.server_subset_only);

        let mc_root = tmp.path().join(".minecraft");
        let ver_dir = mc_root.join("versions").join("ServerTest");
        fs::create_dir_all(ver_dir.join("mods")).unwrap();
        fs::write(
            ver_dir.join("ServerTest.json"),
            r#"{"id":"ServerTest","type":"release","patches":[{"id":"game","version":"1.21.1"},{"id":"fabric","version":"0.16.5"}]}"#,
        )
        .unwrap();
        fs::write(ver_dir.join("ServerTest.jar"), b"fake").unwrap();

        write_test_jar(
            &ver_dir.join("mods").join("client-only.jar"),
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"client_only","name":"Client Only","version":"1.0","environment":"client"}"#,
        );
        write_test_jar(
            &ver_dir.join("mods").join("universal.jar"),
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"universal","name":"Universal","version":"1.0","environment":"*"}"#,
        );
        write_test_jar(
            &ver_dir.join("mods").join("unknown-side.jar"),
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"unknown_side","name":"Unknown Side","version":"1.0"}"#,
        );

        let out_file = tmp.path().join("server-pack.mrpack");
        let res = tauri::async_runtime::handle()
            .block_on(export_modpack(
                db,
                storage,
                cas_lock,
                ExportModpackRequest {
                    source_kind: "version".to_string(),
                    preset_id: None,
                    root_path: Some(mc_root.to_string_lossy().to_string()),
                    version_id: Some("ServerTest".to_string()),
                    format: "mrpack".to_string(),
                    package_mode: "bundled".to_string(),
                    output_path: out_file.to_string_lossy().to_string(),
                    name: "Server Pack".to_string(),
                    pack_version: "1.0.0".to_string(),
                    author: "Tester".to_string(),
                    description: "Server subset".to_string(),
                    mc_version: "1.21.1".to_string(),
                    loader: "fabric".to_string(),
                    loader_version: Some("0.16.5".to_string()),
                    include_disabled: true,
                    include_overrides: vec![],
                    server_subset_only: true,
                },
                |_| {},
            ))
            .unwrap();

        assert_eq!(res.bundled_mod_count, 2);
        assert_eq!(res.excluded_client_only_mods, vec!["client-only.jar"]);
        assert_eq!(res.unknown_side_mods, vec!["unknown-side.jar"]);
        assert!(res.warnings.iter().any(|w| w.contains("1 个纯客户端模组")));
        assert!(res
            .warnings
            .iter()
            .any(|w| w.contains("1 个模组无法确定适用端")));

        let reparsed = crate::core::modpack::detect::detect_and_parse_modpack(&out_file).unwrap();
        let bundled_files: Vec<String> = reparsed
            .bundled_mods
            .into_iter()
            .map(|m| m.file_name)
            .collect();
        assert_eq!(bundled_files, vec!["universal.jar", "unknown-side.jar"]);
    }

    #[test]
    fn test_export_modpack_version_mode_falls_back_to_detected_loader() {
        let tmp = tempfile::TempDir::new().unwrap();
        let storage = Arc::new(CasStorage::new(tmp.path().join("data")).unwrap());
        let db = Arc::new(Database::open(&storage.db_path()).unwrap());
        let cas_lock = Arc::new(RwLock::new(()));

        let mc_root = tmp.path().join(".minecraft");
        let ver_dir = mc_root.join("versions").join("ForgeMultiLoader");
        fs::create_dir_all(ver_dir.join("mods")).unwrap();
        fs::write(
            ver_dir.join("ForgeMultiLoader.json"),
            r#"{"id":"ForgeMultiLoader","type":"release","patches":[{"id":"game","version":"1.20.1"},{"id":"forge","version":"47.3.0"}]}"#,
        )
        .unwrap();
        fs::write(ver_dir.join("ForgeMultiLoader.jar"), b"fake").unwrap();

        // Multi-loader JAR: Fabric says "client", Forge mods.toml omits clientSideOnly.
        // Even if caller passes loader = "", version-mode export must fall back to
        // the detected "forge" loader and keep the JAR in unknown_side_mods.
        let ml_jar = ver_dir.join("mods").join("multi-loader.jar");
        {
            let f = File::create(&ml_jar).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            z.start_file("fabric.mod.json", opts).unwrap();
            z.write_all(br#"{"schemaVersion":1,"id":"ml","environment":"client"}"#)
                .unwrap();
            z.start_file("META-INF/mods.toml", opts).unwrap();
            z.write_all(
                br#"
[[mods]]
modId="ml"
"#,
            )
            .unwrap();
            z.finish().unwrap();
        }

        let out_file = tmp.path().join("forge-server.mrpack");
        let res = tauri::async_runtime::handle()
            .block_on(export_modpack(
                db,
                storage,
                cas_lock,
                ExportModpackRequest {
                    source_kind: "version".to_string(),
                    preset_id: None,
                    root_path: Some(mc_root.to_string_lossy().to_string()),
                    version_id: Some("ForgeMultiLoader".to_string()),
                    format: "mrpack".to_string(),
                    package_mode: "bundled".to_string(),
                    output_path: out_file.to_string_lossy().to_string(),
                    name: "Forge Server".to_string(),
                    pack_version: "1.0.0".to_string(),
                    author: "Tester".to_string(),
                    description: String::new(),
                    mc_version: "1.20.1".to_string(),
                    loader: String::new(),
                    loader_version: None,
                    include_disabled: true,
                    include_overrides: vec![],
                    server_subset_only: true,
                },
                |_| {},
            ))
            .unwrap();

        assert!(res.excluded_client_only_mods.is_empty());
        assert_eq!(res.unknown_side_mods, vec!["multi-loader.jar"]);
        assert_eq!(res.bundled_mod_count, 1);
    }
}
