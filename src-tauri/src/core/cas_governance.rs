use super::{
    fs_safety,
    marketplace::{self, TrustedRepairDownload},
    modpack::{
        archive::MAX_PACK_SINGLE_FILE_BYTES,
        remote::{self, DownloadJob, DownloadVerifySpec},
    },
    storage::CasStorage,
};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AffectedPresetRef {
    pub preset_id: String,
    pub preset_name: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairSourceInfo {
    pub source: String,
    pub project_id: String,
    pub version_id: Option<String>,
    pub file_id: Option<String>,
    pub sha512: Option<String>,
    /// An exact upstream release is known. Any download must still match the CAS hash.
    pub can_redownload: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CasBlobIssueKind {
    Missing,
    HashMismatch { expected: String, actual: String },
    Unreadable { error: String },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasBlobIssue {
    pub hash: String,
    pub name: String,
    pub kind: CasBlobIssueKind,
    pub affected_presets: Vec<AffectedPresetRef>,
    pub repair_sources: Vec<RepairSourceInfo>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DanglingBlobInfo {
    pub path: String,
    pub logical_bytes: u64,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasAuditReport {
    pub total_mods_checked: usize,
    pub healthy_count: usize,
    /// Includes unreadable blobs.
    pub corrupted_count: usize,
    pub missing_count: usize,
    pub dangling_count: usize,
    pub issues: Vec<CasBlobIssue>,
    pub dangling_files: Vec<DanglingBlobInfo>,
    pub scan_errors: Vec<String>,
}

// Mirror CasStorage::raw_blob_path. The public blob_path automatically moves
// corrupt files, so neither audit nor GC preview can call it.
fn blob_relative(hash: &str) -> AppResult<String> {
    CasStorage::validate_hash(hash)?;
    Ok(format!("vault/blobs/{}/{hash}.jar", &hash[..2]))
}

fn regular_file(path: &Path) -> AppResult<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(Some(meta)),
        Ok(_) => Err(AppError::InvalidInput(format!(
            "不是普通文件: {}",
            path.display()
        ))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn inspect_blob(
    storage: &CasStorage,
    hash: &str,
) -> AppResult<Option<CasBlobIssueKind>> {
    let path = fs_safety::safe_join(storage.data_dir(), &blob_relative(hash)?)?;
    if regular_file(&path)?.is_none() {
        return Ok(Some(CasBlobIssueKind::Missing));
    }
    let (actual, _) = CasStorage::hash_file(&path)?;
    Ok((hash != actual).then(|| CasBlobIssueKind::HashMismatch {
        expected: hash.to_owned(),
        actual,
    }))
}

fn load_repair_sources(db: &Database, hash: &str) -> AppResult<Vec<RepairSourceInfo>> {
    db.with_conn(|conn| {
        let mut sources = conn.prepare(
            "SELECT s.source,s.project_id,s.version_id,s.file_id,h.sha512
             FROM mod_sources s LEFT JOIN mod_hashes h ON h.sha256=s.mod_hash
             WHERE s.mod_hash=?1 AND s.source IN ('modrinth','curseforge') ORDER BY s.source",
        )?;
        let repair_sources = sources
            .query_map([hash], |r| {
                let source: String = r.get(0)?;
                let project_id: String = r.get(1)?;
                let version_id: Option<String> = r.get(2)?;
                let file_id: Option<String> = r.get(3)?;
                let sha512 = r
                    .get::<_, Option<String>>(4)?
                    .filter(|v| v.len() == 128 && v.bytes().all(|b| b.is_ascii_hexdigit()));
                let release = if source == "modrinth" {
                    &version_id
                } else {
                    &file_id
                };
                let can_redownload = !project_id.trim().is_empty()
                    && release.as_ref().is_some_and(|s| !s.trim().is_empty());
                Ok(RepairSourceInfo {
                    source,
                    project_id,
                    version_id,
                    file_id,
                    sha512,
                    can_redownload,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(repair_sources)
    })
}

fn describe_issue(
    db: &Database,
    hash: String,
    name: String,
    kind: CasBlobIssueKind,
) -> AppResult<CasBlobIssue> {
    let affected_presets = db.with_conn(|conn| {
        let mut presets = conn.prepare(
            "SELECT p.id, p.name, pm.enabled FROM preset_mods pm
             JOIN presets p ON p.id=pm.preset_id WHERE pm.mod_hash=?1 ORDER BY p.name, p.id",
        )?;
        let rows = presets
            .query_map([&hash], |r| {
                Ok(AffectedPresetRef {
                    preset_id: r.get(0)?,
                    preset_name: r.get(1)?,
                    enabled: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })?;
    let repair_sources = load_repair_sources(db, &hash)?;
    Ok(CasBlobIssue {
        hash,
        name,
        kind,
        affected_presets,
        repair_sources,
    })
}

pub fn audit_cas_integrity(db: &Database, storage: &CasStorage) -> AppResult<CasAuditReport> {
    let _guard = storage
        .cas_lock
        .read()
        .map_err(|_| AppError::Other("仓库锁异常".into()))?;
    let mods = db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT hash,name FROM mods ORDER BY hash")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })?;
    let mut report = CasAuditReport {
        total_mods_checked: mods.len(),
        ..Default::default()
    };
    let mut expected = HashSet::new();
    for (hash, name) in mods {
        if let Ok(rel) = blob_relative(&hash) {
            expected.insert(storage.data_dir().join(rel));
        }
        let kind = match inspect_blob(storage, &hash) {
            Ok(None) => {
                report.healthy_count += 1;
                continue;
            }
            Ok(Some(kind)) => kind,
            Err(e) => CasBlobIssueKind::Unreadable {
                error: e.to_string(),
            },
        };
        if kind == CasBlobIssueKind::Missing {
            report.missing_count += 1;
        } else {
            report.corrupted_count += 1;
        }
        report.issues.push(describe_issue(db, hash, name, kind)?);
    }
    for rel in ["vault/blobs", "objects"] {
        let root = match fs_safety::safe_join(storage.data_dir(), rel) {
            Ok(path) => path,
            Err(e) => {
                report.scan_errors.push(e.to_string());
                continue;
            }
        };
        if matches!(root.try_exists(), Ok(false)) {
            continue;
        }
        for entry in walkdir::WalkDir::new(root)
            .follow_root_links(false)
            .sort_by_file_name()
        {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    report.scan_errors.push(e.to_string());
                    continue;
                }
            };
            let path = entry.path();
            if !entry.file_type().is_file()
                || expected.contains(path)
                || path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
            {
                continue;
            }
            match entry.metadata() {
                Ok(meta) => report.dangling_files.push(DanglingBlobInfo {
                    path: path.display().to_string(),
                    logical_bytes: meta.len(),
                }),
                Err(e) => report.scan_errors.push(e.to_string()),
            }
        }
    }
    report.dangling_count = report.dangling_files.len();
    Ok(report)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuarantinedBlob {
    pub hash: String,
    pub actual: String,
    pub path: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasQuarantineResult {
    pub quarantined: Vec<QuarantinedBlob>,
    pub skipped_healthy: Vec<String>,
    pub errors: Vec<String>,
}

fn quarantine_one(
    db: &Database,
    storage: &CasStorage,
    hash: &str,
) -> AppResult<Option<QuarantinedBlob>> {
    let rel = blob_relative(hash)?;
    if !db.mod_exists(hash)? {
        return Err(AppError::NotFound(hash.into()));
    }
    let actual = match inspect_blob(storage, hash)? {
        None => return Ok(None),
        Some(CasBlobIssueKind::HashMismatch { actual, .. }) => actual,
        Some(_) => return Err(AppError::NotFound(hash.into())),
    };
    let root = storage.data_dir();
    let dir = fs_safety::safe_join(root, "quarantine")?;
    fs::create_dir_all(&dir)?;
    let timestamp = chrono::Utc::now().timestamp_micros();
    let dest = fs_safety::safe_join(root, &format!("quarantine/{hash}-{timestamp}.jar"))?;
    if dest.try_exists()? {
        return Err(AppError::Conflict(dest.display().to_string()));
    }
    fs::rename(fs_safety::safe_join(root, &rel)?, &dest)?;
    Ok(Some(QuarantinedBlob {
        hash: hash.into(),
        actual,
        path: dest.display().to_string(),
    }))
}

pub fn quarantine_corrupted_blobs(
    db: &Database,
    storage: &CasStorage,
    hashes: &[String],
) -> AppResult<CasQuarantineResult> {
    let _guard = storage.begin_maintenance()?;
    let mut result = CasQuarantineResult::default();
    for hash in hashes {
        match quarantine_one(db, storage, hash) {
            Ok(Some(blob)) => result.quarantined.push(blob),
            Ok(None) => result.skipped_healthy.push(hash.clone()),
            Err(e) => result.errors.push(format!("{hash}: {e}")),
        }
    }
    Ok(result)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairedBlob {
    pub hash: String,
    pub source: String,
    pub project_id: String,
    pub quarantined_path: Option<String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasRepairResult {
    pub repaired: Vec<RepairedBlob>,
    pub skipped_healthy: Vec<String>,
    pub errors: Vec<String>,
}

enum RestoreOutcome {
    Repaired(RepairedBlob),
    SkippedHealthy,
}

struct StageDir(std::path::PathBuf);

impl StageDir {
    fn create(root: &Path) -> AppResult<Self> {
        let dir = fs_safety::safe_join(
            root,
            &format!("downloads/cas-repair-{}", uuid::Uuid::new_v4()),
        )?;
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_and_restore_blob(
    job: &DownloadJob,
    download_client: &reqwest::Client,
    db: &Database,
    storage: &CasStorage,
    expected_sha256: &str,
    source_name: &str,
    project_id: &str,
    candidate: &TrustedRepairDownload,
    enforce_allowlist: bool,
) -> AppResult<RestoreOutcome> {
    if enforce_allowlist {
        marketplace::validate_url(&candidate.url)?;
    }
    marketplace::validate_filename(&candidate.file_name)?;
    if candidate.size > MAX_PACK_SINGLE_FILE_BYTES {
        return Err(AppError::InvalidInput(
            "文件大小超过 512 MiB 安全上限".into(),
        ));
    }

    let stage_dir = StageDir::create(storage.data_dir())?;
    let staged_file = stage_dir.path().join(&candidate.file_name);

    let spec = DownloadVerifySpec {
        sha512: candidate.sha512.clone(),
        sha1: candidate.sha1.clone(),
        md5: candidate.md5.clone(),
        expected_size: (candidate.size > 0).then_some(candidate.size),
        require_zip_magic: true,
    };
    let outcome = remote::scheduled_file(
        job,
        download_client,
        vec![candidate.url.clone()],
        &staged_file,
        &candidate.file_name,
        &spec,
        None,
    )
    .await?;

    if !outcome.sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(AppError::InvalidInput(format!(
            "下载文件的 SHA-256 与预期不符（期望 {expected_sha256}，实际 {}）",
            outcome.sha256
        )));
    }
    let (disk_sha256, _) = CasStorage::hash_file(&staged_file)?;
    if !disk_sha256.eq_ignore_ascii_case(expected_sha256) {
        return Err(AppError::InvalidInput(format!(
            "暂存文件的 SHA-256 与预期不符（期望 {expected_sha256}，实际 {disk_sha256}）"
        )));
    }

    // Acquire maintenance lock only during the short atomic quarantine + restore step.
    let _guard = storage.begin_maintenance()?;
    let quarantined_path = match inspect_blob(storage, expected_sha256)? {
        None => return Ok(RestoreOutcome::SkippedHealthy),
        Some(CasBlobIssueKind::Missing) => None,
        Some(CasBlobIssueKind::HashMismatch { .. }) => {
            quarantine_one(db, storage, expected_sha256)?.map(|q| q.path)
        }
        Some(CasBlobIssueKind::Unreadable { error }) => {
            return Err(AppError::InvalidInput(format!(
                "仓库目标路径不可读，无法自动覆盖：{error}"
            )));
        }
    };

    let mut file = fs::File::open(&staged_file)?;
    storage.store_blob_from_reader(&mut file, MAX_PACK_SINGLE_FILE_BYTES, Some(expected_sha256))?;
    storage.verify_blob(expected_sha256)?;

    Ok(RestoreOutcome::Repaired(RepairedBlob {
        hash: expected_sha256.to_owned(),
        source: source_name.to_owned(),
        project_id: project_id.to_owned(),
        quarantined_path,
    }))
}

/// Re-download missing or corrupted CAS blobs from trusted upstream sources (Modrinth / CurseForge).
/// Reuses `DownloadScheduler`, enforces trusted HTTPS host allowlists, verifies exact SHA-256
/// before writing to CAS, and quarantines any existing tampered file prior to replacement.
pub(crate) async fn repair_corrupted_blobs(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    hashes: &[String],
    cf_api_key: Option<&str>,
) -> AppResult<CasRepairResult> {
    let api_client = marketplace::scheduled_client(&job.scheduler)?;
    let download_client =
        remote::scoped_client(&job.scheduler, marketplace::market_redirects(), false)?;
    repair_corrupted_blobs_with_resolver(job, &download_client, db, storage, hashes, true, |src| {
        let api_client = api_client.clone();
        let src_name = src.source.clone();
        let pid = src.project_id.clone();
        let vid = src.version_id.clone();
        let fid = src.file_id.clone();
        let sha512 = src.sha512.clone();
        let cf_key = cf_api_key.map(str::to_owned);
        async move {
            marketplace::resolve_trusted_repair_download(
                &api_client,
                &src_name,
                &pid,
                vid.as_deref(),
                fid.as_deref(),
                sha512.as_deref(),
                cf_key.as_deref(),
            )
            .await
        }
    })
    .await
}

async fn repair_corrupted_blobs_with_resolver<F, Fut>(
    job: &DownloadJob,
    download_client: &reqwest::Client,
    db: &Database,
    storage: &CasStorage,
    hashes: &[String],
    enforce_allowlist: bool,
    mut resolve: F,
) -> AppResult<CasRepairResult>
where
    F: FnMut(&RepairSourceInfo) -> Fut,
    Fut: std::future::Future<Output = AppResult<TrustedRepairDownload>>,
{
    let mut result = CasRepairResult::default();
    let mut seen_hashes = HashSet::new();
    let unique_hashes: Vec<&String> = hashes
        .iter()
        .filter(|h| seen_hashes.insert(h.to_ascii_lowercase()))
        .collect();
    let total = unique_hashes.len();
    for (idx, hash) in unique_hashes.into_iter().enumerate() {
        job.task.wait_if_paused().await?;
        job.task.set_progress(
            idx,
            total.max(1),
            format!("正在修复模组文件 ({}/{total})", idx + 1),
            Some("repair".into()),
            None,
            None,
        );
        if let Err(e) = CasStorage::validate_hash(hash) {
            result.errors.push(format!("{hash}: {e}"));
            continue;
        }
        if !db.mod_exists(hash)? {
            result
                .errors
                .push(format!("{hash}: {}", AppError::NotFound(hash.into())));
            continue;
        }
        let issue_kind = {
            let _guard = storage
                .cas_lock
                .read()
                .map_err(|_| AppError::Other("仓库锁异常".into()))?;
            inspect_blob(storage, hash)
        };
        match issue_kind {
            Ok(None) => {
                result.skipped_healthy.push(hash.clone());
                continue;
            }
            Ok(Some(CasBlobIssueKind::Unreadable { error })) => {
                result.errors.push(format!("{hash}: 路径不可读：{error}"));
                continue;
            }
            Err(e) => {
                result.errors.push(format!("{hash}: {e}"));
                continue;
            }
            Ok(Some(CasBlobIssueKind::Missing | CasBlobIssueKind::HashMismatch { .. })) => {}
        }

        let mut candidates: Vec<RepairSourceInfo> = load_repair_sources(db, hash)?
            .into_iter()
            .filter(|s| s.can_redownload)
            .collect();
        // Prefer Modrinth (no API key required) before CurseForge.
        candidates.sort_by_key(|s| if s.source == "modrinth" { 0u8 } else { 1u8 });

        if candidates.is_empty() {
            result.errors.push(format!("{hash}: 无可信修复来源"));
            continue;
        }

        let mut source_errors = Vec::new();
        let mut resolved_outcome = None;
        for src in &candidates {
            job.task.wait_if_paused().await?;
            match resolve(src).await {
                Ok(download) => {
                    match download_and_restore_blob(
                        job,
                        download_client,
                        db,
                        storage,
                        hash,
                        &src.source,
                        &src.project_id,
                        &download,
                        enforce_allowlist,
                    )
                    .await
                    {
                        Ok(outcome) => {
                            resolved_outcome = Some(outcome);
                            break;
                        }
                        Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                        Err(e) => source_errors.push(format!("{}: {e}", src.source)),
                    }
                }
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(e) => source_errors.push(format!("{}: {e}", src.source)),
            }
        }

        match resolved_outcome {
            Some(RestoreOutcome::Repaired(blob)) => result.repaired.push(blob),
            Some(RestoreOutcome::SkippedHealthy) => result.skipped_healthy.push(hash.clone()),
            None => result
                .errors
                .push(format!("{hash}: {}", source_errors.join("；"))),
        }
    }
    Ok(result)
}

#[cfg(windows)]
fn link_count(path: &Path, _: &fs::Metadata) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let file = fs::File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle for the entire call, and info is writable.
    let success = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    (success != 0).then_some(u64::from(info.nNumberOfLinks))
}

#[cfg(unix)]
fn link_count(_: &Path, meta: &fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(meta.nlink())
}

#[cfg(not(any(unix, windows)))]
fn link_count(_: &Path, _: &fs::Metadata) -> Option<u64> {
    None
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GcOrphanMod {
    pub hash: String,
    pub logical_bytes: u64,
    pub link_count: Option<u64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasGcPreview {
    pub orphan_count: usize,
    pub logical_bytes: u64,
    pub estimated_reclaimable_bytes: u64,
    pub hardlinked_elsewhere_count: usize,
    pub protected_by_snapshots_count: usize,
    pub protected_by_rollbacks_count: usize,
    pub pending_retry_deletions: usize,
    pub orphans: Vec<GcOrphanMod>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CasGcResult {
    pub removed_mods: usize,
    pub deleted_blobs: usize,
    pub pending_retry_deletions: usize,
    pub errors: Vec<String>,
}

const RETRY_KEY: &str = "cas_gc_failed_deletions";

// Persist only hashes. Paths are derived from the current data root on every attempt.
fn retry_queue(db: &Database) -> AppResult<BTreeSet<String>> {
    match db.get_setting(RETRY_KEY)? {
        Some(json) => Ok(serde_json::from_str(&json)?),
        None => Ok(BTreeSet::new()),
    }
}

pub fn preview_cas_gc(db: &Database, storage: &CasStorage) -> AppResult<CasGcPreview> {
    let _guard = storage
        .cas_lock
        .read()
        .map_err(|_| AppError::Other("仓库锁异常".into()))?;
    let (snapshots, rollbacks) = db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(DISTINCT sm.mod_hash),
                    (SELECT COUNT(DISTINCT original_mod) FROM modpack_rollback_files)
             FROM preset_snapshot_mods sm",
            [],
            |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
        )?)
    })?;
    let mut hashes = db.find_orphan_mod_hashes()?;
    hashes.sort_unstable();
    let mut preview = CasGcPreview {
        orphan_count: hashes.len(),
        protected_by_snapshots_count: snapshots,
        protected_by_rollbacks_count: rollbacks,
        pending_retry_deletions: retry_queue(db)?.len(),
        ..Default::default()
    };
    for hash in hashes {
        let path = fs_safety::safe_join(storage.data_dir(), &blob_relative(&hash)?)?;
        let meta = regular_file(&path)?;
        let logical_bytes = meta.as_ref().map_or(0, fs::Metadata::len);
        let links = meta.as_ref().and_then(|meta| link_count(&path, meta));
        preview.logical_bytes += logical_bytes;
        // A missing or unknown link count never contributes to the estimate.
        if links == Some(1) {
            preview.estimated_reclaimable_bytes += logical_bytes;
        } else if links.is_some_and(|n| n > 1) {
            preview.hardlinked_elsewhere_count += 1;
        }
        preview.orphans.push(GcOrphanMod {
            hash,
            logical_bytes,
            link_count: links,
        });
    }
    Ok(preview)
}

pub fn execute_cas_gc(db: &Database, storage: &CasStorage) -> AppResult<CasGcResult> {
    let _guard = storage.begin_maintenance()?;
    let mut queue = retry_queue(db)?;
    // Same exclusions as delete_orphan_mods_atomic, with the cleanup journal
    // committed in the same transaction so even a crash leaves retryable work.
    let removed = db.with_conn(|conn| {
        let tx = conn.transaction()?;
        let hashes = {
            let mut stmt = tx.prepare(
                "DELETE FROM mods
                 WHERE hash NOT IN (SELECT mod_hash FROM preset_mods)
                   AND hash NOT IN (SELECT mod_hash FROM preset_snapshot_mods)
                   AND hash NOT IN (SELECT original_mod FROM modpack_rollback_files WHERE original_mod IS NOT NULL)
                 RETURNING hash"
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for hash in &hashes {
            CasStorage::validate_hash(hash)?;
            queue.insert(hash.clone());
        }
        if !hashes.is_empty() {
            tx.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [RETRY_KEY, &serde_json::to_string(&queue)?],
            )?;
        }
        tx.commit()?;
        Ok(hashes)
    })?;
    clean_files(db, storage, queue, &removed, removed.len())
}

pub fn retry_failed_gc_deletions(db: &Database, storage: &CasStorage) -> AppResult<CasGcResult> {
    let _guard = storage.begin_maintenance()?;
    let queue = retry_queue(db)?;
    let hashes = queue.iter().cloned().collect::<Vec<_>>();
    clean_files(db, storage, queue, &hashes, 0)
}

fn remove_file(storage: &CasStorage, rel: &str) -> AppResult<bool> {
    let path = fs_safety::safe_join(storage.data_dir(), rel)?;
    if regular_file(&path)?.is_none() {
        return Ok(false);
    }
    fs::remove_file(path)?;
    Ok(true)
}

fn clean_files(
    db: &Database,
    storage: &CasStorage,
    mut queue: BTreeSet<String>,
    hashes: &[String],
    removed_mods: usize,
) -> AppResult<CasGcResult> {
    let mut result = CasGcResult {
        removed_mods,
        ..Default::default()
    };
    for hash in hashes {
        // A failed deletion can outlive a subsequent re-import of the same hash.
        if !db.mod_exists(hash)? {
            let cleanup = (|| -> AppResult<()> {
                if remove_file(storage, &blob_relative(hash)?)? {
                    result.deleted_blobs += 1;
                }
                remove_file(storage, &format!("vault/icons/{hash}.png"))?;
                Ok(())
            })();
            if let Err(e) = cleanup {
                result.errors.push(format!("{hash}: {e}"));
                continue;
            }
        }
        queue.remove(hash);
    }
    if !hashes.is_empty() {
        db.set_setting(RETRY_KEY, Some(&serde_json::to_string(&queue)?))?;
    }
    result.pending_retry_deletions = queue.len();
    Ok(result)
}

pub fn get_preset_sync_mode(db: &Database, preset_id: &str) -> AppResult<String> {
    match db
        .get_setting(&format!("preset_sync_mode:{preset_id}"))?
        .as_deref()
    {
        Some("copy") => Ok("copy".into()),
        _ => Ok("hardlink".into()),
    }
}

pub fn set_preset_sync_mode(db: &Database, preset_id: &str, mode: &str) -> AppResult<String> {
    if !matches!(mode, "hardlink" | "copy") {
        return Err(AppError::InvalidInput(format!("无效的同步模式: {mode}")));
    }
    db.set_setting(&format!("preset_sync_mode:{preset_id}"), Some(mode))?;
    Ok(mode.into())
}

pub(super) fn is_isolated(path: &Path) -> bool {
    path.symlink_metadata()
        .ok()
        .filter(|m| m.is_file())
        .and_then(|m| link_count(path, &m))
        == Some(1)
}

// Keep partial copies out of the deployment journal's final destination.
pub(super) fn deploy_copy(storage: &CasStorage, hash: &str, dest: &Path) -> AppResult<()> {
    let blob = storage.verify_blob(hash)?;
    let tmp = dest.with_file_name(format!(".{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = fs::copy(blob, &tmp).and_then(|_| fs::rename(&tmp, dest)) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sync_engine::{apply_preset, import_jar_paths, preview_switch};
    use crate::models::CreatePresetInput;
    use std::path::PathBuf;

    fn setup() -> (tempfile::TempDir, Database, CasStorage) {
        let tmp = tempfile::tempdir().unwrap();
        let storage = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&storage.db_path()).unwrap();
        (tmp, db, storage)
    }

    fn preset(db: &Database, name: &str) -> String {
        db.create_preset(&CreatePresetInput {
            name: name.into(),
            description: String::new(),
            mc_version: String::new(),
            loader: "fabric".into(),
            accent_color: String::new(),
        })
        .unwrap()
        .id
    }

    fn add(
        db: &Database,
        storage: &CasStorage,
        name: &str,
        preset: Option<&str>,
    ) -> (String, PathBuf) {
        let src = storage.data_dir().join(format!("{name}.jar"));
        fs::write(&src, name).unwrap();
        let result = import_jar_paths(db, storage, &[src], preset, |_| {}).unwrap();
        assert!(result.failed_files.is_empty());
        let hash = CasStorage::hash_bytes(name.as_bytes());
        assert!(db.mod_exists(&hash).unwrap());
        let path = storage.verify_blob(&hash).unwrap();
        (hash, path)
    }

    fn read_only(db: &Database) {
        db.with_conn(|c| {
            c.execute_batch("PRAGMA query_only=ON")?;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn healthy_audit_is_read_only_and_finds_only_dangling_files() {
        let (_tmp, db, cas) = setup();
        let (_, path) = add(&db, &cas, "good", None);
        let (_, dangling) = cas.store_blob_from_bytes(b"untracked").unwrap();
        assert!(dangling);
        let incoming = cas.data_dir().join("vault/blobs/incoming.test.tmp");
        fs::write(&incoming, "temp").unwrap();
        let objects = cas.data_dir().join("objects");
        fs::create_dir(&objects).unwrap();
        fs::write(objects.join("old.jar"), "old").unwrap();
        let before = path.metadata().unwrap().modified().unwrap();
        read_only(&db);
        let report = audit_cas_integrity(&db, &cas).unwrap();
        assert_eq!((report.total_mods_checked, report.healthy_count), (1, 1));
        assert!(report.issues.is_empty() && report.scan_errors.is_empty());
        assert_eq!(report.dangling_count, 2);
        assert_eq!(
            report
                .dangling_files
                .iter()
                .map(|f| f.logical_bytes)
                .sum::<u64>(),
            12
        );
        assert!(report
            .dangling_files
            .iter()
            .all(|f| Path::new(&f.path).is_file()));
        assert_eq!(fs::read(incoming).unwrap(), b"temp");
        assert_eq!(path.metadata().unwrap().modified().unwrap(), before);
        assert_eq!(fs::read(path).unwrap(), b"good");
        assert!(!cas.data_dir().join("quarantine").exists());
    }

    #[test]
    fn mismatch_is_read_only_and_quarantine_rechecks_every_hash() {
        let (_tmp, db, cas) = setup();
        let a = preset(&db, "A");
        let b = preset(&db, "B");
        let (hash, path) = add(&db, &cas, "original", Some(&a));
        let (good, healthy) = add(&db, &cas, "good", None);
        db.add_library_mods_to_preset_batch(&b, std::slice::from_ref(&hash))
            .unwrap();
        db.set_preset_mods_enabled(&b, std::slice::from_ref(&hash), false)
            .unwrap();
        fs::write(&path, "tampered").unwrap();
        read_only(&db);
        let audit = audit_cas_integrity(&db, &cas).unwrap();
        assert_eq!(
            (
                audit.healthy_count,
                audit.corrupted_count,
                audit.missing_count
            ),
            (1, 1, 0)
        );
        assert_eq!(audit.issues.len(), 1);
        assert_eq!(audit.dangling_count, 0);
        let issue = &audit.issues[0];
        assert_eq!(
            issue.kind,
            CasBlobIssueKind::HashMismatch {
                expected: hash.clone(),
                actual: CasStorage::hash_bytes(b"tampered"),
            }
        );
        assert_eq!(issue.affected_presets.len(), 2);
        assert_eq!(issue.affected_presets[0].preset_id, a);
        assert!(issue.affected_presets[0].enabled);
        assert_eq!(issue.affected_presets[1].preset_name, "B");
        assert!(!issue.affected_presets[1].enabled);
        assert_eq!(fs::read(&path).unwrap(), b"tampered");
        assert!(!cas.data_dir().join("vault/corrupted").exists());
        fs::write(&path, "original").unwrap();
        let fixed = quarantine_corrupted_blobs(&db, &cas, std::slice::from_ref(&hash)).unwrap();
        assert_eq!(fixed.skipped_healthy, std::slice::from_ref(&hash));
        fs::write(&path, "tampered").unwrap();
        let result =
            quarantine_corrupted_blobs(&db, &cas, &[hash.clone(), good.clone(), "../bad".into()])
                .unwrap();
        assert_eq!(result.skipped_healthy, [good]);
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.quarantined.len(), 1);
        let dest = Path::new(&result.quarantined[0].path);
        assert_eq!(dest.parent().unwrap(), cas.data_dir().join("quarantine"));
        assert_eq!(fs::read(dest).unwrap(), b"tampered");
        assert!(healthy.exists() && !path.exists() && db.mod_exists(&hash).unwrap());
        assert!(cas.verify_blob(&hash).is_err());
    }

    #[test]
    fn missing_blob_has_preset_and_exact_repair_candidates() {
        let (_tmp, db, cas) = setup();
        let id = preset(&db, "profile");
        let (hash, path) = add(&db, &cas, "lost", Some(&id));
        let sha = CasStorage::sha512_file(&path).unwrap();
        db.upsert_mod_source(&hash, "modrinth", "project", "version")
            .unwrap();
        db.upsert_mod_source(&hash, "curseforge", "123", "456")
            .unwrap();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO mod_hashes(sha256,sha512) VALUES(?1,?2)",
                [&hash, &sha],
            )?;
            Ok(())
        })
        .unwrap();
        fs::remove_file(&path).unwrap();
        read_only(&db);
        let report = audit_cas_integrity(&db, &cas).unwrap();
        assert_eq!(report.missing_count, 1);
        let issue = &report.issues[0];
        assert_eq!(issue.kind, CasBlobIssueKind::Missing);
        assert_eq!(issue.affected_presets[0].preset_id, id);
        let sources = &issue.repair_sources;
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].file_id.as_deref(), Some("456"));
        assert_eq!(sources[1].project_id, "project");
        assert_eq!(sources[1].version_id.as_deref(), Some("version"));
        assert!(sources
            .iter()
            .all(|s| s.can_redownload && s.sha512.as_ref() == Some(&sha)));
        fs::create_dir(&path).unwrap();
        let report = audit_cas_integrity(&db, &cas).unwrap();
        assert!(matches!(
            report.issues[0].kind,
            CasBlobIssueKind::Unreadable { .. }
        ));
        assert_eq!(
            quarantine_corrupted_blobs(&db, &cas, &[hash])
                .unwrap()
                .errors
                .len(),
            1
        );
        assert!(path.is_dir());
    }

    #[test]
    fn gc_protects_snapshots_rollbacks_and_live_presets_and_counts_links() {
        let (_tmp, db, cas) = setup();
        let id = preset(&db, "active");
        let live = add(&db, &cas, "live", Some(&id));
        let snapshot = add(&db, &cas, "snapshot", None);
        let rollback = add(&db, &cas, "rollback", None);
        db.with_conn(|c| {
            c.execute("INSERT INTO preset_snapshots(id,preset_id,label,reason,created_at) VALUES('s',?1,'test','test','now')",[&id])?;
            c.execute("INSERT INTO preset_snapshot_mods(snapshot_id,mod_hash,file_name,enabled) VALUES('s',?1,'a.jar',0)",[&snapshot.0])?;
            c.execute("INSERT INTO modpack_rollbacks(snapshot_id,baseline,target_revision) VALUES('s','{}','r')",[])?;
            c.execute("INSERT INTO modpack_rollback_files(snapshot_id,rel_path,original_mod) VALUES('s','b.jar',?1),('s','c.jar',NULL)",[&rollback.0])?;
            Ok(())
        }).unwrap();
        let (linked, path) = add(&db, &cas, "linked", None);
        let (free, free_path) = add(&db, &cas, "free", None);
        let outside = cas.data_dir().join("external.jar");
        fs::hard_link(&path, &outside).unwrap();
        let preview = preview_cas_gc(&db, &cas).unwrap();
        assert_eq!(preview.orphan_count, 2);
        assert_eq!(preview.protected_by_snapshots_count, 1);
        assert_eq!(preview.protected_by_rollbacks_count, 1);
        assert_eq!(preview.logical_bytes, 10);
        assert_eq!(preview.estimated_reclaimable_bytes, 4);
        assert_eq!(preview.hardlinked_elsewhere_count, 1);
        assert!(path.exists() && free_path.exists());
        let pending = cas.reserve_install().unwrap();
        assert!(execute_cas_gc(&db, &cas).is_err());
        drop(pending);
        let result = execute_cas_gc(&db, &cas).unwrap();
        assert_eq!(
            (
                result.removed_mods,
                result.deleted_blobs,
                result.pending_retry_deletions
            ),
            (2, 2, 0)
        );
        assert_eq!(fs::read(outside).unwrap(), b"linked");
        assert!(!path.exists() && !free_path.exists());
        assert!(!db.mod_exists(&linked).unwrap() && !db.mod_exists(&free).unwrap());
        for (hash, path) in [live, snapshot, rollback] {
            assert!(path.exists() && db.mod_exists(&hash).unwrap());
        }
    }

    #[test]
    fn failure_to_journal_rolls_back_gc() {
        let (_tmp, db, cas) = setup();
        let (hash, path) = add(&db, &cas, "preserved", None);
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_journal BEFORE INSERT ON settings
                 WHEN NEW.key='cas_gc_failed_deletions'
                 BEGIN SELECT RAISE(ABORT,'journal failed'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(execute_cas_gc(&db, &cas).is_err());
        assert!(db.mod_exists(&hash).unwrap() && path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn locked_file_is_deleted_only_after_release() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_tmp, db, cas) = setup();
        let (_, path) = add(&db, &cas, "held", None);
        // Allow reads, but prevent Windows from unlinking the open file.
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        assert_eq!(
            execute_cas_gc(&db, &cas).unwrap().pending_retry_deletions,
            1
        );
        assert!(path.exists());
        drop(handle);
        let result = retry_failed_gc_deletions(&db, &cas).unwrap();
        assert_eq!(
            (result.deleted_blobs, result.pending_retry_deletions),
            (1, 0)
        );
        assert!(!path.exists());
    }

    #[test]
    fn retry_survives_reopen_and_skips_reimported_hashes() {
        let (_tmp, db, cas) = setup();
        let (hash, path) = add(&db, &cas, "locked", None);
        let (again, other) = add(&db, &cas, "again", None);
        for file in [&path, &other] {
            fs::remove_file(file).unwrap();
            fs::create_dir(file).unwrap();
        }
        let result = execute_cas_gc(&db, &cas).unwrap();
        assert_eq!(result.errors.len(), 2);
        assert!(!db.mod_exists(&hash).unwrap());
        drop(db);
        let db = Database::open(&cas.db_path()).unwrap();
        assert_eq!(
            preview_cas_gc(&db, &cas).unwrap().pending_retry_deletions,
            2
        );
        assert!(retry_queue(&db).unwrap().contains(&again));
        assert_eq!(
            retry_failed_gc_deletions(&db, &cas)
                .unwrap()
                .pending_retry_deletions,
            2
        );
        fs::remove_dir(&path).unwrap();
        fs::write(&path, "locked").unwrap();
        fs::remove_dir(&other).unwrap();
        add(&db, &cas, "again", None);
        let result = retry_failed_gc_deletions(&db, &cas).unwrap();
        assert_eq!(
            (result.deleted_blobs, result.pending_retry_deletions),
            (1, 0)
        );
        assert!(retry_queue(&db).unwrap().is_empty());
        assert!(!path.exists() && other.exists());
    }

    #[test]
    fn copy_switch_breaks_matching_hardlink_and_leaves_other_presets_unchanged() {
        let (_tmp, db, cas) = setup();
        let a = preset(&db, "A");
        let b = preset(&db, "B");
        let (_, blob) = add(&db, &cas, "shared", Some(&a));
        let dir = cas.data_dir().join("mods");
        let dest = dir.join("shared.jar");
        assert_eq!(get_preset_sync_mode(&db, &a).unwrap(), "hardlink");
        apply_preset(&db, &cas, &a, &dir, "omit").unwrap();
        assert_eq!(link_count(&blob, &blob.metadata().unwrap()), Some(2));
        set_preset_sync_mode(&db, &a, "copy").unwrap();
        assert!(set_preset_sync_mode(&db, &a, "symlink").is_err());
        assert_eq!(get_preset_sync_mode(&db, &a).unwrap(), "copy");
        assert_eq!(get_preset_sync_mode(&db, &b).unwrap(), "hardlink");
        assert!(!preview_switch(&db, &a, &dir, "omit").unwrap().is_in_sync);
        apply_preset(&db, &cas, &a, &dir, "omit").unwrap();
        assert!(preview_switch(&db, &a, &dir, "omit").unwrap().is_in_sync);
        assert!(is_isolated(&dest));
        fs::write(&dest, "changed").unwrap();
        assert_eq!(fs::read(&blob).unwrap(), b"shared");
        set_preset_sync_mode(&db, &a, "hardlink").unwrap();
        apply_preset(&db, &cas, &a, &dir, "omit").unwrap();
        fs::write(dest, "linked").unwrap();
        assert_eq!(fs::read(blob).unwrap(), b"linked");
    }

    fn make_valid_jar_bytes(marker: &str) -> Vec<u8> {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("META-INF/MANIFEST.MF", options).unwrap();
            zip.write_all(format!("Manifest-Version: 1.0\r\nX-Marker: {marker}\r\n").as_bytes())
                .unwrap();
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn add_jar(
        db: &Database,
        storage: &CasStorage,
        name: &str,
        bytes: &[u8],
        preset: Option<&str>,
    ) -> (String, PathBuf) {
        let src = storage.data_dir().join(format!("{name}.jar"));
        fs::write(&src, bytes).unwrap();
        let result = import_jar_paths(db, storage, &[src], preset, |_| {}).unwrap();
        assert!(result.failed_files.is_empty());
        let hash = CasStorage::hash_bytes(bytes);
        assert!(db.mod_exists(&hash).unwrap());
        let path = storage.verify_blob(&hash).unwrap();
        (hash, path)
    }

    fn spawn_fixture_server(
        body: Vec<u8>,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_clone = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/java-archive\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/repair-mod.jar"), hits)
    }

    #[test]
    fn repair_rejects_untrusted_download_url_allowlist() {
        let (_tmp, db, cas) = setup();
        let jar_bytes = make_valid_jar_bytes("allowlist");
        let (hash, path) = add_jar(&db, &cas, "allowlist", &jar_bytes, None);
        db.upsert_mod_source(&hash, "modrinth", "proj-1", "ver-1")
            .unwrap();
        fs::remove_file(&path).unwrap();

        let job = DownloadJob::test(cas.data_dir());
        let client = reqwest::Client::new();
        let result = tauri::async_runtime::block_on(repair_corrupted_blobs_with_resolver(
            &job,
            &client,
            &db,
            &cas,
            std::slice::from_ref(&hash),
            true, // Enforce production allowlist
            |_| async {
                Ok(TrustedRepairDownload {
                    url: "https://evil.example.com/mod.jar".into(),
                    file_name: "allowlist.jar".into(),
                    size: 128,
                    sha512: None,
                    sha1: None,
                    md5: None,
                })
            },
        ))
        .unwrap();

        assert!(result.repaired.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert!(!path.exists());
    }

    #[test]
    fn repair_rejects_sha256_mismatch_without_touching_cas() {
        let (_tmp, db, cas) = setup();
        let original = make_valid_jar_bytes("original-v1");
        let wrong = make_valid_jar_bytes("wrong-payload-v2");
        let (hash, path) = add_jar(&db, &cas, "mismatch", &original, None);
        db.upsert_mod_source(&hash, "modrinth", "proj-2", "ver-2")
            .unwrap();
        fs::remove_file(&path).unwrap();

        let (url, hits) = spawn_fixture_server(wrong.clone());
        let job = DownloadJob::test_with_loopback(cas.data_dir());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let wrong_size = wrong.len() as u64;
        let result = tauri::async_runtime::block_on(repair_corrupted_blobs_with_resolver(
            &job,
            &client,
            &db,
            &cas,
            std::slice::from_ref(&hash),
            false,
            move |_| {
                let url = url.clone();
                async move {
                    Ok(TrustedRepairDownload {
                        url,
                        file_name: "mismatch.jar".into(),
                        size: wrong_size,
                        sha512: None,
                        sha1: None,
                        md5: None,
                    })
                }
            },
        ))
        .unwrap();

        assert!(
            hits.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "expected server hit, errors={:?}",
            result.errors
        );
        assert!(result.repaired.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].contains("SHA-256"));
        assert!(!path.exists());
    }

    #[test]
    fn repair_restores_missing_and_quarantines_corrupted_and_skips_healthy() {
        let (_tmp, db, cas) = setup();
        let missing_bytes = make_valid_jar_bytes("missing-mod");
        let tampered_bytes = make_valid_jar_bytes("tampered-mod");
        let healthy_bytes = make_valid_jar_bytes("healthy-mod");
        let no_src_bytes = make_valid_jar_bytes("no-src-mod");

        let (missing_hash, missing_path) = add_jar(&db, &cas, "missing", &missing_bytes, None);
        let (tampered_hash, tampered_path) = add_jar(&db, &cas, "tampered", &tampered_bytes, None);
        let (healthy_hash, healthy_path) = add_jar(&db, &cas, "healthy", &healthy_bytes, None);
        let (no_src_hash, no_src_path) = add_jar(&db, &cas, "nosrc", &no_src_bytes, None);

        db.upsert_mod_source(&missing_hash, "modrinth", "proj-missing", "ver-missing")
            .unwrap();
        db.upsert_mod_source(&tampered_hash, "modrinth", "proj-tampered", "ver-tampered")
            .unwrap();
        db.upsert_mod_source(&healthy_hash, "modrinth", "proj-healthy", "ver-healthy")
            .unwrap();

        // Simulate quarantined/missing, in-place corrupted, and unrepairable missing blobs
        fs::remove_file(&missing_path).unwrap();
        fs::write(&tampered_path, b"corrupted-bytes").unwrap();
        fs::remove_file(&no_src_path).unwrap();

        let (missing_url, _) = spawn_fixture_server(missing_bytes.clone());
        let (tampered_url, _) = spawn_fixture_server(tampered_bytes.clone());
        let (healthy_url, healthy_hits) = spawn_fixture_server(healthy_bytes.clone());

        let job = DownloadJob::test_with_loopback(cas.data_dir());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let missing_len = missing_bytes.len() as u64;
        let tampered_len = tampered_bytes.len() as u64;
        let healthy_len = healthy_bytes.len() as u64;

        let result = tauri::async_runtime::block_on(repair_corrupted_blobs_with_resolver(
            &job,
            &client,
            &db,
            &cas,
            &[
                missing_hash.clone(),
                missing_hash.clone(), // duplicate input must be deduplicated cleanly
                tampered_hash.clone(),
                healthy_hash.clone(),
                no_src_hash.clone(),
            ],
            false,
            move |src| {
                let (url, file_name, size) = match src.project_id.as_str() {
                    "proj-missing" => (missing_url.clone(), "missing.jar", missing_len),
                    "proj-tampered" => (tampered_url.clone(), "tampered.jar", tampered_len),
                    _ => (healthy_url.clone(), "healthy.jar", healthy_len),
                };
                async move {
                    Ok(TrustedRepairDownload {
                        url,
                        file_name: file_name.into(),
                        size,
                        sha512: None,
                        sha1: None,
                        md5: None,
                    })
                }
            },
        ))
        .unwrap();

        // Healthy blob must not trigger any network request
        assert_eq!(healthy_hits.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(result.skipped_healthy, vec![healthy_hash.clone()]);
        assert_eq!(result.repaired.len(), 2);
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].contains(&no_src_hash));

        // Missing blob restored cleanly without quarantine artifact
        let rep_missing = result
            .repaired
            .iter()
            .find(|r| r.hash == missing_hash)
            .unwrap();
        assert!(rep_missing.quarantined_path.is_none());
        assert_eq!(fs::read(&missing_path).unwrap(), missing_bytes);

        // Corrupted in-place blob quarantined first AND restored with exact verified bytes
        let rep_tampered = result
            .repaired
            .iter()
            .find(|r| r.hash == tampered_hash)
            .unwrap();
        let q_path = Path::new(rep_tampered.quarantined_path.as_deref().unwrap());
        assert_eq!(fs::read(q_path).unwrap(), b"corrupted-bytes");
        assert_eq!(fs::read(&tampered_path).unwrap(), tampered_bytes);
        assert_eq!(fs::read(&healthy_path).unwrap(), healthy_bytes);

        // Audit confirms all 3 tracked-source mods are now healthy; only no_src remains missing
        let audit = audit_cas_integrity(&db, &cas).unwrap();
        assert_eq!(audit.healthy_count, 3);
        assert_eq!(audit.corrupted_count, 0);
        assert_eq!(audit.missing_count, 1);
    }
}
