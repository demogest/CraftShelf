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
use std::path::{Path, PathBuf};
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
/// Default overall request timeout in seconds.
pub const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 120;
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

    /// Builds a `reqwest::Client` configured with this policy's proxy and timeout settings.
    pub fn build_client(&self, user_agent: &str) -> Result<Client, DownloadError> {
        self.validate()?;
        let mut builder = Client::builder()
            .user_agent(user_agent)
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= MAX_REDIRECTS {
                    return attempt.error("重定向次数过多");
                }
                match attempt.url().scheme() {
                    "http" | "https" => attempt.follow(),
                    _ => attempt.error("不支持的重定向协议"),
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
                    .map_err(|e| DownloadError::proxy_error(format!("无效的自定义代理配置: {e}")))?
                    .no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,[::1]"));
                builder = builder.proxy(proxy);
            }
        }

        builder
            .build()
            .map_err(|e| DownloadError::proxy_error(format!("初始化下载 HTTP 客户端失败: {e}")))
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
    let url = Url::parse(trimmed)
        .map_err(|e| DownloadError::proxy_error(format!("自定义代理地址格式无效: {e}")))?;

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

/// Classifies a `reqwest::Error` into the scheduler's structured error taxonomy.
pub fn classify_reqwest_error(err: &reqwest::Error) -> DownloadError {
    if let Some(status) = err.status() {
        return DownloadError::from_http_status(status.as_u16(), err.to_string());
    }
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("proxy") || lower.contains("tunnel") {
        return DownloadError::proxy_error(msg);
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
#[derive(Debug, Default)]
pub struct FailedDownloadQueue {
    records: HashMap<String, FailedDownloadRecord>,
    order: VecDeque<String>,
}

impl FailedDownloadQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or updates a failure record keyed by `request.id`.
    pub fn record_failure(&mut self, request: &DownloadRequest, error: &DownloadError, attempts: u32) {
        let record = FailedDownloadRecord {
            id: request.id.clone(),
            url: request.url.clone(),
            dest_path: request.dest_path.clone(),
            label: request.label.clone(),
            expected_size: request.expected_size,
            expected_hash: request.expected_hash.clone(),
            error_kind: error.kind,
            error_message: error.message.clone(),
            status_code: error.status_code,
            retryable: error.retryable,
            attempts,
            failed_at: Utc::now().to_rfc3339(),
        };
        if !self.records.contains_key(&request.id) {
            self.order.push_back(request.id.clone());
        }
        self.records.insert(request.id.clone(), record);
    }

    pub fn remove(&mut self, id: &str) -> Option<FailedDownloadRecord> {
        let removed = self.records.remove(id);
        if removed.is_some() {
            self.order.retain(|existing| existing != id);
        }
        removed
    }

    pub fn clear(&mut self) {
        self.records.clear();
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
            if let Some(owned) = self.records.remove(&id) {
                drained.push(owned);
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
    epoch: AtomicU64,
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
            epoch: AtomicU64::new(0),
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
        self.epoch.fetch_add(1, Ordering::Release);
    }

    /// Returns the active limit in bytes/sec (`None` if unlimited).
    pub fn limit_bps(&self) -> Option<u64> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.rate_bps.map(|r| r as u64)
    }

    /// Synchronously reserves `bytes` from the token bucket and returns how long
    /// the caller must wait before sending/writing them.
    pub fn reserve(&self, bytes: usize) -> Duration {
        self.reserve_at(bytes, Instant::now())
    }

    fn reserve_at(&self, bytes: usize, now: Instant) -> Duration {
        if bytes == 0 {
            return Duration::ZERO;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rate) = state.rate_bps else {
            return Duration::ZERO;
        };

        let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
            state.last_refill = now;
        }

        state.tokens -= bytes as f64;
        if state.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64((-state.tokens) / rate)
        }
    }

    fn current_debt_wait(&self) -> Duration {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rate) = state.rate_bps else {
            return Duration::ZERO;
        };
        if state.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64((-state.tokens) / rate)
        }
    }

    /// Asynchronously waits for `bytes` of budget, slicing sleeps so cancellation
    /// and dynamic limit changes stay responsive without blocking async executor worker threads.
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
        let mut observed_epoch = self.epoch.load(Ordering::Acquire);
        let wait = self.reserve(bytes);
        if wait.is_zero() {
            return Ok(());
        }

        let mut deadline = Instant::now() + wait;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(DownloadError::cancelled("下载已取消"));
            }
            let current_epoch = self.epoch.load(Ordering::Acquire);
            if current_epoch != observed_epoch {
                observed_epoch = current_epoch;
                let updated_wait = self.current_debt_wait();
                if updated_wait.is_zero() {
                    return Ok(());
                }
                deadline = Instant::now() + updated_wait;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            let slice = remaining.min(Duration::from_millis(RATE_LIMIT_CANCEL_POLL_MS));
            sleep_async(slice).await;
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

// ---------------------------------------------------------------------------
// Unified Download Scheduler
// ---------------------------------------------------------------------------

/// Global download scheduler enforcing concurrency limits, bandwidth throttling,
/// proxy configuration, retries, and failed-task queueing.
pub struct DownloadScheduler {
    policy: RwLock<DownloadPolicy>,
    semaphore: AsyncSemaphore,
    rate_limiter: Arc<RateLimiter>,
    failed_queue: Arc<Mutex<FailedDownloadQueue>>,
    active_downloads: Arc<AtomicUsize>,
    peak_active_downloads: Arc<AtomicUsize>,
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
            active_downloads: Arc::new(AtomicUsize::new(0)),
            peak_active_downloads: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn policy(&self) -> DownloadPolicy {
        self.policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Validates and applies an updated policy at runtime.
    pub fn update_policy(&self, policy: DownloadPolicy) -> Result<(), DownloadError> {
        policy.validate()?;
        let normalized = policy.normalized();
        self.semaphore.set_max_permits(normalized.max_concurrency);
        self.rate_limiter
            .set_limit_kbps(normalized.speed_limit_kbps);
        *self.policy.write().unwrap_or_else(|e| e.into_inner()) = normalized;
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
        self.policy().build_client(user_agent)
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

    /// Executes an async download task under the scheduler's concurrency limit with
    /// automatic retry and exponential backoff on retryable errors.
    ///
    /// Terminal failures are recorded into `self.failed_queue()`.
    pub async fn download_task(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
        on_progress: Option<&(dyn Fn(u64, Option<u64>) + Send + Sync)>,
    ) -> Result<DownloadOutcome, DownloadError> {
        let policy = self.policy();
        let max_attempts = policy.max_retries.saturating_add(1);
        let _permit = self.acquire_permit().await;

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

            let res = download_with_resume(
                client,
                &request,
                policy.enable_resume,
                Some(self.rate_limiter.as_ref()),
                cancel,
                on_progress,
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
        let records = {
            let mut queue = self.failed_queue.lock().unwrap_or_else(|e| e.into_inner());
            if include_non_retryable {
                queue.take_all()
            } else {
                queue.take_retryable()
            }
        };
        let concurrency = self.policy().max_concurrency;
        stream::iter(records)
            .map(|rec| {
                let id = rec.id.clone();
                let req = rec.to_request();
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
    if let Ok(bytes) = serde_json::to_vec(meta) {
        let _ = fs::write(meta_path, bytes);
    }
}

/// Parses an HTTP `Content-Range` header of the form `bytes START-END/TOTAL` or `bytes START-END/*`.
///
/// Returns `Some((start, end, total))` when valid and `start <= end`.
pub fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let trimmed = header.trim();
    let rest = trimmed.strip_prefix("bytes ")?;
    let (range_part, total_part) = rest.split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let start: u64 = start_str.trim().parse().ok()?;
    let end: u64 = end_str.trim().parse().ok()?;
    if start > end {
        return None;
    }
    let total = match total_part.trim() {
        "*" => None,
        value => {
            let parsed: u64 = value.parse().ok()?;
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
    if dest_path.exists() {
        fs::remove_file(dest_path)
            .map_err(|e| DownloadError::disk_io(format!("替换目标文件前清理旧文件失败: {e}")))?;
    }
    fs::rename(part_path, dest_path)
        .map_err(|e| DownloadError::disk_io(format!("提交下载文件失败: {e}")))?;
    let _ = fs::remove_file(meta_path);
    Ok(())
}

/// Downloads `request.url` to `request.dest_path` with optional HTTP `Range` / `If-Range`
/// resumption, automatic `200 OK` fallback, `416` stale-partial recovery, optional
/// token-bucket throttling, cancellation support, and strict size + hash verification.
pub async fn download_with_resume(
    client: &Client,
    request: &DownloadRequest,
    enable_resume: bool,
    rate_limiter: Option<&RateLimiter>,
    cancel: &AtomicBool,
    on_progress: Option<&(dyn Fn(u64, Option<u64>) + Send + Sync)>,
) -> Result<DownloadOutcome, DownloadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(DownloadError::cancelled("下载已取消"));
    }

    let parsed_url = Url::parse(&request.url)
        .map_err(|e| DownloadError::from_http_status(400, format!("下载地址无效: {e}")))?;
    if !matches!(parsed_url.scheme(), "http" | "https") {
        return Err(DownloadError::from_http_status(
            400,
            format!("不支持的下载协议: {}", parsed_url.scheme()),
        ));
    }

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
            let meta = read_part_meta(&meta_path);
            let url_matches = meta
                .as_ref()
                .is_none_or(|m| m.url == request.url);
            if url_matches {
                let on_disk_size = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
                if request.expected_size.is_some_and(|exp| on_disk_size > exp) {
                    cleanup_partial_files(&part_path, &meta_path);
                } else {
                    existing_size = on_disk_size;
                    if existing_size > 0 {
                        if let Some(m) = meta {
                            saved_etag = m.etag;
                            saved_last_modified = m.last_modified;
                            if_range_validator = saved_etag.clone().or_else(|| saved_last_modified.clone());
                        }
                    }
                }
            } else {
                cleanup_partial_files(&part_path, &meta_path);
            }
        } else if !allow_resume && part_path.exists() {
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
        let has_content_encoding = resp
            .headers()
            .get(CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                let trimmed = v.trim();
                !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("identity")
            });
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if status == StatusCode::RANGE_NOT_SATISFIABLE && sent_range && !retried_after_416 {
            // Check if the cached `.part` is already a complete verified file.
            if request.expected_size.is_some_and(|s| s == existing_size) {
                if let Ok((s256, s512, total)) = hash_existing_file(&part_path) {
                    let sha256_hex = hex::encode(s256.finalize());
                    let sha512_hex = hex::encode(s512.finalize());
                    let hash_ok = request
                        .expected_hash
                        .as_ref()
                        .is_none_or(|h| h.matches(&sha256_hex, &sha512_hex));
                    if hash_ok && total == existing_size {
                        finalize_part_file(&part_path, &meta_path, &request.dest_path)?;
                        return Ok(DownloadOutcome {
                            dest_path: request.dest_path.clone(),
                            bytes_written: total,
                            resumed_from: existing_size,
                            fell_back_to_full: false,
                            sha256: sha256_hex,
                            sha512: sha512_hex,
                            etag,
                        });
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

        let mut resumed_from = 0u64;
        let mut fell_back_to_full = false;
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        let mut total_bytes_expected = request.expected_size;

        let mut file = if status == StatusCode::PARTIAL_CONTENT && sent_range {
            if has_content_encoding {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(
                    "服务器在 206 断点响应中返回了压缩编码，需要重新完整下载",
                ));
            }
            let content_range = resp
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    DownloadError::hash_mismatch("服务器返回 206 但缺少 Content-Range 响应头")
                })?;
            let (start, _end, range_total) = parse_content_range(content_range).ok_or_else(|| {
                DownloadError::hash_mismatch(format!("服务器返回无效的 Content-Range: {content_range}"))
            })?;
            if start != existing_size {
                cleanup_partial_files(&part_path, &meta_path);
                return Err(DownloadError::hash_mismatch(format!(
                    "断点续传偏移不匹配：请求 {existing_size}，返回 {start}"
                )));
            }
            if let (Some(exp), Some(rt)) = (request.expected_size, range_total) {
                if exp != rt {
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "远程文件大小已变化：预期 {exp} 字节，实际 {rt} 字节"
                    )));
                }
            }
            if total_bytes_expected.is_none() {
                total_bytes_expected = range_total;
            }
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

        if !has_content_encoding {
            if let (Some(exp), Some(content_len)) = (request.expected_size, resp.content_length()) {
                let projected = resumed_from.saturating_add(content_len);
                if projected != exp {
                    cleanup_partial_files(&part_path, &meta_path);
                    return Err(DownloadError::hash_mismatch(format!(
                        "响应大小与预期不符：预期 {exp} 字节，预计得到 {projected} 字节"
                    )));
                }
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

            let chunk = chunk_res.map_err(|e| classify_reqwest_error(&e))?;
            if let Some(limiter) = rate_limiter {
                if let Err(err) = limiter.acquire(chunk.len(), Some(cancel)).await {
                    let _ = file.flush();
                    if !enable_resume {
                        cleanup_partial_files(&part_path, &meta_path);
                    }
                    return Err(err);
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
            downloaded = downloaded.saturating_add(chunk.len() as u64);

            if let Some(cb) = on_progress {
                cb(downloaded, total_bytes_expected);
            }
        }

        file.flush()
            .map_err(|e| DownloadError::disk_io(format!("刷新下载文件缓冲失败: {e}")))?;
        drop(file);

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
        let client = policy.build_client("CraftShelf-Test").expect("client");
        let cancel = AtomicBool::new(false);
        let req = DownloadRequest {
            id: "mod-resume".to_owned(),
            url,
            dest_path: dest.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha512(expected_sha512.clone())),
            label: "测试模组".to_owned(),
        };

        let outcome = tauri::async_runtime::block_on(download_with_resume(
            &client, &req, true, None, &cancel, None,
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

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client("CraftShelf-Test")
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

        let outcome = tauri::async_runtime::block_on(download_with_resume(
            &client, &req, true, None, &cancel, None,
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

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client("CraftShelf-Test")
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

        let err = tauri::async_runtime::block_on(download_with_resume(
            &client, &req, true, None, &cancel, None,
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
        // Seed a partial smaller than expected_size so Range is actually sent and triggers 416.
        fs::write(part_path_for(&dest), b"stale-part").expect("seed part");

        let client = DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        }
        .build_client("CraftShelf-Test")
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

        let outcome = tauri::async_runtime::block_on(download_with_resume(
            &client, &req, true, None, &cancel, None,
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
        .build_client("CraftShelf-Test")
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
        let err_hash = tauri::async_runtime::block_on(download_with_resume(
            &client, &req_hash, true, None, &cancel, None,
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
        let err_size = tauri::async_runtime::block_on(download_with_resume(
            &client, &req_size, true, None, &cancel, None,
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
        });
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
        .build_client("CraftShelf-Test")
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
        let outcome = tauri::async_runtime::block_on(download_with_resume(
            &client, &req_url, true, None, &cancel, None,
        ))
        .expect("fresh download after url change");
        assert_eq!(outcome.resumed_from, 0);
        assert!(!outcome.fell_back_to_full);
        assert_eq!(fs::read(&dest_url).expect("read dest"), payload);

        // Case 2: `.part` is larger than expected_size -> discard immediately without sending Range.
        let dest_over = dir.path().join("oversized.jar");
        fs::write(part_path_for(&dest_over), vec![b'x'; payload.len() + 64]).expect("seed oversize part");
        let req_over = DownloadRequest {
            id: "oversize".to_owned(),
            url,
            dest_path: dest_over.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "超长缓存测试".to_owned(),
        };
        let outcome_over = tauri::async_runtime::block_on(download_with_resume(
            &client, &req_over, true, None, &cancel, None,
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
        });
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
}
