use super::CURSEFORGE_API;
use crate::core::download_scheduler::DownloadScheduler;
use crate::core::modpack::remote;
use crate::error::{AppError, AppResult};
use reqwest::{Client, Url};
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

pub fn sanitize_curseforge_key(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
        })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn diagnose_curseforge_key_format(key: &str) -> Option<String> {
    if key.is_empty() {
        return Some("API Key 不能为空".into());
    }
    let is_uuid = key.len() == 36
        && key.chars().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    if is_uuid {
        return Some(
            "你粘贴的是 UUID 格式的网页上传 Token（curseforge.com/account/api-tokens），该 Token 仅用于上传模组、无法用于搜索下载！请前往 console.curseforge.com → API Keys 复制以 `$2a$10$` 开头的 60 位 Core API Key。".into(),
        );
    }
    let bytes = key.as_bytes();
    if key.len() < 30
        || !matches!(key.get(..4), Some("$2a$" | "$2b$" | "$2y$"))
        || !bytes[4..6].iter().all(u8::is_ascii_digit)
        || bytes[6] != b'$'
        || !bytes[7..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/'))
    {
        return Some(
            "该内容不符合 CurseForge Core API Key 格式（应以 `$2a$10$` 开头、约 60 位）。请确认是从 console.curseforge.com → API Keys 复制的密钥值，而非 Key 名称或组织 ID。".into(),
        );
    }
    None
}

fn summarize_http_error_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if lower.contains("cloudflare") || lower.contains("cf-ray") || lower.contains("<html") {
        return "（疑似 Cloudflare 防护拦截了当前 IP/代理节点，请尝试切换代理节点或直连后重试）"
            .to_string();
    }
    let clean: String = trimmed.chars().take(160).collect();
    format!("（服务端返回: {clean}）")
}

pub async fn verify_curseforge_api_key(raw_key: &str) -> AppResult<String> {
    let key = sanitize_curseforge_key(raw_key);
    if let Some(msg) = diagnose_curseforge_key_format(&key) {
        return Err(AppError::InvalidInput(msg));
    }
    let client = build_client()?;
    let resp = client
        .get(format!("{CURSEFORGE_API}/mods/search"))
        .header("x-api-key", &key)
        .header("Accept", "application/json")
        .query(&[("gameId", "432"), ("classId", "6"), ("pageSize", "1")])
        .send()
        .await
        .map_err(|e| {
            AppError::Other(format!("连接 CurseForge 失败（请检查网络或代理设置）: {e}"))
        })?;

    let doc: Value = checked_response(resp, "CurseForge")
        .await?
        .json()
        .await
        .map_err(|e| AppError::Other(format!("CurseForge 验证响应不是 JSON：{e}")))?;
    if !doc["data"].is_array() {
        return Err(AppError::Other("CurseForge 验证响应缺少有效 data".into()));
    }
    Ok(key)
}

pub(crate) async fn checked_response(
    resp: reqwest::Response,
    service: &str,
) -> AppResult<reqwest::Response> {
    let status = resp.status().as_u16();
    if status == 200 {
        return Ok(resp);
    }
    let retry = resp
        .headers()
        .get("Retry-After")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("稍后")
        .to_owned();
    let detail = match status {
        429 => format!("请求过于频繁，Retry-After: {retry}"),
        403 if service == "CurseForge" => {
            let mut resp = resp;
            let detail = match resp.chunk().await {
                Ok(Some(body)) => summarize_http_error_body(&String::from_utf8_lossy(&body)),
                Ok(None) => String::new(),
                Err(e) => format!("（读取错误详情失败：{e}）"),
            };
            format!("拒绝访问，请检查 Core API Key 权限、有效期和代理节点{detail}")
        }
        403 | 404 if service == "下载服务器" => {
            "文件不可用或分发受限，请在原站页面下载".to_owned()
        }
        403 => "拒绝访问，请检查分发权限或代理".to_owned(),
        _ => "服务返回异常".to_owned(),
    };
    Err(AppError::Other(format!(
        "{service} HTTP {status}：{detail}"
    )))
}

#[cfg(windows)]
pub(crate) fn proxy_settings() -> Option<(String, String)> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if key.get_value::<u32, _>("ProxyEnable").ok()? == 0 {
        return None;
    }
    Some((
        key.get_value("ProxyServer").ok()?,
        key.get_value("ProxyOverride").unwrap_or_default(),
    ))
}
#[cfg(not(windows))]
pub(crate) fn proxy_settings() -> Option<(String, String)> {
    None
}

pub(crate) fn proxy_for(server: &str, scheme: &str) -> Option<String> {
    let mut socks = None;
    for part in server.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (protocol, address) = part.split_once('=').unwrap_or((scheme, part));
        let address = address.trim();
        if address.is_empty() {
            continue;
        }
        let normalized = |prefix: &str| {
            if address.contains("://") {
                address.to_owned()
            } else {
                format!("{prefix}://{address}")
            }
        };
        if protocol.trim().eq_ignore_ascii_case(scheme) {
            return Some(normalized("http"));
        }
        if protocol.trim().eq_ignore_ascii_case("socks") {
            socks = Some(normalized("socks5h"));
        }
    }
    socks
}

pub(crate) fn bypass_proxy(rules: &str, url: &Url) -> bool {
    let host = url.host_str().unwrap_or("");
    let authority = format!("{host}:{}", url.port_or_known_default().unwrap_or(0));
    rules.split(';').map(str::trim).any(|rule| {
        let rule = rule.to_ascii_lowercase();
        let rule = rule
            .strip_prefix(&format!("{}://", url.scheme()))
            .unwrap_or(&rule);
        if rule == "<local>" {
            return !host.contains(['.', ':']);
        }
        let target = if rule.contains(':') {
            authority.as_str()
        } else {
            host
        };
        if let Some((left, right)) = rule.split_once('*') {
            target.starts_with(left) && target.ends_with(right)
        } else {
            target == rule
        }
    })
}

// Legacy callers make HTTPS requests and accept only one proxy URL.
pub fn detect_windows_system_proxy() -> Option<String> {
    let (server, rules) = proxy_settings()?;
    if rules.split(';').any(|r| r.trim() == "*") {
        return None;
    }
    proxy_for(&server, "https")
}

pub(crate) fn market_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        // Never forward API credentials across hosts. Recheck every CDN redirect.
        let url = attempt.url();
        let same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == url.origin());
        if attempt.previous().len() >= 5
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || (!same_origin
                && !(attempt.previous().first().is_some_and(trusted_download)
                    && trusted_download(url)
                    && attempt.previous()[0].host_str() != Some("api.curseforge.com")))
        {
            attempt.error("不安全的重定向")
        } else {
            attempt.follow()
        }
    })
}

pub(crate) fn scheduled_client(scheduler: &DownloadScheduler) -> AppResult<Client> {
    remote::scoped_client(scheduler, market_redirects(), true)
}

pub(crate) fn build_client() -> AppResult<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let mut builder = Client::builder()
        .user_agent(crate::core::app_config::HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(90))
        .redirect(market_redirects());
    if let Some((server, rules)) =
        proxy_settings().filter(|(_, rules)| !rules.split(';').any(|r| r.trim() == "*"))
    {
        if let Some(proxy) = proxy_for(&server, "https") {
            reqwest::Proxy::https(&proxy).map_err(|e| {
                AppError::Other(format!(
                    "系统代理不可用（当前构建需要 HTTP/HTTPS 代理）：{e}"
                ))
            })?;
        }
        builder = builder.proxy(reqwest::Proxy::custom(move |url| {
            if bypass_proxy(&rules, url) {
                None
            } else {
                proxy_for(&server, url.scheme())
            }
        }));
    }
    let client = builder
        .build()
        .map_err(|e| AppError::Other(format!("初始化 HTTP 客户端失败: {e}")))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

pub(crate) fn network_error(e: reqwest::Error) -> AppError {
    let what = if e.is_timeout() {
        "网络超时"
    } else if e.is_decode() {
        "解析服务响应失败"
    } else {
        "网络请求失败"
    };
    AppError::Other(format!("{what}：{e}"))
}

fn trusted_download(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some(
                "cdn.modrinth.com"
                    | "edge.forgecdn.net"
                    | "mediafilez.forgecdn.net"
                    | "media.forgecdn.net"
                    | "api.curseforge.com"
            )
        )
}

pub(crate) fn validate_url(raw: &str) -> AppResult<()> {
    if !raw
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        || raw.chars().any(char::is_control)
        || raw.contains('\\')
        || !Url::parse(raw).is_ok_and(|u| trusted_download(&u))
    {
        return Err(AppError::InvalidInput(
            "下载地址必须使用受信任平台的 HTTPS 链接".into(),
        ));
    }
    Ok(())
}
