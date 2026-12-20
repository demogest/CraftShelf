use crate::core::marketplace::{bypass_proxy, curseforge_cdn_fallback, proxy_for, proxy_settings, LegacyDigest};
use crate::core::modpack::archive::MAX_PACK_SINGLE_FILE_BYTES;
use crate::core::modpack::hash::{curseforge_murmur2_file, FileHashes};
use crate::error::{AppError, AppResult};
use futures_util::StreamExt;
use reqwest::{Client, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use uuid::Uuid;

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const CURSEFORGE_API: &str = "https://api.curseforge.com/v1";

/// Official Modrinth `.mrpack` allowlist + CurseForge CDN hosts.
pub fn trusted_modpack_download_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "cdn.modrinth.com"
                    | "github.com"
                    | "raw.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "release-assets.githubusercontent.com"
                    | "gitlab.com"
                    | "edge.forgecdn.net"
                    | "mediafilez.forgecdn.net"
                    | "media.forgecdn.net"
            )
        )
}

pub fn validate_modpack_download_url(raw: &str) -> AppResult<Url> {
    if raw.chars().any(char::is_control) || raw.contains('\\') {
        return Err(AppError::InvalidInput("下载地址包含非法字符".into()));
    }
    let parsed = Url::parse(raw.trim())
        .map_err(|_| AppError::InvalidInput(format!("无效的下载地址: {raw}")))?;
    if !trusted_modpack_download_url(&parsed) {
        return Err(AppError::InvalidInput(format!(
            "下载地址不在受信任的整合包分发白名单内: {}",
            parsed.host_str().unwrap_or("unknown")
        )));
    }
    Ok(parsed)
}

fn apply_system_proxy(mut builder: reqwest::ClientBuilder) -> AppResult<reqwest::ClientBuilder> {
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
    Ok(builder)
}

pub fn build_modpack_download_client() -> AppResult<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c.clone());
    }
    let builder = Client::builder()
        .user_agent(crate::core::app_config::HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() >= 5 || !trusted_modpack_download_url(url) {
                attempt.error("不安全的整合包下载重定向")
            } else {
                attempt.follow()
            }
        }));
    let builder = apply_system_proxy(builder)?;
    let client = builder
        .build()
        .map_err(|e| AppError::Other(format!("初始化整合包下载客户端失败: {e}")))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

pub fn build_modpack_api_client() -> AppResult<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(c) = CLIENT.get() {
        return Ok(c.clone());
    }
    let builder = Client::builder()
        .user_agent(crate::core::app_config::HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none());
    let builder = apply_system_proxy(builder)?;
    let client = builder
        .build()
        .map_err(|e| AppError::Other(format!("初始化整合包 API 客户端失败: {e}")))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

#[derive(Debug, Clone)]
pub struct ResolvedCurseForgeFile {
    pub project_id: u64,
    pub file_id: u64,
    pub display_name: String,
    pub file_name: String,
    pub candidate_urls: Vec<String>,
    pub sha1: Option<String>,
    pub md5: Option<String>,
    pub fingerprint: Option<u32>,
    pub file_size: u64,
    pub download_page_url: String,
    pub third_party_restricted: bool,
}

/// Batch-resolve CurseForge `(project_id, file_id)` entries using the user's CurseForge API key.
pub async fn resolve_curseforge_files(
    api_key: &str,
    items: &[(u64, u64)],
) -> AppResult<HashMap<(u64, u64), ResolvedCurseForgeFile>> {
    if items.is_empty() {
        return Ok(HashMap::new());
    }
    let client = build_modpack_api_client()?;

    // 1. Batch fetch file metadata via POST /v1/mods/files
    let mut files_by_id: HashMap<u64, Value> = HashMap::new();
    let file_ids: Vec<u64> = items.iter().map(|(_, fid)| *fid).collect();
    for chunk in file_ids.chunks(50) {
        let resp = client
            .post(format!("{CURSEFORGE_API}/mods/files"))
            .header("x-api-key", api_key)
            .json(&json!({ "fileIds": chunk }))
            .send()
            .await
            .map_err(|e| AppError::Other(format!("请求 CurseForge 文件元数据失败: {e}")))?;
        let status = resp.status();
        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(AppError::InvalidInput(
                "CurseForge API Key 无效或已失效，请在「设置 → 下载」中重新配置。".into(),
            ));
        }
        if !status.is_success() {
            return Err(AppError::Other(format!(
                "CurseForge API 返回异常状态码: {status}"
            )));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| AppError::Other(format!("解析 CurseForge 文件响应失败: {e}")))?;
        if let Some(arr) = body.get("data").and_then(|d| d.as_array()) {
            for f in arr {
                if let Some(id) = f.get("id").and_then(|v| v.as_u64()) {
                    files_by_id.insert(id, f.clone());
                }
            }
        }
    }

    // 2. Best-effort batch fetch project metadata for human-readable names & website links
    let mut mod_meta: HashMap<u64, (String, Option<String>)> = HashMap::new();
    let mut unique_pids: Vec<u64> = items.iter().map(|(pid, _)| *pid).collect();
    unique_pids.sort_unstable();
    unique_pids.dedup();
    for chunk in unique_pids.chunks(50) {
        if let Ok(resp) = client
            .post(format!("{CURSEFORGE_API}/mods"))
            .header("x-api-key", api_key)
            .json(&json!({ "modIds": chunk }))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = resp.json::<Value>().await {
                    if let Some(arr) = body.get("data").and_then(|d| d.as_array()) {
                        for m in arr {
                            if let Some(id) = m.get("id").and_then(|v| v.as_u64()) {
                                let name = m
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let web_url = m
                                    .get("links")
                                    .and_then(|l| l.get("websiteUrl"))
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.trim().trim_end_matches('/').to_string())
                                    .filter(|s| !s.is_empty());
                                mod_meta.insert(id, (name, web_url));
                            }
                        }
                    }
                }
            }
        }
    }

    let mut out = HashMap::new();
    for &(project_id, file_id) in items {
        let Some(f) = files_by_id.get(&file_id) else {
            continue;
        };
        let file_name = f
            .get("fileName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if file_name.is_empty() {
            continue;
        }
        let direct_url = f
            .get("downloadUrl")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let third_party_restricted = direct_url.is_none();

        let mut candidate_urls = Vec::new();
        if let Some(u) = direct_url {
            candidate_urls.push(u);
        }
        // Always include ForgeCDN fallback as secondary/restricted candidate
        let cdn = curseforge_cdn_fallback(file_id, &file_name);
        if !candidate_urls.contains(&cdn) {
            candidate_urls.push(cdn);
        }

        let mut sha1 = None;
        let mut md5 = None;
        if let Some(hashes) = f.get("hashes").and_then(|v| v.as_array()) {
            for h in hashes {
                let algo = h.get("algo").and_then(|v| v.as_u64()).unwrap_or(0);
                let val = h.get("value").and_then(|v| v.as_str()).map(str::trim);
                if let Some(v) = val.filter(|s| !s.is_empty()) {
                    match algo {
                        1 => sha1 = Some(v.to_ascii_lowercase()),
                        2 => md5 = Some(v.to_ascii_lowercase()),
                        _ => {}
                    }
                }
            }
        }

        let fingerprint = f
            .get("fileFingerprint")
            .and_then(|v| v.as_u64())
            .map(|v| v as u32);
        let file_size = f.get("fileLength").and_then(|v| v.as_u64()).unwrap_or(0);

        let (proj_name, web_url) = mod_meta
            .get(&project_id)
            .cloned()
            .unwrap_or_else(|| (String::new(), None));
        let display_name = if !proj_name.is_empty() {
            proj_name
        } else {
            f.get("displayName")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&file_name)
                .to_string()
        };
        let download_page_url = match web_url {
            Some(base) => format!("{base}/files/{file_id}"),
            None => format!("https://www.curseforge.com/projects/{project_id}/files/{file_id}"),
        };

        out.insert(
            (project_id, file_id),
            ResolvedCurseForgeFile {
                project_id,
                file_id,
                display_name,
                file_name,
                candidate_urls,
                sha1,
                md5,
                fingerprint,
                file_size,
                download_page_url,
                third_party_restricted,
            },
        );
    }

    Ok(out)
}

#[derive(Debug, Clone)]
pub struct ModrinthHashMatch {
    pub download_url: String,
    pub sha1: String,
    pub sha512: String,
    pub file_size: u64,
    pub project_id: Option<String>,
    /// Validated Modrinth `client_side` (`required` | `optional` | `unsupported`), or `None` if unknown/missing.
    pub client_side: Option<String>,
    /// Validated Modrinth `server_side` (`required` | `optional` | `unsupported`), or `None` if unknown/missing.
    pub server_side: Option<String>,
}

/// Parse a Modrinth `client_side` / `server_side` value strictly, returning `None` if missing or unrecognized.
pub fn parse_valid_modrinth_env_side(raw: Option<&str>) -> Option<String> {
    match raw
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("required") => Some("required".to_string()),
        Some("optional") => Some("optional".to_string()),
        Some("unsupported") => Some("unsupported".to_string()),
        _ => None,
    }
}

/// Normalize a Modrinth `client_side` / `server_side` value to a valid `.mrpack` env value.
/// Unknown, missing, or unrecognized values safely default to `"optional"` instead of `"required"`.
pub fn normalize_modrinth_env_side(raw: Option<&str>) -> String {
    parse_valid_modrinth_env_side(raw).unwrap_or_else(|| "optional".to_string())
}

/// Merge version-level and project-level Modrinth side values field-by-field,
/// preserving `None` when neither source provides a valid explicit side.
/// Explicit opposite declarations (`unsupported` vs `required`/`optional`) never
/// let the broader project-level field overwrite the version-level value.
pub fn merge_modrinth_env_side_opt(
    version_side: Option<&str>,
    project_side: Option<&str>,
) -> Option<String> {
    let ver = parse_valid_modrinth_env_side(version_side);
    let proj = parse_valid_modrinth_env_side(project_side);
    match (ver, proj) {
        (None, p) => p,
        (Some(v), None) => Some(v),
        (Some(v), Some(p)) if v == p => Some(v),
        (Some(v), Some(p)) if v == "unsupported" || p == "unsupported" => Some(v),
        (Some(v), Some(p)) if v == "optional" && p == "required" => Some(p),
        (Some(v), Some(_)) => Some(v),
    }
}

/// Merge version-level and project-level Modrinth side values field-by-field.
/// Valid project-level values fill missing fields or refine compatible `"optional"`
/// to `"required"`, while never overwriting an existing valid version-level field
/// with `"optional"` or an explicit opposite declaration.
pub fn merge_modrinth_env_side(version_side: Option<&str>, project_side: Option<&str>) -> String {
    merge_modrinth_env_side_opt(version_side, project_side)
        .unwrap_or_else(|| "optional".to_string())
}

/// Build the `.mrpack` `env` map (`client` / `server`) from Modrinth side values.
pub fn build_modrinth_env_map(
    client_side: Option<&str>,
    server_side: Option<&str>,
) -> std::collections::BTreeMap<String, String> {
    let mut env = std::collections::BTreeMap::new();
    env.insert("client".to_string(), normalize_modrinth_env_side(client_side));
    env.insert("server".to_string(), normalize_modrinth_env_side(server_side));
    env
}

/// Batch lookup Modrinth files by SHA-512 for lightweight `.mrpack` export,
/// enriching each match with real project-level `client_side` / `server_side` metadata.
pub async fn lookup_modrinth_by_sha512(
    hashes: &[String],
) -> AppResult<HashMap<String, ModrinthHashMatch>> {
    if hashes.is_empty() {
        return Ok(HashMap::new());
    }
    let client = build_modpack_api_client()?;
    let mut out: HashMap<String, ModrinthHashMatch> = HashMap::new();
    let mut raw_ver_sides: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();

    for chunk in hashes.chunks(100) {
        let resp = client
            .post(format!("{MODRINTH_API}/version_files"))
            .json(&json!({
                "hashes": chunk,
                "algorithm": "sha512",
            }))
            .send()
            .await
            .map_err(|e| AppError::Other(format!("反查 Modrinth 模组哈希失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::Other(format!(
                "Modrinth 哈希查询返回异常状态码: {}",
                resp.status()
            )));
        }
        let body: HashMap<String, Value> = resp
            .json()
            .await
            .map_err(|e| AppError::Other(format!("解析 Modrinth 哈希查询响应失败: {e}")))?;

        for (queried_sha512, ver_doc) in body {
            let Some(files) = ver_doc.get("files").and_then(|v| v.as_array()) else {
                continue;
            };
            let matched = files.iter().find(|f| {
                f.get("hashes")
                    .and_then(|h| h.get("sha512"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(&queried_sha512))
            });
            let Some(file_obj) = matched else {
                continue;
            };
            let Some(url) = file_obj.get("url").and_then(|v| v.as_str()) else {
                continue;
            };
            let sha1 = file_obj
                .get("hashes")
                .and_then(|h| h.get("sha1"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let file_size = file_obj.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let project_id = ver_doc
                .get("project_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let raw_client_side = ver_doc
                .get("client_side")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let raw_server_side = ver_doc
                .get("server_side")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let client_side = parse_valid_modrinth_env_side(raw_client_side.as_deref());
            let server_side = parse_valid_modrinth_env_side(raw_server_side.as_deref());
            if !sha1.is_empty() && validate_modpack_download_url(url).is_ok() {
                let sha512_key = queried_sha512.to_ascii_lowercase();
                raw_ver_sides.insert(sha512_key.clone(), (raw_client_side, raw_server_side));
                out.insert(
                    sha512_key,
                    ModrinthHashMatch {
                        download_url: url.to_string(),
                        sha1,
                        sha512: queried_sha512.to_ascii_lowercase(),
                        file_size,
                        project_id,
                        client_side,
                        server_side,
                    },
                );
            }
        }
    }

    // Best-effort batch fetch project-level client_side / server_side requirements
    let mut project_ids: Vec<String> = out
        .values()
        .filter_map(|m| m.project_id.clone())
        .collect();
    project_ids.sort();
    project_ids.dedup();
    if !project_ids.is_empty() {
        let mut sides_by_project: HashMap<String, (Option<String>, Option<String>)> =
            HashMap::new();
        for chunk in project_ids.chunks(100) {
            let Ok(ids_json) = serde_json::to_string(chunk) else {
                continue;
            };
            if let Ok(resp) = client
                .get(format!("{MODRINTH_API}/projects"))
                .query(&[("ids", ids_json)])
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(projects) = resp.json::<Vec<Value>>().await {
                        for proj in projects {
                            let Some(id) = proj.get("id").and_then(|v| v.as_str()) else {
                                continue;
                            };
                            let cs = parse_valid_modrinth_env_side(
                                proj.get("client_side").and_then(|v| v.as_str()),
                            );
                            let ss = parse_valid_modrinth_env_side(
                                proj.get("server_side").and_then(|v| v.as_str()),
                            );
                            sides_by_project.insert(id.to_string(), (cs, ss));
                        }
                    }
                }
            }
        }
        for (hash_key, matched) in out.iter_mut() {
            if let Some(pid) = matched.project_id.as_deref() {
                if let Some((proj_cs, proj_ss)) = sides_by_project.get(pid) {
                    let (ver_cs, ver_ss) = raw_ver_sides
                        .get(hash_key)
                        .map(|(c, s)| (c.as_deref(), s.as_deref()))
                        .unwrap_or((None, None));
                    matched.client_side = merge_modrinth_env_side_opt(ver_cs, proj_cs.as_deref());
                    matched.server_side = merge_modrinth_env_side_opt(ver_ss, proj_ss.as_deref());
                }
            }
        }
    }

    Ok(out)
}

#[derive(Debug, Clone)]
pub struct CurseForgeFingerprintMatch {
    pub project_id: u64,
    pub file_id: u64,
}

/// Batch lookup CurseForge files by normalized MurmurHash2 fingerprint for lightweight CF export.
pub async fn lookup_curseforge_by_fingerprints(
    api_key: &str,
    fingerprints: &[u32],
) -> AppResult<HashMap<u32, CurseForgeFingerprintMatch>> {
    if fingerprints.is_empty() {
        return Ok(HashMap::new());
    }
    let client = build_modpack_api_client()?;
    let mut out = HashMap::new();

    for chunk in fingerprints.chunks(100) {
        let resp = client
            .post(format!("{CURSEFORGE_API}/fingerprints/432"))
            .header("x-api-key", api_key)
            .json(&json!({ "fingerprints": chunk }))
            .send()
            .await
            .map_err(|e| AppError::Other(format!("反查 CurseForge 指纹失败: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::Other(format!(
                "CurseForge 指纹查询返回异常状态码: {}",
                resp.status()
            )));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| AppError::Other(format!("解析 CurseForge 指纹响应失败: {e}")))?;
        if let Some(matches) = body
            .get("data")
            .and_then(|d| d.get("exactMatches"))
            .and_then(|v| v.as_array())
        {
            for m in matches {
                let project_id = m.get("id").and_then(|v| v.as_u64());
                let file_obj = m.get("file");
                let file_id = file_obj.and_then(|f| f.get("id")).and_then(|v| v.as_u64());
                let fp = file_obj
                    .and_then(|f| f.get("fileFingerprint"))
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                if let (Some(pid), Some(fid), Some(fp_val)) = (project_id, file_id, fp) {
                    out.insert(
                        fp_val,
                        CurseForgeFingerprintMatch {
                            project_id: pid,
                            file_id: fid,
                        },
                    );
                }
            }
        }
    }

    Ok(out)
}

#[derive(Debug, Clone)]
pub struct DownloadVerifySpec {
    pub sha512: Option<String>,
    pub sha1: Option<String>,
    pub md5: Option<String>,
    pub expected_size: Option<u64>,
    pub require_zip_magic: bool,
}

/// Download a remote file from candidate URLs with retry, cancellation, trusted-host validation,
/// and strict cryptographic verification.
pub async fn download_remote_file_verified(
    client: &Client,
    urls: &[String],
    dest: &Path,
    spec: &DownloadVerifySpec,
    cancel_flag: &AtomicBool,
) -> AppResult<FileHashes> {
    if urls.is_empty() {
        return Err(AppError::Other("缺少有效的下载地址".into()));
    }
    let mut last_err: Option<AppError> = None;

    for raw_url in urls {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(AppError::Other("用户已取消整合包安装".into()));
        }
        let parsed = match validate_modpack_download_url(raw_url) {
            Ok(u) => u,
            Err(e) => {
                last_err = Some(e);
                continue;
            }
        };

        for attempt in 0..2 {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(AppError::Other("用户已取消整合包安装".into()));
            }
            match download_once(client, parsed.as_str(), dest, spec, cancel_flag).await {
                Ok(hashes) => return Ok(hashes),
                Err(e) => {
                    last_err = Some(e);
                    if attempt == 0 && !cancel_flag.load(Ordering::Relaxed) {
                        let _ = tauri::async_runtime::spawn_blocking(|| {
                            std::thread::sleep(Duration::from_millis(600));
                        })
                        .await;
                    }
                }
            }
        }
    }

    Err(last_err.unwrap_or_else(|| AppError::Other("所有候选下载地址均下载失败".into())))
}

async fn download_once(
    client: &Client,
    url: &str,
    dest: &Path,
    spec: &DownloadVerifySpec,
    cancel_flag: &AtomicBool,
) -> AppResult<FileHashes> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("网络请求失败: {e}")))?;

    if !resp.status().is_success() {
        return Err(AppError::Other(format!(
            "下载服务器返回 HTTP {}",
            resp.status().as_u16()
        )));
    }
    if !trusted_modpack_download_url(resp.url()) {
        return Err(AppError::Other("下载重定向至不受信任的域名".into()));
    }
    if resp
        .headers()
        .get("Content-Type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"))
    {
        return Err(AppError::Other("下载响应返回了 HTML 页面而非文件内容".into()));
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = dest.with_extension(format!("{}.dl.tmp", Uuid::new_v4()));

    let write_res: AppResult<(String, String, String, String, u64)> = async {
        let mut out = File::create(&tmp)?;
        let mut stream = resp.bytes_stream();
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        let mut sha1 = LegacyDigest::new(true);
        let mut md5 = LegacyDigest::new(false);
        let mut total: u64 = 0;

        while let Some(chunk) = stream.next().await {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err(AppError::Other("用户已取消整合包安装".into()));
            }
            let bytes = chunk.map_err(|e| AppError::Other(format!("下载数据流中断: {e}")))?;
            total = total.saturating_add(bytes.len() as u64);
            if total > MAX_PACK_SINGLE_FILE_BYTES {
                return Err(AppError::InvalidInput("下载文件超过 512 MiB 安全上限".into()));
            }
            sha256.update(&bytes);
            sha512.update(&bytes);
            sha1.update(&bytes);
            md5.update(&bytes);
            out.write_all(&bytes)?;
        }
        out.flush()?;
        Ok((
            hex::encode(sha256.finalize()),
            hex::encode(sha512.finalize()),
            sha1.finish(),
            md5.finish(),
            total,
        ))
    }
    .await;

    let (actual_sha256, actual_sha512, actual_sha1, actual_md5, actual_size) = match write_res {
        Ok(tuple) => tuple,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };

    if actual_size == 0 {
        let _ = fs::remove_file(&tmp);
        return Err(AppError::Other("下载文件为空".into()));
    }
    if let Some(exp_size) = spec.expected_size.filter(|&s| s > 0) {
        if actual_size != exp_size {
            let _ = fs::remove_file(&tmp);
            return Err(AppError::Other(format!(
                "文件大小校验不匹配: 期望 {exp_size}，实际 {actual_size}"
            )));
        }
    }
    if let Some(exp) = spec.sha512.as_deref() {
        if !actual_sha512.eq_ignore_ascii_case(exp) {
            let _ = fs::remove_file(&tmp);
            return Err(AppError::Other("文件 SHA-512 校验不匹配".into()));
        }
    }
    if let Some(exp) = spec.sha1.as_deref() {
        if !actual_sha1.eq_ignore_ascii_case(exp) {
            let _ = fs::remove_file(&tmp);
            return Err(AppError::Other("文件 SHA-1 校验不匹配".into()));
        }
    }
    if let Some(exp) = spec.md5.as_deref() {
        if !actual_md5.eq_ignore_ascii_case(exp) {
            let _ = fs::remove_file(&tmp);
            return Err(AppError::Other("文件 MD5 校验不匹配".into()));
        }
    }
    if spec.require_zip_magic {
        let mut magic = [0u8; 4];
        let magic_ok = File::open(&tmp)
            .and_then(|mut f| f.read_exact(&mut magic))
            .is_ok()
            && magic == *b"PK\x03\x04";
        if !magic_ok {
            let _ = fs::remove_file(&tmp);
            return Err(AppError::Other("下载的 JAR/ZIP 文件头无效".into()));
        }
    }

    let murmur2 = match curseforge_murmur2_file(&tmp) {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
    };

    if dest.symlink_metadata().is_ok() {
        let _ = fs::remove_file(dest);
    }
    if let Err(e) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }

    Ok(FileHashes {
        sha256: actual_sha256,
        sha512: actual_sha512,
        sha1: actual_sha1,
        md5: actual_md5,
        curseforge_murmur2: murmur2,
        size: actual_size,
    })
}
