use crate::core::app_config;
use crate::core::auth_crypto::{self, DecryptError};
use crate::core::marketplace::detect_windows_system_proxy;
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    AccountRecord, AccountSummary, DeviceCodeStartInfo, MsAuthConfigStatus, MsAuthStageEvent,
};
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub const MS_AUTH_DISABLED_MSG: &str = "当前构建暂未开放微软正版登录，请使用离线账号。";

/// Whether Microsoft Official Login is enabled in the current build (`CRAFTSHELF_MS_AUTH_ENABLED`).
pub fn ms_auth_enabled() -> bool {
    app_config::ms_auth_enabled()
}

/// Guard all Microsoft authentication entry points (login, refresh, session check, launch, switch).
pub fn ensure_ms_auth_enabled() -> AppResult<()> {
    if !ms_auth_enabled() {
        return Err(AppError::InvalidInput(MS_AUTH_DISABLED_MSG.into()));
    }
    Ok(())
}

const MS_DEVICE_CODE_URL: &str =
    "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const MS_TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const XBL_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_AUTH_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_XBOX_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const MS_OAUTH_SCOPE: &str = "XboxLive.signin offline_access";

pub const RELOGIN_REQUIRED_TAG: &str = "[AUTH_RELOGIN_REQUIRED]";

/// Active Minecraft session credentials ready to be passed to JVM launch arguments.
#[derive(Debug, Clone)]
pub struct ValidMcSession {
    pub account_id: String,
    pub username: String,
    pub uuid_dashed: String,
    pub uuid_hex: String,
    pub access_token: String,
    pub xuid: String,
}

#[derive(Debug, Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: Option<String>,
    expires_in: u64,
    interval: Option<u64>,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MsTokenSuccess {
    access_token: String,
    refresh_token: Option<String>,
    #[allow(dead_code)]
    expires_in: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct MsTokenError {
    error: String,
    error_description: Option<String>,
}

#[derive(Debug)]
struct XblResponse {
    token: String,
    uhs: String,
}

#[derive(Debug)]
struct McLoginResult {
    access_token: String,
    expires_in: u64,
    xuid: Option<String>,
}

#[derive(Debug)]
struct McProfileResult {
    uuid_hex: String,
    uuid_dashed: String,
    username: String,
    skin_url: Option<String>,
}

fn builtin_client_id() -> Option<&'static str> {
    app_config::builtin_ms_client_id()
}

/// Validate a Microsoft Entra ID (Azure) Application Client ID (standard 36-char UUID).
pub fn validate_client_id_format(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    let is_uuid = trimmed.len() == 36
        && trimmed.chars().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    if !is_uuid {
        return Err(AppError::InvalidInput(
            "Azure Client ID 格式无效，应为标准 UUID（例如 12345678-1234-1234-1234-1234567890ab）"
                .into(),
        ));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Single source of truth resolving effective Azure Client ID and its source.
/// Custom Client ID always takes precedence over built-in; an invalid custom ID fails explicitly
/// rather than silently falling back, keeping UI status and runtime login 100% consistent.
fn resolve_effective_client_id(
    builtin: Option<&str>,
    custom: Option<&str>,
) -> Result<Option<(String, &'static str)>, (&'static str, AppError)> {
    let custom_clean = custom.map(str::trim).filter(|s| !s.is_empty());
    let builtin_clean = builtin.map(str::trim).filter(|s| !s.is_empty());

    if let Some(raw) = custom_clean {
        return validate_client_id_format(raw)
            .map(|norm| Some((norm, "custom")))
            .map_err(|err| ("invalid", err));
    }
    if let Some(raw) = builtin_clean {
        return validate_client_id_format(raw)
            .map(|norm| Some((norm, "builtin")))
            .map_err(|err| ("invalid", err));
    }
    Ok(None)
}

/// Pure helper computing configuration status and validation reason from inputs.
/// Uses `resolve_effective_client_id` so UI status (`effective_configured`, `source`, `reason`)
/// matches runtime login validation in every edge case.
pub fn compute_config_status(
    enabled: bool,
    builtin: Option<&str>,
    custom: Option<&str>,
) -> MsAuthConfigStatus {
    let builtin_valid = builtin
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|v| validate_client_id_format(v).is_ok());
    let custom_clean = custom.map(str::trim).filter(|s| !s.is_empty());

    let (effective_configured, source, invalid_err) =
        match resolve_effective_client_id(builtin, custom) {
            Ok(Some((_, src))) => (true, src.to_string(), false),
            Ok(None) => (false, "none".to_string(), false),
            Err(_) => (false, "none".to_string(), true),
        };

    let reason = if !enabled {
        Some("disabled".to_string())
    } else if effective_configured {
        None
    } else if invalid_err {
        Some("invalid".to_string())
    } else {
        Some("missing".to_string())
    };

    MsAuthConfigStatus {
        enabled,
        has_builtin_client_id: builtin_valid,
        custom_client_id: custom_clean.map(ToString::to_string),
        effective_configured,
        source,
        reason,
    }
}

pub fn get_config_status(db: &Database) -> AppResult<MsAuthConfigStatus> {
    let custom = db.get_ms_auth_client_id()?;
    Ok(compute_config_status(
        ms_auth_enabled(),
        builtin_client_id(),
        custom.as_deref(),
    ))
}

pub fn resolve_client_id(db: &Database) -> AppResult<String> {
    let custom = db.get_ms_auth_client_id()?;
    match resolve_effective_client_id(builtin_client_id(), custom.as_deref()) {
        Ok(Some((id, _))) => Ok(id),
        Ok(None) => Err(AppError::InvalidInput(
            "尚未配置微软登录 Azure Client ID。请在「账号管理 → 高级设置」中填入已通过 Mojang 审批的 Azure 应用 Client ID。"
                .into(),
        )),
        Err((_, err)) => Err(err),
    }
}

fn build_http_client() -> AppResult<Client> {
    let mut builder = Client::builder()
        .user_agent(app_config::HTTP_USER_AGENT_LAUNCHER)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(45));
    if let Some(proxy_url) = detect_windows_system_proxy() {
        if let Ok(proxy) = reqwest::Proxy::all(&proxy_url) {
            builder = builder.proxy(proxy);
        }
    }
    builder
        .build()
        .map_err(|e| AppError::Other(format!("初始化微软认证 HTTP 客户端失败: {e}")))
}

/// Format a 32-char hex UUID (with or without dashes) into canonical dashed UUID.
pub fn format_dashed_uuid(raw: &str) -> AppResult<String> {
    let clean = strip_uuid_dashes(raw)?;
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &clean[0..8],
        &clean[8..12],
        &clean[12..16],
        &clean[16..20],
        &clean[20..32]
    ))
}

/// Normalize a UUID into 32 lowercase hex characters without hyphens (used by `--uuid`).
pub fn strip_uuid_dashes(raw: &str) -> AppResult<String> {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| *c != '-')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if clean.len() != 32
        || !clean
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(AppError::InvalidInput(format!("无效的 UUID: {raw}")));
    }
    Ok(clean)
}

/// Extract the `xuid` claim from a Minecraft Services JWT access token payload.
pub fn extract_xuid_from_jwt(jwt: &str) -> Option<String> {
    let payload_b64 = jwt.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .or_else(|_| URL_SAFE.decode(payload_b64))
        .ok()?;
    let doc: Value = serde_json::from_slice(&decoded).ok()?;
    doc.get("xuid")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Translate well-known Xbox XSTS numeric error codes into clear Chinese explanations.
pub fn describe_xsts_error(xerr: u64) -> Option<&'static str> {
    match xerr {
        2148916233 => Some(
            "该微软账号尚未创建 Xbox 档案。请先访问 https://www.xbox.com 登录一次以初始化 Xbox 资料后再试。",
        ),
        2148916235 => Some("Xbox Live 服务在该微软账号所属地区不可用。"),
        2148916236 | 2148916237 => {
            Some("该微软账号需要在微软/Xbox 官网完成成年人身份验证后才能登录。")
        }
        2148916238 => {
            Some("该微软账号为儿童账号，需要由家长账号将其添加到微软家庭组后方可登录 Minecraft。")
        }
        _ => None,
    }
}

/// Compute user-facing token health status for an account record at `now`.
pub fn compute_token_status(rec: &AccountRecord, now: DateTime<Utc>) -> String {
    if rec.account_type != "microsoft" {
        return "offline".to_string();
    }
    let has_usable_refresh = rec
        .ms_refresh_token_enc
        .as_deref()
        .is_some_and(auth_crypto::can_decrypt);
    if !has_usable_refresh {
        return "relogin_required".to_string();
    }
    let has_usable_mc = rec
        .mc_access_token_enc
        .as_deref()
        .is_some_and(auth_crypto::can_decrypt);
    let not_expiring_soon = rec
        .mc_token_expires_at
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc) > now + ChronoDuration::minutes(5))
        .unwrap_or(false);

    if has_usable_mc && not_expiring_soon {
        "valid".to_string()
    } else {
        "needs_refresh".to_string()
    }
}

pub fn account_to_summary(rec: &AccountRecord, active_id: Option<&str>) -> AccountSummary {
    AccountSummary {
        id: rec.id.clone(),
        account_type: rec.account_type.clone(),
        username: rec.username.clone(),
        uuid: rec.uuid.clone(),
        xuid: rec.xuid.clone(),
        has_avatar: rec.has_avatar,
        is_active: active_id == Some(rec.id.as_str()),
        token_status: compute_token_status(rec, Utc::now()),
        mc_token_expires_at: rec.mc_token_expires_at.clone(),
        last_used_at: rec.last_used_at.clone(),
        created_at: rec.created_at.clone(),
    }
}

fn emit_stage(app: Option<&AppHandle>, stage: &str, label: &str) {
    if let Some(handle) = app {
        let _ = handle.emit(
            "ms-auth-stage",
            MsAuthStageEvent {
                stage: stage.to_string(),
                label: label.to_string(),
            },
        );
    }
}

/// Step 1: Request an OAuth 2.0 Device Code from Microsoft Entra ID (`/consumers`).
pub async fn start_device_code_login(db: &Database) -> AppResult<DeviceCodeStartInfo> {
    ensure_ms_auth_enabled()?;
    let client_id = resolve_client_id(db)?;
    let client = build_http_client()?;

    let resp = client
        .post(MS_DEVICE_CODE_URL)
        .form(&[("client_id", client_id.as_str()), ("scope", MS_OAUTH_SCOPE)])
        .send()
        .await
        .map_err(|e| AppError::Other(format!("请求微软设备码失败（请检查网络或代理设置）: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let hint = serde_json::from_str::<MsTokenError>(&body)
            .ok()
            .map(|err| {
                let desc = err.error_description.unwrap_or_default();
                if desc.contains("public client") || err.error == "unauthorized_client" {
                    "该 Azure 应用未开启「允许公共客户端流」（Allow public client flows），请在 Azure Portal → 身份验证 中开启。".to_string()
                } else {
                    format!("{} ({})", err.error, desc.chars().take(160).collect::<String>())
                }
            })
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(AppError::Other(format!("获取微软登录设备码失败：{hint}")));
    }

    let parsed: DeviceCodeResponse = serde_json::from_str(&body)
        .map_err(|e| AppError::Other(format!("解析微软设备码响应失败: {e}")))?;

    let verification_uri = parsed
        .verification_uri
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://www.microsoft.com/link".to_string());
    let interval = parsed.interval.unwrap_or(5).clamp(2, 30);

    Ok(DeviceCodeStartInfo {
        device_code: parsed.device_code,
        user_code: parsed.user_code,
        verification_uri,
        expires_in: parsed.expires_in.clamp(60, 1800),
        interval,
        message: parsed.message.unwrap_or_default(),
    })
}

async fn sleep_cancellable(total: Duration, cancel: &Arc<AtomicBool>) -> AppResult<()> {
    let cancel_bg = cancel.clone();
    tauri::async_runtime::spawn_blocking(move || -> AppResult<()> {
        let deadline = Instant::now() + total;
        while Instant::now() < deadline {
            if cancel_bg.load(Ordering::Relaxed) {
                return Err(AppError::Cancelled("已取消微软正版登录".into()));
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(rem.min(Duration::from_millis(250)));
        }
        if cancel_bg.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled("已取消微软正版登录".into()));
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Other(format!("登录轮询等待线程异常: {e}")))?
}

/// Step 2: Poll Microsoft token endpoint until user completes browser auth, then run XBL -> XSTS -> MC -> Profile.
pub async fn poll_and_complete_login(
    app: &AppHandle,
    db: &Database,
    storage: &CasStorage,
    cancel: Arc<AtomicBool>,
    device_code: &str,
    initial_interval_secs: u64,
    expires_in_secs: u64,
) -> AppResult<AccountSummary> {
    ensure_ms_auth_enabled()?;
    let client_id = resolve_client_id(db)?;
    let client = build_http_client()?;
    let mut interval_secs = initial_interval_secs.clamp(2, 30);
    let deadline = Instant::now() + Duration::from_secs(expires_in_secs.clamp(60, 1800));

    emit_stage(
        Some(app),
        "polling",
        "等待你在浏览器中输入验证码并完成授权...",
    );

    let ms_tokens = loop {
        sleep_cancellable(Duration::from_secs(interval_secs), &cancel).await?;
        if Instant::now() >= deadline {
            return Err(AppError::Other("微软登录验证码已过期，请重新获取".into()));
        }

        let resp = client
            .post(MS_TOKEN_URL)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", client_id.as_str()),
                ("device_code", device_code),
            ])
            .send()
            .await
            .map_err(|e| AppError::Other(format!("轮询微软授权状态失败: {e}")))?;

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if status.is_success() {
            let tok: MsTokenSuccess = serde_json::from_str(&body)
                .map_err(|e| AppError::Other(format!("解析微软 OAuth Token 响应失败: {e}")))?;
            break tok;
        }

        if let Ok(err) = serde_json::from_str::<MsTokenError>(&body) {
            match err.error.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    interval_secs = (interval_secs + 5).min(30);
                    continue;
                }
                "authorization_declined" => {
                    return Err(AppError::Cancelled("你拒绝了微软账号登录授权".into()));
                }
                "expired_token" => {
                    return Err(AppError::Other("微软登录验证码已过期，请重新获取".into()));
                }
                "bad_verification_code" => {
                    return Err(AppError::InvalidInput(
                        "设备验证码无效，请重新发起登录".into(),
                    ));
                }
                other => {
                    let desc = err.error_description.unwrap_or_default();
                    return Err(AppError::Other(format!(
                        "微软授权失败（{other}）：{}",
                        desc.chars().take(180).collect::<String>()
                    )));
                }
            }
        }

        return Err(AppError::Other(format!(
            "微软授权接口返回异常状态 HTTP {status}"
        )));
    };

    let refresh_token = ms_tokens
        .refresh_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::Other("微软未返回 refresh_token，请确认 scope 包含 offline_access".into())
        })?;

    let (rec, _session) = complete_xbox_mc_and_persist(
        Some(app),
        &client,
        db,
        storage,
        &ms_tokens.access_token,
        refresh_token,
        true,
    )
    .await?;

    emit_stage(Some(app), "done", "微软正版账号登录成功");
    let active_id = db.get_active_account_id()?;
    Ok(account_to_summary(&rec, active_id.as_deref()))
}

async fn refresh_ms_oauth_token(
    client: &Client,
    client_id: &str,
    refresh_token: &str,
) -> AppResult<MsTokenSuccess> {
    let resp = client
        .post(MS_TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("scope", MS_OAUTH_SCOPE),
        ])
        .send()
        .await
        .map_err(|e| AppError::Other(format!("刷新微软登录令牌失败（请检查网络或代理）: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if status.is_success() {
        return serde_json::from_str::<MsTokenSuccess>(&body)
            .map_err(|e| AppError::Other(format!("解析微软刷新令牌响应失败: {e}")));
    }

    if let Ok(err) = serde_json::from_str::<MsTokenError>(&body) {
        if err.error == "invalid_grant" || err.error == "interaction_required" {
            return Err(AppError::Other(format!(
                "{RELOGIN_REQUIRED_TAG} 微软登录凭证已过期或被撤销，请前往账号管理重新登录。"
            )));
        }
        return Err(AppError::Other(format!(
            "刷新微软令牌失败（{}）",
            err.error
        )));
    }

    Err(AppError::Other(format!(
        "刷新微软令牌返回异常状态 HTTP {status}"
    )))
}

async fn authenticate_xbl(client: &Client, ms_access_token: &str) -> AppResult<XblResponse> {
    let payload = json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={ms_access_token}"),
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT",
    });

    let resp = client
        .post(XBL_AUTH_URL)
        .header("Accept", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("连接 Xbox Live 验证服务失败: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(AppError::Other(format!(
            "Xbox Live 身份验证失败（HTTP {status}）"
        )));
    }
    let doc: Value = serde_json::from_str(&body)
        .map_err(|e| AppError::Other(format!("解析 Xbox Live 响应失败: {e}")))?;
    let token = doc["Token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Xbox Live 响应缺少 Token".into()))?
        .to_string();
    let uhs = doc["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Xbox Live 响应缺少用户哈希 (uhs)".into()))?
        .to_string();
    Ok(XblResponse { token, uhs })
}

async fn authenticate_xsts(client: &Client, xbl_token: &str) -> AppResult<XblResponse> {
    let payload = json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl_token],
        },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT",
    });

    let resp = client
        .post(XSTS_AUTH_URL)
        .header("Accept", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("连接 Xbox XSTS 授权服务失败: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        if let Ok(err_doc) = serde_json::from_str::<Value>(&body) {
            if let Some(xerr) = err_doc.get("XErr").and_then(|v| v.as_u64()) {
                if let Some(msg) = describe_xsts_error(xerr) {
                    return Err(AppError::Other(msg.to_string()));
                }
                return Err(AppError::Other(format!(
                    "Xbox XSTS 授权被拒绝（错误码 {xerr}）"
                )));
            }
        }
        return Err(AppError::Other(format!(
            "Xbox XSTS 授权失败（HTTP {status}）"
        )));
    }

    let doc: Value = serde_json::from_str(&body)
        .map_err(|e| AppError::Other(format!("解析 Xbox XSTS 响应失败: {e}")))?;
    let token = doc["Token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Xbox XSTS 响应缺少 Token".into()))?
        .to_string();
    let uhs = doc["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Xbox XSTS 响应缺少用户哈希 (uhs)".into()))?
        .to_string();
    Ok(XblResponse { token, uhs })
}

async fn authenticate_minecraft(
    client: &Client,
    uhs: &str,
    xsts_token: &str,
) -> AppResult<McLoginResult> {
    let payload = json!({
        "identityToken": format!("XBL3.0 x={uhs};{xsts_token}"),
    });

    let resp = client
        .post(MC_LOGIN_XBOX_URL)
        .header("Accept", "application/json")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("连接 Minecraft 登录服务失败: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let lower = body.to_lowercase();
        if status.as_u16() == 403 && lower.contains("invalid app registration") {
            return Err(AppError::Other(
                "当前 Azure Client ID 尚未通过 Mojang 官方审批（403 Invalid app registration）。请前往 https://aka.ms/AppRegInfo 提交应用审核，或在「账号管理 → 高级设置」中更换已获批的 Client ID。"
                    .into(),
            ));
        }
        return Err(AppError::Other(format!(
            "Minecraft 服务登录失败（HTTP {status}）"
        )));
    }

    let doc: Value = serde_json::from_str(&body)
        .map_err(|e| AppError::Other(format!("解析 Minecraft 登录响应失败: {e}")))?;
    let access_token = doc["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Minecraft 登录响应缺少 access_token".into()))?
        .to_string();
    let expires_in = doc["expires_in"].as_u64().unwrap_or(86400);
    let xuid = extract_xuid_from_jwt(&access_token);

    Ok(McLoginResult {
        access_token,
        expires_in,
        xuid,
    })
}

async fn fetch_minecraft_profile(
    client: &Client,
    mc_access_token: &str,
) -> AppResult<McProfileResult> {
    let resp = client
        .get(MC_PROFILE_URL)
        .bearer_auth(mc_access_token)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| AppError::Other(format!("获取 Minecraft 玩家档案失败: {e}")))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if status.as_u16() == 404 {
        return Err(AppError::NotFound(
            "该微软账号尚未拥有 Minecraft: Java Edition 档案（若通过 Xbox Game Pass 订阅游玩，请先在 minecraft.net 或官方启动器初始化游戏昵称）。"
                .into(),
        ));
    }
    if !status.is_success() {
        return Err(AppError::Other(format!(
            "读取 Minecraft 玩家档案失败（HTTP {status}）"
        )));
    }

    let doc: Value = serde_json::from_str(&body)
        .map_err(|e| AppError::Other(format!("解析 Minecraft 玩家档案失败: {e}")))?;
    let raw_id = doc["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Minecraft 玩家档案缺少 id".into()))?;
    let username = doc["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other("Minecraft 玩家档案缺少玩家名".into()))?
        .to_string();

    let uuid_hex = strip_uuid_dashes(raw_id)?;
    let uuid_dashed = format_dashed_uuid(&uuid_hex)?;

    let skin_url = doc["skins"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|s| s["state"].as_str() == Some("ACTIVE"))
                .or_else(|| arr.first())
        })
        .and_then(|s| s["url"].as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(ToOwned::to_owned);

    Ok(McProfileResult {
        uuid_hex,
        uuid_dashed,
        username,
        skin_url,
    })
}

async fn download_and_cache_skin(
    client: &Client,
    storage: &CasStorage,
    uuid_hex: &str,
    skin_url: &str,
) -> bool {
    let Ok(resp) = client.get(skin_url).send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    let Ok(bytes) = resp.bytes().await else {
        return false;
    };
    // Validate PNG magic header and reasonable skin file size (<= 512 KB)
    if bytes.len() < 8 || bytes.len() > 512 * 1024 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return false;
    }
    storage.store_avatar(uuid_hex, &bytes).is_ok()
}

async fn complete_xbox_mc_and_persist(
    app: Option<&AppHandle>,
    client: &Client,
    db: &Database,
    storage: &CasStorage,
    ms_access_token: &str,
    ms_refresh_token: &str,
    set_active: bool,
) -> AppResult<(AccountRecord, ValidMcSession)> {
    emit_stage(app, "xbl", "正在验证 Xbox Live 身份...");
    let xbl = authenticate_xbl(client, ms_access_token).await?;

    emit_stage(app, "xsts", "正在获取 Xbox XSTS 安全令牌...");
    let xsts = authenticate_xsts(client, &xbl.token).await?;

    emit_stage(app, "minecraft", "正在向 Minecraft 服务交换正版凭证...");
    let mc_login = authenticate_minecraft(client, &xsts.uhs, &xsts.token).await?;

    emit_stage(app, "profile", "正在拉取正版角色档案与皮肤...");
    let profile = fetch_minecraft_profile(client, &mc_login.access_token).await?;

    let has_avatar = match profile.skin_url.as_deref() {
        Some(url) => download_and_cache_skin(client, storage, &profile.uuid_hex, url).await,
        None => false,
    };

    let ms_refresh_enc = auth_crypto::encrypt_secret(ms_refresh_token)?;
    let mc_access_enc = auth_crypto::encrypt_secret(&mc_login.access_token)?;
    let expires_at =
        (Utc::now() + ChronoDuration::seconds(mc_login.expires_in as i64)).to_rfc3339();

    let rec = db.upsert_microsoft_account(
        &profile.username,
        &profile.uuid_dashed,
        mc_login.xuid.as_deref(),
        &ms_refresh_enc,
        &mc_access_enc,
        &expires_at,
        profile.skin_url.as_deref(),
        has_avatar,
        set_active,
    )?;

    let session = ValidMcSession {
        account_id: rec.id.clone(),
        username: profile.username,
        uuid_dashed: profile.uuid_dashed,
        uuid_hex: profile.uuid_hex,
        access_token: mc_login.access_token,
        xuid: mc_login.xuid.unwrap_or_else(|| "0".to_string()),
    };

    Ok((rec, session))
}

/// Ensure a Microsoft account has a valid, non-expiring Minecraft session token.
/// Silently refreshes using the stored encrypted `refresh_token` if needed (or when `force_refresh` is true).
pub async fn ensure_valid_mc_session(
    db: &Database,
    storage: &CasStorage,
    account_id: &str,
    force_refresh: bool,
) -> AppResult<(AccountRecord, ValidMcSession)> {
    ensure_ms_auth_enabled()?;
    let rec = db
        .get_account_record(account_id)?
        .ok_or_else(|| AppError::NotFound(format!("未找到账号: {account_id}")))?;
    if rec.account_type != "microsoft" {
        return Err(AppError::InvalidInput(
            "仅微软正版账号支持正版凭证验证".into(),
        ));
    }

    if !force_refresh {
        let valid_until_ok = rec
            .mc_token_expires_at
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc) > Utc::now() + ChronoDuration::minutes(5))
            .unwrap_or(false);
        if valid_until_ok {
            if let Some(mc_enc) = rec.mc_access_token_enc.as_deref() {
                if let Ok(access_token) = auth_crypto::decrypt_secret(mc_enc) {
                    let uuid_hex = strip_uuid_dashes(&rec.uuid)?;
                    let session = ValidMcSession {
                        account_id: rec.id.clone(),
                        username: rec.username.clone(),
                        uuid_dashed: rec.uuid.clone(),
                        uuid_hex,
                        access_token,
                        xuid: rec.xuid.clone().unwrap_or_else(|| "0".to_string()),
                    };
                    return Ok((rec, session));
                }
            }
        }
    }

    let refresh_enc = rec.ms_refresh_token_enc.as_deref().ok_or_else(|| {
        AppError::Other(format!(
            "{RELOGIN_REQUIRED_TAG} 缺少微软刷新凭证，请前往账号管理重新登录。"
        ))
    })?;
    let refresh_token = match auth_crypto::decrypt_secret(refresh_enc) {
        Ok(tok) => tok,
        Err(DecryptError::KeyUnavailable(_)) => {
            return Err(AppError::Other(format!(
                "{RELOGIN_REQUIRED_TAG} 当前设备无法解密该账号的本地微软凭证（可能来自其他电脑的便携目录），请重新登录。"
            )));
        }
        Err(DecryptError::Corrupted(_)) => {
            return Err(AppError::Other(format!(
                "{RELOGIN_REQUIRED_TAG} 本地微软凭证已损坏，请重新登录。"
            )));
        }
    };

    let client_id = resolve_client_id(db)?;
    let client = build_http_client()?;
    let refreshed = refresh_ms_oauth_token(&client, &client_id, &refresh_token).await?;
    let next_refresh = refreshed
        .refresh_token
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&refresh_token);

    complete_xbox_mc_and_persist(
        None,
        &client,
        db,
        storage,
        &refreshed.access_token,
        next_refresh,
        false,
    )
    .await
}

/// Explicitly refresh a Microsoft account's tokens, profile name, and skin avatar.
pub async fn refresh_microsoft_account(
    db: &Database,
    storage: &CasStorage,
    account_id: &str,
) -> AppResult<AccountSummary> {
    ensure_ms_auth_enabled()?;
    let (rec, _) = ensure_valid_mc_session(db, storage, account_id, true).await?;
    let active_id = db.get_active_account_id()?;
    Ok(account_to_summary(&rec, active_id.as_deref()))
}
