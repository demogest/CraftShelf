//! Unified background download scheduler kernel.
//!
//! Provides:
//! - Structured download policy (`DownloadPolicy`, `ProxyMode`) with validation and
//!   HTTP client construction (system / direct / custom HTTP/HTTPS proxy).
//! - Structured error taxonomy (`DownloadErrorKind`, `DownloadError`) separating
//!   retryable vs. non-retryable failures.
//! - Global FIFO async concurrency limiter (`DownloadScheduler`) with zero extra
//!   crate dependencies and live policy resizing.
//! - Fractional token-bucket rate limiter (`RateLimiter`) with responsive cancellation.
//! - Resumable HTTP downloader (`download_with_resume`) using `Range` + `If-Range`,
//!   strict `206 Partial Content` / `Content-Range` validation, automatic `200 OK`
//!   fallback, `416` recovery, and strict size + SHA-256/SHA-512 verification.
//! - Deduplicated failed download queue (`FailedDownloadRecord`, `FailedDownloadQueue`)
//!   and batch retry entry point.

use crate::core::marketplace::{bypass_proxy, proxy_for, proxy_settings};
use crate::core::yggdrasil_auth::is_any_loopback_host;
use crate::error::AppError;
use chrono::Utc;
use futures_util::stream::{self, StreamExt};
use reqwest::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE,
};
use reqwest::{Client, Proxy, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::future::Future;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

/// Minimum allowed concurrent downloads.
pub const MIN_CONCURRENCY: usize = 1;
/// Maximum allowed concurrent downloads.
pub const MAX_CONCURRENCY: usize = 16;
/// Default concurrent download limit.
pub const DEFAULT_CONCURRENCY: usize = 6;
/// Default retry attempts for retryable failures.
pub const DEFAULT_MAX_RETRIES: u32 = 3;
/// Default connect timeout in seconds.
pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 15;
/// Default overall request timeout in seconds (retained for compatibility;
/// scheduled HTTP clients use `connect_timeout` + `DEFAULT_READ_TIMEOUT_SECS` instead).
pub const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 120;
/// Default per-read idle timeout in seconds for response headers and streamed chunks.
pub const DEFAULT_READ_TIMEOUT_SECS: u64 = 60;
/// Default base delay for exponential retry backoff.
pub const DEFAULT_BACKOFF_BASE_MS: u64 = 300;
/// Default upper cap for exponential retry backoff.
pub const DEFAULT_BACKOFF_MAX_MS: u64 = 5_000;
/// Maximum wait chunk during rate-limiter sleeps so cancellation stays responsive.
const RATE_LIMIT_CANCEL_POLL_MS: u64 = 25;
/// Maximum HTTP redirects followed by scheduled downloads.
const MAX_REDIRECTS: usize = 10;

/// Proxy routing policy for background downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    #[default]
    System,
    Direct,
    Custom,
}

/// Structured configuration governing concurrency, throttling, proxy routing,
/// resumable transfers, and retry budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPolicy {
    pub max_concurrency: usize,
    /// Optional throughput limit in KiB/s (`None` or `Some(0)` means unlimited).
    pub speed_limit_kbps: Option<u64>,
    pub proxy_mode: ProxyMode,
    pub custom_proxy_url: Option<String>,
    pub enable_resume: bool,
    pub max_retries: u32,
}

impl Default for DownloadPolicy {
    fn default() -> Self {
        Self {
            max_concurrency: DEFAULT_CONCURRENCY,
            speed_limit_kbps: None,
            proxy_mode: ProxyMode::System,
            custom_proxy_url: None,
            enable_resume: true,
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }
}

impl DownloadPolicy {
    /// Returns a normalized copy with clamped concurrency and cleaned optional fields.
    pub fn normalized(&self) -> Self {
        Self {
            max_concurrency: self.max_concurrency.clamp(MIN_CONCURRENCY, MAX_CONCURRENCY),
            speed_limit_kbps: self.speed_limit_kbps.filter(|&kbps| kbps > 0),
            proxy_mode: self.proxy_mode,
            custom_proxy_url: self
                .custom_proxy_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            enable_resume: self.enable_resume,
            max_retries: self.max_retries,
        }
    }

    /// Returns the effective throughput limit in bytes/sec (`None` means unlimited).
    pub fn effective_speed_limit_bps(&self) -> Option<u64> {
        self.speed_limit_kbps
            .filter(|&kbps| kbps > 0)
            .map(|kbps| kbps.saturating_mul(1024))
    }

    /// Validates explicit policy bounds and custom proxy syntax without silently rewriting values.
    pub fn validate(&self) -> Result<(), DownloadError> {
        if !(MIN_CONCURRENCY..=MAX_CONCURRENCY).contains(&self.max_concurrency) {
            return Err(DownloadError::proxy_error(format!(
                "并发下载数必须在 {MIN_CONCURRENCY}..={MAX_CONCURRENCY} 之间，当前为 {}",
                self.max_concurrency
            ))
            .with_kind(DownloadErrorKind::Http4xx));
        }
        if self.proxy_mode == ProxyMode::Custom {
            let raw = self.custom_proxy_url.as_deref().unwrap_or("");
            validate_proxy_url(raw)?;
        }
        Ok(())
    }

    /// Builds a strict HTTPS-only `reqwest::Client` configured with this policy's
    /// proxy, timeout, redirect, and decompression settings.
    pub fn build_client(&self, user_agent: &str) -> Result<Client, DownloadError> {
        self.build_client_with_options(user_agent, false)
    }

    /// Builds a `reqwest::Client` for scheduled downloads.
    ///
    /// When `allow_http_loopback` is `false` (the default), all requests and redirect
    /// hops must use `https://` without embedded credentials. When `true` (explicit
    /// test mode), `http://` is additionally permitted strictly for loopback hosts.
    pub fn build_client_with_options(
        &self,
        user_agent: &str,
        allow_http_loopback: bool,
    ) -> Result<Client, DownloadError> {
        self.validate()?;
        let mut builder = Client::builder()
            .user_agent(user_agent)
            // Disable automatic gzip decompression so Content-Encoding and Content-Length
            // headers remain intact for strict byte-range integrity validation.
            .gzip(false)
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            // Use per-read idle timeout instead of a total request timeout so slow large
            // files or rate-limited transfers are not aborted prematurely.
            .read_timeout(Duration::from_secs(DEFAULT_READ_TIMEOUT_SECS))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                match validate_redirect_url(attempt.url(), attempt.previous(), allow_http_loopback)
                {
                    Ok(()) => attempt.follow(),
                    Err(err) => attempt.error(redact_urls_in_message(&err.message)),
                }
            }));

        match self.proxy_mode {
            ProxyMode::Direct => {
                builder = builder.no_proxy();
            }
            ProxyMode::System => {
                if let Some((server, rules)) = proxy_settings()
                    .filter(|(_, rules)| !rules.split(';').any(|r| r.trim() == "*"))
                {
                    builder = builder.proxy(Proxy::custom(move |url| {
                        if url.host_str().is_some_and(is_any_loopback_host)
                            || bypass_proxy(&rules, url)
                        {
                            return None;
                        }
                        proxy_for(&server, url.scheme()).filter(|p| {
                            let lower = p.to_ascii_lowercase();
                            lower.starts_with("http://") || lower.starts_with("https://")
                        })
                    }));
                }
            }
            ProxyMode::Custom => {
                let raw = self.custom_proxy_url.as_deref().unwrap_or("");
                let parsed = validate_proxy_url(raw)?;
                let proxy = Proxy::all(parsed.as_str())
                    .map_err(|e| {
                        DownloadError::proxy_error(format!(
                            "无效的自定义代理配置: {}",
                            redact_urls_in_message(&e.to_string())
                        ))
                    })?
                    .no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,[::1]"));
                builder = builder.proxy(proxy);
            }
        }

        builder.build().map_err(|e| {
            DownloadError::proxy_error(format!(
                "初始化下载 HTTP 客户端失败: {}",
                redact_urls_in_message(&e.to_string())
            ))
        })
    }
}

/// Validates a custom proxy URL.
///
/// Only `http://` and `https://` proxies are accepted because the current `reqwest`
/// feature set does not enable SOCKS transport.
pub fn validate_proxy_url(raw: &str) -> Result<Url, DownloadError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DownloadError::proxy_error("自定义代理地址不能为空"));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(DownloadError::proxy_error(
            "自定义代理地址不能包含空白或控制字符",
        ));
    }
    let url = Url::parse(trimmed).map_err(|e| {
        DownloadError::proxy_error(format!(
            "自定义代理地址格式无效: {}",
            redact_urls_in_message(&e.to_string())
        ))
    })?;

    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(DownloadError::proxy_error(format!(
                "暂不支持 {other}:// 代理协议，请使用 http:// 或 https://"
            )));
        }
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(DownloadError::proxy_error("自定义代理地址缺少有效主机名"));
    }
    if url.port() == Some(0) {
        return Err(DownloadError::proxy_error("自定义代理端口无效（不能为 0）"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(DownloadError::proxy_error(
            "自定义代理地址不能包含查询参数或片段",
        ));
    }
    Ok(url)
}

fn is_sensitive_query_key(raw_key: &str) -> bool {
    let decoded = percent_encoding::percent_decode_str(raw_key).decode_utf8_lossy();
    let lower = decoded.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    matches!(
        lower.as_str(),
        "sig" | "sid" | "sas" | "code" | "auth" | "key" | "token" | "pass" | "pwd"
            | "sign" | "jwt" | "hmac"
    ) || [
        "token",
        "secret",
        "signature",
        "apikey",
        "api_key",
        "api-key",
        "accesskey",
        "access_key",
        "access-key",
        "authkey",
        "password",
        "passwd",
        "credential",
        "cookie",
        "session",
        "bearer",
        "authorization",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn redact_query_string(query: &str) -> String {
    query
        .split('&')
        .map(|pair| {
            if let Some((key, _value)) = pair.split_once('=') {
                if is_sensitive_query_key(key) {
                    return format!("{key}=<redacted>");
                }
            }
            pair.to_owned()
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Redacts URL userinfo credentials and sensitive query/fragment tokens.
pub fn redact_url(raw: &str) -> String {
    if let Ok(url) = Url::parse(raw) {
        let mut out = String::with_capacity(raw.len());
        out.push_str(url.scheme());
        out.push_str("://");
        if !url.username().is_empty() || url.password().is_some() {
            out.push_str("<redacted>@");
        }
        if let Some(host) = url.host_str() {
            out.push_str(host);
        }
        if let Some(port) = url.port() {
            out.push(':');
            out.push_str(&port.to_string());
        }
        out.push_str(url.path());
        if let Some(query) = url.query() {
            out.push('?');
            out.push_str(&redact_query_string(query));
        }
        if let Some(fragment) = url.fragment() {
            out.push('#');
            if fragment.contains('=') {
                out.push_str(&redact_query_string(fragment));
            } else {
                out.push_str(fragment);
            }
        }
        return out;
    }

    // Fallback for malformed URLs that still contain `scheme://user:pass@host?token=...`.
    let mut fallback = raw.to_owned();
    if let Some(scheme_end) = fallback.find("://") {
        let after_scheme = scheme_end + 3;
        let path_start = fallback[after_scheme..]
            .find(['/', '?', '#'])
            .map(|i| after_scheme + i)
            .unwrap_or(fallback.len());
        if let Some(at_rel) = fallback[after_scheme..path_start].rfind('@') {
            let at_pos = after_scheme + at_rel;
            fallback.replace_range(after_scheme..at_pos, "<redacted>");
        }
    }
    if let Some(q_pos) = fallback.find('?') {
        let rest_start = q_pos + 1;
        let frag_pos = fallback[rest_start..]
            .find('#')
            .map(|i| rest_start + i)
            .unwrap_or(fallback.len());
        let redacted_query = redact_query_string(&fallback[rest_start..frag_pos]);
        fallback.replace_range(rest_start..frag_pos, &redacted_query);
    }
    if let Some(f_pos) = fallback.find('#') {
        let frag_start = f_pos + 1;
        if fallback[frag_start..].contains('=') {
            let redacted_frag = redact_query_string(&fallback[frag_start..]);
            fallback.replace_range(frag_start.., &redacted_frag);
        }
    }
    fallback
}

/// Scans an error/log message and redacts credentials and sensitive query tokens in embedded URLs.
pub fn redact_urls_in_message(msg: &str) -> String {
    const SCHEMES: &[&str] = &[
        "https://",
        "http://",
        "socks5://",
        "socks4://",
        "socks://",
        "ftp://",
        "wss://",
        "ws://",
    ];
    let lower = msg.to_ascii_lowercase();
    let mut out = String::with_capacity(msg.len());
    let mut cursor = 0usize;

    while cursor < msg.len() {
        let next = SCHEMES
            .iter()
            .filter_map(|scheme| lower[cursor..].find(scheme).map(|offset| cursor + offset))
            .min();
        let Some(start) = next else {
            out.push_str(&msg[cursor..]);
            break;
        };
        out.push_str(&msg[cursor..start]);

        let url_end = msg[start..]
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '\'' | '"' | ')' | ']' | '}' | '>' | ',' | ';')
            })
            .map(|offset| start + offset)
            .unwrap_or(msg.len());
        out.push_str(&redact_url(&msg[start..url_end]));
        cursor = url_end;
    }

    out
}

/// Validates a download target URL against protocol, credential, and HTTPS policies.
pub fn validate_download_url(url: &Url, allow_http_loopback: bool) -> Result<(), DownloadError> {
    if !url.username().is_empty() || url.password().is_some() {
        return Err(DownloadError::from_http_status(
            400,
            format!("下载地址不允许包含凭据信息: {}", redact_url(url.as_str())),
        ));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(DownloadError::from_http_status(
            400,
            format!("下载地址缺少有效主机名: {}", redact_url(url.as_str())),
        ));
    }
    match url.scheme() {
        "https" => Ok(()),
        "http" if allow_http_loopback && url.host_str().is_some_and(is_any_loopback_host) => Ok(()),
        "http" => Err(DownloadError::from_http_status(
            400,
            format!(
                "拒绝不安全的 HTTP 下载地址（仅允许 HTTPS）: {}",
                redact_url(url.as_str())
            ),
        )),
        other => Err(DownloadError::from_http_status(
            400,
            format!("不支持的下载协议: {other}"),
        )),
    }
}

fn validate_redirect_url(
    target: &Url,
    previous: &[Url],
    allow_http_loopback: bool,
) -> Result<(), DownloadError> {
    if previous.len() >= MAX_REDIRECTS {
        return Err(DownloadError::from_http_status(400, "重定向次数过多"));
    }
    validate_download_url(target, allow_http_loopback)?;

    // Forbid downgrading from HTTPS to HTTP except for explicit loopback test mode.
    if let Some(prev) = previous.last() {
        let target_is_loopback = target.host_str().is_some_and(is_any_loopback_host);
        let prev_is_loopback = prev.host_str().is_some_and(is_any_loopback_host);
        if prev.scheme() == "https"
            && target.scheme() == "http"
            && !(allow_http_loopback && target_is_loopback)
        {
            return Err(DownloadError::from_http_status(
                400,
                format!(
                    "拒绝从 HTTPS 降级重定向到非 HTTPS 地址: {}",
                    redact_url(target.as_str())
                ),
            ));
        }
        // Prevent remote-to-loopback SSRF redirects.
        if !prev_is_loopback && target_is_loopback {
            return Err(DownloadError::from_http_status(
                400,
                format!(
                    "拒绝从远程地址重定向到本地回环地址: {}",
                    redact_url(target.as_str())
                ),
            ));
        }
    }
    Ok(())
}

/// Structured error categories emitted by the download scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DownloadErrorKind {
    NetworkTimeout,
    Http4xx,
    Http5xx,
    HashMismatch,
    DiskIo,
    Cancelled,
    ProxyError,
}

impl DownloadErrorKind {
    /// Returns whether this error category is inherently safe to retry automatically.
    ///
    /// Note: For HTTP 4xx statuses, `DownloadError::from_http_status` additionally marks
    /// `408 Request Timeout` and `429 Too Many Requests` as retryable.
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::NetworkTimeout | Self::Http5xx | Self::HashMismatch
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::NetworkTimeout => "NetworkTimeout",
            Self::Http4xx => "Http4xx",
            Self::Http5xx => "Http5xx",
            Self::HashMismatch => "HashMismatch",
            Self::DiskIo => "DiskIo",
            Self::Cancelled => "Cancelled",
            Self::ProxyError => "ProxyError",
        }
    }
}

/// Structured error returned by scheduled downloads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("[{kind:?}] {message}")]
#[serde(rename_all = "camelCase")]
pub struct DownloadError {
    pub kind: DownloadErrorKind,
    pub message: String,
    pub status_code: Option<u16>,
    pub retryable: bool,
}

impl DownloadError {
    pub fn network_timeout(message: impl Into<String>) -> Self {
        Self {
            kind: DownloadErrorKind::NetworkTimeout,
            message: message.into(),
            status_code: None,
            retryable: true,
        }
    }

    pub fn from_http_status(status: u16, message: impl Into<String>) -> Self {
        let (kind, retryable) = if status >= 500 {
            (DownloadErrorKind::Http5xx, true)
        } else {
            let retryable_4xx = matches!(status, 408 | 429);
            (DownloadErrorKind::Http4xx, retryable_4xx)
        };
        Self {
            kind,
            message: message.into(),
            status_code: Some(status),
            retryable,
        }
    }

    pub fn hash_mismatch(message: impl Into<String>) -> Self {
        Self {
            kind: DownloadErrorKind::HashMismatch,
            message: message.into(),
            status_code: None,
            retryable: true,
        }
    }

    pub fn disk_io(message: impl Into<String>) -> Self {
        Self {
            kind: DownloadErrorKind::DiskIo,
            message: message.into(),
            status_code: None,
            retryable: false,
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self {
            kind: DownloadErrorKind::Cancelled,
            message: message.into(),
            status_code: None,
            retryable: false,
        }
    }

    pub fn proxy_error(message: impl Into<String>) -> Self {
        Self {
            kind: DownloadErrorKind::ProxyError,
            message: message.into(),
            status_code: None,
            retryable: false,
        }
    }

    fn with_kind(mut self, kind: DownloadErrorKind) -> Self {
        self.kind = kind;
        self.retryable = kind.is_retryable();
        self
    }

    pub fn is_retryable(&self) -> bool {
        self.retryable
    }
}

impl From<DownloadError> for AppError {
    fn from(err: DownloadError) -> Self {
        match err.kind {
            DownloadErrorKind::Cancelled => AppError::Cancelled(err.message),
            _ => AppError::Other(err.message),
        }
    }
}

/// Classifies a `reqwest::Error` into the scheduler's structured error taxonomy
/// with any embedded URL credentials and query tokens redacted.
pub fn classify_reqwest_error(err: &reqwest::Error) -> DownloadError {
    let msg = redact_urls_in_message(&err.to_string());
    if let Some(status) = err.status() {
        return DownloadError::from_http_status(status.as_u16(), msg);
    }
    let lower = msg.to_ascii_lowercase();
    if lower.contains("proxy") || lower.contains("tunnel") {
        return DownloadError::proxy_error(msg);
    }
    if err.is_redirect()
        || lower.contains("拒绝从")
        || lower.contains("拒绝不安全")
        || lower.contains("不允许包含凭据")
        || lower.contains("重定向次数过多")
        || lower.contains("不支持的下载协议")
        || lower.contains("下载地址缺少有效主机名")
    {
        return DownloadError::from_http_status(400, msg);
    }
    if err.is_timeout() || err.is_connect() {
        return DownloadError::network_timeout(msg);
    }
    DownloadError::network_timeout(msg)
}

/// Computes capped exponential backoff delay for retry attempt `attempt` (0-based).
pub fn backoff_delay(attempt: u32, base: Duration, max: Duration) -> Duration {
    let shift = attempt.min(20);
    let factor = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
    base.saturating_mul(factor).min(max)
}

/// Expected cryptographic digest for strict download verification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "algorithm", content = "value", rename_all = "lowercase")]
pub enum ExpectedHash {
    Sha256(String),
    Sha512(String),
}

impl ExpectedHash {
    pub fn matches(&self, sha256_hex: &str, sha512_hex: &str) -> bool {
        match self {
            Self::Sha256(expected) => expected.trim().eq_ignore_ascii_case(sha256_hex),
            Self::Sha512(expected) => expected.trim().eq_ignore_ascii_case(sha512_hex),
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Sha256(_) => "SHA-256",
            Self::Sha512(_) => "SHA-512",
        }
    }
}

/// Describes a single resumable download task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    pub id: String,
    pub url: String,
    pub dest_path: PathBuf,
    pub expected_size: Option<u64>,
    pub expected_hash: Option<ExpectedHash>,
    pub label: String,
}

/// Outcome returned after a download finishes and passes all integrity checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadOutcome {
    pub dest_path: PathBuf,
    pub bytes_written: u64,
    pub resumed_from: u64,
    pub fell_back_to_full: bool,
    pub sha256: String,
    pub sha512: String,
    pub etag: Option<String>,
}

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
    pub fn record_failure(&mut self, request: &DownloadRequest, error: &DownloadError, attempts: u32) {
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

    fn take_retryable_requests(&mut self) -> Vec<DownloadRequest> {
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

    fn take_all_requests(&mut self) -> Vec<DownloadRequest> {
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

// ---------------------------------------------------------------------------
// Fractional Token-Bucket Rate Limiter
// ---------------------------------------------------------------------------

struct RateLimiterState {
    rate_bps: Option<f64>,
    capacity: f64,
    tokens: f64,
    last_refill: Instant,
}

/// Thread-safe fractional token-bucket rate limiter shared across concurrent downloads.
pub struct RateLimiter {
    state: Mutex<RateLimiterState>,
    policy_epoch: AtomicU64,
    refund_epoch: AtomicU64,
}

impl RateLimiter {
    /// Creates a rate limiter capped at `limit_kbps` (`None` or `Some(0)` disables limiting).
    pub fn new(limit_kbps: Option<u64>) -> Self {
        let (rate_bps, capacity) = Self::compute_params(limit_kbps);
        Self {
            state: Mutex::new(RateLimiterState {
                rate_bps,
                capacity,
                tokens: capacity,
                last_refill: Instant::now(),
            }),
            policy_epoch: AtomicU64::new(0),
            refund_epoch: AtomicU64::new(0),
        }
    }

    fn compute_params(limit_kbps: Option<u64>) -> (Option<f64>, f64) {
        match limit_kbps.filter(|&k| k > 0) {
            Some(kbps) => {
                let bps = (kbps.saturating_mul(1024)) as f64;
                // Allow a 1-second burst (minimum 16 KiB) so small downloads start cleanly.
                let burst = bps.max(16.0 * 1024.0);
                (Some(bps), burst)
            }
            None => (None, 0.0),
        }
    }

    /// Updates the rate limit dynamically and wakes any waiters sleeping under an older limit.
    pub fn set_limit_kbps(&self, limit_kbps: Option<u64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (rate_bps, capacity) = Self::compute_params(limit_kbps);
        state.rate_bps = rate_bps;
        state.capacity = capacity;
        state.tokens = if rate_bps.is_some() {
            state.tokens.min(capacity).max(-capacity)
        } else {
            0.0
        };
        state.last_refill = Instant::now();
        self.policy_epoch.fetch_add(1, Ordering::Release);
    }

    /// Returns the active limit in bytes/sec (`None` if unlimited).
    pub fn limit_bps(&self) -> Option<u64> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.rate_bps.map(|r| r as u64)
    }

    /// Synchronously reserves `bytes` from the token bucket and returns how long
    /// the caller must wait before sending/writing them.
    pub fn reserve(&self, bytes: usize) -> Duration {
        self.reserve_internal(bytes, Instant::now()).0
    }

    #[cfg(test)]
    fn reserve_at(&self, bytes: usize, now: Instant) -> Duration {
        self.reserve_internal(bytes, now).0
    }

    fn reserve_internal(&self, bytes: usize, now: Instant) -> (Duration, f64) {
        if bytes == 0 {
            return (Duration::ZERO, 0.0);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rate) = state.rate_bps else {
            return (Duration::ZERO, 0.0);
        };

        let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
            state.last_refill = now;
        }

        let reserved = bytes as f64;
        state.tokens -= reserved;
        let wait = if state.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64((-state.tokens) / rate)
        };
        (wait, reserved)
    }

    fn refund(&self, bytes: f64) {
        if bytes <= 0.0 {
            return;
        }
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rate) = state.rate_bps else {
                return;
            };
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
            if elapsed > 0.0 {
                state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
                state.last_refill = now;
            }
            state.tokens = (state.tokens + bytes).min(state.capacity);
        }
        // Wake other waiters so they recalculate their shorter wait promptly.
        self.refund_epoch.fetch_add(1, Ordering::Release);
    }

    fn current_debt_wait(&self) -> Duration {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rate) = state.rate_bps else {
            return Duration::ZERO;
        };
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
            state.last_refill = now;
        }
        if state.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64((-state.tokens) / rate)
        }
    }

    /// Asynchronously waits for `bytes` of budget, slicing sleeps so cancellation
    /// and dynamic limit changes stay responsive without blocking async executor worker threads.
    ///
    /// Unconsumed reserved budget is automatically refunded if cancelled or dropped while waiting.
    pub async fn acquire(
        &self,
        bytes: usize,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), DownloadError> {
        if bytes == 0 {
            return Ok(());
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadError::cancelled("下载已取消"));
        }
        let mut observed_policy_epoch = self.policy_epoch.load(Ordering::Acquire);
        let mut observed_refund_epoch = self.refund_epoch.load(Ordering::Acquire);
        let (wait, reserved) = self.reserve_internal(bytes, Instant::now());
        if wait.is_zero() {
            return Ok(());
        }

        let mut refund_guard = RateReservationGuard {
            limiter: self,
            bytes: reserved,
            active: true,
        };
        let mut deadline = Instant::now() + wait;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(DownloadError::cancelled("下载已取消"));
            }
            let current_policy_epoch = self.policy_epoch.load(Ordering::Acquire);
            let current_refund_epoch = self.refund_epoch.load(Ordering::Acquire);
            if current_policy_epoch != observed_policy_epoch {
                observed_policy_epoch = current_policy_epoch;
                observed_refund_epoch = current_refund_epoch;
                let updated_wait = self.current_debt_wait();
                if updated_wait.is_zero() {
                    refund_guard.active = false;
                    return Ok(());
                }
                deadline = Instant::now() + updated_wait;
            } else if current_refund_epoch != observed_refund_epoch {
                // A sibling cancellation refund may shorten this waiter's deadline,
                // but must never push it behind newer waiters' debt.
                observed_refund_epoch = current_refund_epoch;
                let updated_wait = self.current_debt_wait();
                if updated_wait.is_zero() {
                    refund_guard.active = false;
                    return Ok(());
                }
                deadline = deadline.min(Instant::now() + updated_wait);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                refund_guard.active = false;
                return Ok(());
            }
            let slice = remaining.min(Duration::from_millis(RATE_LIMIT_CANCEL_POLL_MS));
            sleep_async(slice).await;
        }
    }
}

struct RateReservationGuard<'a> {
    limiter: &'a RateLimiter,
    bytes: f64,
    active: bool,
}

impl Drop for RateReservationGuard<'_> {
    fn drop(&mut self) {
        if self.active && self.bytes > 0.0 {
            self.limiter.refund(self.bytes);
        }
    }
}

async fn sleep_async(duration: Duration) {
    if duration.is_zero() {
        return;
    }
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(duration)).await;
}

async fn sleep_cancellable(duration: Duration, cancel: &AtomicBool) -> Result<(), DownloadError> {
    let deadline = Instant::now() + duration;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::cancelled("下载已取消"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        sleep_async(remaining.min(Duration::from_millis(RATE_LIMIT_CANCEL_POLL_MS))).await;
    }
}

// ---------------------------------------------------------------------------
// Zero-Dependency FIFO Async Semaphore (supports live concurrency resizing)
// ---------------------------------------------------------------------------

struct SemaphoreState {
    in_use: usize,
    max_permits: usize,
    next_id: u64,
    waiters: VecDeque<(u64, Waker)>,
}

struct AsyncSemaphore {
    state: Arc<Mutex<SemaphoreState>>,
}

impl AsyncSemaphore {
    fn new(max_permits: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(SemaphoreState {
                in_use: 0,
                max_permits: max_permits.clamp(MIN_CONCURRENCY, MAX_CONCURRENCY),
                next_id: 1,
                waiters: VecDeque::new(),
            })),
        }
    }

    fn set_max_permits(&self, new_max: usize) {
        let clamped = new_max.clamp(MIN_CONCURRENCY, MAX_CONCURRENCY);
        let waker = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.max_permits = clamped;
            if state.in_use < state.max_permits {
                state.waiters.front().map(|(_, w)| w.clone())
            } else {
                None
            }
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn acquire(&self) -> AcquireFuture {
        AcquireFuture {
            state: Arc::clone(&self.state),
            waiter_id: None,
        }
    }
}

struct AcquireFuture {
    state: Arc<Mutex<SemaphoreState>>,
    waiter_id: Option<u64>,
}

impl Future for AcquireFuture {
    type Output = SemaphorePermit;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let (result, next_waker) = {
            let mut state = this.state.lock().unwrap_or_else(|e| e.into_inner());
            let can_acquire = state.in_use < state.max_permits;

            match this.waiter_id {
                None => {
                    if can_acquire && state.waiters.is_empty() {
                        state.in_use += 1;
                        this.waiter_id = None;
                        (
                            Poll::Ready(SemaphorePermit {
                                state: Arc::clone(&this.state),
                            }),
                            None,
                        )
                    } else {
                        let id = state.next_id;
                        state.next_id = state.next_id.saturating_add(1);
                        state.waiters.push_back((id, cx.waker().clone()));
                        this.waiter_id = Some(id);
                        (Poll::Pending, None)
                    }
                }
                Some(id) => {
                    let is_front = state.waiters.front().is_some_and(|(fid, _)| *fid == id);
                    if can_acquire && is_front {
                        state.waiters.pop_front();
                        state.in_use += 1;
                        this.waiter_id = None;
                        let wake_next = if state.in_use < state.max_permits {
                            state.waiters.front().map(|(_, w)| w.clone())
                        } else {
                            None
                        };
                        (
                            Poll::Ready(SemaphorePermit {
                                state: Arc::clone(&this.state),
                            }),
                            wake_next,
                        )
                    } else {
                        if let Some((_, waker)) = state.waiters.iter_mut().find(|(wid, _)| *wid == id)
                        {
                            waker.clone_from(cx.waker());
                        } else {
                            state.waiters.push_back((id, cx.waker().clone()));
                        }
                        (Poll::Pending, None)
                    }
                }
            }
        };

        if let Some(w) = next_waker {
            w.wake();
        }
        result
    }
}

impl Drop for AcquireFuture {
    fn drop(&mut self) {
        let Some(id) = self.waiter_id.take() else {
            return;
        };
        let wake_next = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = state.waiters.iter().position(|(wid, _)| *wid == id) {
                state.waiters.remove(pos);
                if pos == 0 && state.in_use < state.max_permits {
                    state.waiters.front().map(|(_, w)| w.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(w) = wake_next {
            w.wake();
        }
    }
}

struct SemaphorePermit {
    state: Arc<Mutex<SemaphoreState>>,
}

impl Drop for SemaphorePermit {
    fn drop(&mut self) {
        let wake_next = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.in_use = state.in_use.saturating_sub(1);
            if state.in_use < state.max_permits {
                state.waiters.front().map(|(_, w)| w.clone())
            } else {
                None
            }
        };
        if let Some(w) = wake_next {
            w.wake();
        }
    }
}

/// Active concurrency permit held for the duration of a scheduled download task.
pub struct SchedulerPermit {
    _permit: SemaphorePermit,
    active_count: Arc<AtomicUsize>,
}

impl Drop for SchedulerPermit {
    fn drop(&mut self) {
        self.active_count.fetch_sub(1, Ordering::AcqRel);
    }
}

struct TargetLockEntry {
    semaphore: Arc<AsyncSemaphore>,
    users: usize,
}

struct TargetLockReservation {
    map: Arc<Mutex<HashMap<PathBuf, TargetLockEntry>>>,
    key: PathBuf,
    semaphore: Arc<AsyncSemaphore>,
}

impl Drop for TargetLockReservation {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(&self.key) {
            entry.users = entry.users.saturating_sub(1);
            if entry.users == 0 {
                map.remove(&self.key);
            }
        }
    }
}

/// Exclusive per-destination-path async guard ensuring only one task reads/writes
/// a target's `.part` and `.part.meta` files at a time.
pub struct TargetLockGuard {
    // `_permit` must drop before `_reservation` so the semaphore is released while tracked.
    _permit: SemaphorePermit,
    _reservation: TargetLockReservation,
}

fn normalize_target_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };

    // Walk up to the deepest existing ancestor so symlinks/junctions/verbatim prefixes resolve.
    let mut existing = absolute.as_path();
    let mut suffix = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            suffix.push(name.to_os_string());
        }
        let Some(parent) = existing.parent() else {
            break;
        };
        if parent == existing {
            break;
        }
        existing = parent;
    }

    let base = fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    let mut resolved = PathBuf::new();
    for comp in base.components().chain(
        suffix
            .iter()
            .rev()
            .flat_map(|s| Path::new(s).components()),
    ) {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other.as_os_str()),
        }
    }

    #[cfg(windows)]
    {
        PathBuf::from(resolved.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        resolved
    }
}

// ---------------------------------------------------------------------------
// Unified Download Scheduler
// ---------------------------------------------------------------------------

/// Global download scheduler enforcing concurrency limits, per-target file exclusivity,
/// bandwidth throttling, proxy configuration, retries, and failed-task queueing.
pub struct DownloadScheduler {
    policy: RwLock<DownloadPolicy>,
    semaphore: AsyncSemaphore,
    rate_limiter: Arc<RateLimiter>,
    failed_queue: Arc<Mutex<FailedDownloadQueue>>,
    active_targets: Arc<Mutex<HashMap<PathBuf, TargetLockEntry>>>,
    active_downloads: Arc<AtomicUsize>,
    peak_active_downloads: Arc<AtomicUsize>,
    allow_http_loopback: bool,
}

impl DownloadScheduler {
    pub fn new(policy: DownloadPolicy) -> Self {
        let normalized = policy.normalized();
        let rate_limiter = Arc::new(RateLimiter::new(normalized.speed_limit_kbps));
        let semaphore = AsyncSemaphore::new(normalized.max_concurrency);
        Self {
            policy: RwLock::new(normalized),
            semaphore,
            rate_limiter,
            failed_queue: Arc::new(Mutex::new(FailedDownloadQueue::new())),
            active_targets: Arc::new(Mutex::new(HashMap::new())),
            active_downloads: Arc::new(AtomicUsize::new(0)),
            peak_active_downloads: Arc::new(AtomicUsize::new(0)),
            allow_http_loopback: false,
        }
    }

    /// Explicitly opts into allowing `http://` loopback URLs (intended for local tests).
    pub fn with_allow_http_loopback(mut self, allow: bool) -> Self {
        self.allow_http_loopback = allow;
        self
    }

    pub fn policy(&self) -> DownloadPolicy {
        self.policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Validates and atomically applies an updated policy at runtime.
    ///
    /// Holds the policy write lock across semaphore, rate-limiter, and published-policy
    /// updates so concurrent callers cannot interleave into mismatched states.
    pub fn update_policy(&self, policy: DownloadPolicy) -> Result<(), DownloadError> {
        policy.validate()?;
        let normalized = policy.normalized();
        let mut policy_guard = self.policy.write().unwrap_or_else(|e| e.into_inner());
        self.semaphore.set_max_permits(normalized.max_concurrency);
        self.rate_limiter
            .set_limit_kbps(normalized.speed_limit_kbps);
        *policy_guard = normalized;
        Ok(())
    }

    pub fn active_count(&self) -> usize {
        self.active_downloads.load(Ordering::Acquire)
    }

    pub fn peak_active_count(&self) -> usize {
        self.peak_active_downloads.load(Ordering::Acquire)
    }

    pub fn rate_limiter(&self) -> Arc<RateLimiter> {
        Arc::clone(&self.rate_limiter)
    }

    pub fn failed_queue(&self) -> Arc<Mutex<FailedDownloadQueue>> {
        Arc::clone(&self.failed_queue)
    }

    pub fn build_client(&self, user_agent: &str) -> Result<Client, DownloadError> {
        self.policy()
            .build_client_with_options(user_agent, self.allow_http_loopback)
    }

    /// Acquires an exclusive lock for the normalized destination path.
    pub async fn acquire_target_lock(&self, dest_path: &Path) -> TargetLockGuard {
        let key = normalize_target_path(dest_path);
        let semaphore = {
            let mut map = self.active_targets.lock().unwrap_or_else(|e| e.into_inner());
            let entry = map.entry(key.clone()).or_insert_with(|| TargetLockEntry {
                semaphore: Arc::new(AsyncSemaphore::new(1)),
                users: 0,
            });
            entry.users += 1;
            Arc::clone(&entry.semaphore)
        };
        let reservation = TargetLockReservation {
            map: Arc::clone(&self.active_targets),
            key,
            semaphore,
        };
        let permit = reservation.semaphore.acquire().await;
        TargetLockGuard {
            _permit: permit,
            _reservation: reservation,
        }
    }

    /// Acquires one global concurrency slot, updating active/peak counters atomically.
    pub async fn acquire_permit(&self) -> SchedulerPermit {
        let permit = self.semaphore.acquire().await;
        let current = self.active_downloads.fetch_add(1, Ordering::AcqRel) + 1;
        let mut peak = self.peak_active_downloads.load(Ordering::Acquire);
        while current > peak {
            match self.peak_active_downloads.compare_exchange_weak(
                peak,
                current,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => peak = actual,
            }
        }
        SchedulerPermit {
            _permit: permit,
            active_count: Arc::clone(&self.active_downloads),
        }
    }

    /// Executes an async download task under per-target exclusivity and the scheduler's
    /// concurrency limit with automatic retry and exponential backoff on retryable errors.
    ///
    /// Terminal failures are recorded into `self.failed_queue()`.
    pub async fn download_task(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
        on_progress: Option<&(dyn Fn(u64, Option<u64>) + Send + Sync)>,
    ) -> Result<DownloadOutcome, DownloadError> {
        if cancel.load(Ordering::Relaxed) {
            let err = DownloadError::cancelled("下载已取消");
            self.failed_queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_failure(&request, &err, 1);
            return Err(err);
        }

        // Acquire the per-target lock BEFORE taking a global concurrency slot so duplicate
        // destinations serialize cleanly without starving unrelated downloads or racing on `.part`.
        let _target_lock = self.acquire_target_lock(&request.dest_path).await;
        if cancel.load(Ordering::Relaxed) {
            let err = DownloadError::cancelled("下载已取消");
            self.failed_queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_failure(&request, &err, 1);
            return Err(err);
        }

        let _permit = self.acquire_permit().await;
        // Read policy after acquiring a slot so queued tasks pick up live updates.
        let policy = self.policy();
        let max_attempts = policy.max_retries.saturating_add(1);

        let mut last_err = DownloadError::network_timeout("未知下载错误");
        for attempt in 0..max_attempts {
            if cancel.load(Ordering::Relaxed) {
                let err = DownloadError::cancelled("下载已取消");
                self.failed_queue
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .record_failure(&request, &err, attempt + 1);
                return Err(err);
            }

            let res = download_with_resume_with_options(
                client,
                &request,
                policy.enable_resume,
                Some(self.rate_limiter.as_ref()),
                cancel,
                on_progress,
                self.allow_http_loopback,
            )
            .await;

            match res {
                Ok(outcome) => {
                    self.failed_queue
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&request.id);
                    return Ok(outcome);
                }
                Err(err) => {
                    let should_retry = err.is_retryable() && attempt + 1 < max_attempts;
                    last_err = err;
                    if !should_retry {
                        self.failed_queue
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .record_failure(&request, &last_err, attempt + 1);
                        return Err(last_err);
                    }
                    let delay = backoff_delay(
                        attempt,
                        Duration::from_millis(DEFAULT_BACKOFF_BASE_MS),
                        Duration::from_millis(DEFAULT_BACKOFF_MAX_MS),
                    );
                    if let Err(cancel_err) = sleep_cancellable(delay, cancel).await {
                        self.failed_queue
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .record_failure(&request, &cancel_err, attempt + 1);
                        return Err(cancel_err);
                    }
                }
            }
        }

        self.failed_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_failure(&request, &last_err, max_attempts);
        Err(last_err)
    }

    /// Drains failed tasks from the queue and retries them concurrently under this scheduler.
    pub async fn retry_failed_downloads(
        &self,
        client: &Client,
        include_non_retryable: bool,
        cancel: &AtomicBool,
    ) -> Vec<(String, Result<DownloadOutcome, DownloadError>)> {
        let requests = {
            let mut queue = self.failed_queue.lock().unwrap_or_else(|e| e.into_inner());
            if include_non_retryable {
                queue.take_all_requests()
            } else {
                queue.take_retryable_requests()
            }
        };
        let concurrency = self.policy().max_concurrency;
        stream::iter(requests)
            .map(|req| {
                let id = req.id.clone();
                async move {
                    let res = self.download_task(client, req, cancel, None).await;
                    (id, res)
                }
            })
            .buffer_unordered(concurrency)
            .collect()
            .await
    }
}

// ---------------------------------------------------------------------------
// Resumable HTTP Downloader (Range + If-Range / 206 Partial / 200 Fallback)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PartMeta {
    url: String,
    etag: Option<String>,
    last_modified: Option<String>,
    total_size: Option<u64>,
}

fn part_path_for(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

fn meta_path_for(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part.meta");
    dest.with_file_name(name)
}

fn cleanup_partial_files(part_path: &Path, meta_path: &Path) {
    let _ = fs::remove_file(part_path);
    let _ = fs::remove_file(meta_path);
}

fn read_part_meta(meta_path: &Path) -> Option<PartMeta> {
    let bytes = fs::read(meta_path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_part_meta(meta_path: &Path, meta: &PartMeta) {
    let Ok(bytes) = serde_json::to_vec(meta) else {
        let _ = fs::remove_file(meta_path);
        return;
    };
    let tmp_name = format!(
        "{}.tmp.{}",
        meta_path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4().simple()
    );
    let tmp_path = meta_path.with_file_name(tmp_name);
    let write_res = File::create(&tmp_path).and_then(|mut f| {
        f.write_all(&bytes)?;
        f.sync_data()
    });
    if write_res.is_ok() {
        if fs::rename(&tmp_path, meta_path).is_err() {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::remove_file(meta_path);
        }
    } else {
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_file(meta_path);
    }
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
    if trimmed.is_empty() || trimmed.starts_with("W/") || trimmed.starts_with("w/") {
        return None;
    }
    Some(trimmed.to_owned())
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

fn hash_existing_file(path: &Path) -> Result<(Sha256, Sha512, u64), DownloadError> {
    let mut file = File::open(path)
        .map_err(|e| DownloadError::disk_io(format!("读取断点缓存文件失败: {e}")))?;
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| DownloadError::disk_io(format!("读取断点缓存文件失败: {e}")))?;
        if n == 0 {
            break;
        }
        sha256.update(&buf[..n]);
        sha512.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((sha256, sha512, total))
}

fn finalize_part_file(part_path: &Path, meta_path: &Path, dest_path: &Path) -> Result<(), DownloadError> {
    // Prefer same-directory atomic replacement without removing the existing destination first.
    match fs::rename(part_path, dest_path) {
        Ok(()) => {
            let _ = fs::remove_file(meta_path);
            Ok(())
        }
        Err(rename_err) => {
            if dest_path.exists() && rename_err.kind() == std::io::ErrorKind::AlreadyExists {
                let backup_name = format!(
                    "{}.bak.{}",
                    dest_path.file_name().unwrap_or_default().to_string_lossy(),
                    uuid::Uuid::new_v4().simple()
                );
                let backup_path = dest_path.with_file_name(backup_name);
                fs::rename(dest_path, &backup_path)
                    .map_err(|e| DownloadError::disk_io(format!("备份旧目标文件失败: {e}")))?;
                match fs::rename(part_path, dest_path) {
                    Ok(()) => {
                        let _ = fs::remove_file(&backup_path);
                        let _ = fs::remove_file(meta_path);
                        Ok(())
                    }
                    Err(e) => match fs::rename(&backup_path, dest_path) {
                        Ok(()) => Err(DownloadError::disk_io(format!(
                            "提交下载文件失败（已回滚旧目标文件）: {e}"
                        ))),
                        Err(rollback_err) => Err(DownloadError::disk_io(format!(
                            "提交下载文件失败且回滚失败（备份保留于 {}）: {e}; rollback: {rollback_err}",
                            backup_path.display()
                        ))),
                    },
                }
            } else {
                Err(DownloadError::disk_io(format!("提交下载文件失败: {rename_err}")))
            }
        }
    }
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
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::cancelled("下载已取消"));
    }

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

    let mut allow_resume = enable_resume;
    let mut retried_after_416 = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::cancelled("下载已取消"));
        }

        let mut existing_size = 0u64;
        let mut if_range_validator: Option<String> = None;
        let mut saved_etag: Option<String> = None;
        let mut saved_last_modified: Option<String> = None;

        if allow_resume && part_path.exists() {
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
                let exceeds_expected = request
                    .expected_size
                    .is_some_and(|exp| on_disk_size > exp);
                let exceeds_meta = m.total_size.is_some_and(|ts| on_disk_size > ts);
                if on_disk_size == 0 || exceeds_expected || exceeds_meta {
                    cleanup_partial_files(&part_path, &meta_path);
                } else {
                    existing_size = on_disk_size;
                    saved_etag = m.etag.as_deref().and_then(parse_strong_etag);
                    saved_last_modified = m
                        .last_modified
                        .map(|v| v.trim().to_owned())
                        .filter(|s| !s.is_empty());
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
        if sent_range {
            req_builder = req_builder.header(RANGE, format!("bytes={existing_size}-"));
            if let Some(validator) = if_range_validator.as_deref() {
                req_builder = req_builder.header(IF_RANGE, validator);
            }
        }

        let resp = req_builder.send().await.map_err(|e| classify_reqwest_error(&e))?;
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

        if status == StatusCode::RANGE_NOT_SATISFIABLE && sent_range && !retried_after_416 {
            // Only commit cached `.part` on 416 when caller supplied expected_hash AND
            // both exact file size and full-file hash match completely.
            if let (Some(expected_size), Some(expected_hash)) =
                (request.expected_size, request.expected_hash.as_ref())
            {
                if expected_size == existing_size {
                    if let Ok((s256, s512, total)) = hash_existing_file(&part_path) {
                        let sha256_hex = hex::encode(s256.finalize());
                        let sha512_hex = hex::encode(s512.finalize());
                        if total == expected_size && expected_hash.matches(&sha256_hex, &sha512_hex)
                        {
                            finalize_part_file(&part_path, &meta_path, &request.dest_path)?;
                            if let Some(cb) = on_progress {
                                cb(total, Some(total));
                            }
                            return Ok(DownloadOutcome {
                                dest_path: request.dest_path.clone(),
                                bytes_written: total,
                                resumed_from: existing_size,
                                fell_back_to_full: false,
                                sha256: sha256_hex,
                                sha512: sha512_hex,
                                etag: etag.or(saved_etag),
                            });
                        }
                    }
                }
            }
            cleanup_partial_files(&part_path, &meta_path);
            allow_resume = false;
            retried_after_416 = true;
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
        let mut fell_back_to_full = false;
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        let mut total_bytes_expected = request.expected_size;
        let mut expected_range_bytes: Option<u64> = None;
        let mut expected_range_total: Option<u64> = None;

        let mut file = if status == StatusCode::PARTIAL_CONTENT {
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
            let (start, end, range_total) = parse_content_range(content_range).ok_or_else(|| {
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
            if let Some(old_etag) = saved_etag.as_deref() {
                if raw_etag_count > 1 || (raw_etag_count == 1 && etag.is_none()) {
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(
                        "206 响应 ETag 降级为弱 ETag 或存在冲突头，拒绝拼接",
                    ));
                }
                if let Some(new_etag) = etag.as_deref() {
                    if old_etag != new_etag {
                        cleanup_partial_files(&part_path, &meta_path);
                        return Err(DownloadError::hash_mismatch(
                            "206 响应 ETag 与断点记录不一致，拒绝拼接",
                        ));
                    }
                }
            }
            if total_bytes_expected.is_none() {
                total_bytes_expected = range_total;
            }
            expected_range_bytes = Some(chunk_len_expected);
            expected_range_total = range_total;

            let (h256, h512, hashed_len) = hash_existing_file(&part_path)?;
            if hashed_len != existing_size {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::disk_io("断点缓存文件长度发生变化，需要重新下载"));
            }
            sha256 = h256;
            sha512 = h512;
            resumed_from = existing_size;
            OpenOptions::new()
                .append(true)
                .open(&part_path)
                .map_err(|e| DownloadError::disk_io(format!("打开断点缓存文件失败: {e}")))?
        } else {
            if sent_range {
                fell_back_to_full = true;
            }
            // Drop any stale metadata before truncating `.part` for a fresh full download.
            let _ = fs::remove_file(&meta_path);
            if total_bytes_expected.is_none() {
                total_bytes_expected = resp.content_length();
            }
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .map_err(|e| DownloadError::disk_io(format!("创建临时下载文件失败: {e}")))?
        };

        if let (Some(exp), Some(content_len)) = (request.expected_size, resp.content_length()) {
            let projected = resumed_from.saturating_add(content_len);
            if projected != exp {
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

        if enable_resume {
            write_part_meta(
                &meta_path,
                &PartMeta {
                    url: request.url.clone(),
                    etag: effective_etag,
                    last_modified: effective_last_modified,
                    total_size: total_bytes_expected,
                },
            );
        }

        let mut downloaded = resumed_from;
        let mut received_bytes = 0u64;
        if let Some(cb) = on_progress {
            cb(downloaded, total_bytes_expected);
        }

        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                let _ = file.flush();
                if !enable_resume {
                    cleanup_partial_files(&part_path, &meta_path);
                }
                return Err(DownloadError::cancelled("下载已取消"));
            }

            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    drop(file);
                    if !enable_resume {
                        cleanup_partial_files(&part_path, &meta_path);
                    }
                    return Err(classify_reqwest_error(&e));
                }
            };
            if let Some(limiter) = rate_limiter {
                if let Err(err) = limiter.acquire(chunk.len(), Some(cancel)).await {
                    let _ = file.flush();
                    if !enable_resume {
                        cleanup_partial_files(&part_path, &meta_path);
                    }
                    return Err(err);
                }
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
            sha256.update(&chunk);
            sha512.update(&chunk);
            received_bytes = received_bytes.saturating_add(chunk.len() as u64);
            downloaded = downloaded.saturating_add(chunk.len() as u64);

            if let Some(cb) = on_progress {
                cb(downloaded, total_bytes_expected);
            }
        }

        file.flush()
            .map_err(|e| DownloadError::disk_io(format!("刷新下载文件缓冲失败: {e}")))?;
        let _ = file.sync_data();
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

        if let Some(exp) = request.expected_size {
            if downloaded != exp {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "{} 下载体积不匹配：预期 {exp} 字节，实际 {downloaded} 字节",
                    request.label
                )));
            }
        }

        let sha256_hex = hex::encode(sha256.finalize());
        let sha512_hex = hex::encode(sha512.finalize());

        if let Some(expected_hash) = request.expected_hash.as_ref() {
            if !expected_hash.matches(&sha256_hex, &sha512_hex) {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "{} {} 校验失败",
                    request.label,
                    expected_hash.label()
                )));
            }
        }

        finalize_part_file(&part_path, &meta_path, &request.dest_path)?;

        return Ok(DownloadOutcome {
            dest_path: request.dest_path.clone(),
            bytes_written: downloaded,
            resumed_from,
            fell_back_to_full,
            sha256: sha256_hex,
            sha512: sha512_hex,
            etag,
        });
    }
}

// ---------------------------------------------------------------------------
// Comprehensive Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    #[derive(Clone)]
    struct RecordedRequest {
        headers: HashMap<String, String>,
    }

    fn spawn_http_server<F>(max_requests: usize, handler: F) -> (String, Arc<Mutex<Vec<RecordedRequest>>>, thread::JoinHandle<()>)
    where
        F: Fn(usize, &HashMap<String, String>) -> (u16, &'static str, Vec<(&'static str, String)>, Vec<u8>)
            + Send
            + Sync
            + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("local addr");
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let recorded_clone = Arc::clone(&recorded);
        let handler = Arc::new(handler);

        let handle = thread::spawn(move || {
            for idx in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut headers = HashMap::new();
                let mut line = String::new();
                // Request line
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    }
                }
                recorded_clone
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(RecordedRequest {
                        headers: headers.clone(),
                    });

                let (status, reason, resp_headers, body) = handler(idx, &headers);
                let mut head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (k, v) in resp_headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });

        (format!("http://{addr}/asset.bin"), recorded, handle)
    }

    fn sha256_hex(data: &[u8]) -> String {
        hex::encode(Sha256::digest(data))
    }

    fn sha512_hex(data: &[u8]) -> String {
        hex::encode(Sha512::digest(data))
    }

    #[test]
    fn policy_defaults_normalization_and_validation() {
        let default = DownloadPolicy::default();
        assert_eq!(default.max_concurrency, 6);
        assert_eq!(default.speed_limit_kbps, None);
        assert_eq!(default.proxy_mode, ProxyMode::System);
        assert!(default.enable_resume);
        assert_eq!(default.max_retries, 3);
        assert!(default.validate().is_ok());

        let normalized = DownloadPolicy {
            max_concurrency: 99,
            speed_limit_kbps: Some(0),
            proxy_mode: ProxyMode::Direct,
            custom_proxy_url: Some("   ".to_owned()),
            enable_resume: false,
            max_retries: 2,
        }
        .normalized();
        assert_eq!(normalized.max_concurrency, 16);
        assert_eq!(normalized.speed_limit_kbps, None);
        assert_eq!(normalized.custom_proxy_url, None);
        assert_eq!(normalized.effective_speed_limit_bps(), None);

        let zero = DownloadPolicy {
            max_concurrency: 0,
            ..Default::default()
        };
        assert!(zero.validate().is_err());
        assert_eq!(zero.normalized().max_concurrency, 1);

        let capped = DownloadPolicy {
            speed_limit_kbps: Some(512),
            ..Default::default()
        };
        assert_eq!(capped.effective_speed_limit_bps(), Some(512 * 1024));
    }

    #[test]
    fn custom_proxy_url_validation() {
        assert!(validate_proxy_url("http://127.0.0.1:7890").is_ok());
        assert!(validate_proxy_url("https://proxy.example.com:8443").is_ok());
        assert!(validate_proxy_url("http://user:pass@proxy.local:8080").is_ok());

        assert_eq!(validate_proxy_url("").unwrap_err().kind, DownloadErrorKind::ProxyError);
        assert_eq!(validate_proxy_url("   ").unwrap_err().kind, DownloadErrorKind::ProxyError);
        assert_eq!(
            validate_proxy_url("socks5://127.0.0.1:1080").unwrap_err().kind,
            DownloadErrorKind::ProxyError
        );
        assert_eq!(
            validate_proxy_url("ftp://proxy.local:21").unwrap_err().kind,
            DownloadErrorKind::ProxyError
        );
        assert_eq!(
            validate_proxy_url("http://127.0.0.1:7890?bad=1").unwrap_err().kind,
            DownloadErrorKind::ProxyError
        );
        assert_eq!(
            validate_proxy_url("http://127.0.0.1:7890#frag").unwrap_err().kind,
            DownloadErrorKind::ProxyError
        );
        assert_eq!(
            validate_proxy_url("http://127.0.0.1:7890\r\nEvil: 1").unwrap_err().kind,
            DownloadErrorKind::ProxyError
        );

        let bad_policy = DownloadPolicy {
            proxy_mode: ProxyMode::Custom,
            custom_proxy_url: Some("socks5://127.0.0.1:1080".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            bad_policy.validate().unwrap_err().kind,
            DownloadErrorKind::ProxyError
        );
    }

    #[test]
    fn error_classification_and_retryability() {
        assert!(DownloadErrorKind::NetworkTimeout.is_retryable());
        assert!(DownloadErrorKind::Http5xx.is_retryable());
        assert!(DownloadErrorKind::HashMismatch.is_retryable());
        assert!(!DownloadErrorKind::Http4xx.is_retryable());
        assert!(!DownloadErrorKind::DiskIo.is_retryable());
        assert!(!DownloadErrorKind::Cancelled.is_retryable());
        assert!(!DownloadErrorKind::ProxyError.is_retryable());

        assert!(!DownloadError::from_http_status(404, "not found").is_retryable());
        assert!(!DownloadError::from_http_status(403, "forbidden").is_retryable());
        assert!(DownloadError::from_http_status(408, "timeout").is_retryable());
        assert!(DownloadError::from_http_status(429, "rate limited").is_retryable());
        assert!(DownloadError::from_http_status(502, "bad gateway").is_retryable());
        assert_eq!(
            DownloadError::from_http_status(503, "unavailable").kind,
            DownloadErrorKind::Http5xx
        );

        assert_eq!(
            backoff_delay(0, Duration::from_millis(200), Duration::from_secs(1)),
            Duration::from_millis(200)
        );
        assert_eq!(
            backoff_delay(2, Duration::from_millis(200), Duration::from_secs(1)),
            Duration::from_millis(800)
        );
        assert_eq!(
            backoff_delay(10, Duration::from_millis(200), Duration::from_secs(1)),
            Duration::from_secs(1)
        );
    }

    #[test]
    fn parse_content_range_validation() {
        assert_eq!(parse_content_range("bytes 10-99/100"), Some((10, 99, Some(100))));
        assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, 0, None)));
        assert_eq!(parse_content_range("bytes 50-10/100"), None);
        assert_eq!(parse_content_range("bytes 10-100/100"), None);
        assert_eq!(parse_content_range("items 0-10/20"), None);
        assert_eq!(parse_content_range("malformed"), None);
    }

    #[test]
    fn scheduler_enforces_concurrency_cap_and_handles_drop() {
        let scheduler = Arc::new(DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 3,
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }));

        tauri::async_runtime::block_on(async {
            let futs = (0..12).map(|_| {
                let sched = Arc::clone(&scheduler);
                async move {
                    let _permit = sched.acquire_permit().await;
                    sleep_async(Duration::from_millis(30)).await;
                }
            });
            stream::iter(futs).buffer_unordered(12).collect::<Vec<_>>().await;
        });

        assert_eq!(scheduler.active_count(), 0);
        assert!(
            scheduler.peak_active_count() <= 3,
            "peak active {} exceeded cap 3",
            scheduler.peak_active_count()
        );
        assert!(scheduler.peak_active_count() >= 2);

        // Verify dropped waiting future doesn't block subsequent acquirers.
        let tiny = DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 1,
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        });
        tauri::async_runtime::block_on(async {
            let held = tiny.acquire_permit().await;
            let mut waiter = Box::pin(tiny.acquire_permit());
            let waker = futures_util::task::noop_waker();
            let mut cx = Context::from_waker(&waker);
            assert!(waiter.as_mut().poll(&mut cx).is_pending());
            drop(waiter);
            drop(held);
            let next = tiny.acquire_permit().await;
            assert_eq!(tiny.active_count(), 1);
            drop(next);
            assert_eq!(tiny.active_count(), 0);
        });
    }

    #[test]
    fn token_bucket_rate_limiter_math_and_async_throttling() {
        let unlimited = RateLimiter::new(None);
        assert_eq!(unlimited.reserve(1_000_000), Duration::ZERO);

        let limiter = RateLimiter::new(Some(64)); // 64 KiB/s -> capacity 64 KiB
        let t0 = Instant::now();
        // Full burst succeeds immediately.
        assert_eq!(limiter.reserve_at(64 * 1024, t0), Duration::ZERO);
        // Next 32 KiB requires 0.5 seconds.
        let wait = limiter.reserve_at(32 * 1024, t0);
        assert!(
            wait >= Duration::from_millis(480) && wait <= Duration::from_millis(520),
            "unexpected wait: {wait:?}"
        );
        // After 1 second refill, budget is replenished.
        assert_eq!(limiter.reserve_at(16 * 1024, t0 + Duration::from_secs(1)), Duration::ZERO);

        // Async acquire respects cancellation immediately.
        let cancel = AtomicBool::new(true);
        let res = tauri::async_runtime::block_on(limiter.acquire(1024, Some(&cancel)));
        assert_eq!(res.unwrap_err().kind, DownloadErrorKind::Cancelled);

        // Live limit update to unlimited clears waiting.
        limiter.set_limit_kbps(Some(0));
        assert_eq!(limiter.limit_bps(), None);
        assert_eq!(limiter.reserve(10_000_000), Duration::ZERO);

        // Wall-clock pacing check with tight burst.
        let paced = RateLimiter::new(Some(100)); // 100 KiB/s, burst 100 KiB
        let _ = paced.reserve(100 * 1024); // drain burst
        let start = Instant::now();
        tauri::async_runtime::block_on(paced.acquire(15 * 1024, None)).expect("paced acquire");
        assert!(
            start.elapsed() >= Duration::from_millis(100),
            "elapsed {:?} was too fast for 15 KiB @ 100 KiB/s",
            start.elapsed()
        );
    }

    #[test]
    fn download_with_resume_supports_206_partial_content() {
        let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        let expected_sha256 = sha256_hex(&payload);
        let expected_sha512 = sha512_hex(&payload);
        let split = 1500usize;
        let payload_srv = payload.clone();

        let (url, recorded, handle) = spawn_http_server(1, move |_idx, headers| {
            let range = headers.get("range").cloned().unwrap_or_default();
            let offset: usize = range
                .strip_prefix("bytes=")
                .and_then(|r| r.strip_suffix('-'))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let slice = payload_srv[offset..].to_vec();
            let end = payload_srv.len() - 1;
            (
                206,
                "Partial Content",
                vec![
                    ("Content-Range", format!("bytes {offset}-{end}/{}", payload_srv.len())),
                    ("ETag", "\"etag-v1\"".to_owned()),
                ],
                slice,
            )
        });

        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("mod.jar");
        fs::write(part_path_for(&dest), &payload[..split]).expect("seed partial");
        write_part_meta(
            &meta_path_for(&dest),
            &PartMeta {
                url: url.clone(),
                etag: Some("\"etag-v1\"".to_owned()),
                last_modified: None,
                total_size: Some(payload.len() as u64),
            },
        );

        let policy = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        };
        let client = policy
            .build_client_with_options("CraftShelf-Test", true)
            .expect("client");
        let cancel = AtomicBool::new(false);
        let req = DownloadRequest {
            id: "mod-resume".to_owned(),
            url,
            dest_path: dest.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha512(expected_sha512.clone())),
            label: "测试模组".to_owned(),
        };

        let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req, true, None, &cancel, None, true,
        ))
        .expect("resume download");
        handle.join().expect("server thread");

        let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(reqs[0].headers.get("range").map(String::as_str), Some("bytes=1500-"));
        assert_eq!(reqs[0].headers.get("if-range").map(String::as_str), Some("\"etag-v1\""));

        assert_eq!(outcome.resumed_from, split as u64);
        assert!(!outcome.fell_back_to_full);
        assert_eq!(outcome.bytes_written, payload.len() as u64);
        assert_eq!(outcome.sha256, expected_sha256);
        assert_eq!(outcome.sha512, expected_sha512);
        assert_eq!(fs::read(&dest).expect("read dest"), payload);
        assert!(!part_path_for(&dest).exists());
        assert!(!meta_path_for(&dest).exists());
    }

    #[test]
    fn download_with_resume_falls_back_on_200_ok() {
        let payload = b"full-replacement-body-after-etag-change".to_vec();
        let payload_srv = payload.clone();
        let (url, _recorded, handle) = spawn_http_server(1, move |_idx, _headers| {
            (
                200,
                "OK",
                vec![("ETag", "\"etag-v2\"".to_owned())],
                payload_srv.clone(),
            )
        });

        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("fallback.jar");
        fs::write(part_path_for(&dest), b"stale-prefix").expect("seed stale part");
        write_part_meta(
            &meta_path_for(&dest),
            &PartMeta {
                url: url.clone(),
                etag: Some("\"etag-v1\"".to_owned()),
                last_modified: None,
                total_size: Some(payload.len() as u64),
            },
        );

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);
        let req = DownloadRequest {
            id: "mod-fallback".to_owned(),
            url,
            dest_path: dest.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "回退测试".to_owned(),
        };

        let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req, true, None, &cancel, None, true,
        ))
        .expect("fallback download");
        handle.join().expect("server thread");

        assert_eq!(outcome.resumed_from, 0);
        assert!(outcome.fell_back_to_full);
        assert_eq!(fs::read(&dest).expect("read dest"), payload);
    }

    #[test]
    fn download_with_resume_rejects_bad_206_content_range() {
        let (url, _recorded, handle) = spawn_http_server(1, move |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![("Content-Range", "bytes 0-9/100".to_owned())],
                b"0123456789".to_vec(),
            )
        });

        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("bad-range.jar");
        fs::write(part_path_for(&dest), b"abcdef").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest),
            &PartMeta {
                url: url.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(100),
            },
        );

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);
        let req = DownloadRequest {
            id: "bad-range".to_owned(),
            url,
            dest_path: dest.clone(),
            expected_size: Some(100),
            expected_hash: None,
            label: "错误偏移".to_owned(),
        };

        let err = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        handle.join().expect("server thread");

        assert_eq!(err.kind, DownloadErrorKind::HashMismatch);
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());
    }

    #[test]
    fn download_with_resume_handles_416_stale_part_by_restarting_full() {
        let payload = b"fresh-after-416".to_vec();
        let payload_srv = payload.clone();
        let (url, recorded, handle) = spawn_http_server(2, move |idx, _headers| {
            if idx == 0 {
                (416, "Range Not Satisfiable", vec![], Vec::new())
            } else {
                (200, "OK", vec![], payload_srv.clone())
            }
        });

        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("recovered.jar");
        // Seed a partial smaller than expected_size with valid meta so Range is sent and triggers 416.
        fs::write(part_path_for(&dest), b"stale-part").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest),
            &PartMeta {
                url: url.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(payload.len() as u64),
            },
        );

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);
        let req = DownloadRequest {
            id: "recover-416".to_owned(),
            url,
            dest_path: dest.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "416恢复".to_owned(),
        };

        let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req, true, None, &cancel, None, true,
        ))
        .expect("416 recovery");
        handle.join().expect("server thread");

        let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].headers.get("range").map(String::as_str), Some("bytes=10-"));
        assert!(!reqs[1].headers.contains_key("range"));

        assert_eq!(outcome.resumed_from, 0);
        assert_eq!(fs::read(&dest).expect("read dest"), payload);
    }

    #[test]
    fn download_with_resume_verifies_hash_and_size_strictly() {
        let payload = b"corrupt-payload".to_vec();
        let payload_srv = payload.clone();
        let (url, _recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
            (200, "OK", vec![], payload_srv.clone())
        });

        let dir = tempdir().expect("tempdir");
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);

        let dest_hash = dir.path().join("bad-hash.jar");
        let req_hash = DownloadRequest {
            id: "bad-hash".to_owned(),
            url: url.clone(),
            dest_path: dest_hash.clone(),
            expected_size: None,
            expected_hash: Some(ExpectedHash::Sha256("00".repeat(32))),
            label: "哈希错误".to_owned(),
        };
        let err_hash = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_hash, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        assert_eq!(err_hash.kind, DownloadErrorKind::HashMismatch);
        assert!(!dest_hash.exists());
        assert!(!part_path_for(&dest_hash).exists());

        let dest_size = dir.path().join("bad-size.jar");
        let req_size = DownloadRequest {
            id: "bad-size".to_owned(),
            url,
            dest_path: dest_size.clone(),
            expected_size: Some(999),
            expected_hash: None,
            label: "大小错误".to_owned(),
        };
        let err_size = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_size, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        handle.join().expect("server thread");
        assert_eq!(err_size.kind, DownloadErrorKind::HashMismatch);
        assert!(!dest_size.exists());
        assert!(!part_path_for(&dest_size).exists());
    }

    #[test]
    fn failed_queue_dedup_selective_retry_and_scheduler_retry() {
        let payload = b"retry-ok".to_vec();
        let payload_srv = payload.clone();
        let (url, _recorded, handle) = spawn_http_server(1, move |_idx, _headers| {
            (200, "OK", vec![], payload_srv.clone())
        });

        let dir = tempdir().expect("tempdir");
        let sched = DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 2,
            proxy_mode: ProxyMode::Direct,
            max_retries: 0,
            ..Default::default()
        })
        .with_allow_http_loopback(true);
        let client = sched.build_client("CraftShelf-Test").expect("client");

        let retry_req = DownloadRequest {
            id: "r1".to_owned(),
            url,
            dest_path: dir.path().join("r1.jar"),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "可重试任务".to_owned(),
        };
        let fatal_req = DownloadRequest {
            id: "f1".to_owned(),
            url: "https://example.invalid/missing.jar".to_owned(),
            dest_path: dir.path().join("f1.jar"),
            expected_size: None,
            expected_hash: None,
            label: "不可重试任务".to_owned(),
        };

        {
            let fq = sched.failed_queue();
            let mut guard = fq.lock().unwrap_or_else(|e| e.into_inner());
            guard.record_failure(&retry_req, &DownloadError::network_timeout("t1"), 1);
            guard.record_failure(&retry_req, &DownloadError::from_http_status(503, "t2"), 2);
            guard.record_failure(&fatal_req, &DownloadError::from_http_status(404, "missing"), 1);
            assert_eq!(guard.len(), 2);
        }

        let cancel = AtomicBool::new(false);
        let results = tauri::async_runtime::block_on(
            sched.retry_failed_downloads(&client, false, &cancel),
        );
        handle.join().expect("server thread");

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, "r1");
        assert!(results[0].1.is_ok());

        let remaining = sched.failed_queue().lock().unwrap_or_else(|e| e.into_inner()).list();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "f1");
    }

    #[test]
    fn download_with_resume_preserves_part_on_cancel() {
        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("cancel.jar");
        let part = part_path_for(&dest);
        fs::write(&part, b"keep-me").expect("seed part");

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client("CraftShelf-Test")
        .expect("client");
        let cancel = AtomicBool::new(true);
        let req = DownloadRequest {
            id: "cancel-test".to_owned(),
            url: "http://127.0.0.1:9/unused".to_owned(),
            dest_path: dest,
            expected_size: None,
            expected_hash: None,
            label: "取消测试".to_owned(),
        };

        let err = tauri::async_runtime::block_on(download_with_resume(
            &client, &req, true, None, &cancel, None,
        ))
        .unwrap_err();
        assert_eq!(err.kind, DownloadErrorKind::Cancelled);
        assert!(part.exists());
    }

    #[test]
    fn download_with_resume_cleans_stale_part_on_url_change_and_oversize() {
        let payload = b"clean-fresh-body".to_vec();
        let payload_srv = payload.clone();
        let (url, recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
            (200, "OK", vec![], payload_srv.clone())
        });

        let dir = tempdir().expect("tempdir");
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);

        // Case 1: `.part.meta` points to a different URL -> discard stale partial and do not send Range.
        let dest_url = dir.path().join("url-changed.jar");
        fs::write(part_path_for(&dest_url), b"old-url-bytes").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest_url),
            &PartMeta {
                url: "http://example.invalid/other.jar".to_owned(),
                etag: Some("\"old-etag\"".to_owned()),
                last_modified: None,
                total_size: Some(payload.len() as u64),
            },
        );
        let req_url = DownloadRequest {
            id: "url-change".to_owned(),
            url: url.clone(),
            dest_path: dest_url.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "URL变更测试".to_owned(),
        };
        let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_url, true, None, &cancel, None, true,
        ))
        .expect("fresh download after url change");
        assert_eq!(outcome.resumed_from, 0);
        assert!(!outcome.fell_back_to_full);
        assert_eq!(fs::read(&dest_url).expect("read dest"), payload);

        // Case 2: `.part` is larger than expected_size -> discard immediately without sending Range.
        let dest_over = dir.path().join("oversized.jar");
        fs::write(part_path_for(&dest_over), vec![b'x'; payload.len() + 64]).expect("seed oversize part");
        write_part_meta(
            &meta_path_for(&dest_over),
            &PartMeta {
                url: url.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(payload.len() as u64),
            },
        );
        let req_over = DownloadRequest {
            id: "oversize".to_owned(),
            url,
            dest_path: dest_over.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "超长缓存测试".to_owned(),
        };
        let outcome_over = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_over, true, None, &cancel, None, true,
        ))
        .expect("fresh download after oversize part");
        handle.join().expect("server thread");

        assert_eq!(outcome_over.resumed_from, 0);
        assert_eq!(fs::read(&dest_over).expect("read dest"), payload);

        let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(reqs.len(), 2);
        for req in reqs.iter() {
            assert!(!req.headers.contains_key("range"));
            assert_eq!(
                req.headers.get("accept-encoding").map(String::as_str),
                Some("identity")
            );
        }
    }

    #[test]
    fn scheduler_retries_transient_503_and_records_exhaustion() {
        let payload = b"recovered-after-503".to_vec();
        let payload_srv = payload.clone();
        // Requests 0: 503, 1: 200 (success); 2..=3: 503 (exhaustion with max_retries=1)
        let (url, recorded, handle) = spawn_http_server(4, move |idx, _headers| {
            if idx == 0 || idx >= 2 {
                (503, "Service Unavailable", vec![], Vec::new())
            } else {
                (200, "OK", vec![], payload_srv.clone())
            }
        });

        let dir = tempdir().expect("tempdir");
        let sched = DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 2,
            proxy_mode: ProxyMode::Direct,
            max_retries: 1,
            ..Default::default()
        })
        .with_allow_http_loopback(true);
        let client = sched.build_client("CraftShelf-Test").expect("client");
        let cancel = AtomicBool::new(false);

        let ok_req = DownloadRequest {
            id: "retry-ok".to_owned(),
            url: url.clone(),
            dest_path: dir.path().join("retry-ok.jar"),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "瞬时故障恢复".to_owned(),
        };
        let outcome = tauri::async_runtime::block_on(
            sched.download_task(&client, ok_req, &cancel, None),
        )
        .expect("should recover on second attempt");
        assert_eq!(outcome.bytes_written, payload.len() as u64);
        assert!(sched.failed_queue().lock().unwrap_or_else(|e| e.into_inner()).is_empty());

        let fail_req = DownloadRequest {
            id: "retry-fail".to_owned(),
            url,
            dest_path: dir.path().join("retry-fail.jar"),
            expected_size: None,
            expected_hash: None,
            label: "重试耗尽".to_owned(),
        };
        let err = tauri::async_runtime::block_on(
            sched.download_task(&client, fail_req, &cancel, None),
        )
        .unwrap_err();
        handle.join().expect("server thread");

        assert_eq!(err.kind, DownloadErrorKind::Http5xx);
        assert_eq!(recorded.lock().unwrap_or_else(|e| e.into_inner()).len(), 4);
        let failed = sched.failed_queue().lock().unwrap_or_else(|e| e.into_inner()).list();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].id, "retry-fail");
        assert_eq!(failed[0].attempts, 2);
        assert!(failed[0].retryable);
    }

    #[test]
    fn scheduler_update_policy_raises_concurrency_for_queued_waiters() {
        let sched = DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 1,
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        });
        tauri::async_runtime::block_on(async {
            let p1 = sched.acquire_permit().await;
            let mut w2 = Box::pin(sched.acquire_permit());
            let mut w3 = Box::pin(sched.acquire_permit());
            let waker = futures_util::task::noop_waker();
            let mut cx = Context::from_waker(&waker);
            assert!(w2.as_mut().poll(&mut cx).is_pending());
            assert!(w3.as_mut().poll(&mut cx).is_pending());

            sched
                .update_policy(DownloadPolicy {
                    max_concurrency: 3,
                    proxy_mode: ProxyMode::Direct,
                    ..Default::default()
                })
                .expect("update policy");

            let p2 = w2.await;
            let p3 = w3.await;
            assert_eq!(sched.active_count(), 3);
            drop((p1, p2, p3));
            assert_eq!(sched.active_count(), 0);
        });
    }

    #[test]
    fn rate_limiter_disabling_interrupts_active_sleep() {
        let limiter = Arc::new(RateLimiter::new(Some(16))); // 16 KiB/s, burst 16 KiB
        let _ = limiter.reserve(16 * 1024); // drain burst
        let limiter_bg = Arc::clone(&limiter);
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            limiter_bg.set_limit_kbps(None);
        });

        let start = Instant::now();
        // Without disabling, 32 KiB @ 16 KiB/s would wait ~2 seconds.
        tauri::async_runtime::block_on(limiter.acquire(32 * 1024, None)).expect("acquire");
        trigger.join().expect("trigger thread");
        assert!(
            start.elapsed() < Duration::from_millis(700),
            "expected dynamic unlimited override to exit sleep early, took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn sleep_cancellable_exits_promptly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            cancel_bg.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        let err = tauri::async_runtime::block_on(sleep_cancellable(Duration::from_secs(5), &cancel))
            .unwrap_err();
        trigger.join().expect("trigger thread");
        assert_eq!(err.kind, DownloadErrorKind::Cancelled);
        assert!(start.elapsed() < Duration::from_millis(700));
    }

    #[test]
    fn parse_content_range_rejects_non_strict_digits() {
        assert_eq!(parse_content_range("bytes +0-9/10"), None);
        assert_eq!(parse_content_range("bytes 0-+9/10"), None);
        assert_eq!(parse_content_range("bytes 0-9/+10"), None);
        assert_eq!(parse_content_range("bytes -1-9/10"), None);
        assert_eq!(parse_content_range("bytes 0-9/"), None);
    }

    #[test]
    fn scheduler_serializes_concurrent_downloads_to_same_target() {
        let payload = b"serialized-target-payload".to_vec();
        let payload_srv = payload.clone();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let in_flight_srv = Arc::clone(&in_flight);
        let max_in_flight_srv = Arc::clone(&max_in_flight);

        let (url, _recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
            let cur = in_flight_srv.fetch_add(1, Ordering::AcqRel) + 1;
            let mut prev = max_in_flight_srv.load(Ordering::Acquire);
            while cur > prev {
                match max_in_flight_srv.compare_exchange_weak(
                    prev,
                    cur,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(actual) => prev = actual,
                }
            }
            thread::sleep(Duration::from_millis(80));
            in_flight_srv.fetch_sub(1, Ordering::AcqRel);
            (200, "OK", vec![], payload_srv.clone())
        });

        let dir = tempdir().expect("tempdir");
        let dest_a = dir.path().join("shared.jar");
        let dest_b = dir.path().join("nested").join("..").join("shared.jar");
        fs::write(&dest_a, b"existing-old-content").expect("seed existing dest");

        let sched = Arc::new(
            DownloadScheduler::new(DownloadPolicy {
                max_concurrency: 4,
                proxy_mode: ProxyMode::Direct,
                max_retries: 0,
                ..Default::default()
            })
            .with_allow_http_loopback(true),
        );
        let client = Arc::new(sched.build_client("CraftShelf-Test").expect("client"));
        let cancel = Arc::new(AtomicBool::new(false));
        let expected_hash = ExpectedHash::Sha256(sha256_hex(&payload));

        let req_a = DownloadRequest {
            id: "dup-a".to_owned(),
            url: url.clone(),
            dest_path: dest_a.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(expected_hash.clone()),
            label: "重复A".to_owned(),
        };
        let req_b = DownloadRequest {
            id: "dup-b".to_owned(),
            url,
            dest_path: dest_b,
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(expected_hash),
            label: "重复B".to_owned(),
        };

        let results = tauri::async_runtime::block_on(async {
            let s1 = Arc::clone(&sched);
            let s2 = Arc::clone(&sched);
            let c1 = Arc::clone(&client);
            let c2 = Arc::clone(&client);
            let k1 = Arc::clone(&cancel);
            let k2 = Arc::clone(&cancel);
            let f1 = tauri::async_runtime::spawn(async move {
                s1.download_task(&c1, req_a, &k1, None).await
            });
            let f2 = tauri::async_runtime::spawn(async move {
                s2.download_task(&c2, req_b, &k2, None).await
            });
            (f1.await.expect("join a"), f2.await.expect("join b"))
        });
        handle.join().expect("server thread");

        assert!(results.0.is_ok());
        assert!(results.1.is_ok());
        assert_eq!(max_in_flight.load(Ordering::Acquire), 1);
        assert_eq!(fs::read(&dest_a).expect("read final"), payload);
        assert!(!part_path_for(&dest_a).exists());
        assert!(!meta_path_for(&dest_a).exists());
        assert!(sched.active_targets.lock().unwrap_or_else(|e| e.into_inner()).is_empty());
    }

    #[test]
    fn finalize_part_file_preserves_existing_dest_when_part_missing() {
        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("existing.jar");
        let missing_part = part_path_for(&dest);
        let meta = meta_path_for(&dest);
        fs::write(&dest, b"keep-old-file").expect("seed dest");

        let err = finalize_part_file(&missing_part, &meta, &dest).unwrap_err();
        assert_eq!(err.kind, DownloadErrorKind::DiskIo);
        assert_eq!(fs::read(&dest).expect("old dest intact"), b"keep-old-file");
    }

    #[test]
    fn download_with_resume_discards_part_when_meta_missing_or_corrupt() {
        let payload = b"fresh-payload-after-bad-meta".to_vec();
        let payload_srv = payload.clone();
        let (url, recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
            (200, "OK", vec![], payload_srv.clone())
        });

        let dir = tempdir().expect("tempdir");
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);

        // Case 1: `.part` exists with no `.part.meta`.
        let dest_missing = dir.path().join("missing-meta.jar");
        fs::write(part_path_for(&dest_missing), b"untracked-bytes").expect("seed part");
        let req_missing = DownloadRequest {
            id: "missing-meta".to_owned(),
            url: url.clone(),
            dest_path: dest_missing.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "缺失元数据".to_owned(),
        };
        let out1 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_missing, true, None, &cancel, None, true,
        ))
        .expect("download missing meta");
        assert_eq!(out1.resumed_from, 0);
        assert!(!out1.fell_back_to_full);
        assert_eq!(fs::read(&dest_missing).expect("read"), payload);

        // Case 2: `.part` exists with corrupt JSON in `.part.meta`.
        let dest_corrupt = dir.path().join("corrupt-meta.jar");
        fs::write(part_path_for(&dest_corrupt), b"corrupt-bytes").expect("seed part");
        fs::write(meta_path_for(&dest_corrupt), b"{not-valid-json").expect("seed bad meta");
        let req_corrupt = DownloadRequest {
            id: "corrupt-meta".to_owned(),
            url,
            dest_path: dest_corrupt.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "损坏元数据".to_owned(),
        };
        let out2 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_corrupt, true, None, &cancel, None, true,
        ))
        .expect("download corrupt meta");
        handle.join().expect("server thread");

        assert_eq!(out2.resumed_from, 0);
        assert!(!out2.fell_back_to_full);
        assert_eq!(fs::read(&dest_corrupt).expect("read"), payload);

        let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(reqs.len(), 2);
        assert!(reqs.iter().all(|r| !r.headers.contains_key("range")));
    }

    #[test]
    fn download_with_resume_416_requires_expected_hash_to_commit() {
        let good_payload = b"verified-416-complete".to_vec();
        let good_srv = good_payload.clone();
        // 0: 416 (no hash -> must restart), 1: 200 (fresh),
        // 2: 416 (matching hash -> commits immediately),
        // 3: 416 (mismatched hash -> must restart), 4: 200 (fresh)
        let (url, recorded, handle) = spawn_http_server(5, move |idx, _headers| {
            if idx == 0 || idx == 2 || idx == 3 {
                (416, "Range Not Satisfiable", vec![], Vec::new())
            } else {
                (200, "OK", vec![], good_srv.clone())
            }
        });

        let dir = tempdir().expect("tempdir");
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);

        let seed_part = |dest: &Path, data: &[u8]| {
            fs::write(part_path_for(dest), data).expect("seed part");
            write_part_meta(
                &meta_path_for(dest),
                &PartMeta {
                    url: url.clone(),
                    etag: None,
                    last_modified: None,
                    total_size: Some(good_payload.len() as u64),
                },
            );
        };

        // Case A: no expected_hash -> must NOT commit `.part` on 416; must re-download full.
        let dest_no_hash = dir.path().join("416-no-hash.jar");
        seed_part(&dest_no_hash, &vec![b'X'; good_payload.len()]);
        let req_no_hash = DownloadRequest {
            id: "416-no-hash".to_owned(),
            url: url.clone(),
            dest_path: dest_no_hash.clone(),
            expected_size: Some(good_payload.len() as u64),
            expected_hash: None,
            label: "416无哈希".to_owned(),
        };
        let out_a = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_no_hash, true, None, &cancel, None, true,
        ))
        .expect("416 without hash restarts");
        assert_eq!(out_a.resumed_from, 0);
        assert_eq!(fs::read(&dest_no_hash).expect("read"), good_payload);

        // Case B: exact size + matching expected_hash -> commits immediately on 416.
        let dest_ok_hash = dir.path().join("416-ok-hash.jar");
        seed_part(&dest_ok_hash, &good_payload);
        let req_ok_hash = DownloadRequest {
            id: "416-ok-hash".to_owned(),
            url: url.clone(),
            dest_path: dest_ok_hash.clone(),
            expected_size: Some(good_payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&good_payload))),
            label: "416匹配哈希".to_owned(),
        };
        let out_b = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_ok_hash, true, None, &cancel, None, true,
        ))
        .expect("416 with valid hash commits");
        assert_eq!(out_b.resumed_from, good_payload.len() as u64);
        assert_eq!(fs::read(&dest_ok_hash).expect("read"), good_payload);

        // Case C: exact size + mismatched expected_hash -> must discard and restart.
        let dest_bad_hash = dir.path().join("416-bad-hash.jar");
        seed_part(&dest_bad_hash, &vec![b'Z'; good_payload.len()]);
        let req_bad_hash = DownloadRequest {
            id: "416-bad-hash".to_owned(),
            url,
            dest_path: dest_bad_hash.clone(),
            expected_size: Some(good_payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&good_payload))),
            label: "416错误哈希".to_owned(),
        };
        let out_c = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req_bad_hash, true, None, &cancel, None, true,
        ))
        .expect("416 with bad hash restarts");
        handle.join().expect("server thread");
        assert_eq!(out_c.resumed_from, 0);
        assert_eq!(fs::read(&dest_bad_hash).expect("read"), good_payload);
        assert_eq!(recorded.lock().unwrap_or_else(|e| e.into_inner()).len(), 5);
    }

    #[test]
    fn download_with_resume_rejects_unsolicited_206_incomplete_range_gzip_and_weak_etag() {
        let dir = tempdir().expect("tempdir");
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);

        // Case 1: unsolicited 206 when no Range header was sent.
        let (url_unsol, _rec1, h1) = spawn_http_server(1, |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![("Content-Range", "bytes 0-4/10".to_owned())],
                b"01234".to_vec(),
            )
        });
        let dest1 = dir.path().join("unsolicited-206.jar");
        let req1 = DownloadRequest {
            id: "unsol-206".to_owned(),
            url: url_unsol,
            dest_path: dest1.clone(),
            expected_size: Some(10),
            expected_hash: None,
            label: "未请求206".to_owned(),
        };
        let err1 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req1, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        h1.join().expect("h1");
        assert_eq!(err1.kind, DownloadErrorKind::HashMismatch);
        assert!(!dest1.exists());
        assert!(!part_path_for(&dest1).exists());

        // Case 2: 206 range does not cover total (bytes 5-9/20).
        let (url_inc, _rec2, h2) = spawn_http_server(1, |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![("Content-Range", "bytes 5-9/20".to_owned())],
                b"56789".to_vec(),
            )
        });
        let dest2 = dir.path().join("incomplete-206.jar");
        fs::write(part_path_for(&dest2), b"01234").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest2),
            &PartMeta {
                url: url_inc.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(20),
            },
        );
        let req2 = DownloadRequest {
            id: "inc-206".to_owned(),
            url: url_inc,
            dest_path: dest2.clone(),
            expected_size: Some(20),
            expected_hash: None,
            label: "不完整206".to_owned(),
        };
        let err2 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req2, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        h2.join().expect("h2");
        assert_eq!(err2.kind, DownloadErrorKind::HashMismatch);
        assert!(!part_path_for(&dest2).exists());

        // Case 3: server sends Content-Encoding: gzip -> `.gzip(false)` keeps header intact so we reject it.
        let (url_gz, _rec3, h3) = spawn_http_server(1, |_idx, _headers| {
            // Minimal valid gzip bytes of "abc"
            let gz = vec![
                0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x4b, 0x4c, 0x4a,
                0x06, 0x00, 0xc2, 0x41, 0x24, 0x35, 0x03, 0x00, 0x00, 0x00,
            ];
            (
                206,
                "Partial Content",
                vec![
                    ("Content-Range", format!("bytes 5-{}/{}", 5 + gz.len() - 1, 5 + gz.len())),
                    ("Content-Encoding", "gzip".to_owned()),
                ],
                gz,
            )
        });
        let dest3 = dir.path().join("gzip-206.jar");
        fs::write(part_path_for(&dest3), b"01234").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest3),
            &PartMeta {
                url: url_gz.clone(),
                etag: None,
                last_modified: None,
                total_size: None,
            },
        );
        let req3 = DownloadRequest {
            id: "gz-206".to_owned(),
            url: url_gz,
            dest_path: dest3.clone(),
            expected_size: None,
            expected_hash: None,
            label: "gzip206".to_owned(),
        };
        let err3 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req3, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        h3.join().expect("h3");
        assert_eq!(err3.kind, DownloadErrorKind::HashMismatch);
        assert!(!part_path_for(&dest3).exists());

        // Case 4: weak ETag (`W/"..."`) must be ignored in both If-Range and outcome.
        let payload = b"0123456789".to_vec();
        let payload_srv = payload.clone();
        let (url_weak, rec4, h4) = spawn_http_server(1, move |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![
                    ("Content-Range", "bytes 5-9/10".to_owned()),
                    ("ETag", "W/\"weak-etag\"".to_owned()),
                ],
                payload_srv[5..].to_vec(),
            )
        });
        let dest4 = dir.path().join("weak-etag.jar");
        fs::write(part_path_for(&dest4), &payload[..5]).expect("seed part");
        write_part_meta(
            &meta_path_for(&dest4),
            &PartMeta {
                url: url_weak.clone(),
                etag: Some("W/\"weak-etag\"".to_owned()),
                last_modified: None,
                total_size: Some(10),
            },
        );
        let req4 = DownloadRequest {
            id: "weak-etag".to_owned(),
            url: url_weak,
            dest_path: dest4.clone(),
            expected_size: Some(10),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "弱ETag".to_owned(),
        };
        let out4 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req4, true, None, &cancel, None, true,
        ))
        .expect("resume ignoring weak etag");
        h4.join().expect("h4");
        assert_eq!(out4.etag, None);
        assert!(!rec4.lock().unwrap_or_else(|e| e.into_inner())[0].headers.contains_key("if-range"));
    }

    #[test]
    fn url_validation_redirects_and_redaction() {
        let http_remote = Url::parse("http://example.com/mod.jar").expect("url");
        let http_loopback = Url::parse("http://127.0.0.1:8080/mod.jar").expect("url");
        let https_creds = Url::parse("https://alice:s3cr3t@example.com/mod.jar").expect("url");
        let loopback_creds = Url::parse("http://alice:s3cr3t@127.0.0.1:8080/mod.jar").expect("url");
        let https_ok = Url::parse("https://cdn.example.com/mod.jar").expect("url");

        assert!(validate_download_url(&https_ok, false).is_ok());
        assert!(validate_download_url(&http_remote, false).is_err());
        assert!(validate_download_url(&http_remote, true).is_err());
        assert!(validate_download_url(&http_loopback, false).is_err());
        assert!(validate_download_url(&http_loopback, true).is_ok());
        assert!(validate_download_url(&https_creds, false).is_err());
        assert!(validate_download_url(&https_creds, true).is_err());
        assert!(validate_download_url(&loopback_creds, true).is_err());

        // Redirect policy blocks non-loopback HTTP downgrade and embedded credentials.
        assert!(validate_redirect_url(&http_remote, std::slice::from_ref(&https_ok), false).is_err());
        assert!(validate_redirect_url(&http_remote, std::slice::from_ref(&https_ok), true).is_err());
        assert!(validate_redirect_url(&http_loopback, std::slice::from_ref(&https_ok), false).is_err());
        assert!(validate_redirect_url(&loopback_creds, std::slice::from_ref(&http_loopback), true).is_err());

        // Live redirect hop rejection on local server.
        let (redir_url, _rec, h) = spawn_http_server(1, |_idx, _headers| {
            (
                302,
                "Found",
                vec![("Location", "http://example.com/downgrade.jar?token=leak123".to_owned())],
                Vec::new(),
            )
        });
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let dir = tempdir().expect("tempdir");
        let req = DownloadRequest {
            id: "redir-block".to_owned(),
            url: redir_url,
            dest_path: dir.path().join("redir.jar"),
            expected_size: None,
            expected_hash: None,
            label: "重定向拦截".to_owned(),
        };
        let err = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req, true, None, &AtomicBool::new(false), None, true,
        ))
        .unwrap_err();
        h.join().expect("server");
        assert!(!err.message.contains("leak123"), "secret leaked: {}", err.message);
        assert_eq!(err.kind, DownloadErrorKind::Http4xx);
        assert!(!err.retryable);

        // Redaction in FailedDownloadRecord while retry still uses original URL.
        let secret_payload = b"signed-url-ok".to_vec();
        let secret_srv = secret_payload.clone();
        let (base_url, _rec2, h2) = spawn_http_server(1, move |_idx, _headers| {
            (200, "OK", vec![], secret_srv.clone())
        });
        let signed_url = format!("{base_url}?access_token=tok999&v=1&X-Amz-Signature=sig888");
        let sched = DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 1,
            proxy_mode: ProxyMode::Direct,
            max_retries: 0,
            ..Default::default()
        })
        .with_allow_http_loopback(true);
        let secret_req = DownloadRequest {
            id: "signed-1".to_owned(),
            url: signed_url.clone(),
            dest_path: dir.path().join("signed.jar"),
            expected_size: Some(secret_payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&secret_payload))),
            label: "签名URL".to_owned(),
        };
        let raw_err = DownloadError::network_timeout(format!(
            "error sending request for url ({}): timeout",
            "https://alice:pw123@cdn.example.com/a.jar?token=tok777&X-Amz-Signature=sig666"
        ));
        sched
            .failed_queue()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_failure(&secret_req, &raw_err, 1);

        let records = sched.failed_queue().lock().unwrap_or_else(|e| e.into_inner()).list();
        assert_eq!(records.len(), 1);
        assert!(!records[0].url.contains("tok999"));
        assert!(!records[0].url.contains("sig888"));
        assert!(records[0].url.contains("<redacted>"));
        assert!(records[0].url.contains("v=1"));
        assert!(!records[0].error_message.contains("alice"));
        assert!(!records[0].error_message.contains("pw123"));
        assert!(!records[0].error_message.contains("tok777"));
        assert!(!records[0].error_message.contains("sig666"));

        let retries = tauri::async_runtime::block_on(
            sched.retry_failed_downloads(&client, false, &AtomicBool::new(false)),
        );
        h2.join().expect("server 2");
        assert_eq!(retries.len(), 1);
        assert!(retries[0].1.is_ok());
    }

    #[test]
    fn rate_limiter_refunds_budget_on_cancel() {
        let limiter = Arc::new(RateLimiter::new(Some(10))); // 10 KiB/s, burst 16 KiB
        let _ = limiter.reserve(16 * 1024); // drain burst completely

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let trigger = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            cancel_bg.store(true, Ordering::Relaxed);
        });

        let err = tauri::async_runtime::block_on(limiter.acquire(32 * 1024, Some(&cancel)))
            .unwrap_err();
        trigger.join().expect("trigger");
        assert_eq!(err.kind, DownloadErrorKind::Cancelled);

        // If the 32 KiB reservation were NOT refunded, this 1 KiB acquire would wait ~3.3s.
        let start = Instant::now();
        tauri::async_runtime::block_on(limiter.acquire(1024, None)).expect("subsequent acquire");
        assert!(
            start.elapsed() < Duration::from_millis(600),
            "expected refunded budget to avoid long stall, took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn scheduler_update_policy_keeps_state_consistent_under_concurrency() {
        let sched = Arc::new(DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 2,
            speed_limit_kbps: Some(64),
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }));

        let mut handles = Vec::new();
        for i in 0..8 {
            let s = Arc::clone(&sched);
            handles.push(thread::spawn(move || {
                for step in 0..50 {
                    let (conc, kbps) = if (i + step) % 2 == 0 {
                        (2, Some(64))
                    } else {
                        (5, Some(256))
                    };
                    s.update_policy(DownloadPolicy {
                        max_concurrency: conc,
                        speed_limit_kbps: kbps,
                        proxy_mode: ProxyMode::Direct,
                        ..Default::default()
                    })
                    .expect("update policy");
                }
            }));
        }
        for h in handles {
            h.join().expect("updater thread");
        }

        let policy = sched.policy();
        let sem_max = sched
            .semaphore
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .max_permits;
        assert_eq!(policy.max_concurrency, sem_max);
        assert_eq!(
            policy.effective_speed_limit_bps(),
            sched.rate_limiter().limit_bps()
        );
    }

    #[test]
    fn duplicate_encoding_range_headers_weak_etag_downgrade_and_star_total() {
        let dir = tempdir().expect("tempdir");
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let cancel = AtomicBool::new(false);

        // Case 1: duplicate Content-Encoding headers (identity + gzip) must be rejected.
        let (url_dup_ce, _r1, h1) = spawn_http_server(1, |_idx, _headers| {
            (
                200,
                "OK",
                vec![
                    ("Content-Encoding", "identity".to_owned()),
                    ("Content-Encoding", "gzip".to_owned()),
                ],
                b"0123456789".to_vec(),
            )
        });
        let dest1 = dir.path().join("dup-ce.jar");
        let req1 = DownloadRequest {
            id: "dup-ce".to_owned(),
            url: url_dup_ce,
            dest_path: dest1.clone(),
            expected_size: Some(10),
            expected_hash: None,
            label: "重复CE".to_owned(),
        };
        let err1 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req1, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        h1.join().expect("h1");
        assert_eq!(err1.kind, DownloadErrorKind::HashMismatch);
        assert!(!dest1.exists());

        // Case 2: duplicate Content-Range headers on 206 must be rejected.
        let (url_dup_cr, _r2, h2) = spawn_http_server(1, |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![
                    ("Content-Range", "bytes 5-9/10".to_owned()),
                    ("Content-Range", "bytes 0-4/10".to_owned()),
                ],
                b"56789".to_vec(),
            )
        });
        let dest2 = dir.path().join("dup-cr.jar");
        fs::write(part_path_for(&dest2), b"01234").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest2),
            &PartMeta {
                url: url_dup_cr.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(10),
            },
        );
        let req2 = DownloadRequest {
            id: "dup-cr".to_owned(),
            url: url_dup_cr,
            dest_path: dest2.clone(),
            expected_size: Some(10),
            expected_hash: None,
            label: "重复CR".to_owned(),
        };
        let err2 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req2, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        h2.join().expect("h2");
        assert_eq!(err2.kind, DownloadErrorKind::HashMismatch);
        assert!(!part_path_for(&dest2).exists());

        // Case 3: strong saved ETag downgraded to weak ETag on 206 must be rejected.
        let (url_down, _r3, h3) = spawn_http_server(1, |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![
                    ("Content-Range", "bytes 5-9/10".to_owned()),
                    ("ETag", "W/\"v1\"".to_owned()),
                ],
                b"56789".to_vec(),
            )
        });
        let dest3 = dir.path().join("etag-downgrade.jar");
        fs::write(part_path_for(&dest3), b"01234").expect("seed part");
        write_part_meta(
            &meta_path_for(&dest3),
            &PartMeta {
                url: url_down.clone(),
                etag: Some("\"v1\"".to_owned()),
                last_modified: None,
                total_size: Some(10),
            },
        );
        let req3 = DownloadRequest {
            id: "etag-downgrade".to_owned(),
            url: url_down,
            dest_path: dest3.clone(),
            expected_size: Some(10),
            expected_hash: None,
            label: "ETag降级".to_owned(),
        };
        let err3 = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client, &req3, true, None, &cancel, None, true,
        ))
        .unwrap_err();
        h3.join().expect("h3");
        assert_eq!(err3.kind, DownloadErrorKind::HashMismatch);
        assert!(!part_path_for(&dest3).exists());

        // Case 4: `Content-Range: bytes 5-9/*` without expected_size is rejected,
        // while matching expected_size succeeds.
        let (url_star, _r4, h4) = spawn_http_server(2, |_idx, _headers| {
            (
                206,
                "Partial Content",
                vec![("Content-Range", "bytes 5-9/*".to_owned())],
                b"56789".to_vec(),
            )
        });
        let dest4a = dir.path().join("star-no-exp.jar");
        fs::write(part_path_for(&dest4a), b"01234").expect("seed");
        write_part_meta(
            &meta_path_for(&dest4a),
            &PartMeta {
                url: url_star.clone(),
                etag: None,
                last_modified: None,
                total_size: None,
            },
        );
        let err4a = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client,
            &DownloadRequest {
                id: "star-no-exp".to_owned(),
                url: url_star.clone(),
                dest_path: dest4a.clone(),
                expected_size: None,
                expected_hash: None,
                label: "星号无预期大小".to_owned(),
            },
            true,
            None,
            &cancel,
            None,
            true,
        ))
        .unwrap_err();
        assert_eq!(err4a.kind, DownloadErrorKind::HashMismatch);
        assert!(!part_path_for(&dest4a).exists());

        let dest4b = dir.path().join("star-with-exp.jar");
        fs::write(part_path_for(&dest4b), b"01234").expect("seed");
        write_part_meta(
            &meta_path_for(&dest4b),
            &PartMeta {
                url: url_star.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(10),
            },
        );
        let out4b = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client,
            &DownloadRequest {
                id: "star-with-exp".to_owned(),
                url: url_star,
                dest_path: dest4b.clone(),
                expected_size: Some(10),
                expected_hash: Some(ExpectedHash::Sha256(sha256_hex(b"0123456789"))),
                label: "星号有预期大小".to_owned(),
            },
            true,
            None,
            &cancel,
            None,
            true,
        ))
        .expect("star range with expected_size");
        h4.join().expect("h4");
        assert_eq!(out4b.bytes_written, 10);
        assert_eq!(fs::read(&dest4b).expect("read"), b"0123456789");
    }

    #[test]
    fn rate_limiter_refunds_on_drop_and_avoids_sibling_debt_inflation() {
        // Case 1: dropping an in-flight `acquire` future refunds reserved bytes immediately.
        let limiter = RateLimiter::new(Some(10)); // 10 KiB/s, burst 16 KiB
        let _ = limiter.reserve(16 * 1024); // drain burst
        tauri::async_runtime::block_on(async {
            let mut fut = Box::pin(limiter.acquire(32 * 1024, None));
            let waker = futures_util::task::noop_waker();
            let mut cx = Context::from_waker(&waker);
            assert!(fut.as_mut().poll(&mut cx).is_pending());
            drop(fut);
            // Without refund on drop, 1 KiB would wait ~3.3s.
            let start = Instant::now();
            limiter.acquire(1024, None).await.expect("after drop");
            assert!(
                start.elapsed() < Duration::from_millis(600),
                "expected drop refund to avoid stall, took {:?}",
                start.elapsed()
            );
        });

        // Case 2: a sibling refund must not lengthen an earlier waiter's deadline.
        let fair = Arc::new(RateLimiter::new(Some(10))); // 10 KiB/s, burst 16 KiB
        let _ = fair.reserve(16 * 1024);
        let fair_a = Arc::clone(&fair);
        let fair_c = Arc::clone(&fair);
        let wait_a = tauri::async_runtime::block_on(async {
            // Task A wants 3 KiB (~300ms wait).
            let a = tauri::async_runtime::spawn(async move {
                let start = Instant::now();
                fair_a.acquire(3 * 1024, None).await.expect("a");
                start.elapsed()
            });
            sleep_async(Duration::from_millis(30)).await;
            // Task B grabs 80 KiB debt (~8s).
            let _ = fair.reserve(80 * 1024);
            // Task C cancels and refunds 1 KiB, bumping refund_epoch.
            fair_c.refund(1024.0);
            a.await.expect("join a")
        });
        assert!(
            wait_a < Duration::from_millis(1200),
            "sibling refund inflated task A wait to {wait_a:?}"
        );
    }

    #[test]
    fn redact_url_handles_malformed_fragments_and_cloud_keys_and_non_resume_cleanup() {
        let malformed = "https://alice:pw999@cdn.example.com/[bad?OSSAccessKeyId=AK123&sign=SIG456&v=1#access_token=TOK789";
        let redacted = redact_url(malformed);
        for secret in ["alice", "pw999", "AK123", "SIG456", "TOK789"] {
            assert!(!redacted.contains(secret), "leaked {secret} in {redacted}");
        }
        assert!(redacted.contains("v=1"));

        // Redirect loop error is non-retryable Http4xx.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loop");
        let addr = listener.local_addr().expect("addr");
        let loop_url = format!("http://{addr}/loop");
        let loop_url_srv = loop_url.clone();
        let stop_loop = Arc::new(AtomicBool::new(false));
        let stop_loop_srv = Arc::clone(&stop_loop);
        listener.set_nonblocking(true).expect("nonblocking");
        let loop_thread = thread::spawn(move || {
            for _ in 0..=MAX_REDIRECTS {
                loop {
                    if stop_loop_srv.load(Ordering::Relaxed) {
                        return;
                    }
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let mut buf = [0u8; 512];
                            let _ = stream.read(&mut buf);
                            let resp = format!(
                                "HTTP/1.1 302 Found\r\nLocation: {loop_url_srv}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(resp.as_bytes());
                            break;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => return,
                    }
                }
            }
        });
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let dir = tempdir().expect("tempdir");
        let err = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client,
            &DownloadRequest {
                id: "redir-loop".to_owned(),
                url: loop_url,
                dest_path: dir.path().join("loop.jar"),
                expected_size: None,
                expected_hash: None,
                label: "重定向循环".to_owned(),
            },
            true,
            None,
            &AtomicBool::new(false),
            None,
            true,
        ))
        .unwrap_err();
        stop_loop.store(true, Ordering::Relaxed);
        loop_thread.join().expect("loop thread");
        assert_eq!(err.kind, DownloadErrorKind::Http4xx);
        assert!(!err.retryable);

        // When enable_resume=false, mid-stream truncation cleans up `.part`.
        let trunc_listener = TcpListener::bind("127.0.0.1:0").expect("bind trunc");
        let trunc_addr = trunc_listener.local_addr().expect("addr");
        let trunc_thread = thread::spawn(move || {
            if let Ok((mut stream, _)) = trunc_listener.accept() {
                let mut buf = [0u8; 512];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort",
                );
                let _ = stream.flush();
            }
        });
        let trunc_dest = dir.path().join("trunc-no-resume.jar");
        let trunc_err = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client,
            &DownloadRequest {
                id: "trunc".to_owned(),
                url: format!("http://{trunc_addr}/trunc.jar"),
                dest_path: trunc_dest.clone(),
                expected_size: Some(100),
                expected_hash: None,
                label: "截断清理".to_owned(),
            },
            false,
            None,
            &AtomicBool::new(false),
            None,
            true,
        ))
        .unwrap_err();
        trunc_thread.join().expect("trunc thread");
        assert_eq!(trunc_err.kind, DownloadErrorKind::NetworkTimeout);
        assert!(!part_path_for(&trunc_dest).exists());
        assert!(!meta_path_for(&trunc_dest).exists());
    }

    #[test]
    fn download_416_verified_commit_reports_progress() {
        let payload = b"already-complete-416".to_vec();
        let (url, _rec, h) = spawn_http_server(1, |_idx, _headers| {
            (416, "Range Not Satisfiable", vec![], Vec::new())
        });
        let dir = tempdir().expect("tempdir");
        let dest = dir.path().join("complete-416.jar");
        fs::write(part_path_for(&dest), &payload).expect("seed");
        write_part_meta(
            &meta_path_for(&dest),
            &PartMeta {
                url: url.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(payload.len() as u64),
            },
        );
        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
        let reported = Arc::new(Mutex::new(Vec::<(u64, Option<u64>)>::new()));
        let reported_cb = Arc::clone(&reported);
        let cb = move |done: u64, total: Option<u64>| {
            reported_cb
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((done, total));
        };
        let out = tauri::async_runtime::block_on(download_with_resume_with_options(
            &client,
            &DownloadRequest {
                id: "416-progress".to_owned(),
                url,
                dest_path: dest.clone(),
                expected_size: Some(payload.len() as u64),
                expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
                label: "416进度".to_owned(),
            },
            true,
            None,
            &AtomicBool::new(false),
            Some(&cb),
            true,
        ))
        .expect("416 commit");
        h.join().expect("h");
        assert_eq!(out.bytes_written, payload.len() as u64);
        assert_eq!(
            *reported.lock().unwrap_or_else(|e| e.into_inner()),
            vec![(payload.len() as u64, Some(payload.len() as u64))]
        );
    }
}
