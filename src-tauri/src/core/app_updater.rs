use crate::core::app_config::{current_app_version, current_build_channel, current_build_commit};
use crate::core::download_scheduler::DownloadScheduler;
use crate::core::fs_safety::sanitize_single_filename;
use crate::core::storage::current_exe_dir;
use crate::core::task_manager::{TaskHandle, TaskStatus};
use crate::core::updater_config::{
    asset_rel_path, build_candidate_urls, canonical_asset_url, canonical_manifest_url_for_channel,
    commits_match, effective_commit_sha, format_custom_source_label, is_remote_build_newer,
    manifest_rel_path_for_channel, normalize_and_validate_custom_mirror, parse_semver_version,
    updater_public_key, updater_repo, validate_mirror_mode, validate_update_channel,
    EVENT_APP_UPDATE_PROGRESS, HTTP_USER_AGENT, MANIFEST_REQUEST_TIMEOUT, MAX_ASSET_BYTES,
    MAX_MANIFEST_BYTES, MIRROR_MODE_AUTO, MIRROR_MODE_CUSTOM, PROGRESS_THROTTLE_MS,
    SETTING_UPDATE_CHANNEL, SETTING_UPDATE_CUSTOM_FALLBACK, SETTING_UPDATE_CUSTOM_MIRROR_URL,
    SETTING_UPDATE_IGNORED_VERSION, SETTING_UPDATE_MIRROR_MODE, SOURCE_LABEL_CUSTOM,
    SOURCE_LABEL_OFFICIAL, STAGE_APPLYING, STAGE_DOWNLOADING, STAGE_EXTRACTING, STAGE_VERIFYING,
    UPDATE_CHANNEL_CI, UPDATE_CHANNEL_STABLE,
};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    AppUpdateInfo, AppUpdateProgressEvent, ApplyAppUpdateResult, ChangelogSection, MirrorTestResult,
};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;
use zip::ZipArchive;

pub const PORTABLE_OLD_EXE_NAME: &str = "craftshelf.exe.old";
pub const PORTABLE_NEW_EXE_TMP_NAME: &str = ".craftshelf-update-new.exe.tmp";
pub const PORTABLE_ZIP_EXE_ENTRY: &str = "CraftShelf-Portable/craftshelf.exe";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    Nsis,
    Portable,
}

impl InstallKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            InstallKind::Nsis => "nsis",
            InstallKind::Portable => "portable",
        }
    }
}

/// Detect whether the executable directory represents an NSIS installation or a Portable copy.
///
/// Detection priority:
/// 1. `craftshelf_data_dir.txt` -> `Portable`
/// 2. `uninstall.exe` -> `Nsis`
/// 3. `CraftShelfData/craftshelf.db` -> `Portable`
/// 4. Default -> `Portable`
pub fn detect_install_kind_in_dir(exe_dir: &Path) -> InstallKind {
    if exe_dir.join("craftshelf_data_dir.txt").is_file() {
        return InstallKind::Portable;
    }
    if exe_dir.join("uninstall.exe").is_file() || exe_dir.join("Uninstall.exe").is_file() {
        return InstallKind::Nsis;
    }
    if exe_dir
        .join("CraftShelfData")
        .join("craftshelf.db")
        .is_file()
    {
        return InstallKind::Portable;
    }
    InstallKind::Portable
}

pub fn detect_current_install_kind() -> InstallKind {
    current_exe_dir()
        .map(|dir| detect_install_kind_in_dir(&dir))
        .unwrap_or(InstallKind::Portable)
}

/// Silently clean up leftover portable self-update files (`craftshelf.exe.old` and temp staging exe).
pub fn cleanup_stale_update_artifacts_in_dir(exe_dir: &Path) {
    for name in [PORTABLE_OLD_EXE_NAME, PORTABLE_NEW_EXE_TMP_NAME] {
        let candidate = exe_dir.join(name);
        if candidate.is_file() {
            let _ = fs::remove_file(&candidate);
        }
    }
}

pub fn cleanup_stale_update_artifacts() {
    if let Some(exe_dir) = current_exe_dir() {
        cleanup_stale_update_artifacts_in_dir(&exe_dir);
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestEnvelope {
    schema_version: u32,
    payload: String,
    signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestAsset {
    pub filename: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestAssets {
    pub nsis: ManifestAsset,
    pub portable: ManifestAsset,
}

fn default_channel_stable() -> String {
    UPDATE_CHANNEL_STABLE.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedUpdateManifest {
    pub version: String,
    pub tag: String,
    #[serde(default = "default_channel_stable")]
    pub channel: String,
    #[serde(default)]
    pub commit: Option<String>,
    pub pub_date: String,
    pub release_url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub changelog_sections: Vec<ChangelogSection>,
    pub assets: ManifestAssets,
}

fn validate_manifest_asset(asset: &ManifestAsset, kind_label: &str) -> AppResult<()> {
    sanitize_single_filename(&asset.filename)
        .map_err(|e| AppError::InvalidInput(format!("更新清单 {kind_label} 文件名非法: {e}")))?;

    if asset.size == 0 || asset.size > MAX_ASSET_BYTES {
        return Err(AppError::InvalidInput(format!(
            "更新清单 {kind_label} 文件大小异常: {} 字节",
            asset.size
        )));
    }

    if asset.sha256.len() != 64
        || !asset
            .sha256
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(AppError::InvalidInput(format!(
            "更新清单 {kind_label} SHA-256 哈希格式无效"
        )));
    }
    Ok(())
}

/// Strictly verify an atomic signed `update-manifest.json` envelope with Ed25519 before parsing payload.
pub fn verify_manifest_envelope(
    raw_json: &str,
    expected_pubkey_b64: &str,
) -> AppResult<SignedUpdateManifest> {
    let pubkey_raw = BASE64_STANDARD
        .decode(expected_pubkey_b64.trim())
        .map_err(|e| AppError::Other(format!("内置更新验签公钥 Base64 格式错误: {e}")))?;
    let pubkey_arr: [u8; 32] = pubkey_raw
        .try_into()
        .map_err(|_| AppError::Other("内置更新验签公钥长度必须为 32 字节".into()))?;
    let verifying_key = VerifyingKey::from_bytes(&pubkey_arr)
        .map_err(|e| AppError::Other(format!("内置 Ed25519 公钥无效: {e}")))?;

    let envelope: ManifestEnvelope = serde_json::from_str(raw_json)
        .map_err(|e| AppError::InvalidInput(format!("更新清单信封 JSON 解析失败: {e}")))?;

    if envelope.schema_version != 1 {
        return Err(AppError::InvalidInput(format!(
            "不支持的更新清单信封版本: {}",
            envelope.schema_version
        )));
    }
    if envelope.payload.is_empty() {
        return Err(AppError::InvalidInput("更新清单缺少 payload 内容".into()));
    }
    if envelope.signature.trim().is_empty() {
        return Err(AppError::InvalidInput(
            "更新清单缺少 Ed25519 数字签名，已拒绝加载".into(),
        ));
    }

    let sig_raw = BASE64_STANDARD
        .decode(envelope.signature.trim())
        .map_err(|e| AppError::InvalidInput(format!("更新清单签名 Base64 解码失败: {e}")))?;
    let sig_arr: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| AppError::InvalidInput("更新清单 Ed25519 签名长度必须为 64 字节".into()))?;
    let signature = Signature::from_bytes(&sig_arr);

    verifying_key
        .verify_strict(envelope.payload.as_bytes(), &signature)
        .map_err(|_| {
            AppError::Other(
                "更新清单 Ed25519 数字签名校验失败（文件可能已被篡改或与官方公钥不匹配）".into(),
            )
        })?;

    let manifest: SignedUpdateManifest = serde_json::from_str(&envelope.payload).map_err(|e| {
        AppError::InvalidInput(format!("已签名更新清单 payload JSON 解析失败: {e}"))
    })?;

    parse_semver_version(&manifest.version)?;

    let tag = manifest.tag.trim();
    if tag.is_empty()
        || tag.contains("..")
        || tag
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '/' || c == '\\')
    {
        return Err(AppError::InvalidInput(format!(
            "更新清单包含非法 Release 标签: {}",
            manifest.tag
        )));
    }

    let parsed_release_url = reqwest::Url::parse(manifest.release_url.trim())
        .map_err(|_| AppError::InvalidInput("更新清单 releaseUrl 格式无效".into()))?;
    match parsed_release_url.scheme() {
        "https" => {}
        "http"
            if parsed_release_url
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1") => {}
        _ => {
            return Err(AppError::InvalidInput(
                "更新清单 releaseUrl 必须为安全的 https:// 链接".into(),
            ));
        }
    }

    validate_manifest_asset(&manifest.assets.nsis, "nsis")?;
    validate_manifest_asset(&manifest.assets.portable, "portable")?;

    Ok(manifest)
}

fn is_ci_release_tag(tag: &str) -> bool {
    let trimmed = tag.trim();
    trimmed.eq_ignore_ascii_case("ci-latest")
        || trimmed
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ci-v"))
}

/// Strictly validate that a signed manifest matches the requested update channel (`stable` / `ci`).
/// Rejects mismatched or unknown channels, as well as CI tags (`ci-latest` / `ci-v*`) delivered on the `stable` channel.
pub fn validate_manifest_channel(
    manifest: &SignedUpdateManifest,
    expected_channel: &str,
) -> AppResult<()> {
    let expected = validate_update_channel(expected_channel)?;
    let actual = validate_update_channel(&manifest.channel).map_err(|_| {
        AppError::InvalidInput(format!(
            "更新清单包含无效的发布通道标识: {}",
            manifest.channel
        ))
    })?;
    if actual != expected {
        return Err(AppError::InvalidInput(format!(
            "更新清单通道不匹配（期望 {expected}，实际 {actual}），已拒绝该更新源"
        )));
    }
    if expected == UPDATE_CHANNEL_STABLE && is_ci_release_tag(&manifest.tag) {
        return Err(AppError::InvalidInput(
            "Stable 通道拒绝接收 CI 标签（ci-latest / ci-v*）的更新清单，已拒绝该更新源".into(),
        ));
    }
    Ok(())
}

/// Strictly verify an Ed25519-signed update manifest envelope AND enforce exact channel matching.
pub fn verify_manifest_envelope_for_channel(
    raw_json: &str,
    expected_pubkey_b64: &str,
    expected_channel: &str,
) -> AppResult<SignedUpdateManifest> {
    let manifest = verify_manifest_envelope(raw_json, expected_pubkey_b64)?;
    validate_manifest_channel(&manifest, expected_channel)?;
    Ok(manifest)
}

// Share network budgets, never the general retry queue or its resumable files.
// Each installation must start with fresh signed metadata and a private temp dir.
struct UpdateNetwork<'a> {
    scheduler: &'a DownloadScheduler,
    client: Client,
    cancel: &'a AtomicBool,
}

impl<'a> UpdateNetwork<'a> {
    fn new(scheduler: &'a DownloadScheduler, cancel: &'a AtomicBool) -> AppResult<Self> {
        Ok(Self {
            scheduler,
            client: scheduler.build_client(HTTP_USER_AGENT)?,
            cancel,
        })
    }

    async fn account_bytes(&self, bytes: usize) -> AppResult<()> {
        Ok(self
            .scheduler
            .rate_limiter()
            .acquire(bytes, Some(self.cancel))
            .await?)
    }
}

struct UpdateMirrorPrefs {
    channel: String,
    mode: String,
    custom_url: Option<String>,
    custom_fallback: bool,
    ignored_version: Option<String>,
}

fn load_mirror_prefs(db: &Database) -> AppResult<UpdateMirrorPrefs> {
    let channel = match db.get_setting(SETTING_UPDATE_CHANNEL)?.as_deref() {
        Some("ci" | "CI") => UPDATE_CHANNEL_CI.to_string(),
        Some("stable" | "STABLE") => UPDATE_CHANNEL_STABLE.to_string(),
        _ => current_build_channel().to_string(),
    };
    let mode = db
        .get_setting(SETTING_UPDATE_MIRROR_MODE)?
        .unwrap_or_else(|| MIRROR_MODE_AUTO.to_string());
    let custom_url = db
        .get_setting(SETTING_UPDATE_CUSTOM_MIRROR_URL)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let custom_fallback = !matches!(
        db.get_setting(SETTING_UPDATE_CUSTOM_FALLBACK)?.as_deref(),
        Some("0" | "false" | "FALSE")
    );
    let ignored_version = db
        .get_setting(SETTING_UPDATE_IGNORED_VERSION)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    Ok(UpdateMirrorPrefs {
        channel,
        mode,
        custom_url,
        custom_fallback,
        ignored_version,
    })
}

async fn read_bounded_utf8_body(
    network: &UpdateNetwork<'_>,
    resp: reqwest::Response,
    max_bytes: usize,
) -> AppResult<String> {
    if let Some(cl) = resp.content_length() {
        if cl as usize > max_bytes {
            return Err(AppError::Other(format!(
                "更新清单响应过大（{cl} 字节），可能被代理页面劫持"
            )));
        }
    }
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::with_capacity(8192);
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| AppError::Other(format!("读取更新清单失败: {e}")))?;
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(AppError::Other(
                "更新清单响应体积超出安全上限，已中止读取".into(),
            ));
        }
        network.account_bytes(chunk.len()).await?;
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf)
        .map_err(|e| AppError::InvalidInput(format!("更新清单不是有效的 UTF-8 文本: {e}")))
}

async fn fetch_verified_manifest_from_candidates(
    network: &UpdateNetwork<'_>,
    candidates: &[(String, String)],
    expected_pubkey_b64: &str,
    expected_channel: &str,
) -> AppResult<(SignedUpdateManifest, String)> {
    if candidates.is_empty() {
        return Err(AppError::InvalidInput(
            "未配置可用的更新镜像地址，请在设置中填写有效的自定义镜像或开启自动回退".into(),
        ));
    }

    let mut errors: Vec<String> = Vec::new();
    for (source_label, url) in candidates {
        let _permit = network
            .scheduler
            .acquire_permit_cancellable(network.cancel)
            .await?;
        let resp = match network
            .client
            .get(url)
            .timeout(MANIFEST_REQUEST_TIMEOUT)
            .header("Accept", "application/json")
            .header("Cache-Control", "no-cache")
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("{source_label}: 网络请求失败 ({e})"));
                continue;
            }
        };

        let status = resp.status();
        if !status.is_success() {
            errors.push(format!("{source_label}: HTTP {}", status.as_u16()));
            continue;
        }

        let body = match read_bounded_utf8_body(network, resp, MAX_MANIFEST_BYTES).await {
            Ok(text) => text,
            Err(e @ AppError::Cancelled(_)) => return Err(e),
            Err(e) => {
                errors.push(format!("{source_label}: {e}"));
                continue;
            }
        };

        match verify_manifest_envelope_for_channel(&body, expected_pubkey_b64, expected_channel) {
            Ok(manifest) => return Ok((manifest, source_label.clone())),
            Err(e) => {
                errors.push(format!("{source_label}: {e}"));
                continue;
            }
        }
    }

    Err(AppError::Other(format!(
        "无法获取已签名的更新清单，所有更新源均不可用：{}",
        errors.join("；")
    )))
}

fn stable_manifest_covers_commit(stable: &SignedUpdateManifest, commit: &str) -> bool {
    if let Some(stable_commit) = effective_commit_sha(stable.commit.as_deref(), &stable.version) {
        if commits_match(&stable_commit, commit) {
            return true;
        }
    }
    stable.changelog_sections.iter().any(|section| {
        section
            .items
            .iter()
            .any(|item| commits_match(&item.hash, commit))
    })
}

fn pick_newer_manifest(
    ci_res: AppResult<(SignedUpdateManifest, String)>,
    stable_res: AppResult<(SignedUpdateManifest, String)>,
) -> AppResult<(SignedUpdateManifest, String)> {
    match (ci_res, stable_res) {
        (Ok(ci_pair), Ok(stable_pair)) => {
            if let Some(ci_commit) =
                effective_commit_sha(ci_pair.0.commit.as_deref(), &ci_pair.0.version)
            {
                if stable_manifest_covers_commit(&stable_pair.0, &ci_commit) {
                    return Ok(stable_pair);
                }
            }
            let ci_ver = parse_semver_version(&ci_pair.0.version);
            let st_ver = parse_semver_version(&stable_pair.0.version);
            match (ci_ver, st_ver) {
                (Ok(cv), Ok(sv)) if sv > cv => Ok(stable_pair),
                _ => Ok(ci_pair),
            }
        }
        (Ok(ci_pair), Err(_)) => Ok(ci_pair),
        (Err(_), Ok(stable_pair)) => Ok(stable_pair),
        (Err(ci_err), Err(_)) => Err(ci_err),
    }
}

async fn fetch_effective_manifest(
    network: &UpdateNetwork<'_>,
    repo: &str,
    channel: &str,
    mode: &str,
    custom_url: Option<&str>,
    custom_fallback: bool,
) -> AppResult<(SignedUpdateManifest, String)> {
    let pubkey = updater_public_key();
    if channel.eq_ignore_ascii_case(UPDATE_CHANNEL_CI) {
        let ci_canonical = canonical_manifest_url_for_channel(repo, UPDATE_CHANNEL_CI);
        let ci_rel = manifest_rel_path_for_channel(UPDATE_CHANNEL_CI);
        let ci_candidates =
            build_candidate_urls(mode, custom_url, custom_fallback, &ci_canonical, ci_rel);

        let st_canonical = canonical_manifest_url_for_channel(repo, UPDATE_CHANNEL_STABLE);
        let st_rel = manifest_rel_path_for_channel(UPDATE_CHANNEL_STABLE);
        let st_candidates =
            build_candidate_urls(mode, custom_url, custom_fallback, &st_canonical, st_rel);

        let (ci_res, st_res) = futures_util::future::join(
            fetch_verified_manifest_from_candidates(
                network,
                &ci_candidates,
                pubkey,
                UPDATE_CHANNEL_CI,
            ),
            fetch_verified_manifest_from_candidates(
                network,
                &st_candidates,
                pubkey,
                UPDATE_CHANNEL_STABLE,
            ),
        )
        .await;
        pick_newer_manifest(ci_res, st_res)
    } else {
        let canonical = canonical_manifest_url_for_channel(repo, UPDATE_CHANNEL_STABLE);
        let rel = manifest_rel_path_for_channel(UPDATE_CHANNEL_STABLE);
        let candidates = build_candidate_urls(mode, custom_url, custom_fallback, &canonical, rel);
        fetch_verified_manifest_from_candidates(network, &candidates, pubkey, UPDATE_CHANNEL_STABLE)
            .await
    }
}

fn manifest_to_update_info_with_running(
    manifest: &SignedUpdateManifest,
    source_label: String,
    install_kind: InstallKind,
    ignored_version: Option<&str>,
    running_ver: &str,
    running_commit: Option<&str>,
) -> AppResult<AppUpdateInfo> {
    let has_update = is_remote_build_newer(
        running_ver,
        running_commit,
        &manifest.version,
        manifest.commit.as_deref(),
    )?;
    let asset = match install_kind {
        InstallKind::Nsis => &manifest.assets.nsis,
        InstallKind::Portable => &manifest.assets.portable,
    };
    let latest_clean = manifest.version.trim().trim_start_matches(['v', 'V']);
    let is_ignored = ignored_version
        .is_some_and(|ign| ign.trim().trim_start_matches(['v', 'V']) == latest_clean);
    let channel = if manifest
        .channel
        .trim()
        .eq_ignore_ascii_case(UPDATE_CHANNEL_CI)
        || is_ci_release_tag(&manifest.tag)
    {
        UPDATE_CHANNEL_CI.to_string()
    } else {
        UPDATE_CHANNEL_STABLE.to_string()
    };

    Ok(AppUpdateInfo {
        has_update,
        current_version: running_ver.to_string(),
        latest_version: latest_clean.to_string(),
        tag: manifest.tag.clone(),
        channel,
        commit: manifest.commit.clone(),
        pub_date: manifest.pub_date.clone(),
        release_url: manifest.release_url.clone(),
        notes: manifest.notes.clone(),
        changelog_sections: manifest.changelog_sections.clone(),
        install_kind: install_kind.as_str().to_string(),
        asset_filename: asset.filename.clone(),
        asset_size: asset.size,
        asset_sha256: asset.sha256.clone(),
        source_label,
        is_ignored,
        is_dev_build: cfg!(debug_assertions),
        signature_verified: true,
    })
}

fn manifest_to_update_info(
    manifest: &SignedUpdateManifest,
    source_label: String,
    install_kind: InstallKind,
    ignored_version: Option<&str>,
) -> AppResult<AppUpdateInfo> {
    manifest_to_update_info_with_running(
        manifest,
        source_label,
        install_kind,
        ignored_version,
        current_app_version(),
        current_build_commit(),
    )
}

/// Check for application updates according to the user's configured channel & mirror policy.
pub async fn check_for_updates(
    db: &Database,
    scheduler: &DownloadScheduler,
) -> AppResult<AppUpdateInfo> {
    let prefs = load_mirror_prefs(db)?;
    let repo = updater_repo();
    let cancel = AtomicBool::new(false);
    let network = UpdateNetwork::new(scheduler, &cancel)?;
    let (manifest, source_label) = fetch_effective_manifest(
        &network,
        repo,
        &prefs.channel,
        &prefs.mode,
        prefs.custom_url.as_deref(),
        prefs.custom_fallback,
    )
    .await?;
    let install_kind = detect_current_install_kind();
    manifest_to_update_info(
        &manifest,
        source_label,
        install_kind,
        prefs.ignored_version.as_deref(),
    )
}

/// Probe a mirror mode / custom URL by fetching and verifying `update-manifest.json`, reporting latency.
pub async fn test_mirror_connection(
    scheduler: &DownloadScheduler,
    mode: &str,
    custom_url: Option<&str>,
    channel: Option<&str>,
) -> AppResult<MirrorTestResult> {
    let validated_mode = match validate_mirror_mode(mode) {
        Ok(m) => m,
        Err(e) => {
            return Ok(MirrorTestResult {
                ok: false,
                source_label: mode.to_string(),
                latency_ms: 0,
                latest_version: None,
                error: Some(e.to_string()),
            });
        }
    };
    let effective_channel = match channel {
        Some(ch) => validate_update_channel(ch)?,
        None => UPDATE_CHANNEL_STABLE,
    };

    let mut default_label = match validated_mode {
        MIRROR_MODE_CUSTOM => SOURCE_LABEL_CUSTOM.to_string(),
        MIRROR_MODE_AUTO => "自动加速".to_string(),
        _ => SOURCE_LABEL_OFFICIAL.to_string(),
    };

    let normalized_custom = if validated_mode == MIRROR_MODE_CUSTOM {
        match custom_url.map(normalize_and_validate_custom_mirror) {
            Some(Ok(url)) => {
                default_label = format_custom_source_label(&url);
                Some(url)
            }
            Some(Err(e)) => {
                return Ok(MirrorTestResult {
                    ok: false,
                    source_label: SOURCE_LABEL_CUSTOM.to_string(),
                    latency_ms: 0,
                    latest_version: None,
                    error: Some(e.to_string()),
                });
            }
            None => {
                return Ok(MirrorTestResult {
                    ok: false,
                    source_label: SOURCE_LABEL_CUSTOM.to_string(),
                    latency_ms: 0,
                    latest_version: None,
                    error: Some("请输入自定义加速镜像站地址".into()),
                });
            }
        }
    } else {
        None
    };

    let repo = updater_repo();
    let cancel = AtomicBool::new(false);
    let network = UpdateNetwork::new(scheduler, &cancel)?;
    let started = Instant::now();
    match fetch_effective_manifest(
        &network,
        repo,
        effective_channel,
        validated_mode,
        normalized_custom.as_deref(),
        false,
    )
    .await
    {
        Ok((manifest, source_label)) => Ok(MirrorTestResult {
            ok: true,
            source_label,
            latency_ms: started.elapsed().as_millis() as u64,
            latest_version: Some(
                manifest
                    .version
                    .trim()
                    .trim_start_matches(['v', 'V'])
                    .to_string(),
            ),
            error: None,
        }),
        Err(e) => Ok(MirrorTestResult {
            ok: false,
            source_label: default_label,
            latency_ms: started.elapsed().as_millis() as u64,
            latest_version: None,
            error: Some(e.to_string()),
        }),
    }
}

/// Ensure the given directory is writable before starting a portable self-update download.
pub fn ensure_dir_writable(dir: &Path) -> AppResult<()> {
    if !dir.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "程序目录不存在或不可访问: {}",
            dir.display()
        )));
    }
    let probe = dir.join(format!(".craftshelf-update-probe-{}.tmp", Uuid::new_v4()));
    fs::write(&probe, b"ok").map_err(|e| {
        AppError::Other(format!(
            "当前程序目录不可写（{}），无法执行便携版原地更新，请将目录移至有写权限的位置或以管理员身份运行：{e}",
            dir.display()
        ))
    })?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

/// Verify the first two bytes of a Windows executable are the PE `MZ` magic header.
pub fn verify_pe_magic(path: &Path) -> AppResult<()> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 2];
    file.read_exact(&mut header).map_err(|_| {
        AppError::InvalidInput("更新程序文件不完整，无法校验 Windows PE 文件头".into())
    })?;
    if header != [0x4D, 0x5A] {
        return Err(AppError::InvalidInput(
            "更新文件不是有效的 Windows 可执行文件（缺少 MZ 文件头），已中止更新".into(),
        ));
    }
    Ok(())
}

fn validate_zip_entry_path_safe(raw_name: &str) -> AppResult<String> {
    if raw_name.is_empty() || raw_name.chars().any(|c| c.is_control() || c == '\0') {
        return Err(AppError::InvalidInput(format!(
            "更新压缩包包含非法条目名称: {raw_name}"
        )));
    }
    let normalized = raw_name.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(AppError::InvalidInput(format!(
            "更新压缩包包含绝对路径条目，已拒绝解压: {raw_name}"
        )));
    }
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::InvalidInput(format!(
                    "更新压缩包检测到路径穿越条目，已拒绝解压: {raw_name}"
                )));
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    let trimmed = normalized.trim_start_matches("./");
    Ok(trimmed.to_string())
}

/// Whitelist-extract ONLY `CraftShelf-Portable/craftshelf.exe` from a verified portable ZIP archive.
///
/// Security guarantees:
/// - Rejects the entire archive if ANY entry contains path traversal (`..`), absolute paths, or drive prefixes.
/// - Never extracts any file other than the whitelisted executable (preserves `CraftShelfData/` and `craftshelf_data_dir.txt`).
/// - Verifies extracted file has Windows PE `MZ` magic bytes and deletes the temp file on any failure.
pub fn extract_portable_exe_from_zip(zip_path: &Path, dest_exe_tmp: &Path) -> AppResult<u64> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;

    let mut target_index: Option<usize> = None;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let entry_name = entry.name()?;
        let safe_norm = validate_zip_entry_path_safe(entry_name.as_ref())?;
        if !entry.is_dir() && safe_norm.eq_ignore_ascii_case(PORTABLE_ZIP_EXE_ENTRY) {
            if target_index.is_some() {
                return Err(AppError::InvalidInput(
                    "更新压缩包包含重复的可执行文件条目，已拒绝解压".into(),
                ));
            }
            target_index = Some(i);
        }
    }

    let idx = target_index.ok_or_else(|| {
        AppError::InvalidInput(format!(
            "便携版更新包缺少预期的可执行文件条目 ({PORTABLE_ZIP_EXE_ENTRY})"
        ))
    })?;

    if let Some(parent) = dest_exe_tmp.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut entry = archive.by_index(idx)?;
    if entry.size() > MAX_ASSET_BYTES {
        return Err(AppError::InvalidInput(
            "更新压缩包内可执行文件大小超出安全上限".into(),
        ));
    }

    let extract_res: AppResult<u64> = (|| {
        let mut out = File::create(dest_exe_tmp)?;
        let mut buf = [0u8; 65536];
        let mut written: u64 = 0;
        loop {
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            written = written.saturating_add(n as u64);
            if written > MAX_ASSET_BYTES {
                return Err(AppError::InvalidInput(
                    "解压可执行文件体积超出安全上限，已中止".into(),
                ));
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        Ok(written)
    })();

    let written = match extract_res {
        Ok(w) => w,
        Err(e) => {
            let _ = fs::remove_file(dest_exe_tmp);
            return Err(e);
        }
    };

    if let Err(e) = verify_pe_magic(dest_exe_tmp) {
        let _ = fs::remove_file(dest_exe_tmp);
        return Err(e);
    }

    Ok(written)
}

/// Quote a string safely for PowerShell using single-quote literals (`'` escaped as `''`).
pub fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn strip_trailing_dir_sep(path: &Path) -> String {
    let raw = path.to_string_lossy().to_string();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    // Preserve drive root like `C:\`
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        format!("{trimmed}\\")
    } else if trimmed.is_empty() {
        raw
    } else {
        trimmed.to_string()
    }
}

/// Write a UTF-8 file WITH BOM (`0xEF 0xBB 0xBF`) so Windows PowerShell 5.1 reads non-ASCII (e.g. Chinese) paths without mojibake.
pub fn write_utf8_bom_file(path: &Path, content: &str) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = File::create(path)?;
    file.write_all(&[0xEF, 0xBB, 0xBF])?;
    file.write_all(content.as_bytes())?;
    file.flush()?;
    Ok(())
}

/// Generate the PowerShell script that performs atomic portable executable replacement with automatic rollback.
pub fn build_portable_apply_script(
    pid: u32,
    exe_path: &Path,
    new_exe_tmp: &Path,
    old_exe_backup: &Path,
    cleanup_dir: &Path,
    script_path: &Path,
) -> String {
    let q_exe = ps_single_quote(&exe_path.to_string_lossy());
    let q_new = ps_single_quote(&new_exe_tmp.to_string_lossy());
    let q_old = ps_single_quote(&old_exe_backup.to_string_lossy());
    let q_cleanup = ps_single_quote(&cleanup_dir.to_string_lossy());
    let q_self = ps_single_quote(&script_path.to_string_lossy());

    format!(
        r#"$ErrorActionPreference = 'Stop'
$targetPid = {pid}
$exePath = {q_exe}
$newExePath = {q_new}
$oldExePath = {q_old}
$cleanupDir = {q_cleanup}
$selfScript = {q_self}

$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline) {{
    if (-not (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) {{
        break
    }}
    Start-Sleep -Milliseconds 250
}}
Start-Sleep -Milliseconds 300

$backedUp = $false
try {{
    if (Test-Path -LiteralPath $oldExePath) {{
        Remove-Item -LiteralPath $oldExePath -Force -ErrorAction SilentlyContinue
    }}

    $movedOld = $false
    for ($i = 0; $i -lt 40; $i++) {{
        try {{
            if (Test-Path -LiteralPath $exePath) {{
                Move-Item -LiteralPath $exePath -Destination $oldExePath -Force
                $backedUp = $true
            }}
            $movedOld = $true
            break
        }} catch {{
            Start-Sleep -Milliseconds 300
        }}
    }}
    if (-not $movedOld) {{
        throw 'Failed to back up existing executable.'
    }}

    Move-Item -LiteralPath $newExePath -Destination $exePath -Force
}} catch {{
    try {{
        $errLog = Join-Path ([System.IO.Path]::GetTempPath()) 'craftshelf-update-error.log'
        "[$(Get-Date -Format o)] Portable update failed: $($_.Exception.Message)" | Out-File -LiteralPath $errLog -Encoding utf8 -Append
    }} catch {{}}
    if ($backedUp -and (Test-Path -LiteralPath $oldExePath) -and -not (Test-Path -LiteralPath $exePath)) {{
        try {{
            Move-Item -LiteralPath $oldExePath -Destination $exePath -Force
        }} catch {{}}
    }}
    exit 1
}}

if (Test-Path -LiteralPath $exePath) {{
    Start-Process -FilePath $exePath -WorkingDirectory (Split-Path -Parent $exePath)
}}

if (Test-Path -LiteralPath $cleanupDir) {{
    Remove-Item -LiteralPath $cleanupDir -Recurse -Force -ErrorAction SilentlyContinue
}}
Remove-Item -LiteralPath $selfScript -Force -ErrorAction SilentlyContinue
"#
    )
}

/// Generate the PowerShell script that waits for exit, runs NSIS passive installer `/P /D=<exe_dir>`, and relaunches CraftShelf.
pub fn build_nsis_apply_script(
    pid: u32,
    installer_path: &Path,
    exe_dir: &Path,
    exe_path: &Path,
    cleanup_dir: &Path,
    script_path: &Path,
) -> String {
    let q_installer = ps_single_quote(&installer_path.to_string_lossy());
    let q_exe_dir = ps_single_quote(&strip_trailing_dir_sep(exe_dir));
    let q_exe_path = ps_single_quote(&exe_path.to_string_lossy());
    let q_cleanup = ps_single_quote(&cleanup_dir.to_string_lossy());
    let q_self = ps_single_quote(&script_path.to_string_lossy());

    format!(
        r#"$ErrorActionPreference = 'Stop'
$targetPid = {pid}
$installerPath = {q_installer}
$exeDir = {q_exe_dir}
$exePath = {q_exe_path}
$cleanupDir = {q_cleanup}
$selfScript = {q_self}

$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline) {{
    if (-not (Get-Process -Id $targetPid -ErrorAction SilentlyContinue)) {{
        break
    }}
    Start-Sleep -Milliseconds 250
}}
Start-Sleep -Milliseconds 300

$installerArgs = '/P /D=' + $exeDir
$proc = Start-Process -FilePath $installerPath -ArgumentList $installerArgs -Wait -PassThru
if ($proc -and $proc.ExitCode -eq 0 -and (Test-Path -LiteralPath $exePath)) {{
    Start-Process -FilePath $exePath -WorkingDirectory $exeDir
}}

if (Test-Path -LiteralPath $cleanupDir) {{
    Remove-Item -LiteralPath $cleanupDir -Recurse -Force -ErrorAction SilentlyContinue
}}
Remove-Item -LiteralPath $selfScript -Force -ErrorAction SilentlyContinue
"#
    )
}

struct TempDirGuard {
    path: PathBuf,
    disarmed: bool,
}

impl TempDirGuard {
    fn create(prefix: &str) -> AppResult<Self> {
        let path = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&path)?;
        Ok(Self {
            path,
            disarmed: false,
        })
    }

    fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if !self.disarmed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn emit_progress(app: &AppHandle, task: &TaskHandle, event: AppUpdateProgressEvent) {
    task.set_progress(
        event.downloaded_bytes as usize,
        event.total_bytes as usize,
        &event.message,
        Some(event.stage.clone()),
        Some(event.source_label.clone()),
        Some(event.speed_bytes_per_sec),
    );
    let _ = app.emit(EVENT_APP_UPDATE_PROGRESS, event);
}

async fn download_and_verify_asset_from_candidates(
    report: impl Fn(AppUpdateProgressEvent),
    network: &UpdateNetwork<'_>,
    candidates: &[(String, String)],
    dest_file: &Path,
    expected_size: u64,
    expected_sha256: &str,
    task: &TaskHandle,
) -> AppResult<String> {
    if candidates.is_empty() {
        return Err(AppError::InvalidInput("未配置可用的更新下载源".into()));
    }

    let mut errors: Vec<String> = Vec::new();
    for (source_label, url) in candidates {
        if network.cancel.load(Ordering::Relaxed) {
            return Err(AppError::Cancelled("已取消应用更新下载".into()));
        }

        task.try_set_status(TaskStatus::Running, None)?;
        let _permit = network
            .scheduler
            .acquire_permit_cancellable(network.cancel)
            .await?;
        let _ = fs::remove_file(dest_file);
        report(AppUpdateProgressEvent {
            stage: STAGE_DOWNLOADING.to_string(),
            downloaded_bytes: 0,
            total_bytes: expected_size,
            speed_bytes_per_sec: 0,
            source_label: source_label.clone(),
            message: format!("正在从 {source_label} 连接下载更新包..."),
        });

        let resp = match network.client.get(url).send().await {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("{source_label}: 连接失败 ({e})"));
                continue;
            }
        };

        let status = resp.status();
        if !status.is_success() {
            errors.push(format!("{source_label}: HTTP {}", status.as_u16()));
            continue;
        }

        let mut out = match File::create(dest_file) {
            Ok(f) => f,
            Err(e) => return Err(e.into()),
        };
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let started = Instant::now();
        let mut last_emit = Instant::now()
            .checked_sub(Duration::from_millis(PROGRESS_THROTTLE_MS))
            .unwrap_or_else(Instant::now);

        let mut stream = resp.bytes_stream();
        let mut stream_err: Option<String> = None;
        let mut cancelled = false;

        while let Some(chunk_res) = stream.next().await {
            if network.cancel.load(Ordering::Relaxed) {
                cancelled = true;
                break;
            }
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    stream_err = Some(format!("下载中断 ({e})"));
                    break;
                }
            };
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > expected_size {
                stream_err = Some(format!(
                    "下载体积超过签名清单预期大小（期望 {expected_size} 字节）"
                ));
                break;
            }
            network.account_bytes(chunk.len()).await?;
            if let Err(e) = out.write_all(&chunk) {
                stream_err = Some(format!("写入临时文件失败 ({e})"));
                break;
            }
            hasher.update(&chunk);

            if last_emit.elapsed() >= Duration::from_millis(PROGRESS_THROTTLE_MS) {
                let elapsed_secs = started.elapsed().as_secs_f64().max(0.05);
                let speed = (downloaded as f64 / elapsed_secs) as u64;
                report(AppUpdateProgressEvent {
                    stage: STAGE_DOWNLOADING.to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes: expected_size,
                    speed_bytes_per_sec: speed,
                    source_label: source_label.clone(),
                    message: format!("正在从 {source_label} 下载更新包..."),
                });
                last_emit = Instant::now();
            }
        }

        out.flush()?;
        drop(out);

        if cancelled {
            let _ = fs::remove_file(dest_file);
            return Err(AppError::Cancelled("已取消应用更新下载".into()));
        }
        if let Some(err_msg) = stream_err {
            let _ = fs::remove_file(dest_file);
            errors.push(format!("{source_label}: {err_msg}"));
            continue;
        }

        task.try_set_status(TaskStatus::Verifying, None)?;
        report(AppUpdateProgressEvent {
            stage: STAGE_VERIFYING.to_string(),
            downloaded_bytes: downloaded,
            total_bytes: expected_size,
            speed_bytes_per_sec: 0,
            source_label: source_label.clone(),
            message: "正在校验安装包体积与 SHA-256 完整性...".to_string(),
        });

        if downloaded != expected_size {
            let _ = fs::remove_file(dest_file);
            errors.push(format!(
                "{source_label}: 文件大小不匹配（期望 {expected_size} 字节，实际 {downloaded} 字节）"
            ));
            continue;
        }

        let actual_sha256 = hex::encode(hasher.finalize());
        if actual_sha256 != expected_sha256 {
            let _ = fs::remove_file(dest_file);
            errors.push(format!(
                "{source_label}: SHA-256 校验失败（文件可能损坏或被篡改）"
            ));
            continue;
        }

        return Ok(source_label.clone());
    }

    Err(AppError::Other(format!(
        "更新包下载或完整性校验失败：{}",
        errors.join("；")
    )))
}

#[cfg(target_os = "windows")]
fn resolve_windows_powershell_exe() -> PathBuf {
    if let Ok(sys_root) = std::env::var("SystemRoot") {
        let candidate = PathBuf::from(sys_root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

#[cfg(target_os = "windows")]
fn spawn_detached_powershell(script_path: &Path) -> AppResult<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    // IMPORTANT: Do NOT combine CREATE_NO_WINDOW with DETACHED_PROCESS on Windows —
    // combining both causes powershell.exe to exit immediately with code 0 without running the script.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

    let ps_exe = resolve_windows_powershell_exe();
    std::process::Command::new(ps_exe)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .map_err(|e| AppError::Other(format!("启动外部更新脚本失败: {e}")))?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn spawn_detached_powershell(_script_path: &Path) -> AppResult<()> {
    Err(AppError::Other(
        "当前自动更新应用流程仅支持 Windows 平台".into(),
    ))
}

/// Full end-to-end backend update pipeline:
/// 1. Re-fetch & strictly verify signed manifest (never trusts frontend-supplied URLs/hashes).
/// 2. Check portable writability before downloading.
/// 3. Stream download with cancellation + SHA-256 + exact size check across mirror fallbacks.
/// 4. Extract & verify PE header (Portable) or verify setup PE header (NSIS).
/// 5. Spawn detached UTF-8 BOM PowerShell helper & cleanly exit (skipped safely in debug builds).
pub async fn download_and_apply_update(
    app: &AppHandle,
    db: &Database,
    scheduler: &DownloadScheduler,
    task: &TaskHandle,
) -> AppResult<ApplyAppUpdateResult> {
    let prefs = load_mirror_prefs(db)?;
    let repo = updater_repo();
    let cancel = task.cancel_flag();
    let network = UpdateNetwork::new(scheduler, &cancel)?;
    let (manifest, _manifest_source) = fetch_effective_manifest(
        &network,
        repo,
        &prefs.channel,
        &prefs.mode,
        prefs.custom_url.as_deref(),
        prefs.custom_fallback,
    )
    .await?;

    let running_ver = current_app_version();
    let running_commit = current_build_commit();
    if !is_remote_build_newer(
        running_ver,
        running_commit,
        &manifest.version,
        manifest.commit.as_deref(),
    )? {
        return Err(AppError::InvalidInput(format!(
            "当前已是最新版本 v{running_ver}，无需更新"
        )));
    }

    let exe_path = std::env::current_exe()
        .map_err(|e| AppError::Other(format!("无法定位当前程序路径: {e}")))?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| AppError::Other("无法获取当前程序所在目录".into()))?
        .to_path_buf();
    let install_kind = detect_install_kind_in_dir(&exe_dir);

    if install_kind == InstallKind::Portable {
        ensure_dir_writable(&exe_dir)?;
    }

    let asset = match install_kind {
        InstallKind::Nsis => &manifest.assets.nsis,
        InstallKind::Portable => &manifest.assets.portable,
    };

    let asset_candidates = build_candidate_urls(
        &prefs.mode,
        prefs.custom_url.as_deref(),
        prefs.custom_fallback,
        &canonical_asset_url(repo, &manifest.tag, &asset.filename),
        &asset_rel_path(&manifest.tag, &asset.filename),
    );

    let mut temp_guard = TempDirGuard::create("craftshelf-update")?;
    let downloaded_path = temp_guard.path.join(&asset.filename);

    let used_source = download_and_verify_asset_from_candidates(
        |event| emit_progress(app, task, event),
        &network,
        &asset_candidates,
        &downloaded_path,
        asset.size,
        &asset.sha256,
        task,
    )
    .await?;

    if network.cancel.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled("已取消应用更新".into()));
    }

    let clean_ver = manifest
        .version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();

    match install_kind {
        InstallKind::Portable => {
            emit_progress(
                app,
                task,
                AppUpdateProgressEvent {
                    stage: STAGE_EXTRACTING.to_string(),
                    downloaded_bytes: asset.size,
                    total_bytes: asset.size,
                    speed_bytes_per_sec: 0,
                    source_label: used_source.clone(),
                    message: "正在安全提取新版便携执行文件（保留全部本地数据）...".to_string(),
                },
            );

            let staged_new_exe = exe_dir.join(PORTABLE_NEW_EXE_TMP_NAME);
            let _ = fs::remove_file(&staged_new_exe);
            let zip_clone = downloaded_path.clone();
            let staged_clone = staged_new_exe.clone();
            tauri::async_runtime::spawn_blocking(move || {
                extract_portable_exe_from_zip(&zip_clone, &staged_clone)
            })
            .await
            .map_err(|e| AppError::Other(format!("解压便携版更新包任务异常: {e}")))??;

            if let Err(err) = task.try_set_status(TaskStatus::Committing, None) {
                let _ = fs::remove_file(&staged_new_exe);
                return Err(err);
            }
            if cfg!(debug_assertions) {
                let _ = fs::remove_file(&staged_new_exe);
                return Ok(ApplyAppUpdateResult {
                    started_external_updater: false,
                    install_kind: install_kind.as_str().to_string(),
                    message: format!(
                        "开发构建模式已完成 v{clean_ver} 的 Ed25519 验签、SHA-256 校验与便携版白名单解压验证（来源：{used_source}），已跳过覆写本地调试程序。"
                    ),
                });
            }

            emit_progress(
                app,
                task,
                AppUpdateProgressEvent {
                    stage: STAGE_APPLYING.to_string(),
                    downloaded_bytes: asset.size,
                    total_bytes: asset.size,
                    speed_bytes_per_sec: 0,
                    source_label: used_source,
                    message: "正在启动替换程序并退出 CraftShelf，请稍候...".to_string(),
                },
            );

            let script_path = std::env::temp_dir()
                .join(format!("craftshelf-apply-portable-{}.ps1", Uuid::new_v4()));
            let old_exe_backup = exe_dir.join(PORTABLE_OLD_EXE_NAME);
            let script = build_portable_apply_script(
                std::process::id(),
                &exe_path,
                &staged_new_exe,
                &old_exe_backup,
                &temp_guard.path,
                &script_path,
            );
            write_utf8_bom_file(&script_path, &script)?;

            if let Err(e) = spawn_detached_powershell(&script_path) {
                let _ = fs::remove_file(&script_path);
                let _ = fs::remove_file(&staged_new_exe);
                return Err(e);
            }

            temp_guard.disarm();
            schedule_clean_exit(app.clone());

            Ok(ApplyAppUpdateResult {
                started_external_updater: true,
                install_kind: install_kind.as_str().to_string(),
                message: format!(
                    "已准备就绪，CraftShelf 即将退出并原地替换至 v{clean_ver}（数据目录完整保留）..."
                ),
            })
        }
        InstallKind::Nsis => {
            verify_pe_magic(&downloaded_path)?;
            task.try_set_status(TaskStatus::Committing, None)?;

            if cfg!(debug_assertions) {
                return Ok(ApplyAppUpdateResult {
                    started_external_updater: false,
                    install_kind: install_kind.as_str().to_string(),
                    message: format!(
                        "开发构建模式已完成 v{clean_ver} 安装包的 Ed25519 验签与 SHA-256 校验（来源：{used_source}），已跳过拉起覆盖安装程序。"
                    ),
                });
            }

            emit_progress(
                app,
                task,
                AppUpdateProgressEvent {
                    stage: STAGE_APPLYING.to_string(),
                    downloaded_bytes: asset.size,
                    total_bytes: asset.size,
                    speed_bytes_per_sec: 0,
                    source_label: used_source,
                    message: "正在拉起新版安装程序并退出 CraftShelf...".to_string(),
                },
            );

            let script_path =
                std::env::temp_dir().join(format!("craftshelf-apply-nsis-{}.ps1", Uuid::new_v4()));
            let script = build_nsis_apply_script(
                std::process::id(),
                &downloaded_path,
                &exe_dir,
                &exe_path,
                &temp_guard.path,
                &script_path,
            );
            write_utf8_bom_file(&script_path, &script)?;

            if let Err(e) = spawn_detached_powershell(&script_path) {
                let _ = fs::remove_file(&script_path);
                return Err(e);
            }

            temp_guard.disarm();
            schedule_clean_exit(app.clone());

            Ok(ApplyAppUpdateResult {
                started_external_updater: true,
                install_kind: install_kind.as_str().to_string(),
                message: format!(
                    "已启动 v{clean_ver} 安装程序，CraftShelf 即将自动退出并完成覆盖升级..."
                ),
            })
        }
    }
}

fn schedule_clean_exit(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(180));
        app.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn sample_payload_json() -> String {
        serde_json::json!({
            "version": "0.2.0",
            "tag": "v0.2.0",
            "pubDate": "2026-12-19T12:00:00Z",
            "releaseUrl": "https://github.com/demogest/CraftShelf/releases/tag/v0.2.0",
            "notes": "## 更新日志\n- 新增应用内自动更新",
            "changelogSections": [
                {
                    "kind": "feat",
                    "title": "新功能",
                    "items": [
                        { "scope": "updater", "summary": "新增应用内自动更新", "hash": "abc1234" }
                    ]
                }
            ],
            "assets": {
                "nsis": {
                    "filename": "CraftShelf_0.2.0_x64-setup.exe",
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "size": 12345678
                },
                "portable": {
                    "filename": "CraftShelf-Portable-v0.2.0-win-x64.zip",
                    "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "size": 9876543
                }
            }
        })
        .to_string()
    }

    fn sign_envelope(signing_key: &SigningKey, payload: &str) -> String {
        let sig = signing_key.sign(payload.as_bytes());
        serde_json::json!({
            "schemaVersion": 1,
            "payload": payload,
            "signature": BASE64_STANDARD.encode(sig.to_bytes())
        })
        .to_string()
    }

    #[test]
    fn test_default_builtin_public_key_is_valid_ed25519() {
        let raw = BASE64_STANDARD.decode(updater_public_key()).unwrap();
        assert_eq!(raw.len(), 32);
        let arr: [u8; 32] = raw.try_into().unwrap();
        assert!(VerifyingKey::from_bytes(&arr).is_ok());
    }

    #[test]
    fn test_ed25519_manifest_verification_valid_tampered_wrong_key_missing_sig() {
        let key1 = SigningKey::from_bytes(&[7u8; 32]);
        let key2 = SigningKey::from_bytes(&[9u8; 32]);
        let pub1_b64 = BASE64_STANDARD.encode(key1.verifying_key().to_bytes());
        let pub2_b64 = BASE64_STANDARD.encode(key2.verifying_key().to_bytes());

        let payload = sample_payload_json();
        let envelope = sign_envelope(&key1, &payload);

        // 1. Valid signature passes
        let verified = verify_manifest_envelope(&envelope, &pub1_b64).unwrap();
        assert_eq!(verified.version, "0.2.0");
        assert_eq!(verified.tag, "v0.2.0");
        assert_eq!(verified.changelog_sections.len(), 1);
        assert_eq!(
            verified.assets.portable.filename,
            "CraftShelf-Portable-v0.2.0-win-x64.zip"
        );

        // 2. Tampering 1 byte in payload fails
        let tampered_payload = payload.replacen("0.2.0", "0.2.1", 1);
        let sig = key1.sign(payload.as_bytes());
        let tampered_envelope = serde_json::json!({
            "schemaVersion": 1,
            "payload": tampered_payload,
            "signature": BASE64_STANDARD.encode(sig.to_bytes())
        })
        .to_string();
        assert!(verify_manifest_envelope(&tampered_envelope, &pub1_b64).is_err());

        // 3. Wrong public key fails
        assert!(verify_manifest_envelope(&envelope, &pub2_b64).is_err());

        // 4. Empty / missing signature fails
        let missing_sig = serde_json::json!({
            "schemaVersion": 1,
            "payload": payload,
            "signature": ""
        })
        .to_string();
        assert!(verify_manifest_envelope(&missing_sig, &pub1_b64).is_err());
    }

    fn sample_payload_with_channel(channel: Option<&str>, tag: &str) -> String {
        let mut doc = serde_json::json!({
            "version": "0.5.1",
            "tag": tag,
            "pubDate": "2026-12-20T12:00:00Z",
            "releaseUrl": format!("https://github.com/demogest/CraftShelf/releases/tag/{tag}"),
            "notes": "channel check",
            "changelogSections": [],
            "assets": {
                "nsis": {
                    "filename": "CraftShelf_0.5.1_x64-setup.exe",
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "size": 12345
                },
                "portable": {
                    "filename": "CraftShelf-Portable-v0.5.1-win-x64.zip",
                    "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "size": 12345
                }
            }
        });
        if let Some(ch) = channel {
            doc.as_object_mut().unwrap().insert(
                "channel".to_string(),
                serde_json::Value::String(ch.to_string()),
            );
        }
        doc.to_string()
    }

    #[test]
    fn test_manifest_channel_strict_enforcement() {
        let key = SigningKey::from_bytes(&[11u8; 32]);
        let pub_b64 = BASE64_STANDARD.encode(key.verifying_key().to_bytes());

        // Same-channel stable passes; cross-channel request for ci rejects
        let stable_env =
            sign_envelope(&key, &sample_payload_with_channel(Some("stable"), "v0.5.1"));
        assert!(verify_manifest_envelope_for_channel(&stable_env, &pub_b64, "stable").is_ok());
        assert!(verify_manifest_envelope_for_channel(&stable_env, &pub_b64, "STABLE").is_ok());
        assert!(verify_manifest_envelope_for_channel(&stable_env, &pub_b64, "ci").is_err());

        // Same-channel ci passes (both rolling pointer and versioned ci-v* tags); cross-channel request for stable rejects
        let ci_env = sign_envelope(&key, &sample_payload_with_channel(Some("ci"), "ci-latest"));
        assert!(verify_manifest_envelope_for_channel(&ci_env, &pub_b64, "ci").is_ok());
        assert!(verify_manifest_envelope_for_channel(&ci_env, &pub_b64, "CI").is_ok());
        assert!(verify_manifest_envelope_for_channel(&ci_env, &pub_b64, "stable").is_err());

        let ci_versioned_env = sign_envelope(
            &key,
            &sample_payload_with_channel(Some("ci"), "ci-v1.2.3-ci.3.ga8fc4b1"),
        );
        assert!(verify_manifest_envelope_for_channel(&ci_versioned_env, &pub_b64, "ci").is_ok());
        assert!(verify_manifest_envelope_for_channel(&ci_versioned_env, &pub_b64, "CI").is_ok());
        assert!(
            verify_manifest_envelope_for_channel(&ci_versioned_env, &pub_b64, "stable").is_err()
        );

        // Omitted channel defaults to stable -> passes stable, rejects ci
        let default_env = sign_envelope(&key, &sample_payload_with_channel(None, "v0.5.1"));
        assert!(verify_manifest_envelope_for_channel(&default_env, &pub_b64, "stable").is_ok());
        assert!(verify_manifest_envelope_for_channel(&default_env, &pub_b64, "ci").is_err());

        // Spoofed stable channel with ci-latest or ci-v* tag is rejected on both channels
        let spoofed_env = sign_envelope(
            &key,
            &sample_payload_with_channel(Some("stable"), "ci-latest"),
        );
        assert!(verify_manifest_envelope_for_channel(&spoofed_env, &pub_b64, "stable").is_err());
        assert!(verify_manifest_envelope_for_channel(&spoofed_env, &pub_b64, "ci").is_err());

        let spoofed_versioned_env = sign_envelope(
            &key,
            &sample_payload_with_channel(Some("stable"), "ci-v1.2.3-ci.3.ga8fc4b1"),
        );
        assert!(
            verify_manifest_envelope_for_channel(&spoofed_versioned_env, &pub_b64, "stable")
                .is_err()
        );
        assert!(
            verify_manifest_envelope_for_channel(&spoofed_versioned_env, &pub_b64, "ci").is_err()
        );

        // Unknown channel in manifest or expected channel is rejected
        let unknown_env = sign_envelope(
            &key,
            &sample_payload_with_channel(Some("nightly"), "v0.5.1"),
        );
        assert!(verify_manifest_envelope_for_channel(&unknown_env, &pub_b64, "stable").is_err());
        assert!(verify_manifest_envelope_for_channel(&unknown_env, &pub_b64, "ci").is_err());
        assert!(verify_manifest_envelope_for_channel(&stable_env, &pub_b64, "nightly").is_err());
    }

    fn serve_once(body: String) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/update-manifest.json"), handle)
    }

    #[test]
    fn asset_download_rejects_wrong_size_and_hash_without_enqueuing_generic_retries() {
        use crate::core::download_scheduler::{DownloadPolicy, ProxyMode};
        use crate::core::task_manager::{TaskManager, TaskSpec};
        let scheduler = DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 1,
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        })
        .with_allow_http_loopback(true);
        let manager = TaskManager::new();
        let task = manager
            .start_task(
                None,
                TaskSpec {
                    kind: "app-update".into(),
                    title: "update".into(),
                    label: String::new(),
                    total: 0,
                    exclusive_key: None,
                    cancellable: true,
                    pausable: false,
                    initial_status: TaskStatus::Running,
                },
            )
            .unwrap();
        let cancel = task.cancel_flag();
        let network = UpdateNetwork::new(&scheduler, &cancel).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("package");
        let sha = hex::encode(Sha256::digest(b"MZok"));
        for (body, expected) in [
            ("MZ", "大小"),
            ("MZbad", "超过"),
            ("MZno", "SHA-256"),
            ("MZok", ""),
        ] {
            let (url, server) = serve_once(body.into());
            let result = tauri::async_runtime::block_on(download_and_verify_asset_from_candidates(
                |_| assert_eq!(scheduler.active_count(), 1),
                &network,
                &[("local".into(), url)],
                &dest,
                4,
                &sha,
                &task,
            ));
            server.join().unwrap();
            assert_eq!(scheduler.active_count(), 0);
            assert!(scheduler.failed_queue().lock().unwrap().is_empty());
            if expected.is_empty() {
                assert_eq!(result.unwrap(), "local");
                assert_eq!(fs::read(&dest).unwrap(), b"MZok");
            } else {
                assert!(result.unwrap_err().to_string().contains(expected));
                assert!(!dest.exists());
            }
        }
    }

    #[test]
    fn test_fetch_manifest_rejects_mismatched_channel_and_falls_back() {
        let key = SigningKey::from_bytes(&[19u8; 32]);
        let pub_b64 = BASE64_STANDARD.encode(key.verifying_key().to_bytes());
        let ci_env = sign_envelope(&key, &sample_payload_with_channel(Some("ci"), "ci-latest"));
        let stable_env =
            sign_envelope(&key, &sample_payload_with_channel(Some("stable"), "v0.5.1"));

        let (bad_url, h1) = serve_once(ci_env);
        let (good_url, h2) = serve_once(stable_env);
        let candidates = vec![
            ("bad-mirror".to_string(), bad_url),
            ("good-mirror".to_string(), good_url),
        ];

        let client = Client::builder().no_proxy().build().unwrap();
        let scheduler = DownloadScheduler::new(Default::default());
        let cancel = AtomicBool::new(false);
        let network = UpdateNetwork {
            scheduler: &scheduler,
            client,
            cancel: &cancel,
        };
        let (manifest, source) =
            tauri::async_runtime::block_on(fetch_verified_manifest_from_candidates(
                &network,
                &candidates,
                &pub_b64,
                UPDATE_CHANNEL_STABLE,
            ))
            .expect("should reject mismatched ci source and fall back to valid stable source");
        let _ = h1.join();
        let _ = h2.join();
        assert_eq!(source, "good-mirror");
        assert_eq!(manifest.channel, UPDATE_CHANNEL_STABLE);
        assert_eq!(manifest.tag, "v0.5.1");
    }

    #[test]
    fn test_ci_channel_pick_newer_manifest_and_fallback() {
        let make_m = |ver: &str, tag: &str, ch: &str| SignedUpdateManifest {
            version: ver.to_string(),
            tag: tag.to_string(),
            channel: ch.to_string(),
            commit: if ch == "ci" {
                Some("8c15813".to_string())
            } else {
                None
            },
            pub_date: "2026-12-20T00:00:00Z".to_string(),
            release_url: format!("https://github.com/demogest/CraftShelf/releases/tag/{tag}"),
            notes: String::new(),
            changelog_sections: vec![],
            assets: ManifestAssets {
                nsis: ManifestAsset {
                    filename: "setup.exe".to_string(),
                    sha256: "a".repeat(64),
                    size: 100,
                },
                portable: ManifestAsset {
                    filename: "portable.zip".to_string(),
                    sha256: "b".repeat(64),
                    size: 100,
                },
            },
        };

        // CI ahead of stable -> picks CI
        let chosen = pick_newer_manifest(
            Ok((
                make_m("0.3.2-ci.3.g8c15813", "ci-latest", "ci"),
                "ci-src".into(),
            )),
            Ok((make_m("0.3.1", "v0.3.1", "stable"), "st-src".into())),
        )
        .unwrap();
        assert_eq!(chosen.0.version, "0.3.2-ci.3.g8c15813");
        assert_eq!(chosen.0.channel, "ci");

        // Stable release 0.3.2 surpasses 0.3.2-ci.3 -> picks stable
        let chosen2 = pick_newer_manifest(
            Ok((
                make_m("0.3.2-ci.3.g8c15813", "ci-latest", "ci"),
                "ci-src".into(),
            )),
            Ok((make_m("0.3.2", "v0.3.2", "stable"), "st-src".into())),
        )
        .unwrap();
        assert_eq!(chosen2.0.version, "0.3.2");
        assert_eq!(chosen2.0.channel, "stable");

        // CI 404 before first CI build -> falls back gracefully to stable
        let chosen3 = pick_newer_manifest(
            Err(AppError::Other("HTTP 404".into())),
            Ok((make_m("0.3.1", "v0.3.1", "stable"), "st-src".into())),
        )
        .unwrap();
        assert_eq!(chosen3.0.version, "0.3.1");

        // CI built from the EXACT same commit as stable (even with bumped patch prerelease) -> picks stable
        let mut stable_same_commit = make_m("0.5.0", "v0.5.0", "stable");
        stable_same_commit.commit = Some("7818988".to_string());
        let mut ci_same_commit = make_m("0.5.1-ci.38.g7818988", "ci-latest", "ci");
        ci_same_commit.commit = Some("7818988".to_string());
        let chosen4 = pick_newer_manifest(
            Ok((ci_same_commit.clone(), "ci-src".into())),
            Ok((stable_same_commit, "st-src".into())),
        )
        .unwrap();
        assert_eq!(chosen4.0.version, "0.5.0");
        assert_eq!(chosen4.0.channel, "stable");

        // Legacy stable manifest without `commit`, whose changelog already includes CI's commit -> picks stable
        let mut legacy_stable = make_m("0.5.0", "v0.5.0", "stable");
        legacy_stable.commit = None;
        legacy_stable.changelog_sections = vec![ChangelogSection {
            kind: "chore".to_string(),
            title: "维护与构建".to_string(),
            items: vec![crate::models::ChangelogItem {
                scope: Some("release".to_string()),
                summary: "bump version to v0.5.0".to_string(),
                hash: "7818988".to_string(),
            }],
        }];
        let chosen5 = pick_newer_manifest(
            Ok((ci_same_commit.clone(), "ci-src".into())),
            Ok((legacy_stable, "st-src".into())),
        )
        .unwrap();
        assert_eq!(chosen5.0.version, "0.5.0");
        assert_eq!(chosen5.0.channel, "stable");

        // Running stable v0.5.0 at commit 7818988 against CI v0.5.1-ci.38.g7818988 -> has_update is false
        let update_same_commit = manifest_to_update_info_with_running(
            &ci_same_commit,
            "ci-src".into(),
            InstallKind::Portable,
            None,
            "0.5.0",
            Some("7818988"),
        )
        .unwrap();
        assert!(!update_same_commit.has_update);

        // Running stable v0.5.0 at commit 7818988 against CI at a NEW commit da550b2 -> has_update is true
        let mut ci_new_commit = make_m("0.5.1-ci.1.gda550b2", "ci-latest", "ci");
        ci_new_commit.commit = Some("da550b2".to_string());
        let update_new_commit = manifest_to_update_info_with_running(
            &ci_new_commit,
            "ci-src".into(),
            InstallKind::Portable,
            None,
            "0.5.0",
            Some("7818988"),
        )
        .unwrap();
        assert!(update_new_commit.has_update);
    }

    #[test]
    fn test_install_kind_detection_priority() {
        let tmp = TempDir::new().unwrap();

        // Empty dir -> Portable default
        let d_empty = tmp.path().join("empty");
        fs::create_dir_all(&d_empty).unwrap();
        assert_eq!(detect_install_kind_in_dir(&d_empty), InstallKind::Portable);

        // Only uninstall.exe -> Nsis
        let d_nsis = tmp.path().join("nsis");
        fs::create_dir_all(&d_nsis).unwrap();
        fs::write(d_nsis.join("uninstall.exe"), b"MZ").unwrap();
        assert_eq!(detect_install_kind_in_dir(&d_nsis), InstallKind::Nsis);

        // Both craftshelf_data_dir.txt and uninstall.exe -> Portable wins
        let d_both = tmp.path().join("both");
        fs::create_dir_all(&d_both).unwrap();
        fs::write(d_both.join("uninstall.exe"), b"MZ").unwrap();
        fs::write(d_both.join("craftshelf_data_dir.txt"), b"PORTABLE").unwrap();
        assert_eq!(detect_install_kind_in_dir(&d_both), InstallKind::Portable);

        // Implicit CraftShelfData/craftshelf.db -> Portable
        let d_implicit = tmp.path().join("implicit");
        fs::create_dir_all(d_implicit.join("CraftShelfData")).unwrap();
        fs::write(
            d_implicit.join("CraftShelfData").join("craftshelf.db"),
            b"db",
        )
        .unwrap();
        assert_eq!(
            detect_install_kind_in_dir(&d_implicit),
            InstallKind::Portable
        );
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let f = File::create(path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn test_portable_zip_whitelist_extraction_pe_check_and_zip_slip_rejection() {
        let tmp = TempDir::new().unwrap();
        let exe_dir = tmp.path().join("便携版目录");
        fs::create_dir_all(exe_dir.join("CraftShelfData")).unwrap();
        let data_ptr = exe_dir.join("craftshelf_data_dir.txt");
        let db_file = exe_dir.join("CraftShelfData").join("craftshelf.db");
        fs::write(&data_ptr, "PORTABLE").unwrap();
        fs::write(&db_file, b"original-user-db").unwrap();

        // 1. Valid portable ZIP with extra files -> extracts ONLY craftshelf.exe, never touches user data
        let valid_zip = tmp.path().join("portable-valid.zip");
        let fake_pe = b"MZ\x90\x00\x03\x00\x00\x00CraftShelfNewBinary";
        make_zip(
            &valid_zip,
            &[
                ("CraftShelf-Portable/craftshelf.exe", fake_pe),
                (
                    "CraftShelf-Portable/craftshelf_data_dir.txt",
                    b"OVERWRITTEN",
                ),
                ("CraftShelf-Portable/CraftShelfData/craftshelf.db", b"WIPED"),
                ("CraftShelf-Portable/README.txt", b"readme"),
            ],
        );
        let staged = exe_dir.join(PORTABLE_NEW_EXE_TMP_NAME);
        let written = extract_portable_exe_from_zip(&valid_zip, &staged).unwrap();
        assert_eq!(written, fake_pe.len() as u64);
        assert_eq!(fs::read(&staged).unwrap(), fake_pe);
        assert_eq!(fs::read_to_string(&data_ptr).unwrap(), "PORTABLE");
        assert_eq!(fs::read(&db_file).unwrap(), b"original-user-db");
        assert!(!exe_dir.join("README.txt").exists());

        // 2. Non-PE executable rejected & temp file cleaned up
        let bad_pe_zip = tmp.path().join("portable-bad-pe.zip");
        make_zip(
            &bad_pe_zip,
            &[("CraftShelf-Portable/craftshelf.exe", b"NOT_A_PE_BINARY")],
        );
        let staged_bad = exe_dir.join(".bad-pe.tmp");
        assert!(extract_portable_exe_from_zip(&bad_pe_zip, &staged_bad).is_err());
        assert!(!staged_bad.exists());

        // 3. Zip-slip archive rejected immediately
        let slip_zip = tmp.path().join("portable-slip.zip");
        make_zip(
            &slip_zip,
            &[
                ("CraftShelf-Portable/craftshelf.exe", fake_pe),
                ("../evil.exe", fake_pe),
            ],
        );
        let staged_slip = exe_dir.join(".slip.tmp");
        assert!(extract_portable_exe_from_zip(&slip_zip, &staged_slip).is_err());
        assert!(!staged_slip.exists());

        // 4. Stale artifact cleanup removes .old and .tmp without touching user data
        let old_exe = exe_dir.join(PORTABLE_OLD_EXE_NAME);
        fs::write(&old_exe, b"MZold").unwrap();
        cleanup_stale_update_artifacts_in_dir(&exe_dir);
        assert!(!old_exe.exists());
        assert!(!staged.exists());
        assert!(data_ptr.is_file());
        assert!(db_file.is_file());
    }

    #[test]
    fn test_utf8_bom_powershell_scripts_with_chinese_and_apostrophe_paths() {
        let tmp = TempDir::new().unwrap();
        let parent = PathBuf::from(r"E:\我的世界");
        let cn_dir = parent.join("Player's CraftShelf (便携版)");
        let exe = cn_dir.join("craftshelf.exe");
        let new_tmp = cn_dir.join(PORTABLE_NEW_EXE_TMP_NAME);
        let old_bak = cn_dir.join(PORTABLE_OLD_EXE_NAME);
        let cleanup = tmp.path().join("cleanup dir");
        let script_file = tmp.path().join("apply-portable.ps1");

        let ps_portable =
            build_portable_apply_script(4242, &exe, &new_tmp, &old_bak, &cleanup, &script_file);
        write_utf8_bom_file(&script_file, &ps_portable).unwrap();

        let bytes = fs::read(&script_file).unwrap();
        assert_eq!(
            &bytes[..3],
            &[0xEF, 0xBB, 0xBF],
            "script must start with UTF-8 BOM"
        );
        let text = std::str::from_utf8(&bytes[3..]).unwrap();
        // Single quote inside path must be doubled for PowerShell single-quoted string safety
        let escaped_dir = parent.join("Player''s CraftShelf (便携版)");
        assert!(text.contains(&format!(
            "'{}'",
            escaped_dir.join("craftshelf.exe").display()
        )));
        assert!(text.contains("$targetPid = 4242"));
        assert!(text.contains("Move-Item -LiteralPath $oldExePath -Destination $exePath -Force"));

        let nsis_script_file = tmp.path().join("apply-nsis.ps1");
        let installer = tmp.path().join("CraftShelf_0.2.0_x64-setup.exe");
        let ps_nsis =
            build_nsis_apply_script(4242, &installer, &cn_dir, &exe, &cleanup, &nsis_script_file);
        write_utf8_bom_file(&nsis_script_file, &ps_nsis).unwrap();
        let nsis_bytes = fs::read(&nsis_script_file).unwrap();
        assert_eq!(&nsis_bytes[..3], &[0xEF, 0xBB, 0xBF]);
        let nsis_text = std::str::from_utf8(&nsis_bytes[3..]).unwrap();
        assert!(nsis_text.contains("$installerArgs = '/P /D=' + $exeDir"));
        assert!(nsis_text.contains(&format!("'{}'", escaped_dir.display())));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_spawn_detached_powershell_actually_executes_script() {
        let tmp = TempDir::new().unwrap();
        let cn_dir = tmp.path().join("中文路径 测试");
        fs::create_dir_all(&cn_dir).unwrap();
        let old_exe = cn_dir.join("dummy.exe");
        let new_exe = cn_dir.join(".dummy-new.exe.tmp");
        let bak_exe = cn_dir.join("dummy.exe.old");
        fs::write(&old_exe, b"OLD_V1").unwrap();
        fs::write(&new_exe, b"NEW_V2").unwrap();

        let script_file = tmp.path().join("test-swap.ps1");
        let script = format!(
            "$ErrorActionPreference = 'Stop'\r\n\
             Move-Item -LiteralPath {} -Destination {} -Force\r\n\
             Move-Item -LiteralPath {} -Destination {} -Force\r\n",
            ps_single_quote(&old_exe.to_string_lossy()),
            ps_single_quote(&bak_exe.to_string_lossy()),
            ps_single_quote(&new_exe.to_string_lossy()),
            ps_single_quote(&old_exe.to_string_lossy()),
        );
        write_utf8_bom_file(&script_file, &script).unwrap();

        spawn_detached_powershell(&script_file).unwrap();

        // Allow extra headroom for cold-starting Windows PowerShell under parallel CI load
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if fs::read(&old_exe).ok().as_deref() == Some(b"NEW_V2") {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        assert_eq!(
            fs::read(&old_exe).unwrap(),
            b"NEW_V2",
            "spawn_detached_powershell must actually execute the PowerShell swap script"
        );
        assert_eq!(fs::read(&bak_exe).unwrap(), b"OLD_V1");
        assert!(!new_exe.exists());
    }

    #[test]
    fn test_mirror_connection_rejects_invalid_channel() {
        let res = tauri::async_runtime::block_on(test_mirror_connection(
            &DownloadScheduler::new(Default::default()),
            "official",
            None,
            Some("nightly"),
        ));
        assert!(matches!(res, Err(AppError::InvalidInput(_))));
    }
}
