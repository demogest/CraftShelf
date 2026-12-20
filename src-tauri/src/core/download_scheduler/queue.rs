use super::{
    is_sensitive_url, redact_url, redact_urls_in_message, DownloadError, DownloadErrorKind,
    DownloadRequest, ExpectedHash,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Persistent failure record exposed to the UI for inspection and batch retry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedDownloadRecord {
    pub id: String,
    pub url: String,
    pub dest_path: PathBuf,
    pub label: String,
    pub expected_size: Option<u64>,
    pub expected_hash: Option<ExpectedHash>,
    pub error_kind: DownloadErrorKind,
    pub error_message: String,
    pub status_code: Option<u16>,
    pub retryable: bool,
    pub attempts: u32,
    pub failed_at: String,
}

impl FailedDownloadRecord {
    pub fn to_request(&self) -> DownloadRequest {
        DownloadRequest {
            id: self.id.clone(),
            url: self.url.clone(),
            dest_path: self.dest_path.clone(),
            expected_size: self.expected_size,
            expected_hash: self.expected_hash.clone(),
            label: self.label.clone(),
            ..Default::default()
        }
    }
}

/// Deduplicated in-memory queue of failed downloads awaiting user or automatic retry.
///
/// Exposed `FailedDownloadRecord` entries always contain redacted URLs and error messages,
/// while the original `DownloadRequest` is kept privately for faithful batch retries.
#[derive(Default)]
pub struct FailedDownloadQueue {
    records: HashMap<String, FailedDownloadRecord>,
    requests: HashMap<String, DownloadRequest>,
    order: VecDeque<String>,
}

impl std::fmt::Debug for FailedDownloadQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FailedDownloadQueue")
            .field("records", &self.records)
            .field("order", &self.order)
            .finish()
    }
}

impl FailedDownloadQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or updates a failure record keyed by `request.id`.
    /// Stored display fields (`url`, `error_message`) are redacted automatically.
    pub fn record_failure(
        &mut self,
        request: &DownloadRequest,
        error: &DownloadError,
        attempts: u32,
    ) {
        let record = FailedDownloadRecord {
            id: request.id.clone(),
            url: redact_url(&request.url),
            dest_path: request.dest_path.clone(),
            label: request.label.clone(),
            expected_size: request.expected_size,
            expected_hash: request.expected_hash.clone(),
            error_kind: error.kind,
            error_message: redact_urls_in_message(&error.message),
            status_code: error.status_code,
            retryable: error.retryable,
            attempts,
            failed_at: Utc::now().to_rfc3339(),
        };
        if !self.records.contains_key(&request.id) {
            self.order.push_back(request.id.clone());
        }
        self.records.insert(request.id.clone(), record);
        self.requests.insert(request.id.clone(), request.clone());
    }

    pub(super) fn request(&self, id: &str) -> Option<DownloadRequest> {
        self.requests.get(id).cloned()
    }

    pub fn remove(&mut self, id: &str) -> Option<FailedDownloadRecord> {
        self.requests.remove(id);
        let removed = self.records.remove(id);
        if removed.is_some() {
            self.order.retain(|existing| existing != id);
        }
        removed
    }

    pub fn clear(&mut self) {
        self.records.clear();
        self.requests.clear();
        self.order.clear();
    }

    pub fn list(&self) -> Vec<FailedDownloadRecord> {
        self.order
            .iter()
            .filter_map(|id| self.records.get(id).cloned())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Drains only records marked `retryable`, leaving non-retryable records intact.
    pub fn take_retryable(&mut self) -> Vec<FailedDownloadRecord> {
        let mut drained = Vec::new();
        let mut remaining = VecDeque::new();
        while let Some(id) = self.order.pop_front() {
            if let Some(rec) = self.records.get(&id) {
                if rec.retryable {
                    self.requests.remove(&id);
                    if let Some(owned) = self.records.remove(&id) {
                        drained.push(owned);
                    }
                } else {
                    remaining.push_back(id);
                }
            }
        }
        self.order = remaining;
        drained
    }

    /// Drains all records regardless of retryability.
    pub fn take_all(&mut self) -> Vec<FailedDownloadRecord> {
        let mut drained = Vec::new();
        while let Some(id) = self.order.pop_front() {
            self.requests.remove(&id);
            if let Some(owned) = self.records.remove(&id) {
                drained.push(owned);
            }
        }
        drained
    }

    pub(super) fn take_retryable_requests(&mut self) -> Vec<DownloadRequest> {
        let mut drained = Vec::new();
        let mut remaining = VecDeque::new();
        while let Some(id) = self.order.pop_front() {
            if let Some(rec) = self.records.get(&id) {
                if rec.retryable {
                    self.records.remove(&id);
                    if let Some(req) = self.requests.remove(&id) {
                        drained.push(req);
                    }
                } else {
                    remaining.push_back(id);
                }
            }
        }
        self.order = remaining;
        drained
    }

    pub(super) fn take_all_requests(&mut self) -> Vec<DownloadRequest> {
        let mut drained = Vec::new();
        while let Some(id) = self.order.pop_front() {
            self.records.remove(&id);
            if let Some(req) = self.requests.remove(&id) {
                drained.push(req);
            }
        }
        drained
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PartMeta {
    pub(super) url: String,
    pub(super) etag: Option<String>,
    pub(super) last_modified: Option<String>,
    pub(super) total_size: Option<u64>,
}

pub(super) fn part_path_for(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

pub(super) fn meta_path_for(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part.meta");
    dest.with_file_name(name)
}

pub(super) fn cleanup_partial_files(part_path: &Path, meta_path: &Path) {
    let _ = fs::remove_file(part_path);
    let _ = fs::remove_file(meta_path);
}

pub(super) fn read_part_meta(meta_path: &Path) -> Option<PartMeta> {
    let bytes = fs::read(meta_path).ok()?;
    let meta: PartMeta = serde_json::from_slice(&bytes).ok()?;
    (!is_sensitive_url(&meta.url)).then_some(meta)
}

pub(super) fn write_part_meta(meta_path: &Path, meta: &PartMeta) {
    if is_sensitive_url(&meta.url) || write_json(meta_path, meta).is_err() {
        let _ = fs::remove_file(meta_path);
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    let tmp = path.with_file_name(format!(".resume-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = File::create_new(&tmp)?;
        serde_json::to_writer(&mut file, value)?;
        file.sync_data()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub const DEFAULT_RESUME_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn expired(path: &Path, max_age: Duration) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age >= max_age)
}

/// Sweep a download staging directory without following links or removing
/// files belonging to live transfers. Return the number of files removed.
pub fn cleanup_expired_resume_artifacts(dir: &Path, max_age: Duration) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(base) = name
            .strip_suffix(".part.meta")
            .or_else(|| name.strip_suffix(".part"))
            .or_else(|| name.strip_suffix(".meta"))
        else {
            continue;
        };
        let dest = dir.join(base);
        if super::with_inactive_target(&dest, || {
            expired(&path, max_age) && fs::remove_file(&path).is_ok()
        }) == Some(true)
        {
            count += 1;
        }
    }
    count
}

/// Only allowlisted fields enter the manifest. In particular labels, IDs,
/// mirrors and custom headers never cross this boundary.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeRecord {
    pub dest_path: PathBuf,
    pub url: String,
    pub expected_hash: Option<ExpectedHash>,
    pub expected_size: Option<u64>,
    pub verify_zip: bool,
}

#[derive(Clone, Debug)]
pub struct ResumeStore {
    manifest: PathBuf,
}
static MANIFEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl ResumeStore {
    pub fn new(dir: &Path) -> Self {
        Self {
            manifest: dir.join("download-resume.json"),
        }
    }

    pub fn global() -> Option<Self> {
        // Unit tests opt in with a temporary directory.
        if cfg!(test) {
            return None;
        }
        dirs::cache_dir().map(|dir| Self::new(&dir.join("CraftShelf")))
    }

    /// Prune stale entries on load. The manifest is never an authority to
    /// delete arbitrary files. Physical cleanup is scoped to a caller's dir.
    pub fn list(&self) -> Vec<ResumeRecord> {
        self.update(None, None)
    }

    pub(super) fn track(&self, request: &DownloadRequest) {
        self.update(Some(&request.dest_path), Some(request));
    }

    pub(super) fn forget(&self, dest: &Path) {
        self.update(Some(dest), None);
    }

    fn update(&self, dest: Option<&Path>, request: Option<&DownloadRequest>) -> Vec<ResumeRecord> {
        let _lock = MANIFEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut records: Vec<ResumeRecord> = fs::read(&self.manifest)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let old_len = records.len();
        let key = dest.map(super::normalize_target_path);
        records.retain(|record| {
            if is_sensitive_url(&record.url) || key.as_ref() == Some(&record.dest_path) {
                return false;
            }
            let part = part_path_for(&record.dest_path);
            part.is_file()
                && !expired(&part, DEFAULT_RESUME_TTL)
                && read_part_meta(&meta_path_for(&record.dest_path))
                    .is_some_and(|meta| meta.url == record.url)
        });
        let mut changed = records.len() != old_len;
        if let (Some(dest_path), Some(req)) = (key, request) {
            if req.headers.is_empty() && !is_sensitive_url(&req.url) {
                records.push(ResumeRecord {
                    dest_path,
                    url: req.url.clone(),
                    expected_hash: req.expected_hash.clone(),
                    expected_size: req.expected_size,
                    verify_zip: req.verify_zip,
                });
                changed = true;
            }
        }
        if changed {
            if records.is_empty() {
                let _ = fs::remove_file(&self.manifest);
            } else if let Some(dir) = self.manifest.parent() {
                if fs::create_dir_all(dir).is_ok() {
                    let _ = write_json(&self.manifest, &records);
                }
            }
        }
        records
    }
}

/// Drop runs on early errors, cancellation and abandoned futures too.
pub(super) struct PartialGuard<'a> {
    pub(super) store: Option<&'a ResumeStore>,
    pub(super) dest: &'a Path,
    pub(super) resumable: bool,
}

impl Drop for PartialGuard<'_> {
    fn drop(&mut self) {
        let part = part_path_for(self.dest);
        let meta = meta_path_for(self.dest);
        if !self.resumable || !part.is_file() || !meta.is_file() {
            cleanup_partial_files(&part, &meta);
            if let Some(store) = self.store {
                store.forget(self.dest);
            }
        }
    }
}

pub(super) fn expired_part(path: &Path) -> bool {
    expired(path, DEFAULT_RESUME_TTL)
}
