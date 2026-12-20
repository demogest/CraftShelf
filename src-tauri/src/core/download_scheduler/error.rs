use super::redact_urls_in_message;
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::time::Duration;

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

    pub(super) fn with_kind(mut self, kind: DownloadErrorKind) -> Self {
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
