use crate::core::cas_governance;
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
            on_progress(ProgressEvent::new(
                "import-jars",
                done,
                total,
                parsed.info.name.clone(),
            ));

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
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit()))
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
        let created = db.create_preset_with_target(
            &CreatePresetInput {
                name: preset_name,
                description: format!("从游戏目录扫描导入: {}", game_mods_dir.display()),
                mc_version: String::new(),
                loader: "mixed".to_string(),
                accent_color: "#10B981".to_string(),
            },
            Some(&game_mods_dir.to_string_lossy()),
        )?;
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

        if batch.failed_files.is_empty() {
            db.set_active_preset_for_dir(game_mods_dir, pid)?;
            if let Some(configured_dir) = db.get_setting("game_mods_dir")? {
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
        let base_clean =
            strip_suffix_ignore_ascii_case(&safe_raw, ".disabled").unwrap_or(&safe_raw);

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
    let copy = cas_governance::get_preset_sync_mode(db, preset_id)? == "copy";
    let mods = db.get_preset_mods(preset_id)?;
    let desired = build_desired_files(&mods, disabled_mode)?;
    let existing = scan_existing_mods(game_mods_dir)?;

    let mut kept_names = HashSet::new();
    let mut to_keep = Vec::new();
    let mut to_remove = Vec::new();
    let mut untracked_files = Vec::new();

    for ef in &existing {
        let lower = ef.file_name.to_lowercase();
        if let Some(want) = desired.get(&lower) {
            if want.mod_hash == ef.hash && (!copy || cas_governance::is_isolated(&ef.path)) {
                kept_names.insert(lower);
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
        if !kept_names.contains(lower) {
            to_add.push(want.clone());
        }
    }

    to_add.sort_by_key(|a| a.file_name.to_lowercase());
    to_remove.sort_by_key(|a| a.to_lowercase());
    to_keep.sort_by_key(|a| a.to_lowercase());
    untracked_files.sort_by_key(|a| a.to_lowercase());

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

#[derive(serde::Serialize, serde::Deserialize)]
struct SwitchJournal {
    backup: String,
    old: Vec<String>,
    additions: Vec<(String, String)>,
    deploying: bool,
}

fn journal_key(dir: &Path) -> AppResult<String> {
    Ok(format!("pending_switch:{}", dir.canonicalize()?.display()))
}

// Replaying recovery is safe even when a previous attempt stopped halfway through.
fn recover_switch(db: &Database, dir: &Path, key: &str) -> AppResult<()> {
    let Some(raw) = db.get_setting(key)? else {
        return Ok(());
    };
    let journal: SwitchJournal = serde_json::from_str(&raw)?;
    fs_safety::sanitize_single_filename(&journal.backup)?;
    let backup = fs_safety::safe_join(dir, &journal.backup)?;
    let mut errors = Vec::new();
    if journal.deploying {
        for (name, hash) in &journal.additions {
            let result = (|| -> AppResult<()> {
                let dest = fs_safety::safe_join(dir, name)?;
                if !dest.try_exists()? {
                    return Ok(());
                }
                // Once restored, an old file must never be removed by another replay.
                if let Some(old) = journal.old.iter().find(|n| n.eq_ignore_ascii_case(name)) {
                    if !backup.join(old).try_exists()? {
                        return Ok(());
                    }
                }
                if dest.is_file() && CasStorage::hash_file(&dest)?.0 == *hash {
                    fs::remove_file(dest)?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                errors.push(format!("{name}: {e}"));
            }
        }
    }
    for name in &journal.old {
        let result = (|| -> AppResult<()> {
            fs_safety::sanitize_single_filename(name)?;
            let src = backup.join(name);
            let dest = dir.join(name);
            if src.try_exists()? {
                if dest.try_exists()? {
                    return Err(AppError::Other("恢复目标已被占用".into()));
                }
                fs::rename(src, dest)?;
            } else if !dest.try_exists()? {
                return Err(AppError::Other("备份与原文件均缺失".into()));
            }
            Ok(())
        })();
        if let Err(e) = result {
            errors.push(format!("{name}: {e}"));
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Other(format!(
            "恢复未完成，保留备份 {}: {}",
            backup.display(),
            errors.join(", ")
        )));
    }
    if backup.try_exists()? {
        fs::remove_dir(&backup)?;
    }
    db.set_setting(key, None)
}

pub fn apply_preset(
    db: &Database,
    storage: &CasStorage,
    preset_id: &str,
    game_mods_dir: &Path,
    disabled_mode: &str,
) -> AppResult<SyncResult> {
    let _guard = storage.begin_write()?;
    apply_preset_locked(db, storage, preset_id, game_mods_dir, disabled_mode)
}

pub(crate) fn apply_preset_locked(
    db: &Database,
    storage: &CasStorage,
    preset_id: &str,
    game_mods_dir: &Path,
    disabled_mode: &str,
) -> AppResult<SyncResult> {
    let start = Instant::now();

    if game_mods_dir.is_dir() {
        recover_switch(db, game_mods_dir, &journal_key(game_mods_dir)?)?;
    }

    // Step 0: Validate preset existence, desired filenames, and every required blob BEFORE touching disk
    let _summary = db.get_preset_summary(preset_id)?;
    let copy = cas_governance::get_preset_sync_mode(db, preset_id)? == "copy";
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

    let mut kept_names = HashSet::new();
    let mut untracked_paths = Vec::new();
    let mut remove_paths = Vec::new();

    for ef in &existing {
        let lower = ef.file_name.to_lowercase();
        if let Some(want) = desired.get(&lower) {
            if want.mod_hash == ef.hash && (!copy || cas_governance::is_isolated(&ef.path)) {
                kept_names.insert(lower);
                continue;
            }
        }
        let blob_present = storage.blob_path(&ef.hash)?.is_file();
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

    let additions = desired
        .iter()
        .filter(|(lower, _)| !kept_names.contains(*lower))
        .map(|(_, want)| (want.file_name.clone(), want.mod_hash.clone()))
        .collect::<Vec<_>>();
    let added = additions.len();
    let removed = remove_paths.len();
    let key = journal_key(game_mods_dir)?;
    let mut journal = SwitchJournal {
        backup: format!(".craftshelf-backup-{}", uuid::Uuid::new_v4()),
        old: remove_paths
            .iter()
            .map(|p| {
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| AppError::InvalidInput("无效的旧文件名".into()))?;
                fs_safety::sanitize_single_filename(name)
            })
            .collect::<AppResult<_>>()?,
        additions,
        deploying: false,
    };
    let backup = game_mods_dir.join(&journal.backup);
    fs::create_dir(&backup)?;
    if let Err(e) = db.set_setting(&key, Some(&serde_json::to_string(&journal)?)) {
        let _ = fs::remove_dir(&backup);
        return Err(e);
    }
    let result = (|| -> AppResult<()> {
        for name in &journal.old {
            fs::rename(game_mods_dir.join(name), backup.join(name))?;
        }
        journal.deploying = true;
        db.set_setting(&key, Some(&serde_json::to_string(&journal)?))?;
        for (name, hash) in &journal.additions {
            let dest = &dest_paths[&name.to_lowercase()];
            if dest.try_exists()? {
                return Err(AppError::Other(format!("目标已被占用: {name}")));
            }
            if copy {
                cas_governance::deploy_copy(storage, hash, dest)?;
            } else {
                storage.materialize_blob(hash, dest)?;
            }
        }
        db.commit_preset_switch(game_mods_dir, preset_id, &key)
    })();
    if let Err(error) = result {
        if let Err(recovery) = recover_switch(db, game_mods_dir, &key) {
            return Err(AppError::Other(format!("切换失败: {error}；{recovery}")));
        }
        return Err(error);
    }
    if let Err(e) = fs::remove_dir_all(&backup) {
        eprintln!("清理切换备份 {} 失败: {e}", backup.display());
    }

    Ok(SyncResult {
        preset_id: preset_id.to_string(),
        added,
        removed,
        kept: kept_names.len(),
        protected_untracked,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod reliability_tests {
    use super::*;

    #[test]
    fn switching_one_version_preserves_other_active_presets() -> AppResult<()> {
        let tmp = tempfile::tempdir()?;
        let cas = CasStorage::new(tmp.path())?;
        let db = Database::open(&cas.db_path())?;
        let dir_a = tmp.path().join("PackA/mods");
        let dir_b = tmp.path().join("PackB/mods");
        db.set_setting("game_mods_dir", Some(&dir_b.to_string_lossy()))?;
        let create = |name: &str, dir: &Path| {
            db.create_preset_with_target(
                &CreatePresetInput {
                    name: name.into(),
                    description: String::new(),
                    mc_version: String::new(),
                    loader: "fabric".into(),
                    accent_color: String::new(),
                },
                Some(&dir.to_string_lossy()),
            )
        };
        let a = create("A", &dir_a)?;
        let a2 = db.clone_preset(&a.id, "A2")?;
        let b = create("B", &dir_b)?;
        let src = tmp.path().join("version-b.jar");
        fs::write(&src, b"version B")?;
        import_jar_paths(&db, &cas, &[src], Some(&b.id), |_| {})?;

        apply_preset(&db, &cas, &a.id, &dir_a, "omit")?;
        assert_eq!(db.get_setting("active_preset_id")?, None);
        apply_preset(&db, &cas, &b.id, &dir_b, "omit")?;
        assert!(db.is_preset_active_in_dir(&a.id, &dir_a)?);
        assert!(db.is_preset_active_in_dir(&b.id, &dir_b)?);
        assert!(!db.get_preset_summary(&a2.id)?.is_active_in_dir);

        apply_preset(&db, &cas, &a2.id, &dir_a, "omit")?;
        assert!(!db.get_preset_summary(&a.id)?.is_active_in_dir);
        assert!(db.get_preset_summary(&a2.id)?.is_active_in_dir);
        assert!(db.get_preset_summary(&b.id)?.is_active_in_dir);
        assert_eq!(db.get_setting("active_preset_id")?, Some(b.id));
        assert_eq!(fs::read(dir_b.join("version-b.jar"))?, b"version B");
        assert!(db.get_setting(&journal_key(&dir_a)?)?.is_none());
        Ok(())
    }

    #[test]
    fn scans_bind_and_activate_only_the_scanned_directory() -> AppResult<()> {
        let tmp = tempfile::tempdir()?;
        let cas = CasStorage::new(tmp.path())?;
        let db = Database::open(&cas.db_path())?;
        let dir = tmp.path().join("mods");
        fs::create_dir(&dir)?;
        let scan = || scan_game_dir(&db, &cas, &dir, Some("Scanned".into()), |_| {});
        let first = scan()?.preset_id.unwrap();
        assert_eq!(db.resolve_preset_mods_dir(&first)?.as_ref(), Some(&dir));
        assert!(db.get_preset_summary(&first)?.is_active_in_dir);
        assert_eq!(db.get_setting("active_preset_id")?, None);
        db.set_setting("game_mods_dir", Some(&dir.to_string_lossy()))?;
        let next = scan()?.preset_id.unwrap();
        assert!(db.is_preset_active_in_dir(&next, &dir)?);
        assert_eq!(db.get_setting("active_preset_id")?, Some(next));
        Ok(())
    }

    #[test]
    fn failed_deployment_restores_old_files_and_active_preset() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("mods");
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let preset = db
            .create_preset(&CreatePresetInput {
                name: "next".into(),
                description: String::new(),
                mc_version: String::new(),
                loader: "fabric".into(),
                accent_color: String::new(),
            })
            .unwrap();
        let src = tmp.path().join("new.jar");
        fs::write(&src, b"new").unwrap();
        import_jar_paths(&db, &cas, &[src], Some(&preset.id), |_| {}).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("old.jar"), b"old").unwrap();
        db.set_setting("active_preset_id", Some("prev")).unwrap();
        fs::create_dir(dir.join("new.jar")).unwrap();
        assert!(apply_preset(&db, &cas, &preset.id, &dir, "omit").is_err());
        assert_eq!(fs::read(dir.join("old.jar")).unwrap(), b"old");
        fs::remove_dir(dir.join("new.jar")).unwrap();
        db.with_conn(|c| {
            c.execute_batch("CREATE TRIGGER fail_active BEFORE INSERT ON settings WHEN NEW.key='active_preset_id' BEGIN SELECT RAISE(ABORT,'failure'); END;")?;
            Ok(())
        }).unwrap();
        assert!(apply_preset(&db, &cas, &preset.id, &dir, "omit").is_err());
        assert_eq!(fs::read(dir.join("old.jar")).unwrap(), b"old");
        assert!(!dir.join("new.jar").exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(db.get_active_preset_for_dir(&dir).unwrap(), None);
        assert_eq!(
            db.get_setting("active_preset_id").unwrap().as_deref(),
            Some("prev")
        );
    }

    #[test]
    fn interrupted_switch_recovers_before_next_preflight() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("mods");
        fs::create_dir(&dir).unwrap();
        let storage = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&storage.db_path()).unwrap();
        let backup = dir.join(".craftshelf-backup-test");
        fs::create_dir(&backup).unwrap();
        fs::write(backup.join("same.jar"), b"old").unwrap();
        fs::write(dir.join("same.jar"), b"new").unwrap();
        let key = journal_key(&dir).unwrap();
        let journal = SwitchJournal {
            backup: ".craftshelf-backup-test".into(),
            old: vec!["same.jar".into()],
            additions: vec![("same.jar".into(), CasStorage::hash_bytes(b"new"))],
            deploying: true,
        };
        db.set_setting(&key, Some(&serde_json::to_string(&journal).unwrap()))
            .unwrap();
        assert!(apply_preset(&db, &storage, "missing", &dir, "omit").is_err());
        assert_eq!(fs::read(dir.join("same.jar")).unwrap(), b"old");
        assert!(!backup.exists());
        assert!(db.get_setting(&key).unwrap().is_none());
    }
}
