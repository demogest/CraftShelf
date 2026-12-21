//! Scheduled, resumable downloads with shared concurrency and bandwidth budgets.
mod digest;
mod error;
mod limiter;
mod policy;
mod queue;
#[cfg(test)]
mod tests;
mod transfer;

pub use digest::*;
pub use error::*;
pub use limiter::*;
pub use policy::*;
pub use queue::*;
pub use transfer::*;

use futures_util::StreamExt;
use reqwest::Client;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub type DownloadResult = Result<DownloadOutcome, DownloadError>;
pub type ProgressCallback<'a> = dyn Fn(u64, Option<u64>) + Send + Sync + 'a;

impl DownloadScheduler {
    pub async fn download_task(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
        on_progress: Option<&ProgressCallback<'_>>,
    ) -> DownloadResult {
        self.download_with_pause(client, request, cancel, None, on_progress)
            .await
    }

    pub async fn download(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
    ) -> DownloadResult {
        self.download_task(client, request, cancel, None).await
    }

    pub async fn download_to_file(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
        on_progress: Option<&ProgressCallback<'_>>,
    ) -> DownloadResult {
        self.download_task(client, request, cancel, on_progress)
            .await
    }

    /// Read the verified file while the destination is still exclusively locked.
    pub async fn download_bytes(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, DownloadError> {
        self.run_task(
            client,
            request,
            Control {
                cancel,
                pause: None,
            },
            None,
            |outcome| {
                std::fs::read(outcome.dest_path)
                    .map_err(|e| DownloadError::disk_io(format!("读取下载文件失败: {e}")))
            },
        )
        .await
    }

    pub async fn download_with_pause(
        &self,
        client: &Client,
        request: DownloadRequest,
        cancel: &AtomicBool,
        pause: Option<&AtomicBool>,
        on_progress: Option<&ProgressCallback<'_>>,
    ) -> DownloadResult {
        self.run_task(client, request, Control { cancel, pause }, on_progress, Ok)
            .await
    }

    async fn run_task<T>(
        &self,
        client: &Client,
        request: DownloadRequest,
        control: Control<'_>,
        on_progress: Option<&ProgressCallback<'_>>,
        finish: impl FnOnce(DownloadOutcome) -> Result<T, DownloadError>,
    ) -> Result<T, DownloadError> {
        let mut attempts = 0u32;
        let result = async {
            let _target = control.lock(&request.dest_path).await?;
            let mut candidates = vec![request.url.clone()];
            for url in &request.mirror_urls {
                if !candidates.contains(url) {
                    candidates.push(url.clone());
                }
            }
            let mut still_retryable = vec![true; candidates.len()];
            let mut failures = Vec::new();
            let mut last_error = None;
            let mut mirror = request.clone();
            // Always use the original request for primary retries and a separate
            // header-free request for every mirror, even on the same host.
            mirror.headers.clear();
            let max_retries = self.policy().max_retries;
            for round in 0..=max_retries {
                for (idx, url) in candidates.iter().enumerate() {
                    if !still_retryable[idx] {
                        continue;
                    }
                    let source = if idx == 0 {
                        &request
                    } else {
                        mirror.url.clone_from(url);
                        &mirror
                    };
                    let err = match self
                        .download_candidate(client, source, control, on_progress, &mut attempts)
                        .await
                    {
                        Ok(outcome) => return finish(outcome),
                        Err(err) => err,
                    };
                    if matches!(
                        err.kind,
                        DownloadErrorKind::Cancelled
                            | DownloadErrorKind::DiskIo
                            | DownloadErrorKind::ProxyError
                    ) {
                        return Err(err);
                    }
                    still_retryable[idx] = err.is_retryable();
                    if candidates.len() > 1 {
                        let host = reqwest::Url::parse(url)
                            .ok()
                            .and_then(|u| u.host_str().map(str::to_owned))
                            .unwrap_or_else(|| format!("源 {}", idx + 1));
                        let message = err
                            .message
                            .strip_prefix(&request.label)
                            .and_then(|s| s.strip_prefix(' '))
                            .unwrap_or(&err.message);
                        let summary = format!("{host}: {}", redact_urls_in_message(message));
                        if !failures.contains(&summary) {
                            failures.push(summary);
                        }
                    }
                    last_error = Some(err);
                }
                if round == max_retries || !still_retryable.contains(&true) {
                    break;
                }
                let delay = backoff_delay(
                    round,
                    Duration::from_millis(DEFAULT_BACKOFF_BASE_MS),
                    Duration::from_millis(DEFAULT_BACKOFF_MAX_MS),
                );
                sleep_cancellable(delay, control.cancel).await?;
            }
            let mut err = last_error.expect("round zero always attempts the primary URL");
            if candidates.len() > 1 {
                err.message = format!(
                    "{} 下载失败（已尝试 {} 个源）：{}",
                    redact_urls_in_message(&request.label),
                    candidates.len(),
                    failures.join("；")
                );
            }
            Err(err)
        }
        .await;
        let mut queue = self.failed_queue.lock().unwrap_or_else(|e| e.into_inner());
        match &result {
            Ok(_) => {
                queue.remove(&request.id);
            }
            Err(err) => queue.record_failure(&request, err, attempts.max(1)),
        }
        result
    }

    async fn download_candidate(
        &self,
        client: &Client,
        source: &DownloadRequest,
        control: Control<'_>,
        on_progress: Option<&ProgressCallback<'_>>,
        attempts: &mut u32,
    ) -> DownloadResult {
        let mut permit = self.acquire_running(control).await?;
        let policy = self.policy();
        *attempts = attempts.saturating_add(1);
        let started = std::time::Instant::now();
        let result = {
            let options = TransferOptions {
                enable_resume: policy.enable_resume,
                rate_limiter: Some(&self.rate_limiter),
                control,
                on_progress,
                allow_http_loopback: self.allow_http_loopback,
                store: self.resume_store.as_ref(),
                policy: &policy,
                recover_etag_downgrade: true,
            };
            // Keep the HTTP stream and destination lock across pauses. Only
            // poll the transfer again after rejoining the global FIFO.
            let mut transfer = std::pin::pin!(execute_download(client, source, options));
            loop {
                if let Some(result) = control.until_pause(transfer.as_mut()).await? {
                    break result;
                }
                drop(permit);
                permit = self.acquire_running(control).await?;
            }
        };
        drop(permit);
        match &result {
            Ok(_) => crate::core::mirror_router::record_host_success(
                &source.url,
                Some(started.elapsed().as_millis() as u64),
            ),
            Err(err)
                if !matches!(
                    err.kind,
                    DownloadErrorKind::Cancelled
                        | DownloadErrorKind::DiskIo
                        | DownloadErrorKind::ProxyError
                ) =>
            {
                crate::core::mirror_router::record_host_failure(&source.url);
            }
            Err(_) => {}
        }
        result
    }

    /// Return results in completion order. The scheduler FIFO is the only
    /// concurrency gate, so a task in backoff cannot block the next batch item.
    pub async fn download_batch(
        &self,
        client: &Client,
        requests: Vec<DownloadRequest>,
        cancel: &AtomicBool,
    ) -> Vec<(String, DownloadResult)> {
        let pending = requests
            .into_iter()
            .map(|req| async move {
                let id = req.id.clone();
                (id, self.download(client, req, cancel).await)
            })
            .collect::<futures_util::stream::FuturesUnordered<_>>();
        pending.collect().await
    }

    pub async fn retry_failed_download(
        &self,
        client: &Client,
        id: &str,
        cancel: &AtomicBool,
    ) -> DownloadResult {
        let request = self
            .failed_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .request(id)
            .ok_or_else(|| DownloadError::from_http_status(404, "下载任务不存在"))?;
        self.download(client, request, cancel).await
    }

    pub async fn retry_failed_downloads(
        &self,
        client: &Client,
        include_non_retryable: bool,
        cancel: &AtomicBool,
    ) -> Vec<(String, DownloadResult)> {
        let requests = {
            let mut queue = self.failed_queue.lock().unwrap_or_else(|e| e.into_inner());
            if include_non_retryable {
                queue.take_all_requests()
            } else {
                queue.take_retryable_requests()
            }
        };
        self.download_batch(client, requests, cancel).await
    }
}
