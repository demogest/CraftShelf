use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppErrorDto {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<BTreeMap<String, String>>,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("数据库错误: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("压缩包错误: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("JSON 解析错误: {0}")]
    Json(#[from] serde_json::Error),

    #[error("无效参数: {0}")]
    InvalidInput(String),

    #[error("未找到目标: {0}")]
    NotFound(String),

    #[error("已取消: {0}")]
    Cancelled(String),

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    GameRunning(String),

    #[error("{0}")]
    UnsupportedPlatform(String),

    #[error("{0}")]
    NetworkTimeout(String),

    #[error("{message}")]
    HttpError {
        status: u16,
        message: String,
        retryable: bool,
    },

    #[error("{0}")]
    HashMismatch(String),

    #[error("{0}")]
    ProxyError(String),

    #[error("{0}")]
    DataDirUnavailable(String),

    #[error("{}", .0.message)]
    Structured(AppErrorDto),

    #[error("{0}")]
    Other(String),
}

impl AppError {
    pub fn to_dto(&self) -> AppErrorDto {
        use std::io::ErrorKind;
        let mut params = None;
        let (code, retryable) = match self {
            Self::Io(e) => (
                "IO_ERROR",
                matches!(
                    e.kind(),
                    ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::WouldBlock
                ),
            ),
            Self::Db(_) => ("DB_ERROR", false),
            Self::Zip(_) => ("ZIP_ERROR", false),
            Self::Json(_) => ("JSON_ERROR", false),
            Self::InvalidInput(_) => ("INVALID_INPUT", false),
            Self::NotFound(_) => ("NOT_FOUND", false),
            Self::Cancelled(_) => ("CANCELLED", false),
            Self::Conflict(_) => ("CONFLICT", false),
            Self::GameRunning(_) => ("GAME_RUNNING", false),
            Self::UnsupportedPlatform(_) => ("UNSUPPORTED_PLATFORM", false),
            Self::NetworkTimeout(_) => ("NETWORK_TIMEOUT", true),
            Self::HttpError {
                status, retryable, ..
            } => {
                params = Some(BTreeMap::from([("status".into(), status.to_string())]));
                ("HTTP_ERROR", *retryable)
            }
            Self::HashMismatch(_) => ("HASH_MISMATCH", true),
            Self::ProxyError(_) => ("PROXY_ERROR", false),
            Self::DataDirUnavailable(_) => ("DATA_DIR_UNAVAILABLE", true),
            Self::Structured(dto) => {
                return AppErrorDto {
                    message: sanitize_error_text(&dto.message),
                    details: dto.details.as_deref().map(sanitize_error_text),
                    ..dto.clone()
                };
            }
            Self::Other(_) => ("INTERNAL_ERROR", false),
        };
        AppErrorDto {
            code: code.into(),
            message: sanitize_error_text(&self.to_string()),
            params,
            retryable,
            details: None,
        }
    }
}

// Error messages can contain malformed URLs, proxy addresses, or bare query
// strings. Redact in place in the surrounding prose without parsing a whole URL.
fn sanitize_error_text(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    for part in text.split_inclusive(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#')) {
        if let Some((userinfo, host)) = part.rsplit_once('@') {
            // Proxies are sometimes reported as user:password@host without a scheme.
            if clean.ends_with("//") || (userinfo.contains(':') && !userinfo.contains('=')) {
                clean.push_str("<redacted>@");
                clean.push_str(host);
                continue;
            }
        }
        clean.push_str(part);
    }

    let mut out = String::with_capacity(clean.len());
    let mut rest = clean.as_str();
    while let Some((prefix, value)) = rest.split_once('=') {
        out.push_str(prefix);
        out.push('=');
        let name = prefix
            .trim_end()
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '%' | '.'))
            .next()
            .unwrap_or_default();
        let key = percent_encoding::percent_decode_str(name)
            .decode_utf8_lossy()
            .to_ascii_lowercase();
        if [
            "token",
            "secret",
            "password",
            "passwd",
            "signature",
            "credential",
            "authorization",
            "session",
            "cookie",
            "bearer",
        ]
        .iter()
        .any(|part| key.contains(part))
            || ["key", "sig", "sign", "auth", "jwt", "hmac"]
                .iter()
                .any(|part| key.ends_with(part))
        {
            out.push_str("<redacted>");
            let value = value.trim_start();
            rest = &value[value
                .find(|c: char| c.is_whitespace() || matches!(c, '&' | '#'))
                .unwrap_or(value.len())..];
        } else {
            rest = value;
        }
    }
    out.push_str(rest);
    out
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.to_dto().serialize(serializer)
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serializes_objects_and_preserves_display() {
        let error = AppError::Cancelled("下载".into());
        assert_eq!(error.to_string(), "已取消: 下载");
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            json!({
                "code": "CANCELLED", "message": "已取消: 下载", "retryable": false
            })
        );
        for (status, retryable) in [(403, false), (503, true)] {
            let error = AppError::HttpError {
                status,
                message: "HTTP".into(),
                retryable,
            };
            assert_eq!(
                serde_json::to_value(error).unwrap(),
                json!({
                    "code": "HTTP_ERROR", "message": "HTTP", "retryable": retryable,
                    "params": {"status": status.to_string()}
                })
            );
        }
    }

    #[test]
    fn stable_codes_and_retry_policy() {
        use AppError::*;
        for (err, code, retryable) in [
            (
                Io(std::io::ErrorKind::PermissionDenied.into()),
                "IO_ERROR",
                false,
            ),
            (Io(std::io::ErrorKind::TimedOut.into()), "IO_ERROR", true),
            (Db(rusqlite::Error::InvalidQuery), "DB_ERROR", false),
            (Zip(zip::result::ZipError::FileNotFound), "ZIP_ERROR", false),
            (
                Json(serde_json::from_str::<bool>("?").unwrap_err()),
                "JSON_ERROR",
                false,
            ),
            (InvalidInput("".into()), "INVALID_INPUT", false),
            (NotFound("".into()), "NOT_FOUND", false),
            (Conflict("".into()), "CONFLICT", false),
            (GameRunning("".into()), "GAME_RUNNING", false),
            (
                UnsupportedPlatform("".into()),
                "UNSUPPORTED_PLATFORM",
                false,
            ),
            (NetworkTimeout("".into()), "NETWORK_TIMEOUT", true),
            (HashMismatch("".into()), "HASH_MISMATCH", true),
            (ProxyError("".into()), "PROXY_ERROR", false),
            (DataDirUnavailable("".into()), "DATA_DIR_UNAVAILABLE", true),
            (Other("".into()), "INTERNAL_ERROR", false),
        ] {
            let dto = err.to_dto();
            assert_eq!((dto.code.as_str(), dto.retryable), (code, retryable));
        }
    }

    #[test]
    fn redacts_proxy_credentials_and_preserves_ordinary_text() {
        let text = "代理 alice:pwd@localhost:8080 https://bob@host/path?name=user@example.org&n=2";
        assert_eq!(
            sanitize_error_text(text),
            "代理 <redacted>@localhost:8080 https://<redacted>@host/path?name=user@example.org&n=2"
        );
        let plain = "未找到目标: /mods/a@v2.jar (size=123)";
        assert_eq!(sanitize_error_text(plain), plain);
    }

    #[test]
    fn redacts_embedded_urls_and_custom_details() {
        let message = "失败 https://alice:p@ss@host/a?token=abc&n=2&KEY=def#sig=ghi";
        let expected =
            "失败 https://<redacted>@host/a?token=<redacted>&n=2&KEY=<redacted>#sig=<redacted>";
        let error = AppError::Other(message.into());
        assert_eq!(error.to_string(), message);
        assert_eq!(error.to_dto().message, expected);
        let mut dto = AppErrorDto {
            code: "CUSTOM".into(),
            message: message.into(),
            retryable: true,
            params: Some(BTreeMap::from([("id".into(), "42".into())])),
            details: Some(
                "socks5://bob:pwd@proxy?auth=xyz&secret=123 password=456 access_%74oken=789".into(),
            ),
        };
        let serialized = serde_json::to_value(AppError::Structured(dto.clone())).unwrap();
        dto.message = expected.into();
        dto.details = Some("socks5://<redacted>@proxy?auth=<redacted>&secret=<redacted> password=<redacted> access_%74oken=<redacted>".into());
        assert_eq!(
            serde_json::from_value::<AppErrorDto>(serialized).unwrap(),
            dto
        );
    }
}
