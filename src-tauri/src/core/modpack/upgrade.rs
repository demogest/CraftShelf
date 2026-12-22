//! Upgrade plans are calculated from the package baseline, live state and an isolated target.
//! The same plan is checked again under the storage write locks before committing.
use super::{
    archive::{is_disabled_jar_name, is_mod_jar_name},
    detect::{detect_and_parse_modpack, strip_pack_extensions},
    installer, normalize_loader_kind,
    remote::{
        build_modpack_download_client, download_remote_file_verified, DownloadJob,
        DownloadVerifySpec,
    },
    sanitize_version_name, ParsedModpack,
};
use crate::{
    core::{
        app_config::get_curseforge_api_key, fs_safety::safe_join, marketplace,
        mod_parser::parse_mod_from_file, snapshots, storage::CasStorage,
    },
    db::{
        queries::{write_pack, InstalledModpack},
        Database,
    },
    error::{AppError, AppResult},
    models::{
        CreatePresetInput, DownloadMarketModpackRequest, MarketVersionFile, ModpackSyncCandidate,
    },
};
use chrono::Utc;
use futures_util::{stream, StreamExt, TryStreamExt};
use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackMod {
    file_name: String,
    sha256: String,
    mod_id: String,
    version: String,
    #[serde(default = "enabled_default")]
    enabled: bool,
}
fn enabled_default() -> bool {
    true
}

impl PackMod {
    fn disk_name(&self) -> String {
        if self.enabled && is_disabled_jar_name(&self.file_name) {
            return self.file_name[..self.file_name.len() - ".disabled".len()].to_owned();
        }
        installer::disk_name(&self.file_name, self.enabled)
    }

    fn same_mod(&self, other: &Self) -> bool {
        self.file_name.eq_ignore_ascii_case(&other.file_name)
            || (!matches!(self.mod_id.as_str(), "" | "unknown") && self.mod_id == other.mod_id)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Override {
    rel_path: String,
    sha256: String,
}

fn origin(storage: &CasStorage, path: &Path) -> Option<DownloadMarketModpackRequest> {
    let parent = path.parent()?;
    if parent.parent()? != storage.data_dir().join("tmp_modpacks") {
        return None;
    }
    let meta: DownloadMarketModpackRequest =
        serde_json::from_slice(&fs::read(parent.join(".origin.json")).ok()?).ok()?;
    (parent.join(&meta.file_name) == path
        && matches!(meta.source.as_str(), "modrinth" | "curseforge"))
    .then_some(meta)
}

fn baseline(
    db: &Database,
    files: &installer::BundledExtractOutcome,
    dir: Option<&Path>,
) -> AppResult<(Vec<PackMod>, Vec<Override>)> {
    let mut mods = db.with_conn(|c| {
        let mut stmt = c.prepare("SELECT mod_id,version FROM mods WHERE hash=?1")?;
        let mut mods = Vec::new();
        for (sha256, file_name, enabled) in &files.preset_mods {
            mods.push(stmt.query_row([sha256], |r| {
                Ok(PackMod {
                    sha256: sha256.clone(),
                    file_name: file_name.clone(),
                    enabled: *enabled,
                    mod_id: r.get(0)?,
                    version: r.get(1)?,
                })
            })?);
        }
        Ok(mods)
    })?;
    mods.sort_by_key(|m| m.file_name.to_lowercase());
    let mut overrides = Vec::new();
    if let Some(dir) = dir {
        for rel_path in &files.overrides {
            let sha256 = CasStorage::hash_file(&safe_join(dir, rel_path)?)?.0;
            overrides.push(Override {
                rel_path: rel_path.clone(),
                sha256,
            });
        }
    }
    overrides.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok((mods, overrides))
}

pub(super) fn record_install(
    db: &Database,
    storage: &CasStorage,
    path: &Path,
    parsed: &ParsedModpack,
    files: &installer::BundledExtractOutcome,
    preset_id: Option<String>,
    dir: Option<&Path>,
) -> AppResult<()> {
    let (mods, overrides) = baseline(db, files, dir)?;
    let market = origin(storage, path);
    let now = Utc::now().to_rfc3339();
    let version_dir = dir.map(|d| d.to_string_lossy().into_owned());
    let previous = version_dir
        .as_deref()
        .map(|d| db.get_installed_modpack_by_version_dir(d))
        .transpose()?
        .flatten();
    db.upsert_installed_modpack(&InstalledModpack {
        id: previous
            .map(|p| p.id)
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        preset_id,
        version_dir,
        pack_name: parsed.name.clone(),
        pack_version: parsed.pack_version.clone(),
        format: parsed.format.as_str().into(),
        source: Some(
            market
                .as_ref()
                .map(|m| m.source.clone())
                .unwrap_or_else(|| "local".into()),
        ),
        project_id: market.as_ref().map(|m| m.project_id.clone()),
        source_version_id: market.map(|m| m.version_id),
        mc_version: parsed.mc_version.clone(),
        loader: parsed.loader.clone(),
        loader_version: parsed.loader_version.clone(),
        mod_baseline_json: serde_json::to_string(&mods)?,
        override_baseline_json: serde_json::to_string(&overrides)?,
        installed_at: now.clone(),
        updated_at: now,
    })
}

fn normalize_match_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_lowercase())
    }
}

fn normalize_safe_name_key(raw: &str) -> Option<String> {
    const EMPTY_SENTINEL: &str = "__craftshelf_empty_pack_name__";
    let cleaned = sanitize_version_name(raw, EMPTY_SENTINEL);
    if cleaned == EMPTY_SENTINEL {
        None
    } else {
        normalize_match_key(&cleaned)
    }
}

/// Strip common OS/browser duplicate download suffixes from a filename stem
/// (e.g. `MyPack (1)`, `MyPack(2)`, `MyPack - Copy`, `MyPack - Copy (2)`, `MyPack - 副本`)
/// so re-downloading a same-name archive still matches the installed modpack.
fn strip_duplicate_copy_suffix(stem: &str) -> Option<String> {
    let mut cur = stem.trim();
    let mut stripped = false;

    loop {
        // Trailing `(1)`, ` (2)`, etc. (pure ASCII digits inside parentheses)
        if let Some(without_close) = cur.strip_suffix(')') {
            if let Some(open_idx) = without_close.rfind('(') {
                let digits = &without_close[open_idx + 1..];
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    let prefix = without_close[..open_idx].trim_end();
                    if !prefix.is_empty() {
                        cur = prefix;
                        stripped = true;
                        continue;
                    }
                }
            }
        }
        // Trailing ` - 副本` (Windows Chinese copy)
        if let Some(prefix) = cur.strip_suffix(" - 副本") {
            let prefix = prefix.trim_end();
            if !prefix.is_empty() {
                cur = prefix;
                stripped = true;
                continue;
            }
        }
        // Trailing ` - Copy` (Windows English copy, case-insensitive)
        if cur.len() > " - copy".len() {
            let split_at = cur.len() - " - copy".len();
            if cur.is_char_boundary(split_at)
                && cur[split_at..].eq_ignore_ascii_case(" - copy")
            {
                let prefix = cur[..split_at].trim_end();
                if !prefix.is_empty() {
                    cur = prefix;
                    stripped = true;
                    continue;
                }
            }
        }
        break;
    }

    if stripped {
        normalize_match_key(cur)
    } else {
        None
    }
}

fn check_upgrade_compatibility(
    base: &InstalledModpack,
    parsed: &ParsedModpack,
) -> Result<(), String> {
    let base_loader = base.loader.as_deref().and_then(normalize_loader_kind);
    let incoming_loader = parsed.loader.as_deref().and_then(normalize_loader_kind);
    let mut reasons = Vec::new();
    if let (Some(old_mc), Some(new_mc)) = (
        base.mc_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        parsed
            .mc_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    ) {
        if !old_mc.eq_ignore_ascii_case(new_mc) {
            reasons.push(format!("MC {old_mc} → {new_mc}"));
        }
    }
    match (base_loader.as_deref(), incoming_loader.as_deref()) {
        (Some(old_loader), Some(new_loader)) if !old_loader.eq_ignore_ascii_case(new_loader) => {
            reasons.push(format!("加载器 {old_loader} → {new_loader}"));
        }
        // A deployed vanilla game version has no mod loader installed, so syncing a
        // loader-requiring modpack into it would leave the mods non-functional.
        (None, Some(new_loader)) if base.version_dir.is_some() => {
            reasons.push(format!("加载器 原版 → {new_loader}"));
        }
        _ => {}
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(reasons.join("，"))
    }
}

/// Find already-installed modpacks matching an incoming modpack archive (by verified
/// marketplace project ID, pack name, deployed version folder name, linked preset name,
/// or archive filename stem) so the import flow can offer seamless in-place sync/upgrade.
pub(crate) fn find_matching_installed_modpacks(
    db: &Database,
    storage: &CasStorage,
    pack_path: &Path,
    parsed: &ParsedModpack,
) -> AppResult<Vec<ModpackSyncCandidate>> {
    let incoming_origin = origin(storage, pack_path);
    let raw_name_key = normalize_match_key(&parsed.name);
    let safe_name_key = normalize_safe_name_key(&parsed.name);
    let file_stem = pack_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(strip_pack_extensions);
    let file_stem_key = file_stem.as_deref().and_then(normalize_match_key);
    let copy_stripped_stem_key = file_stem
        .as_deref()
        .and_then(strip_duplicate_copy_suffix);
    let copy_stripped_safe_stem_key = copy_stripped_stem_key
        .as_deref()
        .and_then(normalize_safe_name_key);

    let installed = db.list_installed_modpacks()?;
    let mut ranked: Vec<(u8, ModpackSyncCandidate)> = Vec::new();

    for pack in installed {
        let version_name = pack.version_dir.as_deref().and_then(|d| {
            Path::new(d)
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        });
        // Skip records whose deployed version directory was deleted outside CraftShelf.
        if let Some(ref dir) = pack.version_dir {
            if !Path::new(dir).is_dir() {
                continue;
            }
        }
        let preset_name = pack
            .preset_id
            .as_deref()
            .and_then(|pid| db.get_preset_summary(pid).ok())
            .map(|p| p.name);
        if pack.version_dir.is_none() && preset_name.is_none() {
            continue;
        }

        // Never match two different verified marketplace projects that happen to share a name.
        if let (Some(ref m), Some(base_source), Some(base_project)) = (
            &incoming_origin,
            pack.source.as_deref().filter(|s| !s.is_empty()),
            pack.project_id.as_deref().filter(|p| !p.is_empty()),
        ) {
            if base_source != m.source.as_str() || base_project != m.project_id.as_str() {
                continue;
            }
        }

        let installed_pack_key = normalize_match_key(&pack.pack_name);
        let installed_safe_pack_key = normalize_safe_name_key(&pack.pack_name);
        let version_dir_key = version_name.as_deref().and_then(normalize_match_key);
        let preset_name_key = preset_name.as_deref().and_then(normalize_match_key);

        let same_project = incoming_origin.as_ref().is_some_and(|m| {
            pack.source.as_deref() == Some(m.source.as_str())
                && pack
                    .project_id
                    .as_deref()
                    .filter(|p| !p.is_empty())
                    == Some(m.project_id.as_str())
        });
        let matches_any = |target: &Option<String>, candidates: &[&Option<String>]| -> bool {
            let Some(t) = target.as_deref() else {
                return false;
            };
            candidates.iter().any(|c| c.as_deref() == Some(t))
        };

        let matched = if same_project {
            Some((0u8, "project_id"))
        } else if matches_any(&installed_pack_key, &[&raw_name_key, &safe_name_key])
            || matches_any(&installed_safe_pack_key, &[&raw_name_key, &safe_name_key])
        {
            Some((1u8, "pack_name"))
        } else if matches_any(&version_dir_key, &[&safe_name_key, &raw_name_key]) {
            Some((2u8, "version_dir"))
        } else if matches_any(&preset_name_key, &[&raw_name_key, &safe_name_key]) {
            Some((3u8, "preset_name"))
        } else if matches_any(
            &file_stem_key,
            &[
                &installed_pack_key,
                &installed_safe_pack_key,
                &version_dir_key,
                &preset_name_key,
            ],
        ) {
            Some((4u8, "file_name"))
        } else if matches_any(
            &copy_stripped_stem_key,
            &[
                &installed_pack_key,
                &installed_safe_pack_key,
                &version_dir_key,
                &preset_name_key,
            ],
        ) || matches_any(
            &copy_stripped_safe_stem_key,
            &[
                &installed_pack_key,
                &installed_safe_pack_key,
                &version_dir_key,
                &preset_name_key,
            ],
        ) {
            Some((5u8, "file_name"))
        } else {
            None
        };

        let Some((rank, match_reason)) = matched else {
            continue;
        };

        let compat = check_upgrade_compatibility(&pack, parsed);
        let (compatible, incompatibility_reason) = match compat {
            Ok(()) => (true, None),
            Err(reason) => (false, Some(reason)),
        };
        let normalized_loader = pack
            .loader
            .as_deref()
            .and_then(normalize_loader_kind)
            .or_else(|| pack.loader.clone())
            .unwrap_or_default();

        ranked.push((
            rank,
            ModpackSyncCandidate {
                installed_id: pack.id,
                preset_id: pack.preset_id,
                preset_name,
                version_dir: pack.version_dir,
                version_name,
                pack_name: pack.pack_name,
                pack_version: pack.pack_version,
                mc_version: pack.mc_version.unwrap_or_default(),
                loader: normalized_loader,
                source: pack.source.unwrap_or_else(|| "local".to_string()),
                match_reason: match_reason.to_string(),
                compatible,
                incompatibility_reason,
                updated_at: pack.updated_at,
            },
        ));
    }

    ranked.sort_by(|(rank_a, a), (rank_b, b)| {
        b.compatible
            .cmp(&a.compatible)
            .then_with(|| rank_a.cmp(rank_b))
            .then_with(|| b.version_dir.is_some().cmp(&a.version_dir.is_some()))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.installed_id.cmp(&b.installed_id))
    });

    Ok(ranked.into_iter().map(|(_, c)| c).collect())
}

pub async fn check_modpack_upstream_update(
    scheduler: &crate::core::download_scheduler::DownloadScheduler,
    db: &Database,
    installed_id: &str,
) -> AppResult<Option<MarketVersionFile>> {
    let pack = db.get_installed_modpack(installed_id)?;
    let (Some(source @ ("modrinth" | "curseforge")), Some(project)) = (
        pack.source.as_deref(),
        pack.project_id.as_deref().filter(|p| !p.is_empty()),
    ) else {
        return Ok(None);
    };
    let key = if source == "curseforge" {
        get_curseforge_api_key(db)?
    } else {
        None
    };
    let loader = pack
        .loader
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty());
    let versions = marketplace::get_project_versions(
        scheduler,
        db,
        source,
        project,
        pack.mc_version.as_deref(),
        loader,
        None,
        key.as_deref(),
    )
    .await?;
    let latest = versions
        .into_iter()
        .filter(|v| {
            let file = v.file_name.to_ascii_lowercase();
            (file.ends_with(".mrpack") || file.ends_with(".zip"))
                && pack.mc_version.as_ref().is_none_or(|mc| {
                    mc.is_empty() || v.game_versions.is_empty() || v.game_versions.contains(mc)
                })
                && loader.is_none_or(|l| {
                    v.loaders.is_empty() || v.loaders.iter().any(|x| x.eq_ignore_ascii_case(l))
                })
        })
        .max_by(|a, b| a.date_published.cmp(&b.date_published));
    Ok(latest.filter(|v| {
        pack.source_version_id
            .as_ref()
            .map_or(v.version_number != pack.pack_version, |id| {
                id != &v.version_id
            })
    }))
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Target {
    archive_hash: String,
    storage: CasStorage,
    _temp: TempDir,
    directory: PathBuf,
    mods: Vec<PackMod>,
    overrides: Vec<Override>,
    pack: InstalledModpack,
}

// Keep only the most recent verified extraction. No locks are held across network I/O.
static PREVIEW: Mutex<Option<(String, Target)>> = Mutex::new(None);

async fn stage(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    base: &InstalledModpack,
    path: &Path,
) -> AppResult<Target> {
    job.task.wait_if_paused().await?;
    job.task
        .set_progress(0, 100, "正在解析升级包", Some("prepare".into()), None, None);
    let archive_hash = CasStorage::hash_file(path)?.0;
    let parsed = detect_and_parse_modpack(path)?;
    if let Err(reason) = check_upgrade_compatibility(base, &parsed) {
        return Err(AppError::InvalidInput(format!(
            "游戏版本或加载器不兼容：{reason}"
        )));
    }
    // The existing startup sweep removes abandoned previews after an interrupted session.
    let _pending = storage.reserve_install()?;
    let cache = safe_join(storage.data_dir(), "tmp_modpacks")?;
    fs::create_dir_all(&cache)?;
    let root = cache.join(format!("upgrade-{}", Uuid::new_v4()));
    fs::create_dir(&root)?;
    let temp = TempDir(root);
    fs::File::create_new(temp.0.join(".partial"))?;
    let scratch = CasStorage::new(temp.0.join("cas"))?;
    let scratch_db = Database::open(Path::new(":memory:"))?;
    let directory = temp.0.join("files");
    fs::create_dir(&directory)?;
    let dir = base.version_dir.as_ref().map(|_| directory.as_path());
    let version = base
        .version_dir
        .as_deref()
        .and_then(|d| Path::new(d).file_name()?.to_str());
    let cancel = job.task.cancel_flag();
    let mut files = installer::extract_bundled_and_overrides(
        &scratch_db,
        &scratch,
        path,
        &parsed,
        dir,
        None,
        version,
        &cancel,
        |i, n, label, detail| {
            job.task
                .set_progress(i, n, label, Some("bundled".into()), detail, None)
        },
    )?;
    job.task.wait_if_paused().await?;
    if !parsed.remote_files.is_empty() {
        let (mut pending, manuals, _) = installer::prepare_pending_remote_downloads(
            job,
            db,
            &parsed.remote_files,
            &files,
            &Arc::new(|evt| job.task.emit_progress_event(evt)),
        )
        .await?;
        if let Some(item) = manuals.first() {
            return Err(AppError::Other(format!(
                "无法获取完整目标包：{} · {}",
                item.name, item.reason
            )));
        }
        pending.retain(|p| dir.is_some() || p.is_mod_jar);
        let index = installer::build_cas_secondary_hash_index(db, storage)?;
        let client = build_modpack_download_client(&job.scheduler)?;
        let total = pending.len();
        let done = std::sync::atomic::AtomicUsize::new(0);
        let downloads = stream::iter(pending)
            .map(|item| {
                let client = &client;
                let done = &done;
                let cached = index.match_remote(&item).cloned();
                let dest = temp.0.join(Uuid::new_v4().to_string());
                async move {
                    job.task.wait_if_paused().await?;
                    if item.is_mod_jar {
                        if let Some(hash) = cached {
                            storage.materialize_blob(&hash, &dest)?;
                            return Ok::<_, AppError>((item, dest, hash));
                        }
                    }
                    let spec = DownloadVerifySpec {
                        sha512: item.sha512.clone(),
                        sha1: item.sha1.clone(),
                        md5: item.md5.clone(),
                        expected_size: item.expected_size,
                        require_zip_magic: item.is_mod_jar,
                    };
                    let hashes = download_remote_file_verified(
                        job,
                        client,
                        &item.urls,
                        &dest,
                        &item.file_name,
                        &spec,
                    )
                    .await?;
                    job.task.set_progress(
                        done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
                        total,
                        item.file_name.clone(),
                        Some("remote".into()),
                        None,
                        None,
                    );
                    Ok((item, dest, hashes.sha256))
                }
            })
            .buffer_unordered(crate::core::download_scheduler::MAX_CONCURRENCY)
            .try_collect::<Vec<_>>()
            .await?;
        for (item, src, hash) in downloads {
            job.task.wait_if_paused().await?;
            let dest = safe_join(&directory, &item.target_rel_path)?;
            if item.is_mod_jar {
                let (_, size, _) = scratch.store_blob_from_reader(
                    &mut fs::File::open(src)?,
                    u64::MAX,
                    Some(&hash),
                )?;
                installer::ingest_mod_metadata_if_new(
                    &scratch_db,
                    &scratch,
                    &hash,
                    size,
                    &item.file_name,
                )?;
                files.preset_mods.push((hash, item.file_name, item.enabled));
            } else {
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::rename(src, dest)?;
                files.overrides.push(item.target_rel_path);
            }
        }
    }
    let (mods, overrides) = baseline(&scratch_db, &files, dir)?;
    let mut pack = base.clone();
    pack.pack_name = parsed.name;
    pack.pack_version = parsed.pack_version;
    pack.format = parsed.format.as_str().into();
    pack.mod_baseline_json = serde_json::to_string(&mods)?;
    pack.override_baseline_json = serde_json::to_string(&overrides)?;
    if let Some(m) = origin(storage, path) {
        if base.project_id.as_deref().is_some_and(|p| !p.is_empty())
            && (base.project_id.as_ref() != Some(&m.project_id)
                || base.source.as_ref() != Some(&m.source))
        {
            return Err(AppError::InvalidInput("目标整合包来自其他项目".into()));
        }
        pack.source = Some(m.source);
        pack.project_id = Some(m.project_id);
        pack.source_version_id = Some(m.version_id);
    } else {
        pack.source_version_id = None;
    }
    Ok(Target {
        archive_hash,
        storage: scratch,
        _temp: temp,
        directory,
        mods,
        overrides,
        pack,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModUpdate {
    old: PackMod,
    new: PackMod,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModpackUpgradePreview {
    preview_id: String,
    pack_name: String,
    pack_version: String,
    added_mods: Vec<PackMod>,
    removed_pack_mods: Vec<PackMod>,
    updated_mods: Vec<ModUpdate>,
    preserved_user_mods: Vec<PackMod>,
    skipped_mods: Vec<String>,
    updated_overrides: Vec<String>,
    deleted_overrides: BTreeSet<String>,
    config_conflicts: Vec<String>,
    preserved_user_configs: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeRequest {
    pub(crate) installed_id: String,
    new_pack_path: String,
    preview_id: String,
    #[serde(default)]
    overwrite_configs: BTreeSet<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackUpgradeResult {
    snapshot_id: String,
    added_mods: usize,
    updated_mods: usize,
    removed_mods: usize,
    preserved_user_mods: usize,
    updated_overrides: usize,
    preserved_user_configs: usize,
    failed_files: Vec<String>,
}

struct Plan {
    preview: ModpackUpgradePreview,
    current: Vec<PackMod>,
    desired: Vec<PackMod>,
    disk: BTreeMap<String, String>,
    configs: BTreeMap<String, Option<String>>,
}

fn file_hash(path: &Path) -> AppResult<Option<String>> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(Some(CasStorage::hash_file(path)?.0)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        _ => Err(AppError::InvalidInput(format!(
            "目标不是普通文件：{}",
            path.display()
        ))),
    }
}

fn read_current(
    db: &Database,
    base: &InstalledModpack,
) -> AppResult<(Vec<PackMod>, BTreeMap<String, String>)> {
    let mut current = Vec::new();
    if let Some(pid) = &base.preset_id {
        for item in db.get_preset_mods(pid)? {
            current.push(PackMod {
                sha256: item.mod_hash,
                file_name: item.file_name,
                enabled: item.enabled,
                mod_id: item.mod_info.mod_id,
                version: item.mod_info.version,
            });
        }
    }
    let mut disk = BTreeMap::new();
    if let Some(root) = base.version_dir.as_deref().map(Path::new) {
        if !root.is_dir() {
            return Err(AppError::NotFound("游戏版本目录不存在".into()));
        }
        let mods = safe_join(root, "mods")?;
        if mods.try_exists()? {
            for entry in fs::read_dir(mods)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if !is_mod_jar_name(&name) {
                    continue;
                }
                let path = safe_join(root, &format!("mods/{name}"))?;
                let Some(hash) = file_hash(&path)? else {
                    continue;
                };
                disk.insert(name.clone(), hash.clone());
                if !current.iter().any(|m| m.sha256 == hash) {
                    let info =
                        parse_mod_from_file(&path, hash.clone(), entry.metadata()?.len()).info;
                    current.push(PackMod {
                        enabled: !is_disabled_jar_name(&name),
                        file_name: name,
                        sha256: hash,
                        mod_id: info.mod_id,
                        version: info.version,
                    });
                }
            }
        }
    }
    current.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    Ok((current, disk))
}

fn compare(db: &Database, base: &InstalledModpack, target: &Target) -> AppResult<Plan> {
    let (current, disk) = read_current(db, base)?;
    let old: Vec<PackMod> = serde_json::from_str(&base.mod_baseline_json)?;
    let mut preview = ModpackUpgradePreview {
        pack_name: target.pack.pack_name.clone(),
        pack_version: target.pack.pack_version.clone(),
        ..Default::default()
    };
    preview.preserved_user_mods = current
        .iter()
        .filter(|m| !old.iter().any(|b| b.sha256 == m.sha256))
        .cloned()
        .collect();
    let mut desired = preview.preserved_user_mods.clone();
    let mut remaining = old.clone();
    // Match exact content first, even for packs containing several builds of the same mod.
    let mut pairs = Vec::new();
    for exact in [true, false] {
        for next in &target.mods {
            if exact != old.iter().any(|m| m.sha256 == next.sha256) {
                continue;
            }
            let prev = remaining
                .iter()
                .position(|m| {
                    if exact {
                        m.sha256 == next.sha256
                    } else {
                        m.same_mod(next)
                    }
                })
                .map(|i| remaining.remove(i));
            pairs.push((prev, next));
        }
    }
    for (prev, next) in pairs {
        let live = prev
            .as_ref()
            .and_then(|p| current.iter().find(|m| m.sha256 == p.sha256));
        if preview
            .preserved_user_mods
            .iter()
            .any(|u| u.same_mod(next) || u.sha256 == next.sha256)
            || (prev.is_some() && live.is_none())
        {
            preview.skipped_mods.push(next.file_name.clone());
            if let Some(m) = live {
                // A replaced on-disk build takes precedence over a stale preset entry.
                if disk.values().any(|h| h == &m.sha256) || base.version_dir.is_none() {
                    desired.push(m.clone());
                }
            }
            continue;
        }
        let mut m = next.clone();
        if let (Some(before), Some(actual)) = (&prev, live) {
            if before.enabled != actual.enabled {
                m.enabled = actual.enabled;
            }
            if before.sha256 != m.sha256
                || before.file_name != m.file_name
                || actual.enabled != m.enabled
            {
                preview.updated_mods.push(ModUpdate {
                    old: actual.clone(),
                    new: m.clone(),
                });
            }
        } else {
            preview.added_mods.push(m.clone());
        }
        desired.push(m);
    }
    preview.removed_pack_mods = remaining
        .into_iter()
        .filter(|m| current.iter().any(|c| c.sha256 == m.sha256))
        .collect();
    let mut names = BTreeSet::new();
    let mut hashes = BTreeSet::new();
    for m in &desired {
        if !names.insert(m.disk_name().to_lowercase()) || !hashes.insert(&m.sha256) {
            return Err(AppError::InvalidInput(format!(
                "模组文件重复：{}",
                m.file_name
            )));
        }
    }

    let mut configs = BTreeMap::new();
    if let Some(root) = base.version_dir.as_deref().map(Path::new) {
        let old: Vec<Override> = serde_json::from_str(&base.override_baseline_json)?;
        let paths: BTreeSet<_> = old
            .iter()
            .chain(&target.overrides)
            .map(|o| o.rel_path.clone())
            .collect();
        let mut seen = BTreeSet::new();
        for rel in paths {
            let key = rel.to_lowercase();
            if !seen.insert(key.clone())
                || key
                    .strip_prefix("mods/")
                    .is_some_and(|rest| !rest.contains('/') && is_mod_jar_name(rest))
                || root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| {
                        ["jar", "json"]
                            .iter()
                            .any(|ext| rel.eq_ignore_ascii_case(&format!("{name}.{ext}")))
                    })
            {
                return Err(AppError::InvalidInput(format!("覆写路径冲突：{rel}")));
            }
            let before = old.iter().find(|o| o.rel_path == rel).map(|o| &o.sha256);
            let now = file_hash(&safe_join(root, &rel)?)?;
            let next = target
                .overrides
                .iter()
                .find(|o| o.rel_path == rel)
                .map(|o| &o.sha256);
            if now.as_ref() != next {
                if next.is_none() {
                    preview.deleted_overrides.insert(rel.clone());
                }
                if now.as_ref() == before {
                    preview.updated_overrides.push(rel.clone());
                } else if before != next {
                    preview.config_conflicts.push(rel.clone());
                } else {
                    preview.preserved_user_configs.push(rel.clone());
                }
            }
            configs.insert(rel, now);
        }
    }
    preview.preview_id = CasStorage::hash_bytes(&serde_json::to_vec(&(
        &target.archive_hash,
        base,
        &target.pack,
        &current,
        &disk,
        &configs,
    ))?);
    Ok(Plan {
        preview,
        current,
        desired,
        disk,
        configs,
    })
}

pub(crate) fn preview_modpack_upgrade(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    installed_id: &str,
    new_pack_path: &Path,
) -> AppResult<ModpackUpgradePreview> {
    let base = db.get_installed_modpack(installed_id)?;
    let target = tauri::async_runtime::block_on(stage(job, db, storage, &base, new_pack_path))?;
    let plan = compare(db, &base, &target)?;
    tauri::async_runtime::block_on(job.commit())?;
    *PREVIEW
        .lock()
        .map_err(|_| AppError::Other("升级缓存锁异常".into()))? =
        Some((plan.preview.preview_id.clone(), target));
    Ok(plan.preview)
}

// Changes are published by rename, never by writing through a possible CAS hard link.
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Stage {
    Applying,
    Committing,
}

#[derive(Serialize, Deserialize)]
struct UndoFile {
    rel_path: String,
    backup_file: Option<String>,
    existed_before: bool,
    original_hash: Option<String>,
    target_hash: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    journal_id: String,
    version_dir: PathBuf,
    preset_id: String,
    snapshot_id: String,
    created_at: String,
    stage: Stage,
    installed_id: String,
    previous_revision: String,
    target_revision: String,
    files: Vec<UndoFile>,
    created_dirs: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveredModpackUpgrade {
    pub journal_id: String,
    pub version_dir: PathBuf,
    pub preset_id: String,
    pub snapshot_id: String,
    pub rolled_back: bool,
}

struct Pending {
    manifest: Manifest,
    path: PathBuf,
    backups: PathBuf,
}

fn sync_dir(dir: &Path) -> AppResult<()> {
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir; // Windows does not support FlushFileBuffers on a directory.
    Ok(())
}

fn remove_if_present(path: &Path) -> AppResult<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => Ok(other?),
    }
}

fn copy_verified(src: &Path, dest: &Path, expected: &str) -> AppResult<()> {
    let mut out = fs::File::create_new(dest)?;
    std::io::copy(&mut fs::File::open(src)?, &mut out)?;
    out.sync_all()?;
    drop(out);
    if file_hash(dest)?.as_deref() != Some(expected) {
        return Err(AppError::Other("暂存文件校验失败".into()));
    }
    Ok(())
}

impl Pending {
    fn new(data_dir: &Path, manifest: Manifest) -> AppResult<Self> {
        let id = &manifest.journal_id;
        if Uuid::try_parse(id).is_err() {
            return Err(AppError::InvalidInput("升级日志 ID 无效".into()));
        }
        let path = safe_join(data_dir, &format!("journals/modpack_upgrade_{id}.json"))?;
        let backups = safe_join(data_dir, &format!("journals/backups/{id}"))?;
        Ok(Self {
            manifest,
            path,
            backups,
        })
    }

    fn persist(&self) -> AppResult<()> {
        use std::io::Write;
        let tmp = self.path.with_extension("tmp");
        let mut file = fs::File::create_new(&tmp)?;
        file.write_all(&serde_json::to_vec(&self.manifest)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(tmp, &self.path)?;
        sync_dir(self.path.parent().unwrap())
    }

    fn temp_path(&self, path: &Path) -> PathBuf {
        path.with_file_name(format!(".upgrade-{}.tmp", self.manifest.journal_id))
    }

    fn cleanup(&self) -> AppResult<()> {
        remove_if_present(&self.path.with_extension("tmp"))?;
        remove_if_present(&self.path)?;
        sync_dir(self.path.parent().unwrap())?;
        if self.backups.try_exists()? {
            fs::remove_dir_all(&self.backups)?;
        }
        Ok(())
    }

    // Keep backups intact through the entire replay, including case-only renames.
    fn rollback(&self) -> AppResult<()> {
        let root = &self.manifest.version_dir;
        let dirs = self
            .manifest
            .created_dirs
            .iter()
            .rev()
            .map(|rel| safe_join(root, rel))
            .collect::<AppResult<Vec<_>>>()?;
        let mut work = Vec::new();
        for (i, entry) in self.manifest.files.iter().enumerate().rev() {
            let path = safe_join(root, &entry.rel_path)?;
            let backup = match (
                &entry.backup_file,
                &entry.original_hash,
                entry.existed_before,
            ) {
                (Some(file), Some(hash), true) if *file == format!("{i}.bak") => {
                    let src = safe_join(&self.backups, file)?;
                    if file_hash(&src)?.as_ref() != Some(hash) {
                        return Err(AppError::Other(format!("升级备份缺失或损坏：{file}")));
                    }
                    Some((src, hash))
                }
                (None, None, false) => None,
                _ => return Err(AppError::InvalidInput("升级备份记录无效".into())),
            };
            work.push((entry, path, backup));
        }
        for (entry, path, backup) in work {
            let tmp = self.temp_path(&path);
            remove_if_present(&tmp)?;
            let current = file_hash(&path)?;
            if current == entry.original_hash {
                continue;
            }
            if current.is_some() && current != entry.target_hash {
                // A previous replay may already have restored the original spelling.
                if !entry.existed_before
                    && self.manifest.files.iter().any(|other| {
                        other.rel_path.eq_ignore_ascii_case(&entry.rel_path)
                            && other.original_hash == current
                    })
                {
                    continue;
                }
                return Err(AppError::Other(format!(
                    "升级后文件已变动，保留备份：{}",
                    path.display()
                )));
            }
            if let Some((src, hash)) = backup {
                copy_verified(&src, &tmp, hash)?;
                fs::rename(tmp, &path)?;
            } else {
                remove_if_present(&path)?;
            }
            sync_dir(path.parent().unwrap())?;
        }
        for dir in dirs {
            if let Err(e) = fs::remove_dir(dir) {
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                ) {
                    return Err(e.into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Journal(Option<Pending>);

impl Journal {
    fn start(
        &mut self,
        storage: &CasStorage,
        pack: &InstalledModpack,
        snapshot: &str,
        previous_revision: &str,
    ) -> AppResult<()> {
        let Some(root) = &pack.version_dir else {
            return Ok(());
        };
        let root = Path::new(root);
        if !root.is_absolute() || !root.symlink_metadata()?.is_dir() {
            return Err(AppError::InvalidInput("升级实例目录无效".into()));
        }
        let pending = Pending::new(
            storage.data_dir(),
            Manifest {
                journal_id: Uuid::new_v4().to_string(),
                version_dir: PathBuf::from(root),
                preset_id: pack
                    .preset_id
                    .clone()
                    .ok_or_else(|| AppError::InvalidInput("缺少升级预设".into()))?,
                snapshot_id: snapshot.into(),
                created_at: Utc::now().to_rfc3339(),
                stage: Stage::Applying,
                installed_id: pack.id.clone(),
                previous_revision: previous_revision.into(),
                target_revision: pack.updated_at.clone(),
                files: Vec::new(),
                created_dirs: Vec::new(),
            },
        )?;
        let parent = pending.backups.parent().unwrap();
        fs::create_dir_all(parent)?;
        fs::create_dir(&pending.backups)?;
        sync_dir(storage.data_dir())?;
        sync_dir(parent)?;
        self.0.insert(pending).persist()
    }

    fn replace(
        &mut self,
        path: &Path,
        expected: Option<&str>,
        source: Option<&Path>,
        hash: Option<&str>,
    ) -> AppResult<()> {
        let pending = self
            .0
            .as_mut()
            .ok_or_else(|| AppError::Other("升级日志尚未初始化".into()))?;
        let root = &pending.manifest.version_dir;
        let rel_path = path
            .strip_prefix(root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| AppError::InvalidInput("升级路径无效".into()))?
            .replace('\\', "/");
        if safe_join(root, &rel_path)? != path || file_hash(path)?.as_deref() != expected {
            return Err(AppError::Other(format!("文件已变动：{}", path.display())));
        }
        let parent = path.parent().unwrap();
        let tmp = pending.temp_path(path);
        if tmp.try_exists()? {
            return Err(AppError::Other("升级暂存路径已被占用".into()));
        }
        let backup_file = if let Some(original) = expected {
            let name = format!("{}.bak", pending.manifest.files.len());
            copy_verified(path, &safe_join(&pending.backups, &name)?, original)?;
            sync_dir(&pending.backups)?;
            Some(name)
        } else {
            None
        };
        let mut dirs = Vec::new();
        for dir in parent.ancestors().take_while(|dir| *dir != root) {
            if dir.try_exists()? {
                break;
            }
            dirs.push(
                dir.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
        pending
            .manifest
            .created_dirs
            .extend(dirs.iter().rev().cloned());
        pending.manifest.files.push(UndoFile {
            rel_path,
            backup_file,
            existed_before: expected.is_some(),
            original_hash: expected.map(str::to_owned),
            target_hash: hash.map(str::to_owned),
        });
        pending.persist()?;
        fs::create_dir_all(parent)?;
        for rel in dirs {
            sync_dir(root.join(rel).parent().unwrap())?;
        }
        if let (Some(src), Some(hash)) = (source, hash) {
            copy_verified(src, &tmp, hash)?;
            fs::rename(&tmp, path)?;
        } else if expected.is_some() {
            fs::remove_file(path)?;
        }
        sync_dir(parent)
    }

    fn committing(&mut self) -> AppResult<()> {
        if let Some(pending) = &mut self.0 {
            pending.manifest.stage = Stage::Committing;
            pending.persist()?;
        }
        Ok(())
    }

    pub(crate) fn commit(mut self) {
        if let Some(pending) = self.0.take() {
            if let Err(e) = pending.cleanup() {
                eprintln!("清理升级日志失败：{e}");
            }
        }
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        if let Some(pending) = &self.0 {
            if let Err(e) = pending.rollback().and_then(|_| pending.cleanup()) {
                eprintln!("恢复升级失败，保留日志 {}：{e}", pending.path.display());
            }
        }
    }
}

/// Run at startup before writers start, or under the storage write locks.
pub fn recover_interrupted_modpack_upgrades(
    data_dir: &Path,
) -> AppResult<Vec<RecoveredModpackUpgrade>> {
    let mut ro_conn: Option<rusqlite::Connection> = None;
    let outcome = recover_with_guard(
        data_dir,
        |installed_id| {
            let conn = match ro_conn.as_ref() {
                Some(c) => c,
                None => {
                    let opened = rusqlite::Connection::open_with_flags(
                        safe_join(data_dir, "craftshelf.db")?,
                        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                    )?;
                    opened.busy_timeout(std::time::Duration::from_millis(5000))?;
                    ro_conn.insert(opened)
                }
            };
            Ok(conn.query_row(
                "SELECT version_dir,updated_at FROM installed_modpacks WHERE id=?1",
                [installed_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        },
        |_| Ok(()),
    )?;
    if outcome.recovered.is_empty() {
        if let Some(first_failure) = outcome.failures.into_iter().next() {
            return Err(first_failure.error);
        }
    }
    Ok(outcome.recovered)
}

struct JournalFailure {
    installed_id: Option<String>,
    error: AppError,
}

#[derive(Default)]
struct RecoveryOutcome {
    recovered: Vec<RecoveredModpackUpgrade>,
    failures: Vec<JournalFailure>,
}

fn recover_journal_entry(
    data_dir: &Path,
    entry: &fs::DirEntry,
    lookup_pack: &mut impl FnMut(&str) -> AppResult<(String, String)>,
    guard: &impl Fn(&Path) -> AppResult<()>,
) -> Result<RecoveredModpackUpgrade, Box<JournalFailure>> {
    let fail = |installed_id: Option<String>, error: AppError| {
        Box::new(JournalFailure {
            installed_id,
            error,
        })
    };
    let file_type = entry
        .file_type()
        .map_err(|e| fail(None, AppError::from(e)))?;
    if !file_type.is_file() {
        return Err(fail(
            None,
            AppError::InvalidInput("升级日志不是普通文件".into()),
        ));
    }
    let file = fs::File::open(entry.path()).map_err(|e| fail(None, AppError::from(e)))?;
    let manifest: Manifest =
        serde_json::from_reader(file).map_err(|e| fail(None, AppError::from(e)))?;
    let installed_id = Some(manifest.installed_id.clone());
    let pending = Pending::new(data_dir, manifest).map_err(|e| fail(installed_id.clone(), e))?;
    let m = &pending.manifest;
    if pending.path != entry.path() || !m.version_dir.is_absolute() {
        return Err(fail(
            installed_id,
            AppError::InvalidInput("升级日志路径无效".into()),
        ));
    }
    // Bind the root to the installed pack, not just the untrusted JSON. Both upgrades
    // and snapshot restores change updated_at in the same transaction as preset_mods.
    let (root, revision) =
        lookup_pack(&m.installed_id).map_err(|e| fail(installed_id.clone(), e))?;
    let is_dir = m
        .version_dir
        .symlink_metadata()
        .map(|meta| meta.is_dir())
        .map_err(|e| fail(installed_id.clone(), AppError::from(e)))?;
    if Path::new(&root) != m.version_dir || !is_dir {
        return Err(fail(
            installed_id,
            AppError::InvalidInput("升级实例目录已变动".into()),
        ));
    }
    let committed = m.stage == Stage::Committing && revision == m.target_revision;
    if !committed {
        if revision != m.previous_revision {
            return Err(fail(
                installed_id,
                AppError::InvalidInput("整合包基线已变动，无法自动恢复".into()),
            ));
        }
        guard(&m.version_dir).map_err(|e| fail(installed_id.clone(), e))?;
        pending
            .rollback()
            .map_err(|e| fail(installed_id.clone(), e))?;
    }
    pending
        .cleanup()
        .map_err(|e| fail(installed_id.clone(), e))?;
    let m = pending.manifest;
    Ok(RecoveredModpackUpgrade {
        journal_id: m.journal_id,
        version_dir: m.version_dir,
        snapshot_id: m.snapshot_id,
        preset_id: m.preset_id,
        rolled_back: !committed,
    })
}

fn recover_with_guard(
    data_dir: &Path,
    mut lookup_pack: impl FnMut(&str) -> AppResult<(String, String)>,
    guard: impl Fn(&Path) -> AppResult<()>,
) -> AppResult<RecoveryOutcome> {
    let dir = safe_join(data_dir, "journals")?;
    let mut outcome = RecoveryOutcome::default();
    if !dir.try_exists()? {
        return Ok(outcome);
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("modpack_upgrade_") && name.ends_with(".json") {
            entries.push((name, entry));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, entry) in entries {
        match recover_journal_entry(data_dir, &entry, &mut lookup_pack, &guard) {
            Ok(item) => outcome.recovered.push(item),
            Err(failure) => {
                eprintln!(
                    "[CraftShelf] 跳过无法恢复的整合包升级日志 {name}：{}",
                    failure.error
                );
                outcome.failures.push(*failure);
            }
        }
    }
    Ok(outcome)
}

fn store_mod(db: &Database, storage: &CasStorage, m: &PackMod, path: &Path) -> AppResult<()> {
    let (_, size, _) =
        storage.store_blob_from_reader(&mut fs::File::open(path)?, u64::MAX, Some(&m.sha256))?;
    installer::ingest_mod_metadata_if_new(db, storage, &m.sha256, size, &m.file_name)
}

fn write_mods(tx: &Transaction<'_>, pid: &str, mods: &[PackMod], now: &str) -> AppResult<()> {
    tx.execute("DELETE FROM preset_mods WHERE preset_id=?1", [pid])?;
    let mut add = tx.prepare(
        "INSERT INTO preset_mods(preset_id,mod_hash,file_name,enabled,added_at) VALUES(?,?,?,?,?)",
    )?;
    for m in mods {
        add.execute(params![pid, m.sha256, m.file_name, m.enabled, now])?;
    }
    tx.execute(
        "UPDATE presets SET updated_at=?1 WHERE id=?2",
        params![now, pid],
    )?;
    Ok(())
}

struct Deployment<'a> {
    root: &'a Path,
    snapshot: &'a str,
    journal: &'a mut Journal,
}
impl Deployment<'_> {
    fn change(
        &mut self,
        tx: &Transaction<'_>,
        rel: &str,
        old: Option<&str>,
        new: Option<&str>,
        src: Option<&Path>,
        is_mod: bool,
    ) -> AppResult<()> {
        if old == new {
            return Ok(());
        }
        let path = safe_join(self.root, rel)?;
        let original = if !is_mod && old.is_some() {
            Some(fs::read(&path)?)
        } else {
            None
        };
        tx.execute(
            "INSERT INTO modpack_rollback_files(snapshot_id,rel_path,target_hash,original_mod,original_data)
             VALUES(?,?,?,?,?)",
            params![self.snapshot, rel, new, old.filter(|_| is_mod), original],
        )?;
        self.journal.replace(&path, old, src, new)
    }

    fn apply(
        &mut self,
        tx: &Transaction<'_>,
        storage: &CasStorage,
        target: &Target,
        plan: &Plan,
        overwrite: &BTreeSet<String>,
    ) -> AppResult<()> {
        let desired: BTreeMap<_, _> = plan
            .desired
            .iter()
            .map(|m| (m.disk_name(), m.sha256.clone()))
            .collect();
        // Vacate old spellings before writing case-only renames on Windows.
        let removals = plan.disk.keys().filter(|name| !desired.contains_key(*name));
        for name in removals.chain(desired.keys()) {
            let old = plan.disk.get(name).map(String::as_str);
            let next = desired.get(name).map(String::as_str);
            if old == next {
                continue;
            }
            if old.is_some_and(|h| {
                plan.preview
                    .preserved_user_mods
                    .iter()
                    .any(|m| m.sha256 == h)
            }) {
                return Err(AppError::InvalidInput(format!(
                    "无法安全替换用户模组：{name}"
                )));
            }
            let src = next.map(|h| storage.verify_blob(h)).transpose()?;
            self.change(tx, &format!("mods/{name}"), old, next, src.as_deref(), true)?;
        }
        for rel in plan.preview.updated_overrides.iter().chain(overwrite) {
            let old = plan.configs[rel].as_deref();
            let next = target
                .overrides
                .iter()
                .find(|o| &o.rel_path == rel)
                .map(|o| o.sha256.as_str());
            let src = next
                .map(|_| safe_join(&target.directory, rel))
                .transpose()?;
            if overwrite.contains(rel) && old.is_some() {
                let backup = format!("{rel}.bak");
                if plan.configs.keys().any(|p| p.eq_ignore_ascii_case(&backup)) {
                    return Err(AppError::InvalidInput(format!(
                        "备份路径与包内文件冲突：{backup}"
                    )));
                }
                let dest = safe_join(self.root, &backup)?;
                if dest.try_exists()? {
                    return Err(AppError::InvalidInput(format!(
                        "请先移走已有备份：{backup}"
                    )));
                }
                self.journal
                    .replace(&dest, None, Some(&safe_join(self.root, rel)?), old)?;
            }
            self.change(tx, rel, old, next, src.as_deref(), false)?;
        }
        Ok(())
    }
}

pub(crate) fn apply_modpack_upgrade(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    req: UpgradeRequest,
    guard: impl Fn(&Path) -> AppResult<()>,
) -> AppResult<ModpackUpgradeResult> {
    tauri::async_runtime::block_on(job.task.wait_if_paused())?;
    job.task.set_progress(
        0,
        100,
        "正在核对升级预览",
        Some("verify".into()),
        None,
        None,
    );
    {
        let _guard = storage.begin_write()?;
        let outcome = recover_with_guard(
            storage.data_dir(),
            |installed_id| {
                db.with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT version_dir,updated_at FROM installed_modpacks WHERE id=?1",
                        [installed_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?)
                })
            },
            &guard,
        )?;
        if let Some(failure) = outcome
            .failures
            .into_iter()
            .find(|f| f.installed_id.as_deref() == Some(req.installed_id.as_str()))
        {
            return Err(failure.error);
        }
    }
    let mut base = db.get_installed_modpack(&req.installed_id)?;
    let cached = {
        let mut cache = PREVIEW
            .lock()
            .map_err(|_| AppError::Other("升级缓存锁异常".into()))?;
        if cache.as_ref().is_some_and(|(id, _)| *id == req.preview_id) {
            cache.take()
        } else {
            None
        }
    };
    let mut target = match cached {
        Some((_, t)) => {
            if t.archive_hash != CasStorage::hash_file(Path::new(&req.new_pack_path))?.0 {
                return Err(AppError::InvalidInput("目标包已变动，请重新预览".into()));
            }
            t
        }
        None => tauri::async_runtime::block_on(stage(
            job,
            db,
            storage,
            &base,
            Path::new(&req.new_pack_path),
        ))?,
    };
    tauri::async_runtime::block_on(job.commit())?;
    // begin_write always takes sync_lock then cas_lock and rechecks the migration freeze.
    let _guard = storage.begin_write()?;
    base = db.get_installed_modpack(&req.installed_id)?;
    let plan = compare(db, &base, &target)?;
    let preview = &plan.preview;
    if preview.preview_id != req.preview_id
        || !req
            .overwrite_configs
            .iter()
            .all(|p| preview.config_conflicts.contains(p))
    {
        return Err(AppError::InvalidInput(
            "预览已过期，请重新预览整合包".into(),
        ));
    }
    let root = base.version_dir.as_deref().map(Path::new);
    if let Some(dir) = root {
        guard(dir)?;
        for rel in &req.overwrite_configs {
            if plan.configs[rel].is_some() && safe_join(dir, &format!("{rel}.bak"))?.try_exists()? {
                return Err(AppError::InvalidInput(format!(
                    "请先移走已有备份：{rel}.bak"
                )));
            }
        }
    }
    job.task.set_progress(
        35,
        100,
        "正在入库目标模组文件",
        Some("store".into()),
        None,
        None,
    );
    for m in &plan.current {
        if !db.mod_exists(&m.sha256)? || !storage.blob_path(&m.sha256)?.is_file() {
            let dir = root.ok_or_else(|| AppError::NotFound(m.file_name.clone()))?;
            store_mod(
                db,
                storage,
                m,
                &safe_join(dir, &format!("mods/{}", m.disk_name()))?,
            )?;
        }
        storage.verify_blob(&m.sha256)?;
    }
    for m in &target.mods {
        if plan.desired.iter().any(|i| i.sha256 == m.sha256) {
            store_mod(db, storage, m, &target.storage.verify_blob(&m.sha256)?)?;
        }
    }
    job.task.set_progress(
        65,
        100,
        "正在创建快照并同步文件",
        Some("apply".into()),
        None,
        None,
    );
    // Version-only installs acquire a linked preset on their first upgrade.
    let pid = if let Some(pid) = &base.preset_id {
        pid.clone()
    } else {
        let p = db.create_preset(&CreatePresetInput {
            name: format!("{} · {}", base.pack_name, &Uuid::new_v4().to_string()[..6]),
            description: "整合包升级前的游戏目录".into(),
            mc_version: base.mc_version.clone().unwrap_or_default(),
            loader: base.loader.clone().unwrap_or_else(|| "mixed".into()),
            accent_color: "#10B981".into(),
        })?;
        p.id
    };
    let result = (|| {
        if base.preset_id.is_none() {
            db.with_conn(|c| {
                let tx = c.transaction()?;
                write_mods(&tx, &pid, &plan.current, &Utc::now().to_rfc3339())?;
                tx.commit()?;
                Ok(())
            })?;
        }
        let snapshot = snapshots::create_preset_snapshot(
            db,
            &pid,
            &format!("整合包升级前 · {} {}", base.pack_name, base.pack_version),
            "modpack_upgrade",
        )?;
        target.pack.preset_id = Some(pid.clone());
        // Only claim target builds that the upgrade actually manages.
        target.pack.mod_baseline_json = serde_json::to_string(
            &target
                .mods
                .iter()
                .filter(|m| {
                    !preview.skipped_mods.contains(&m.file_name)
                        && !preview
                            .preserved_user_mods
                            .iter()
                            .any(|u| u.sha256 == m.sha256)
                })
                .collect::<Vec<_>>(),
        )?;
        target.pack.updated_at = Utc::now().to_rfc3339();
        let mut rollback = base.clone();
        rollback.preset_id = Some(pid.clone());
        let mut journal = Journal::default();
        let commit = db.with_conn(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO modpack_rollbacks(snapshot_id,baseline,target_revision) VALUES(?,?,?)",
                params![
                    snapshot,
                    serde_json::to_string(&rollback)?,
                    target.pack.updated_at
                ],
            )?;
            if let Some(root) = root {
                journal.start(storage, &target.pack, &snapshot, &base.updated_at)?;
                Deployment {
                    root,
                    snapshot: &snapshot,
                    journal: &mut journal,
                }
                .apply(&tx, storage, &target, &plan, &req.overwrite_configs)?;
            }
            write_mods(&tx, &pid, &plan.desired, &target.pack.updated_at)?;
            write_pack(&tx, &target.pack)?;
            journal.committing()?;
            job.task.set_progress(
                95,
                100,
                "正在提交升级记录",
                Some("commit".into()),
                None,
                None,
            );
            tx.commit()?;
            Ok(())
        });
        if let Err(e) = commit {
            drop(journal);
            if let Err(cleanup) = snapshots::delete_preset_snapshot(db, &snapshot) {
                eprintln!("清理升级快照 {snapshot} 失败：{cleanup}");
            }
            return Err(e);
        }
        journal.commit();
        Ok(ModpackUpgradeResult {
            snapshot_id: snapshot,
            added_mods: preview.added_mods.len(),
            updated_mods: preview.updated_mods.len(),
            removed_mods: preview.removed_pack_mods.len(),
            preserved_user_mods: preview.preserved_user_mods.len(),
            updated_overrides: preview.updated_overrides.len() + req.overwrite_configs.len(),
            preserved_user_configs: preview.preserved_user_configs.len()
                + preview.config_conflicts.len()
                - req.overwrite_configs.len(),
            failed_files: Vec::new(),
        })
    })();
    if result.is_err() && base.preset_id.is_none() {
        if let Err(cleanup) = db.delete_preset(&pid) {
            eprintln!("清理临时升级预设 {pid} 失败：{cleanup}");
        }
    }
    result
}

// Restore only the immediate predecessor. Never overwrite edits made after the upgrade.
pub(crate) fn restore_files(
    tx: &Transaction<'_>,
    storage: &CasStorage,
    id: &str,
    journal: &mut Journal,
) -> AppResult<bool> {
    let Some((json, revision)) = tx
        .query_row(
            "SELECT baseline,target_revision FROM modpack_rollbacks WHERE snapshot_id=?",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
    else {
        return Ok(false);
    };
    let base: InstalledModpack = serde_json::from_str(&json)?;
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM installed_modpacks WHERE id=? AND updated_at=? AND preset_id=?)",
        params![base.id, revision, base.preset_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(AppError::InvalidInput("整合包基线已改变，请按升级逆序恢复快照".into()));
    }
    write_pack(tx, &base)?;
    let Some(root) = base.version_dir.as_deref().map(Path::new) else {
        return Ok(false);
    };
    if !root.is_dir() {
        return Err(AppError::NotFound("游戏目录不存在".into()));
    }
    // Remove files introduced by the upgrade before restoring their old spellings.
    journal.start(storage, &base, id, &revision)?;
    let mut stmt = tx.prepare(
        "SELECT rel_path,target_hash,original_mod,original_data
         FROM modpack_rollback_files WHERE snapshot_id=?
         ORDER BY (original_mod IS NULL AND original_data IS NULL) DESC, rel_path",
    )?;
    let mut rows = stmt.query([id])?;
    while let Some(r) = rows.next()? {
        let rel: String = r.get(0)?;
        let expected: Option<String> = r.get(1)?;
        let hash: Option<String> = r.get(2)?;
        let data: Option<Vec<u8>> = r.get(3)?;
        let path = safe_join(root, &rel)?;
        if let Some(bytes) = data {
            // Stage outside the instance so an interrupted restore leaves no untracked files.
            let src = journal
                .0
                .as_ref()
                .unwrap()
                .backups
                .join(Uuid::new_v4().to_string());
            fs::write(&src, &bytes)?;
            journal.replace(
                &path,
                expected.as_deref(),
                Some(&src),
                Some(&CasStorage::hash_bytes(&bytes)),
            )?;
        } else {
            let src = hash.as_ref().map(|h| storage.verify_blob(h)).transpose()?;
            journal.replace(&path, expected.as_deref(), src.as_deref(), hash.as_deref())?;
        }
    }
    journal.committing()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            z.start_file(*name, SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn jar(id: &str, v: &str) -> Vec<u8> {
        let manifest =
            serde_json::json!({"schemaVersion":1,"id":id,"name":id,"version":v}).to_string();
        zip(&[("fabric.mod.json", manifest.as_bytes())])
    }

    struct Fixture {
        db: Database,
        storage: CasStorage,
        base: InstalledModpack,
        root: PathBuf,
        pack: PathBuf,
        _tmp: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let storage = CasStorage::new(tmp.path()).unwrap();
            let db = Database::open(&storage.db_path()).unwrap();
            let root = tmp.path().join("game");
            fs::create_dir_all(root.join("mods")).unwrap();
            let first = tmp.path().join("v1.mrpack");
            let pack = tmp.path().join("v2.mrpack");
            let index = |v: &str| {
                serde_json::json!({"formatVersion":1,"game":"minecraft","versionId":v,"name":"Example",
                "files":[],"dependencies":{"minecraft":"1.20.1","fabric-loader":"0.16.0"}}).to_string()
            };
            fs::write(
                &first,
                zip(&[
                    ("modrinth.index.json", index("1").as_bytes()),
                    ("overrides/mods/example-1.jar", &jar("example", "1")),
                    ("overrides/mods/gone.jar", &jar("gone", "1")),
                    ("overrides/config/conflict.txt", b"base"),
                    ("overrides/config/edited.txt", b"base"),
                    ("overrides/config/safe.txt", b"base"),
                    ("overrides/config/obsolete.txt", b"base"),
                ]),
            )
            .unwrap();
            fs::write(
                &pack,
                zip(&[
                    ("modrinth.index.json", index("2").as_bytes()),
                    ("overrides/mods/example-2.jar", &jar("example", "2")),
                    ("overrides/mods/added.jar", &jar("added", "1")),
                    ("overrides/config/conflict.txt", b"target"),
                    ("overrides/config/edited.txt", b"base"),
                    ("overrides/config/safe.txt", b"target"),
                    ("overrides/config/fresh.txt", b"fresh"),
                ]),
            )
            .unwrap();
            let parsed = detect_and_parse_modpack(&first).unwrap();
            let files = installer::extract_bundled_and_overrides(
                &db,
                &storage,
                &first,
                &parsed,
                Some(&root),
                Some(&root.join("mods")),
                None,
                &AtomicBool::new(false),
                |_, _, _, _| {},
            )
            .unwrap();
            let p = db
                .create_preset(&CreatePresetInput {
                    name: "Example".into(),
                    mc_version: "1.20.1".into(),
                    loader: "fabric".into(),
                    description: String::new(),
                    accent_color: "#10B981".into(),
                })
                .unwrap();
            for (hash, name, enabled) in &files.preset_mods {
                db.add_mod_to_preset(&p.id, hash, name, *enabled).unwrap();
            }
            record_install(
                &db,
                &storage,
                &first,
                &parsed,
                &files,
                Some(p.id.clone()),
                Some(&root),
            )
            .unwrap();
            let base = db.get_installed_modpack_by_preset(&p.id).unwrap().unwrap();
            fs::write(root.join("config/conflict.txt"), b"mine").unwrap();
            fs::write(root.join("config/edited.txt"), b"personal").unwrap();
            fs::write(root.join("mods/user.jar"), jar("user", "1")).unwrap();
            Self {
                db,
                storage,
                base,
                root,
                pack,
                _tmp: tmp,
            }
        }
        fn preview(&self) -> ModpackUpgradePreview {
            preview_modpack_upgrade(
                &DownloadJob::test(self.storage.data_dir()),
                &self.db,
                &self.storage,
                &self.base.id,
                &self.pack,
            )
            .unwrap()
        }
        fn set_target(&self, entries: &[(&str, &[u8])]) {
            let mut files = vec![(
                "modrinth.index.json",
                br#"{"formatVersion":1,"name":"Example","versionId":"2","files":[],"dependencies":{"minecraft":"1.20.1"}}"#.as_slice(),
            )];
            files.extend_from_slice(entries);
            fs::write(&self.pack, zip(&files)).unwrap();
        }
        fn apply(
            &self,
            p: ModpackUpgradePreview,
            overwrite: bool,
        ) -> AppResult<ModpackUpgradeResult> {
            apply_modpack_upgrade(
                &DownloadJob::test(self.storage.data_dir()),
                &self.db,
                &self.storage,
                UpgradeRequest {
                    installed_id: self.base.id.clone(),
                    new_pack_path: self.pack.to_string_lossy().into_owned(),
                    preview_id: p.preview_id,
                    overwrite_configs: if overwrite {
                        p.config_conflicts.into_iter().collect()
                    } else {
                        Default::default()
                    },
                },
                |_| Ok(()),
            )
        }
        fn read(&self, file: &str) -> String {
            fs::read_to_string(self.root.join(file)).unwrap()
        }
        fn restore(&self, id: &str) -> AppResult<bool> {
            snapshots::restore_preset_snapshot(
                &self.db,
                &self.storage,
                self.base.preset_id.as_ref().unwrap(),
                id,
                None,
                "rename_disabled",
            )
        }
    }

    fn interrupted_change(f: &Fixture) -> Journal {
        let mut next = f.base.clone();
        next.updated_at = "next".into();
        let mut journal = Journal::default();
        journal
            .start(&f.storage, &next, "snapshot", &f.base.updated_at)
            .unwrap();
        let src = f.root.join("config/edited.txt");
        journal
            .replace(
                &f.root.join("config/safe.txt"),
                Some(&CasStorage::hash_bytes(b"base")),
                Some(&src),
                Some(&CasStorage::hash_bytes(b"personal")),
            )
            .unwrap();
        journal
    }

    fn contents(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        walkdir::WalkDir::new(root)
            .into_iter()
            .map(|e| {
                let path = e.unwrap().into_path();
                let data = path.is_file().then(|| fs::read(&path).unwrap());
                (path, data)
            })
            .collect()
    }

    #[test]
    fn abrupt_kill_recovers_replacements_deletions_and_new_files_exactly() {
        let f = Fixture::new();
        let before = contents(&f.root);
        let mut journal = interrupted_change(&f);
        let deleted = f.root.join("mods/gone.jar");
        journal
            .replace(
                &deleted,
                file_hash(&deleted).unwrap().as_deref(),
                None,
                None,
            )
            .unwrap();
        let src = f.root.join("mods/user.jar");
        journal
            .replace(
                &f.root.join("new/nested/added.jar"),
                None,
                Some(&src),
                file_hash(&src).unwrap().as_deref(),
            )
            .unwrap();
        let pending = journal.0.as_ref().unwrap();
        let path = pending.path.clone();
        let backups = pending.backups.clone();
        fs::write(pending.temp_path(&deleted), "unfinished").unwrap();
        fs::write(path.with_extension("tmp"), "{").unwrap();
        std::mem::forget(journal);
        assert!(path.is_file() && backups.is_dir());
        assert_eq!(f.read("config/safe.txt"), "personal");
        assert!(!deleted.exists());
        let data = f.storage.data_dir();
        let recovered = recover_interrupted_modpack_upgrades(data).unwrap();
        assert_eq!(recovered.len(), 1);
        assert!(recovered[0].rolled_back);
        assert_eq!(contents(&f.root), before);
        assert!(!path.exists() && !backups.exists() && !path.with_extension("tmp").exists());
        assert!(recover_interrupted_modpack_upgrades(data)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn committing_recovery_checks_both_sides_of_sqlite_commit() {
        for committed in [false, true] {
            let f = Fixture::new();
            let mut journal = interrupted_change(&f);
            journal.committing().unwrap();
            if committed {
                let mut next = f.base.clone();
                next.updated_at = "next".into();
                f.db.upsert_installed_modpack(&next).unwrap();
            }
            std::mem::forget(journal);
            let result = recover_interrupted_modpack_upgrades(f.storage.data_dir()).unwrap();
            assert_eq!(result[0].rolled_back, !committed);
            assert_eq!(
                f.read("config/safe.txt"),
                if committed { "personal" } else { "base" }
            );
        }
    }

    #[test]
    fn unsafe_manifest_and_damaged_backups_are_retained_for_retry() {
        let f = Fixture::new();
        let journal = interrupted_change(&f);
        let pending = journal.0.as_ref().unwrap();
        let path = pending.path.clone();
        let backup = pending.backups.join("0.bak");
        std::mem::forget(journal);
        let data = f.storage.data_dir();
        let original = fs::read(&path).unwrap();
        let mut manifest: Manifest = serde_json::from_slice(&original).unwrap();
        manifest.files[0].rel_path = "../escape".into();
        fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(recover_interrupted_modpack_upgrades(data).is_err());
        assert!(!data.join("escape").exists());
        fs::write(&path, original).unwrap();
        fs::write(&backup, "corrupt").unwrap();
        assert!(recover_interrupted_modpack_upgrades(data).is_err());
        assert_eq!(f.read("config/safe.txt"), "personal");
        assert!(path.exists());
        fs::write(&backup, "base").unwrap();
        recover_interrupted_modpack_upgrades(data).unwrap();
        assert_eq!(f.read("config/safe.txt"), "base");
    }

    #[test]
    fn apply_recovers_before_comparing_live_state_and_cleans_up_on_commit() {
        let f = Fixture::new();
        let preview = f.preview();
        std::mem::forget(interrupted_change(&f));
        f.apply(preview, false).unwrap();
        assert_eq!(f.read("config/safe.txt"), "target");
        let data = f.storage.data_dir();
        assert!(recover_interrupted_modpack_upgrades(data)
            .unwrap()
            .is_empty());
        assert_eq!(
            fs::read_dir(data.join("journals/backups")).unwrap().count(),
            0
        );
    }

    #[test]
    fn running_game_detected_at_commit_keeps_upgrade_target_untouched() {
        let f = Fixture::new();
        let preview = f.preview();
        let job = DownloadJob::test(f.storage.data_dir());
        let result = apply_modpack_upgrade(
            &job,
            &f.db,
            &f.storage,
            UpgradeRequest {
                installed_id: f.base.id.clone(),
                new_pack_path: f.pack.to_string_lossy().into_owned(),
                preview_id: preview.preview_id,
                overwrite_configs: Default::default(),
            },
            |dir| {
                assert_eq!(dir, f.root);
                Err(AppError::GameRunning("正在运行".into()))
            },
        );
        assert!(matches!(result, Err(AppError::GameRunning(_))));
        assert_eq!(f.read("config/safe.txt"), "base");
        assert!(f.root.join("mods/example-1.jar").exists());
        assert!(!f.root.join("mods/example-2.jar").exists());
    }

    #[test]
    fn skipped_targets_never_become_pack_owned() {
        let f = Fixture::new();
        let pid = f.base.preset_id.as_deref().unwrap();
        let removed =
            f.db.get_preset_mods(pid)
                .unwrap()
                .into_iter()
                .find(|m| m.file_name == "example-1.jar")
                .unwrap();
        f.db.remove_mods_from_preset(pid, &[removed.mod_hash])
            .unwrap();
        fs::remove_file(f.root.join("mods/example-1.jar")).unwrap();
        let mine = jar("custom", "1");
        fs::write(f.root.join("mods/added.jar"), &mine).unwrap();
        let skipped = jar("example", "2");
        f.set_target(&[
            ("overrides/mods/example-2.jar", &skipped),
            ("overrides/mods/added.jar", &jar("added", "1")),
            ("overrides/mods/owned.jar", &jar("owned", "1")),
        ]);
        let p = f.preview();
        assert_eq!(p.skipped_mods, ["added.jar", "example-2.jar"]);
        f.apply(p, false).unwrap();
        let pack = f.db.get_installed_modpack(&f.base.id).unwrap();
        let baseline: Vec<PackMod> = serde_json::from_str(&pack.mod_baseline_json).unwrap();
        assert_eq!(
            baseline
                .iter()
                .map(|m| m.file_name.as_str())
                .collect::<Vec<_>>(),
            ["owned.jar"]
        );
        assert_eq!(fs::read(f.root.join("mods/added.jar")).unwrap(), mine);
        assert!(!f.root.join("mods/example-2.jar").exists());

        // A later manual install of precisely the skipped build must survive its upstream removal.
        fs::write(f.root.join("mods/example-2.jar"), &skipped).unwrap();
        f.set_target(&[("overrides/mods/owned.jar", &jar("owned", "2"))]);
        f.apply(f.preview(), false).unwrap();
        assert_eq!(
            fs::read(f.root.join("mods/example-2.jar")).unwrap(),
            skipped
        );
    }

    #[test]
    fn case_only_renames_upgrade_and_restore_in_both_directions() {
        let f = Fixture::new();
        let original = fs::read(f.root.join("mods/example-1.jar")).unwrap();
        let updated = jar("example", "2");
        let check = |name: &str, bytes: &[u8]| {
            // exists() alone cannot distinguish spelling on a case-insensitive file system.
            let names: Vec<_> = fs::read_dir(f.root.join("mods"))
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|n| n.eq_ignore_ascii_case("example-1.jar"))
                .collect();
            assert_eq!(names, [name]);
            assert_eq!(fs::read(f.root.join("mods").join(name)).unwrap(), bytes);
        };
        f.set_target(&[("overrides/mods/Example-1.jar", &updated)]);
        let first = f.apply(f.preview(), false).unwrap();
        check("Example-1.jar", &updated);
        f.set_target(&[("overrides/mods/example-1.jar", &updated)]);
        let second = f.apply(f.preview(), false).unwrap();
        check("example-1.jar", &updated);
        f.restore(&second.snapshot_id).unwrap();
        check("Example-1.jar", &updated);
        f.restore(&first.snapshot_id).unwrap();
        check("example-1.jar", &original);
    }

    #[test]
    fn nested_jar_is_an_override_and_can_be_restored() {
        let f = Fixture::new();
        let rel = "mods/sub/helper.jar";
        f.set_target(&[("overrides/mods/sub/helper.jar", b"first")]);
        let p = f.preview();
        assert!(p.updated_overrides.iter().any(|path| path == rel));
        assert!(p.added_mods.is_empty());
        let first = f.apply(p, false).unwrap();
        assert_eq!(f.read(rel), "first");
        f.set_target(&[("overrides/mods/sub/helper.jar", b"second")]);
        let second = f.apply(f.preview(), false).unwrap();
        assert_eq!(f.read(rel), "second");
        f.restore(&second.snapshot_id).unwrap();
        assert_eq!(f.read(rel), "first");
        f.restore(&first.snapshot_id).unwrap();
        assert!(!f.root.join(rel).exists());
    }

    #[test]
    fn cleanup_failures_do_not_mask_commit_error() {
        let f = Fixture::new();
        f.db.delete_preset(f.base.preset_id.as_ref().unwrap())
            .unwrap();
        f.db.with_conn(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_commit BEFORE UPDATE ON installed_modpacks
                    BEGIN SELECT RAISE(ABORT,'commit failed'); END;
                 CREATE TRIGGER fail_snapshot BEFORE DELETE ON preset_snapshots
                    BEGIN SELECT RAISE(ABORT,'snapshot cleanup failed'); END;
                 CREATE TRIGGER fail_preset BEFORE DELETE ON presets
                    BEGIN SELECT RAISE(ABORT,'preset cleanup failed'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        let error = f.apply(f.preview(), false).err().unwrap();
        assert!(error.to_string().contains("commit failed"), "{error}");
        assert_eq!(f.read("config/safe.txt"), "base");
    }

    #[test]
    fn three_way_diff_and_default_preservation_then_restore() {
        let f = Fixture::new();
        let p = f.preview();
        assert_eq!(p.added_mods[0].mod_id, "added");
        assert_eq!(p.removed_pack_mods[0].mod_id, "gone");
        assert_eq!(p.updated_mods[0].old.version, "1");
        assert_eq!(p.updated_mods[0].new.version, "2");
        assert_eq!(p.preserved_user_mods[0].mod_id, "user");
        assert_eq!(p.config_conflicts, ["config/conflict.txt"]);
        assert_eq!(p.preserved_user_configs, ["config/edited.txt"]);
        assert_eq!(f.db.get_all_mods().unwrap().len(), 2);
        let result = f.apply(p, false).unwrap();
        assert_eq!(result.preserved_user_configs, 2);
        assert_eq!(result.updated_overrides, 3);
        assert_eq!(f.read("config/conflict.txt"), "mine");
        assert_eq!(f.read("config/edited.txt"), "personal");
        assert_eq!(f.read("config/safe.txt"), "target");
        assert!(f.root.join("mods/user.jar").exists());
        assert!(!f.root.join("mods/gone.jar").exists());
        assert!(f.root.join("mods/example-2.jar").exists());
        assert!(f.preview().config_conflicts.is_empty());
        let pid = f.base.preset_id.as_ref().unwrap();
        assert_eq!(f.db.get_preset_mods(pid).unwrap().len(), 3);
        assert_eq!(
            snapshots::list_preset_snapshots(&f.db, pid).unwrap()[0].id,
            result.snapshot_id
        );
        f.restore(&result.snapshot_id).unwrap();
        assert_eq!(f.db.get_preset_mods(pid).unwrap().len(), 2);
        assert_eq!(
            f.db.get_installed_modpack(&f.base.id).unwrap().pack_version,
            "1"
        );
        assert_eq!(f.read("config/safe.txt"), "base");
        assert_eq!(f.read("config/obsolete.txt"), "base");
        assert!(!f.root.join("config/fresh.txt").exists());
        assert!(f.root.join("mods/user.jar").exists());
        assert!(f.root.join("mods/gone.jar").exists());
        assert!(!f.root.join("mods/example-2.jar").exists());
    }

    #[test]
    fn explicit_overwrite_backs_up_and_restore_rejects_later_edits() {
        let f = Fixture::new();
        let r = f.apply(f.preview(), true).unwrap();
        assert_eq!(f.read("config/conflict.txt.bak"), "mine");
        assert_eq!(f.read("config/conflict.txt"), "target");
        fs::write(f.root.join("config/safe.txt"), b"new edit").unwrap();
        assert!(f.restore(&r.snapshot_id).is_err());
        assert_eq!(f.read("config/safe.txt"), "new edit");
        assert_eq!(f.read("config/conflict.txt"), "target");
        assert_eq!(
            f.db.get_installed_modpack(&f.base.id).unwrap().pack_version,
            "2"
        );
    }

    #[test]
    fn late_database_failure_undoes_file_changes_and_backup() {
        let f = Fixture::new();
        f.db.with_conn(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail BEFORE UPDATE ON installed_modpacks
                BEGIN SELECT RAISE(ABORT,'reject'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(f.apply(f.preview(), true).is_err());
        assert_eq!(f.read("config/conflict.txt"), "mine");
        assert!(!f.root.join("config/conflict.txt.bak").exists());
        assert_eq!(f.read("config/safe.txt"), "base");
        assert!(f.root.join("mods/gone.jar").exists());
        assert!(!f.root.join("mods/added.jar").exists());
        assert_eq!(
            f.db.get_installed_modpack(&f.base.id).unwrap().pack_version,
            "1"
        );
    }

    #[test]
    fn disk_replacement_wins_over_preset_and_pack_update() {
        let f = Fixture::new();
        let mine = jar("example", "custom");
        let path = f.root.join("mods/example-1.jar");
        fs::remove_file(&path).unwrap();
        fs::write(&path, &mine).unwrap();
        let p = f.preview();
        assert_eq!(p.skipped_mods, ["example-2.jar"]);
        assert!(p.preserved_user_mods.iter().any(|m| m.version == "custom"));
        f.apply(p, false).unwrap();
        assert_eq!(fs::read(path).unwrap(), mine);
        assert!(!f.root.join("mods/example-2.jar").exists());
        assert!(f
            .db
            .get_preset_mods(f.base.preset_id.as_ref().unwrap())
            .unwrap()
            .iter()
            .any(|m| m.mod_info.version == "custom"));
    }

    #[test]
    fn preset_install_tracks_market_identity_and_crud() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = Arc::new(CasStorage::new(tmp.path()).unwrap());
        let db = Arc::new(Database::open(&storage.db_path()).unwrap());
        let dir = tmp.path().join("tmp_modpacks/test");
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("pack.mrpack");
        let meta = serde_json::json!({"fileName":"pack.mrpack", "source":"modrinth",
            "projectId":"project", "versionId":"release", "downloadUrl":"https://cdn.modrinth.com/pack.mrpack"});
        fs::write(dir.join(".origin.json"), meta.to_string()).unwrap();
        fs::write(&archive,zip(&[
            ("modrinth.index.json",br#"{"formatVersion":1,"name":"Pack","versionId":"1","files":[],"dependencies":{"minecraft":"1.20.1"}}"#),
            ("overrides/mods/one.jar",&jar("one","1")),
            ("overrides/config/default.txt",b"ignore"),
        ])).unwrap();
        let req = serde_json::from_value(serde_json::json!({
            "filePath":archive, "mode":"preset_only", "versionName":"Pack", "mcVersion":"1.20.1"
        }))
        .unwrap();
        let res = tauri::async_runtime::block_on(installer::install_modpack(
            db.clone(),
            storage.clone(),
            storage.cas_lock.clone(),
            Arc::new(AtomicBool::new(false)),
            req,
            |_| {},
        ))
        .unwrap();
        let pid = res.preset.unwrap().id;
        let pack = db.get_installed_modpack_by_preset(&pid).unwrap().unwrap();
        assert_eq!(pack.source.as_deref(), Some("modrinth"));
        assert_eq!(pack.project_id.as_deref(), Some("project"));
        assert_eq!(pack.source_version_id.as_deref(), Some("release"));
        assert_eq!(pack.override_baseline_json, "[]");
        assert!(pack.mod_baseline_json.contains("one.jar"));
        assert_eq!(db.list_installed_modpacks().unwrap().len(), 1);
        db.delete_installed_modpack(&pack.id).unwrap();
        assert!(db.list_installed_modpacks().unwrap().is_empty());
        assert_eq!(db.get_preset_mods(&pid).unwrap().len(), 1);
    }

    #[test]
    fn standalone_version_creates_a_restorable_preset() {
        let f = Fixture::new();
        f.db.delete_preset(f.base.preset_id.as_ref().unwrap())
            .unwrap();
        let result = f.apply(f.preview(), false).unwrap();
        let linked =
            f.db.get_installed_modpack_by_version_dir(f.root.to_str().unwrap())
                .unwrap()
                .unwrap();
        let pid = linked.preset_id.unwrap();
        assert_eq!(
            snapshots::list_preset_snapshots(&f.db, &pid).unwrap()[0].mod_count,
            3
        );
        snapshots::restore_preset_snapshot(
            &f.db,
            &f.storage,
            &pid,
            &result.snapshot_id,
            None,
            "rename_disabled",
        )
        .unwrap();
        assert!(f.root.join("mods/gone.jar").exists());
        assert_eq!(
            f.db.get_installed_modpack_by_preset(&pid)
                .unwrap()
                .unwrap()
                .pack_version,
            "1"
        );
    }

    #[test]
    fn previous_backup_is_never_overwritten() {
        let f = Fixture::new();
        fs::write(f.root.join("config/conflict.txt.bak"), b"older").unwrap();
        assert!(f.apply(f.preview(), true).is_err());
        assert_eq!(f.read("config/conflict.txt.bak"), "older");
        assert_eq!(f.read("config/conflict.txt"), "mine");
        assert_eq!(f.db.get_all_mods().unwrap().len(), 2);
        assert!(f.root.join("mods/gone.jar").exists());
    }

    #[test]
    fn stale_preview_and_migration_freeze_reject_writes() {
        let f = Fixture::new();
        let p = f.preview();
        fs::write(f.root.join("config/safe.txt"), b"late").unwrap();
        assert!(f.apply(p, false).is_err());
        let p = f.preview();
        f.storage.mark_migrated();
        assert!(f.apply(p, false).is_err());
        assert_eq!(f.read("config/safe.txt"), "late");
        assert!(
            snapshots::list_preset_snapshots(&f.db, f.base.preset_id.as_ref().unwrap())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn orphaned_and_corrupt_journals_do_not_block_valid_journal_recovery_or_unrelated_upgrades() {
        let f = Fixture::new();
        let data = f.storage.data_dir();
        let journals_dir = data.join("journals");
        fs::create_dir_all(&journals_dir).unwrap();

        // 1. Corrupt JSON journal sorting alphabetically BEFORE any valid UUID journal
        let corrupt_path = journals_dir.join("modpack_upgrade_0000_corrupt.json");
        fs::write(&corrupt_path, "{ not valid json").unwrap();

        // 2. Orphaned journal pointing to a deleted installed_modpacks row (valid UUID sorting before random v4 UUIDs)
        let orphan_missing_row_id = "00000000-0000-0000-0000-000000000001";
        let orphan_missing_row_path =
            journals_dir.join(format!("modpack_upgrade_{orphan_missing_row_id}.json"));
        let orphan_missing_manifest = Manifest {
            journal_id: orphan_missing_row_id.into(),
            installed_id: "deleted-pack-row".into(),
            preset_id: "deleted-preset".into(),
            version_dir: f.root.clone(),
            snapshot_id: "snap-deleted".into(),
            created_at: Utc::now().to_rfc3339(),
            previous_revision: "rev-0".into(),
            target_revision: "rev-1".into(),
            stage: Stage::Applying,
            files: Vec::new(),
            created_dirs: Vec::new(),
        };
        fs::write(
            &orphan_missing_row_path,
            serde_json::to_vec(&orphan_missing_manifest).unwrap(),
        )
        .unwrap();

        // 3. Orphaned journal pointing to a moved/missing instance directory
        let moved_dir = f.root.with_file_name("moved-away-instance");
        let mut moved_pack = f.base.clone();
        moved_pack.id = "moved-pack-row".into();
        moved_pack.preset_id = None;
        moved_pack.version_dir = Some(moved_dir.to_string_lossy().into_owned());
        f.db.upsert_installed_modpack(&moved_pack).unwrap();
        let orphan_moved_dir_id = "00000000-0000-0000-0000-000000000002";
        let orphan_moved_dir_path =
            journals_dir.join(format!("modpack_upgrade_{orphan_moved_dir_id}.json"));
        let orphan_moved_manifest = Manifest {
            journal_id: orphan_moved_dir_id.into(),
            installed_id: moved_pack.id.clone(),
            preset_id: "moved-preset".into(),
            version_dir: moved_dir,
            snapshot_id: "snap-moved".into(),
            created_at: Utc::now().to_rfc3339(),
            previous_revision: moved_pack.updated_at.clone(),
            target_revision: "rev-2".into(),
            stage: Stage::Applying,
            files: Vec::new(),
            created_dirs: Vec::new(),
        };
        fs::write(
            &orphan_moved_dir_path,
            serde_json::to_vec(&orphan_moved_manifest).unwrap(),
        )
        .unwrap();

        // 4. Valid interrupted journal for f.base (UUID starts with hex, sorts after "0002_" or we verify it recovers regardless)
        let valid_journal = interrupted_change(&f);
        let valid_path = valid_journal.0.as_ref().unwrap().path.clone();
        std::mem::forget(valid_journal);
        assert_eq!(f.read("config/safe.txt"), "personal");

        // Startup recovery isolates all 3 bad journals and still recovers the valid journal
        let recovered = recover_interrupted_modpack_upgrades(data).unwrap();
        assert_eq!(recovered.len(), 1);
        assert!(recovered[0].rolled_back);
        assert_eq!(f.read("config/safe.txt"), "base");
        assert!(!valid_path.exists());
        // Corrupt & orphaned journals are retained for diagnosis rather than silently destroyed
        assert!(corrupt_path.is_file());
        assert!(orphan_missing_row_path.is_file());
        assert!(orphan_moved_dir_path.is_file());

        // Subsequent unrelated upgrade for f.base is not bricked by leftover orphaned/corrupt journals
        let preview = f.preview();
        f.apply(preview, false).unwrap();
        assert_eq!(f.read("config/safe.txt"), "target");
    }

    #[test]
    fn preview_detects_matching_installed_pack_and_classifies_compatibility() {
        let f = Fixture::new();
        // Same pack name & compatible MC/loader -> matched as compatible pack_name candidate
        let preview = installer::preview_modpack(&f.db, &f.storage, &f.pack).unwrap();
        assert_eq!(preview.matching_installed_packs.len(), 1);
        let c = &preview.matching_installed_packs[0];
        assert_eq!(c.installed_id, f.base.id);
        assert_eq!(c.match_reason, "pack_name");
        assert!(c.compatible);
        assert!(c.incompatibility_reason.is_none());
        assert_eq!(c.pack_version, "1");
        assert_eq!(c.version_name.as_deref(), Some("game"));
        assert_eq!(c.preset_name.as_deref(), Some("Example"));

        // Same pack name but incompatible MC version -> still surfaced with compatible=false
        let incompat_pack = f._tmp.path().join("example-1.21.mrpack");
        let incompat_index = serde_json::json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "3",
            "name": "Example",
            "files": [],
            "dependencies": {"minecraft": "1.21.1", "neoforge": "21.1.0"}
        })
        .to_string();
        fs::write(
            &incompat_pack,
            zip(&[("modrinth.index.json", incompat_index.as_bytes())]),
        )
        .unwrap();
        let incompat_preview =
            installer::preview_modpack(&f.db, &f.storage, &incompat_pack).unwrap();
        assert_eq!(incompat_preview.matching_installed_packs.len(), 1);
        let ic = &incompat_preview.matching_installed_packs[0];
        assert!(!ic.compatible);
        let reason = ic.incompatibility_reason.as_deref().unwrap_or("");
        assert!(reason.contains("1.20.1"));
        assert!(reason.contains("1.21.1"));
        assert!(reason.contains("fabric"));
        assert!(reason.contains("neoforge"));
    }

    #[test]
    fn matching_covers_version_dir_file_stem_market_origin_and_skips_deleted_dir() {
        let f = Fixture::new();

        // 1. Generic zip named after custom deployed version folder ("game.zip") matches via version_dir
        let by_ver_dir = f._tmp.path().join("game.zip");
        fs::write(&by_ver_dir, zip(&[("mods/added.jar", &jar("added", "1"))])).unwrap();
        let parsed_dir = detect_and_parse_modpack(&by_ver_dir).unwrap();
        let matches =
            find_matching_installed_modpacks(&f.db, &f.storage, &by_ver_dir, &parsed_dir).unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].installed_id, f.base.id);
        assert_eq!(matches[0].match_reason, "version_dir");
        assert!(matches[0].compatible);

        // 2. Archive filename matches installed pack_name even if manifest name changed
        let by_file_stem = f._tmp.path().join("Example.mrpack");
        let renamed_index = serde_json::json!({
            "formatVersion": 1,
            "game": "minecraft",
            "versionId": "2.1",
            "name": "Example Reloaded",
            "files": [],
            "dependencies": {"minecraft": "1.20.1", "fabric-loader": "0.16.0"}
        })
        .to_string();
        fs::write(
            &by_file_stem,
            zip(&[("modrinth.index.json", renamed_index.as_bytes())]),
        )
        .unwrap();
        let parsed_stem = detect_and_parse_modpack(&by_file_stem).unwrap();
        let stem_matches =
            find_matching_installed_modpacks(&f.db, &f.storage, &by_file_stem, &parsed_stem)
                .unwrap();
        assert_eq!(stem_matches.len(), 1);
        assert_eq!(stem_matches[0].match_reason, "file_name");

        // 3. Verified market origin: matching project_id takes priority, different project_id is excluded
        let mut market_base = f.base.clone();
        market_base.source = Some("modrinth".into());
        market_base.project_id = Some("proj-alpha".into());
        f.db.upsert_installed_modpack(&market_base).unwrap();

        let tmp_market_dir = f.storage.data_dir().join("tmp_modpacks").join("job-1");
        fs::create_dir_all(&tmp_market_dir).unwrap();
        let market_file = tmp_market_dir.join("totally-different-name.mrpack");
        fs::write(
            &market_file,
            zip(&[("modrinth.index.json", renamed_index.as_bytes())]),
        )
        .unwrap();
        let same_origin = DownloadMarketModpackRequest {
            source: "modrinth".into(),
            project_id: "proj-alpha".into(),
            version_id: "v2".into(),
            file_name: "totally-different-name.mrpack".into(),
            download_url: "https://example.invalid/pack.mrpack".into(),
        };
        fs::write(
            tmp_market_dir.join(".origin.json"),
            serde_json::to_vec(&same_origin).unwrap(),
        )
        .unwrap();
        let parsed_market = detect_and_parse_modpack(&market_file).unwrap();
        let origin_matches =
            find_matching_installed_modpacks(&f.db, &f.storage, &market_file, &parsed_market)
                .unwrap();
        assert_eq!(origin_matches.len(), 1);
        assert_eq!(origin_matches[0].match_reason, "project_id");

        // Different project_id with the SAME display name ("Example") must NOT match proj-alpha
        let same_name_other_proj = tmp_market_dir.join("Example.mrpack");
        fs::copy(&f.pack, &same_name_other_proj).unwrap();
        let other_origin = DownloadMarketModpackRequest {
            source: "modrinth".into(),
            project_id: "proj-beta".into(),
            version_id: "v1".into(),
            file_name: "Example.mrpack".into(),
            download_url: "https://example.invalid/other.mrpack".into(),
        };
        fs::write(
            tmp_market_dir.join(".origin.json"),
            serde_json::to_vec(&other_origin).unwrap(),
        )
        .unwrap();
        let parsed_other = detect_and_parse_modpack(&same_name_other_proj).unwrap();
        let blocked = find_matching_installed_modpacks(
            &f.db,
            &f.storage,
            &same_name_other_proj,
            &parsed_other,
        )
        .unwrap();
        assert!(blocked.is_empty());

        // 4. If the deployed version directory was deleted on disk, the stale record is skipped
        fs::remove_dir_all(&f.root).unwrap();
        let parsed_pack = detect_and_parse_modpack(&f.pack).unwrap();
        let after_delete =
            find_matching_installed_modpacks(&f.db, &f.storage, &f.pack, &parsed_pack).unwrap();
        assert!(after_delete.is_empty());
    }

    #[test]
    fn matching_ranks_compatible_deployed_and_newer_candidates_first() {
        let f = Fixture::new();

        // Add a preset-only installed record for the same pack name (compatible)
        let preset_only = f
            .db
            .create_preset(&CreatePresetInput {
                name: "Example Preset Only".into(),
                mc_version: "1.20.1".into(),
                loader: "fabric".into(),
                description: String::new(),
                accent_color: "#10B981".into(),
            })
            .unwrap();
        let mut preset_row = f.base.clone();
        preset_row.id = "pack-preset-only".into();
        preset_row.preset_id = Some(preset_only.id);
        preset_row.version_dir = None;
        preset_row.updated_at = "2099-01-01T00:00:00Z".into();
        f.db.upsert_installed_modpack(&preset_row).unwrap();

        // Add an incompatible deployed record for the same pack name (MC 1.21.1)
        let incompat_dir = f._tmp.path().join("game-121");
        fs::create_dir_all(&incompat_dir).unwrap();
        let mut incompat_row = f.base.clone();
        incompat_row.id = "pack-incompat".into();
        incompat_row.preset_id = None;
        incompat_row.version_dir = Some(incompat_dir.to_string_lossy().into_owned());
        incompat_row.mc_version = Some("1.21.1".into());
        incompat_row.updated_at = "2099-02-01T00:00:00Z".into();
        f.db.upsert_installed_modpack(&incompat_row).unwrap();

        let parsed = detect_and_parse_modpack(&f.pack).unwrap();
        let ranked = find_matching_installed_modpacks(&f.db, &f.storage, &f.pack, &parsed).unwrap();
        assert_eq!(ranked.len(), 3);
        // 1st: compatible + deployed version_dir (f.base)
        assert_eq!(ranked[0].installed_id, f.base.id);
        assert!(ranked[0].compatible);
        assert!(ranked[0].version_dir.is_some());
        // 2nd: compatible + preset-only
        assert_eq!(ranked[1].installed_id, "pack-preset-only");
        assert!(ranked[1].compatible);
        assert!(ranked[1].version_dir.is_none());
        // 3rd: incompatible deployed
        assert_eq!(ranked[2].installed_id, "pack-incompat");
        assert!(!ranked[2].compatible);
    }

    #[test]
    fn matching_handles_browser_duplicate_copy_suffixes_and_exact_priority() {
        let f = Fixture::new();

        for copy_name in [
            "Example (1).zip",
            "Example(2).zip",
            "Example - Copy.zip",
            "Example - Copy (3).zip",
            "Example - 副本.zip",
            "Example - 副本 (2).zip",
        ] {
            let copy_path = f._tmp.path().join(copy_name);
            fs::write(&copy_path, zip(&[("mods/added.jar", &jar("added", "1"))])).unwrap();
            let parsed = detect_and_parse_modpack(&copy_path).unwrap();
            let matches =
                find_matching_installed_modpacks(&f.db, &f.storage, &copy_path, &parsed).unwrap();
            assert_eq!(matches.len(), 1, "expected match for {copy_name}");
            assert_eq!(matches[0].installed_id, f.base.id);
            assert_eq!(matches[0].match_reason, "file_name");
        }

        // Parenthesized non-digit versions like `Example (1.20.1).zip` must NOT match as copy suffix
        let ver_paren = f._tmp.path().join("Example (1.20.1).zip");
        fs::write(&ver_paren, zip(&[("mods/added.jar", &jar("added", "1"))])).unwrap();
        let parsed_ver = detect_and_parse_modpack(&ver_paren).unwrap();
        assert!(
            find_matching_installed_modpacks(&f.db, &f.storage, &ver_paren, &parsed_ver)
                .unwrap()
                .is_empty()
        );

        // If an installed pack is literally named "Example (1)", exact match ranks ahead of "Example"
        let exact_dir = f._tmp.path().join("example-1");
        fs::create_dir_all(&exact_dir).unwrap();
        let mut exact_row = f.base.clone();
        exact_row.id = "pack-exact-copy-name".into();
        exact_row.preset_id = None;
        exact_row.version_dir = Some(exact_dir.to_string_lossy().into_owned());
        exact_row.pack_name = "Example (1)".into();
        f.db.upsert_installed_modpack(&exact_row).unwrap();

        let copy_path = f._tmp.path().join("Example (1).zip");
        let parsed = detect_and_parse_modpack(&copy_path).unwrap();
        let matches =
            find_matching_installed_modpacks(&f.db, &f.storage, &copy_path, &parsed).unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].installed_id, "pack-exact-copy-name");
        assert_eq!(matches[0].match_reason, "pack_name");
        assert_eq!(matches[1].installed_id, f.base.id);
        assert_eq!(matches[1].match_reason, "file_name");
    }

    #[test]
    fn compatibility_rejects_modded_pack_into_deployed_vanilla_and_safe_name_ignores_empty() {
        let f = Fixture::new();

        // Deployed vanilla base (loader = None) must NOT be compatible with Fabric incoming pack
        let mut vanilla_base = f.base.clone();
        vanilla_base.loader = None;
        f.db.upsert_installed_modpack(&vanilla_base).unwrap();

        let preview = installer::preview_modpack(&f.db, &f.storage, &f.pack).unwrap();
        assert_eq!(preview.matching_installed_packs.len(), 1);
        assert!(!preview.matching_installed_packs[0].compatible);
        let reason = preview.matching_installed_packs[0]
            .incompatibility_reason
            .as_deref()
            .unwrap_or("");
        assert!(reason.contains("原版"));
        assert!(reason.contains("fabric"));

        // Direct preview_modpack_upgrade (which calls stage()) must also reject it consistently
        let job = DownloadJob::test(f.storage.data_dir());
        let err = preview_modpack_upgrade(&job, &f.db, &f.storage, &vanilla_base.id, &f.pack)
            .err()
            .expect("expected vanilla -> fabric incompatibility error");
        assert!(err.to_string().contains("原版"));

        // Empty/dot-only names must never sanitize to "Pack_" and match a pack named "Pack_"
        assert_eq!(normalize_safe_name_key(""), None);
        assert_eq!(normalize_safe_name_key("..."), None);
        assert_eq!(normalize_safe_name_key("Pack_"), Some("pack_".to_string()));
    }
}
