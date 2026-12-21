use super::archive::MAX_INSTALLER_JSON_BYTES;
use super::verify::verify_file;
use crate::core::download_scheduler::{
    redact_urls_in_message, DownloadOutcome, DownloadRequest, DownloadScheduler, ExpectedHash,
    ProgressCallback, TargetLockGuard,
};
use crate::core::task_manager::{TaskHandle, TaskStatus};
use crate::core::version_scanner::safe_join_under;
use crate::error::{AppError, AppResult};
use crate::models::ProgressEvent;
use reqwest::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_INSTALLER_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;

pub(super) fn check_cancelled(cancel: Option<&AtomicBool>) -> AppResult<()> {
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

    pub(super) fn commit(self, target: &Path, cancel: Option<&AtomicBool>) -> AppResult<()> {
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

pub(super) fn source_host_label(url: &str) -> String {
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
