use crate::core::download_scheduler::{DownloadRequest, DownloadScheduler, ExpectedHash};
use crate::core::env_detector::{
    detect_java_runtimes_with_managed, display_path, probe_java_executable,
    resolve_default_java_path, resolve_managed_path, store_default_java_path,
    to_stored_managed_path,
};
use crate::core::game_launcher::RunningGameRegistry;
use crate::core::java_config::{
    adoptium_latest_assets_url, candidate_arches_for_host, find_java_version_spec,
    managed_subdir_name, mc_hint_for_java, normalize_adoptium_arch_label, tuna_windows_dir_url,
    validate_image_type, validate_major_version, DEFAULT_RUNTIMES_SUBDIR, HTTP_USER_AGENT,
    JAVA_VENDOR_ADOPTIUM, MANAGED_JAVA_MARKER, MANAGED_JAVA_SOURCE, METADATA_CONNECT_TIMEOUT,
    METADATA_REQUEST_TIMEOUT, MIRROR_BMCLAPI, PROGRESS_THROTTLE_MS, SETTING_DEFAULT_JAVA_PATH,
    SETTING_JAVA_INSTALL_DIR, SOURCE_LABEL_ADOPTIUM, SOURCE_LABEL_TUNA, SUPPORTED_JAVA_SPECS,
    TASK_INSTALL_JAVA,
};
use crate::core::platform_capabilities;
use crate::core::version_installer::{with_download_proxy, DownloadContext, StagingDir};
use crate::core::version_scanner::safe_join_under;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    InstallJavaRequest, InstallJavaResult, JavaRuntime, ManagedJavaRecord, ProgressEvent,
    RemoteJavaRelease,
};
use chrono::Utc;
use futures_util::stream::{self, StreamExt};
use reqwest::Client;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use zip::ZipArchive;

const JAVA_BIN: &str = if cfg!(windows) { "java.exe" } else { "java" };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JavaSourceKind {
    Tuna,
    Adoptium,
}

fn source_order_for_mirror(mirror: &str) -> [JavaSourceKind; 2] {
    if mirror == MIRROR_BMCLAPI {
        [JavaSourceKind::Tuna, JavaSourceKind::Adoptium]
    } else {
        [JavaSourceKind::Adoptium, JavaSourceKind::Tuna]
    }
}

fn build_metadata_client(scheduler: &DownloadScheduler) -> AppResult<Client> {
    let builder = Client::builder()
        .user_agent(HTTP_USER_AGENT)
        .https_only(true)
        .connect_timeout(METADATA_CONNECT_TIMEOUT)
        .timeout(METADATA_REQUEST_TIMEOUT);
    with_download_proxy(builder, &scheduler.policy())?
        .build()
        .map_err(|e| AppError::Other(format!("初始化 Java 元数据客户端失败: {e}")))
}

pub fn default_java_install_root(data_dir: &Path) -> PathBuf {
    data_dir.join(DEFAULT_RUNTIMES_SUBDIR)
}

pub fn effective_java_install_root(
    db: &Database,
    data_dir: &Path,
    override_dir: Option<&str>,
) -> AppResult<PathBuf> {
    let chosen = override_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            db.get_setting(SETTING_JAVA_INSTALL_DIR)
                .ok()
                .flatten()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| default_java_install_root(data_dir));

    if !chosen.is_absolute() {
        return Err(AppError::InvalidInput(format!(
            "Java 安装目录必须是绝对路径：{}",
            chosen.display()
        )));
    }
    Ok(chosen)
}

pub fn ensure_writable_install_root(root: &Path) -> AppResult<()> {
    if !root.is_absolute() {
        return Err(AppError::InvalidInput(format!(
            "Java 安装目录必须是绝对路径：{}",
            root.display()
        )));
    }
    if root.exists() && !root.is_dir() {
        return Err(AppError::InvalidInput(format!(
            "所选 Java 安装路径不是文件夹：{}",
            root.display()
        )));
    }
    fs::create_dir_all(root)?;
    let probe = root.join(format!(".craftshelf_java_probe_{}.tmp", Uuid::new_v4()));
    fs::write(&probe, b"ok").map_err(|e| {
        AppError::InvalidInput(format!("Java 安装目录不可写（{}）：{e}", root.display()))
    })?;
    let _ = fs::remove_file(&probe);
    Ok(())
}

pub fn is_valid_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn parse_sha256_txt(raw: &str) -> AppResult<String> {
    let token = raw
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if is_valid_sha256(&token) {
        Ok(token)
    } else {
        Err(AppError::InvalidInput(
            "镜像提供的 SHA-256 校验文件格式无效".into(),
        ))
    }
}

fn numeric_version_key(stem: &str) -> Vec<u64> {
    let mut nums = Vec::new();
    let mut cur: Option<u64> = None;
    for b in stem.bytes() {
        if b.is_ascii_digit() {
            let d = (b - b'0') as u64;
            cur = Some(cur.unwrap_or(0).saturating_mul(10).saturating_add(d));
        } else if let Some(n) = cur.take() {
            nums.push(n);
        }
    }
    if let Some(n) = cur {
        nums.push(n);
    }
    nums
}

fn tuna_version_sort_key(major: u32, stem: &str) -> Vec<u64> {
    if major == 8 {
        return numeric_version_key(stem);
    }
    let (ver_part, build_part) = stem.rsplit_once('_').unwrap_or((stem, ""));
    let mut parts = numeric_version_key(ver_part);
    while parts.len() < 4 {
        parts.push(0);
    }
    parts.extend(numeric_version_key(build_part));
    parts
}
fn format_version_from_stem(major: u32, stem: &str) -> String {
    if major == 8 {
        if let Some((left, right)) = stem.split_once('b') {
            if !left.ends_with('-') && right.bytes().all(|b| b.is_ascii_digit()) {
                return format!("{left}-b{right}");
            }
        }
        return stem.to_string();
    }
    if let Some((ver, build)) = stem.rsplit_once('_') {
        format!("{ver}+{build}")
    } else {
        stem.to_string()
    }
}

fn extract_hrefs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = html.as_bytes();
    let lower = html.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(idx) = lower[pos..].find("href=") {
        let start = pos + idx + 5;
        if start >= bytes.len() {
            break;
        }
        let quote = bytes[start];
        if quote == b'"' || quote == b'\'' {
            let val_start = start + 1;
            if let Some(rel_end) = html[val_start..].find(quote as char) {
                out.push(html[val_start..val_start + rel_end].to_string());
                pos = val_start + rel_end + 1;
                continue;
            }
        }
        pos = start;
    }
    out
}

/// Parse Tsinghua TUNA Adoptium directory HTML listing to find the latest `.zip` filename and display version.
pub fn parse_tuna_directory_html(
    html: &str,
    major: u32,
    image_type: &str,
    api_arch: &str,
) -> Option<(String, String)> {
    let prefix = format!("openjdk{major}u-{image_type}_{api_arch}_windows_hotspot_");
    let mut best: Option<(Vec<u64>, String, String)> = None;

    for raw_href in extract_hrefs(html) {
        let cleaned = raw_href
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .replace("%2B", "+")
            .replace("%2b", "+");
        let lower = cleaned.to_ascii_lowercase();
        if !lower.starts_with(&prefix) || !lower.ends_with(".zip") {
            continue;
        }
        let stem = &cleaned[prefix.len()..cleaned.len() - 4];
        if stem.is_empty() {
            continue;
        }
        let key = tuna_version_sort_key(major, stem);
        let display_ver = format_version_from_stem(major, stem);
        let replace = match &best {
            None => true,
            Some((best_key, best_name, _)) => (&key, &cleaned) > (best_key, best_name),
        };
        if replace {
            best = Some((key, cleaned, display_ver));
        }
    }

    best.map(|(_, fname, ver)| (fname, ver))
}

/// Parse Eclipse Adoptium API v3 `/assets/latest/...` JSON response into a verified `RemoteJavaRelease`.
pub fn parse_adoptium_assets_json(
    body: &serde_json::Value,
    major: u32,
    image_type: &str,
    api_arch: &str,
) -> AppResult<RemoteJavaRelease> {
    let items: Vec<&serde_json::Value> = match body {
        serde_json::Value::Array(arr) => arr.iter().collect(),
        obj @ serde_json::Value::Object(_) => vec![obj],
        _ => Vec::new(),
    };

    for item in items {
        let pkg = &item["binary"]["package"];
        let name = pkg["name"].as_str().unwrap_or("").trim();
        let link = pkg["link"].as_str().unwrap_or("").trim();
        let checksum = pkg["checksum"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !name.to_ascii_lowercase().ends_with(".zip") || link.is_empty() {
            continue;
        }
        if !is_valid_sha256(&checksum) {
            return Err(AppError::InvalidInput(format!(
                "Adoptium 返回的 Java {major} 缺少合法 SHA-256 校验值"
            )));
        }
        let full_version = item["version"]["openjdk_version"]
            .as_str()
            .or_else(|| item["release_name"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("latest")
            .to_string();
        let file_size = pkg["size"].as_u64();
        let arch = normalize_adoptium_arch_label(
            item["binary"]["architecture"].as_str().unwrap_or(api_arch),
        )
        .to_string();
        let recommended = find_java_version_spec(major)
            .map(|s| s.recommended)
            .unwrap_or(false);

        return Ok(RemoteJavaRelease {
            major_version: major,
            full_version,
            image_type: image_type.to_string(),
            arch,
            vendor: JAVA_VENDOR_ADOPTIUM.to_string(),
            file_name: name.to_string(),
            download_url: link.to_string(),
            fallback_urls: Vec::new(),
            sha256: checksum,
            file_size,
            source_label: SOURCE_LABEL_ADOPTIUM.to_string(),
            mc_hint: mc_hint_for_java(major).to_string(),
            recommended,
        });
    }

    Err(AppError::NotFound(format!(
        "Adoptium 未找到 Java {major} ({image_type}/{api_arch}) 的 Windows ZIP 包"
    )))
}

async fn resolve_from_tuna(
    client: &Client,
    major: u32,
    image_type: &str,
    api_arch: &str,
    cancel_flag: &AtomicBool,
) -> AppResult<RemoteJavaRelease> {
    check_cancelled(cancel_flag)?;
    let dir_url = tuna_windows_dir_url(major, image_type, api_arch);
    let resp = client
        .get(&dir_url)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("访问 {SOURCE_LABEL_TUNA} 失败: {e}")))?;
    check_cancelled(cancel_flag)?;
    if !resp.status().is_success() {
        return Err(AppError::Other(format!(
            "{SOURCE_LABEL_TUNA} 返回状态码 {}",
            resp.status()
        )));
    }
    let html = resp
        .text()
        .await
        .map_err(|e| AppError::Other(format!("读取 {SOURCE_LABEL_TUNA} 目录索引失败: {e}")))?;
    check_cancelled(cancel_flag)?;
    let (file_name, full_version) = parse_tuna_directory_html(&html, major, image_type, api_arch)
        .ok_or_else(|| {
        AppError::NotFound(format!(
            "{SOURCE_LABEL_TUNA} 未收录 Java {major} ({image_type}/{api_arch}) ZIP 包"
        ))
    })?;

    let download_url = format!("{dir_url}{file_name}");
    let sha_url = format!("{download_url}.sha256.txt");
    check_cancelled(cancel_flag)?;
    let sha_resp = client
        .get(&sha_url)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("获取 {SOURCE_LABEL_TUNA} SHA-256 失败: {e}")))?;
    check_cancelled(cancel_flag)?;
    if !sha_resp.status().is_success() {
        return Err(AppError::Other(format!(
            "{SOURCE_LABEL_TUNA} 缺少校验文件 ({})",
            sha_resp.status()
        )));
    }
    let sha_raw = sha_resp
        .text()
        .await
        .map_err(|e| AppError::Other(format!("读取 {SOURCE_LABEL_TUNA} SHA-256 失败: {e}")))?;
    let sha256 = parse_sha256_txt(&sha_raw)?;

    check_cancelled(cancel_flag)?;
    let file_size = match client.head(&download_url).send().await {
        Ok(h) if h.status().is_success() => h
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok()),
        _ => None,
    };

    let recommended = find_java_version_spec(major)
        .map(|s| s.recommended)
        .unwrap_or(false);

    Ok(RemoteJavaRelease {
        major_version: major,
        full_version,
        image_type: image_type.to_string(),
        arch: normalize_adoptium_arch_label(api_arch).to_string(),
        vendor: JAVA_VENDOR_ADOPTIUM.to_string(),
        file_name,
        download_url,
        fallback_urls: Vec::new(),
        sha256,
        file_size,
        source_label: SOURCE_LABEL_TUNA.to_string(),
        mc_hint: mc_hint_for_java(major).to_string(),
        recommended,
    })
}

async fn resolve_from_adoptium_api(
    client: &Client,
    major: u32,
    image_type: &str,
    api_arch: &str,
    cancel_flag: &AtomicBool,
) -> AppResult<RemoteJavaRelease> {
    check_cancelled(cancel_flag)?;
    let url = adoptium_latest_assets_url(major, image_type, api_arch);
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("访问 {SOURCE_LABEL_ADOPTIUM} 失败: {e}")))?;
    check_cancelled(cancel_flag)?;
    if !resp.status().is_success() {
        return Err(AppError::Other(format!(
            "{SOURCE_LABEL_ADOPTIUM} 返回状态码 {}",
            resp.status()
        )));
    }
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| AppError::Other(format!("解析 {SOURCE_LABEL_ADOPTIUM} 响应失败: {e}")))?;
    check_cancelled(cancel_flag)?;
    parse_adoptium_assets_json(&body, major, image_type, api_arch)
}

async fn resolve_from_source(
    client: &Client,
    source: JavaSourceKind,
    major: u32,
    image_type: &str,
    cancel_flag: &AtomicBool,
) -> AppResult<RemoteJavaRelease> {
    let arches = candidate_arches_for_host(std::env::consts::ARCH, major);
    let mut last_err = None;
    for api_arch in arches {
        check_cancelled(cancel_flag)?;
        let res = match source {
            JavaSourceKind::Tuna => {
                resolve_from_tuna(client, major, image_type, api_arch, cancel_flag).await
            }
            JavaSourceKind::Adoptium => {
                resolve_from_adoptium_api(client, major, image_type, api_arch, cancel_flag).await
            }
        };
        match res {
            Ok(rel) => return Ok(rel),
            Err(e @ AppError::Cancelled(_)) => return Err(e),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        AppError::NotFound(format!("未找到可用的 Java {major} ({image_type}) 下载包"))
    }))
}

pub async fn fetch_remote_java_releases(
    mirror: &str,
    image_type: &str,
    scheduler: &DownloadScheduler,
) -> AppResult<Vec<RemoteJavaRelease>> {
    platform_capabilities::ensure_java_auto_install_supported()?;
    let img = validate_image_type(image_type)?;
    let client = build_metadata_client(scheduler)?;
    let order = source_order_for_mirror(mirror);

    let majors: Vec<(usize, u32)> = SUPPORTED_JAVA_SPECS
        .iter()
        .enumerate()
        .map(|(idx, spec)| (idx, spec.major))
        .collect();
    let img_owned = img.to_string();

    let no_cancel = Arc::new(AtomicBool::new(false));
    let results: Vec<(usize, Result<RemoteJavaRelease, String>)> = stream::iter(majors)
        .map(|(idx, major)| {
            let client = client.clone();
            let img_owned = img_owned.clone();
            let no_cancel = no_cancel.clone();
            async move {
                let _permit = scheduler.acquire_permit().await;
                let mut errs = Vec::new();
                for src in order {
                    match resolve_from_source(&client, src, major, &img_owned, &no_cancel).await {
                        Ok(rel) => return (idx, Ok(rel)),
                        Err(e) => errs.push(e.to_string()),
                    }
                }
                (idx, Err(errs.join("；")))
            }
        })
        .buffer_unordered(SUPPORTED_JAVA_SPECS.len())
        .collect()
        .await;

    let mut indexed_ok: Vec<(usize, RemoteJavaRelease)> = Vec::new();
    let mut errors = Vec::new();
    for (idx, res) in results {
        match res {
            Ok(rel) => indexed_ok.push((idx, rel)),
            Err(e) => errors.push(e),
        }
    }
    indexed_ok.sort_by_key(|(idx, _)| *idx);
    let out: Vec<RemoteJavaRelease> = indexed_ok.into_iter().map(|(_, rel)| rel).collect();
    if out.is_empty() {
        return Err(AppError::Other(format!(
            "获取在线 Java 版本清单失败：{}",
            errors
                .into_iter()
                .next()
                .unwrap_or_else(|| "网络不可达".into())
        )));
    }
    Ok(out)
}

fn check_cancelled(cancel_flag: &AtomicBool) -> AppResult<()> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(AppError::Cancelled("用户已取消 Java 安装".into()));
    }
    Ok(())
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

async fn download_and_verify_zip<F: Fn(ProgressEvent) + Sync>(
    ctx: &DownloadContext,
    client: &Client,
    release: &RemoteJavaRelease,
    dest: &Path,
    on_progress: &F,
) -> AppResult<()> {
    if !is_valid_sha256(&release.sha256) {
        return Err(AppError::InvalidInput(
            "下载包缺少合法 SHA-256 校验值".into(),
        ));
    }
    let url = reqwest::Url::parse(&release.download_url)
        .map_err(|_| AppError::InvalidInput("Java 下载地址无效".into()))?;
    if !matches!(
        url.host_str(),
        Some("mirrors.tuna.tsinghua.edu.cn" | "github.com" | "api.adoptium.net")
    ) || url.port().is_some()
    {
        return Err(AppError::InvalidInput(
            "Java 下载地址不在受信任域名内".into(),
        ));
    }
    let request = DownloadRequest {
        id: format!("java:{}", release.sha256),
        url: url.to_string(),
        dest_path: dest.to_owned(),
        expected_size: release.file_size,
        expected_hash: Some(ExpectedHash::Sha256(release.sha256.clone())),
        label: format!("Java {}", release.major_version),
        verify_zip: true,
        headers: vec![],
        mirror_urls: vec![],
    };
    let last_emit = std::sync::Mutex::new(Instant::now() - Duration::from_secs(1));
    let progress = |downloaded: u64, total: Option<u64>| {
        let total_bytes = total.unwrap_or(0);
        let mut last_emit = last_emit.lock().unwrap_or_else(|e| e.into_inner());
        if last_emit.elapsed() >= Duration::from_millis(PROGRESS_THROTTLE_MS) {
            *last_emit = Instant::now();
            let pct = if total_bytes > 0 {
                5 + ((downloaded.min(total_bytes).saturating_mul(75)) / total_bytes) as usize
            } else {
                40
            };
            let label = if total_bytes > 0 {
                format!(
                    "正在下载 Java {} ({} / {} · {})",
                    release.major_version,
                    format_mb(downloaded),
                    format_mb(total_bytes),
                    release.source_label
                )
            } else {
                format!(
                    "正在下载 Java {} ({} · {})",
                    release.major_version,
                    format_mb(downloaded),
                    release.source_label
                )
            };
            on_progress(ProgressEvent::new(
                TASK_INSTALL_JAVA,
                pct.min(80),
                100,
                label,
            ));
        }
    };
    ctx.transfer(client, request, None, Some(&progress)).await?;
    on_progress(ProgressEvent::new(
        TASK_INSTALL_JAVA,
        81,
        100,
        format!("Java {} SHA-256 和 ZIP 校验通过", release.major_version),
    ));
    Ok(())
}

fn validate_and_split_zip_entry(raw_name: &str) -> AppResult<Vec<String>> {
    let normalized = raw_name.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(AppError::InvalidInput(format!(
            "压缩包包含非法绝对路径：{raw_name}"
        )));
    }
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return Err(AppError::InvalidInput(format!(
                "压缩包包含非法越界路径：{raw_name}"
            )));
        }
        parts.push(seg.to_string());
    }
    Ok(parts)
}

/// Safely extract a Temurin ZIP into `staging_dir`, stripping a single shared top-level folder
/// and rejecting any Zip-Slip or symlink entries while honoring `cancel_flag`.
pub fn extract_java_zip_safely(
    zip_path: &Path,
    staging_dir: &Path,
    cancel_flag: &AtomicBool,
) -> AppResult<()> {
    extract_java_zip_controlled(zip_path, staging_dir, cancel_flag, None)
}

fn extract_java_zip_controlled(
    zip_path: &Path,
    staging_dir: &Path,
    cancel_flag: &AtomicBool,
    pause: Option<&AtomicBool>,
) -> AppResult<()> {
    let checkpoint = || {
        while pause.is_some_and(|p| p.load(Ordering::Acquire)) {
            check_cancelled(cancel_flag)?;
            std::thread::sleep(Duration::from_millis(50));
        }
        check_cancelled(cancel_flag)
    };
    checkpoint()?;
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let total_entries = archive.len();
    if total_entries == 0 {
        return Err(AppError::InvalidInput("Java 压缩包为空".into()));
    }

    // First pass: validate all entry paths and determine whether all entries share one top-level folder.
    let mut shared_top: Option<String> = None;
    let mut all_share_top = true;
    for i in 0..total_entries {
        checkpoint()?;
        let entry = archive.by_index(i)?;
        let entry_name = entry.name()?;
        if let Some(mode) = entry.unix_mode() {
            if (mode & 0o170000) == 0o120000 {
                return Err(AppError::InvalidInput(format!(
                    "压缩包包含不受支持的符号链接：{entry_name}"
                )));
            }
        }
        let parts = validate_and_split_zip_entry(entry_name.as_ref())?;
        if parts.is_empty() {
            continue;
        }
        if parts.len() == 1 && !entry.is_dir() {
            all_share_top = false;
            continue;
        }
        match &shared_top {
            None => shared_top = Some(parts[0].clone()),
            Some(existing) if existing != &parts[0] => all_share_top = false,
            _ => {}
        }
    }
    let strip_top = all_share_top && shared_top.is_some();

    // Second pass: extract entries safely.
    for i in 0..total_entries {
        checkpoint()?;
        let mut entry = archive.by_index(i)?;
        let entry_name = entry.name()?;
        let mut parts = validate_and_split_zip_entry(entry_name.as_ref())?;
        if strip_top && !parts.is_empty() {
            parts.remove(0);
        }
        if parts.is_empty() {
            continue;
        }
        let rel = parts.join("/");
        let dest = safe_join_under(staging_dir, &rel)?;
        if entry.is_dir() {
            fs::create_dir_all(&dest)?;
        } else {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&dest)?;
            let mut buf = [0u8; 65536];
            loop {
                checkpoint()?;
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
            }
        }
    }

    Ok(())
}

/// Atomically replace `target_dir` with `staging_dir`, restoring any existing `target_dir` if the swap fails.
pub fn atomic_swap_directory(staging_dir: &Path, target_dir: &Path) -> AppResult<()> {
    if !staging_dir.is_dir() {
        return Err(AppError::NotFound(format!(
            "临时解压目录不存在：{}",
            staging_dir.display()
        )));
    }
    let parent = target_dir
        .parent()
        .ok_or_else(|| AppError::InvalidInput("目标安装路径不能为根目录".into()))?;
    fs::create_dir_all(parent)?;

    if target_dir.exists() {
        let backup = parent.join(format!(".craftshelf-java-bak-{}", Uuid::new_v4()));
        fs::rename(target_dir, &backup).map_err(|e| {
            AppError::Other(format!("无法替换已有 Java 目录（可能有程序正在占用）：{e}"))
        })?;
        match fs::rename(staging_dir, target_dir) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&backup);
                Ok(())
            }
            Err(e) => {
                let _ = fs::rename(&backup, target_dir);
                Err(AppError::Other(format!(
                    "切换 Java 目录失败，已回滚原版本：{e}"
                )))
            }
        }
    } else {
        fs::rename(staging_dir, target_dir)?;
        Ok(())
    }
}

fn normalize_for_compare(path: &Path) -> String {
    let resolved = fs::canonicalize(path)
        .map(|p| display_path(&p))
        .unwrap_or_else(|_| display_path(path));
    let mut s = resolved.replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    #[cfg(target_os = "windows")]
    {
        s = s.to_ascii_lowercase();
    }
    s
}

fn path_is_inside_dir(candidate: &Path, dir: &Path) -> bool {
    let cand = normalize_for_compare(candidate);
    let root = normalize_for_compare(dir);
    cand == root || cand.starts_with(&format!("{root}/"))
}

fn is_filesystem_root(path: &Path) -> bool {
    let mut normal_count = 0usize;
    for comp in path.components() {
        if matches!(comp, Component::Normal(_)) {
            normal_count += 1;
        }
    }
    normal_count == 0
}

fn ensure_install_dir_not_in_use(
    running_games: &RunningGameRegistry,
    install_dir: &Path,
) -> AppResult<()> {
    for game in running_games.list() {
        if path_is_inside_dir(Path::new(&game.java_path), install_dir) {
            return Err(AppError::InvalidInput(format!(
                "该 Java 正在被运行中的游戏「{}」(PID {}) 使用，请先关闭游戏再操作",
                game.version_id, game.pid
            )));
        }
    }
    Ok(())
}

pub(crate) async fn install_java_runtime<F>(
    db: &Database,
    data_dir: &Path,
    running_games: &RunningGameRegistry,
    mirror: &str,
    req: &InstallJavaRequest,
    ctx: &DownloadContext,
    on_progress: F,
) -> AppResult<InstallJavaResult>
where
    F: Fn(ProgressEvent) + Send + Sync,
{
    platform_capabilities::ensure_java_auto_install_supported()?;
    let cancel_flag = ctx.cancel.clone();
    let started = Instant::now();
    let major = validate_major_version(req.major_version)?;
    let image_type = validate_image_type(&req.image_type)?;
    let install_root = effective_java_install_root(db, data_dir, req.install_root_dir.as_deref())?;
    ensure_writable_install_root(&install_root)?;

    let meta_client = build_metadata_client(&ctx.scheduler)?;
    let dl_client = ctx.scheduler.build_client(HTTP_USER_AGENT)?;
    let order = source_order_for_mirror(mirror);

    let mut source_errors = Vec::new();
    for source in order {
        ctx.checkpoint().await?;
        let src_label = match source {
            JavaSourceKind::Tuna => SOURCE_LABEL_TUNA,
            JavaSourceKind::Adoptium => SOURCE_LABEL_ADOPTIUM,
        };
        on_progress(ProgressEvent::new(
            TASK_INSTALL_JAVA,
            2,
            100,
            format!("正在从 {src_label} 解析 Java {major} 最新版本..."),
        ));

        let permit = ctx
            .scheduler
            .acquire_permit_cancellable(&ctx.cancel)
            .await?;
        let release = match resolve_from_source(
            &meta_client,
            source,
            major,
            image_type,
            &cancel_flag,
        )
        .await
        {
            Ok(r) => r,
            Err(e @ AppError::Cancelled(_)) => return Err(e),
            Err(e) => {
                source_errors.push(format!("{src_label}: {e}"));
                continue;
            }
        };

        drop(permit);
        ctx.checkpoint().await?;
        let subdir = managed_subdir_name(major, image_type, &release.arch);
        let target_dir = install_root.join(&subdir);
        ensure_install_dir_not_in_use(running_games, &target_dir)?;

        let (_lease, tmp_zip) = ctx.stage(&install_root, &release.download_url).await?;
        match download_and_verify_zip(ctx, &dl_client, &release, &tmp_zip.0, &on_progress).await {
            Ok(()) => {}
            Err(e @ AppError::Cancelled(_)) => return Err(e),
            Err(e) => {
                source_errors.push(format!("{src_label}: {e}"));
                continue;
            }
        }

        ctx.checkpoint().await?;
        on_progress(ProgressEvent::new(
            TASK_INSTALL_JAVA,
            85,
            100,
            format!("正在安全解压 Java {} ({})...", major, release.full_version),
        ));

        let stage = StagingDir::create(&install_root)?;
        let zip_path_for_extract = tmp_zip.0.clone();
        let stage_path = stage.0.clone();
        let cancel_clone = cancel_flag.clone();
        let pause = ctx.pause.clone();
        let extract_res = tauri::async_runtime::spawn_blocking(move || {
            extract_java_zip_controlled(
                &zip_path_for_extract,
                &stage_path,
                &cancel_clone,
                pause.as_deref(),
            )
        })
        .await
        .map_err(|e| AppError::Other(format!("解压线程异常：{e}")))?;

        match extract_res {
            Ok(()) => {}
            Err(e @ AppError::Cancelled(_)) => return Err(e),
            Err(e) => {
                source_errors.push(format!("{src_label}: {e}"));
                continue;
            }
        }

        // Release temp zip early now that extraction succeeded
        drop(tmp_zip);
        ctx.checkpoint().await?;

        let managed_id = Uuid::new_v4().to_string();
        let installed_at = Utc::now().to_rfc3339();
        let marker_doc = serde_json::json!({
            "managedId": managed_id,
            "majorVersion": major,
            "fullVersion": release.full_version,
            "imageType": image_type,
            "arch": release.arch,
            "vendor": JAVA_VENDOR_ADOPTIUM,
            "installedAt": installed_at,
        });
        fs::write(
            stage.0.join(MANAGED_JAVA_MARKER),
            serde_json::to_vec_pretty(&marker_doc)?,
        )?;

        let staged_java_exe = stage.0.join("bin").join(JAVA_BIN);
        if probe_java_executable(&staged_java_exe, MANAGED_JAVA_SOURCE).is_none() {
            source_errors.push(format!(
                "{src_label}: 解压后未找到有效的 bin/{JAVA_BIN} 或 release 元数据"
            ));
            continue;
        }

        on_progress(ProgressEvent::new(
            TASK_INSTALL_JAVA,
            95,
            100,
            format!("正在完成 Java {} 安装与环境注册...", major),
        ));

        ctx.begin_commit().await?;
        ensure_install_dir_not_in_use(running_games, &target_dir)?;
        atomic_swap_directory(&stage.0, &target_dir)?;

        let final_java_exe = target_dir.join("bin").join(JAVA_BIN);
        let mut runtime = probe_java_executable(&final_java_exe, MANAGED_JAVA_SOURCE)
            .ok_or_else(|| AppError::Other("安装完成后校验 Java 运行时失败".into()))?;
        runtime.managed_id = Some(managed_id.clone());
        runtime.install_dir = Some(display_path(&target_dir));

        let stored_dir = to_stored_managed_path(data_dir, &target_dir);
        let stored_exe = to_stored_managed_path(data_dir, &final_java_exe);
        let record = ManagedJavaRecord {
            id: managed_id,
            major_version: runtime.major_version,
            full_version: runtime.full_version.clone(),
            image_type: image_type.to_string(),
            arch: runtime.arch.clone(),
            vendor: runtime.vendor.clone(),
            install_dir: stored_dir,
            java_exe_path: stored_exe,
            installed_at,
        };
        db.upsert_managed_java(&record)?;

        if req.save_as_default_dir {
            if let Some(custom_root) = req
                .install_root_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let default_root = default_java_install_root(data_dir);
                if normalize_for_compare(Path::new(custom_root))
                    == normalize_for_compare(&default_root)
                {
                    db.set_setting(SETTING_JAVA_INSTALL_DIR, None)?;
                } else {
                    db.set_setting(SETTING_JAVA_INSTALL_DIR, Some(custom_root))?;
                }
            }
        }

        if req.set_as_default_java {
            store_default_java_path(db, data_dir, Some(&runtime.path))?;
        }

        on_progress(ProgressEvent::new(
            TASK_INSTALL_JAVA,
            100,
            100,
            format!(
                "Java {} ({}) 安装完成",
                runtime.major_version, runtime.full_version
            ),
        ));

        return Ok(InstallJavaResult {
            runtime,
            install_dir: display_path(&target_dir),
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    }

    Err(AppError::Other(format!(
        "安装 Java {major} 失败（已尝试所有可用源）：{}",
        source_errors.join(" | ")
    )))
}

pub fn uninstall_managed_java(
    db: &Database,
    data_dir: &Path,
    running_games: &RunningGameRegistry,
    managed_id: Option<&str>,
    install_dir: &str,
) -> AppResult<Vec<JavaRuntime>> {
    let trimmed_dir = install_dir.trim();
    if trimmed_dir.is_empty() {
        return Err(AppError::InvalidInput("卸载目录路径不能为空".into()));
    }
    let target_dir = PathBuf::from(trimmed_dir);
    if !target_dir.is_absolute() || is_filesystem_root(&target_dir) {
        return Err(AppError::InvalidInput(
            "拒绝卸载非绝对路径或磁盘根目录".into(),
        ));
    }

    let norm_target = normalize_for_compare(&target_dir);
    let managed_records = db.list_managed_javas()?;

    let matched_record = managed_records.iter().find(|rec| {
        let rec_dir = resolve_managed_path(data_dir, &rec.install_dir);
        let dir_matches = normalize_for_compare(&rec_dir) == norm_target;
        match managed_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => (rec.id == id && dir_matches) || dir_matches,
            None => dir_matches,
        }
    });

    let default_root = default_java_install_root(data_dir);
    let is_direct_child_of_default_runtimes = target_dir
        .parent()
        .is_some_and(|p| normalize_for_compare(p) == normalize_for_compare(&default_root));
    let has_marker = target_dir.join(MANAGED_JAVA_MARKER).is_file();

    if matched_record.is_none() && !(is_direct_child_of_default_runtimes && has_marker) {
        return Err(AppError::InvalidInput(
            "仅允许卸载由 CraftShelf 托管安装的 Java 目录".into(),
        ));
    }

    ensure_install_dir_not_in_use(running_games, &target_dir)?;

    if target_dir.exists() {
        if !has_marker {
            return Err(AppError::InvalidInput(format!(
                "安全保护：目标目录缺少托管标记文件（{MANAGED_JAVA_MARKER}），已拒绝删除"
            )));
        }
        fs::remove_dir_all(&target_dir).map_err(|e| {
            AppError::Other(format!("删除 Java 目录失败（可能有进程正在占用文件）：{e}"))
        })?;
    }

    if let Some(rec) = matched_record {
        let _ = db.delete_managed_java_by_id(&rec.id)?;
        let _ = db.delete_managed_java_by_install_dir(&rec.install_dir)?;
    }

    if let Some(def_java) = resolve_default_java_path(db, data_dir)? {
        if path_is_inside_dir(Path::new(&def_java), &target_dir) {
            db.set_setting(SETTING_DEFAULT_JAVA_PATH, None)?;
        }
    }

    let custom = db.list_custom_javas()?;
    let managed = db.list_managed_javas()?;
    Ok(detect_java_runtimes_with_managed(
        &custom, &managed, data_dir,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let f = File::create(path).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        for (name, bytes) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(bytes).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn test_parse_tuna_directory_and_sha256_txt() {
        let html_21 = r#"
            <html><body>
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.5_11.zip">old</a>
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.5_11.zip.sha256.txt">sha</a>
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.msi">msi</a>
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip">new</a>
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip.sig">sig</a>
            </body></html>
        "#;
        let (fname, ver) = parse_tuna_directory_html(html_21, 21, "jre", "x64").unwrap();
        assert_eq!(fname, "OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip");
        assert_eq!(ver, "21.0.6+7");

        let html_8 = r#"
            <a href="OpenJDK8U-jre_x64_windows_hotspot_8u432b06.zip">old</a>
            <a href="OpenJDK8U-jre_x64_windows_hotspot_8u442b06.zip">new</a>
        "#;
        let (fname8, ver8) = parse_tuna_directory_html(html_8, 8, "jre", "x64").unwrap();
        assert_eq!(fname8, "OpenJDK8U-jre_x64_windows_hotspot_8u442b06.zip");
        assert_eq!(ver8, "8u442-b06");

        let valid_sha = "a".repeat(64);
        assert_eq!(
            parse_sha256_txt(&format!("{valid_sha}  OpenJDK21U-jre.zip\n")).unwrap(),
            valid_sha
        );
        assert!(parse_sha256_txt("not-a-hash  file.zip").is_err());
        assert!(parse_sha256_txt("").is_err());
    }

    #[test]
    fn test_parse_adoptium_assets_json() {
        let sha = "0123456789abcdef".repeat(4);
        let valid_json = serde_json::json!([
            {
                "version": { "openjdk_version": "21.0.6+7-LTS" },
                "binary": {
                    "architecture": "x64",
                    "image_type": "jre",
                    "package": {
                        "name": "OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip",
                        "link": "https://github.com/adoptium/example.zip",
                        "size": 52428800u64,
                        "checksum": sha
                    }
                }
            }
        ]);
        let rel = parse_adoptium_assets_json(&valid_json, 21, "jre", "x64").unwrap();
        assert_eq!(rel.major_version, 21);
        assert_eq!(rel.full_version, "21.0.6+7-LTS");
        assert_eq!(rel.sha256, sha);
        assert_eq!(rel.file_size, Some(52428800));

        // Fail-closed when checksum is missing or invalid
        let bad_json = serde_json::json!([
            {
                "version": { "openjdk_version": "21.0.6+7" },
                "binary": {
                    "package": {
                        "name": "OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip",
                        "link": "https://github.com/adoptium/example.zip",
                        "size": 52428800u64,
                        "checksum": ""
                    }
                }
            }
        ]);
        assert!(parse_adoptium_assets_json(&bad_json, 21, "jre", "x64").is_err());
    }

    #[test]
    fn test_arch_candidates_arm64_falls_back_to_x64() {
        assert_eq!(candidate_arches_for_host("aarch64", 8), vec!["x64"]);
        assert_eq!(
            candidate_arches_for_host("aarch64", 21),
            vec!["aarch64", "x64"]
        );
        assert_eq!(candidate_arches_for_host("x86_64", 21), vec!["x64"]);
    }

    #[test]
    fn test_extract_zip_strips_top_dir_and_rejects_zip_slip() {
        let tmp = TempDir::new().unwrap();
        let good_zip = tmp.path().join("good.zip");
        make_zip(
            &good_zip,
            &[
                ("jdk-21.0.6+7-jre/release", b"JAVA_VERSION=\"21.0.6\"\n"),
                ("jdk-21.0.6+7-jre/bin/java.exe", b"fake-java"),
            ],
        );
        let stage = tmp.path().join("stage_good");
        fs::create_dir_all(&stage).unwrap();
        extract_java_zip_safely(&good_zip, &stage, &AtomicBool::new(false)).unwrap();
        assert!(stage.join("bin").join("java.exe").is_file());
        assert!(stage.join("release").is_file());

        let evil_zip = tmp.path().join("evil.zip");
        make_zip(&evil_zip, &[("../escaped.txt", b"pwned")]);
        let stage_evil = tmp.path().join("stage_evil");
        fs::create_dir_all(&stage_evil).unwrap();
        assert!(extract_java_zip_safely(&evil_zip, &stage_evil, &AtomicBool::new(false)).is_err());
        assert!(!tmp.path().join("escaped.txt").exists());
    }

    #[test]
    fn test_extract_zip_respects_cancel_flag() {
        let tmp = TempDir::new().unwrap();
        let zip_path = tmp.path().join("java.zip");
        make_zip(&zip_path, &[("jdk/bin/java.exe", b"fake")]);
        let stage = tmp.path().join("stage");
        fs::create_dir_all(&stage).unwrap();
        let cancelled = AtomicBool::new(true);
        let err = extract_java_zip_safely(&zip_path, &stage, &cancelled).unwrap_err();
        assert!(matches!(err, AppError::Cancelled(_)));
        assert!(!stage.join("bin").join("java.exe").exists());
    }

    #[test]
    fn test_atomic_swap_preserves_existing_runtime_on_failure_and_replaces_on_success() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("temurin-21-jre-x64");
        fs::create_dir_all(target.join("bin")).unwrap();
        fs::write(target.join("version.txt"), b"old").unwrap();

        let missing_stage = tmp.path().join("does-not-exist");
        assert!(atomic_swap_directory(&missing_stage, &target).is_err());
        assert_eq!(fs::read(target.join("version.txt")).unwrap(), b"old");

        let new_stage = tmp.path().join("stage_new");
        fs::create_dir_all(new_stage.join("bin")).unwrap();
        fs::write(new_stage.join("version.txt"), b"new").unwrap();
        atomic_swap_directory(&new_stage, &target).unwrap();
        assert_eq!(fs::read(target.join("version.txt")).unwrap(), b"new");
        assert!(!new_stage.exists());
    }

    #[test]
    fn test_uninstall_security_and_cross_drive_isolation() {
        let tmp = TempDir::new().unwrap();
        let dir_a = tmp.path().join("portable_a");
        let dir_b = tmp.path().join("portable_b");
        let unmarked = tmp.path().join("user_folder");
        fs::create_dir_all(&unmarked).unwrap();
        fs::write(unmarked.join("keep.txt"), b"precious").unwrap();

        for root in [&dir_a, &dir_b] {
            let rt = root
                .join(DEFAULT_RUNTIMES_SUBDIR)
                .join("temurin-21-jre-x64");
            fs::create_dir_all(rt.join("bin")).unwrap();
            fs::write(rt.join("bin").join(JAVA_BIN), b"fake").unwrap();
            fs::write(
                rt.join("release"),
                "JAVA_VERSION=\"21.0.6\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\nOS_ARCH=\"amd64\"",
            )
            .unwrap();
            fs::write(rt.join(MANAGED_JAVA_MARKER), r#"{"managedId":"mj-21"}"#).unwrap();
        }

        let db_b = Database::open(&dir_b.join("craftshelf.db")).unwrap();
        let rec = ManagedJavaRecord {
            id: "mj-21".into(),
            major_version: 21,
            full_version: "21.0.6".into(),
            image_type: "jre".into(),
            arch: "x64".into(),
            vendor: JAVA_VENDOR_ADOPTIUM.into(),
            install_dir: "runtimes/temurin-21-jre-x64".into(),
            java_exe_path: format!("runtimes/temurin-21-jre-x64/bin/{JAVA_BIN}"),
            installed_at: "2026-12-19T00:00:00Z".into(),
        };
        db_b.upsert_managed_java(&rec).unwrap();
        let b_rt_dir = dir_b
            .join(DEFAULT_RUNTIMES_SUBDIR)
            .join("temurin-21-jre-x64");
        db_b.set_setting(
            SETTING_DEFAULT_JAVA_PATH,
            Some(&b_rt_dir.join("bin").join(JAVA_BIN).to_string_lossy()),
        )
        .unwrap();

        let registry = RunningGameRegistry::default();

        assert!(uninstall_managed_java(
            &db_b,
            &dir_b,
            &registry,
            None,
            &unmarked.to_string_lossy()
        )
        .is_err());
        assert!(unmarked.join("keep.txt").is_file());

        uninstall_managed_java(
            &db_b,
            &dir_b,
            &registry,
            Some("mj-21"),
            &b_rt_dir.to_string_lossy(),
        )
        .unwrap();
        assert!(!b_rt_dir.exists());
        assert!(dir_a
            .join(DEFAULT_RUNTIMES_SUBDIR)
            .join("temurin-21-jre-x64")
            .join("bin")
            .join(JAVA_BIN)
            .is_file());
        assert!(db_b.list_managed_javas().unwrap().is_empty());
        assert_eq!(db_b.get_setting(SETTING_DEFAULT_JAVA_PATH).unwrap(), None);
    }

    #[test]
    fn test_effective_install_root_rejects_relative_path() {
        let tmp = TempDir::new().unwrap();
        let db = Database::open(&tmp.path().join("test.db")).unwrap();
        assert!(effective_java_install_root(&db, tmp.path(), Some("./relative-java")).is_err());
        let default_root = effective_java_install_root(&db, tmp.path(), None).unwrap();
        assert_eq!(default_root, tmp.path().join(DEFAULT_RUNTIMES_SUBDIR));
    }

    #[test]
    fn test_parse_tuna_ga_vs_patch_version_ordering() {
        let html_21 = r#"
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21_35.zip">ga</a>
            <a href="OpenJDK21U-jre_x64_windows_hotspot_21.0.1_12.zip">patch</a>
        "#;
        let (fname21, ver21) = parse_tuna_directory_html(html_21, 21, "jre", "x64").unwrap();
        assert_eq!(fname21, "OpenJDK21U-jre_x64_windows_hotspot_21.0.1_12.zip");
        assert_eq!(ver21, "21.0.1+12");

        let html_25 = r#"
            <a href="OpenJDK25U-jre_x64_windows_hotspot_25_36.zip">ga</a>
            <a href="OpenJDK25U-jre_x64_windows_hotspot_25.0.1_8.zip">patch</a>
        "#;
        let (fname25, ver25) = parse_tuna_directory_html(html_25, 25, "jre", "x64").unwrap();
        assert_eq!(fname25, "OpenJDK25U-jre_x64_windows_hotspot_25.0.1_8.zip");
        assert_eq!(ver25, "25.0.1+8");
    }

    #[test]
    fn test_resolve_installable_java_major_maps_non_lts_versions() {
        use crate::core::java_config::resolve_installable_java_major;
        assert_eq!(resolve_installable_java_major(8), 8);
        assert_eq!(resolve_installable_java_major(11), 11);
        assert_eq!(resolve_installable_java_major(16), 17);
        assert_eq!(resolve_installable_java_major(17), 17);
        assert_eq!(resolve_installable_java_major(19), 21);
        assert_eq!(resolve_installable_java_major(21), 21);
        assert_eq!(resolve_installable_java_major(22), 25);
        assert_eq!(resolve_installable_java_major(25), 25);
    }

    #[test]
    fn test_resolve_from_source_aborts_immediately_when_cancelled() {
        let client = build_metadata_client(&DownloadScheduler::new(Default::default())).unwrap();
        let cancelled = AtomicBool::new(true);
        let err = tauri::async_runtime::block_on(resolve_from_source(
            &client,
            JavaSourceKind::Tuna,
            21,
            "jre",
            &cancelled,
        ))
        .unwrap_err();
        assert!(matches!(err, AppError::Cancelled(_)));
    }
}
