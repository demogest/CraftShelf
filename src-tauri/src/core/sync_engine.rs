use crate::core::fs_safety;
use crate::core::mod_parser::{parse_mod_from_file, ParsedMod};
use crate::core::storage::{paths_equal, CasStorage};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    BatchImportResult, CreatePresetInput, PresetModItem, ProgressEvent, ScanDirResult,
    SyncFileItem, SyncPreview, SyncResult,
};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

fn strip_suffix_ignore_ascii_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() >= suffix.len() {
        let split_at = s.len() - suffix.len();
        if s.is_char_boundary(split_at) && s[split_at..].eq_ignore_ascii_case(suffix) {
            return Some(&s[..split_at]);
        }
    }
    None
}

fn ends_with_ignore_ascii_case(s: &str, suffix: &str) -> bool {
    strip_suffix_ignore_ascii_case(s, suffix).is_some()
}

fn is_managed_jar_file(name: &str) -> bool {
    ends_with_ignore_ascii_case(name, ".jar") || ends_with_ignore_ascii_case(name, ".jar.disabled")
}

struct PreparedJar {
    file_name: String,
    enabled: bool,
    newly_stored: bool,
    parsed: ParsedMod,
}

pub fn import_jar_paths<F>(
    db: &Database,
    storage: &CasStorage,
    paths: &[PathBuf],
    target_preset_id: Option<&str>,
    on_progress: F,
) -> AppResult<BatchImportResult>
where
    F: Fn(ProgressEvent) + Sync,
{
    let total = paths.len();
    let counter = AtomicUsize::new(0);

    let results: Vec<Result<PreparedJar, String>> = paths
        .par_iter()
        .map(|path| {
            let file_name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "unknown.jar".to_string());
            if !is_managed_jar_file(&file_name) {
                return Err(format!("{file_name} (非 .jar 模组文件)"));
            }
            let enabled = !ends_with_ignore_ascii_case(&file_name, ".disabled");
            let clean_name = strip_suffix_ignore_ascii_case(&file_name, ".disabled")
                .unwrap_or(&file_name)
                .to_string();

            let (hash, size, newly_stored) = storage
                .store_blob_from_file(path)
                .map_err(|e| format!("{file_name}: {e}"))?;
            let mut parsed = parse_mod_from_file(path, hash.clone(), size);
            parsed.info.default_file_name = clean_name.clone();
            if let Some(icon) = &parsed.icon_bytes {
                let _ = storage.store_icon(&hash, icon);
            }

            let done = counter.fetch_add(1, Ordering::Relaxed) + 1;
            on_progress(ProgressEvent {
                task: "import-jars".to_string(),
                current: done,
                total,
                label: parsed.info.name.clone(),
            });

            Ok(PreparedJar {
                file_name: clean_name,
                enabled,
                newly_stored,
                parsed,
            })
        })
        .collect();

    let mut prepared = Vec::new();
    let mut failed_files = Vec::new();

    for res in results {
        match res {
            Ok(item) => prepared.push(item),
            Err(err_msg) => failed_files.push(err_msg),
        }
    }

    let batch_refs: Vec<(&crate::models::ModInfo, &str, bool, bool)> = prepared
        .iter()
        .map(|item| {
            (
                &item.parsed.info,
                item.file_name.as_str(),
                item.enabled,
                item.newly_stored,
            )
        })
        .collect();

    let (imported_new, reused_existing, added_to_preset) =
        db.import_prepared_mods_batch(&batch_refs, target_preset_id)?;

    Ok(BatchImportResult {
        imported_new,
        reused_existing,
        added_to_preset,
        failed_files,
    })
}

fn infer_loader_from_hint(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    if lower.contains("neoforge") {
        Some("neoforge".to_string())
    } else if lower.contains("quilt") {
        Some("quilt".to_string())
    } else if lower.contains("fabric") {
        Some("fabric".to_string())
    } else if lower.contains("forge") {
        Some("forge".to_string())
    } else {
        None
    }
}

fn infer_mc_version_from_hint(text: &str) -> Option<String> {
    for token in text.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let parts: Vec<&str> = token.split('.').collect();
        if (parts.len() == 2 || parts.len() == 3)
            && parts[0] == "1"
            && parts.iter().all(|p| !p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(token.to_string());
        }
    }
    None
}

pub fn scan_game_dir<F>(
    db: &Database,
    storage: &CasStorage,
    game_mods_dir: &Path,
    create_preset_name: Option<String>,
    on_progress: F,
) -> AppResult<ScanDirResult>
where
    F: Fn(ProgressEvent) + Sync,
{
    if !game_mods_dir.exists() {
        return Err(AppError::NotFound(format!(
            "目录不存在: {}",
            game_mods_dir.display()
        )));
    }

    let mut jar_paths = Vec::new();
    for entry in fs::read_dir(game_mods_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_managed_jar_file(&name) {
                jar_paths.push(path);
            }
        }
    }

    let created_preset_id = if let Some(preset_name) = create_preset_name {
        let created = db.create_preset(&CreatePresetInput {
            name: preset_name,
            description: format!("从游戏目录扫描导入: {}", game_mods_dir.display()),
            mc_version: String::new(),
            loader: "mixed".to_string(),
            accent_color: "#10B981".to_string(),
        })?;
        Some(created.id)
    } else {
        None
    };

    let batch = import_jar_paths(
        db,
        storage,
        &jar_paths,
        created_preset_id.as_deref(),
        on_progress,
    )?;

    // Auto-refine created preset loader & most-frequent mc_version
    if let Some(pid) = &created_preset_id {
        if let Ok(mods) = db.get_preset_mods(pid) {
            let mut loader_counts: HashMap<String, usize> = HashMap::new();
            let mut mc_ver_counts: HashMap<String, usize> = HashMap::new();
            for m in &mods {
                let l = m.mod_info.loader.as_str().to_string();
                if l != "unknown" {
                    *loader_counts.entry(l).or_default() += 1;
                }
                if let Some(v) = &m.mod_info.mc_version {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        *mc_ver_counts.entry(trimmed.to_string()).or_default() += 1;
                    }
                }
            }
            let path_hint = game_mods_dir
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if let Ok(summary) = db.get_preset_summary(pid) {
                let combined_hint = format!("{} {}", path_hint, summary.name);
                let inferred_loader = loader_counts
                    .into_iter()
                    .max_by_key(|(_, c)| *c)
                    .map(|(l, _)| l)
                    .or_else(|| infer_loader_from_hint(&combined_hint))
                    .unwrap_or_else(|| "mixed".to_string());
                let inferred_mc_ver = mc_ver_counts
                    .into_iter()
                    .max_by_key(|(_, c)| *c)
                    .map(|(v, _)| v)
                    .or_else(|| infer_mc_version_from_hint(&combined_hint))
                    .unwrap_or_default();
                let _ = db.update_preset(&crate::models::UpdatePresetInput {
                    id: summary.id,
                    name: summary.name,
                    description: summary.description,
                    mc_version: inferred_mc_ver,
                    loader: inferred_loader,
                    accent_color: summary.accent_color,
                });
            }
        }

        // Only update active_preset_id if scan had zero failures AND scanned dir matches configured game_mods_dir
        if batch.failed_files.is_empty() {
            if let Ok(Some(configured_dir)) = db.get_setting("game_mods_dir") {
                if paths_equal(game_mods_dir, Path::new(&configured_dir)) {
                    db.set_setting("active_preset_id", Some(pid))?;
                }
            }
        }
    }

    Ok(ScanDirResult {
        preset_id: created_preset_id,
        imported_new: batch.imported_new,
        reused_existing: batch.reused_existing,
        total_found: jar_paths.len(),
        failed_files: batch.failed_files,
    })
}

fn split_mod_stem_and_ext(name: &str) -> (&str, &str) {
    if let Some(stem) = strip_suffix_ignore_ascii_case(name, ".jar.disabled") {
        let ext = &name[stem.len()..];
        (stem, ext)
    } else if let Some(stem) = strip_suffix_ignore_ascii_case(name, ".jar") {
        let ext = &name[stem.len()..];
        (stem, ext)
    } else {
        (name, "")
    }
}

fn build_desired_files(
    mods: &[PresetModItem],
    disabled_mode: &str,
) -> AppResult<HashMap<String, SyncFileItem>> {
    let mut desired: HashMap<String, SyncFileItem> = HashMap::new();
    let mut used_lower: HashSet<String> = HashSet::new();

    for item in mods {
        if !item.enabled && disabled_mode != "rename_disabled" {
            continue;
        }
        let safe_raw = fs_safety::sanitize_single_filename(&item.file_name)?;
        let base_clean = strip_suffix_ignore_ascii_case(&safe_raw, ".disabled").unwrap_or(&safe_raw);

        let initial_name = if item.enabled {
            if ends_with_ignore_ascii_case(base_clean, ".jar") {
                base_clean.to_string()
            } else {
                format!("{base_clean}.jar")
            }
        } else if ends_with_ignore_ascii_case(base_clean, ".jar") {
            format!("{base_clean}.disabled")
        } else {
            format!("{base_clean}.jar.disabled")
        };

        let mut target_name = initial_name.clone();
        // Disambiguate if two or more mod hashes collide on filename (case-insensitive)
        if used_lower.contains(&target_name.to_lowercase()) {
            let short = item.mod_hash.get(..6).unwrap_or(&item.mod_hash);
            let (stem, ext) = split_mod_stem_and_ext(&initial_name);
            let mut candidate = format!("{stem}-{short}{ext}");
            let mut suffix_idx = 2usize;
            while used_lower.contains(&candidate.to_lowercase()) {
                candidate = format!("{stem}-{short}-{suffix_idx}{ext}");
                suffix_idx += 1;
            }
            target_name = candidate;
        }

        // Verify final disambiguated name is also a valid single filename
        let target_name = fs_safety::sanitize_single_filename(&target_name)?;
        let lower_key = target_name.to_lowercase();
        used_lower.insert(lower_key.clone());
        desired.insert(
            lower_key,
            SyncFileItem {
                file_name: target_name,
                mod_name: item.mod_info.name.clone(),
                mod_hash: item.mod_hash.clone(),
                enabled: item.enabled,
            },
        );
    }
    Ok(desired)
}

struct ExistingModFile {
    file_name: String,
    path: PathBuf,
    hash: String,
}

fn scan_existing_mods(game_mods_dir: &Path) -> AppResult<Vec<ExistingModFile>> {
    if !game_mods_dir.exists() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(game_mods_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            if is_managed_jar_file(&name) {
                paths.push((name, path));
            }
        }
    }

    let hashed: Vec<AppResult<ExistingModFile>> = paths
        .into_par_iter()
        .map(|(file_name, path)| {
            let (hash, _) = CasStorage::hash_file(&path)?;
            Ok(ExistingModFile {
                file_name,
                path,
                hash,
            })
        })
        .collect();

    let mut out = Vec::with_capacity(hashed.len());
    for item in hashed {
        out.push(item?);
    }
    Ok(out)
}

pub fn preview_switch(
    db: &Database,
    preset_id: &str,
    game_mods_dir: &Path,
    disabled_mode: &str,
) -> AppResult<SyncPreview> {
    let summary = db.get_preset_summary(preset_id)?;
    let mods = db.get_preset_mods(preset_id)?;
    let desired = build_desired_files(&mods, disabled_mode)?;
    let existing = scan_existing_mods(game_mods_dir)?;

    let mut existing_map: HashMap<String, &ExistingModFile> = HashMap::new();
    let mut to_keep = Vec::new();
    let mut to_remove = Vec::new();
    let mut untracked_files = Vec::new();

    for ef in &existing {
        let lower = ef.file_name.to_lowercase();
        existing_map.insert(lower.clone(), ef);

        if let Some(want) = desired.get(&lower) {
            if want.mod_hash == ef.hash {
                to_keep.push(ef.file_name.clone());
                continue;
            }
        }
        if !db.mod_exists(&ef.hash)? {
            untracked_files.push(ef.file_name.clone());
        }
        to_remove.push(ef.file_name.clone());
    }

    let mut to_add = Vec::new();
    for (lower, want) in &desired {
        match existing_map.get(lower) {
            Some(ef) if ef.hash == want.mod_hash => {}
            _ => to_add.push(want.clone()),
        }
    }

    to_add.sort_by(|a, b| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()));
    to_remove.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    to_keep.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    untracked_files.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));

    let is_in_sync = to_add.is_empty() && to_remove.is_empty();

    Ok(SyncPreview {
        preset_id: summary.id,
        preset_name: summary.name,
        game_mods_dir: game_mods_dir.to_string_lossy().to_string(),
        to_add,
        to_remove,
        to_keep,
        untracked_files,
        is_in_sync,
    })
}

pub fn apply_preset(
    db: &Database,
    storage: &CasStorage,
    preset_id: &str,
    game_mods_dir: &Path,
    disabled_mode: &str,
) -> AppResult<SyncResult> {
    let start = Instant::now();

    // Step 0: Validate preset existence, desired filenames, and every required blob BEFORE touching disk
    let _summary = db.get_preset_summary(preset_id)?;
    let mods = db.get_preset_mods(preset_id)?;
    let desired = build_desired_files(&mods, disabled_mode)?;

    let mut missing_blobs = Vec::new();
    for want in desired.values() {
        let blob = storage.blob_path(&want.mod_hash)?;
        if !blob.is_file() {
            missing_blobs.push(format!("{} ({})", want.file_name, want.mod_hash));
        }
    }
    if !missing_blobs.is_empty() {
        return Err(AppError::NotFound(format!(
            "中央仓库缺失以下模组文件，已中止切换以保护当前 mods 目录: {}",
            missing_blobs.join(", ")
        )));
    }

    fs::create_dir_all(game_mods_dir)?;

    // Pre-validate every target join path inside game_mods_dir
    let mut dest_paths: HashMap<String, PathBuf> = HashMap::with_capacity(desired.len());
    for (lower, want) in &desired {
        let dest = fs_safety::safe_join(game_mods_dir, &want.file_name)?;
        dest_paths.insert(lower.clone(), dest);
    }

    let existing = scan_existing_mods(game_mods_dir)?;

    let mut existing_map: HashMap<String, &ExistingModFile> = HashMap::new();
    let mut untracked_paths = Vec::new();
    let mut remove_paths = Vec::new();
    let mut kept = 0usize;

    for ef in &existing {
        let lower = ef.file_name.to_lowercase();
        existing_map.insert(lower.clone(), ef);

        if let Some(want) = desired.get(&lower) {
            if want.mod_hash == ef.hash {
                kept += 1;
                continue;
            }
        }
        let blob_present = storage
            .blob_path(&ef.hash)
            .map(|p| p.is_file())
            .unwrap_or(false);
        if !db.mod_exists(&ef.hash)? || !blob_present {
            untracked_paths.push(ef.path.clone());
        }
        remove_paths.push(ef.path.clone());
    }

    // Step 1: Protect any untracked or blob-missing jars by importing them into central vault first
    let protected_untracked = if !untracked_paths.is_empty() {
        let res = import_jar_paths(db, storage, &untracked_paths, None, |_| {})?;
        if !res.failed_files.is_empty() {
            return Err(AppError::Other(format!(
                "备份未追踪模组失败，已中止切换以避免文件丢失: {}",
                res.failed_files.join("; ")
            )));
        }
        res.imported_new + res.reused_existing
    } else {
        0
    };

    // Step 2: Remove old / obsolete managed files
    let mut removed = 0usize;
    for p in remove_paths {
        if fs::symlink_metadata(&p).is_ok() {
            fs::remove_file(&p)?;
            removed += 1;
        }
    }

    // Step 3: Materialize desired mods (hardlink or atomic copy)
    let mut added = 0usize;
    for (lower, want) in &desired {
        match existing_map.get(lower) {
            Some(ef) if ef.hash == want.mod_hash => continue,
            _ => {
                let dest = dest_paths
                    .get(lower)
                    .ok_or_else(|| AppError::Other("目标路径映射缺失".into()))?;
                storage.materialize_blob(&want.mod_hash, dest)?;
                added += 1;
            }
        }
    }

    db.set_setting("active_preset_id", Some(preset_id))?;

    Ok(SyncResult {
        preset_id: preset_id.to_string(),
        added,
        removed,
        kept,
        protected_untracked,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
