use crate::core::app_config;
use crate::core::download_scheduler::{DownloadPolicy, DownloadRequest, ExpectedHash};
use crate::core::version_installer::{with_download_proxy, DownloadContext};
use crate::core::yggdrasil_auth::{
    is_any_loopback_host, normalize_api_url, read_response_bytes_limited,
};
use crate::error::{AppError, AppResult};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use chrono::Utc;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

/// Official Authlib-Injector latest stable artifact metadata endpoint.
pub const AUTHLIB_OFFICIAL_LATEST_URL: &str =
    "https://authlib-injector.yushi.moe/artifact/latest.json";

/// BMCLAPI mirror endpoint for Authlib-Injector latest stable artifact metadata.
pub const AUTHLIB_BMCLAPI_LATEST_URL: &str =
    "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/latest.json";

/// Managed runtime subdirectory name relative to `<data_dir>`.
pub const RUNTIME_DIR_NAME: &str = "runtime";

/// Managed Authlib-Injector JAR filename inside `<data_dir>/runtime/`.
pub const AUTHLIB_INJECTOR_JAR_NAME: &str = "authlib-injector.jar";

/// Companion version/checksum metadata filename inside `<data_dir>/runtime/`.
pub const AUTHLIB_INJECTOR_META_NAME: &str = "authlib-injector.meta.json";

/// Upper size limit for `authlib-injector.jar` downloads (20 MiB; real artifact is ~300 KiB).
const MAX_AUTHLIB_JAR_BYTES: usize = 20 * 1024 * 1024;

/// Upper size limit for `latest.json` artifact metadata (256 KiB).
const MAX_METADATA_JSON_BYTES: usize = 256 * 1024;

/// Upper length limit for `-Dauthlibinjector.yggdrasil.prefetched=<b64>` (1 MiB).
const MAX_PREFETCHED_B64_LEN: usize = 1024 * 1024;

/// ZIP/JAR local file header magic bytes (`PK\x03\x04`).
const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";

/// Checksum block in upstream `artifact/latest.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthlibChecksums {
    pub sha256: String,
}

/// Artifact metadata parsed from `authlib-injector`'s `artifact/latest.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthlibArtifactMetadata {
    pub build_number: u64,
    pub version: String,
    #[serde(default)]
    pub release_time: Option<String>,
    pub download_url: String,
    pub checksums: AuthlibChecksums,
    #[serde(default)]
    pub source: String,
}

/// Persisted metadata for the locally installed `<data_dir>/runtime/authlib-injector.jar`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAuthlibMeta {
    pub version: String,
    pub build_number: u64,
    pub sha256: String,
    pub jar_path: String,
    pub source: String,
    #[serde(default)]
    pub release_time: Option<String>,
    pub installed_at: String,
}

/// Return `<data_dir>/runtime`.
pub fn authlib_runtime_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(RUNTIME_DIR_NAME)
}

/// Return `<data_dir>/runtime/authlib-injector.jar`.
pub fn authlib_jar_path(data_dir: &Path) -> PathBuf {
    authlib_runtime_dir(data_dir).join(AUTHLIB_INJECTOR_JAR_NAME)
}

/// Return `<data_dir>/runtime/authlib-injector.meta.json`.
pub fn authlib_meta_path(data_dir: &Path) -> PathBuf {
    authlib_runtime_dir(data_dir).join(AUTHLIB_INJECTOR_META_NAME)
}

/// Official Authlib-Injector origin prefix (used when rewriting download URLs for BMCLAPI).
const AUTHLIB_OFFICIAL_BASE_PREFIX: &str = "https://authlib-injector.yushi.moe/";

/// BMCLAPI mirror base prefix corresponding to [`AUTHLIB_OFFICIAL_BASE_PREFIX`].
const AUTHLIB_BMCLAPI_MIRROR_PREFIX: &str =
    "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/";

/// Return ordered `(source_id, latest_json_url)` candidates according to mirror preference.
pub fn select_metadata_sources(prefer_mirror: bool) -> [(&'static str, &'static str); 2] {
    if prefer_mirror {
        [
            ("bmclapi", AUTHLIB_BMCLAPI_LATEST_URL),
            ("official", AUTHLIB_OFFICIAL_LATEST_URL),
        ]
    } else {
        [
            ("official", AUTHLIB_OFFICIAL_LATEST_URL),
            ("bmclapi", AUTHLIB_BMCLAPI_LATEST_URL),
        ]
    }
}

/// Validate and normalize a SHA-256 hex digest (exactly 64 ASCII hex chars, lowercase).
pub fn validate_sha256_hex(raw: &str) -> AppResult<String> {
    let clean = raw.trim().to_ascii_lowercase();
    if clean.len() != 64 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput(
            "无效的 SHA-256 校验值格式（应为 64 位十六进制字符）".into(),
        ));
    }
    Ok(clean)
}

/// Compute lowercase hex SHA-256 digest of an in-memory byte slice.
pub fn compute_sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Compute lowercase hex SHA-256 digest of a file on disk using streaming reads.
pub fn compute_file_sha256_hex(path: &Path) -> AppResult<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verify that `bytes` matches `expected_sha256` exactly. Returns lowercase SHA-256 on success.
pub fn verify_sha256_bytes(bytes: &[u8], expected_sha256: &str) -> AppResult<String> {
    let expected = validate_sha256_hex(expected_sha256)?;
    let actual = compute_sha256_hex(bytes);
    if actual != expected {
        return Err(AppError::Other(format!(
            "authlib-injector.jar SHA-256 校验失败（期望 {expected}，实际 {actual}），已拒绝写入"
        )));
    }
    Ok(actual)
}

fn is_unsafe_download_host(host: &str) -> bool {
    if is_any_loopback_host(host) {
        return true;
    }
    let clean = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    let Ok(ip) = clean.parse::<IpAddr>() else {
        return false;
    };
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback() || v4.is_unspecified() || v4.is_link_local() || v4.is_multicast()
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                v4.is_loopback() || v4.is_unspecified() || v4.is_link_local() || v4.is_multicast()
            } else {
                let seg0 = v6.segments()[0];
                let is_link_local = (seg0 & 0xffc0) == 0xfe80;
                v6.is_loopback() || v6.is_unspecified() || is_link_local || v6.is_multicast()
            }
        }
    }
}

/// Validate that a metadata or JAR download URL uses HTTPS and targets a safe remote host.
pub fn validate_artifact_url(raw: &str) -> AppResult<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err(AppError::InvalidInput(
            "authlib-injector 下载地址无效".into(),
        ));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| AppError::InvalidInput(format!("authlib-injector 下载 URL 格式无效: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(AppError::InvalidInput(
            "authlib-injector 下载地址必须使用 https://".into(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        return Err(AppError::InvalidInput(
            "authlib-injector 下载地址不允许包含凭据或片段".into(),
        ));
    }
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| AppError::InvalidInput("authlib-injector 下载地址缺少主机名".into()))?;
    if is_unsafe_download_host(host) {
        return Err(AppError::InvalidInput(format!(
            "出于安全考虑，已拒绝访问不安全的下载主机: {host}"
        )));
    }
    Ok(parsed)
}

/// Parse and validate an `artifact/latest.json` payload.
pub fn parse_latest_metadata(raw_json: &str, source: &str) -> AppResult<AuthlibArtifactMetadata> {
    if raw_json.len() > MAX_METADATA_JSON_BYTES {
        return Err(AppError::Other("authlib-injector 元数据过大".into()));
    }
    let mut meta: AuthlibArtifactMetadata = serde_json::from_str(raw_json)
        .map_err(|e| AppError::Other(format!("解析 authlib-injector 元数据失败: {e}")))?;
    meta.version = meta.version.trim().to_string();
    if meta.version.is_empty() {
        return Err(AppError::Other(
            "authlib-injector 元数据缺少 version".into(),
        ));
    }
    if meta.build_number == 0 {
        return Err(AppError::Other(
            "authlib-injector 元数据 build_number 无效".into(),
        ));
    }
    let valid_url = validate_artifact_url(&meta.download_url)?;
    meta.download_url = valid_url.to_string();
    meta.checksums.sha256 = validate_sha256_hex(&meta.checksums.sha256)?;
    meta.source = source.to_string();
    Ok(meta)
}

fn write_bytes_atomic(target_path: &Path, bytes: &[u8]) -> AppResult<()> {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| AppError::InvalidInput("目标文件路径缺少父目录".into()))?;
    fs::create_dir_all(parent)?;

    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AppError::InvalidInput("目标文件名无效".into()))?;
    let temp_path = parent.join(format!("{file_name}.{}.tmp", Uuid::new_v4().simple()));

    let write_result = (|| -> AppResult<()> {
        let mut file = File::create(&temp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp_path, target_path)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    write_result
}

/// Strictly verify JAR magic bytes and SHA-256 digest before atomically writing `target_path`.
///
/// If verification fails, `target_path` is left untouched (any previously installed valid JAR stays intact).
pub fn verify_and_write_jar_atomic(
    target_path: &Path,
    bytes: &[u8],
    expected_sha256: &str,
) -> AppResult<String> {
    if bytes.is_empty() {
        return Err(AppError::Other("下载的 authlib-injector.jar 为空".into()));
    }
    if bytes.len() > MAX_AUTHLIB_JAR_BYTES {
        return Err(AppError::Other(
            "下载的 authlib-injector.jar 超出安全大小上限".into(),
        ));
    }
    if bytes.len() < ZIP_MAGIC.len() || &bytes[..ZIP_MAGIC.len()] != ZIP_MAGIC {
        return Err(AppError::Other(
            "下载的文件不是有效的 JAR/ZIP 压缩包，已拒绝写入".into(),
        ));
    }
    let actual_sha256 = verify_sha256_bytes(bytes, expected_sha256)?;
    write_bytes_atomic(target_path, bytes)?;
    Ok(actual_sha256)
}

/// Atomically write the companion metadata JSON next to `authlib-injector.jar`.
pub fn write_local_metadata_atomic(meta_path: &Path, meta: &InstalledAuthlibMeta) -> AppResult<()> {
    let json = serde_json::to_vec_pretty(meta)?;
    write_bytes_atomic(meta_path, &json)
}

/// Read local metadata JSON if present; returns `Ok(None)` when not installed.
pub fn read_local_metadata(data_dir: &Path) -> AppResult<Option<InstalledAuthlibMeta>> {
    let meta_path = authlib_meta_path(data_dir);
    if !meta_path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&meta_path)?;
    let parsed: InstalledAuthlibMeta = serde_json::from_str(&raw)?;
    Ok(Some(parsed))
}

/// Compute ordered JAR download URLs for an artifact metadata record.
///
/// BMCLAPI's `latest.json` often returns the upstream `authlib-injector.yushi.moe` `download_url`;
/// when metadata comes from `bmclapi`, prefer the mirrored JAR URL first and fall back to the
/// original URL if the mirror is stale or unavailable.
pub fn candidate_jar_urls(artifact: &AuthlibArtifactMetadata) -> Vec<String> {
    let mut urls = Vec::with_capacity(2);
    if artifact.source == "bmclapi" {
        if let Some(rest) = artifact
            .download_url
            .strip_prefix(AUTHLIB_OFFICIAL_BASE_PREFIX)
        {
            if !rest.is_empty() {
                urls.push(format!("{AUTHLIB_BMCLAPI_MIRROR_PREFIX}{rest}"));
            }
        }
    }
    if !urls.iter().any(|u| u == &artifact.download_url) {
        urls.push(artifact.download_url.clone());
    }
    urls
}

/// Verify that both `<data_dir>/runtime/authlib-injector.jar` and its metadata exist and match
/// ZIP magic + SHA-256. Refreshes `meta.jar_path` to the current path on disk for portable installs.
/// Returns `Ok(None)` if missing, corrupted, or mismatched so callers can cleanly re-download.
pub fn verify_installed_jar(data_dir: &Path) -> AppResult<Option<InstalledAuthlibMeta>> {
    let jar_path = authlib_jar_path(data_dir);
    if !jar_path.is_file() {
        return Ok(None);
    }
    let mut meta = match read_local_metadata(data_dir) {
        Ok(Some(m)) => m,
        Ok(None) | Err(_) => return Ok(None),
    };
    let expected = match validate_sha256_hex(&meta.sha256) {
        Ok(h) => h,
        Err(_) => return Ok(None),
    };
    let mut magic = [0u8; 4];
    let mut file = File::open(&jar_path)?;
    if file.read_exact(&mut magic).is_err() || &magic != ZIP_MAGIC {
        return Ok(None);
    }
    drop(file);
    let actual = compute_file_sha256_hex(&jar_path)?;
    if actual != expected {
        return Ok(None);
    }
    meta.jar_path = jar_path.to_string_lossy().into_owned();
    Ok(Some(meta))
}

fn build_download_client(policy: &DownloadPolicy) -> AppResult<Client> {
    let builder = Client::builder()
        .user_agent(app_config::HTTP_USER_AGENT_LAUNCHER)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .gzip(false)
        .referer(false)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() >= 5 || url.scheme() != "https" {
                return attempt.error("已拒绝不安全的 authlib-injector 下载重定向");
            }
            if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
                return attempt.error("已拒绝包含非法字段的重定向 URL");
            }
            match url.host_str() {
                Some(host) if !is_unsafe_download_host(host) => attempt.follow(),
                _ => attempt.error("已拒绝重定向至不安全主机"),
            }
        }));
    with_download_proxy(builder, policy)?
        .build()
        .map_err(|e| AppError::Other(format!("初始化 authlib-injector 下载客户端失败: {e}")))
}

/// Fetch the latest stable `authlib-injector` artifact metadata, falling back between official and BMCLAPI.
pub async fn fetch_latest_metadata(prefer_mirror: bool) -> AppResult<AuthlibArtifactMetadata> {
    let client = build_download_client(&DownloadPolicy::default())?;
    let sources = select_metadata_sources(prefer_mirror);
    let mut last_err: Option<AppError> = None;

    for (source_id, url) in sources {
        match fetch_metadata_from_url(&client, url, source_id).await {
            Ok(meta) => return Ok(meta),
            Err(err) => last_err = Some(err),
        }
    }

    Err(last_err.unwrap_or_else(|| AppError::Other("获取 authlib-injector 版本信息失败".into())))
}

async fn fetch_metadata_from_url(
    client: &Client,
    url: &str,
    source_id: &str,
) -> AppResult<AuthlibArtifactMetadata> {
    let validated = validate_artifact_url(url)?;
    let resp = client.get(validated).send().await.map_err(|e| {
        AppError::Other(format!("请求 {source_id} authlib-injector 元数据失败: {e}"))
    })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(AppError::Other(format!(
            "获取 {source_id} authlib-injector 元数据失败（HTTP {status}）"
        )));
    }
    let bytes =
        read_response_bytes_limited(resp, MAX_METADATA_JSON_BYTES, "authlib-injector 元数据")
            .await?;
    let raw = String::from_utf8(bytes)
        .map_err(|e| AppError::Other(format!("authlib-injector 元数据编码无效: {e}")))?;
    parse_latest_metadata(&raw, source_id)
}

async fn download_jar_bytes(
    ctx: &DownloadContext,
    client: &Client,
    dir: &Path,
    url: &str,
    sha256: &str,
) -> AppResult<Vec<u8>> {
    let url = validate_artifact_url(url)?.to_string();
    let (_lease, tmp) = ctx.stage(dir, &url).await?;
    let request = DownloadRequest {
        id: format!("authlib-injector:{sha256}"),
        url,
        dest_path: tmp.0.clone(),
        expected_size: None,
        expected_hash: Some(ExpectedHash::Sha256(validate_sha256_hex(sha256)?)),
        label: AUTHLIB_INJECTOR_JAR_NAME.into(),
        verify_zip: true,
        headers: vec![],
        mirror_urls: vec![],
    };
    ctx.transfer(client, request, Some(MAX_AUTHLIB_JAR_BYTES as u64), None)
        .await?;
    let mut bytes = Vec::new();
    File::open(&tmp.0)?
        .take(MAX_AUTHLIB_JAR_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Ensure `<data_dir>/runtime/authlib-injector.jar` is installed and SHA-256 verified.
///
/// Reuses the existing verified JAR unless `force_update` is `true` or integrity verification fails.
/// Tries both official and BMCLAPI sources (ordered by `prefer_mirror`) with strict SHA-256 checking
/// before atomically replacing the JAR and companion metadata file.
pub(crate) async fn ensure_authlib_injector(
    ctx: &DownloadContext,
    data_dir: &Path,
    prefer_mirror: bool,
    force_update: bool,
) -> AppResult<InstalledAuthlibMeta> {
    let jar_path = authlib_jar_path(data_dir);
    let _lock = ctx.scheduler.acquire_target_lock(&jar_path).await;
    ctx.checkpoint().await?;
    if !force_update {
        if let Some(existing) = verify_installed_jar(data_dir)? {
            return Ok(existing);
        }
    }

    let client = build_download_client(&ctx.scheduler.policy())?;
    let sources = select_metadata_sources(prefer_mirror);
    let meta_path = authlib_meta_path(data_dir);
    let mut last_err: Option<AppError> = None;

    for (source_id, meta_url) in sources {
        ctx.checkpoint().await?;
        let permit = ctx
            .scheduler
            .acquire_permit_cancellable(&ctx.cancel)
            .await?;
        let artifact = match fetch_metadata_from_url(&client, meta_url, source_id).await {
            Ok(a) => a,
            Err(err) => {
                last_err = Some(err);
                continue;
            }
        };

        drop(permit);
        for jar_url in candidate_jar_urls(&artifact) {
            let bytes = match download_jar_bytes(
                ctx,
                &client,
                &authlib_runtime_dir(data_dir),
                &jar_url,
                &artifact.checksums.sha256,
            )
            .await
            {
                Err(e @ AppError::Cancelled(_)) => return Err(e),
                Ok(b) => b,
                Err(err) => {
                    last_err = Some(err);
                    continue;
                }
            };

            ctx.checkpoint().await?;
            let verified_sha256 =
                match verify_and_write_jar_atomic(&jar_path, &bytes, &artifact.checksums.sha256) {
                    Ok(h) => h,
                    Err(err) => {
                        last_err = Some(err);
                        continue;
                    }
                };

            let installed = InstalledAuthlibMeta {
                version: artifact.version,
                build_number: artifact.build_number,
                sha256: verified_sha256,
                jar_path: jar_path.to_string_lossy().into_owned(),
                source: artifact.source,
                release_time: artifact.release_time,
                installed_at: Utc::now().to_rfc3339(),
            };
            write_local_metadata_atomic(&meta_path, &installed)?;
            return Ok(installed);
        }
    }

    Err(last_err.unwrap_or_else(|| AppError::Other("下载并校验 authlib-injector.jar 失败".into())))
}

/// Validate a Base64-encoded prefetched metadata string for `-Dauthlibinjector.yggdrasil.prefetched`.
fn validate_prefetched_b64(raw: &str) -> AppResult<String> {
    if raw.len() > MAX_PREFETCHED_B64_LEN {
        return Err(AppError::InvalidInput(
            "prefetched 元数据长度超出限制".into(),
        ));
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AppError::InvalidInput(
            "prefetched 元数据 Base64 不能包含空白或控制字符".into(),
        ));
    }
    let decoded = BASE64_STANDARD
        .decode(raw)
        .map_err(|e| AppError::InvalidInput(format!("prefetched 元数据 Base64 无效: {e}")))?;
    let val: serde_json::Value = serde_json::from_slice(&decoded)
        .map_err(|e| AppError::InvalidInput(format!("prefetched 元数据内容不是有效 JSON: {e}")))?;
    if !val.is_object() {
        return Err(AppError::InvalidInput(
            "prefetched 元数据 JSON 顶层必须是对象".into(),
        ));
    }
    Ok(raw.to_string())
}

/// Build strictly validated JVM arguments for launching Minecraft with `authlib-injector`.
///
/// Generates:
/// - `-javaagent:<jar_path>=<normalized_api_root>`
/// - `-Dauthlibinjector.side=client`
/// - `-Dauthlibinjector.yggdrasil.prefetched=<b64>` (when `prefetched_meta_b64` is `Some` and non-empty)
pub fn build_authlib_jvm_args(
    jar_path: &Path,
    api_root: &str,
    prefetched_meta_b64: Option<&str>,
) -> AppResult<Vec<String>> {
    let raw_path = jar_path
        .to_str()
        .ok_or_else(|| AppError::InvalidInput("authlib-injector.jar 路径包含无效 UTF-8".into()))?;
    if raw_path.trim().is_empty() {
        return Err(AppError::InvalidInput(
            "authlib-injector.jar 路径不能为空".into(),
        ));
    }
    // Strip Windows verbatim prefix if present (including `\\?\UNC\`), since older JVMs reject it inside `-javaagent:`.
    let clean_path_owned = if let Some(rest) = raw_path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw_path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw_path.to_string()
    };
    let clean_path = clean_path_owned.as_str();
    if clean_path
        .chars()
        .any(|c| c.is_control() || c == '\0' || c == '=')
    {
        return Err(AppError::InvalidInput(
            "authlib-injector.jar 路径包含非法字符（不允许控制字符或 '='）".into(),
        ));
    }
    let has_jar_ext = jar_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("jar"));
    if !has_jar_ext {
        return Err(AppError::InvalidInput(
            "authlib-injector 路径必须以 .jar 结尾".into(),
        ));
    }
    if !jar_path.is_file() {
        return Err(AppError::NotFound(format!(
            "未找到 authlib-injector.jar 文件: {clean_path}"
        )));
    }

    let normalized_api_root = normalize_api_url(api_root)?;

    let mut args = vec![
        format!("-javaagent:{clean_path}={normalized_api_root}"),
        "-Dauthlibinjector.side=client".to_string(),
    ];

    if let Some(prefetched) = prefetched_meta_b64 {
        if !prefetched.is_empty() {
            let valid_b64 = validate_prefetched_b64(prefetched)?;
            args.push(format!(
                "-Dauthlibinjector.yggdrasil.prefetched={valid_b64}"
            ));
        }
    }

    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_jar_bytes() -> Vec<u8> {
        let mut bytes = ZIP_MAGIC.to_vec();
        bytes.extend_from_slice(b"craftshelf-fake-authlib-injector-payload");
        bytes
    }

    #[test]
    fn test_select_metadata_sources_ordering() {
        let official_first = select_metadata_sources(false);
        assert_eq!(official_first[0].0, "official");
        assert_eq!(official_first[0].1, AUTHLIB_OFFICIAL_LATEST_URL);
        assert_eq!(official_first[1].0, "bmclapi");
        assert_eq!(official_first[1].1, AUTHLIB_BMCLAPI_LATEST_URL);

        let mirror_first = select_metadata_sources(true);
        assert_eq!(mirror_first[0].0, "bmclapi");
        assert_eq!(mirror_first[1].0, "official");
    }

    #[test]
    fn test_parse_latest_metadata_and_sha256_validation() {
        let valid_hash = compute_sha256_hex(&sample_jar_bytes());
        let raw = format!(
            r#"{{
                "build_number": 52,
                "version": "1.2.5",
                "release_time": "2024-06-01T12:00:00Z",
                "download_url": "https://authlib-injector.yushi.moe/artifact/52/authlib-injector-1.2.5.jar",
                "checksums": {{ "sha256": "{}" }}
            }}"#,
            valid_hash.to_ascii_uppercase()
        );
        let parsed = parse_latest_metadata(&raw, "official").unwrap();
        assert_eq!(parsed.build_number, 52);
        assert_eq!(parsed.version, "1.2.5");
        assert_eq!(parsed.checksums.sha256, valid_hash);
        assert_eq!(parsed.source, "official");

        // Reject HTTP download URL, loopback download URL, zero build_number, bad hash
        let bad_http = raw.replace("https://", "http://");
        assert!(parse_latest_metadata(&bad_http, "official").is_err());

        let bad_loopback = raw.replace("authlib-injector.yushi.moe", "127.0.0.1");
        assert!(parse_latest_metadata(&bad_loopback, "official").is_err());

        let bad_mapped_loopback = raw.replace("authlib-injector.yushi.moe", "[::ffff:127.0.0.1]");
        assert!(parse_latest_metadata(&bad_mapped_loopback, "official").is_err());

        let bad_sub_localhost = raw.replace("authlib-injector.yushi.moe", "evil.localhost");
        assert!(parse_latest_metadata(&bad_sub_localhost, "official").is_err());

        let bad_metadata_ip = raw.replace("authlib-injector.yushi.moe", "169.254.169.254.");
        assert!(parse_latest_metadata(&bad_metadata_ip, "official").is_err());

        let bad_build = raw.replace("\"build_number\": 52", "\"build_number\": 0");
        assert!(parse_latest_metadata(&bad_build, "official").is_err());

        let bad_hash = raw.replace(&valid_hash.to_ascii_uppercase(), "deadbeef");
        assert!(parse_latest_metadata(&bad_hash, "official").is_err());
    }

    #[test]
    fn test_verify_and_write_jar_atomic_rejects_mismatch_and_preserves_existing() {
        let dir = tempdir().unwrap();
        let jar_path = authlib_jar_path(dir.path());
        let good_bytes = sample_jar_bytes();
        let good_sha = compute_sha256_hex(&good_bytes);

        // Initial valid write succeeds
        let written_sha = verify_and_write_jar_atomic(&jar_path, &good_bytes, &good_sha).unwrap();
        assert_eq!(written_sha, good_sha);
        assert_eq!(fs::read(&jar_path).unwrap(), good_bytes);

        // Companion metadata round-trip and integrity verification
        let meta = InstalledAuthlibMeta {
            version: "1.2.5".into(),
            build_number: 52,
            sha256: written_sha,
            jar_path: jar_path.to_string_lossy().into_owned(),
            source: "official".into(),
            release_time: None,
            installed_at: "2026-01-01T00:00:00Z".into(),
        };
        write_local_metadata_atomic(&authlib_meta_path(dir.path()), &meta).unwrap();
        assert_eq!(
            verify_installed_jar(dir.path()).unwrap(),
            Some(meta.clone())
        );

        // Mismatched SHA-256 must fail and leave existing valid JAR untouched
        let mut tampered = good_bytes.clone();
        tampered.push(0xff);
        let err = verify_and_write_jar_atomic(&jar_path, &tampered, &good_sha);
        assert!(err.is_err());
        assert_eq!(fs::read(&jar_path).unwrap(), good_bytes);

        // Non-ZIP payload must be rejected even if SHA-256 matches
        let fake_html = b"<html>not a jar</html>";
        let html_sha = compute_sha256_hex(fake_html);
        assert!(verify_and_write_jar_atomic(&jar_path, fake_html, &html_sha).is_err());
        assert_eq!(fs::read(&jar_path).unwrap(), good_bytes);

        // Corrupted file on disk fails verify_installed_jar
        fs::write(&jar_path, &tampered).unwrap();
        assert_eq!(verify_installed_jar(dir.path()).unwrap(), None);

        // Corrupted metadata JSON returns Ok(None) so ensure_authlib_injector can self-heal
        fs::write(&jar_path, &good_bytes).unwrap();
        fs::write(authlib_meta_path(dir.path()), b"{not valid json").unwrap();
        assert_eq!(verify_installed_jar(dir.path()).unwrap(), None);

        // Portable move: stale meta.jar_path is refreshed to current data_dir path on disk
        let stale_meta = InstalledAuthlibMeta {
            jar_path: r"Z:\moved-from\runtime\authlib-injector.jar".into(),
            ..meta.clone()
        };
        write_local_metadata_atomic(&authlib_meta_path(dir.path()), &stale_meta).unwrap();
        let verified = verify_installed_jar(dir.path()).unwrap().unwrap();
        assert_eq!(verified.jar_path, jar_path.to_string_lossy());

        // Non-ZIP file with matching SHA-256 fails verify_installed_jar
        fs::write(&jar_path, fake_html).unwrap();
        let forged_meta = InstalledAuthlibMeta {
            sha256: html_sha,
            ..meta
        };
        write_local_metadata_atomic(&authlib_meta_path(dir.path()), &forged_meta).unwrap();
        assert_eq!(verify_installed_jar(dir.path()).unwrap(), None);
    }

    #[test]
    fn test_candidate_jar_urls_rewrites_bmclapi_origin_with_fallback() {
        let valid_hash = compute_sha256_hex(&sample_jar_bytes());
        let bmcl_meta = AuthlibArtifactMetadata {
            build_number: 52,
            version: "1.2.5".into(),
            release_time: None,
            download_url:
                "https://authlib-injector.yushi.moe/artifact/52/authlib-injector-1.2.5.jar".into(),
            checksums: AuthlibChecksums {
                sha256: valid_hash.clone(),
            },
            source: "bmclapi".into(),
        };
        assert_eq!(
            candidate_jar_urls(&bmcl_meta),
            vec![
                "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/52/authlib-injector-1.2.5.jar",
                "https://authlib-injector.yushi.moe/artifact/52/authlib-injector-1.2.5.jar",
            ]
        );

        let official_meta = AuthlibArtifactMetadata {
            source: "official".into(),
            ..bmcl_meta
        };
        assert_eq!(
            candidate_jar_urls(&official_meta),
            vec!["https://authlib-injector.yushi.moe/artifact/52/authlib-injector-1.2.5.jar"]
        );
    }

    #[test]
    fn test_build_authlib_jvm_args_valid_and_invalid_cases() {
        let dir = tempdir().unwrap();
        let jar_path = dir.path().join("authlib-injector.jar");
        fs::write(&jar_path, sample_jar_bytes()).unwrap();

        let meta_b64 = BASE64_STANDARD.encode(r#"{"meta":{"serverName":"LittleSkin"}}"#);
        let args =
            build_authlib_jvm_args(&jar_path, "littleskin.cn/api/yggdrasil", Some(&meta_b64))
                .unwrap();
        assert_eq!(args.len(), 3);
        assert_eq!(
            args[0],
            format!(
                "-javaagent:{}=https://littleskin.cn/api/yggdrasil/",
                jar_path.to_str().unwrap()
            )
        );
        assert_eq!(args[1], "-Dauthlibinjector.side=client");
        assert_eq!(
            args[2],
            format!("-Dauthlibinjector.yggdrasil.prefetched={meta_b64}")
        );

        // Without prefetched metadata
        let args_no_meta =
            build_authlib_jvm_args(&jar_path, "http://127.0.0.1:8080/api", None).unwrap();
        assert_eq!(args_no_meta.len(), 2);
        assert_eq!(
            args_no_meta[0],
            format!(
                "-javaagent:{}=http://127.0.0.1:8080/api/",
                jar_path.to_str().unwrap()
            )
        );

        // Empty prefetched string omits flag cleanly
        let args_empty_meta =
            build_authlib_jvm_args(&jar_path, "https://littleskin.cn/api/yggdrasil", Some(""))
                .unwrap();
        assert_eq!(args_empty_meta.len(), 2);

        // Reject invalid URL (non-HTTPS non-loopback)
        assert!(build_authlib_jvm_args(&jar_path, "http://evil.example/api", None).is_err());

        // Reject missing JAR file
        let missing = dir.path().join("missing.jar");
        assert!(
            build_authlib_jvm_args(&missing, "https://littleskin.cn/api/yggdrasil", None).is_err()
        );

        // Reject non-.jar extension
        let txt_path = dir.path().join("agent.txt");
        fs::write(&txt_path, b"not jar").unwrap();
        assert!(
            build_authlib_jvm_args(&txt_path, "https://littleskin.cn/api/yggdrasil", None).is_err()
        );

        // Reject '=' in JAR path (prevents -javaagent option injection)
        let eq_path = dir.path().join("bad=agent.jar");
        fs::write(&eq_path, sample_jar_bytes()).unwrap();
        assert!(
            build_authlib_jvm_args(&eq_path, "https://littleskin.cn/api/yggdrasil", None).is_err()
        );

        // Reject invalid base64 / non-JSON / whitespace-containing prefetched metadata
        assert!(build_authlib_jvm_args(
            &jar_path,
            "https://littleskin.cn/api/yggdrasil",
            Some("!!!not-b64!!!")
        )
        .is_err());
        let bad_json_b64 = BASE64_STANDARD.encode("not-json");
        assert!(build_authlib_jvm_args(
            &jar_path,
            "https://littleskin.cn/api/yggdrasil",
            Some(&bad_json_b64)
        )
        .is_err());
        let with_newline = format!("{meta_b64}\n-Xmx1G");
        assert!(build_authlib_jvm_args(
            &jar_path,
            "https://littleskin.cn/api/yggdrasil",
            Some(&with_newline)
        )
        .is_err());
    }
}
