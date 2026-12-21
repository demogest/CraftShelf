use super::{DownloadError, DownloadErrorKind};
use crate::core::marketplace::{bypass_proxy, proxy_for, proxy_settings};
use crate::core::yggdrasil_auth::is_any_loopback_host;
use reqwest::{Client, Proxy, Url};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::time::Duration;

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
pub(super) const RATE_LIMIT_CANCEL_POLL_MS: u64 = 25;
/// Maximum HTTP redirects followed by scheduled downloads.
pub(super) const MAX_REDIRECTS: usize = 10;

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
        self.build_scoped_client(user_agent, allow_http_loopback, false)
    }

    // reqwest does not automatically strip arbitrary API headers on redirects.
    pub(super) fn build_scoped_client(
        &self,
        user_agent: &str,
        allow_http_loopback: bool,
        same_origin_only: bool,
    ) -> Result<Client, DownloadError> {
        self.validate()?;
        let mut builder = Client::builder()
            .user_agent(user_agent)
            // Disable automatic gzip decompression so Content-Encoding and Content-Length
            // headers remain intact for strict byte-range integrity validation.
            .gzip(false)
            .referer(false)
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
            // Use per-read idle timeout instead of a total request timeout so slow large
            // files or rate-limited transfers are not aborted prematurely.
            .read_timeout(Duration::from_secs(DEFAULT_READ_TIMEOUT_SECS))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if same_origin_only
                    && attempt
                        .previous()
                        .first()
                        .is_some_and(|origin| origin.origin() != attempt.url().origin())
                {
                    return attempt.error("拒绝携带自定义请求头跨域重定向");
                }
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
                // A registry wildcard is an explicit bypass, not missing settings.
                if let Some((server, rules)) = proxy_settings() {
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
                } else {
                    let env = EnvProxy::from_lookup(|key| std::env::var(key).ok());
                    builder = builder.proxy(Proxy::custom(move |url| {
                        resolve_env_proxy_for_url(
                            url.scheme(),
                            url.host_str()?,
                            url.port_or_known_default()?,
                            &env,
                        )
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

pub(super) struct EnvProxy {
    http: Option<Url>,
    https: Option<Url>,
    all: Option<Url>,
    bypass: String,
}

impl EnvProxy {
    pub(super) fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        let lookup = |key: &str| {
            get(key)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| get(&key.to_ascii_lowercase()))
        };
        let proxy = |key| {
            let value = lookup(key)?;
            let raw = value.trim();
            let (scheme, _) = raw.split_once("://")?;
            if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
                return None;
            }
            validate_proxy_url(raw).ok()
        };
        Self {
            http: proxy("HTTP_PROXY"),
            https: proxy("HTTPS_PROXY"),
            all: proxy("ALL_PROXY"),
            bypass: lookup("NO_PROXY").unwrap_or_default().to_ascii_lowercase(),
        }
    }
}

pub(super) fn resolve_env_proxy_for_url(
    scheme: &str,
    host: &str,
    port: u16,
    env: &EnvProxy,
) -> Option<Url> {
    let proxy = match scheme {
        "http" => env.http.as_ref(),
        "https" => env.https.as_ref(),
        _ => return None,
    }
    .or(env.all.as_ref())?;
    if is_any_loopback_host(host) {
        return None;
    }
    let host = host
        .trim_end_matches('.')
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let ip = host.parse::<IpAddr>().ok();
    let bypass = env.bypass.split(',').any(|rule| {
        let rule = rule.trim();
        if rule == "*" {
            return true;
        }
        if let Some((network, prefix)) = rule.split_once('/') {
            let Ok(bits) = prefix.parse::<u32>() else {
                return false;
            };
            return match (ip, network.parse::<IpAddr>()) {
                (Some(IpAddr::V4(addr)), Ok(IpAddr::V4(net))) => {
                    (u32::from(addr) ^ u32::from(net)).leading_zeros() >= bits
                }
                (Some(IpAddr::V6(addr)), Ok(IpAddr::V6(net))) => {
                    (u128::from(addr) ^ u128::from(net)).leading_zeros() >= bits
                }
                _ => false,
            };
        }
        // A bare IPv6 address has no port. Brackets disambiguate [addr]:port.
        let rule = match rule.rsplit_once(':') {
            Some((name, p)) if !name.contains(':') || name.ends_with(']') => {
                if p.parse::<u16>().ok() != Some(port) {
                    return false;
                }
                name
            }
            _ => rule,
        };
        if let Some(ip) = ip {
            return rule.trim_matches(['[', ']']).parse::<IpAddr>().ok() == Some(ip);
        }
        let domain = rule.strip_prefix("*.").unwrap_or(rule).trim_matches('.');
        !domain.is_empty()
            && (host == domain
                || host
                    .strip_suffix(domain)
                    .is_some_and(|prefix| prefix.ends_with('.')))
    });
    (!bypass).then(|| proxy.clone())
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
    matches!(
        lower.as_str(),
        "sid" | "sas" | "code" | "pwd" | "otp" | "nonce" | "policy"
    ) || [
        "key",
        "auth",
        "sig",
        "pass",
        "ticket",
        "jwt",
        "hmac",
        "security",
        "token",
        "secret",
        "credential",
        "cookie",
        "session",
        "bearer",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn sensitive_query_value(value: &str) -> bool {
    // Nested redirects can carry signed URLs or their own userinfo.
    value.contains("://") && value.contains('@')
        || value.split(['?', '&', ';', '#']).any(|part| {
            part.split_once('=')
                .is_some_and(|(key, _)| is_sensitive_query_key(key))
        })
}

/// Fail closed for malformed URLs. Query names are decoded before matching.
pub fn is_sensitive_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return true;
    };
    !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url
            .query_pairs()
            .any(|(key, value)| is_sensitive_query_key(&key) || sensitive_query_value(&value))
}

fn redact_query_string(query: &str) -> String {
    query
        .split('&')
        .map(|pair| {
            if let Some((key, raw_value)) = pair.split_once('=') {
                let value = percent_encoding::percent_decode_str(raw_value).decode_utf8_lossy();
                if is_sensitive_query_key(key) || sensitive_query_value(&value) {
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

pub(super) fn validate_redirect_url(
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

pub const SETTING_DOWNLOAD_MAX_CONCURRENCY: &str = "download_max_concurrency";
pub const SETTING_DOWNLOAD_SPEED_LIMIT_KBPS: &str = "download_speed_limit_kbps";
pub const SETTING_DOWNLOAD_PROXY_MODE: &str = "download_proxy_mode";
pub const SETTING_DOWNLOAD_CUSTOM_PROXY_URL: &str = "download_custom_proxy_url";
pub const SETTING_DOWNLOAD_ENABLE_RESUME: &str = "download_enable_resume";
pub const SETTING_DOWNLOAD_MAX_RETRIES: &str = "download_max_retries";

pub fn load_download_policy(db: &crate::db::Database) -> DownloadPolicy {
    let get = |key: &str| db.get_setting(key).ok().flatten();
    let mut policy = DownloadPolicy {
        max_concurrency: get(SETTING_DOWNLOAD_MAX_CONCURRENCY)
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_CONCURRENCY),
        speed_limit_kbps: get(SETTING_DOWNLOAD_SPEED_LIMIT_KBPS).and_then(|s| s.parse().ok()),
        proxy_mode: match get(SETTING_DOWNLOAD_PROXY_MODE).as_deref() {
            Some("direct") => ProxyMode::Direct,
            Some("custom") => ProxyMode::Custom,
            _ => ProxyMode::System,
        },
        custom_proxy_url: get(SETTING_DOWNLOAD_CUSTOM_PROXY_URL),
        enable_resume: !matches!(
            get(SETTING_DOWNLOAD_ENABLE_RESUME).as_deref(),
            Some("false" | "0")
        ),
        max_retries: get(SETTING_DOWNLOAD_MAX_RETRIES)
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_MAX_RETRIES),
    }
    .normalized();
    if policy.validate().is_err() {
        policy.proxy_mode = ProxyMode::System;
        policy.custom_proxy_url = None;
    }
    policy
}

/// Apply all six settings in one SQLite transaction.
pub fn save_download_policy(
    db: &crate::db::Database,
    policy: &DownloadPolicy,
) -> crate::error::AppResult<DownloadPolicy> {
    policy.validate()?;
    let policy = policy.normalized();
    let mode = match policy.proxy_mode {
        ProxyMode::Direct => "direct",
        ProxyMode::System => "system",
        ProxyMode::Custom => "custom",
    };
    db.set_settings_atomic(&[
        (
            SETTING_DOWNLOAD_MAX_CONCURRENCY,
            Some(&policy.max_concurrency.to_string()),
        ),
        (
            SETTING_DOWNLOAD_SPEED_LIMIT_KBPS,
            policy.speed_limit_kbps.map(|n| n.to_string()).as_deref(),
        ),
        (SETTING_DOWNLOAD_PROXY_MODE, Some(mode)),
        (
            SETTING_DOWNLOAD_CUSTOM_PROXY_URL,
            policy.custom_proxy_url.as_deref(),
        ),
        (
            SETTING_DOWNLOAD_ENABLE_RESUME,
            Some(&policy.enable_resume.to_string()),
        ),
        (
            SETTING_DOWNLOAD_MAX_RETRIES,
            Some(&policy.max_retries.to_string()),
        ),
    ])?;
    Ok(policy)
}
