use crate::core::marketplace::{bypass_proxy, curseforge_cdn_fallback, proxy_for, proxy_settings};
use crate::core::modpack::archive::MAX_PACK_SINGLE_FILE_BYTES;
use crate::core::modpack::hash::{curseforge_murmur2_file, FileHashes};
use crate::core::{
    download_scheduler::{
        DownloadError, DownloadOutcome, DownloadRequest, DownloadScheduler, ExpectedHash,
        ProgressCallback,
    },
    game_launcher::RunningGameRegistry,
    task_manager::{TaskHandle, TaskItemFailure, TaskManager, TaskSpec, TaskStatus},
};
use crate::error::{AppError, AppResult};
use reqwest::{Client, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use std::{future::Future, path::PathBuf, sync::Arc};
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

// Keep domain-specific redirect restrictions even when using a user-configured proxy.
pub(crate) fn scoped_client(
    scheduler: &DownloadScheduler,
    redirects: reqwest::redirect::Policy,
    api: bool,
) -> AppResult<Client> {
    let policy = scheduler.policy();
    policy.validate()?;
    let mut builder = Client::builder()
        .user_agent(crate::core::app_config::HTTP_USER_AGENT)
        .referer(false)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .redirect(redirects);
    builder = if api {
        builder.timeout(Duration::from_secs(45))
    } else {
        builder.gzip(false)
    };
    let builder = crate::core::version_installer::with_download_proxy(builder, &policy)?;
    builder
        .build()
        .map_err(|_| AppError::Other("初始化下载客户端失败".into()))
}

pub(crate) fn build_modpack_download_client(scheduler: &DownloadScheduler) -> AppResult<Client> {
    scoped_client(
        scheduler,
        reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !trusted_modpack_download_url(attempt.url()) {
                attempt.error("不安全的整合包下载重定向")
            } else {
                attempt.follow()
            }
        }),
        false,
    )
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
pub(crate) async fn resolve_curseforge_files(
    job: &DownloadJob,
    api_key: &str,
    items: &[(u64, u64)],
) -> AppResult<HashMap<(u64, u64), ResolvedCurseForgeFile>> {
    if items.is_empty() {
        return Ok(HashMap::new());
    }
    let client = scoped_client(&job.scheduler, reqwest::redirect::Policy::none(), true)?;

    // 1. Batch fetch file metadata via POST /v1/mods/files
    let mut files_by_id: HashMap<u64, Value> = HashMap::new();
    let file_ids: Vec<u64> = items.iter().map(|(_, fid)| *fid).collect();
    for chunk in file_ids.chunks(50) {
        let _permit = job.permit().await?;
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
        let _permit = job.permit().await?;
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
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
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
    env.insert(
        "client".to_string(),
        normalize_modrinth_env_side(client_side),
    );
    env.insert(
        "server".to_string(),
        normalize_modrinth_env_side(server_side),
    );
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
    let mut project_ids: Vec<String> = out.values().filter_map(|m| m.project_id.clone()).collect();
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

/// A command owns one handle, including all fan-out downloads and blocking workers.
pub(crate) struct DownloadJob {
    pub scheduler: Arc<DownloadScheduler>,
    pub task: Arc<TaskHandle>,
    pub games: Arc<RunningGameRegistry>,
    manager: Arc<TaskManager>,
    data: PathBuf,
}

impl DownloadJob {
    pub fn start(
        state: &crate::AppState,
        app: tauri::AppHandle,
        kind: &str,
        title: &str,
        exclusive: Option<&str>,
    ) -> AppResult<Self> {
        let manager = state.task_manager.clone();
        let task = manager.start_task(Some(app), Self::spec(kind, title, exclusive))?;
        let job = Self {
            scheduler: state.download_scheduler.clone(),
            games: state.running_games.clone(),
            task: Arc::new(task),
            manager,
            data: state.storage.data_dir().to_owned(),
        };
        job.persist();
        Ok(job)
    }

    fn spec(kind: &str, title: &str, exclusive: Option<&str>) -> TaskSpec {
        TaskSpec {
            kind: kind.into(),
            title: title.into(),
            label: title.into(),
            total: 100,
            exclusive_key: exclusive.map(str::to_owned),
            cancellable: true,
            pausable: true,
            initial_status: TaskStatus::Running,
        }
    }

    #[cfg(test)]
    pub fn test(data: &Path) -> Self {
        let manager = Arc::new(TaskManager::new());
        let task = manager
            .start_task(None, Self::spec("test", "test", Some("test")))
            .unwrap();
        Self {
            scheduler: Arc::new(DownloadScheduler::new(Default::default())),
            games: Default::default(),
            task: Arc::new(task),
            manager,
            data: data.into(),
        }
    }

    #[cfg(test)]
    pub fn test_with_loopback(data: &Path) -> Self {
        let mut job = Self::test(data);
        job.scheduler =
            Arc::new(DownloadScheduler::new(Default::default()).with_allow_http_loopback(true));
        job
    }

    #[cfg(test)]
    pub fn cancel_for_test(&self) {
        self.manager.cancel_task(self.task.task_id()).unwrap();
    }

    fn persist(&self) {
        if let Err(e) = self
            .manager
            .save_resumable_state(&self.data.join("tasks_state.json"))
        {
            eprintln!("保存任务状态失败：{e}");
        }
    }

    pub fn finish<T>(&self, result: AppResult<T>) -> AppResult<T> {
        let result = if self.task.is_cancelled() {
            Err(AppError::Cancelled("任务已取消".into()))
        } else {
            result
        };
        let failed = self.manager.list_failed_items(Some(self.task.task_id()));
        if let Err(err) = &result {
            if failed.is_empty() && !matches!(err, AppError::Cancelled(_)) {
                let dto = err.to_dto();
                self.failure(&dto.message);
            }
        }
        if result.is_ok() {
            if let Some(snapshot) = self.manager.get_task(self.task.task_id()) {
                let total = snapshot.total.max(1);
                self.task.set_progress(
                    total,
                    total,
                    snapshot.label,
                    snapshot.stage,
                    snapshot.detail,
                    None,
                );
            }
        }
        self.task.finish_result(
            &result,
            if failed.is_empty() {
                "已完成"
            } else {
                "已完成，部分项目失败"
            },
        );
        self.persist();
        result
    }

    pub fn failure(&self, label: &str) {
        if self.task.is_cancelled() {
            return;
        }
        if self
            .manager
            .list_failed_items(Some(self.task.task_id()))
            .iter()
            .any(|(_, f)| {
                label == f.label
                    || label
                        .strip_prefix(&f.label)
                        .is_some_and(|tail| tail.starts_with(" ("))
            })
        {
            return;
        }
        self.task.record_failed_item(TaskItemFailure {
            id: Uuid::new_v4().to_string(),
            label: label.into(),
            url: None,
            dest_path: None,
            expected_size: None,
            expected_sha256: None,
            expected_sha512: None,
            expected_sha1: None,
            expected_md5: None,
            error_code: "ITEM_FAILED".into(),
            error_message: label.into(),
            retryable: false,
            attempts: 1,
        });
    }

    pub async fn permit(&self) -> AppResult<crate::core::download_scheduler::SchedulerPermit> {
        self.task.wait_if_paused().await?;
        Ok(self
            .scheduler
            .acquire_permit_cancellable(&self.task.cancel_flag())
            .await?)
    }

    pub async fn commit(&self) -> AppResult<()> {
        loop {
            self.task.wait_if_paused().await?;
            match self.task.try_set_status(TaskStatus::Committing, None) {
                // A pause may have won the registry lock after wait_if_paused.
                Err(AppError::InvalidInput(_)) if self.task.is_paused() => continue,
                Err(_) if self.task.is_cancelled() => {
                    return Err(AppError::Cancelled("任务已取消".into()))
                }
                result => return result,
            }
        }
    }
}

impl DownloadVerifySpec {
    fn primary(&self) -> Option<ExpectedHash> {
        self.sha512
            .clone()
            .map(ExpectedHash::Sha512)
            .or_else(|| self.sha1.clone().map(ExpectedHash::Sha1))
            .or_else(|| self.md5.clone().map(ExpectedHash::Md5))
    }

    fn verify(&self, out: &DownloadOutcome) -> Result<(), DownloadError> {
        if out.bytes_written == 0
            || out.bytes_written > MAX_PACK_SINGLE_FILE_BYTES
            || self
                .expected_size
                .filter(|&s| s > 0)
                .is_some_and(|s| s != out.bytes_written)
        {
            return Err(DownloadError::hash_mismatch("文件大小校验失败"));
        }
        for (name, expected, actual) in [
            ("SHA-512", &self.sha512, &out.sha512),
            ("SHA-1", &self.sha1, &out.sha1),
            ("MD5", &self.md5, &out.md5),
        ] {
            if expected
                .as_ref()
                .is_some_and(|h| !h.eq_ignore_ascii_case(actual))
            {
                return Err(DownloadError::hash_mismatch(format!(
                    "文件 {name} 校验不匹配"
                )));
            }
        }
        let mut file =
            File::open(&out.dest_path).map_err(|e| DownloadError::disk_io(e.to_string()))?;
        if self.require_zip_magic {
            let mut magic = [0; 4];
            if file.read_exact(&mut magic).is_err()
                || magic != *b"PK\x03\x04"
                || !zip::ZipArchive::new(file).is_ok_and(|z| !z.is_empty())
            {
                return Err(DownloadError::hash_mismatch("下载的 JAR/ZIP 无效或为空"));
            }
        } else {
            let mut prefix = [0; 512];
            let n = file
                .read(&mut prefix)
                .map_err(|e| DownloadError::disk_io(e.to_string()))?;
            let prefix = String::from_utf8_lossy(&prefix[..n]).to_ascii_lowercase();
            if prefix.trim_start().starts_with("<html")
                || prefix.trim_start().starts_with("<!doctype html")
            {
                return Err(DownloadError::hash_mismatch("下载返回了 HTML 页面"));
            }
        }
        Ok(())
    }
}

/// The scheduler locks the transfer itself. Serialize handoff too, since two
/// independent jobs can resume the same URL into different staging directories.
pub(crate) async fn scheduled_file(
    job: &DownloadJob,
    client: &Client,
    urls: Vec<String>,
    dest: &Path,
    label: &str,
    spec: &DownloadVerifySpec,
    progress: Option<&ProgressCallback<'_>>,
) -> AppResult<DownloadOutcome> {
    job.task.wait_if_paused().await?;
    let mut urls = urls.into_iter();
    let url = urls
        .next()
        .ok_or_else(|| AppError::InvalidInput("缺少可信下载地址".into()))?;
    let expected_size = spec.expected_size.filter(|&n| n > 0);
    if expected_size.is_some_and(|n| n > MAX_PACK_SINGLE_FILE_BYTES) {
        return Err(AppError::InvalidInput(
            "下载文件超过 512 MiB 安全上限".into(),
        ));
    }
    let mut key = hex::encode(Sha256::digest(serde_json::to_vec(&(
        &url,
        expected_size,
        &spec.sha512,
        &spec.sha1,
        &spec.md5,
        spec.require_zip_magic,
    ))?));
    use crate::core::version_scanner::safe_join_under;
    use futures_util::FutureExt;
    // Never wait behind a paused job that happens to use the same URL.
    let lease_path = safe_join_under(&job.data, &format!("downloads/{key}.handoff"))?;
    let _handoff = job
        .scheduler
        .acquire_target_lock(&lease_path)
        .now_or_never();
    if _handoff.is_none() {
        key = Uuid::new_v4().to_string();
    }
    let cache = safe_join_under(&job.data, &format!("downloads/{key}"))?;
    for suffix in [".part", ".part.meta"] {
        safe_join_under(&job.data, &format!("downloads/{key}{suffix}"))?;
    }
    let request = DownloadRequest {
        id: format!("{}-{key}", job.task.task_id()),
        url,
        dest_path: cache.clone(),
        label: label.into(),
        expected_size,
        expected_hash: spec.primary(),
        verify_zip: spec.require_zip_magic,
        headers: vec![],
        mirror_urls: urls.collect(),
    };
    let pause = job.task.pause_flag();
    // Unknown-length files must not cancel sibling downloads on overflow.
    let cancel = if expected_size.is_some() {
        job.task.cancel_flag()
    } else {
        Arc::new(AtomicBool::new(false))
    };
    let overflow = AtomicBool::new(false);
    let report = |n, total: Option<u64>| {
        if expected_size.is_none()
            && (n > MAX_PACK_SINGLE_FILE_BYTES
                || total.is_some_and(|v| v > MAX_PACK_SINGLE_FILE_BYTES))
        {
            overflow.store(true, Ordering::Release);
            cancel.store(true, Ordering::Release);
        } else if let Some(cb) = progress {
            cb(n, total);
        }
    };
    let mut transfer = std::pin::pin!(job.scheduler.download_with_pause(
        client,
        request.clone(),
        &cancel,
        Some(&pause),
        Some(&report)
    ));
    let result = std::future::poll_fn(|cx| {
        if expected_size.is_none() && job.task.is_cancelled() {
            cancel.store(true, Ordering::Release);
        }
        transfer.as_mut().poll(cx)
    })
    .await;
    let result = if overflow.load(Ordering::Acquire) {
        for suffix in [".part", ".part.meta"] {
            let _ = fs::remove_file(cache.with_file_name(format!("{key}{suffix}")));
        }
        Err(DownloadError::hash_mismatch(
            "下载文件超过 512 MiB 安全上限",
        ))
    } else {
        result.and_then(|out| {
            spec.verify(&out)?;
            Ok(out)
        })
    };
    let queue = job.scheduler.failed_queue();
    if job.task.is_cancelled() {
        queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&request.id);
        let _ = fs::remove_file(&cache);
        return Err(AppError::Cancelled("下载已取消".into()));
    }
    let mut out = match result {
        Ok(out) => out,
        Err(e) => {
            let _ = fs::remove_file(&cache);
            let attempts = {
                let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                let attempts = q
                    .list()
                    .iter()
                    .find(|r| r.id == request.id)
                    .map_or(1, |r| r.attempts);
                q.record_failure(&request, &e, attempts);
                attempts
            };
            job.task.record_failed_item(TaskItemFailure {
                id: request.id,
                label: label.into(),
                url: Some(request.url),
                dest_path: Some(cache.to_string_lossy().into_owned()),
                expected_size,
                expected_sha256: None,
                expected_sha512: spec.sha512.clone(),
                expected_sha1: spec.sha1.clone(),
                expected_md5: spec.md5.clone(),
                error_code: e.kind.as_str().into(),
                error_message: e.message.clone(),
                retryable: e.retryable,
                attempts,
            });
            job.persist();
            return Err(e.into());
        }
    };
    if job
        .manager
        .list_failed_items(Some(job.task.task_id()))
        .iter()
        .any(|(_, f)| f.id == request.id)
    {
        job.manager
            .remove_failed_item(job.task.task_id(), &request.id)?;
        job.persist();
    }
    // Destinations are private staging paths. A cross-volume copy must not
    // clobber an existing path, even if the caller supplied a stale name.
    let copied = (|| -> AppResult<()> {
        let mut file = File::create_new(dest)?;
        let mut input = File::open(&cache)?;
        let mut digest = Sha256::new();
        let mut buf = [0; 65536];
        let mut written = 0;
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > out.bytes_written {
                return Err(AppError::Other("下载文件已变化".into()));
            }
            digest.update(&buf[..n]);
            std::io::Write::write_all(&mut file, &buf[..n])?;
        }
        if hex::encode(digest.finalize()) != out.sha256 {
            return Err(AppError::Other("下载文件已变化".into()));
        }
        Ok(())
    })();
    let _ = fs::remove_file(&cache);
    copied?;
    out.dest_path = dest.into();
    Ok(out)
}

pub(crate) async fn download_remote_file_verified(
    job: &DownloadJob,
    client: &Client,
    urls: &[String],
    dest: &Path,
    label: &str,
    spec: &DownloadVerifySpec,
) -> AppResult<FileHashes> {
    let urls = urls
        .iter()
        .filter_map(|raw| validate_modpack_download_url(raw).ok().map(String::from))
        .collect();
    let out = match scheduled_file(job, client, urls, dest, label, spec, None).await {
        Ok(out) => out,
        Err(err) => {
            if !job
                .manager
                .list_failed_items(Some(job.task.task_id()))
                .iter()
                .any(|(_, item)| item.label == label)
            {
                job.failure(label);
            }
            return Err(err);
        }
    };
    Ok(FileHashes {
        sha256: out.sha256,
        sha512: out.sha512,
        sha1: out.sha1,
        md5: out.md5,
        curseforge_murmur2: curseforge_murmur2_file(dest)?,
        size: out.bytes_written,
    })
}

#[cfg(test)]
mod scheduled_tests {
    use super::*;
    use crate::core::download_scheduler::{DownloadPolicy, ProxyMode};
    use std::io::{BufRead, BufReader, Cursor, Write};
    use std::net::TcpListener;
    use tauri::async_runtime::block_on;

    fn archive() -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "modrinth.index.json",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.write_all(b"{}").unwrap();
        writer.finish().unwrap().into_inner()
    }

    fn job(dir: &Path) -> DownloadJob {
        let mut job = DownloadJob::test(dir);
        job.scheduler = Arc::new(
            DownloadScheduler::new(DownloadPolicy {
                max_retries: 0,
                proxy_mode: ProxyMode::Direct,
                ..Default::default()
            })
            .with_allow_http_loopback(true),
        );
        job
    }

    fn spec(bytes: &[u8]) -> DownloadVerifySpec {
        let mut sha1 = crate::core::download_scheduler::Sha1Hasher::new();
        sha1.update(bytes);
        let mut md5 = crate::core::download_scheduler::Md5Hasher::new();
        md5.update(bytes);
        DownloadVerifySpec {
            sha512: Some(hex::encode(sha2::Sha512::digest(bytes))),
            sha1: Some(hex::encode(sha1.finalize())),
            md5: Some(hex::encode(md5.finalize())),
            expected_size: Some(bytes.len() as u64),
            require_zip_magic: true,
        }
    }

    // Only this test helper bypasses the HTTPS origin checks at the call sites.
    fn server(bytes: Vec<u8>, interrupt: bool) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/pack", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let len = bytes.len();
            for i in 0..=usize::from(interrupt) {
                let (mut conn, _) = listener.accept().unwrap();
                let headers = BufReader::new(&conn)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|l| !l.is_empty())
                    .collect::<Vec<_>>();
                let half = len / 2;
                let (status, body, size) = if i == 1 {
                    assert!(headers
                        .iter()
                        .any(|h| h.to_ascii_lowercase() == format!("range: bytes={half}-")));
                    (
                        format!(
                            "206 Partial Content\r\nContent-Range: bytes {half}-{}/{len}",
                            len - 1
                        ),
                        &bytes[half..],
                        len - half,
                    )
                } else {
                    (
                        "200 OK".into(),
                        &bytes[..if interrupt { half } else { len }],
                        len,
                    )
                };
                write!(conn,"HTTP/1.1 {status}\r\nContent-Length: {size}\r\nETag: \"pack1\"\r\nConnection: close\r\n\r\n").unwrap();
                conn.write_all(body).unwrap();
            }
        });
        (url, thread)
    }

    #[test]
    fn interrupted_archive_resumes_into_new_staging_path_and_verifies_all_digests() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(dir.path());
        let bytes = archive();
        let spec = spec(&bytes);
        let (url, thread) = server(bytes.clone(), true);
        let client = job.scheduler.build_client("test").unwrap();
        let fetch = |name: &str| {
            block_on(scheduled_file(
                &job,
                &client,
                vec![url.clone()],
                &dir.path().join(name),
                "pack.zip",
                &spec,
                None,
            ))
        };
        assert!(fetch("first").is_err());
        assert!(!dir.path().join("first").exists());
        let out = fetch("second").unwrap();
        thread.join().unwrap();
        assert_eq!(out.resumed_from, bytes.len() as u64 / 2);
        assert_eq!(fs::read(&out.dest_path).unwrap(), bytes);
        assert_eq!(out.sha256, hex::encode(Sha256::digest(&bytes)));
        assert!(job.scheduler.failed_queue().lock().unwrap().is_empty());
        assert!(job
            .manager
            .list_failed_items(Some(job.task.task_id()))
            .is_empty());
        for i in 0..4 {
            let mut invalid = spec.clone();
            match i {
                0 => invalid.sha512 = Some("0".repeat(128)),
                1 => invalid.sha1 = Some("0".repeat(40)),
                2 => invalid.md5 = Some("0".repeat(32)),
                _ => invalid.expected_size = Some(1),
            }
            assert!(invalid.verify(&out).is_err());
        }
        fs::write(&out.dest_path, b"PK\x03\x04invalid").unwrap();
        assert!(spec.verify(&out).is_err());
    }

    #[test]
    fn cancellation_during_stream_never_publishes_or_queues_failure() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(dir.path());
        let bytes = archive();
        let spec = spec(&bytes);
        let (url, thread) = server(bytes, false);
        let dest = dir.path().join("dest");
        let client = job.scheduler.build_client("test").unwrap();
        let cancel = |n, _| {
            if n > 0 && !job.task.is_cancelled() {
                job.cancel_for_test();
            }
        };
        let result = block_on(scheduled_file(
            &job,
            &client,
            vec![url],
            &dest,
            "pack.zip",
            &spec,
            Some(&cancel),
        ));
        thread.join().unwrap();
        assert!(matches!(result, Err(AppError::Cancelled(_))));
        assert!(!dest.exists());
        assert!(job.scheduler.failed_queue().lock().unwrap().is_empty());
        assert!(job.manager.list_failed_items(None).is_empty());
    }

    #[test]
    fn secondary_digest_failure_is_queued_and_persisted_without_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let job = job(dir.path());
        let client = job.scheduler.build_client("test").unwrap();
        let bytes = archive();
        let mut spec = spec(&bytes);
        spec.md5 = Some("0".repeat(32));
        let (url, thread) = server(bytes, false);
        let path = dir.path().join("dest");
        let res = block_on(scheduled_file(
            &job,
            &client,
            vec![url],
            &path,
            "pack.zip",
            &spec,
            None,
        ));
        thread.join().unwrap();
        assert!(job.finish(res).is_err());
        assert!(!path.exists());
        let records = job.scheduler.failed_queue().lock().unwrap().list();
        assert_eq!(records.len(), 1);
        let restored = TaskManager::new();
        assert_eq!(
            restored
                .load_resumable_state(&dir.path().join("tasks_state.json"), 3600)
                .unwrap(),
            1
        );
        let task = restored.get_task(job.task.task_id()).unwrap();
        assert_eq!(task.failed_items.len(), 1);
        let failure = &task.failed_items[0];
        assert_eq!(failure.id, records[0].id);
        assert_eq!(failure.expected_md5, spec.md5);
        assert_eq!(failure.expected_sha1, spec.sha1);
        assert_eq!(failure.expected_sha512, spec.sha512);
    }

    #[test]
    fn pause_and_both_cancel_paths_prevent_commit() {
        use futures_util::FutureExt;
        let dir = tempfile::tempdir().unwrap();
        for legacy in [false, true] {
            let job = job(dir.path());
            let id = job.task.task_id();
            Uuid::parse_str(id).unwrap();
            job.manager.pause_task(id).unwrap();
            assert!(job.commit().now_or_never().is_none());
            if legacy {
                assert!(job.manager.cancel_by_exclusive_key("test").unwrap());
            } else {
                job.manager.cancel_task(id).unwrap();
            }
            assert!(matches!(
                block_on(job.commit()),
                Err(AppError::Cancelled(_))
            ));
        }
        let job = job(dir.path());
        let id = job.task.task_id();
        job.manager.pause_task(id).unwrap();
        job.manager.resume_task(id).unwrap();
        block_on(job.commit()).unwrap();
        assert!(job.manager.cancel_task(id).is_err());
    }
}
