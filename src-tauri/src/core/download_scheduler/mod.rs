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
            let mut source = request.clone();
            let mut mirrors = request.mirror_urls.iter();
            let mut retries = 0u32;
            loop {
                let mut permit = self.acquire_running(control).await?;
                let policy = self.policy();
                attempts = attempts.saturating_add(1);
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
                    let mut transfer = std::pin::pin!(execute_download(client, &source, options));
                    loop {
                        if let Some(result) = control.until_pause(transfer.as_mut()).await? {
                            break result;
                        }
                        drop(permit);
                        permit = self.acquire_running(control).await?;
                    }
                };
                drop(permit);
                let err = match result {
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
                if let Some(next) = mirrors.next() {
                    source.url = next.clone();
                    // Never forward origin-specific secrets to a mirror.
                    source.headers.clear();
                    continue;
                }
                if !err.is_retryable() || retries >= policy.max_retries {
                    return Err(err);
                }
                let delay = backoff_delay(
                    retries,
                    Duration::from_millis(DEFAULT_BACKOFF_BASE_MS),
                    Duration::from_millis(DEFAULT_BACKOFF_MAX_MS),
                );
                retries += 1;
                sleep_cancellable(delay, control.cancel).await?;
            }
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
