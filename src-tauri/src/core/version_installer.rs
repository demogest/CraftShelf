use super::download_scheduler::{
    redact_urls_in_message, DownloadOutcome, DownloadPolicy, DownloadRequest, DownloadScheduler,
    ExpectedHash, ProgressCallback, ProxyMode, TargetLockGuard,
};
use super::game_launcher::maven_name_to_rel_path;
use super::task_manager::{TaskHandle, TaskStatus};
use super::version_scanner::{safe_join_under, validate_version_id, version_dir};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    AddonOpResult, AttachAddonRequest, CreatePresetInput, InstallVersionRequest,
    InstallVersionResult, ProgressEvent, RemoteAddonOption, RemoteAddonsBundle, RemoteMcVersion,
};
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
#[cfg(test)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use zip::ZipArchive;

const BMCLAPI_BASE: &str = "https://bmclapi2.bangbang93.com";

const MAX_INSTALLER_REDIRECTS: usize = 5;
const MAX_INSTALLER_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
const MAX_INSTALLER_ZIP_ENTRIES: usize = 4_096;
const MAX_INSTALLER_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_INSTALLER_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
const MAX_INSTALLER_JSON_BYTES: u64 = 16 * 1024 * 1024;
const MAX_CHECKSUM_BODY_BYTES: usize = 1024;
const INSTALLER_CHECKSUM_TIMEOUT: Duration = Duration::from_secs(8);

fn catalog_client(scheduler: Option<&DownloadScheduler>) -> AppResult<Client> {
    let policy = scheduler.map(DownloadScheduler::policy).unwrap_or_default();
    Ok(policy.build_client(crate::core::app_config::HTTP_USER_AGENT)?)
}

// Business-specific redirect policies must also respect the scheduler proxy settings.
pub(crate) fn with_download_proxy(
    builder: reqwest::ClientBuilder,
    policy: &DownloadPolicy,
) -> AppResult<reqwest::ClientBuilder> {
    policy.validate()?;
    Ok(match policy.proxy_mode {
        ProxyMode::Direct => builder.no_proxy(),
        ProxyMode::System => super::yggdrasil_auth::apply_system_proxy(builder),
        ProxyMode::Custom => {
            let url = super::download_scheduler::validate_proxy_url(
                policy.custom_proxy_url.as_deref().unwrap_or_default(),
            )?;
            builder.proxy(
                reqwest::Proxy::all(url)
                    .map_err(|_| AppError::ProxyError("代理地址无效".into()))?
                    .no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,[::1]")),
            )
        }
    })
}

fn build_installer_client(policy: &DownloadPolicy, official_only: bool) -> AppResult<Client> {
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

fn official_maven_url(url: &reqwest::Url) -> bool {
    validate_installer_final_url(url).is_ok()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| OFFICIAL_MAVEN_CHECKSUM_HOSTS.contains(&host))
}

fn build_installer_redirect_policy(official_only: bool) -> reqwest::redirect::Policy {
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

pub fn rewrite_url_for_mirror(url: &str, mirror: &str) -> String {
    if mirror != "bmclapi" {
        return url.to_string();
    }
    let replacements = [
        (
            "https://meta.fabricmc.net",
            "https://bmclapi2.bangbang93.com/fabric-meta",
        ),
        (
            "https://meta.quiltmc.org",
            "https://bmclapi2.bangbang93.com/quilt-meta",
        ),
        (
            "https://maven.quiltmc.org/repository/release",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        ("https://piston-meta.mojang.com", BMCLAPI_BASE),
        ("https://launchermeta.mojang.com", BMCLAPI_BASE),
        ("https://piston-data.mojang.com", BMCLAPI_BASE),
        ("https://launcher.mojang.com", BMCLAPI_BASE),
        (
            "https://libraries.minecraft.net",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://resources.download.minecraft.net",
            "https://bmclapi2.bangbang93.com/assets",
        ),
        (
            "https://maven.fabricmc.net",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://maven.neoforged.net/releases",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://maven.minecraftforge.net",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://files.minecraftforge.net/maven",
            "https://bmclapi2.bangbang93.com/maven",
        ),
    ];
    for (from, to) in replacements {
        if let Some(rest) = url
            .strip_prefix(from)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{to}{rest}");
        }
    }
    url.to_string()
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> AppResult<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Err(AppError::Cancelled("已取消安装并清理临时文件".into()));
    }
    Ok(())
}

pub(crate) struct TempFile(pub PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) struct StagingDir(pub PathBuf);
impl StagingDir {
    pub(crate) fn create(parent: &Path) -> AppResult<Self> {
        let path = safe_join_under(parent, &format!(".craftshelf-{}", Uuid::new_v4()))?;
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn commit(self, target: &Path, cancel: Option<&AtomicBool>) -> AppResult<()> {
        check_cancelled(cancel)?;
        fs::rename(&self.0, target)?;
        Ok(())
    }
}
impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// SHA-1 is required for Mojang content addressing. Process fixed-size blocks to
// avoid loading entire client archives into memory.
fn file_sha1(path: &Path) -> AppResult<String> {
    let mut reader = std::io::BufReader::new(File::open(path)?);
    let mut h = [
        0x67452301u32,
        0xefcdab89,
        0x98badcfe,
        0x10325476,
        0xc3d2e1f0,
    ];
    let mut count = 0u64;
    let mut padded = false;
    loop {
        let mut block = [0u8; 64];
        let mut used = 0;
        if !padded {
            while used < 64 {
                let n = reader.read(&mut block[used..])?;
                if n == 0 {
                    block[used] = 0x80;
                    padded = true;
                    break;
                }
                used += n;
                count += n as u64;
            }
        }
        let last = padded && used < 56;
        if last {
            block[56..].copy_from_slice(&count.wrapping_mul(8).to_be_bytes());
        }
        let mut w = [0u32; 80];
        for (word, bytes) in w.iter_mut().zip(block.chunks_exact(4)) {
            *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, word) in w.into_iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5a827999),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (state, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *state = state.wrapping_add(v);
        }
        if last {
            break;
        }
    }
    Ok(h.iter().map(|v| format!("{v:08x}")).collect())
}

pub(crate) fn valid_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn file_sha256(path: &Path) -> AppResult<String> {
    let mut reader = std::io::BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn verified(path: &Path, meta: &Value) -> AppResult<bool> {
    verify_file(path, meta, None)
}

// Scheduled downloads already hash every byte, including any resumed prefix.
// Reuse those digests to avoid rereading every asset and the entire client JAR.
fn verify_file(path: &Path, meta: &Value, outcome: Option<&DownloadOutcome>) -> AppResult<bool> {
    let size = meta
        .get("size")
        .map(|v| {
            v.as_u64()
                .ok_or_else(|| AppError::InvalidInput("下载大小无效".into()))
        })
        .transpose()?;
    let sha = meta
        .get("sha1")
        .or_else(|| meta.get("hash"))
        .map(|v| {
            v.as_str()
                .filter(|s| valid_hash(s))
                .ok_or_else(|| AppError::InvalidInput("SHA-1 无效".into()))
        })
        .transpose()?;
    let sha256 = meta
        .get("sha256")
        .map(|v| {
            v.as_str()
                .filter(|s| valid_sha256(s))
                .ok_or_else(|| AppError::InvalidInput("SHA-256 无效".into()))
        })
        .transpose()?;
    if !path.is_file() {
        return Ok(false);
    }
    let len = fs::metadata(path)?.len();
    if outcome.is_some_and(|o| o.bytes_written != len)
        || size.is_some_and(|s| s != len)
        || (len == 0 && size != Some(0))
    {
        return Ok(false);
    }
    if let Some(hash) = sha256 {
        let actual = match outcome {
            Some(o) => o.sha256.as_str(),
            None => &file_sha256(path)?,
        };
        if !actual.eq_ignore_ascii_case(hash) {
            return Ok(false);
        }
    }
    if let Some(hash) = sha {
        let actual = match outcome {
            Some(o) => o.sha1.as_str(),
            None => &file_sha1(path)?,
        };
        if !actual.eq_ignore_ascii_case(hash) {
            return Ok(false);
        }
    }
    if meta["installer"] == true {
        let Ok((ip, profile)) = validate_downloaded_installer(path) else {
            return Ok(false);
        };
        if let (Some(kind), Some(mc)) = (
            meta.get("expectedLoaderKind").and_then(Value::as_str),
            meta.get("expectedMcVersion").and_then(Value::as_str),
        ) {
            let expected_ver = meta.get("expectedLoaderVersion").and_then(Value::as_str);
            if validate_installer_matches_target(&ip, &profile, kind, mc, expected_ver).is_err() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Cache hit check for already-downloaded libraries/assets during repeat launches.
/// When `strict_hash` is `true`, delegates to full SHA-1 / size / installer integrity verification via `verified`.
/// Otherwise performs a fast existence and exact byte-length check via `stat`.
pub(crate) fn verified_cached_with_options(
    path: &Path,
    meta: &Value,
    strict_hash: bool,
) -> AppResult<bool> {
    if strict_hash {
        return verified(path, meta);
    }
    let size = meta
        .get("size")
        .map(|v| {
            v.as_u64()
                .ok_or_else(|| AppError::InvalidInput("下载大小无效".into()))
        })
        .transpose()?;
    if !path.is_file() {
        return Ok(false);
    }
    let len = fs::metadata(path)?.len();
    if size.is_some_and(|s| s != len) || (len == 0 && size != Some(0)) {
        return Ok(false);
    }
    Ok(true)
}

/// Fast cache hit check for already-downloaded libraries/assets during repeat launches.
/// Automatically upgrades to full strict verification when `meta["strictHash"] == true` or `meta["installer"] == true`.
pub(crate) fn verified_cached(path: &Path, meta: &Value) -> AppResult<bool> {
    let strict = meta["strictHash"] == true || meta["installer"] == true;
    verified_cached_with_options(path, meta, strict)
}

pub(crate) fn ordered_urls(official: String, bmcl: String, mirror: &str) -> Vec<String> {
    let urls = if official == bmcl {
        vec![official]
    } else if mirror == "bmclapi" {
        vec![bmcl, official]
    } else {
        vec![official, bmcl]
    };
    super::mirror_router::rank_urls(urls, mirror)
}
pub(crate) fn urls_for(url: &str, mirror: &str) -> Vec<String> {
    ordered_urls(url.into(), rewrite_url_for_mirror(url, "bmclapi"), mirror)
}

/// A single scheduler and control signals follow a job across all its downloads.
pub(crate) struct DownloadContext {
    pub scheduler: Arc<DownloadScheduler>,
    pub cancel: Arc<AtomicBool>,
    pub pause: Option<Arc<AtomicBool>>,
    task: Option<Arc<TaskHandle>>,
}

impl DownloadContext {
    pub fn managed(scheduler: &Arc<DownloadScheduler>, task: &Arc<TaskHandle>) -> Self {
        Self {
            scheduler: scheduler.clone(),
            cancel: task.cancel_flag(),
            pause: Some(task.pause_flag()),
            task: Some(task.clone()),
        }
    }

    pub fn standalone(scheduler: Arc<DownloadScheduler>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            scheduler,
            cancel,
            pause: None,
            task: None,
        }
    }

    pub async fn checkpoint(&self) -> AppResult<()> {
        if let Some(task) = &self.task {
            task.wait_if_paused().await?;
        }
        check_cancelled(Some(&self.cancel))
    }

    pub async fn begin_commit(&self) -> AppResult<()> {
        loop {
            self.checkpoint().await?;
            let Some(task) = &self.task else {
                return Ok(());
            };
            match task.try_set_status(TaskStatus::Committing, None) {
                Err(AppError::InvalidInput(_)) if task.is_paused() => continue,
                Err(_) if task.is_cancelled() => {
                    return Err(AppError::Cancelled("任务已取消".into()))
                }
                result => return result,
            }
        }
    }

    // Keep the partial path stable across fresh staging directories. The lease
    // covers validation and consumption after the scheduler releases its own lock.
    pub async fn stage(&self, dir: &Path, scope: &str) -> AppResult<(TargetLockGuard, TempFile)> {
        self.checkpoint().await?;
        let key = hex::encode(Sha256::digest(scope.as_bytes()));
        let path = safe_join_under(dir, &format!(".craftshelf-{key}.download"))?;
        let lease_path = safe_join_under(dir, &format!(".craftshelf-{key}.lease"))?;
        let lease = self.scheduler.acquire_target_lock(&lease_path).await;
        self.checkpoint().await?;
        Ok((lease, TempFile(path)))
    }

    pub async fn transfer(
        &self,
        client: &Client,
        request: DownloadRequest,
        limit: Option<u64>,
        progress: Option<&ProgressCallback<'_>>,
    ) -> AppResult<DownloadOutcome> {
        self.checkpoint().await?;
        let outcome = if let Some(limit) = limit {
            // Abort only this source on overflow. TaskManager owns the shared cancel flag.
            use std::future::{poll_fn, Future};
            let stop = AtomicBool::new(false);
            let report = |done: u64, total: Option<u64>| {
                if done > limit || total.is_some_and(|size| size > limit) {
                    stop.store(true, Ordering::Release);
                } else if let Some(cb) = progress {
                    cb(done, total);
                }
            };
            let mut transfer = std::pin::pin!(self.scheduler.download_with_pause(
                client,
                request,
                &stop,
                self.pause.as_deref(),
                Some(&report)
            ));
            let result = poll_fn(|cx| {
                if self.cancel.load(Ordering::Acquire) {
                    stop.store(true, Ordering::Release);
                }
                transfer.as_mut().poll(cx)
            })
            .await;
            check_cancelled(Some(&self.cancel))?;
            if stop.load(Ordering::Acquire) {
                return Err(AppError::InvalidInput(format!(
                    "下载文件超出安全上限 ({limit} 字节)"
                )));
            }
            result?
        } else {
            self.scheduler
                .download_with_pause(
                    client,
                    request,
                    &self.cancel,
                    self.pause.as_deref(),
                    progress,
                )
                .await?
        };
        self.checkpoint().await?;
        Ok(outcome)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn download<F: Fn(ProgressEvent) + Sync>(
    ctx: &DownloadContext,
    client: &Client,
    urls: &[String],
    dest: &Path,
    meta: &Value,
    task: &str,
    label: &str,
    on_progress: &F,
    stage_dir: Option<&Path>,
) -> AppResult<()> {
    let mut urls = urls.iter().filter(|url| !url.is_empty()).cloned();
    let url = urls
        .next()
        .ok_or_else(|| AppError::InvalidInput("缺少下载地址".into()))?;
    let parent = dest
        .parent()
        .ok_or_else(|| AppError::InvalidInput("缺少下载目录".into()))?;
    fs::create_dir_all(parent)?;
    let expected_hash = meta
        .get("sha256")
        .and_then(Value::as_str)
        .map(|h| ExpectedHash::Sha256(h.into()))
        .or_else(|| {
            meta.get("sha1")
                .or_else(|| meta.get("hash"))
                .and_then(Value::as_str)
                .map(|h| ExpectedHash::Sha1(h.into()))
        });
    let installer = meta["installer"] == true;
    // Never reuse partial bytes fetched under the less restrictive mirror
    // redirect policy for an official-only, structure-checked installer.
    let scope = if installer && expected_hash.is_none() {
        format!("official-only:{url}")
    } else {
        url.clone()
    };
    let (_lease, tmp) = ctx.stage(stage_dir.unwrap_or(parent), &scope).await?;
    let request = DownloadRequest {
        id: tmp.0.to_string_lossy().into_owned(),
        url,
        dest_path: tmp.0.clone(),
        expected_hash,
        expected_size: meta.get("size").and_then(Value::as_u64),
        label: if label.is_empty() {
            dest.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            label.into()
        },
        verify_zip: installer
            || meta["verifyZip"] == true
            || dest
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jar")),
        headers: vec![],
        mirror_urls: urls.collect(),
    };
    let last = std::sync::Mutex::new(Instant::now());
    let progress = |done: u64, total: Option<u64>| {
        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
        if done != 0 && Some(done) != total && last.elapsed() < Duration::from_millis(120) {
            return;
        }
        *last = Instant::now();
        let total = total.unwrap_or(0) as usize;
        on_progress(ProgressEvent::new(
            task,
            done as usize / 1024,
            (total.max(done as usize) / 1024).max(1),
            format_download_progress_label(label, done as usize, total),
        ));
    };
    let outcome = ctx
        .transfer(
            client,
            request,
            installer.then_some(MAX_INSTALLER_DOWNLOAD_BYTES),
            if task.is_empty() {
                None
            } else {
                Some(&progress)
            },
        )
        .await?;
    // Also enforce combined SHA-1/SHA-256, non-empty files and loader target metadata.
    if !verify_file(&tmp.0, meta, Some(&outcome))? {
        return Err(AppError::HashMismatch(format!(
            "下载内容校验失败：{}",
            dest.display()
        )));
    }
    ctx.checkpoint().await?;
    fs::rename(&tmp.0, dest)?;
    Ok(())
}

fn format_download_progress_label(label: &str, downloaded: usize, total: usize) -> String {
    if label.is_empty() {
        return String::new();
    }
    if total >= 1_048_576 {
        format!(
            "{label} ({:.1} / {:.1} MB)",
            downloaded as f64 / 1_048_576.0,
            total as f64 / 1_048_576.0
        )
    } else if total > 0 {
        format!(
            "{label} ({} / {} KB)",
            (downloaded / 1024).max(1),
            (total / 1024).max(1)
        )
    } else if downloaded > 0 {
        format!("{label} ({:.1} MB)", downloaded as f64 / 1_048_576.0)
    } else {
        label.to_string()
    }
}

fn source_host_label(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| {
            let host = parsed.host_str()?.to_string();
            Some(match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| redact_urls_in_message(url))
}

// Installation metadata is a downloadable artifact too. Validate JSON before
// accepting a mirror response and keep the transfer eligible for resume.
pub(crate) async fn fetch_json_cancellable(
    client: &Client,
    urls: &[String],
    job: Option<(&DownloadContext, &Path)>,
) -> AppResult<Value> {
    let mut errors = Vec::new();
    for url in urls {
        let result: AppResult<Value> = async {
            if let Some((ctx, root)) = job {
                ctx.checkpoint().await?;
                let (_lease, tmp) = ctx.stage(root, url).await?;
                let request = DownloadRequest {
                    id: tmp.0.to_string_lossy().into_owned(),
                    url: url.clone(),
                    dest_path: tmp.0.clone(),
                    label: "版本元数据".into(),
                    ..Default::default()
                };
                ctx.transfer(client, request, Some(MAX_INSTALLER_JSON_BYTES), None)
                    .await?;
                Ok(serde_json::from_reader(std::io::BufReader::new(
                    File::open(&tmp.0)?,
                ))?)
            } else {
                client
                    .get(url)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(|e| AppError::Other(e.to_string()))?
                    .json::<Value>()
                    .await
                    .map_err(|e| AppError::Other(e.to_string()))
            }
        }
        .await;
        match result {
            Ok(doc) => return Ok(doc),
            Err(e @ AppError::Cancelled(_)) => return Err(e),
            Err(err) => {
                let host = source_host_label(url);
                let detail = redact_urls_in_message(&err.to_string());
                errors.push(format!("{host}: {detail}"));
            }
        }
    }
    Err(AppError::Other(format!(
        "接口请求失败：{}",
        errors.join("；")
    )))
}

pub async fn fetch_remote_mc_versions(
    mirror: &str,
    scheduler: &DownloadScheduler,
) -> AppResult<Vec<RemoteMcVersion>> {
    let policy = scheduler.policy();
    let _ = super::mirror_router::probe_group(
        super::mirror_router::MirrorGroup::Minecraft,
        &policy,
        mirror,
    )
    .await;
    let client = catalog_client(Some(scheduler))?;
    let _permit = scheduler.acquire_permit().await;
    fetch_mc_versions(&client, mirror, None).await
}

pub(crate) async fn fetch_mc_versions(
    client: &Client,
    mirror: &str,
    job: Option<(&DownloadContext, &Path)>,
) -> AppResult<Vec<RemoteMcVersion>> {
    let doc = fetch_json_cancellable(
        client,
        &urls_for(
            "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
            mirror,
        ),
        job,
    )
    .await?;
    if !doc["versions"].is_array() {
        return Err(AppError::Other("版本清单格式错误".into()));
    }
    let mut out = Vec::new();
    if let Some(arr) = doc.get("versions").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let version_type = item
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("release")
                .to_string();
            let release_time = item
                .get("releaseTime")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let vurl = item
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            out.push(RemoteMcVersion {
                id: id.to_string(),
                version_type,
                release_time,
                url: vurl,
            });
        }
    }
    Ok(out)
}

pub async fn fetch_remote_addons(mirror: &str, mc_version: &str) -> AppResult<RemoteAddonsBundle> {
    fetch_addon_catalog(mirror, mc_version, None).await
}

fn merge_addon_catalog_results(
    mc_version: &str,
    fabric: AppResult<Vec<RemoteAddonOption>>,
    quilt: AppResult<Vec<RemoteAddonOption>>,
    forge: AppResult<Vec<RemoteAddonOption>>,
    neoforge: AppResult<Vec<RemoteAddonOption>>,
    optifine: AppResult<Vec<RemoteAddonOption>>,
) -> AppResult<RemoteAddonsBundle> {
    let mut succeeded = 0usize;
    let mut errors = Vec::new();
    let mut unpack = |kind: &str, res: AppResult<Vec<RemoteAddonOption>>| match res {
        Ok(list) => {
            succeeded += 1;
            list
        }
        Err(err) => {
            let detail = redact_urls_in_message(&err.to_string());
            eprintln!("[CraftShelf] 获取 {mc_version} {kind} 加载器列表失败：{detail}");
            errors.push(format!("{kind}: {detail}"));
            Vec::new()
        }
    };

    let fabric = unpack("fabric", fabric);
    let quilt = unpack("quilt", quilt);
    let forge = unpack("forge", forge);
    let neoforge = unpack("neoforge", neoforge);
    let optifine = unpack("optifine", optifine);

    if succeeded == 0 {
        return Err(AppError::Other(format!(
            "获取加载器列表全部失败：{}",
            errors.join("；")
        )));
    }

    Ok(RemoteAddonsBundle {
        mc_version: mc_version.into(),
        fabric,
        quilt,
        forge,
        neoforge,
        optifine,
    })
}

pub(crate) async fn fetch_addon_catalog(
    mirror: &str,
    mc_version: &str,
    scheduler: Option<&DownloadScheduler>,
) -> AppResult<RemoteAddonsBundle> {
    let client = catalog_client(scheduler)?;
    validate_version_id(mc_version)?;
    let (fabric, quilt, forge, neoforge, optifine) = futures_util::join!(
        fetch_options(scheduler, &client, mirror, mc_version, "fabric"),
        fetch_options(scheduler, &client, mirror, mc_version, "quilt"),
        fetch_options(scheduler, &client, mirror, mc_version, "forge"),
        fetch_options(scheduler, &client, mirror, mc_version, "neoforge"),
        fetch_options(scheduler, &client, mirror, mc_version, "optifine")
    );
    merge_addon_catalog_results(mc_version, fabric, quilt, forge, neoforge, optifine)
}

pub(crate) async fn fetch_single_addon_options(
    mirror: &str,
    mc_version: &str,
    kind: &str,
    scheduler: Option<&DownloadScheduler>,
) -> AppResult<Vec<RemoteAddonOption>> {
    let normalized = kind.trim().to_ascii_lowercase();
    if !matches!(
        normalized.as_str(),
        "fabric" | "quilt" | "forge" | "neoforge" | "optifine"
    ) {
        return Err(AppError::InvalidInput(format!(
            "不支持的加载器类型：{kind}"
        )));
    }
    let client = catalog_client(scheduler)?;
    validate_version_id(mc_version)?;
    fetch_options(scheduler, &client, mirror, mc_version, &normalized).await
}

fn loader_url(kind: &str, mc: &str) -> String {
    if kind == "fabric" {
        format!("https://meta.fabricmc.net/v2/versions/loader/{mc}")
    } else {
        format!("https://meta.quiltmc.org/v3/versions/loader/{mc}")
    }
}

pub(crate) fn official_installer_url(kind: &str, mc: &str, v: &str) -> String {
    if kind == "neoforge" {
        format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{v}/neoforge-{v}-installer.jar")
    } else {
        format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{mc}-{v}/forge-{mc}-{v}-installer.jar")
    }
}

pub(crate) fn installer_urls(kind: &str, mc: &str, v: &str, mirror: &str) -> Vec<String> {
    let official = official_installer_url(kind, mc, v);
    if kind == "neoforge" {
        ordered_urls(
            official,
            format!("{BMCLAPI_BASE}/neoforge/version/{v}/download/installer.jar"),
            mirror,
        )
    } else {
        ordered_urls(
            official,
            format!("{BMCLAPI_BASE}/forge/download?mcversion={mc}&version={v}&category=installer&format=jar"),
            mirror,
        )
    }
}

async fn official_loader_list(client: &Client, kind: &str, mc: &str) -> AppResult<Vec<Value>> {
    let (base, prefix) = if kind == "forge" {
        (
            "https://maven.minecraftforge.net/net/minecraftforge/forge",
            format!("{mc}-"),
        )
    } else {
        let parts: Vec<_> = mc.split('.').collect();
        if parts.first() != Some(&"1") || parts.len() < 2 || parts[1].parse::<u32>().is_err() {
            return Ok(vec![]);
        }
        (
            "https://maven.neoforged.net/releases/net/neoforged/neoforge",
            format!("{}.{}.", parts[1], parts.get(2).unwrap_or(&"0")),
        )
    };
    let xml = async {
        client
            .get(format!("{base}/maven-metadata.xml"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    }
    .await
    .map_err(|e| AppError::Other(format!("{kind} Maven 清单请求失败：{e}")))?;
    if !xml.contains("<versions>") || !xml.contains("</versions>") {
        return Err(AppError::Other(format!("{kind} Maven 清单无效")));
    }
    let mut versions: Vec<_> = xml
        .split("<version>")
        .skip(1)
        .filter_map(|v| v.split_once("</version>").map(|(s, _)| s.trim()))
        .filter(|v| v.starts_with(&prefix))
        .map(|v| {
            if kind == "forge" {
                &v[prefix.len()..]
            } else {
                v
            }
        })
        .collect();
    versions.sort_by_cached_key(|v| {
        std::cmp::Reverse(
            v.split('.')
                .map(|s| {
                    s.split('-')
                        .next()
                        .unwrap_or("")
                        .parse::<u32>()
                        .unwrap_or(0)
                })
                .collect::<Vec<_>>(),
        )
    });
    Ok(versions.into_iter().map(|v| json!({"version":v})).collect())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NatToken {
    Text(String),
    Num(u64),
}

fn natural_tokens(s: &str) -> Vec<NatToken> {
    let mut tokens = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() {
            let mut num = 0u64;
            while let Some(&d) = chars.peek() {
                if let Some(digit) = d.to_digit(10) {
                    num = num.saturating_mul(10).saturating_add(digit as u64);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(NatToken::Num(num));
        } else if matches!(ch, '_' | '-' | '.') {
            chars.next();
        } else {
            let mut text = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_digit() || matches!(c, '_' | '-' | '.') {
                    break;
                }
                text.push(c.to_ascii_uppercase());
                chars.next();
            }
            if !text.is_empty() {
                tokens.push(NatToken::Text(text));
            }
        }
    }
    tokens
}

fn optifine_sort_key(item: &Value) -> (Vec<NatToken>, bool, u64) {
    let t = item["type"].as_str().unwrap_or("");
    let p = item["patch"].as_str().unwrap_or("");
    let combined = if t.is_empty() {
        p.to_string()
    } else if p.is_empty() {
        t.to_string()
    } else {
        format!("{t}_{p}")
    };
    if let Some((base, suffix)) = combined.rsplit_once('_').filter(|(_, r)| {
        r.get(..3)
            .is_some_and(|pre| pre.eq_ignore_ascii_case("pre"))
    }) {
        let preview_num =
            suffix[3..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .fold(0u64, |acc, c| {
                    acc.saturating_mul(10)
                        .saturating_add(c.to_digit(10).unwrap_or(0) as u64)
                });
        (natural_tokens(base), false, preview_num)
    } else {
        (natural_tokens(&combined), true, 0)
    }
}

fn sort_optifine_items(list: &mut [Value]) {
    list.sort_by_key(|v| std::cmp::Reverse(optifine_sort_key(v)));
}

async fn fetch_options(
    scheduler: Option<&DownloadScheduler>,
    client: &Client,
    mirror: &str,
    mc: &str,
    kind: &str,
) -> AppResult<Vec<RemoteAddonOption>> {
    let _permit = match scheduler {
        Some(scheduler) => Some(scheduler.acquire_permit().await),
        None => None,
    };
    let bmcl = match kind {
        "forge" => format!("{BMCLAPI_BASE}/forge/minecraft/{mc}"),
        "neoforge" => format!("{BMCLAPI_BASE}/neoforge/list/{mc}"),
        "optifine" => format!("{BMCLAPI_BASE}/optifine/{mc}"),
        _ => loader_url(kind, mc),
    };
    let api = async {
        let data = fetch_json_cancellable(client, &urls_for(&bmcl, mirror), None).await?;
        let mut list = data
            .as_array()
            .cloned()
            .ok_or_else(|| AppError::Other(format!("{kind} 接口返回格式错误")))?;
        if kind == "forge" {
            list.sort_by_key(|v| std::cmp::Reverse(v["build"].as_u64().unwrap_or_default()));
        } else if kind == "optifine" {
            sort_optifine_items(&mut list);
        } else if kind == "neoforge" {
            list.reverse();
        }
        Ok::<_, AppError>(list)
    };
    let items = if matches!(kind, "forge" | "neoforge") {
        if mirror == "official" {
            match official_loader_list(client, kind, mc).await {
                Ok(v) => v,
                Err(_) => api.await?,
            }
        } else {
            match api.await {
                Ok(v) => v,
                Err(_) => official_loader_list(client, kind, mc).await?,
            }
        }
    } else {
        api.await?
    };
    let mut out = vec![];
    for item in items.into_iter().take(30) {
        let invalid = || AppError::Other(format!("{kind} 版本信息不完整"));
        let (version, raw_id, download_url) = match kind {
            "optifine" => {
                let t = item["type"].as_str().ok_or_else(invalid)?;
                let p = item["patch"].as_str().ok_or_else(invalid)?;
                (
                    format!("{t}_{p}"),
                    format!("{t}/{p}"),
                    Some(format!("{bmcl}/{t}/{p}")),
                )
            }
            "forge" | "neoforge" => {
                let v = item["version"]
                    .as_str()
                    .or_else(|| item["rawVersion"].as_str())
                    .ok_or_else(invalid)?;
                let raw = item["rawVersion"].as_str().unwrap_or(v);
                let id = item["build"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| raw.to_owned());
                (
                    v.to_owned(),
                    id,
                    installer_urls(kind, mc, raw, mirror).into_iter().next(),
                )
            }
            _ => {
                let v = item["loader"]["version"].as_str().ok_or_else(invalid)?;
                (v.into(), v.into(), None)
            }
        };
        out.push(RemoteAddonOption {
            kind: kind.into(),
            version,
            raw_id,
            mc_version: mc.into(),
            download_url,
            recommended: out.is_empty() && (kind != "fabric" || item["loader"]["stable"] == true),
        });
    }
    Ok(out)
}

// ============================================================
// Pure JSON Patching Helpers (used by installer & unit tests)
// ============================================================

pub fn backup_version_json(json_path: &Path) -> AppResult<()> {
    create_version_backup(json_path).map(|_| ())
}

fn create_version_backup(json_path: &Path) -> AppResult<Option<PathBuf>> {
    if !json_path.is_file() {
        return Ok(None);
    }
    let parent = json_path
        .parent()
        .ok_or_else(|| AppError::InvalidInput("缺少版本目录".into()))?;
    let stem = json_path.file_stem().unwrap_or_default().to_string_lossy();
    let original = safe_join_under(parent, &format!("{stem}.orig.json"))?;
    let dest = if original.exists() {
        safe_join_under(
            parent,
            &format!(
                "{stem}.{}.{}.json.bak",
                chrono::Utc::now().format("%Y%m%d-%H%M%S"),
                Uuid::new_v4()
            ),
        )?
    } else {
        original
    };
    let mut out = File::create_new(&dest)?;
    std::io::copy(&mut File::open(json_path)?, &mut out)?;
    out.sync_all()?;
    Ok(Some(dest))
}

fn prepare_version_json(path: &Path, doc: &Value) -> AppResult<TempFile> {
    let tmp = TempFile(path.with_file_name(format!("{}.json.tmp", Uuid::new_v4())));
    let mut file = File::create_new(&tmp.0)?;
    serde_json::to_writer_pretty(&mut file, doc)?;
    file.sync_all()?;
    drop(file);
    Ok(tmp)
}

pub(crate) fn write_version_json(path: &Path, doc: &Value) -> AppResult<()> {
    let tmp = prepare_version_json(path, doc)?;
    fs::rename(&tmp.0, path)?;
    Ok(())
}

fn ensure_patches_array(doc: &mut Value, mc_version: &str) {
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    if !obj.get("patches").is_some_and(Value::is_array) {
        obj.insert("patches".into(), json!([]));
    }
    let entry = obj
        .entry("patches".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(arr) = entry.as_array_mut() {
        if !arr
            .iter()
            .any(|p| p.get("id").and_then(|v| v.as_str()) == Some("game"))
        {
            arr.insert(
                0,
                json!({
                    "id": "game",
                    "version": mc_version
                }),
            );
        }
    }
}

fn upsert_patch_entry(doc: &mut Value, mc_version: &str, id: &str, version: &str) {
    ensure_patches_array(doc, mc_version);
    if let Some(arr) = doc.get_mut("patches").and_then(|v| v.as_array_mut()) {
        if let Some(existing) = arr
            .iter_mut()
            .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id))
        {
            if let Some(m) = existing.as_object_mut() {
                m.insert("version".to_string(), Value::String(version.to_string()));
            }
        } else {
            arr.push(json!({
                "id": id,
                "version": version
            }));
        }
    }
}

pub(crate) fn has_loader(base_doc: &Value, patch_id: &str) -> bool {
    base_doc["patches"]
        .as_array()
        .is_some_and(|a| a.iter().any(|p| p["id"] == patch_id))
        || base_doc["libraries"].as_array().is_some_and(|a| {
            a.iter()
                .any(|l| family_library(l["name"].as_str().unwrap_or(""), patch_id))
        })
        || (matches!(patch_id, "forge" | "neoforge")
            && base_doc["arguments"]["game"].as_array().is_some_and(|a| {
                a.iter().any(|arg| {
                    arg.as_str()
                        .is_some_and(|s| s.starts_with("--fml.") || s == "--launchTarget")
                })
            }))
}

pub fn merge_loader_profile_into_version(
    base_doc: &mut Value,
    mc_version: &str,
    patch_id: &str,
    patch_version: &str,
    profile_doc: &Value,
) {
    if !base_doc.is_object() {
        return;
    }
    if has_loader(base_doc, patch_id) {
        remove_addon_from_version_doc(base_doc, patch_id);
    }
    let mut owned = json!({});
    if let Some(main) = profile_doc["mainClass"].as_str() {
        base_doc["mainClass"] = json!(main);
    }
    if let Some(new_libs) = profile_doc["libraries"].as_array() {
        if !base_doc["libraries"].is_array() {
            base_doc["libraries"] = json!([])
        }
        if let Some(libs) = base_doc["libraries"].as_array_mut() {
            // Put overrides before vanilla entries, retaining rule-specific variants.
            let mut added = vec![];
            let mut merged = Vec::new();
            for lib in new_libs {
                if let Some(pos) = libs.iter().position(|old| old == lib) {
                    libs.remove(pos);
                } else {
                    added.push(lib["name"].clone());
                }
                merged.push(lib.clone());
            }
            merged.append(libs);
            *libs = merged;
            owned["libraries"] = Value::Array(added);
        }
    }
    for section in ["game", "jvm"] {
        if let Some(block) = profile_doc["arguments"][section]
            .as_array()
            .filter(|b| !b.is_empty())
        {
            if !base_doc["arguments"].is_object() {
                base_doc["arguments"] = json!({})
            }
            if !base_doc["arguments"][section].is_array() {
                base_doc["arguments"][section] = json!([])
            }
            if let Some(target) = base_doc["arguments"][section].as_array_mut() {
                target.extend_from_slice(block);
                owned[section] = json!(block);
            }
        }
    }
    if let Some(args) = profile_doc["minecraftArguments"].as_str() {
        owned["legacy"] = base_doc["minecraftArguments"].clone();
        owned["replacement"] = json!(args);
        base_doc["minecraftArguments"] = json!(args);
    }
    upsert_patch_entry(base_doc, mc_version, patch_id, patch_version);
    if let Some(patch) = patch_mut(base_doc, patch_id) {
        patch["craftShelf"] = owned;
    }
}

fn patch_mut<'a>(doc: &'a mut Value, kind: &str) -> Option<&'a mut Value> {
    doc.get_mut("patches")?
        .as_array_mut()?
        .iter_mut()
        .find(|p| p["id"] == kind)
}

pub fn patch_version_doc_optifine(base_doc: &mut Value, mc_version: &str, of_version: &str) {
    let coord = format!("optifine:OptiFine:{mc_version}_{of_version}");
    if let Some(obj) = base_doc.as_object_mut() {
        // Ensure libraries contains OptiFine coordinate
        let libs = obj
            .entry("libraries".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = libs.as_array_mut() {
            arr.retain(|l| {
                !l.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.to_lowercase().starts_with("optifine:optifine:"))
                    .unwrap_or(false)
            });
            arr.push(json!({ "name": coord }));
            let has_lw = arr.iter().any(|l| {
                l.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.starts_with("net.minecraft:launchwrapper:"))
                    .unwrap_or(false)
            });
            if !has_lw {
                arr.push(json!({ "name": "net.minecraft:launchwrapper:1.12" }));
            }
        }

        // Add --tweakClass optifine.OptiFineTweaker
        if obj
            .get("arguments")
            .and_then(|a| a["game"].as_array())
            .is_some_and(|g| !g.is_empty())
            || !obj.contains_key("minecraftArguments")
        {
            if !obj.get("arguments").is_some_and(Value::is_object) {
                obj.insert("arguments".into(), json!({}));
            }
            if let Some(a) = obj.get_mut("arguments") {
                if !a["game"].is_array() {
                    a["game"] = json!([]);
                }
            }
            if let Some(game) = obj
                .get_mut("arguments")
                .and_then(|a| a.get_mut("game"))
                .and_then(|g| g.as_array_mut())
            {
                let has_tweak = game
                    .iter()
                    .any(|v| v.as_str() == Some("optifine.OptiFineTweaker"));
                if !has_tweak {
                    game.push(Value::String("--tweakClass".to_string()));
                    game.push(Value::String("optifine.OptiFineTweaker".to_string()));
                }
            }
        } else if let Some(mc_args) = obj.get("minecraftArguments").and_then(|v| v.as_str()) {
            if !mc_args.contains("optifine.OptiFineTweaker") {
                obj.insert(
                    "minecraftArguments".to_string(),
                    Value::String(format!("{mc_args} --tweakClass optifine.OptiFineTweaker")),
                );
            }
        }

        // Only override mainClass if vanilla
        let current_mc = obj.get("mainClass").and_then(|v| v.as_str()).unwrap_or("");
        if current_mc.is_empty() || current_mc == "net.minecraft.client.main.Main" {
            obj.insert(
                "mainClass".to_string(),
                Value::String("net.minecraft.launchwrapper.Launch".to_string()),
            );
        }
    }

    upsert_patch_entry(base_doc, mc_version, "optifine", of_version);
}

fn family_library(name: &str, kind: &str) -> bool {
    match kind {
        "fabric" => name.starts_with("net.fabricmc:"),
        "quilt" => name.starts_with("org.quiltmc:"),
        "forge" | "neoforge" => {
            name.starts_with(if kind == "forge" {
                "net.minecraftforge:"
            } else {
                "net.neoforged"
            }) || name.starts_with("cpw.mods:")
                || name.starts_with("net.minecraft:client:")
        }
        "optifine" => name.to_ascii_lowercase().starts_with("optifine:"),
        "liteloader" => name.starts_with("com.mumfrey:liteloader:"),
        _ => false,
    }
}

fn needs_launchwrapper(doc: &Value) -> bool {
    doc["patches"].as_array().is_some_and(|a| {
        a.iter().any(|p| {
            matches!(
                p["id"].as_str(),
                Some("forge" | "neoforge" | "liteloader" | "optifine")
            ) && p["fileName"].is_null()
        })
    }) || doc["libraries"].as_array().is_some_and(|a| {
        a.iter().any(|l| {
            ["forge", "neoforge", "liteloader", "optifine"]
                .iter()
                .any(|k| family_library(l["name"].as_str().unwrap_or(""), k))
        })
    }) || doc["minecraftArguments"]
        .as_str()
        .is_some_and(|s| s.contains("--tweakClass"))
        || doc["arguments"]["game"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "--tweakClass"))
}

// Compatibility for profiles installed before CraftShelf recorded full blocks.
fn strip_loader_args(args: &mut Vec<Value>, kind: &str) {
    let forge = matches!(kind, "forge" | "neoforge");
    let mut i = 0;
    while i < args.len() {
        let key = args[i].as_str().unwrap_or("");
        let next = args.get(i + 1).and_then(Value::as_str).unwrap_or("");
        let tweak = key == "--tweakClass"
            && match kind {
                "optifine" => next == "optifine.OptiFineTweaker",
                "liteloader" => next.ends_with("LiteLoaderTweaker"),
                "forge" | "neoforge" => next.ends_with("FMLTweaker"),
                _ => false,
            };
        let pair = forge
            && (key.starts_with("--fml.")
                || key == "--launchTarget"
                || (matches!(
                    key,
                    "-p" | "--module-path"
                        | "--add-opens"
                        | "--add-exports"
                        | "--add-modules"
                        | "--add-reads"
                ) && (next.contains("${library_directory}")
                    || next.contains("cpw.mods")
                    || next.contains("forge")
                    || next.contains("securejarhandler")
                    || next == "ALL-MODULE-PATH"
                    || next.ends_with("=ALL-UNNAMED"))));
        let single = forge
            && [
                "--launchTarget=",
                "-DignoreList=",
                "-DmergeModules=",
                "-DlibraryDirectory=",
                "-DlegacyClassPath=",
                "-Dfml.",
                "-Dforge.",
                "-Dneoforge.",
                "-Djava.net.preferIPv6Addresses=",
            ]
            .iter()
            .any(|prefix| key.starts_with(prefix));
        let orphan = forge
            && !key.starts_with('-')
            && key.contains('/')
            && (key.ends_with("=cpw.mods.securejarhandler")
                || key.ends_with("=cpw.mods.bootstraplauncher")
                || key.ends_with("=net.minecraftforge.securemodules"));
        if tweak || pair || single || orphan {
            let count = if tweak
                || (pair && !key.contains('=') && !next.is_empty() && !next.starts_with('-'))
            {
                2
            } else {
                1
            };
            args.drain(i..i + count);
        } else {
            i += 1
        }
    }
}

pub fn remove_addon_from_version_doc(doc: &mut Value, addon_kind: &str) -> bool {
    let kind = addon_kind.trim().to_ascii_lowercase();
    let kind = kind.as_str();
    if !matches!(
        kind,
        "optifine" | "forge" | "neoforge" | "fabric" | "quilt" | "liteloader"
    ) {
        return false;
    }
    let before = doc.clone();
    let patch = before["patches"].as_array().and_then(|a| {
        a.iter().find(|p| {
            p["id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(kind))
        })
    });
    let owned = patch.map(|p| &p["craftShelf"]).unwrap_or(&Value::Null);
    if let Some(a) = doc.get_mut("patches").and_then(Value::as_array_mut) {
        a.retain(|p| {
            !p["id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(kind))
        });
    }
    if let Some(libs) = doc.get_mut("libraries").and_then(Value::as_array_mut) {
        libs.retain(|l| {
            !family_library(l["name"].as_str().unwrap_or(""), kind)
                && !owned["libraries"]
                    .as_array()
                    .is_some_and(|a| l["name"].is_string() && a.contains(&l["name"]))
        });
    }
    for section in ["jvm", "game"] {
        if let Some(args) = doc
            .get_mut("arguments")
            .and_then(|a| a.get_mut(section))
            .and_then(Value::as_array_mut)
        {
            if let Some(block) = owned[section].as_array().filter(|b| !b.is_empty()) {
                if let Some(pos) = args
                    .windows(block.len())
                    .rposition(|w| w == block.as_slice())
                {
                    args.drain(pos..pos + block.len());
                }
            }
            if section == "game" || owned.is_null() {
                strip_loader_args(args, kind);
            }
        }
    }
    if owned["replacement"].is_string() && doc["minecraftArguments"] == owned["replacement"] {
        if owned["legacy"].is_null() {
            if let Some(m) = doc.as_object_mut() {
                m.remove("minecraftArguments");
            }
        } else {
            doc["minecraftArguments"] = owned["legacy"].clone();
        }
    }
    if let Some(raw) = doc["minecraftArguments"].as_str() {
        let mut args: Vec<_> = raw.split_whitespace().map(Value::from).collect();
        let len = args.len();
        strip_loader_args(&mut args, kind);
        if args.len() != len {
            doc["minecraftArguments"] = json!(args
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "));
        }
    }
    let main = doc["mainClass"].as_str().unwrap_or("");
    let reset = match kind {
        "fabric" => main.contains("fabricmc"),
        "quilt" => main.contains("quiltmc"),
        "forge" | "neoforge"
            if main.contains("modlauncher")
                || main.contains("bootstraplauncher")
                || main.contains("forge.") =>
        {
            true
        }
        "forge" | "neoforge" | "optifine" | "liteloader" => {
            main == "net.minecraft.launchwrapper.Launch" && !needs_launchwrapper(doc)
        }
        _ => false,
    };
    if reset {
        doc["mainClass"] = json!("net.minecraft.client.main.Main");
    }
    before != *doc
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
enum InstallerVerification {
    OfficialDigest(InstallerChecksum),
    OfficialSourceStructureOnly,
}

impl InstallerVerification {
    fn sources(&self, kind: &str, mc: &str, version: &str, mirror: &str) -> AppResult<Vec<String>> {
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

fn format_official_installer_fallback_error(kind: &str, err: AppError) -> AppError {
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

fn validate_installer_zip_entry(raw_name: &str) -> AppResult<()> {
    if raw_name.is_empty() || raw_name.chars().any(|c| c.is_control() || c == '\0') {
        return Err(AppError::InvalidInput(format!(
            "安装包包含非法条目名: {raw_name}"
        )));
    }
    if raw_name.contains('\\') || raw_name.starts_with('/') {
        return Err(AppError::InvalidInput(format!(
            "安装包包含不安全的绝对路径条目: {raw_name}"
        )));
    }
    for comp in Path::new(raw_name).components() {
        match comp {
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(AppError::InvalidInput(format!(
                    "安装包检测到路径穿越条目: {raw_name}"
                )));
            }
            std::path::Component::CurDir | std::path::Component::Normal(_) => {}
        }
    }
    Ok(())
}

fn is_valid_java_class_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    name.split('.').all(|segment| {
        let mut bytes = segment.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || matches!(first, b'_' | b'$')) {
            return false;
        }
        bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
    })
}

fn read_zip_json_bounded(
    zip: &mut ZipArchive<File>,
    name: &str,
    max_bytes: u64,
    not_found_msg: Option<&str>,
) -> AppResult<Value> {
    let file = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => {
            if let Some(msg) = not_found_msg {
                return Err(AppError::InvalidInput(msg.into()));
            }
            return Err(zip::result::ZipError::FileNotFound.into());
        }
        Err(e) => return Err(e.into()),
    };
    if file.size() > max_bytes {
        return Err(AppError::InvalidInput(format!(
            "加载器安装包元数据文件 {name} 大小超出安全上限"
        )));
    }
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(AppError::InvalidInput(format!(
            "加载器安装包元数据文件 {name} 解压体积超出安全上限"
        )));
    }
    serde_json::from_slice(&buf).map_err(Into::into)
}

fn installer_metadata_from_zip(zip: &mut ZipArchive<File>) -> AppResult<(Value, Value)> {
    let ip = read_zip_json_bounded(
        zip,
        "install_profile.json",
        MAX_INSTALLER_JSON_BYTES,
        Some("加载器安装包缺少必需的 install_profile.json"),
    )?;
    if !ip.is_object() {
        return Err(AppError::InvalidInput(
            "无效的 install_profile.json 结构".into(),
        ));
    }
    let version: Value = if let Some(legacy) = ip.get("versionInfo") {
        legacy.clone()
    } else {
        let file = ip["json"]
            .as_str()
            .unwrap_or("version.json")
            .trim_start_matches('/');
        validate_installer_zip_entry(file)?;
        read_zip_json_bounded(zip, file, MAX_INSTALLER_JSON_BYTES, None)?
    };
    if !version.is_object() {
        return Err(AppError::InvalidInput("无效的加载器安装包版本清单".into()));
    }
    if let Some(mc) = version.get("mainClass") {
        if !mc.as_str().is_some_and(is_valid_java_class_name) {
            return Err(AppError::InvalidInput("加载器安装包 mainClass 无效".into()));
        }
    }
    Ok((ip, version))
}

/// Strictly validate a downloaded Forge / NeoForge installer archive:
/// - Verifies ZIP magic header, entry count, per-entry and total uncompressed size limits,
///   and rejects path-traversal entries.
/// - Requires `install_profile.json`, version manifest (`versionInfo` or `version.json`),
///   valid `mainClass`, non-empty `libraries`, and installer-specific metadata (`processors`
///   or legacy `versionInfo` with a non-empty existing `install.filePath`).
pub(crate) fn validate_downloaded_installer(path: &Path) -> AppResult<(Value, Value)> {
    let mut magic = [0u8; 4];
    let magic_ok = File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == *b"PK\x03\x04";
    if !magic_ok {
        return Err(AppError::InvalidInput(
            "加载器安装包不是有效的 ZIP/JAR 文件".into(),
        ));
    }

    let mut zip = ZipArchive::new(File::open(path)?)?;
    if zip.is_empty() {
        return Err(AppError::InvalidInput("加载器安装包为空归档".into()));
    }
    if zip.len() > MAX_INSTALLER_ZIP_ENTRIES {
        return Err(AppError::InvalidInput(format!(
            "加载器安装包条目数量超出安全上限 ({MAX_INSTALLER_ZIP_ENTRIES})"
        )));
    }
    let mut file_entry_names = std::collections::HashSet::with_capacity(zip.len());
    let mut total_uncompressed: u64 = 0;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let name = entry.name()?;
        validate_installer_zip_entry(name.as_ref())?;
        let entry_size = entry.size();
        if entry_size > MAX_INSTALLER_ENTRY_BYTES {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包条目 {name} 解压大小超出安全上限"
            )));
        }
        total_uncompressed = total_uncompressed
            .checked_add(entry_size)
            .ok_or_else(|| AppError::InvalidInput("加载器安装包总解压大小溢出".into()))?;
        if total_uncompressed > MAX_INSTALLER_TOTAL_BYTES {
            return Err(AppError::InvalidInput(
                "加载器安装包总解压大小超出安全上限".into(),
            ));
        }
        if !entry.is_dir() && !name.ends_with('/') {
            file_entry_names.insert(name.to_string());
        }
    }

    let (ip, version) = installer_metadata_from_zip(&mut zip)?;
    if !version
        .get("mainClass")
        .and_then(Value::as_str)
        .is_some_and(is_valid_java_class_name)
    {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少有效的 mainClass 启动入口".into(),
        ));
    }
    if !version
        .get("libraries")
        .and_then(Value::as_array)
        .is_some_and(|libs| !libs.is_empty())
    {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少有效的 libraries 清单".into(),
        ));
    }

    let is_modern = ip.get("processors").is_some_and(Value::is_array);
    let is_legacy = ip.get("versionInfo").is_some_and(Value::is_object);
    if !is_modern && !is_legacy {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少 processors 或 legacy versionInfo 结构".into(),
        ));
    }
    if is_legacy {
        let coord = ip
            .get("install")
            .and_then(|v| v.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if maven_name_to_rel_path(coord).is_none() {
            return Err(AppError::InvalidInput(
                "legacy 加载器安装包缺少合法的 install.path".into(),
            ));
        }
        let file_path = ip
            .get("install")
            .and_then(|v| v.get("filePath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::InvalidInput("legacy 加载器安装包缺少非空的 install.filePath".into())
            })?;
        validate_installer_zip_entry(file_path)?;
        if file_path.ends_with('/') || !file_entry_names.contains(file_path) {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包缺少 install.filePath 指向的文件: {file_path}"
            )));
        }
    } else if let Some(file_path) = ip
        .get("install")
        .and_then(|v| v.get("filePath"))
        .and_then(Value::as_str)
    {
        let file_path = file_path.trim();
        if file_path.is_empty() {
            return Err(AppError::InvalidInput(
                "加载器安装包 install.filePath 不能为空".into(),
            ));
        }
        validate_installer_zip_entry(file_path)?;
        if file_path.ends_with('/') || !file_entry_names.contains(file_path) {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包缺少 install.filePath 指向的文件: {file_path}"
            )));
        }
    }

    Ok((ip, version))
}

/// Validate that a parsed Forge/NeoForge installer matches the expected loader kind,
/// Minecraft version, and (when specified) exact loader version.
pub(crate) fn validate_installer_matches_target(
    ip: &Value,
    profile: &Value,
    expected_kind: &str,
    expected_mc: &str,
    expected_version: Option<&str>,
) -> AppResult<String> {
    if !matches!(expected_kind, "forge" | "neoforge") {
        return Err(AppError::InvalidInput(format!(
            "不支持的加载器类型: {expected_kind}"
        )));
    }
    let coords = [ip["install"]["path"].as_str(), ip["path"].as_str()];
    let mut declared_mcs: Vec<&str> = [
        ip["minecraft"].as_str(),
        ip["install"]["minecraft"].as_str(),
        profile["inheritsFrom"].as_str(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect();
    if expected_kind == "forge" {
        for coord in coords.into_iter().flatten() {
            if let Some(ver_part) = coord.strip_prefix("net.minecraftforge:forge:") {
                let ver_core = ver_part.split([':', '@']).next().unwrap_or("");
                if let Some((mc_part, _)) = ver_core.split_once('-') {
                    let mc_part = mc_part.trim();
                    if !mc_part.is_empty() {
                        declared_mcs.push(mc_part);
                    }
                }
            }
        }
    }
    if declared_mcs.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "安装包未声明目标 Minecraft 版本，无法校验是否匹配 {expected_mc}"
        )));
    }
    if declared_mcs.iter().any(|&v| v != expected_mc) {
        return Err(AppError::InvalidInput(format!(
            "安装包目标 Minecraft 版本与请求版本 ({expected_mc}) 不匹配"
        )));
    }

    let ids = [
        profile["id"].as_str(),
        ip["version"].as_str(),
        ip["install"]["version"].as_str(),
    ];
    let mut lib_names = profile["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["name"].as_str());
    let cross_loader = if expected_kind == "forge" {
        coords
            .into_iter()
            .flatten()
            .any(|c| c.starts_with("net.neoforged:"))
            || lib_names.any(|n| n.starts_with("net.neoforged:neoforge:"))
            || ids
                .into_iter()
                .flatten()
                .any(|id| id.to_ascii_lowercase().contains("neoforge"))
    } else {
        coords
            .into_iter()
            .flatten()
            .any(|c| c.starts_with("net.minecraftforge:"))
            || lib_names.any(|n| n.starts_with("net.minecraftforge:forge:"))
            || ids.into_iter().flatten().any(|id| {
                let lower = id.to_ascii_lowercase();
                lower.contains("forge") && !lower.contains("neoforge")
            })
    };
    if cross_loader {
        return Err(AppError::InvalidInput(format!(
            "安装包加载器类型与请求的 {expected_kind} 不匹配"
        )));
    }

    let resolved = loader_version(ip, profile, expected_kind, expected_mc)?;
    if let Some(req_ver) = expected_version.map(str::trim).filter(|s| !s.is_empty()) {
        if resolved != req_ver {
            return Err(AppError::InvalidInput(format!(
                "安装包解析出的 {expected_kind} 版本 ({resolved}) 与请求版本 ({req_ver}) 不匹配"
            )));
        }
    }
    Ok(resolved)
}

pub(crate) fn loader_version(
    ip: &Value,
    profile: &Value,
    kind: &str,
    mc: &str,
) -> AppResult<String> {
    let coord = if kind == "forge" {
        "net.minecraftforge:forge:"
    } else {
        "net.neoforged:neoforge:"
    };
    let prefix = format!("{mc}-");
    let from_coord = [ip["install"]["path"].as_str(), ip["path"].as_str()]
        .into_iter()
        .flatten()
        .chain(
            profile["libraries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["name"].as_str()),
        )
        .find_map(|s| s.strip_prefix(coord))
        .and_then(|s| s.split([':', '@']).next());
    let flag = if kind == "forge" {
        "--fml.forgeVersion"
    } else {
        "--fml.neoForgeVersion"
    };
    let from_args = profile["arguments"]["game"].as_array().and_then(|a| {
        a.windows(2)
            .find_map(|w| if w[0] == flag { w[1].as_str() } else { None })
    });
    let from_id = [
        profile["id"].as_str(),
        ip["version"].as_str(),
        ip["install"]["version"].as_str(),
    ]
    .into_iter()
    .flatten()
    .find_map(|id| {
        let id = id.strip_prefix(&prefix).unwrap_or(id);
        id.strip_prefix(kind)
            .map(|s| s.trim_start_matches('-'))
            .or_else(|| id.starts_with(|c: char| c.is_ascii_digit()).then_some(id))
    });
    let raw = from_coord.or(from_args).or(from_id).unwrap_or("");
    let v = raw.strip_prefix(&prefix).unwrap_or(raw);
    if v == mc
        || !v.starts_with(|c: char| c.is_ascii_digit())
        || !v
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        return Err(AppError::InvalidInput(format!(
            "无法识别 {kind} 安装包的真实版本号"
        )));
    }
    validate_version_id(v)?;
    Ok(v.to_owned())
}

pub(crate) fn processor_outputs(ip: &Value) -> AppResult<Vec<String>> {
    let mut outputs = vec![];
    let mut add = |token: &str| -> AppResult<()> {
        let value = if let Some(key) = token.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            ip["data"][key]["client"].as_str().unwrap_or("")
        } else {
            token
        };
        if let Some(coord) = value.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let (rel, _) = maven_name_to_rel_path(coord)
                .ok_or_else(|| AppError::InvalidInput(format!("非法补丁坐标：{coord}")))?;
            if rel.ends_with(".jar") && !outputs.contains(&rel) {
                outputs.push(rel);
            }
        }
        Ok(())
    };
    for key in ["{PATCHED}", "{MC_SRG}", "{MC_EXTRA}", "{MC_SLIM}"] {
        add(key)?;
    }
    for proc in ip["processors"].as_array().into_iter().flatten() {
        if proc["sides"]
            .as_array()
            .is_some_and(|a| !a.iter().any(|s| s == "client"))
        {
            continue;
        }
        if let Some(map) = proc["outputs"].as_object() {
            for key in map.keys() {
                add(key)?;
            }
        }
    }
    Ok(outputs)
}

pub(crate) fn bundled_artifacts(
    zip: &ZipArchive<File>,
    libs: &Path,
    ip: &Value,
) -> AppResult<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    if let Some(raw_file) = ip["install"]["filePath"].as_str() {
        let file = raw_file.trim();
        if file.is_empty() || file.ends_with('/') {
            return Err(AppError::InvalidInput(
                "加载器安装包 install.filePath 无效".into(),
            ));
        }
        let coord = ip["install"]["path"].as_str().unwrap_or("");
        let (rel, _) = maven_name_to_rel_path(coord)
            .ok_or_else(|| AppError::InvalidInput("缺少合法的 Forge install.path".into()))?;
        files.push((file.to_string(), safe_join_under(libs, &rel)?));
    }
    for name_res in zip.file_names() {
        let name = name_res?;
        if let Some(rel) = name
            .strip_prefix("maven/")
            .filter(|r| !r.is_empty() && !r.ends_with('/'))
        {
            files.push((name.to_string(), safe_join_under(libs, rel)?));
        }
    }

    Ok(files)
}

fn extract_forge_installer_into_version_with_expected(
    path: &Path,
    root: &Path,
    doc: &mut Value,
    mc: &str,
    kind: &str,
    expected_version: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> AppResult<String> {
    check_cancelled(cancel)?;
    let (ip, profile) = validate_downloaded_installer(path)?;
    let version = validate_installer_matches_target(&ip, &profile, kind, mc, expected_version)?;
    super::game_launcher::validate_metadata_paths(root, &profile)?;
    super::game_launcher::validate_metadata_paths(root, &ip)?;
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let libs = safe_join_under(root, "libraries")?;
    let files = bundled_artifacts(&zip, &libs, &ip)?;
    let outputs = processor_outputs(&ip)?;
    for rel in &outputs {
        safe_join_under(&libs, rel)?;
    }
    let mut total_extracted: u64 = 0;
    for (entry, dest) in files {
        check_cancelled(cancel)?;
        let source = zip.by_name(&entry)?;
        if let Some(p) = dest.parent() {
            fs::create_dir_all(p)?;
        }
        let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
        let copied = std::io::copy(
            &mut source.take(MAX_INSTALLER_ENTRY_BYTES + 1),
            &mut File::create_new(&tmp.0)?,
        )?;
        if copied > MAX_INSTALLER_ENTRY_BYTES {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包条目 {entry} 实际解压大小超出安全上限"
            )));
        }
        total_extracted = total_extracted
            .checked_add(copied)
            .ok_or_else(|| AppError::InvalidInput("加载器安装包解压总大小溢出".into()))?;
        if total_extracted > MAX_INSTALLER_TOTAL_BYTES {
            return Err(AppError::InvalidInput(
                "加载器安装包实际解压总大小超出安全上限".into(),
            ));
        }
        check_cancelled(cancel)?;
        fs::rename(&tmp.0, &dest)?;
    }
    merge_loader_profile_into_version(doc, mc, kind, &version, &profile);
    if let Some(p) = patch_mut(doc, kind) {
        p["processorOutputs"] = json!(outputs);
        p["hasPatchedOutput"] = json!(ip["data"]["PATCHED"]["client"]
            .as_str()
            .is_some_and(|s| s.starts_with('[') && s.ends_with(']')));
        p["processors"] = json!(ip["processors"].as_array().is_some_and(|a| !a.is_empty()));
    }
    Ok(version)
}

#[cfg(test)]
fn extract_forge_installer_into_version(
    path: &Path,
    root: &Path,
    doc: &mut Value,
    mc: &str,
    kind: &str,
) -> AppResult<String> {
    extract_forge_installer_into_version_with_expected(path, root, doc, mc, kind, None, None)
}

fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
async fn add_loader<F: Fn(ProgressEvent) + Sync>(
    client: &Client,
    root: &Path,
    doc: &mut Value,
    mc: &str,
    kind: &str,
    version: &str,
    local: Option<&Path>,
    mirror: &str,
    ctx: &DownloadContext,
    on_progress: &F,
) -> AppResult<(String, Option<TempFile>)> {
    ctx.checkpoint().await?;
    let cancel_flag = Some(ctx.cancel.as_ref());
    validate_version_id(mc)?;
    if local.is_none() {
        validate_version_id(version)?;
    }
    match kind {
        "fabric" | "quilt" if local.is_none() => {
            let url = format!("{}/{version}/profile/json", loader_url(kind, mc));
            let profile =
                fetch_json_cancellable(client, &urls_for(&url, mirror), Some((ctx, root))).await?;
            if !profile["mainClass"].is_string() {
                return Err(AppError::Other(format!("{kind} 配置无效")));
            }
            super::game_launcher::validate_metadata_paths(root, &profile)?;
            super::game_launcher::prepare_resources(
                ctx,
                client,
                root,
                &profile,
                mirror,
                host_arch(),
                |current, total, label| {
                    on_progress(ProgressEvent::new("install-version", current, total, label));
                },
            )
            .await?;
            merge_loader_profile_into_version(doc, mc, kind, version, &profile);
            Ok((version.into(), None))
        }
        "forge" | "neoforge" => {
            let mut downloaded_tmp: Option<TempFile> = None;
            let expected_ver = if local.is_none() { Some(version) } else { None };
            let path_buf: PathBuf = if let Some(path) = local {
                path.to_path_buf()
            } else {
                let tmp = TempFile(safe_join_under(
                    root,
                    &format!("{}.installer.jar", Uuid::new_v4()),
                )?);
                download_verified_installer(
                    ctx,
                    root,
                    kind,
                    mc,
                    version,
                    mirror,
                    &tmp.0,
                    "install-version",
                    &format!("正在下载 {kind} {version} 安装包"),
                    on_progress,
                )
                .await?;
                let p = tmp.0.clone();
                downloaded_tmp = Some(tmp);
                p
            };
            let ver = extract_forge_installer_into_version_with_expected(
                &path_buf,
                root,
                doc,
                mc,
                kind,
                expected_ver,
                cancel_flag,
            )?;
            Ok((ver, downloaded_tmp))
        }
        _ => Err(AppError::InvalidInput(format!("不支持此安装方式：{kind}"))),
    }
}

pub(crate) async fn install_new_version<F>(
    db: &Database,
    data_dir: &Path,
    req: &InstallVersionRequest,
    mirror: &str,
    ctx: &DownloadContext,
    on_progress: F,
) -> AppResult<InstallVersionResult>
where
    F: Fn(ProgressEvent) + Send + Sync + 'static,
{
    let start = Instant::now();
    let on_progress = Arc::new(on_progress);
    ctx.checkpoint().await?;

    let vname = req.version_name.trim();
    validate_version_id(&req.mc_version)?;
    let root = PathBuf::from(req.root_path.trim());
    let target = version_dir(&root, vname)?;
    if target.exists() {
        return Err(AppError::InvalidInput(format!("版本 {vname} 已存在")));
    }
    let kind = req
        .loader_kind
        .as_deref()
        .unwrap_or("none")
        .trim()
        .to_ascii_lowercase();
    let optifine = req
        .optifine_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if optifine.is_some() {
        check_optifine(&kind, false)?;
    }
    let versions = safe_join_under(&root, "versions")?;
    fs::create_dir_all(&versions)?;
    let stage = StagingDir::create(&versions)?;
    let ver_dir = &stage.0;

    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT)?;
    let mut notes = Vec::new();

    // 0. Auto-probe Minecraft & Maven mirror reachability (TTL-cached)
    on_progress(ProgressEvent::new(
        "install-version",
        1,
        100,
        "正在自动探测最佳下载镜像源...",
    ));
    let policy = ctx.scheduler.policy();
    let _ = futures_util::join!(
        super::mirror_router::probe_group(
            super::mirror_router::MirrorGroup::Minecraft,
            &policy,
            mirror,
        ),
        super::mirror_router::probe_group(
            super::mirror_router::MirrorGroup::Maven,
            &policy,
            mirror,
        ),
    );
    ctx.checkpoint().await?;

    // 1. Fetch manifest and locate target MC version JSON (0..=5%)
    on_progress(ProgressEvent::new(
        "install-version",
        2,
        100,
        format!("正在获取 Minecraft {} 元数据...", req.mc_version),
    ));

    let all_mc = fetch_mc_versions(&client, mirror, Some((ctx, &root))).await?;
    ctx.checkpoint().await?;
    let mc_entry = all_mc
        .into_iter()
        .find(|v| v.id == req.mc_version)
        .ok_or_else(|| AppError::NotFound(format!("未找到 Minecraft 版本 {}", req.mc_version)))?;

    let mut ver_doc = fetch_json_cancellable(
        &client,
        &urls_for(&mc_entry.url, mirror),
        Some((ctx, &root)),
    )
    .await?;
    if !ver_doc.is_object() {
        return Err(AppError::Other("无效的版本配置".into()));
    }
    super::game_launcher::validate_metadata_paths(&root, &ver_doc)?;
    ver_doc["id"] = json!(vname);
    ensure_patches_array(&mut ver_doc, &req.mc_version);
    let meta = &ver_doc["downloads"]["client"];
    let url = meta["url"]
        .as_str()
        .ok_or_else(|| AppError::Other("缺少客户端 JAR 下载地址".into()))?;

    // 2. Download Minecraft client core (5..=30%)
    let prog_client = on_progress.clone();
    download(
        ctx,
        &client,
        &urls_for(url, mirror),
        &safe_join_under(ver_dir, &format!("{vname}.jar"))?,
        meta,
        "install-version",
        "正在下载 Minecraft 客户端核心",
        &move |evt| {
            let scaled = 5 + ((evt.current.saturating_mul(25)) / evt.total.max(1)).min(25);
            prog_client(ProgressEvent::new(
                "install-version",
                scaled,
                100,
                evt.label,
            ));
        },
        Some(&versions),
    )
    .await?;
    ctx.checkpoint().await?;

    // Generated Forge coordinates may only become available at first launch.
    // Resolve the base dependencies separately from the loader profile.
    super::game_launcher::prepare_resources(
        ctx,
        &client,
        &root,
        &ver_doc,
        mirror,
        host_arch(),
        |_, _, label| {
            on_progress(ProgressEvent::new("install-version", 30, 100, label));
        },
    )
    .await?;

    // 3. Loader integration + optional Forge/NeoForge processor patching (30..=90%)
    if !kind.is_empty() && kind != "none" {
        let version = req.loader_version.as_deref().unwrap_or("").trim();
        on_progress(ProgressEvent::new(
            "install-version",
            31,
            100,
            format!("正在准备 {kind} {version} 加载器..."),
        ));
        let prog_loader = on_progress.clone();
        let (installed, installer_tmp) = add_loader(
            &client,
            &root,
            &mut ver_doc,
            &req.mc_version,
            &kind,
            version,
            None,
            mirror,
            ctx,
            &move |evt| {
                let scaled = 31 + ((evt.current.saturating_mul(12)) / evt.total.max(1)).min(12);
                prog_loader(ProgressEvent::new(
                    "install-version",
                    scaled,
                    100,
                    evt.label,
                ));
            },
        )
        .await?;
        ctx.checkpoint().await?;
        on_progress(ProgressEvent::new(
            "install-version",
            45,
            100,
            format!("已解析 {kind} {installed} 配置文件"),
        ));
        notes.push(format!("已集成 {kind} {installed}"));
        if let Some((lk, lv, _)) =
            super::game_launcher::detect_missing_forge_processor(&ver_doc, &root)?
        {
            match super::game_launcher::pick_best_java(
                db,
                data_dir,
                &req.mc_version,
                None,
                &ver_doc,
            ) {
                Ok(java) => {
                    on_progress(ProgressEvent::new(
                        "install-version",
                        46,
                        100,
                        format!("正在初始化 {lk} {lv} 补丁运行库..."),
                    ));
                    let prog_patch = on_progress.clone();
                    super::game_launcher::run_forge_installer_headless(
                        ctx,
                        &java.path,
                        &root,
                        &lk,
                        &lv,
                        &req.mc_version,
                        mirror,
                        Some(vname),
                        installer_tmp.as_ref().map(|t| t.0.as_path()),
                        move |pct, label, detail| {
                            let scaled = 46 + ((pct.saturating_mul(44)) / 100).min(44);
                            prog_patch(
                                ProgressEvent::new("install-version", scaled, 100, label)
                                    .with_detail(detail),
                            );
                        },
                    )
                    .await
                    .map_err(|err| check_cancelled(Some(&ctx.cancel)).err().unwrap_or(err))?;
                    ctx.checkpoint().await?;
                    if super::game_launcher::detect_missing_forge_processor(&ver_doc, &root)?
                        .is_some()
                    {
                        return Err(AppError::Other(format!("{lk} 安装器未生成所需客户端补丁")));
                    }
                    notes.push(format!("已初始化 {lk} 客户端补丁"));
                }
                Err(AppError::InvalidInput(reason)) => {
                    notes.push(format!("警告：{reason}。首次启动时需补齐 {lk} 补丁"))
                }
                Err(e) => return Err(e),
            }
        }
        drop(installer_tmp);
    }

    ctx.checkpoint().await?;
    let mods_dir = safe_join_under(if req.isolated { ver_dir } else { &root }, "mods")?;
    fs::create_dir_all(&mods_dir)?;
    let mut pending = None;
    if let Some(ver) = optifine {
        ctx.checkpoint().await?;
        let prog_of = on_progress.clone();
        pending = install_optifine(
            &client,
            &root,
            &mods_dir,
            req.isolated,
            &mut ver_doc,
            &req.mc_version,
            ver,
            None,
            matches!(kind.as_str(), "forge" | "neoforge"),
            ctx,
            &move |evt| {
                let scaled = 90 + ((evt.current.saturating_mul(6)) / evt.total.max(1)).min(6);
                prog_of(ProgressEvent::new(
                    "install-version",
                    scaled,
                    100,
                    evt.label,
                ));
            },
        )
        .await?;
        notes.push(format!("已安装 OptiFine {ver}"));
    }

    on_progress(ProgressEvent::new(
        "install-version",
        97,
        100,
        format!("正在写入版本 {vname} 配置..."),
    ));
    ctx.checkpoint().await?;
    write_version_json(
        &safe_join_under(ver_dir, &format!("{vname}.json"))?,
        &ver_doc,
    )?;
    ctx.begin_commit().await?;
    if target.exists() {
        return Err(AppError::InvalidInput(format!("版本 {vname} 已存在")));
    }
    stage.commit(&target, Some(&ctx.cancel))?;
    if let Some(mut guard) = pending {
        guard.commit();
    }
    let ver_dir = target;
    let mods_dir = if req.isolated {
        ver_dir.join("mods")
    } else {
        mods_dir
    };

    // 7. Optionally create (or reuse) a linked CraftShelf Mod Preset and bind game_mods_dir
    let created_preset_id = if req.create_preset {
        let preset_loader = req
            .loader_kind
            .as_deref()
            .filter(|s| !s.is_empty() && *s != "none")
            .unwrap_or("mixed")
            .to_string();
        let existing_preset = db.list_presets().ok().and_then(|list| {
            list.into_iter()
                .find(|p| p.name.eq_ignore_ascii_case(vname))
        });
        let preset = if let Some(existing) = existing_preset {
            Ok(existing)
        } else {
            db.create_preset(&CreatePresetInput {
                name: vname.to_string(),
                description: format!("绑定自游戏版本 {vname} (MC {})", req.mc_version),
                mc_version: req.mc_version.clone(),
                loader: preset_loader,
                accent_color: "#10B981".to_string(),
            })
        };
        match preset {
            Ok(preset) => {
                if let Err(e) = db
                    .set_setting("game_mods_dir", Some(&mods_dir.to_string_lossy()))
                    .and_then(|_| db.set_setting("active_preset_id", Some(&preset.id)))
                {
                    notes.push(format!("版本已安装，绑定预设失败：{e}"));
                }
                Some(preset.id)
            }
            Err(e) => {
                notes.push(format!("版本已安装，创建预设失败：{e}"));
                None
            }
        }
    } else {
        None
    };

    on_progress(ProgressEvent::new(
        "install-version",
        100,
        100,
        format!("版本 {vname} 安装完成"),
    ));

    Ok(InstallVersionResult {
        version_id: vname.to_string(),
        version_dir: ver_dir.to_string_lossy().to_string(),
        mods_dir: mods_dir.to_string_lossy().to_string(),
        created_preset_id,
        notes,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn check_optifine(loader: &str, as_mod: bool) -> AppResult<()> {
    if !as_mod && matches!(loader, "fabric" | "quilt") {
        return Err(AppError::InvalidInput(
            "Fabric / Quilt 不支持独立 OptiFine 补丁，请使用兼容的渲染模组。".into(),
        ));
    }
    Ok(())
}

fn split_optifine_version(ver: &str) -> AppResult<(&str, &str)> {
    let (kind, patch) = ver
        .split_once('/')
        .or_else(|| {
            ver.rsplit_once('_').filter(|(_, right)| {
                right
                    .get(..3)
                    .is_some_and(|p| p.eq_ignore_ascii_case("pre"))
            })
        })
        .or_else(|| ver.strip_prefix("HD_U_").map(|p| ("HD_U", p)))
        .or_else(|| ver.split_once('_'))
        .unwrap_or(("HD_U", ver));
    validate_version_id(kind)?;
    validate_version_id(patch)?;
    Ok((kind, patch))
}

struct PendingMod(Option<PathBuf>);
impl PendingMod {
    fn commit(&mut self) {
        self.0 = None;
    }
}
impl Drop for PendingMod {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn install_optifine<F: Fn(ProgressEvent) + Sync>(
    client: &Client,
    root: &Path,
    mods: &Path,
    isolated: bool,
    doc: &mut Value,
    mc: &str,
    ver: &str,
    local: Option<&Path>,
    as_mod: bool,
    ctx: &DownloadContext,
    on_progress: &F,
) -> AppResult<Option<PendingMod>> {
    ctx.checkpoint().await?;
    let cancel = Some(ctx.cancel.as_ref());
    validate_version_id(mc)?;
    let (kind, patch) = split_optifine_version(ver)?;
    let version = format!("{kind}_{patch}");
    let name = local
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .filter(|n| {
            n.to_ascii_lowercase().starts_with("optifine")
                && n.to_ascii_lowercase().ends_with(".jar")
        })
        .map(str::to_owned)
        .unwrap_or_else(|| format!("OptiFine_{mc}_{version}.jar"));
    validate_version_id(&name)?;
    let dest = if as_mod {
        let path = safe_join_under(mods, &name)?;
        if path.exists() {
            return Err(AppError::InvalidInput(format!(
                "文件 {name} 已存在，无法确认归属，请先移除旧文件"
            )));
        }
        path
    } else {
        safe_join_under(
            root,
            &format!("libraries/optifine/OptiFine/{mc}_{version}/OptiFine-{mc}_{version}.jar"),
        )?
    };
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
    if let Some(path) = local {
        std::io::copy(&mut File::open(path)?, &mut File::create_new(&tmp.0)?)?;
    } else {
        download(
            ctx,
            client,
            &[format!("{BMCLAPI_BASE}/optifine/{mc}/{kind}/{patch}")],
            &tmp.0,
            &json!({"verifyZip":true}),
            "install-version",
            "正在下载 OptiFine",
            on_progress,
            None,
        )
        .await?;
    }
    check_cancelled(cancel)?;
    ZipArchive::new(File::open(&tmp.0)?)?;
    if as_mod {
        let hash = file_sha1(&tmp.0)?;
        check_cancelled(cancel)?;
        // create_new prevents concurrent installs from claiming another version's shared file.
        let mut out = File::create_new(&dest)?;
        let pending = PendingMod(Some(dest));
        let copied = std::io::copy(&mut File::open(&tmp.0)?, &mut out);
        drop(out);
        copied?;
        upsert_patch_entry(doc, mc, "optifine", &version);
        if let Some(p) = patch_mut(doc, "optifine") {
            p["fileName"] = json!(name);
            p["isolated"] = json!(isolated);
            p["fileSha1"] = json!(hash);
        }
        Ok(Some(pending))
    } else {
        check_cancelled(cancel)?;
        fs::rename(&tmp.0, dest)?;
        patch_version_doc_optifine(doc, mc, &version);
        Ok(None)
    }
}

pub(crate) async fn attach_addon_cancellable<F: Fn(ProgressEvent) + Sync>(
    req: &AttachAddonRequest,
    mirror: &str,
    ctx: &DownloadContext,
    on_progress: F,
) -> AppResult<AddonOpResult> {
    ctx.checkpoint().await?;
    let root = PathBuf::from(req.root_path.trim());
    let dir = version_dir(&root, &req.version_id)?;
    let path = safe_join_under(&dir, &format!("{}.json", req.version_id))?;
    let mut doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
    if !doc.is_object() {
        return Err(AppError::InvalidInput("无效版本配置".into()));
    }
    super::game_launcher::validate_metadata_paths(&root, &doc)?;
    let info = super::version_scanner::scan_installed_versions(&root, &[], None)?
        .into_iter()
        .find(|v| v.id == req.version_id)
        .ok_or_else(|| AppError::NotFound(format!("未能解析版本 {}", req.version_id)))?;
    let mc = &info.mc_version;
    let kind = req.addon_kind.trim().to_ascii_lowercase();
    let local = req.local_installer_path.as_deref().map(Path::new);
    if local.is_some_and(|p| !p.is_file()) {
        return Err(AppError::NotFound("本地安装包不存在".into()));
    }
    let ver = req
        .addon_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT)?;
    let mut pending = None;
    let version = if kind == "optifine" {
        let mode = req.install_mode.as_deref().unwrap_or("auto");
        let as_mod = mode == "mod_jar"
            || (mode == "auto"
                && info
                    .addons
                    .iter()
                    .any(|a| matches!(a.kind.as_str(), "forge" | "neoforge")));
        for a in &info.addons {
            check_optifine(&a.kind, as_mod)?;
        }
        if patch_mut(&mut doc, "optifine").is_some_and(|p| p["fileName"].is_string()) {
            return Err(AppError::InvalidInput(
                "请先卸载已有的 OptiFine 模组，以免重复加载".into(),
            ));
        }
        let version = ver
            .or_else(|| {
                local?
                    .file_stem()?
                    .to_str()
                    .map(|s| s.strip_prefix(&format!("OptiFine_{mc}_")).unwrap_or(s))
            })
            .ok_or_else(|| AppError::InvalidInput("请选择 OptiFine 版本".into()))?;
        let mods = safe_join_under(if info.is_isolated { &dir } else { &root }, "mods")?;
        if as_mod {
            remove_addon_from_version_doc(&mut doc, "optifine");
        }
        pending = install_optifine(
            &client,
            &root,
            &mods,
            info.is_isolated,
            &mut doc,
            mc,
            version,
            local,
            as_mod,
            ctx,
            &on_progress,
        )
        .await?;
        version.to_owned()
    } else {
        if info
            .addons
            .iter()
            .any(|a| a.kind == "optifine" && a.install_mode == "version_json")
        {
            check_optifine(&kind, false)?;
        }
        add_loader(
            &client,
            &root,
            &mut doc,
            mc,
            &kind,
            ver.unwrap_or(""),
            local,
            mirror,
            ctx,
            &on_progress,
        )
        .await?
        .0
    };
    ctx.checkpoint().await?;
    // Keep the original in place until the atomic rename. Only this attempt's
    // backup can be discarded on cancellation, never a previous .orig.json.
    let tmp = prepare_version_json(&path, &doc)?;
    let backup = create_version_backup(&path)?;
    on_progress(
        ProgressEvent::new("attach-addon", 99, 100, format!("正在写入 {kind} 配置..."))
            .with_stage("commit"),
    );
    if let Err(err) = ctx.begin_commit().await {
        if let Some(backup) = backup {
            fs::remove_file(backup)?;
        }
        return Err(err);
    }
    fs::rename(&tmp.0, &path)?;
    if let Some(mut guard) = pending {
        guard.commit();
    }
    Ok(AddonOpResult {
        version_id: req.version_id.clone(),
        addon_kind: kind.clone(),
        message: format!("已安装 {kind} {version}，原配置已备份"),
    })
}

pub fn remove_addon_from_version(
    root_path: &Path,
    version_id: &str,
    addon_kind: &str,
) -> AppResult<AddonOpResult> {
    let dir = version_dir(root_path, version_id)?;
    let path = safe_join_under(&dir, &format!("{version_id}.json"))?;
    let mut doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let kind = addon_kind.trim().to_ascii_lowercase();
    let mut owned = None;
    if kind == "optifine" {
        if let Some(p) = patch_mut(&mut doc, "optifine") {
            if let Some(name) = p["fileName"].as_str() {
                validate_version_id(name)?;
                let lower = name.to_ascii_lowercase();
                if !lower.starts_with("optifine") || !lower.ends_with(".jar") {
                    return Err(AppError::InvalidInput("无效的 OptiFine 文件记录".into()));
                }
                let isolated = p["isolated"]
                    .as_bool()
                    .unwrap_or_else(|| dir.join("mods").is_dir());
                let target = safe_join_under(
                    if isolated { &dir } else { root_path },
                    &format!("mods/{name}"),
                )?;
                if target.is_file() {
                    if let Some(hash) = p["fileSha1"].as_str() {
                        if !file_sha1(&target)?.eq_ignore_ascii_case(hash) {
                            return Err(AppError::InvalidInput(
                                "OptiFine 文件已被替换，拒绝删除".into(),
                            ));
                        }
                    }
                    owned = Some(target);
                }
            }
        }
    }
    if !remove_addon_from_version_doc(&mut doc, &kind) {
        return Err(AppError::NotFound(format!(
            "未找到 {kind} 安装记录，已保留 mods 中的文件"
        )));
    }
    backup_version_json(&path)?;
    if let Some(file) = owned {
        let tmp = file.with_file_name(format!("{}.remove.tmp", Uuid::new_v4()));
        fs::rename(&file, &tmp)?;
        if let Err(e) = write_version_json(&path, &doc) {
            fs::rename(tmp, file)?;
            return Err(e);
        }
        fs::remove_file(tmp)?;
    } else {
        write_version_json(&path, &doc)?;
    }
    Ok(AddonOpResult {
        version_id: version_id.into(),
        addon_kind: kind.clone(),
        message: format!("已从 {version_id} 移除 {kind}，原配置已备份"),
    })
}

#[cfg(test)]
mod installer_regressions {
    use super::*;

    #[test]
    fn scheduled_download_validates_hashes_archive_and_limit_before_publication() -> AppResult<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("source.jar");
        build_test_zip(&source, &[("manifest", b"data")])?;
        let dest = root.path().join("client.jar");
        let bytes = fs::read(&source)?;
        let valid =
            json!({"sha1":file_sha1(&source)?,"sha256":file_sha256(&source)?,"size":bytes.len()});
        let mut bad = valid.clone();
        bad["sha1"] = json!("0".repeat(40));
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let url = format!("http://{}/client.jar", listener.local_addr()?);
        let worker = std::thread::spawn(move || {
            for body in [
                bytes.as_slice(),
                bytes.as_slice(),
                b"invalid archive",
                bytes.as_slice(),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = [0; 2048];
                assert!(socket.read(&mut request).unwrap() > 0);
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                let _ = socket.write_all(body);
            }
        });
        let scheduler = Arc::new(
            DownloadScheduler::new(DownloadPolicy {
                max_retries: 0,
                proxy_mode: ProxyMode::Direct,
                ..Default::default()
            })
            .with_allow_http_loopback(true),
        );
        let client = scheduler.build_client("test")?;
        let ctx = DownloadContext::standalone(scheduler.clone(), Arc::default());
        tauri::async_runtime::block_on(async {
            for (meta, ok) in [(valid, true), (bad, false), (Value::Null, false)] {
                let result = download(
                    &ctx,
                    &client,
                    std::slice::from_ref(&url),
                    &dest,
                    &meta,
                    "",
                    "",
                    &|_| {},
                    None,
                )
                .await;
                assert_eq!(result.is_ok(), ok, "{result:?}");
                assert_eq!(fs::read(&dest)?, fs::read(&source)?);
            }
            let request = DownloadRequest {
                id: "limited".into(),
                url,
                dest_path: root.path().join("limited"),
                ..Default::default()
            };
            assert!(matches!(
                ctx.transfer(&client, request, Some(2), None).await,
                Err(AppError::InvalidInput(_))
            ));
            assert!(!ctx.cancel.load(Ordering::Acquire));
            assert!(!root.path().join("limited").exists());
            Ok::<(), AppError>(())
        })?;
        worker.join().unwrap();
        assert_eq!(scheduler.peak_active_count(), 1);
        assert_eq!(scheduler.active_count(), 0);
        Ok(())
    }

    #[test]
    fn installer_mirror_requires_official_digest() -> AppResult<()> {
        for kind in ["forge", "neoforge"] {
            let only = InstallerVerification::OfficialSourceStructureOnly;
            let official = official_installer_url(kind, "1.21.1", "21.1.72");
            for preferred in ["official", "bmclapi"] {
                assert_eq!(
                    only.sources(kind, "1.21.1", "21.1.72", preferred)?,
                    vec![official.clone()]
                );
            }
            for checksum in [
                InstallerChecksum::Sha1("a".repeat(40)),
                InstallerChecksum::Sha256("b".repeat(64)),
            ] {
                let urls = InstallerVerification::OfficialDigest(checksum)
                    .sources(kind, "1.21.1", "21.1.72", "bmclapi")?;
                assert!(urls[0].starts_with(BMCLAPI_BASE));
                assert_eq!(urls[1], official);
            }
            assert!(official_maven_url(&validate_installer_url(&official)?));
        }
        for url in [
            BMCLAPI_BASE,
            "https://edge.example.org/",
            "https://maven.minecraftforge.net:8443/",
            "https://maven.neoforged.net.evil.example/",
        ] {
            assert!(!official_maven_url(&reqwest::Url::parse(url).unwrap()));
        }
        Ok(())
    }

    #[test]
    fn cancelled_metadata_fetch_skips_all_mirrors() -> AppResult<()> {
        let root = tempfile::tempdir()?;
        let ctx = DownloadContext::standalone(
            Arc::new(DownloadScheduler::new(Default::default())),
            Arc::new(AtomicBool::new(true)),
        );
        let client = catalog_client(Some(&ctx.scheduler))?;
        let result = tauri::async_runtime::block_on(fetch_json_cancellable(
            &client,
            &["invalid-url".into()],
            Some((&ctx, root.path())),
        ));
        assert!(matches!(result, Err(AppError::Cancelled(_))));
        Ok(())
    }

    #[test]
    fn cancelled_version_commit_discards_staged_files() -> AppResult<()> {
        let versions = tempfile::tempdir()?;
        let stage = StagingDir::create(versions.path())?;
        let target = versions.path().join("v");
        fs::write(stage.0.join("v.jar"), b"client")?;
        fs::write(stage.0.join("v.json"), b"{}")?;
        let result = stage.commit(&target, Some(&AtomicBool::new(true)));
        assert!(matches!(result, Err(AppError::Cancelled(_))));
        assert_eq!(fs::read_dir(versions.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn cancelled_addon_preserves_current_json_and_existing_backup() -> AppResult<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("versions/v");
        fs::create_dir_all(&dir)?;
        let original = br#"{ "id": "1.20.1", "mainClass": "net.minecraft.client.main.Main" }"#;
        fs::write(dir.join("v.json"), original)?;
        fs::write(dir.join("v.orig.json"), b"older")?;
        let jar = root.path().join("OptiFine_test.jar");
        build_test_zip(&jar, &[("test", b"data")])?;
        let req = AttachAddonRequest {
            root_path: root.path().to_string_lossy().into_owned(),
            version_id: "v".into(),
            addon_kind: "optifine".into(),
            addon_version: Some("HD_U_I5".into()),
            install_mode: Some("mod_jar".into()),
            local_installer_path: Some(jar.to_string_lossy().into_owned()),
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = DownloadContext::standalone(
            Arc::new(DownloadScheduler::new(DownloadPolicy::default())),
            cancel.clone(),
        );
        let result = tauri::async_runtime::block_on(attach_addon_cancellable(
            &req,
            "official",
            &ctx,
            |event| {
                if event.stage.as_deref() == Some("commit") {
                    assert!(root.path().join("mods/OptiFine_test.jar").is_file());
                    cancel.store(true, Ordering::Release);
                }
            },
        ));
        assert!(matches!(result, Err(AppError::Cancelled(_))), "{result:?}");
        assert_eq!(fs::read(dir.join("v.json"))?, original);
        assert_eq!(fs::read(dir.join("v.orig.json"))?, b"older");
        assert_eq!(fs::read_dir(&dir)?.count(), 2);
        assert_eq!(fs::read_dir(root.path().join("mods"))?.count(), 0);
        assert!(jar.exists());
        Ok(())
    }

    #[test]
    fn upgrade_preserves_option_value_pairs() {
        let mut doc = json!({"arguments":{"game":["--username","Alex"],"jvm":["-Xss1M"]}});
        for version in ["1", "2", "2"] {
            let profile = json!({"libraries":[{"name":format!("net.neoforged:neoforge:{version}")},{"name":format!("a:helper:{version}")}],
                "arguments":{"jvm":["--add-opens","a/b=x","--add-opens","c/d=x","--add-exports","a/b=x"],
                    "game":["--launchTarget","client","--fml.neoForgeVersion",version]}});
            merge_loader_profile_into_version(&mut doc, "1.21.1", "neoforge", version, &profile);
        }
        assert_eq!(
            doc["arguments"]["jvm"],
            json!([
                "-Xss1M",
                "--add-opens",
                "a/b=x",
                "--add-opens",
                "c/d=x",
                "--add-exports",
                "a/b=x"
            ])
        );
        assert_eq!(
            doc["libraries"],
            json!([{"name":"net.neoforged:neoforge:2"},{"name":"a:helper:2"}])
        );
        assert!(remove_addon_from_version_doc(&mut doc, "neoforge"));
        assert_eq!(doc["arguments"]["game"], json!(["--username", "Alex"]));
        assert_eq!(doc["arguments"]["jvm"], json!(["-Xss1M"]));
    }

    #[test]
    fn checks_hash_size_and_utf8() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("asset");
        fs::write(&path, b"abc")?;
        let expected = json!({"size":3,"sha1":"a9993e364706816aba3e25717850c26c9cd0d89d"});
        assert!(verified(&path, &expected)?);
        fs::write(&path, b"abd")?;
        assert!(!verified(&path, &expected)?);
        assert!(!valid_hash(&format!("中{}", "0".repeat(37))));
        fs::write(
            &path,
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
        )?;
        assert_eq!(
            file_sha1(&path)?,
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        Ok(())
    }

    #[test]
    fn legacy_forge_extracts_install_path() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("installer.jar");
        let mut zip = zip::ZipWriter::new(File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default();
        let coord = "net.minecraftforge:forge:1.12.2-14.23.5.2860";
        zip.add_directory("maven/", options)?;
        zip.start_file("install_profile.json", options)?;
        serde_json::to_writer(
            &mut zip,
            &json!({"install":{"path":coord,"filePath":"universal.jar"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":coord}]}}),
        )?;
        zip.start_file("universal.jar", options)?;
        zip.write_all(b"legacy")?;
        zip.finish()?;
        let mut doc = json!({});
        assert_eq!(
            extract_forge_installer_into_version(&path, dir.path(), &mut doc, "1.12.2", "forge")?,
            "14.23.5.2860"
        );
        assert_eq!(
            fs::read(
                dir.path()
                    .join("libraries")
                    .join(maven_name_to_rel_path(coord).unwrap().0)
            )?,
            b"legacy"
        );
        Ok(())
    }
    #[test]
    fn uninstall_preserves_shared_jars_and_forge() -> AppResult<()> {
        let root = tempfile::tempdir()?;
        let version = root.path().join("versions/v");
        let mods = root.path().join("mods");
        fs::create_dir_all(&version)?;
        fs::create_dir_all(&mods)?;
        fs::write(mods.join("OptiFine_owned.jar"), b"mine")?;
        fs::write(mods.join("OptiFine_other.jar"), b"other")?;
        let file = version.join("v.json");
        write_version_json(
            &file,
            &json!({"mainClass":"net.minecraft.launchwrapper.Launch","patches":[{"id":"forge"},{"id":"optifine","fileName":"OptiFine_owned.jar","isolated":false}]}),
        )?;
        remove_addon_from_version(root.path(), "v", "optifine")?;
        assert!(!mods.join("OptiFine_owned.jar").exists());
        assert!(mods.join("OptiFine_other.jar").exists());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(file)?)?["mainClass"],
            "net.minecraft.launchwrapper.Launch"
        );
        Ok(())
    }

    #[test]
    fn optifine_preview_split_and_descending_sort_order() -> AppResult<()> {
        assert_eq!(split_optifine_version("HD_U_J1_pre9")?, ("HD_U_J1", "pre9"));
        assert_eq!(split_optifine_version("HD_U_J1")?, ("HD_U", "J1"));
        assert_eq!(split_optifine_version("HD_U_J1/pre9")?, ("HD_U_J1", "pre9"));
        assert_eq!(split_optifine_version("HD_U_I6")?, ("HD_U", "I6"));
        assert_eq!(
            split_optifine_version("HD_U_G9_PRE32")?,
            ("HD_U_G9", "PRE32")
        );

        let mut list = vec![
            json!({"type": "HD_U_J1", "patch": "pre9"}),
            json!({"type": "HD_U_J1", "patch": "pre10"}),
            json!({"type": "HD_U_J1", "patch": "pre15"}),
            json!({"type": "HD_U", "patch": "J1"}),
            json!({"type": "HD_U", "patch": "I6"}),
            json!({"type": "HD_U", "patch": "J2"}),
        ];
        sort_optifine_items(&mut list);
        let ordered: Vec<String> = list
            .iter()
            .map(|v| {
                format!(
                    "{}/{}",
                    v["type"].as_str().unwrap(),
                    v["patch"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(
            ordered,
            vec![
                "HD_U/J2",
                "HD_U/J1",
                "HD_U_J1/pre15",
                "HD_U_J1/pre10",
                "HD_U_J1/pre9",
                "HD_U/I6",
            ]
        );
        Ok(())
    }

    fn build_test_zip(path: &Path, entries: &[(&str, &[u8])]) -> AppResult<()> {
        let mut zip = zip::ZipWriter::new(File::create(path)?);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, options)?;
            zip.write_all(data)?;
        }
        zip.finish()?;
        Ok(())
    }

    #[test]
    fn installer_url_whitelist_enforcement() {
        assert!(validate_installer_url(
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.72/neoforge-21.1.72-installer.jar"
        )
        .is_ok());
        assert!(validate_installer_url(
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.3.0/forge-1.20.1-47.3.0-installer.jar"
        )
        .is_ok());
        assert!(validate_installer_url(
            "https://bmclapi2.bangbang93.com/neoforge/version/21.1.72/download/installer.jar"
        )
        .is_ok());
        assert!(validate_installer_url(
            "https://files.minecraftforge.net/maven/net/minecraftforge/forge/test.jar"
        )
        .is_ok());

        // Reject HTTP, untrusted domains, credentials, custom ports, and backslashes
        assert!(validate_installer_url("http://maven.neoforged.net/installer.jar").is_err());
        assert!(validate_installer_url("https://evil.example.com/installer.jar").is_err());
        assert!(validate_installer_url("https://user:pass@maven.neoforged.net/a.jar").is_err());
        assert!(validate_installer_url("https://maven.neoforged.net:8443/a.jar").is_err());
        assert!(validate_installer_url("https://maven.neoforged.net/a\\b.jar").is_err());

        // Post-redirect final URLs allow HTTPS OpenBMCLAPI edge nodes, reject HTTP downgrade & credentials
        let edge_https =
            reqwest::Url::parse("https://edge-01.openbmclapi.example/file.jar").unwrap();
        let edge_http = reqwest::Url::parse("http://edge-01.openbmclapi.example/file.jar").unwrap();
        let edge_creds =
            reqwest::Url::parse("https://user:pass@edge-01.openbmclapi.example/file.jar").unwrap();
        assert!(validate_installer_final_url(&edge_https).is_ok());
        assert!(validate_installer_final_url(&edge_http).is_err());
        assert!(validate_installer_final_url(&edge_creds).is_err());
    }

    #[test]
    fn downloaded_installer_zip_and_manifest_validation() -> AppResult<()> {
        let dir = tempfile::tempdir()?;

        // 1. Valid modern NeoForge installer
        let modern = dir.path().join("modern.jar");
        build_test_zip(
            &modern,
            &[
                (
                    "install_profile.json",
                    br#"{"spec":1,"processors":[],"json":"/version.json"}"#,
                ),
                (
                    "version.json",
                    br#"{"id":"neoforge-21.1.72","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
                ),
            ],
        )?;
        assert!(validate_downloaded_installer(&modern).is_ok());
        assert!(verified(&modern, &json!({"installer": true}))?);
        assert!(verified_cached(&modern, &json!({"installer": true}))?);

        // 2. Valid legacy Forge installer
        let legacy = dir.path().join("legacy.jar");
        build_test_zip(
            &legacy,
            &[
                (
                    "install_profile.json",
                    br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":"universal.jar"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
                ),
                ("universal.jar", b"jar-bytes"),
            ],
        )?;
        assert!(validate_downloaded_installer(&legacy).is_ok());

        // 3. Non-ZIP file rejected
        let not_zip = dir.path().join("not_zip.jar");
        fs::write(&not_zip, b"not a zip archive")?;
        assert!(validate_downloaded_installer(&not_zip).is_err());

        // 4. Missing install_profile.json rejected
        let no_ip = dir.path().join("no_ip.jar");
        build_test_zip(
            &no_ip,
            &[(
                "version.json",
                br#"{"mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"a:b:1"}]}"#,
            )],
        )?;
        assert!(validate_downloaded_installer(&no_ip).is_err());

        // 5. Missing mainClass rejected
        let no_main = dir.path().join("no_main.jar");
        build_test_zip(
            &no_main,
            &[
                ("install_profile.json", br#"{"processors":[]}"#),
                ("version.json", br#"{"libraries":[{"name":"a:b:1"}]}"#),
            ],
        )?;
        assert!(validate_downloaded_installer(&no_main).is_err());

        // 6. Invalid mainClass rejected (spaces, leading/trailing whitespace, digit-leading segment)
        for bad_mc in [
            br#"{"mainClass":"bad class name","libraries":[{"name":"a:b:1"}]}"#.as_slice(),
            br#"{"mainClass":" net.minecraft.client.main.Main\n","libraries":[{"name":"a:b:1"}]}"#
                .as_slice(),
            br#"{"mainClass":"123.Invalid","libraries":[{"name":"a:b:1"}]}"#.as_slice(),
        ] {
            let bad_main = dir.path().join("bad_main.jar");
            build_test_zip(
                &bad_main,
                &[
                    ("install_profile.json", br#"{"processors":[]}"#),
                    ("version.json", bad_mc),
                ],
            )?;
            assert!(validate_downloaded_installer(&bad_main).is_err());
        }

        // 7. Zip-slip entry rejected
        let slip = dir.path().join("slip.jar");
        build_test_zip(
            &slip,
            &[
                ("install_profile.json", br#"{"processors":[]}"#),
                (
                    "version.json",
                    br#"{"mainClass":"net.minecraft.client.main.Main","libraries":[{"name":"a:b:1"}]}"#,
                ),
                ("../evil.jar", b"evil"),
            ],
        )?;
        assert!(validate_downloaded_installer(&slip).is_err());

        // 8. Missing referenced install.filePath rejected
        let missing_fp = dir.path().join("missing_fp.jar");
        build_test_zip(
            &missing_fp,
            &[(
                "install_profile.json",
                br#"{"install":{"filePath":"universal.jar"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"a:b:1"}]}}"#,
            )],
        )?;
        assert!(validate_downloaded_installer(&missing_fp).is_err());

        // 9. Unsafe ip["json"] path rejected
        let bad_json_path = dir.path().join("bad_json_path.jar");
        build_test_zip(
            &bad_json_path,
            &[
                (
                    "install_profile.json",
                    br#"{"processors":[],"json":"../evil.json"}"#,
                ),
                (
                    "version.json",
                    br#"{"mainClass":"a.B","libraries":[{"name":"a:b:1"}]}"#,
                ),
            ],
        )?;
        assert!(validate_downloaded_installer(&bad_json_path).is_err());

        Ok(())
    }

    #[test]
    fn verified_cached_strict_hash_mode() -> AppResult<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("lib.jar");
        fs::write(&path, b"abc")?;
        let valid_meta = json!({"size": 3, "sha1": "a9993e364706816aba3e25717850c26c9cd0d89d"});
        let strict_meta = json!({
            "size": 3,
            "sha1": "a9993e364706816aba3e25717850c26c9cd0d89d",
            "strictHash": true
        });

        // Valid content passes both fast and strict modes
        assert!(verified_cached_with_options(&path, &valid_meta, false)?);
        assert!(verified_cached_with_options(&path, &valid_meta, true)?);
        assert!(verified_cached(&path, &strict_meta)?);

        // Same length, corrupted bytes: fast check accepts, strict check rejects
        fs::write(&path, b"xyz")?;
        assert!(verified_cached_with_options(&path, &valid_meta, false)?);
        assert!(verified_cached(&path, &valid_meta)?);
        assert!(!verified_cached_with_options(&path, &valid_meta, true)?);
        assert!(!verified_cached(&path, &strict_meta)?);

        Ok(())
    }

    #[test]
    fn installer_redirect_policy_enforces_https_creds_and_hop_limit() -> AppResult<()> {
        let https_url =
            reqwest::Url::parse("https://edge-01.openbmclapi.example/installer.jar").unwrap();
        let http_url =
            reqwest::Url::parse("http://edge-01.openbmclapi.example/installer.jar").unwrap();
        let ftp_url =
            reqwest::Url::parse("ftp://edge-01.openbmclapi.example/installer.jar").unwrap();
        let creds_url =
            reqwest::Url::parse("https://user:pass@edge-01.openbmclapi.example/installer.jar")
                .unwrap();

        // Up to MAX_INSTALLER_REDIRECTS HTTPS hops are allowed
        for hop in 1..=MAX_INSTALLER_REDIRECTS {
            assert!(installer_redirect_action(&https_url, hop).is_ok());
        }
        // Exceeding MAX_INSTALLER_REDIRECTS is rejected
        assert!(installer_redirect_action(&https_url, MAX_INSTALLER_REDIRECTS + 1).is_err());

        // Any HTTP/non-HTTPS hop or URL credentials are rejected immediately (prevents HTTPS -> HTTP -> HTTPS)
        assert!(installer_redirect_action(&http_url, 1).is_err());
        assert!(installer_redirect_action(&ftp_url, 1).is_err());
        assert!(installer_redirect_action(&creds_url, 1).is_err());

        // Building dedicated installer client succeeds
        let _client = build_installer_client(&DownloadPolicy::default(), true)?;

        // Real reqwest redirect policy test against a local loopback listener:
        // verify non-HTTPS hop, credentialed hop, and hop limit abort before contacting target.
        let spawn_redirect_server = |locations: Vec<String>| {
            use std::io::Write;
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let hits_c = hits.clone();
            std::thread::spawn(move || {
                for _ in 0..locations.len() + 2 {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    let idx = hits_c.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    if let Some(loc) = locations.get(idx) {
                        let resp = format!(
                            "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    } else {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                    }
                }
            });
            (port, hits)
        };

        let policy_client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .redirect(build_installer_redirect_policy(false))
            .build()
            .map_err(|e| AppError::Other(e.to_string()))?;

        // Hop 1 redirects to HTTP (simulates HTTPS -> HTTP -> HTTPS downgrade attempt)
        let (downgrade_port, downgrade_hits) =
            spawn_redirect_server(vec!["http://127.0.0.1:1/downgraded".to_string()]);
        // Hop 1 redirects to HTTPS URL containing embedded credentials
        let (cred_port, cred_hits) =
            spawn_redirect_server(vec!["https://user:pass@127.0.0.1:1/cred".to_string()]);

        tauri::async_runtime::block_on(async {
            let err_chain = |e: &reqwest::Error| {
                let mut parts = vec![e.to_string()];
                let mut cur = std::error::Error::source(e);
                while let Some(src) = cur {
                    parts.push(src.to_string());
                    cur = src.source();
                }
                parts.join(" | ")
            };

            let err = policy_client
                .get(format!("http://127.0.0.1:{downgrade_port}/start"))
                .send()
                .await
                .unwrap_err();
            assert!(err.is_redirect());
            let detail = err_chain(&err);
            assert!(detail.contains("非 HTTPS"), "unexpected err: {detail}");
            assert_eq!(downgrade_hits.load(Ordering::SeqCst), 1);

            let err = policy_client
                .get(format!("http://127.0.0.1:{cred_port}/start"))
                .send()
                .await
                .unwrap_err();
            assert!(err.is_redirect());
            let detail = err_chain(&err);
            assert!(detail.contains("凭据"), "unexpected err: {detail}");
            assert_eq!(cred_hits.load(Ordering::SeqCst), 1);
        });

        Ok(())
    }

    #[test]
    fn installer_zip_bomb_limits_target_matching_and_checksums() -> AppResult<()> {
        let dir = tempfile::tempdir()?;

        // 1. Legacy installer with missing or empty install.filePath is rejected
        let legacy_missing_fp = dir.path().join("legacy_missing_fp.jar");
        build_test_zip(
            &legacy_missing_fp,
            &[(
                "install_profile.json",
                br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
            )],
        )?;
        assert!(validate_downloaded_installer(&legacy_missing_fp).is_err());

        let legacy_empty_fp = dir.path().join("legacy_empty_fp.jar");
        build_test_zip(
            &legacy_empty_fp,
            &[(
                "install_profile.json",
                br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":"   "},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
            )],
        )?;
        assert!(validate_downloaded_installer(&legacy_empty_fp).is_err());

        // 2. Entry count exceeding MAX_INSTALLER_ZIP_ENTRIES is rejected
        let many_entries = dir.path().join("many_entries.jar");
        {
            let mut zip = zip::ZipWriter::new(File::create(&many_entries)?);
            let options = zip::write::SimpleFileOptions::default();
            for i in 0..=MAX_INSTALLER_ZIP_ENTRIES {
                zip.start_file(format!("e/{i}"), options)?;
            }
            zip.finish()?;
        }
        assert!(validate_downloaded_installer(&many_entries).is_err());

        // 3. Target MC version, loader type, and version matching
        let neo_jar = dir.path().join("neo.jar");
        build_test_zip(
            &neo_jar,
            &[
                (
                    "install_profile.json",
                    br#"{"spec":1,"minecraft":"1.21.1","processors":[],"json":"/version.json"}"#,
                ),
                (
                    "version.json",
                    br#"{"id":"neoforge-21.1.72","inheritsFrom":"1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
                ),
            ],
        )?;
        let (ip, profile) = validate_downloaded_installer(&neo_jar)?;
        assert_eq!(
            validate_installer_matches_target(
                &ip,
                &profile,
                "neoforge",
                "1.21.1",
                Some("21.1.72")
            )?,
            "21.1.72"
        );
        // Wrong MC version
        assert!(validate_installer_matches_target(
            &ip,
            &profile,
            "neoforge",
            "1.20.1",
            Some("21.1.72")
        )
        .is_err());
        // Wrong loader version
        assert!(validate_installer_matches_target(
            &ip,
            &profile,
            "neoforge",
            "1.21.1",
            Some("21.1.99")
        )
        .is_err());
        // Wrong loader type
        assert!(validate_installer_matches_target(
            &ip,
            &profile,
            "forge",
            "1.21.1",
            Some("21.1.72")
        )
        .is_err());

        // verified() enforces sha256 and expected loader metadata
        let good_sha256 = file_sha256(&neo_jar)?;
        let bad_sha256 = "0".repeat(64);
        assert!(verified(
            &neo_jar,
            &json!({
                "installer": true,
                "sha256": good_sha256,
                "expectedLoaderKind": "neoforge",
                "expectedMcVersion": "1.21.1",
                "expectedLoaderVersion": "21.1.72"
            })
        )?);
        assert!(!verified(
            &neo_jar,
            &json!({
                "installer": true,
                "sha256": bad_sha256
            })
        )?);
        assert!(!verified(
            &neo_jar,
            &json!({
                "installer": true,
                "expectedLoaderKind": "neoforge",
                "expectedMcVersion": "1.21.1",
                "expectedLoaderVersion": "21.1.99"
            })
        )?);

        // 4. Missing declared MC version is rejected
        let missing_mc_jar = dir.path().join("missing_mc.jar");
        build_test_zip(
            &missing_mc_jar,
            &[
                (
                    "install_profile.json",
                    br#"{"spec":1,"processors":[],"json":"/version.json"}"#,
                ),
                (
                    "version.json",
                    br#"{"id":"neoforge-21.1.72","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
                ),
            ],
        )?;
        let (mm_ip, mm_profile) = validate_downloaded_installer(&missing_mc_jar)?;
        assert!(validate_installer_matches_target(
            &mm_ip,
            &mm_profile,
            "neoforge",
            "1.21.1",
            Some("21.1.72")
        )
        .is_err());

        // 5. Cross-loader library mismatch in version.json is rejected
        let cross_lib_jar = dir.path().join("cross_lib.jar");
        build_test_zip(
            &cross_lib_jar,
            &[
                (
                    "install_profile.json",
                    br#"{"spec":1,"minecraft":"1.21.1","processors":[],"json":"/version.json"}"#,
                ),
                (
                    "version.json",
                    br#"{"id":"custom-loader","inheritsFrom":"1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
                ),
            ],
        )?;
        let (cl_ip, cl_profile) = validate_downloaded_installer(&cross_lib_jar)?;
        assert!(
            validate_installer_matches_target(&cl_ip, &cl_profile, "forge", "1.21.1", None)
                .is_err()
        );

        // 6. Legacy install.filePath pointing to a directory entry is rejected
        let legacy_dir_fp = dir.path().join("legacy_dir_fp.jar");
        {
            let mut zip = zip::ZipWriter::new(File::create(&legacy_dir_fp)?);
            let options = zip::write::SimpleFileOptions::default();
            zip.add_directory("maven/", options)?;
            zip.start_file("install_profile.json", options)?;
            zip.write_all(br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":"maven/"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#)?;
            zip.finish()?;
        }
        assert!(validate_downloaded_installer(&legacy_dir_fp).is_err());

        // 7. Legacy install.filePath with surrounding whitespace validates & extracts consistently
        let legacy_ws_fp = dir.path().join("legacy_ws_fp.jar");
        build_test_zip(
            &legacy_ws_fp,
            &[
                (
                    "install_profile.json",
                    br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":" universal.jar "},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
                ),
                ("universal.jar", b"legacy-ws"),
            ],
        )?;
        let mut ws_doc = json!({});
        assert_eq!(
            extract_forge_installer_into_version(
                &legacy_ws_fp,
                dir.path(),
                &mut ws_doc,
                "1.12.2",
                "forge"
            )?,
            "14.23.5.2860"
        );

        // 8. Per-entry uncompressed size exceeding MAX_INSTALLER_ENTRY_BYTES is rejected
        let big_entry_jar = dir.path().join("big_entry.jar");
        {
            let mut zip = zip::ZipWriter::new(File::create(&big_entry_jar)?);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .large_file(true);
            zip.start_file("install_profile.json", options)?;
            zip.write_all(
                br#"{"spec":1,"minecraft":"1.21.1","processors":[],"json":"/version.json"}"#,
            )?;
            zip.start_file("version.json", options)?;
            zip.write_all(br#"{"id":"neoforge-21.1.72","inheritsFrom":"1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#)?;
            zip.start_file("maven/bomb.bin", options)?;
            let zeros = vec![0u8; 1024 * 1024];
            let mut written: u64 = 0;
            let target = MAX_INSTALLER_ENTRY_BYTES + 1;
            while written < target {
                let chunk = (target - written).min(zeros.len() as u64) as usize;
                zip.write_all(&zeros[..chunk])?;
                written += chunk as u64;
            }
            zip.finish()?;
        }
        assert!(validate_downloaded_installer(&big_entry_jar).is_err());

        // 9. Maven sidecar checksum parser
        let sha256_sample = "a".repeat(64);
        let sha1_sample = "b".repeat(40);
        assert_eq!(
            parse_maven_checksum(
                &format!("{sha256_sample}  neoforge-21.1.72-installer.jar\n"),
                64
            ),
            Some(sha256_sample.clone())
        );
        assert_eq!(
            parse_maven_checksum(&sha1_sample.to_ascii_uppercase(), 40),
            Some(sha1_sample)
        );
        assert_eq!(parse_maven_checksum("not-a-hash", 40), None);
        assert_eq!(parse_maven_checksum(&"z".repeat(64), 64), None);

        Ok(())
    }

    #[test]
    fn rewrite_url_for_mirror_handles_assets_and_official_mode() {
        let asset_url = "https://resources.download.minecraft.net/ab/abcdef0123456789";
        assert_eq!(
            rewrite_url_for_mirror(asset_url, "bmclapi"),
            "https://bmclapi2.bangbang93.com/assets/ab/abcdef0123456789"
        );
        assert_eq!(rewrite_url_for_mirror(asset_url, "official"), asset_url);
        assert_eq!(
            urls_for(asset_url, "bmclapi"),
            vec![
                "https://bmclapi2.bangbang93.com/assets/ab/abcdef0123456789".to_string(),
                asset_url.to_string(),
            ]
        );
        assert_eq!(
            rewrite_url_for_mirror(
                "https://files.minecraftforge.net/maven/net/minecraftforge/forge/test.jar",
                "bmclapi"
            ),
            "https://bmclapi2.bangbang93.com/maven/net/minecraftforge/forge/test.jar"
        );
        // Host spoofing prefix must not be rewritten
        let spoofed = "https://resources.download.minecraft.net.evil.example/ab/cd";
        assert_eq!(rewrite_url_for_mirror(spoofed, "bmclapi"), spoofed);
    }

    #[test]
    fn fetch_json_cancellable_reports_all_failed_source_hosts() -> AppResult<()> {
        let spawn_status_server = |status_line: &'static str| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    let resp = format!(
                        "HTTP/1.1 {status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp.as_bytes());
                }
            });
            (port, handle)
        };

        let (port1, h1) = spawn_status_server("502 Bad Gateway");
        let (port2, h2) = spawn_status_server("503 Service Unavailable");

        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| AppError::Other(e.to_string()))?;
        let urls = vec![
            format!("http://127.0.0.1:{port1}/bmcl"),
            format!("http://127.0.0.1:{port2}/official"),
        ];

        let err = tauri::async_runtime::block_on(fetch_json_cancellable(&client, &urls, None))
            .unwrap_err();
        let _ = h1.join();
        let _ = h2.join();

        let msg = err.to_string();
        assert!(
            msg.contains(&format!("127.0.0.1:{port1}")),
            "missing first host in error: {msg}"
        );
        assert!(
            msg.contains(&format!("127.0.0.1:{port2}")),
            "missing second host in error: {msg}"
        );
        assert!(msg.contains("502"), "missing 502 status in error: {msg}");
        assert!(msg.contains("503"), "missing 503 status in error: {msg}");

        assert_eq!(
            source_host_label("https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json"),
            "bmclapi2.bangbang93.com"
        );
        let label = source_host_label("https://user:secret@meta.quiltmc.org/v3?token=topsecret");
        assert_eq!(label, "meta.quiltmc.org");
        assert!(!label.contains("secret"));

        Ok(())
    }

    #[test]
    fn merge_addon_catalog_results_tolerates_partial_loader_failures() -> AppResult<()> {
        let sample = |kind: &str, version: &str| RemoteAddonOption {
            kind: kind.into(),
            version: version.into(),
            raw_id: version.into(),
            mc_version: "1.21.1".into(),
            download_url: None,
            recommended: true,
        };

        // 1 failure (Quilt 404) + 4 successes -> Ok with empty quilt list
        let bundle = merge_addon_catalog_results(
            "1.21.1",
            Ok(vec![sample("fabric", "0.16.10")]),
            Err(AppError::Other("bmclapi2.bangbang93.com: HTTP 404".into())),
            Ok(vec![sample("forge", "52.0.28")]),
            Ok(vec![sample("neoforge", "21.1.72")]),
            Ok(vec![]),
        )?;
        assert_eq!(bundle.mc_version, "1.21.1");
        assert_eq!(bundle.fabric.len(), 1);
        assert!(bundle.quilt.is_empty());
        assert_eq!(bundle.forge.len(), 1);
        assert_eq!(bundle.neoforge.len(), 1);
        assert!(bundle.optifine.is_empty());

        // 4 failures + 1 empty success -> still Ok
        let minimal = merge_addon_catalog_results(
            "1.21.1",
            Err(AppError::Other("fabric down".into())),
            Err(AppError::Other("quilt down".into())),
            Err(AppError::Other("forge down".into())),
            Err(AppError::Other("neoforge down".into())),
            Ok(vec![]),
        )?;
        assert!(minimal.fabric.is_empty());
        assert!(minimal.optifine.is_empty());

        // All 5 fail -> Err with combined loader details
        let all_err = merge_addon_catalog_results(
            "1.21.1",
            Err(AppError::Other("fabric timeout".into())),
            Err(AppError::Other("quilt 404".into())),
            Err(AppError::Other("forge 502".into())),
            Err(AppError::Other("neoforge 503".into())),
            Err(AppError::Other("optifine reset".into())),
        )
        .unwrap_err();
        let detail = all_err.to_string();
        for expected in [
            "fabric: fabric timeout",
            "quilt: quilt 404",
            "forge: forge 502",
            "neoforge: neoforge 503",
            "optifine: optifine reset",
        ] {
            assert!(
                detail.contains(expected),
                "missing `{expected}` in {detail}"
            );
        }

        // Single-loader helper validates kind early
        let invalid = tauri::async_runtime::block_on(fetch_single_addon_options(
            "bmclapi",
            "1.21.1",
            "liteloader",
            None,
        ));
        assert!(matches!(invalid, Err(AppError::InvalidInput(_))));

        // Official-only fallback error hint mentions official Maven host and local installer
        let wrapped = format_official_installer_fallback_error(
            "neoforge",
            AppError::Other("connect timeout".into()),
        );
        let wrapped_msg = wrapped.to_string();
        assert!(wrapped_msg.contains("maven.neoforged.net"), "{wrapped_msg}");
        assert!(wrapped_msg.contains("代理"), "{wrapped_msg}");
        assert!(wrapped_msg.contains("本地安装器"), "{wrapped_msg}");
        assert!(wrapped_msg.contains("connect timeout"), "{wrapped_msg}");

        Ok(())
    }
}
