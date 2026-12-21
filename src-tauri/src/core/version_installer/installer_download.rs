use super::{
    download, installer_urls, official_installer_url, with_download_proxy, DownloadContext,
};
use crate::core::download_scheduler::{redact_urls_in_message, DownloadPolicy};
use crate::error::{AppError, AppResult};
use crate::models::ProgressEvent;
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::json;
use std::path::Path;
use std::time::Duration;

pub(super) const MAX_INSTALLER_REDIRECTS: usize = 5;

const MAX_CHECKSUM_BODY_BYTES: usize = 1024;
const INSTALLER_CHECKSUM_TIMEOUT: Duration = Duration::from_secs(8);

pub(super) fn build_installer_client(
    policy: &DownloadPolicy,
    official_only: bool,
) -> AppResult<Client> {
    let builder = Client::builder()
        .user_agent(crate::core::app_config::HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .gzip(false)
        .referer(false)
        .redirect(build_installer_redirect_policy(official_only));
    with_download_proxy(builder, policy)?
        .build()
        .map_err(|e| AppError::Other(format!("初始化安装器客户端失败: {e}")))
}

/// Validate a single redirect hop for installer downloads:
/// enforces HTTPS, rejects URL credentials, and caps total redirect hops.
pub(crate) fn installer_redirect_action(
    target_url: &reqwest::Url,
    previous_hops: usize,
) -> AppResult<()> {
    if previous_hops > MAX_INSTALLER_REDIRECTS {
        return Err(AppError::InvalidInput(format!(
            "安装器下载重定向次数超过安全上限 ({MAX_INSTALLER_REDIRECTS} 次)"
        )));
    }
    validate_installer_final_url(target_url)
}

pub(super) fn official_maven_url(url: &reqwest::Url) -> bool {
    validate_installer_final_url(url).is_ok()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| OFFICIAL_MAVEN_CHECKSUM_HOSTS.contains(&host))
}

pub(super) fn build_installer_redirect_policy(official_only: bool) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if official_only && !official_maven_url(attempt.url()) {
            return attempt.error("无官方摘要时禁止跨至第三方安装器源");
        }
        if let Err(err) = installer_redirect_action(attempt.url(), attempt.previous().len()) {
            return attempt.error(err);
        }
        attempt.follow()
    })
}

const TRUSTED_INSTALLER_HOSTS: &[&str] = &[
    "maven.minecraftforge.net",
    "files.minecraftforge.net",
    "maven.neoforged.net",
    "bmclapi2.bangbang93.com",
];

const OFFICIAL_MAVEN_CHECKSUM_HOSTS: &[&str] = &["maven.minecraftforge.net", "maven.neoforged.net"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstallerChecksum {
    Sha256(String),
    Sha1(String),
}

pub(crate) fn parse_maven_checksum(body: &str, expected_hex_len: usize) -> Option<String> {
    let token = body.split_whitespace().next()?;
    if token.len() == expected_hex_len && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

async fn read_bounded_checksum_body(resp: reqwest::Response) -> Option<String> {
    if resp
        .content_length()
        .is_some_and(|cl| cl > MAX_CHECKSUM_BODY_BYTES as u64)
    {
        return None;
    }
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::with_capacity(128);
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.ok()?;
        if buf.len().saturating_add(chunk.len()) > MAX_CHECKSUM_BODY_BYTES {
            return None;
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).ok()
}

/// Best-effort fetch of an official Maven sidecar checksum (`.sha256` preferred, then `.sha1`).
/// Only queries `OFFICIAL_MAVEN_CHECKSUM_HOSTS` (never third-party mirrors) and enforces per-hop HTTPS redirects.
pub(crate) async fn fetch_official_installer_checksum(
    client: &Client,
    official_jar_url: &str,
) -> Option<InstallerChecksum> {
    let parsed = validate_installer_url(official_jar_url).ok()?;
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !OFFICIAL_MAVEN_CHECKSUM_HOSTS.contains(&host.as_str()) {
        return None;
    }

    for (ext, hex_len, is_sha256) in [(".sha256", 64usize, true), (".sha1", 40usize, false)] {
        let sidecar_url = format!("{official_jar_url}{ext}");
        let resp = match client
            .get(&sidecar_url)
            .timeout(INSTALLER_CHECKSUM_TIMEOUT)
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                eprintln!(
                    "[CraftShelf] 获取官方 Maven 校验文件失败 ({sidecar_url}): {err}；无官方摘要时仅允许官方源并校验结构和版本"
                );
                continue;
            }
        };
        if !official_maven_url(resp.url()) {
            eprintln!(
                "[CraftShelf] 官方 Maven 校验文件重定向不安全 ({sidecar_url})；拒绝使用第三方摘要"
            );
            return None;
        }
        if !resp.status().is_success() {
            continue;
        }
        if let Some(body) = read_bounded_checksum_body(resp).await {
            if let Some(hex) = parse_maven_checksum(&body, hex_len) {
                return Some(if is_sha256 {
                    InstallerChecksum::Sha256(hex)
                } else {
                    InstallerChecksum::Sha1(hex)
                });
            }
        }
    }

    eprintln!(
        "[CraftShelf] 未找到官方 Maven 校验文件 ({official_jar_url}.sha256/.sha1)；无官方摘要时仅允许官方源并校验结构和版本"
    );
    None
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum InstallerVerification {
    OfficialDigest(InstallerChecksum),
    OfficialSourceStructureOnly,
}

impl InstallerVerification {
    pub(super) fn sources(
        &self,
        kind: &str,
        mc: &str,
        version: &str,
        mirror: &str,
    ) -> AppResult<Vec<String>> {
        let urls = match self {
            Self::OfficialDigest(_) => installer_urls(kind, mc, version, mirror),
            Self::OfficialSourceStructureOnly => vec![official_installer_url(kind, mc, version)],
        };
        for url in &urls {
            let parsed = validate_installer_url(url)?;
            if matches!(self, Self::OfficialSourceStructureOnly) && !official_maven_url(&parsed) {
                return Err(AppError::InvalidInput(
                    "缺少官方摘要，拒绝第三方安装器".into(),
                ));
            }
        }
        Ok(urls)
    }
}

pub(super) fn format_official_installer_fallback_error(kind: &str, err: AppError) -> AppError {
    let official_host = if kind == "neoforge" {
        "maven.neoforged.net"
    } else {
        "maven.minecraftforge.net"
    };
    let hint = format!(
        "无法连接官方 Maven（{official_host}）校验安装器摘要或下载官方安装包（为保证安全，未取得官方摘要时不会回退到第三方镜像）。请检查网络或代理设置，或手动下载官方安装器后通过“本地安装器”导入。"
    );
    let wrap = |msg: String| {
        let detail = redact_urls_in_message(&msg);
        format!("{hint} 原始错误：{detail}")
    };
    match err {
        AppError::NetworkTimeout(msg) => AppError::NetworkTimeout(wrap(msg)),
        AppError::HttpError {
            status,
            message,
            retryable,
        } => AppError::HttpError {
            status,
            message: wrap(message),
            retryable,
        },
        AppError::ProxyError(msg) => AppError::ProxyError(wrap(msg)),
        AppError::Other(msg) => AppError::Other(wrap(msg)),
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn download_verified_installer<F: Fn(ProgressEvent) + Sync>(
    ctx: &DownloadContext,
    root: &Path,
    kind: &str,
    mc: &str,
    version: &str,
    mirror: &str,
    dest: &Path,
    task: &str,
    label: &str,
    on_progress: &F,
) -> AppResult<()> {
    ctx.checkpoint().await?;
    let policy = ctx.scheduler.policy();
    let official_client = build_installer_client(&policy, true)?;
    let official_url = official_installer_url(kind, mc, version);
    let verification = {
        let _permit = ctx
            .scheduler
            .acquire_permit_cancellable(&ctx.cancel)
            .await?;
        fetch_official_installer_checksum(&official_client, &official_url)
            .await
            .map(InstallerVerification::OfficialDigest)
            .unwrap_or(InstallerVerification::OfficialSourceStructureOnly)
    };
    let urls = verification.sources(kind, mc, version, mirror)?;
    let mut meta = json!({
        "installer":true,
        "expectedLoaderKind":kind,
        "expectedMcVersion":mc,
        "expectedLoaderVersion":version
    });
    let official_only = matches!(
        verification,
        InstallerVerification::OfficialSourceStructureOnly
    );
    let client = match verification {
        InstallerVerification::OfficialDigest(hash) => {
            match hash {
                InstallerChecksum::Sha256(h) => meta["sha256"] = json!(h),
                InstallerChecksum::Sha1(h) => meta["sha1"] = json!(h),
            }
            build_installer_client(&policy, false)?
        }
        InstallerVerification::OfficialSourceStructureOnly => {
            on_progress(ProgressEvent::new(
                task,
                0,
                100,
                "未获取官方摘要，仅从官方源下载并校验安装器结构及版本",
            ));
            official_client
        }
    };
    let result = download(
        ctx,
        &client,
        &urls,
        dest,
        &meta,
        task,
        label,
        on_progress,
        Some(root),
    )
    .await;
    match result {
        Ok(()) => Ok(()),
        Err(e @ AppError::Cancelled(_)) => Err(e),
        Err(err) if official_only => Err(format_official_installer_fallback_error(kind, err)),
        Err(err) => Err(err),
    }
}

/// Validate that a Forge / NeoForge installer download URL uses HTTPS and targets an official allowlisted host.
pub(crate) fn validate_installer_url(raw: &str) -> AppResult<reqwest::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) || trimmed.contains('\\') {
        return Err(AppError::InvalidInput("安装器下载地址包含非法字符".into()));
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|e| AppError::InvalidInput(format!("安装器下载地址无效: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(AppError::InvalidInput(
            "安装器下载地址必须使用 https:// 协议".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::InvalidInput(
            "安装器下载地址不允许包含凭据信息".into(),
        ));
    }
    if parsed.port().is_some() {
        return Err(AppError::InvalidInput(
            "安装器下载地址不允许使用非标准端口".into(),
        ));
    }
    let host = parsed
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !TRUSTED_INSTALLER_HOSTS.contains(&host.as_str()) {
        return Err(AppError::InvalidInput(format!(
            "安装器来源域名不在受信任白名单内: {host}"
        )));
    }
    Ok(parsed)
}

/// Validate that a post-redirect installer response URL did not downgrade from HTTPS or attach credentials.
/// Redirect hosts are intentionally not restricted to the initial allowlist because BMCLAPI 302-redirects
/// to community OpenBMCLAPI edge nodes. Such hops require an official digest.
pub(crate) fn validate_installer_final_url(final_url: &reqwest::Url) -> AppResult<()> {
    if final_url.scheme() != "https" {
        return Err(AppError::InvalidInput(format!(
            "安装器下载重定向被降级为非 HTTPS 协议，已拒绝: {}",
            final_url.scheme()
        )));
    }
    if !final_url.username().is_empty() || final_url.password().is_some() {
        return Err(AppError::InvalidInput(
            "安装器下载重定向目标不允许包含凭据信息".into(),
        ));
    }
    Ok(())
}
