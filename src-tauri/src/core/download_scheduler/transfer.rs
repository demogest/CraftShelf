use super::*;
use futures_util::StreamExt;
use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Describes a single resumable download task.
#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    pub id: String,
    pub url: String,
    pub dest_path: PathBuf,
    pub expected_size: Option<u64>,
    pub expected_hash: Option<ExpectedHash>,
    pub label: String,
    #[serde(default)]
    pub verify_zip: bool,
    /// Accept from callers but never serialize credentials into logs or caches.
    #[serde(default, skip_serializing)]
    pub headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mirror_urls: Vec<String>,
}

impl std::fmt::Debug for DownloadRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DownloadRequest")
            .field("url", &redact_url(&self.url))
            .field("dest_path", &self.dest_path)
            .field("expected_size", &self.expected_size)
            .field("verify_zip", &self.verify_zip)
            .finish_non_exhaustive()
    }
}

/// Outcome returned after a download finishes and passes all integrity checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadOutcome {
    pub dest_path: PathBuf,
    pub bytes_written: u64,
    pub resumed_from: u64,
    pub fell_back_to_full: bool,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub md5: String,
    pub sha256: String,
    pub sha512: String,
    pub etag: Option<String>,
}

fn has_non_identity_content_encoding(headers: &reqwest::header::HeaderMap) -> bool {
    headers.get_all(CONTENT_ENCODING).iter().any(|value| {
        let Ok(raw) = value.to_str() else {
            return true;
        };
        let trimmed = raw.trim();
        !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("identity")
    })
}

/// Returns `Some(etag)` only for strong ETags; weak ETags (`W/...`) are ignored per RFC 9110 §13.1.5.
fn parse_strong_etag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let opaque = trimmed.strip_prefix('"')?.strip_suffix('"')?;
    opaque
        .bytes()
        .all(|byte| matches!(byte, 0x21 | 0x23..=0x7e))
        .then(|| trimmed.to_owned())
}

fn parse_strict_u64(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse().ok()
}

/// Parses an HTTP `Content-Range` header of the form `bytes START-END/TOTAL` or `bytes START-END/*`.
///
/// Returns `Some((start, end, total))` when valid and `start <= end`.
pub fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = trimmed.strip_prefix("bytes ")?;
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let start = parse_strict_u64(start_str)?;
    let end = parse_strict_u64(end_str)?;
    if start > end {
        return None;
    }
    let total = match total_part.trim() {
        "*" => None,
        value => {
            let parsed = parse_strict_u64(value)?;
            if parsed <= end {
                return None;
            }
            Some(parsed)
        }
    };
    Some((start, end, total))
}

#[derive(Default)]
struct Digests {
    sha1: Sha1Hasher,
    md5: Md5Hasher,
    sha256: Sha256,
    sha512: Sha512,
    bytes: u64,
}

impl Digests {
    fn update(&mut self, buf: &[u8]) {
        self.sha1.update(buf);
        self.md5.update(buf);
        self.sha256.update(buf);
        self.sha512.update(buf);
        self.bytes += buf.len() as u64;
    }

    async fn from_file(path: &Path, control: Control<'_>) -> Result<Self, DownloadError> {
        let mut hashes = Self::default();
        let mut file = File::open(path)
            .map_err(|e| DownloadError::disk_io(format!("读取断点缓存文件失败: {e}")))?;
        let mut buf = vec![0; 64 * 1024];
        loop {
            control.wait_running().await?;
            let n = file
                .read(&mut buf)
                .map_err(|e| DownloadError::disk_io(format!("读取断点缓存文件失败: {e}")))?;
            if n == 0 {
                return Ok(hashes);
            }
            hashes.update(&buf[..n]);
        }
    }

    /// Shared by full, resumed, and already-complete (416) responses.
    fn verify(
        self,
        request: &DownloadRequest,
        resumed_from: u64,
        fell_back_to_full: bool,
        etag: Option<String>,
    ) -> DownloadResult {
        let outcome = DownloadOutcome {
            dest_path: request.dest_path.clone(),
            bytes_written: self.bytes,
            resumed_from,
            fell_back_to_full,
            sha1: hex::encode(self.sha1.finalize()),
            md5: hex::encode(self.md5.finalize()),
            sha256: hex::encode(self.sha256.finalize()),
            sha512: hex::encode(self.sha512.finalize()),
            etag,
        };
        if request.expected_size.is_some_and(|size| size != self.bytes) {
            return Err(DownloadError::hash_mismatch("下载体积不匹配"));
        }
        if let Some(hash) = &request.expected_hash {
            if !hash.matches_all(
                &outcome.sha1,
                &outcome.md5,
                &outcome.sha256,
                &outcome.sha512,
            ) {
                return Err(DownloadError::hash_mismatch(format!(
                    "{} {} 校验失败",
                    request.label,
                    hash.label()
                )));
            }
        }
        if request.verify_zip {
            let file = File::open(part_path_for(&request.dest_path))
                .map_err(|e| DownloadError::disk_io(format!("读取 ZIP 失败: {e}")))?;
            zip::ZipArchive::new(file)
                .map_err(|_| DownloadError::hash_mismatch("ZIP 文件校验失败"))?;
        }
        Ok(outcome)
    }
}

pub(super) fn finalize_part_file(
    part_path: &Path,
    meta_path: &Path,
    dest_path: &Path,
) -> Result<(), DownloadError> {
    // The staging file is a sibling of the destination. If the filesystem
    // cannot atomically replace it, leave the old destination untouched.
    fs::rename(part_path, dest_path)
        .map_err(|err| DownloadError::disk_io(format!("提交下载文件失败: {err}")))?;
    let _ = fs::remove_file(meta_path);
    Ok(())
}

/// Downloads `request.url` to `request.dest_path` using strict HTTPS-only URL validation,
/// optional HTTP `Range` / `If-Range` resumption, automatic `200 OK` fallback, `416`
/// verified-or-restart recovery, optional token-bucket throttling, cancellation support,
/// and strict size + hash verification.
pub async fn download_with_resume(
    client: &Client,
    request: &DownloadRequest,
    enable_resume: bool,
    rate_limiter: Option<&RateLimiter>,
    cancel: &AtomicBool,
    on_progress: Option<&(dyn Fn(u64, Option<u64>) + Send + Sync)>,
) -> Result<DownloadOutcome, DownloadError> {
    download_with_resume_with_options(
        client,
        request,
        enable_resume,
        rate_limiter,
        cancel,
        on_progress,
        false,
    )
    .await
}

/// Same as [`download_with_resume`] with an explicit `allow_http_loopback` opt-in for local tests.
pub async fn download_with_resume_with_options(
    client: &Client,
    request: &DownloadRequest,
    enable_resume: bool,
    rate_limiter: Option<&RateLimiter>,
    cancel: &AtomicBool,
    on_progress: Option<&(dyn Fn(u64, Option<u64>) + Send + Sync)>,
    allow_http_loopback: bool,
) -> Result<DownloadOutcome, DownloadError> {
    let control = Control {
        cancel,
        pause: None,
    };
    let _target = control.lock(&request.dest_path).await?;
    let store = ResumeStore::global();
    let policy = DownloadPolicy::default();
    let options = TransferOptions {
        enable_resume,
        rate_limiter,
        control,
        on_progress,
        allow_http_loopback,
        store: store.as_ref(),
        policy: &policy,
        // Preserve the standalone API's explicit HashMismatch on a downgrade.
        recover_etag_downgrade: false,
    };
    control
        .until_pause(execute_download(client, request, options))
        .await?
        .expect("no pause flag")
}

pub(super) struct TransferOptions<'a> {
    pub(super) enable_resume: bool,
    pub(super) rate_limiter: Option<&'a RateLimiter>,
    pub(super) control: Control<'a>,
    pub(super) on_progress: Option<&'a ProgressCallback<'a>>,
    pub(super) allow_http_loopback: bool,
    pub(super) store: Option<&'a ResumeStore>,
    pub(super) policy: &'a DownloadPolicy,
    pub(super) recover_etag_downgrade: bool,
}

// Caller holds the destination guard throughout this attempt.
pub(super) async fn execute_download(
    client: &Client,
    request: &DownloadRequest,
    options: TransferOptions<'_>,
) -> DownloadResult {
    let TransferOptions {
        enable_resume,
        rate_limiter,
        control,
        on_progress,
        allow_http_loopback,
        store,
        policy,
        recover_etag_downgrade,
    } = options;
    let cancel = control.cancel;
    control.check()?;
    let parsed_url = Url::parse(&request.url).map_err(|e| {
        DownloadError::from_http_status(
            400,
            format!("下载地址无效: {}", redact_urls_in_message(&e.to_string())),
        )
    })?;
    validate_download_url(&parsed_url, allow_http_loopback)?;

    if let Some(parent) = request.dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| DownloadError::disk_io(format!("创建下载目录失败: {e}")))?;
        }
    }

    let part_path = part_path_for(&request.dest_path);
    let meta_path = meta_path_for(&request.dest_path);

    let scoped_client;
    let client = if request.headers.is_empty() {
        client
    } else {
        scoped_client = policy.build_scoped_client("CraftShelf", allow_http_loopback, true)?;
        &scoped_client
    };
    let enable_resume =
        enable_resume && request.headers.is_empty() && !is_sensitive_url(&request.url);
    let mut guard = PartialGuard {
        dest: &request.dest_path,
        store,
        resumable: enable_resume,
    };
    let mut allow_resume = enable_resume && !expired_part(&part_path) && !expired_part(&meta_path);
    let mut restarted = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::cancelled("下载已取消"));
        }

        let mut existing_size = 0u64;
        let mut if_range_validator: Option<String> = None;
        let mut saved_total = None;
        let mut saved_etag: Option<String> = None;
        let mut saved_last_modified: Option<String> = None;

        if allow_resume && fs::symlink_metadata(&part_path).is_ok_and(|m| m.is_file()) {
            // Missing or corrupted `.part.meta` is always treated as invalid and discarded.
            let meta = read_part_meta(&meta_path);
            let Some(m) = meta else {
                cleanup_partial_files(&part_path, &meta_path);
                allow_resume = false;
                continue;
            };
            let url_matches = m.url == request.url;
            let meta_size_matches = match (request.expected_size, m.total_size) {
                (Some(exp), Some(mt)) => exp == mt,
                _ => true,
            };
            if url_matches && meta_size_matches {
                let on_disk_size = fs::metadata(&part_path).map(|md| md.len()).unwrap_or(0);
                let exceeds_expected = request.expected_size.is_some_and(|exp| on_disk_size > exp);
                let exceeds_meta = m.total_size.is_some_and(|ts| on_disk_size > ts);
                if on_disk_size == 0 || exceeds_expected || exceeds_meta {
                    cleanup_partial_files(&part_path, &meta_path);
                } else {
                    saved_total = m.total_size;
                    existing_size = on_disk_size;
                    if m.etag.is_some()
                        && m.etag.as_deref().and_then(parse_strong_etag).is_none()
                        && request.expected_hash.is_none()
                    {
                        restarted = true;
                        allow_resume = false;
                        continue;
                    }
                    saved_etag = m.etag.as_deref().and_then(parse_strong_etag);
                    saved_last_modified = m
                        .last_modified
                        .map(|v| v.trim().to_owned())
                        .filter(|s| s.ends_with(" GMT") && !s.contains('"'));
                    if_range_validator = saved_etag.clone().or_else(|| saved_last_modified.clone());
                }
            } else {
                cleanup_partial_files(&part_path, &meta_path);
            }
        } else if part_path.exists() || meta_path.exists() {
            cleanup_partial_files(&part_path, &meta_path);
        }

        let sent_range = allow_resume && existing_size > 0;
        let mut req_builder = client
            .get(parsed_url.clone())
            // Ensure byte ranges and Content-Length correspond to uncompressed payload bytes.
            .header(ACCEPT_ENCODING, "identity");
        for (name, value) in &request.headers {
            let invalid = || DownloadError::from_http_status(400, "无效的下载请求头");
            let name =
                reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?;
            if matches!(
                name.as_str(),
                "range"
                    | "if-range"
                    | "accept-encoding"
                    | "host"
                    | "content-length"
                    | "transfer-encoding"
                    | "proxy-authorization"
            ) {
                return Err(invalid());
            }
            let mut value = reqwest::header::HeaderValue::from_str(value).map_err(|_| invalid())?;
            value.set_sensitive(true);
            req_builder = req_builder.header(name, value);
        }
        if sent_range {
            req_builder = req_builder.header(RANGE, format!("bytes={existing_size}-"));
            if let Some(validator) = if_range_validator.as_deref() {
                req_builder = req_builder.header(IF_RANGE, validator);
            }
        }

        let resp = req_builder
            .send()
            .await
            .map_err(|e| classify_reqwest_error(&e))?;
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::cancelled("下载已取消"));
        }
        let status = resp.status();
        let has_content_encoding = has_non_identity_content_encoding(resp.headers());
        // Ignore weak ETags (W/...) for range validation and metadata persistence,
        // while tracking raw presence to catch strong->weak downgrades on 206.
        let raw_etag_count = resp.headers().get_all(ETAG).iter().count();
        let etag = if raw_etag_count == 1 {
            resp.headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_strong_etag)
        } else {
            None
        };
        let last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if status == StatusCode::RANGE_NOT_SATISFIABLE && sent_range {
            // Only commit cached `.part` on 416 when caller supplied expected_hash AND
            // both exact file size and full-file hash match completely.

            if request.expected_size == Some(existing_size) && request.expected_hash.is_some() {
                let hashes = Digests::from_file(&part_path, control).await?;
                if let Ok(outcome) =
                    hashes.verify(request, existing_size, false, etag.or(saved_etag))
                {
                    control.wait_running().await?;
                    finalize_part_file(&part_path, &meta_path, &request.dest_path)?;
                    if let Some(cb) = on_progress {
                        cb(existing_size, Some(existing_size));
                    }
                    return Ok(outcome);
                }
            }
            restarted = true;
            cleanup_partial_files(&part_path, &meta_path);
            allow_resume = false;
            continue;
        }

        if status != StatusCode::OK && status != StatusCode::PARTIAL_CONTENT {
            return Err(DownloadError::from_http_status(
                status.as_u16(),
                format!("{} HTTP {}", request.label, status.as_u16()),
            ));
        }

        if status == StatusCode::PARTIAL_CONTENT && !sent_range {
            cleanup_partial_files(&part_path, &meta_path);
            return Err(DownloadError::hash_mismatch(
                "未发送 Range 请求但服务器返回了 206 Partial Content",
            ));
        }

        if has_content_encoding {
            cleanup_partial_files(&part_path, &meta_path);
            return Err(DownloadError::hash_mismatch(
                "服务器返回了非 identity 压缩编码，拒绝写入并需要重新完整下载",
            ));
        }

        let mut resumed_from = 0u64;
        let mut fell_back_to_full = restarted;
        let mut hashes = Digests::default();
        let mut total_bytes_expected = request.expected_size;
        let mut expected_range_bytes: Option<u64> = None;
        let mut expected_range_total: Option<u64> = None;

        let mut file = if status == StatusCode::PARTIAL_CONTENT {
            let tag_changed = saved_etag
                .as_ref()
                .zip(etag.as_ref())
                .is_some_and(|(old, new)| old != new);
            let time_changed = saved_last_modified
                .as_ref()
                .zip(last_modified.as_ref())
                .is_some_and(|(old, new)| old != new);
            if tag_changed || time_changed {
                cleanup_partial_files(&part_path, &meta_path);
                restarted = true;
                allow_resume = false;
                continue;
            }
            let mut cr_iter = resp.headers().get_all(CONTENT_RANGE).iter();
            let first_cr = cr_iter.next().ok_or_else(|| {
                cleanup_partial_files(&part_path, &meta_path);
                DownloadError::hash_mismatch("服务器返回 206 但缺少 Content-Range 响应头")
            })?;
            if cr_iter.next().is_some() {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(
                    "服务器返回 206 且包含多个 Content-Range 响应头",
                ));
            }
            let content_range = first_cr.to_str().map_err(|_| {
                cleanup_partial_files(&part_path, &meta_path);
                DownloadError::hash_mismatch("服务器返回无效的非 UTF-8 Content-Range 响应头")
            })?;
            let (start, end, range_total) =
                parse_content_range(content_range).ok_or_else(|| {
                    cleanup_partial_files(&part_path, &meta_path);
                    DownloadError::hash_mismatch(format!(
                        "服务器返回无效的 Content-Range: {content_range}"
                    ))
                })?;
            if start != existing_size {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "断点续传偏移不匹配：请求 {existing_size}，返回 {start}"
                )));
            }
            let chunk_len_expected = end.saturating_sub(start).checked_add(1).ok_or_else(|| {
                cleanup_partial_files(&part_path, &meta_path);
                DownloadError::hash_mismatch("Content-Range 字节长度溢出")
            })?;
            if let Some(rt) = range_total {
                if let Some(exp) = request.expected_size {
                    if exp != rt {
                        cleanup_partial_files(&part_path, &meta_path);
                        return Err(DownloadError::hash_mismatch(format!(
                            "远程文件大小已变化：预期 {exp} 字节，实际 {rt} 字节"
                        )));
                    }
                }
                if start.checked_add(chunk_len_expected) != Some(rt) {
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "206 响应范围不完整：range {start}-{end} 未覆盖总大小 {rt}"
                    )));
                }
            } else if let Some(exp) = request.expected_size {
                if start.checked_add(chunk_len_expected) != Some(exp) {
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "206 响应范围与预期大小不一致：range {start}-{end}，预期总大小 {exp}"
                    )));
                }
            } else {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(
                    "服务器返回 206 但缺少总大小信息（Content-Range 为 * 且无 expected_size）",
                ));
            }
            if let Some(content_len) = resp.content_length() {
                if content_len != chunk_len_expected {
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "206 Content-Length ({content_len}) 与 Content-Range 长度 ({chunk_len_expected}) 不匹配"
                    )));
                }
            }
            if saved_total
                .zip(range_total)
                .is_some_and(|(old, new)| old != new)
            {
                cleanup_partial_files(&part_path, &meta_path);
                restarted = true;
                allow_resume = false;
                continue;
            }
            // Content-Range checks offsets, not representation identity. Without
            // either If-Range or a full-file digest even an exact range can
            // silently splice unrelated files of equal length.
            let downgraded = saved_etag.is_some() && raw_etag_count == 1 && etag.is_none();
            if (if_range_validator.is_none() && request.expected_hash.is_none())
                || (downgraded && recover_etag_downgrade)
            {
                cleanup_partial_files(&part_path, &meta_path);
                restarted = true;
                allow_resume = false;
                continue;
            }
            if raw_etag_count > 1 || downgraded {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(
                    "206 响应 ETag 降级为弱 ETag 或存在冲突头，拒绝拼接",
                ));
            }
            if total_bytes_expected.is_none() {
                total_bytes_expected = range_total;
            }
            expected_range_bytes = Some(chunk_len_expected);
            expected_range_total = range_total;

            hashes = Digests::from_file(&part_path, control).await?;
            if hashes.bytes != existing_size {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::disk_io(
                    "断点缓存文件长度发生变化，需要重新下载",
                ));
            }

            resumed_from = existing_size;
            OpenOptions::new()
                .append(true)
                .open(&part_path)
                .map_err(|e| DownloadError::disk_io(format!("打开断点缓存文件失败: {e}")))?
        } else {
            if sent_range {
                fell_back_to_full = true;
            }
            // Never truncate the target of a stale link at the staging path.
            cleanup_partial_files(&part_path, &meta_path);
            if total_bytes_expected.is_none() {
                total_bytes_expected = resp.content_length();
            }
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&part_path)
                .map_err(|e| DownloadError::disk_io(format!("创建临时下载文件失败: {e}")))?
        };

        if let (Some(exp), Some(content_len)) = (request.expected_size, resp.content_length()) {
            let projected = resumed_from.saturating_add(content_len);
            if projected != exp {
                drop(file);
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "响应大小与预期不符：预期 {exp} 字节，预计得到 {projected} 字节"
                )));
            }
        }

        let effective_etag = if status == StatusCode::PARTIAL_CONTENT {
            etag.clone().or(saved_etag)
        } else {
            etag.clone()
        };
        let effective_last_modified = if status == StatusCode::PARTIAL_CONTENT {
            last_modified.or(saved_last_modified)
        } else {
            last_modified
        };

        // Weak validators alone cannot bind a future prefix to this representation.
        guard.resumable = enable_resume
            && (raw_etag_count == 0 || effective_etag.is_some() || request.expected_hash.is_some());
        if guard.resumable {
            write_part_meta(
                &meta_path,
                &PartMeta {
                    url: request.url.clone(),
                    etag: effective_etag,
                    last_modified: effective_last_modified,
                    total_size: total_bytes_expected,
                },
            );
            if let Some(store) = store {
                if meta_path.is_file() {
                    store.track(request);
                }
            }
        }

        let mut downloaded = resumed_from;
        let mut received_bytes = 0u64;
        if let Some(cb) = on_progress {
            cb(downloaded, total_bytes_expected);
        }

        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            control.wait_running().await?;
            let chunk = chunk_res.map_err(|err| classify_reqwest_error(&err))?;
            if let Some(limiter) = rate_limiter {
                limiter.acquire(chunk.len(), Some(cancel)).await?;
                control.wait_running().await?;
            }

            if let Some(expected_chunk_total) = expected_range_bytes {
                if received_bytes.saturating_add(chunk.len() as u64) > expected_chunk_total {
                    drop(file);
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "{} 206 实际接收字节超过 Content-Range 长度 {expected_chunk_total}",
                        request.label
                    )));
                }
            }

            if let Some(exp) = request.expected_size {
                if downloaded.saturating_add(chunk.len() as u64) > exp {
                    drop(file);
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "{} 实际体积超过预期 {exp} 字节",
                        request.label
                    )));
                }
            }

            file.write_all(&chunk)
                .map_err(|e| DownloadError::disk_io(format!("写入临时下载文件失败: {e}")))?;
            hashes.update(&chunk);
            received_bytes = received_bytes.saturating_add(chunk.len() as u64);
            downloaded = downloaded.saturating_add(chunk.len() as u64);

            if let Some(cb) = on_progress {
                cb(downloaded, total_bytes_expected);
            }
        }

        file.flush()
            .map_err(|e| DownloadError::disk_io(format!("刷新下载文件缓冲失败: {e}")))?;
        file.sync_data()
            .map_err(|e| DownloadError::disk_io(format!("同步下载文件失败: {e}")))?;
        drop(file);

        if let Some(expected_chunk_total) = expected_range_bytes {
            if received_bytes != expected_chunk_total {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "{} 206 实际接收 {received_bytes} 字节，与 Content-Range 预期 {expected_chunk_total} 字节不符",
                    request.label
                )));
            }
        }
        if let Some(rt) = expected_range_total {
            if downloaded != rt {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "{} 下载总体积 {downloaded} 字节，与 Content-Range 总大小 {rt} 字节不符",
                    request.label
                )));
            }
        }

        control.wait_running().await?;
        let outcome = hashes
            .verify(request, resumed_from, fell_back_to_full, etag)
            .inspect_err(|_| cleanup_partial_files(&part_path, &meta_path))?;
        control.wait_running().await?;
        finalize_part_file(&part_path, &meta_path, &request.dest_path)?;
        return Ok(outcome);
    }
}
