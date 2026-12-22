use super::targets::{real_directory, TaskDir};
use super::versions::version_document;
use super::{
    curseforge_cdn_fallback, market_redirects, scheduled_client, validate_filename,
    validate_modpack_filename, validate_url,
};
use crate::core::modpack::remote::{self, DownloadJob, DownloadVerifySpec};
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{DownloadMarketModpackRequest, ModpackPreview};
use reqwest::Client;
use serde_json::Value;
use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Expected {
    pub(super) size: u64,
    pub(super) sha512: Option<String>,
    pub(super) sha1: Option<String>,
    pub(super) md5: Option<String>,
}
impl Expected {
    fn modrinth(file: &Value) -> AppResult<Self> {
        let sha512 = file["hashes"]["sha512"]
            .as_str()
            .ok_or_else(|| AppError::Other("缺少 SHA-512".into()))?;
        Ok(Self {
            size: file["size"].as_u64().unwrap_or(0),
            sha512: Some(sha512.to_owned()),
            sha1: file["hashes"]["sha1"].as_str().map(str::to_owned),
            ..Self::default()
        })
    }
    fn curseforge(file: &Value) -> AppResult<Self> {
        let mut result = Self {
            size: file["fileLength"].as_u64().unwrap_or(0),
            ..Self::default()
        };
        for hash in file["hashes"].as_array().into_iter().flatten() {
            let dest = match hash["algo"].as_u64() {
                Some(1) => &mut result.sha1,
                Some(2) => &mut result.md5,
                _ => continue,
            };
            *dest = Some(hash["value"].as_str().unwrap_or("").to_owned());
        }
        if result.sha1.is_none() && result.md5.is_none() {
            return Err(AppError::Other("CurseForge 缺少文件校验值".into()));
        }
        Ok(result)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TrustedRepairDownload {
    pub url: String,
    pub file_name: String,
    pub size: u64,
    pub sha512: Option<String>,
    pub sha1: Option<String>,
    pub md5: Option<String>,
}

pub(super) fn parse_modrinth_repair_download(
    doc: &Value,
    expected_sha512: Option<&str>,
) -> AppResult<TrustedRepairDownload> {
    let files = doc["files"]
        .as_array()
        .ok_or_else(|| AppError::NotFound("Modrinth 版本缺少文件列表".into()))?;
    let picked = expected_sha512
        .and_then(|sha| {
            files.iter().find(|f| {
                f["hashes"]["sha512"]
                    .as_str()
                    .is_some_and(|h| h.eq_ignore_ascii_case(sha))
            })
        })
        .or_else(|| files.iter().find(|f| f["primary"].as_bool() == Some(true)))
        .or_else(|| files.first())
        .ok_or_else(|| AppError::NotFound("Modrinth 版本无可下载文件".into()))?;
    let url = picked["url"]
        .as_str()
        .ok_or_else(|| AppError::NotFound("Modrinth 文件缺少下载地址".into()))?;
    let file_name = picked["filename"]
        .as_str()
        .ok_or_else(|| AppError::NotFound("Modrinth 文件缺少文件名".into()))?;
    validate_url(url)?;
    validate_filename(file_name)?;
    let expected = Expected::modrinth(picked)?;
    Ok(TrustedRepairDownload {
        url: url.to_owned(),
        file_name: file_name.to_owned(),
        size: expected.size,
        sha512: expected.sha512,
        sha1: expected.sha1,
        md5: None,
    })
}

pub(super) fn parse_curseforge_repair_download(doc: &Value) -> AppResult<TrustedRepairDownload> {
    let file_name = doc["fileName"]
        .as_str()
        .ok_or_else(|| AppError::NotFound("CurseForge 文件缺少文件名".into()))?;
    let fallback = curseforge_cdn_fallback(doc["id"].as_u64().unwrap_or_default(), file_name);
    let url = doc["downloadUrl"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&fallback);
    validate_url(url)?;
    validate_filename(file_name)?;
    let expected = Expected::curseforge(doc)?;
    Ok(TrustedRepairDownload {
        url: url.to_owned(),
        file_name: file_name.to_owned(),
        size: expected.size,
        sha512: None,
        sha1: expected.sha1,
        md5: expected.md5,
    })
}

/// Resolve an exact upstream release file from Modrinth or CurseForge for CAS blob repair.
/// Enforces trusted HTTPS download host allowlists and filename validation.
pub(crate) async fn resolve_trusted_repair_download(
    client: &Client,
    source: &str,
    project_id: &str,
    version_id: Option<&str>,
    file_id: Option<&str>,
    expected_sha512: Option<&str>,
    cf_api_key: Option<&str>,
) -> AppResult<TrustedRepairDownload> {
    if project_id.trim().is_empty() {
        return Err(AppError::InvalidInput("缺少项目 ID".into()));
    }
    match source {
        "modrinth" => {
            let vid = version_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::InvalidInput("缺少 Modrinth 版本 ID".into()))?;
            let doc = version_document(client, "modrinth", project_id, vid, None).await?;
            parse_modrinth_repair_download(&doc, expected_sha512)
        }
        "curseforge" => {
            let fid = file_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::InvalidInput("缺少 CurseForge 文件 ID".into()))?;
            let clean_key = cf_api_key.map(str::trim).filter(|s| !s.is_empty());
            let doc = version_document(client, "curseforge", project_id, fid, clean_key).await?;
            parse_curseforge_repair_download(&doc)
        }
        _ => Err(AppError::InvalidInput("不受支持的修复来源".into())),
    }
}

// The IPC models do not carry checksums. Bind the URL and filename to the
// upstream version before trusting any bytes returned by its CDN.
pub(super) async fn expected_file(
    client: &Client,
    source: &str,
    pid: &str,
    vid: &str,
    key: Option<&str>,
    (name, url): (&str, &str),
    validate_name: fn(&str) -> AppResult<()>,
) -> AppResult<Expected> {
    validate_url(url)?;
    validate_name(name)?;
    if pid.is_empty() {
        return Err(AppError::InvalidInput("缺少项目 ID".into()));
    }
    let doc = version_document(client, source, pid, vid, key).await?;
    if source == "curseforge" {
        let fallback = curseforge_cdn_fallback(doc["id"].as_u64().unwrap_or_default(), name);
        if doc["fileName"] == name
            && doc["downloadUrl"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&fallback)
                == url
        {
            return Expected::curseforge(&doc);
        }
    } else if let Some(file) = doc["files"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["filename"] == name && f["url"] == url)
    {
        return Expected::modrinth(file);
    }
    Err(AppError::InvalidInput(
        "下载链接或文件名与平台版本不符".into(),
    ))
}

fn format_download_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

pub(super) const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
pub(super) async fn download_to_temp_file(
    job: &DownloadJob,
    url: &str,
    dest: &Path,
    expected: Expected,
    (idx, total): (usize, usize),
) -> AppResult<String> {
    validate_url(url)?;
    if expected.size == 0 || expected.size > MAX_DOWNLOAD {
        return Err(AppError::InvalidInput("文件大小无效或超过 512 MiB".into()));
    }
    let client = remote::scoped_client(&job.scheduler, market_redirects(), false)?;
    let spec = DownloadVerifySpec {
        sha512: expected.sha512,
        sha1: expected.sha1,
        md5: expected.md5,
        expected_size: Some(expected.size),
        require_zip_magic: true,
    };
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let last = std::sync::Mutex::new(Instant::now());
    let report = |size: u64, _| {
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if size == 0 || size == expected.size || last.elapsed() >= Duration::from_millis(120) {
            let pct = (size.saturating_mul(100) / expected.size).min(100) as usize;
            job.task.set_progress(
                (idx - 1) * 100 + pct,
                total * 100,
                format!(
                    "[{idx}/{total}] 正在下载 {name} ({} / {})",
                    format_download_size(size),
                    format_download_size(expected.size)
                ),
                Some("download".into()),
                None,
                None,
            );
            *last = Instant::now();
        }
    };
    let out = remote::scheduled_file(
        job,
        &client,
        vec![url.to_owned()],
        dest,
        &name,
        &spec,
        Some(&report),
    )
    .await?;
    Ok(out.sha256)
}

pub(crate) async fn download_market_modpack(
    job: &DownloadJob,
    db: Arc<Database>,
    storage: Arc<CasStorage>,
    req: DownloadMarketModpackRequest,
    cf_key: Option<&str>,
) -> AppResult<ModpackPreview> {
    let permit = job.permit().await?;
    let client = scheduled_client(&job.scheduler)?;
    let expected = expected_file(
        &client,
        &req.source,
        &req.project_id,
        &req.version_id,
        cf_key,
        (&req.file_name, &req.download_url),
        validate_modpack_filename,
    )
    .await?;
    drop(permit);
    job.task.wait_if_paused().await?;
    storage.ensure_writable()?;
    let root = storage.data_dir().join("tmp_modpacks");
    fs::create_dir_all(&root)?;
    if !real_directory(&root)? {
        return Err(AppError::InvalidInput("整合包缓存目录无效".into()));
    }
    let temp = TaskDir::create(root)?;
    let marker = temp.path.join(".partial");
    File::create_new(&marker)?;
    let path = temp.path.join(&req.file_name);
    download_to_temp_file(job, &req.download_url, &path, expected, (1, 1)).await?;
    job.task.wait_if_paused().await?;
    // Write verified market identity before preview so sync-candidate matching can use (source, project_id).
    // The `.partial` marker stays on disk until commit, so interrupted sessions still sweep this directory.
    fs::write(temp.path.join(".origin.json"), serde_json::to_vec(&req)?)?;
    let preview = tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
        crate::core::modpack::installer::preview_modpack(&db, &storage, &path)
    })
    .await
    .map_err(|err| AppError::Other(format!("预览整合包异常: {err}")))??;
    job.commit().await?;
    fs::remove_file(marker)?;
    // The subsequent install command reads the preview's archive path.
    temp.keep();
    Ok(preview)
}

pub fn cleanup_stale_tmp_modpacks(storage: &CasStorage) {
    let root = storage.data_dir().join("tmp_modpacks");
    if !real_directory(&root).unwrap_or(false) {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        let expired = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(24 * 3600));
        if real_directory(&path).unwrap_or(false) {
            let empty = fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none());
            if expired || empty || path.join(".partial").is_file() {
                let _ = fs::remove_dir_all(path);
            }
        } else if expired && meta.is_file() {
            let _ = fs::remove_file(path);
        }
    }
}
