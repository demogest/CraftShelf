use crate::core::app_config;
use crate::core::auth_crypto::{self, DecryptError};
use crate::core::marketplace::{bypass_proxy, proxy_for, proxy_settings};
use crate::core::ms_auth::{format_dashed_uuid, strip_uuid_dashes};
use crate::error::{AppError, AppResult};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use chrono::Utc;
use futures_util::StreamExt;
use reqwest::{header, Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Header used by Yggdrasil servers to indicate their canonical API root (ALI specification).
pub const ALI_HEADER_NAME: &str = "X-Authlib-Injector-API-Location";

/// Maximum number of ALI or HTTP redirect hops followed during API discovery.
const MAX_ALI_HOPS: usize = 5;

/// Maximum URL length accepted for Yggdrasil API roots and ALI locations.
const MAX_URL_LEN: usize = 2048;

/// Maximum response body size accepted when fetching server metadata (512 KiB).
const MAX_METADATA_BYTES: usize = 512 * 1024;

/// Maximum response body size accepted for authserver JSON endpoints (256 KiB).
const MAX_AUTH_RESPONSE_BYTES: usize = 256 * 1024;

/// Default in-memory cache TTL for fetched Yggdrasil server metadata.
const METADATA_CACHE_TTL: Duration = Duration::from_secs(30 * 60);

/// Static preset metadata for a well-known Yggdrasil external login provider.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub api_root: &'static str,
    pub homepage: &'static str,
    pub register_url: &'static str,
}

/// Official LittleSkin preset (URL template only; no credentials).
pub const LITTLESKIN_PRESET: YggdrasilPreset = YggdrasilPreset {
    id: "littleskin",
    name: "LittleSkin",
    api_root: "https://littleskin.cn/api/yggdrasil/",
    homepage: "https://littleskin.cn",
    register_url: "https://littleskin.cn/auth/register",
};

/// All built-in Yggdrasil provider presets exposed for quick selection in the UI.
pub const PRESET_SERVERS: &[YggdrasilPreset] = &[LITTLESKIN_PRESET];

/// Optional links advertised in a Yggdrasil server's `meta.links` object.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilMetaLinks {
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub register: Option<String>,
}

/// Parsed Yggdrasil server metadata retrieved from `GET {api_root}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilServerMetadata {
    pub api_root: String,
    pub server_name: String,
    #[serde(default)]
    pub implementation_name: Option<String>,
    #[serde(default)]
    pub implementation_version: Option<String>,
    #[serde(default)]
    pub links: Option<YggdrasilMetaLinks>,
    #[serde(default)]
    pub skin_domains: Vec<String>,
    #[serde(default)]
    pub signature_publickey: Option<String>,
    /// Standard Base64 encoding of the raw metadata JSON for `-Dauthlibinjector.yggdrasil.prefetched=<b64>`.
    pub prefetched_meta_b64: String,
    /// RFC 3339 timestamp when this metadata was fetched.
    pub fetched_at: String,
}

/// A player profile returned by a Yggdrasil auth server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct YggdrasilProfile {
    /// 32-char lowercase hex UUID without hyphens (canonical Yggdrasil format).
    pub id: String,
    /// Canonical hyphenated UUID (`8-4-4-4-12`).
    pub uuid_dashed: String,
    /// In-game player display name.
    pub name: String,
}

impl YggdrasilProfile {
    pub(crate) fn exposes_secret(&self, secret: &str) -> bool {
        // Short substrings such as "123" are common in legitimate player names.
        self.id == secret || (secret.chars().count() >= 8 && self.name.contains(secret))
    }
}

/// Parsed Yggdrasil authentication/refresh payload prior to secret encryption.
///
/// Intentionally does NOT implement `Serialize`, and its `Debug` impl redacts `access_token`
/// so plaintext tokens cannot leak to the frontend or logs.
#[derive(Clone, PartialEq, Eq)]
pub struct YggdrasilAuthPayload {
    pub access_token: String,
    pub client_token: String,
    pub selected_profile: Option<YggdrasilProfile>,
    pub available_profiles: Vec<YggdrasilProfile>,
    pub user_id: Option<String>,
}

impl std::fmt::Debug for YggdrasilAuthPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YggdrasilAuthPayload")
            .field("access_token", &"<redacted>")
            .field("client_token", &self.client_token)
            .field("selected_profile", &self.selected_profile)
            .field("available_profiles", &self.available_profiles)
            .field("user_id", &self.user_id)
            .finish()
    }
}

impl YggdrasilAuthPayload {
    /// Returns `true` when multiple (or at least one) profile exists but none is selected yet.
    pub fn requires_profile_selection(&self) -> bool {
        self.selected_profile.is_none() && !self.available_profiles.is_empty()
    }

    /// Convert to a safe, frontend-serializable summary containing no access tokens.
    pub fn to_summary(&self, api_root: &str) -> YggdrasilAuthSummary {
        YggdrasilAuthSummary {
            api_root: api_root.to_string(),
            client_token: self.client_token.clone(),
            selected_profile: self.selected_profile.clone(),
            available_profiles: self.available_profiles.clone(),
            user_id: self.user_id.clone(),
        }
    }
}

/// Completed Yggdrasil authentication result carrying both the encrypted persistence token
/// (encrypted via `crate::core::auth_crypto::encrypt_secret`) and in-memory redacted payload.
///
/// Intentionally does NOT implement `Serialize`; use [`Self::to_summary`] for IPC responses.
#[derive(Clone, PartialEq, Eq)]
pub struct YggdrasilAuthResult {
    pub api_root: String,
    pub access_token_enc: String,
    pub client_token: String,
    pub selected_profile: Option<YggdrasilProfile>,
    pub available_profiles: Vec<YggdrasilProfile>,
    pub user_id: Option<String>,
}

impl std::fmt::Debug for YggdrasilAuthResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YggdrasilAuthResult")
            .field("api_root", &self.api_root)
            .field("access_token_enc", &"<encrypted>")
            .field("client_token", &self.client_token)
            .field("selected_profile", &self.selected_profile)
            .field("available_profiles", &self.available_profiles)
            .field("user_id", &self.user_id)
            .finish()
    }
}

impl YggdrasilAuthResult {
    /// Returns `true` when the user must pick a profile via `refresh(..., Some(profile))`.
    pub fn requires_profile_selection(&self) -> bool {
        self.selected_profile.is_none() && !self.available_profiles.is_empty()
    }

    /// Decrypt the stored access token in memory (e.g., immediately before launching the game).
    pub fn decrypt_access_token(&self) -> Result<String, DecryptError> {
        auth_crypto::decrypt_secret(&self.access_token_enc)
    }

    /// Convert to a safe, frontend-serializable summary containing no token material.
    pub fn to_summary(&self) -> YggdrasilAuthSummary {
        YggdrasilAuthSummary {
            api_root: self.api_root.clone(),
            client_token: self.client_token.clone(),
            selected_profile: self.selected_profile.clone(),
            available_profiles: self.available_profiles.clone(),
            user_id: self.user_id.clone(),
        }
    }
}

/// Sanitized authentication summary safe to serialize across Tauri IPC to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilAuthSummary {
    pub api_root: String,
    pub client_token: String,
    pub selected_profile: Option<YggdrasilProfile>,
    pub available_profiles: Vec<YggdrasilProfile>,
    pub user_id: Option<String>,
}

/// Encrypt a plaintext Yggdrasil access token for database storage via `auth_crypto`.
pub fn encrypt_access_token(plaintext: &str) -> AppResult<String> {
    if plaintext.is_empty() {
        return Err(AppError::InvalidInput("访问令牌不能为空".into()));
    }
    auth_crypto::encrypt_secret(plaintext)
}

/// Decrypt a persisted Yggdrasil access token via `auth_crypto`.
pub fn decrypt_access_token(stored: &str) -> Result<String, DecryptError> {
    auth_crypto::decrypt_secret(stored)
}

/// Abstract client interface for Yggdrasil operations, enabling clean integration and mocking.
pub trait YggdrasilClient: Send + Sync {
    fn discover_metadata(
        &self,
        raw_url: &str,
        force_refresh: bool,
    ) -> impl std::future::Future<Output = AppResult<YggdrasilServerMetadata>> + Send;

    fn authenticate(
        &self,
        api_root: &str,
        username: &str,
        password: &str,
        client_token: Option<&str>,
    ) -> impl std::future::Future<Output = AppResult<YggdrasilAuthResult>> + Send;

    fn refresh(
        &self,
        api_root: &str,
        access_token: &str,
        client_token: &str,
        selected_profile: Option<&YggdrasilProfile>,
    ) -> impl std::future::Future<Output = AppResult<YggdrasilAuthResult>> + Send;

    fn validate(
        &self,
        api_root: &str,
        access_token: &str,
        client_token: &str,
    ) -> impl std::future::Future<Output = AppResult<bool>> + Send;
}

/// Default HTTP-backed Yggdrasil client using `reqwest`.
#[derive(Debug, Default, Clone, Copy)]
pub struct HttpYggdrasilClient;

impl YggdrasilClient for HttpYggdrasilClient {
    async fn discover_metadata(
        &self,
        raw_url: &str,
        force_refresh: bool,
    ) -> AppResult<YggdrasilServerMetadata> {
        discover_and_fetch_metadata(raw_url, force_refresh).await
    }

    async fn authenticate(
        &self,
        api_root: &str,
        username: &str,
        password: &str,
        client_token: Option<&str>,
    ) -> AppResult<YggdrasilAuthResult> {
        authenticate(api_root, username, password, client_token).await
    }

    async fn refresh(
        &self,
        api_root: &str,
        access_token: &str,
        client_token: &str,
        selected_profile: Option<&YggdrasilProfile>,
    ) -> AppResult<YggdrasilAuthResult> {
        refresh(api_root, access_token, client_token, selected_profile).await
    }

    async fn validate(
        &self,
        api_root: &str,
        access_token: &str,
        client_token: &str,
    ) -> AppResult<bool> {
        validate(api_root, access_token, client_token).await
    }
}

/// In-memory cache entry for Yggdrasil server metadata.
struct CachedMetadataEntry {
    metadata: YggdrasilServerMetadata,
    cached_at: Instant,
}

fn metadata_cache() -> &'static Mutex<HashMap<String, CachedMetadataEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedMetadataEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Clear all cached Yggdrasil server metadata entries.
pub fn clear_metadata_cache() {
    if let Ok(mut guard) = metadata_cache().lock() {
        guard.clear();
    }
}

/// Retrieve a cached metadata entry if present and not expired.
pub fn get_cached_metadata(api_root: &str) -> Option<YggdrasilServerMetadata> {
    let key = normalize_api_url(api_root).ok()?;
    let guard = metadata_cache().lock().ok()?;
    let entry = guard.get(&key)?;
    if entry.cached_at.elapsed() <= METADATA_CACHE_TTL {
        Some(entry.metadata.clone())
    } else {
        None
    }
}

fn put_cached_metadata(key: &str, metadata: YggdrasilServerMetadata) {
    if let Ok(mut guard) = metadata_cache().lock() {
        guard.insert(
            key.to_string(),
            CachedMetadataEntry {
                metadata,
                cached_at: Instant::now(),
            },
        );
    }
}

/// Returns `true` if `host` is strictly `localhost` (case-insensitive) or `127.0.0.1`.
pub fn is_allowed_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1"
}

/// Returns `true` if `host` is any loopback host/IP (used to block remote-to-loopback redirects
/// and bypass system proxies for local debug servers).
pub(crate) fn is_any_loopback_host(host: &str) -> bool {
    let trimmed = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        };
    }
    false
}

/// Reject dangerous IP classes (unspecified, link-local / cloud metadata, multicast) for SSRF defense.
fn is_blocked_ip(host: &str) -> bool {
    let clean = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    let Ok(ip) = clean.parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => v4.is_unspecified() || v4.is_link_local() || v4.is_multicast(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                v4.is_unspecified() || v4.is_link_local() || v4.is_multicast()
            } else {
                let seg0 = v6.segments()[0];
                let is_link_local = (seg0 & 0xffc0) == 0xfe80;
                v6.is_unspecified() || is_link_local || v6.is_multicast()
            }
        }
    }
}

fn validate_parsed_yggdrasil_url(parsed: &Url) -> AppResult<()> {
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::InvalidInput(
            "出于安全考虑，认证服务器地址不允许包含用户名或密码".into(),
        ));
    }
    if parsed.fragment().is_some() {
        return Err(AppError::InvalidInput(
            "认证服务器地址不能包含 # 片段标识".into(),
        ));
    }
    if parsed.query().is_some() {
        return Err(AppError::InvalidInput(
            "认证服务器地址不能包含查询参数".into(),
        ));
    }
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| AppError::InvalidInput("认证服务器地址缺少有效主机名".into()))?;

    if is_blocked_ip(host) {
        return Err(AppError::InvalidInput(format!(
            "出于安全考虑，已拒绝访问该地址: {host}"
        )));
    }

    match parsed.scheme() {
        "https" => {}
        "http" => {
            if !is_allowed_loopback_host(host) {
                return Err(AppError::InvalidInput(
                    "认证服务器必须使用 https://（仅本地调试允许 http://localhost 或 http://127.0.0.1）"
                        .into(),
                ));
            }
        }
        other => {
            return Err(AppError::InvalidInput(format!(
                "不支持的认证服务器协议: {other}（仅允许 https://）"
            )));
        }
    }

    Ok(())
}

fn ensure_trailing_slash(url: &mut Url) {
    let path = url.path();
    if !path.ends_with('/') {
        let mut owned = path.to_string();
        owned.push('/');
        url.set_path(&owned);
    }
}

/// Normalize and strictly validate a user-entered Yggdrasil server URL.
///
/// - Supports shorthand host/path input such as `littleskin.cn/api/yggdrasil` (prepends `https://`).
/// - Rejects non-HTTPS schemes except `http://localhost` and `http://127.0.0.1`.
/// - Rejects userinfo, query strings, fragments, control chars, backslashes, `..` traversal,
///   and blocked SSRF IP ranges (unspecified, link-local / metadata, multicast).
/// - Guarantees a trailing `/` so endpoint resolution via `Url::join` is consistent.
pub fn normalize_api_url(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("认证服务器地址不能为空".into()));
    }
    if trimmed.len() > MAX_URL_LEN {
        return Err(AppError::InvalidInput("认证服务器地址过长".into()));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(AppError::InvalidInput(
            "认证服务器地址包含非法字符或空白".into(),
        ));
    }

    let with_scheme = if let Some(idx) = trimmed.find("://") {
        let scheme = &trimmed[..idx];
        if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
            return Err(AppError::InvalidInput(format!(
                "不支持的认证服务器协议: {scheme}（仅允许 https://）"
            )));
        }
        trimmed.to_string()
    } else {
        // Reject scheme-like prefixes without `//` (e.g. `javascript:alert(1)`, `file:/etc/passwd`),
        // while allowing `host:port/...` and `[::1]:port/...`.
        let before_slash = trimmed.split('/').next().unwrap_or(trimmed);
        if !before_slash.starts_with('[') {
            if let Some(colon_idx) = before_slash.find(':') {
                let after_colon = &before_slash[colon_idx + 1..];
                if after_colon.is_empty() || !after_colon.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(AppError::InvalidInput(
                        "认证服务器地址格式无效，请使用 https:// 开头的地址或域名".into(),
                    ));
                }
            }
        }
        format!("https://{trimmed}")
    };

    // Reject explicit parent-directory path traversal segments before URL normalization collapses them.
    if let Some(scheme_end) = with_scheme.find("://") {
        let after_scheme = &with_scheme[scheme_end + 3..];
        if let Some(path_start) = after_scheme.find('/') {
            let raw_path = &after_scheme[path_start..];
            let path_only = raw_path.split(['?', '#']).next().unwrap_or(raw_path);
            if path_only.split('/').any(|seg| {
                let lower = seg.to_ascii_lowercase();
                matches!(lower.as_str(), ".." | ".%2e" | "%2e." | "%2e%2e")
            }) {
                return Err(AppError::InvalidInput(
                    "认证服务器地址不能包含路径穿越段 (..)".into(),
                ));
            }
        }
    }

    let mut parsed = Url::parse(&with_scheme)
        .map_err(|e| AppError::InvalidInput(format!("认证服务器 URL 格式无效: {e}")))?;

    validate_parsed_yggdrasil_url(&parsed)?;
    ensure_trailing_slash(&mut parsed);

    let normalized = parsed.to_string();
    if normalized.len() > MAX_URL_LEN {
        return Err(AppError::InvalidInput(
            "规范化后的认证服务器地址过长".into(),
        ));
    }
    Ok(normalized)
}

/// Resolve an `X-Authlib-Injector-API-Location` header (or HTTP redirect `Location`) relative to
/// `current_url`, enforcing SSRF protections and preventing HTTPS→HTTP downgrade or
/// non-loopback→loopback redirection.
pub fn resolve_ali_location(current_url: &Url, header_value: &str) -> AppResult<Url> {
    let trimmed = header_value.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput(
            "ALI 响应头 X-Authlib-Injector-API-Location 为空".into(),
        ));
    }
    if trimmed.len() > MAX_URL_LEN {
        return Err(AppError::InvalidInput("ALI 重定向地址过长".into()));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(AppError::InvalidInput(
            "ALI 响应头包含非法字符或空白".into(),
        ));
    }

    let mut resolved = current_url
        .join(trimmed)
        .map_err(|e| AppError::InvalidInput(format!("解析 ALI 响应头地址失败: {e}")))?;

    validate_parsed_yggdrasil_url(&resolved)?;

    // Prevent protocol downgrade from HTTPS to HTTP.
    if current_url.scheme() == "https" && resolved.scheme() != "https" {
        return Err(AppError::InvalidInput(
            "已拒绝不安全的 HTTPS → HTTP 协议降级重定向".into(),
        ));
    }

    // Prevent a remote host from redirecting requests onto a local loopback service.
    let current_is_loopback = current_url.host_str().is_some_and(is_any_loopback_host);
    let target_is_loopback = resolved.host_str().is_some_and(is_any_loopback_host);
    if !current_is_loopback && target_is_loopback {
        return Err(AppError::InvalidInput(
            "出于安全考虑，已拒绝远端认证服务器重定向至本地回环地址".into(),
        ));
    }

    ensure_trailing_slash(&mut resolved);
    Ok(resolved)
}

/// Encode raw metadata JSON bytes into standard Base64 for `-Dauthlibinjector.yggdrasil.prefetched`.
pub fn encode_prefetched_metadata(raw_json: &str) -> AppResult<String> {
    if raw_json.len() > MAX_METADATA_BYTES {
        return Err(AppError::InvalidInput("认证服务器元数据过大".into()));
    }
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("认证服务器元数据为空".into()));
    }
    let val: Value = serde_json::from_str(trimmed)
        .map_err(|e| AppError::InvalidInput(format!("认证服务器元数据不是有效 JSON: {e}")))?;
    if !val.is_object() {
        return Err(AppError::InvalidInput(
            "认证服务器元数据 JSON 顶层必须是对象".into(),
        ));
    }
    Ok(BASE64_STANDARD.encode(raw_json.as_bytes()))
}

/// Parse a Yggdrasil server metadata JSON document into [`YggdrasilServerMetadata`].
pub fn parse_server_metadata(
    api_root: &str,
    raw_json: &str,
    fetched_at: &str,
) -> AppResult<YggdrasilServerMetadata> {
    let normalized_root = normalize_api_url(api_root)?;
    let prefetched_meta_b64 = encode_prefetched_metadata(raw_json)?;
    let doc: Value = serde_json::from_str(raw_json)
        .map_err(|e| AppError::InvalidInput(format!("解析认证服务器元信息失败: {e}")))?;
    let obj = doc
        .as_object()
        .ok_or_else(|| AppError::InvalidInput("认证服务器元信息必须是 JSON 对象".into()))?;

    let meta_obj = obj.get("meta").and_then(Value::as_object);
    let fallback_name = Url::parse(&normalized_root)
        .ok()
        .and_then(|u| u.host_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| normalized_root.clone());

    let server_name = meta_obj
        .and_then(|m| m.get("serverName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(fallback_name);

    let implementation_name = meta_obj
        .and_then(|m| m.get("implementationName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let implementation_version = meta_obj
        .and_then(|m| m.get("implementationVersion"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let links = meta_obj
        .and_then(|m| m.get("links"))
        .and_then(Value::as_object)
        .map(|l| YggdrasilMetaLinks {
            homepage: l
                .get("homepage")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| {
                    let lower = s.to_ascii_lowercase();
                    lower.starts_with("https://") || lower.starts_with("http://")
                })
                .map(ToOwned::to_owned),
            register: l
                .get("register")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| {
                    let lower = s.to_ascii_lowercase();
                    lower.starts_with("https://") || lower.starts_with("http://")
                })
                .map(ToOwned::to_owned),
        });

    let skin_domains = obj
        .get("skinDomains")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let signature_publickey = obj
        .get("signaturePublickey")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    Ok(YggdrasilServerMetadata {
        api_root: normalized_root,
        server_name,
        implementation_name,
        implementation_version,
        links,
        skin_domains,
        signature_publickey,
        prefetched_meta_b64,
        fetched_at: fetched_at.to_string(),
    })
}

fn parse_profile_value(val: &Value) -> AppResult<YggdrasilProfile> {
    let raw_id = val
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::Other("Yggdrasil 角色响应缺少 id".into()))?;
    let name = val
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Yggdrasil 角色响应缺少 name".into()))?
        .to_string();
    let id = strip_uuid_dashes(raw_id)?;
    let uuid_dashed = format_dashed_uuid(&id)?;
    Ok(YggdrasilProfile {
        id,
        uuid_dashed,
        name,
    })
}

/// Parse a Yggdrasil `/authserver/authenticate` or `/authserver/refresh` JSON response.
pub fn parse_auth_response(
    raw_json: &str,
    fallback_client_token: &str,
) -> AppResult<YggdrasilAuthPayload> {
    let doc: Value = serde_json::from_str(raw_json)
        .map_err(|e| AppError::Other(format!("解析 Yggdrasil 认证响应失败: {e}")))?;

    let access_token = doc
        .get("accessToken")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| AppError::Other("Yggdrasil 认证响应缺少 accessToken".into()))?
        .to_string();

    let client_token = doc
        .get("clientToken")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| fallback_client_token.to_string());

    let selected_profile = match doc.get("selectedProfile") {
        Some(v) if !v.is_null() => Some(parse_profile_value(v)?),
        _ => None,
    };

    let mut available_profiles = match doc.get("availableProfiles") {
        Some(Value::Array(arr)) => arr
            .iter()
            .map(parse_profile_value)
            .collect::<AppResult<Vec<_>>>()?,
        Some(Value::Null) | None => Vec::new(),
        _ => {
            return Err(AppError::Other(
                "Yggdrasil 认证响应 availableProfiles 格式无效".into(),
            ));
        }
    };

    // Some minimal servers omit `availableProfiles` when returning a single `selectedProfile`.
    if available_profiles.is_empty() {
        if let Some(ref sel) = selected_profile {
            available_profiles.push(sel.clone());
        }
    }

    let user_id = doc
        .get("user")
        .and_then(|u| u.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    Ok(YggdrasilAuthPayload {
        access_token,
        client_token,
        selected_profile,
        available_profiles,
        user_id,
    })
}

/// Remove any accidental occurrences of secret values from server-returned error text.
pub fn sanitize_error_message(raw: &str, secrets: &[&str]) -> String {
    let mut sanitized = raw.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            sanitized = sanitized.replace(secret, "<redacted>");
        }
    }
    sanitized
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(200)
        .collect::<String>()
        .trim()
        .to_string()
}

fn format_yggdrasil_error(status: StatusCode, body: &str, secrets: &[&str]) -> AppError {
    if let Ok(doc) = serde_json::from_str::<Value>(body) {
        let err_type = doc.get("error").and_then(Value::as_str).unwrap_or_default();
        let err_msg = doc
            .get("errorMessage")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let clean_msg = sanitize_error_message(err_msg, secrets);

        if err_type == "ForbiddenOperationException" {
            if clean_msg.is_empty() {
                return AppError::Other("认证被拒绝，请检查账号、密码或重新登录。".into());
            }
            return AppError::Other(format!("认证被拒绝：{clean_msg}"));
        }
        if !err_type.is_empty() {
            let safe_type = sanitize_error_message(err_type, secrets);
            if clean_msg.is_empty() {
                return AppError::Other(format!("认证服务器错误（{safe_type}）"));
            }
            return AppError::Other(format!("认证服务器错误（{safe_type}）：{clean_msg}"));
        }
    }
    AppError::Other(format!("认证服务器返回异常状态 HTTP {status}"))
}

/// Configure Windows system proxy respecting `ProxyOverride` bypass rules and always bypassing
/// loopback hosts. Only returns HTTP/HTTPS proxy URLs since this build does not enable `reqwest/socks`.
pub(crate) fn apply_system_proxy(mut builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    if let Some((server, rules)) =
        proxy_settings().filter(|(_, rules)| !rules.split(';').any(|r| r.trim() == "*"))
    {
        builder = builder.proxy(reqwest::Proxy::custom(move |url| {
            if url.host_str().is_some_and(is_any_loopback_host) || bypass_proxy(&rules, url) {
                return None;
            }
            proxy_for(&server, url.scheme()).filter(|p| {
                let lower = p.to_ascii_lowercase();
                lower.starts_with("http://") || lower.starts_with("https://")
            })
        }));
    }
    builder
}

fn build_http_client() -> AppResult<Client> {
    // Disable automatic redirects so both ALI headers and HTTP Location redirects
    // go through `resolve_ali_location` SSRF validation and auth POSTs never leak bodies.
    let builder = Client::builder()
        .user_agent(app_config::HTTP_USER_AGENT_LAUNCHER)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none());
    apply_system_proxy(builder)
        .build()
        .map_err(|e| AppError::Other(format!("初始化 Yggdrasil HTTP 客户端失败: {e}")))
}

/// Read a response body incrementally while enforcing a strict maximum byte limit.
/// Prevents unbounded memory buffering on chunked responses without `Content-Length`.
pub(crate) async fn read_response_bytes_limited(
    resp: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> AppResult<Vec<u8>> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(AppError::Other(format!("{label}响应体超出安全限制")));
        }
    }
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| AppError::Other(format!("读取{label}响应失败: {e}")))?;
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::Other(format!("{label}响应体超出安全限制")));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_body_limited(resp: reqwest::Response, max_bytes: usize) -> AppResult<String> {
    let bytes = read_response_bytes_limited(resp, max_bytes, "认证服务器").await?;
    String::from_utf8(bytes)
        .map_err(|e| AppError::Other(format!("认证服务器响应不是有效的 UTF-8: {e}")))
}

fn build_endpoint_url(api_root: &str, relative_path: &str) -> AppResult<Url> {
    let normalized = normalize_api_url(api_root)?;
    let base = Url::parse(&normalized)
        .map_err(|e| AppError::InvalidInput(format!("认证服务器地址无效: {e}")))?;
    let rel = relative_path.trim_start_matches('/');
    base.join(rel)
        .map_err(|e| AppError::InvalidInput(format!("构造认证接口地址失败: {e}")))
}

/// Discover the canonical Yggdrasil API root by following `X-Authlib-Injector-API-Location`
/// (ALI specification) and validated HTTP redirects, then fetch and cache server metadata.
pub async fn discover_and_fetch_metadata(
    raw_url: &str,
    force_refresh: bool,
) -> AppResult<YggdrasilServerMetadata> {
    let initial = normalize_api_url(raw_url)?;
    if !force_refresh {
        if let Some(cached) = get_cached_metadata(&initial) {
            return Ok(cached);
        }
    }

    let client = build_http_client()?;
    let mut current_url = Url::parse(&initial)
        .map_err(|e| AppError::InvalidInput(format!("认证服务器地址无效: {e}")))?;
    let mut visited = HashSet::new();

    for _hop in 0..=MAX_ALI_HOPS {
        let current_key = current_url.to_string();
        if !force_refresh && _hop > 0 {
            if let Some(cached) = get_cached_metadata(&current_key) {
                put_cached_metadata(&initial, cached.clone());
                return Ok(cached);
            }
        }
        if !visited.insert(current_key.clone()) {
            return Err(AppError::Other("检测到循环的 ALI 重定向，已中止".into()));
        }

        let resp = client
            .get(current_url.clone())
            .header(header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| AppError::Other(format!("连接认证服务器失败（请检查地址或网络）: {e}")))?;

        let status = resp.status();

        // Check ALI header first (highest priority per Authlib-Injector specification).
        if let Some(raw_ali) = resp.headers().get(ALI_HEADER_NAME) {
            let ali_val = raw_ali.to_str().map_err(|_| {
                AppError::InvalidInput(
                    "ALI 响应头 X-Authlib-Injector-API-Location 包含无效编码".into(),
                )
            })?;
            if !ali_val.trim().is_empty() {
                let target = resolve_ali_location(&current_url, ali_val)?;
                if target.as_str() != current_url.as_str() {
                    current_url = target;
                    continue;
                }
            }
        }

        // Handle standard HTTP redirects safely with SSRF validation.
        if status.is_redirection() {
            let loc = resp
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    AppError::Other(format!(
                        "认证服务器返回 HTTP {status} 但缺少 Location 响应头"
                    ))
                })?;
            current_url = resolve_ali_location(&current_url, loc)?;
            continue;
        }

        if !status.is_success() {
            return Err(AppError::Other(format!(
                "获取认证服务器元信息失败（HTTP {status}）"
            )));
        }

        let raw_json = read_body_limited(resp, MAX_METADATA_BYTES).await?;
        let fetched_at = Utc::now().to_rfc3339();
        let metadata = parse_server_metadata(&current_key, &raw_json, &fetched_at)?;
        put_cached_metadata(&current_key, metadata.clone());
        if initial != current_key {
            put_cached_metadata(&initial, metadata.clone());
        }
        return Ok(metadata);
    }

    Err(AppError::Other(format!(
        "ALI 重定向次数超过上限（{MAX_ALI_HOPS} 次）"
    )))
}

/// Authenticate a user via `POST {api_root}/authserver/authenticate`.
///
/// The returned [`YggdrasilAuthResult`] holds an encrypted access token (via
/// `crate::core::auth_crypto::encrypt_secret`) and redacts all secrets in `Debug`.
pub async fn authenticate(
    api_root: &str,
    username: &str,
    password: &str,
    client_token: Option<&str>,
) -> AppResult<YggdrasilAuthResult> {
    let clean_user = username.trim();
    if clean_user.is_empty() {
        return Err(AppError::InvalidInput("账号（邮箱/用户名）不能为空".into()));
    }
    if password.is_empty() {
        return Err(AppError::InvalidInput("密码不能为空".into()));
    }

    let normalized_root = normalize_api_url(api_root)?;
    let url = build_endpoint_url(&normalized_root, "authserver/authenticate")?;
    let effective_client_token = client_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| Uuid::new_v4().simple().to_string());

    let payload = json!({
        "username": clean_user,
        "password": password,
        "clientToken": effective_client_token,
        "requestUser": true,
        "agent": {
            "name": "Minecraft",
            "version": 1
        }
    });

    let client = build_http_client()?;
    let resp = client
        .post(url)
        .header(header::ACCEPT, "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("请求认证服务器登录接口失败: {e}")))?;

    let status = resp.status();
    let body = read_body_limited(resp, MAX_AUTH_RESPONSE_BYTES).await?;
    if !status.is_success() {
        return Err(format_yggdrasil_error(status, &body, &[password]));
    }

    let parsed = parse_auth_response(&body, &effective_client_token)?;
    let access_token_enc = encrypt_access_token(&parsed.access_token)?;

    Ok(YggdrasilAuthResult {
        api_root: normalized_root,
        access_token_enc,
        client_token: parsed.client_token,
        selected_profile: parsed.selected_profile,
        available_profiles: parsed.available_profiles,
        user_id: parsed.user_id,
    })
}

/// Refresh an existing Yggdrasil session (and optionally bind/switch `selected_profile`)
/// via `POST {api_root}/authserver/refresh`.
pub async fn refresh(
    api_root: &str,
    access_token: &str,
    client_token: &str,
    selected_profile: Option<&YggdrasilProfile>,
) -> AppResult<YggdrasilAuthResult> {
    if access_token.is_empty() {
        return Err(AppError::InvalidInput("accessToken 不能为空".into()));
    }
    let clean_client = client_token.trim();
    if clean_client.is_empty() {
        return Err(AppError::InvalidInput("clientToken 不能为空".into()));
    }

    let normalized_root = normalize_api_url(api_root)?;
    let url = build_endpoint_url(&normalized_root, "authserver/refresh")?;

    let mut payload = json!({
        "accessToken": access_token,
        "clientToken": clean_client,
        "requestUser": true,
    });
    if let Some(profile) = selected_profile {
        let id = strip_uuid_dashes(&profile.id)?;
        let name = profile.name.trim();
        if name.is_empty() {
            return Err(AppError::InvalidInput("角色名不能为空".into()));
        }
        payload["selectedProfile"] = json!({
            "id": id,
            "name": name,
        });
    }

    let client = build_http_client()?;
    let resp = client
        .post(url)
        .header(header::ACCEPT, "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("刷新 Yggdrasil 登录令牌失败: {e}")))?;

    let status = resp.status();
    let body = read_body_limited(resp, MAX_AUTH_RESPONSE_BYTES).await?;
    if !status.is_success() {
        return Err(format_yggdrasil_error(status, &body, &[access_token]));
    }

    let parsed = parse_auth_response(&body, clean_client)?;
    let access_token_enc = encrypt_access_token(&parsed.access_token)?;

    Ok(YggdrasilAuthResult {
        api_root: normalized_root,
        access_token_enc,
        client_token: parsed.client_token,
        selected_profile: parsed.selected_profile,
        available_profiles: parsed.available_profiles,
        user_id: parsed.user_id,
    })
}

/// Convenience wrapper that decrypts `access_token_enc` via `auth_crypto` before calling [`refresh`].
pub async fn refresh_encrypted(
    api_root: &str,
    access_token_enc: &str,
    client_token: &str,
    selected_profile: Option<&YggdrasilProfile>,
) -> AppResult<YggdrasilAuthResult> {
    let plaintext = decrypt_access_token(access_token_enc)
        .map_err(|e| AppError::Other(format!("解密外置登录令牌失败: {e}")))?;
    refresh(api_root, &plaintext, client_token, selected_profile).await
}

/// Validate whether a Yggdrasil `access_token` is still active via `POST {api_root}/authserver/validate`.
///
/// Returns `Ok(true)` on HTTP 204, `Ok(false)` on HTTP 401/403, and `Err` on unexpected/network errors.
pub async fn validate(api_root: &str, access_token: &str, client_token: &str) -> AppResult<bool> {
    if access_token.is_empty() {
        return Err(AppError::InvalidInput("accessToken 不能为空".into()));
    }
    let clean_client = client_token.trim();
    if clean_client.is_empty() {
        return Err(AppError::InvalidInput("clientToken 不能为空".into()));
    }

    let normalized_root = normalize_api_url(api_root)?;
    let url = build_endpoint_url(&normalized_root, "authserver/validate")?;

    let payload = json!({
        "accessToken": access_token,
        "clientToken": clean_client,
    });

    let client = build_http_client()?;
    let resp = client
        .post(url)
        .header(header::ACCEPT, "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("校验 Yggdrasil 登录令牌失败: {e}")))?;

    match resp.status() {
        StatusCode::NO_CONTENT => Ok(true),
        StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => Ok(false),
        other => Err(AppError::Other(format!(
            "校验 Yggdrasil 令牌返回异常状态 HTTP {other}"
        ))),
    }
}

/// Convenience wrapper that decrypts `access_token_enc` via `auth_crypto` before calling [`validate`].
pub async fn validate_encrypted(
    api_root: &str,
    access_token_enc: &str,
    client_token: &str,
) -> AppResult<bool> {
    let plaintext = decrypt_access_token(access_token_enc)
        .map_err(|e| AppError::Other(format!("解密外置登录令牌失败: {e}")))?;
    validate(api_root, &plaintext, client_token).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_secret_check_ignores_short_substrings_but_keeps_exact_id_checks() {
        let profile = YggdrasilProfile {
            id: "123456781234123412341234567890ab".into(),
            uuid_dashed: "12345678-1234-1234-1234-1234567890ab".into(),
            name: "Player12345678".into(),
        };
        assert!(!profile.exposes_secret("123"));
        assert!(!profile.exposes_secret("1234567"));
        assert!(profile.exposes_secret("12345678"));
        assert!(profile.exposes_secret("Player123"));
        assert!(profile.exposes_secret(&profile.id));
    }

    #[test]
    fn test_normalize_api_url_shorthand_and_trailing_slash() {
        assert_eq!(
            normalize_api_url("littleskin.cn/api/yggdrasil").unwrap(),
            "https://littleskin.cn/api/yggdrasil/"
        );
        assert_eq!(
            normalize_api_url("  https://littleskin.cn/api/yggdrasil/  ").unwrap(),
            "https://littleskin.cn/api/yggdrasil/"
        );
        assert_eq!(
            normalize_api_url("skin.example.com").unwrap(),
            "https://skin.example.com/"
        );
        assert_eq!(
            normalize_api_url("skin.example.com:8443/api").unwrap(),
            "https://skin.example.com:8443/api/"
        );
    }

    #[test]
    fn test_normalize_api_url_allows_only_loopback_http() {
        assert_eq!(
            normalize_api_url("http://localhost:8080/api/yggdrasil").unwrap(),
            "http://localhost:8080/api/yggdrasil/"
        );
        assert_eq!(
            normalize_api_url("http://LOCALHOST/ygg").unwrap(),
            "http://localhost/ygg/"
        );
        assert_eq!(
            normalize_api_url("http://127.0.0.1:25565/api").unwrap(),
            "http://127.0.0.1:25565/api/"
        );

        // Non-loopback HTTP must be rejected
        assert!(normalize_api_url("http://littleskin.cn/api/yggdrasil").is_err());
        assert!(normalize_api_url("http://192.168.1.10/api/yggdrasil").is_err());
        assert!(normalize_api_url("http://10.0.0.1/api").is_err());
        assert!(normalize_api_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(normalize_api_url("http://localhost.evil.com/api").is_err());
        assert!(normalize_api_url("http://127.0.0.1.evil.com/api").is_err());
        assert!(normalize_api_url("http://[::1]:8080/api").is_err());
    }

    #[test]
    fn test_normalize_api_url_rejects_unsafe_inputs_and_ssrf_ips() {
        assert!(normalize_api_url("").is_err());
        assert!(normalize_api_url("   ").is_err());
        assert!(normalize_api_url("ftp://example.com/api").is_err());
        assert!(normalize_api_url("file:///etc/passwd").is_err());
        assert!(normalize_api_url("javascript:alert(1)").is_err());
        assert!(normalize_api_url("https://user:pass@example.com/api").is_err());
        assert!(normalize_api_url("https://example.com/api?foo=bar").is_err());
        assert!(normalize_api_url("https://example.com/api#frag").is_err());
        assert!(normalize_api_url("https://example.com/a/../b").is_err());
        assert!(normalize_api_url("https://example.com/a/%2e%2e/b").is_err());
        assert!(normalize_api_url("https://example.com/a/%2E%2E/b").is_err());
        assert!(normalize_api_url("https://example.com/a/.%2e/b").is_err());
        assert!(normalize_api_url("https://example.com/a/%2e./b").is_err());
        assert!(normalize_api_url("https://example.com/api\r\nX: y").is_err());
        assert!(normalize_api_url("https://example.com\\api").is_err());
        assert!(normalize_api_url("https://169.254.169.254/latest/").is_err());
        assert!(normalize_api_url("https://169.254.169.254./latest/").is_err());
        assert!(normalize_api_url("https://[::ffff:169.254.169.254]/latest/").is_err());
        assert!(normalize_api_url("https://0.0.0.0/api").is_err());
        assert!(normalize_api_url("https://[::]/api").is_err());
        assert!(normalize_api_url("https://[fe80::1]/api").is_err());
    }

    #[test]
    fn test_resolve_ali_location_relative_absolute_and_ssrf_guards() {
        let base = Url::parse("https://littleskin.cn/").unwrap();
        assert_eq!(
            resolve_ali_location(&base, "/api/yggdrasil")
                .unwrap()
                .as_str(),
            "https://littleskin.cn/api/yggdrasil/"
        );
        assert_eq!(
            resolve_ali_location(&base, "api/yggdrasil/")
                .unwrap()
                .as_str(),
            "https://littleskin.cn/api/yggdrasil/"
        );
        assert_eq!(
            resolve_ali_location(&base, "https://auth.example.com/ygg")
                .unwrap()
                .as_str(),
            "https://auth.example.com/ygg/"
        );

        // Downgrade HTTPS -> HTTP rejected (even to loopback)
        assert!(resolve_ali_location(&base, "http://auth.example.com/ygg").is_err());
        assert!(resolve_ali_location(&base, "http://127.0.0.1:8080/ygg").is_err());

        // Remote -> loopback HTTPS redirect rejected (SSRF guard, including IPv4-mapped IPv6 & *.localhost)
        assert!(resolve_ali_location(&base, "https://127.0.0.1/ygg").is_err());
        assert!(resolve_ali_location(&base, "https://127.0.0.2/ygg").is_err());
        assert!(resolve_ali_location(&base, "https://localhost/ygg").is_err());
        assert!(resolve_ali_location(&base, "https://localhost./ygg").is_err());
        assert!(resolve_ali_location(&base, "https://sub.localhost/ygg").is_err());
        assert!(resolve_ali_location(&base, "https://[::1]/ygg").is_err());
        assert!(resolve_ali_location(&base, "https://[::ffff:127.0.0.1]/ygg").is_err());
        assert!(resolve_ali_location(&base, "https://[::ffff:7f00:1]/ygg").is_err());

        // Cloud metadata & invalid header values rejected
        assert!(resolve_ali_location(&base, "https://169.254.169.254/latest").is_err());
        assert!(resolve_ali_location(&base, "").is_err());
        assert!(resolve_ali_location(&base, "https://user:pw@example.com/").is_err());
        assert!(resolve_ali_location(&base, "https://example.com/?x=1").is_err());

        // Loopback origin may follow loopback ALI path
        let local_base = Url::parse("http://127.0.0.1:8080/").unwrap();
        assert_eq!(
            resolve_ali_location(&local_base, "/api/yggdrasil")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8080/api/yggdrasil/"
        );
    }

    #[test]
    fn test_parse_server_metadata_and_prefetched_base64() {
        let raw = r#"{
            "meta": {
                "serverName": "LittleSkin",
                "implementationName": "Yggdrasil Connect",
                "implementationVersion": "1.2.3",
                "links": {
                    "homepage": "https://littleskin.cn",
                    "register": "https://littleskin.cn/auth/register"
                }
            },
            "skinDomains": ["littleskin.cn", ".littleskin.cn"],
            "signaturePublickey": "-----BEGIN PUBLIC KEY-----\nMIIB\n-----END PUBLIC KEY-----\n"
        }"#;

        let meta =
            parse_server_metadata("littleskin.cn/api/yggdrasil", raw, "2026-01-01T00:00:00Z")
                .unwrap();
        assert_eq!(meta.api_root, "https://littleskin.cn/api/yggdrasil/");
        assert_eq!(meta.server_name, "LittleSkin");
        assert_eq!(
            meta.implementation_name.as_deref(),
            Some("Yggdrasil Connect")
        );
        assert_eq!(meta.skin_domains, vec!["littleskin.cn", ".littleskin.cn"]);
        assert!(meta.signature_publickey.is_some());

        let decoded = BASE64_STANDARD.decode(&meta.prefetched_meta_b64).unwrap();
        assert_eq!(std::str::from_utf8(&decoded).unwrap(), raw);

        // Non-object / invalid JSON / oversized whitespace must be rejected
        assert!(encode_prefetched_metadata("<html>error</html>").is_err());
        assert!(encode_prefetched_metadata("[1,2,3]").is_err());
        assert!(encode_prefetched_metadata("   ").is_err());
        let padded_oversized = format!("{}{{}}", " ".repeat(MAX_METADATA_BYTES));
        assert!(encode_prefetched_metadata(&padded_oversized).is_err());
    }

    #[test]
    fn test_parse_auth_response_single_and_multi_profile_and_redaction() {
        let multi_json = r#"{
            "accessToken": "super-secret-token-xyz",
            "clientToken": "client-123",
            "availableProfiles": [
                { "id": "0123456789abcdef0123456789abcdef", "name": "Alice" },
                { "id": "fedcba98-7654-3210-fedc-ba9876543210", "name": "Bob" }
            ],
            "user": { "id": "user-42" }
        }"#;

        let parsed = parse_auth_response(multi_json, "fallback-client").unwrap();
        assert_eq!(parsed.access_token, "super-secret-token-xyz");
        assert_eq!(parsed.client_token, "client-123");
        assert!(parsed.selected_profile.is_none());
        assert!(parsed.requires_profile_selection());
        assert_eq!(parsed.available_profiles.len(), 2);
        assert_eq!(
            parsed.available_profiles[1].id,
            "fedcba9876543210fedcba9876543210"
        );
        assert_eq!(
            parsed.available_profiles[1].uuid_dashed,
            "fedcba98-7654-3210-fedc-ba9876543210"
        );
        assert_eq!(parsed.user_id.as_deref(), Some("user-42"));

        // Debug representation must redact access_token
        let dbg = format!("{parsed:?}");
        assert!(!dbg.contains("super-secret-token-xyz"));
        assert!(dbg.contains("<redacted>"));

        // Summary must contain no token
        let summary_json =
            serde_json::to_string(&parsed.to_summary(LITTLESKIN_PRESET.api_root)).unwrap();
        assert!(!summary_json.contains("super-secret-token-xyz"));

        // Single profile when availableProfiles is omitted
        let single_json = r#"{
            "accessToken": "tok-2",
            "selectedProfile": { "id": "0123456789abcdef0123456789abcdef", "name": "Steve" }
        }"#;
        let single = parse_auth_response(single_json, "fallback-client").unwrap();
        assert_eq!(single.client_token, "fallback-client");
        assert!(!single.requires_profile_selection());
        assert_eq!(single.available_profiles.len(), 1);
        assert_eq!(single.available_profiles[0].name, "Steve");

        // Missing accessToken or invalid UUID must fail
        assert!(parse_auth_response(r#"{"clientToken":"c"}"#, "c").is_err());
        assert!(parse_auth_response(
            r#"{"accessToken":"t","selectedProfile":{"id":"bad-uuid","name":"Alex"}}"#,
            "c"
        )
        .is_err());
    }

    #[test]
    fn test_encrypt_decrypt_roundtrip_and_error_sanitization() {
        let secret = "ygg-access-token-secret-9876";
        let enc = encrypt_access_token(secret).unwrap();
        assert!(!enc.contains(secret));
        let dec = decrypt_access_token(&enc).unwrap();
        assert_eq!(dec, secret);
        assert!(encrypt_access_token("").is_err());

        let sanitized = sanitize_error_message(
            "Invalid credentials for password my-password-123 and tok-abc\nline2",
            &["my-password-123", "tok-abc"],
        );
        assert!(!sanitized.contains("my-password-123"));
        assert!(!sanitized.contains("tok-abc"));
        assert!(sanitized.contains("<redacted>"));
        assert!(!sanitized.contains('\n'));
    }

    #[test]
    fn test_metadata_cache_and_preset_constants() {
        assert_eq!(
            LITTLESKIN_PRESET.api_root,
            "https://littleskin.cn/api/yggdrasil/"
        );
        assert!(!PRESET_SERVERS.is_empty());
        assert_eq!(
            normalize_api_url(LITTLESKIN_PRESET.api_root).unwrap(),
            LITTLESKIN_PRESET.api_root
        );

        let key = "https://cache-test.example.com/api/yggdrasil/";
        let raw = r#"{"meta":{"serverName":"CacheTest"},"skinDomains":["cache-test.example.com"]}"#;
        let meta = parse_server_metadata(key, raw, "2026-01-01T00:00:00Z").unwrap();
        put_cached_metadata(key, meta.clone());
        assert_eq!(
            get_cached_metadata("cache-test.example.com/api/yggdrasil"),
            Some(meta)
        );
        clear_metadata_cache();
        assert!(get_cached_metadata(key).is_none());
    }

    #[test]
    fn test_end_to_end_ali_and_auth_flow_against_local_mock() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}", addr.port());

        let server = std::thread::spawn(move || {
            for _ in 0..6 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut raw_req = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break None;
                    }
                    raw_req.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = raw_req.windows(4).position(|w| w == b"\r\n\r\n") {
                        break Some(pos + 4);
                    }
                };
                if let Some(hdr_end) = header_end {
                    let hdr_str = String::from_utf8_lossy(&raw_req[..hdr_end]);
                    let content_len = hdr_str
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    while raw_req.len() < hdr_end + content_len {
                        let n = stream.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        raw_req.extend_from_slice(&chunk[..n]);
                    }
                }
                let req = String::from_utf8_lossy(&raw_req);
                let first_line = req.lines().next().unwrap_or("");
                let (status, extra_headers, body) = if first_line.starts_with("GET / ") {
                    (
                        "200 OK",
                        "X-Authlib-Injector-API-Location: /api/yggdrasil\r\n",
                        "{}",
                    )
                } else if first_line.starts_with("GET /api/yggdrasil/ ") {
                    (
                        "200 OK",
                        "X-Authlib-Injector-API-Location: /api/yggdrasil/\r\nContent-Type: application/json\r\n",
                        r#"{"meta":{"serverName":"LocalMock"},"skinDomains":["127.0.0.1"]}"#,
                    )
                } else if first_line.starts_with("POST /api/yggdrasil/authserver/authenticate ") {
                    assert!(req.contains("\"agent\""));
                    assert!(req.contains("\"Minecraft\""));
                    (
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        r#"{"accessToken":"mock-tok-1","clientToken":"cid-1","availableProfiles":[{"id":"0123456789abcdef0123456789abcdef","name":"Alice"}]}"#,
                    )
                } else if first_line.starts_with("POST /api/yggdrasil/authserver/refresh ") {
                    assert!(req.contains("\"selectedProfile\""));
                    assert!(req.contains("\"Alice\""));
                    (
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        r#"{"accessToken":"mock-tok-2","clientToken":"cid-1","selectedProfile":{"id":"0123456789abcdef0123456789abcdef","name":"Alice"}}"#,
                    )
                } else if first_line.starts_with("POST /api/yggdrasil/authserver/validate ") {
                    if req.contains("mock-tok-2") {
                        ("204 No Content", "", "")
                    } else {
                        ("403 Forbidden", "", "")
                    }
                } else {
                    ("404 Not Found", "", "")
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        tauri::async_runtime::block_on(async {
            let meta = discover_and_fetch_metadata(&base_url, true).await.unwrap();
            assert_eq!(meta.api_root, format!("{base_url}/api/yggdrasil/"));
            assert_eq!(meta.server_name, "LocalMock");

            let auth = authenticate(&meta.api_root, "alice@example.com", "pw", Some("cid-1"))
                .await
                .unwrap();
            assert!(auth.requires_profile_selection());
            assert_eq!(auth.decrypt_access_token().unwrap(), "mock-tok-1");
            assert!(!format!("{auth:?}").contains("mock-tok-1"));

            let chosen = &auth.available_profiles[0];
            let refreshed = refresh_encrypted(
                &meta.api_root,
                &auth.access_token_enc,
                "cid-1",
                Some(chosen),
            )
            .await
            .unwrap();
            assert!(!refreshed.requires_profile_selection());
            assert_eq!(refreshed.selected_profile.as_ref().unwrap().name, "Alice");
            assert_eq!(refreshed.decrypt_access_token().unwrap(), "mock-tok-2");

            assert!(
                validate_encrypted(&meta.api_root, &refreshed.access_token_enc, "cid-1")
                    .await
                    .unwrap()
            );
            assert!(
                !validate_encrypted(&meta.api_root, &auth.access_token_enc, "cid-1")
                    .await
                    .unwrap()
            );
        });

        server.join().unwrap();
    }

    #[test]
    fn test_format_yggdrasil_error_redacts_secrets_and_parse_rejects_whitespace_token() {
        let body = r#"{"error":"ForbiddenOperationException","errorMessage":"Invalid creds for my-pass-999"}"#;
        let err = format_yggdrasil_error(StatusCode::FORBIDDEN, body, &["my-pass-999"]);
        let msg = err.to_string();
        assert!(!msg.contains("my-pass-999"));
        assert!(msg.contains("<redacted>"));
        assert!(msg.contains("认证被拒绝"));

        assert!(parse_auth_response(r#"{"accessToken":"   "}"#, "cid").is_err());

        let non_json = format_yggdrasil_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "raw secret my-pass-999",
            &["my-pass-999"],
        );
        assert!(!non_json.to_string().contains("my-pass-999"));
    }

    #[test]
    fn test_discover_ali_cycle_hop_limit_and_http_redirect_guards() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        fn spawn_mock(
            expected_reqs: usize,
            handler: impl Fn(&str) -> (&'static str, String, &'static str) + Send + 'static,
        ) -> (String, std::thread::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
            let handle = std::thread::spawn(move || {
                for _ in 0..expected_reqs {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let req = String::from_utf8_lossy(&buf);
                    let first = req.lines().next().unwrap_or("");
                    let (status, extra, body) = handler(first);
                    let resp = format!(
                        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
            });
            (base, handle)
        }

        // Cycle detection: /a/ -> /b/ -> /a/
        let (cycle_base, h1) = spawn_mock(2, |first| {
            if first.starts_with("GET /a/") {
                (
                    "200 OK",
                    "X-Authlib-Injector-API-Location: /b/\r\n".into(),
                    "{}",
                )
            } else {
                (
                    "200 OK",
                    "X-Authlib-Injector-API-Location: /a/\r\n".into(),
                    "{}",
                )
            }
        });
        tauri::async_runtime::block_on(async {
            let err = discover_and_fetch_metadata(&format!("{cycle_base}/a"), true)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("循环"));
        });
        h1.join().unwrap();

        // Hop limit exceeded: /h0/ -> /h1/ -> ... -> /h6/
        let (hop_base, h2) = spawn_mock(6, |first| {
            let path = first.split_whitespace().nth(1).unwrap_or("/");
            let n: usize = path
                .trim_matches('/')
                .trim_start_matches('h')
                .parse()
                .unwrap_or(0);
            (
                "200 OK",
                format!("X-Authlib-Injector-API-Location: /h{}/\r\n", n + 1),
                "{}",
            )
        });
        tauri::async_runtime::block_on(async {
            let err = discover_and_fetch_metadata(&format!("{hop_base}/h0"), true)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("上限"));
        });
        h2.join().unwrap();

        // HTTP 302 redirect followed cleanly to target metadata
        let (redir_base, h3) = spawn_mock(2, |first| {
            if first.starts_with("GET /old/") {
                ("302 Found", "Location: /api/\r\n".into(), "")
            } else {
                (
                    "200 OK",
                    "Content-Type: application/json\r\n".into(),
                    r#"{"meta":{"serverName":"Redirected"},"skinDomains":["127.0.0.1"]}"#,
                )
            }
        });
        tauri::async_runtime::block_on(async {
            let meta = discover_and_fetch_metadata(&format!("{redir_base}/old"), true)
                .await
                .unwrap();
            assert_eq!(meta.api_root, format!("{redir_base}/api/"));
            assert_eq!(meta.server_name, "Redirected");
        });
        h3.join().unwrap();

        // Non-UTF-8 ALI header must fail instead of silently falling through
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let bad_base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let h4 = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let mut raw = b"HTTP/1.1 200 OK\r\nX-Authlib-Injector-API-Location: ".to_vec();
            raw.extend_from_slice(&[0xff, 0xfe]);
            raw.extend_from_slice(b"\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            let _ = stream.write_all(&raw);
            let _ = stream.flush();
        });
        tauri::async_runtime::block_on(async {
            let err = discover_and_fetch_metadata(&bad_base, true)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("无效编码"));
        });
        h4.join().unwrap();
    }
}
