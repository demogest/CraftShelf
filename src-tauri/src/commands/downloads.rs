use crate::core::app_config::HTTP_USER_AGENT;
use crate::core::download_scheduler::{
    self, DownloadOutcome, DownloadPolicy, DownloadScheduler, FailedDownloadRecord,
};
use crate::error::{AppError, AppResult};
use crate::AppState;
use std::sync::atomic::AtomicBool;
use tauri::State;

#[tauri::command]
pub fn get_download_policy(state: State<'_, AppState>) -> AppResult<DownloadPolicy> {
    Ok(state.download_scheduler.policy())
}

#[tauri::command]
pub fn save_download_policy(
    state: State<'_, AppState>,
    policy: DownloadPolicy,
) -> AppResult<DownloadPolicy> {
    let _guard = state.storage.begin_write()?;
    policy
        .validate()
        .map_err(|e| AppError::InvalidInput(e.message))?;
    let saved = download_scheduler::save_download_policy(&state.db, &policy)?;
    state.download_scheduler.update_policy(saved.clone())?;
    Ok(saved)
}

#[tauri::command]
pub fn list_failed_downloads(state: State<'_, AppState>) -> AppResult<Vec<FailedDownloadRecord>> {
    Ok(state
        .download_scheduler
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .list())
}

#[tauri::command]
pub async fn retry_failed_download(
    state: State<'_, AppState>,
    id: String,
) -> AppResult<DownloadOutcome> {
    let _reservation = state.storage.reserve_install()?;
    let scheduler = &state.download_scheduler;
    let client = scheduler.build_client(HTTP_USER_AGENT)?;
    // Only the private queue retains the original headers and unredacted URL.
    Ok(scheduler
        .retry_failed_download(&client, &id, &AtomicBool::new(false))
        .await?)
}

#[tauri::command]
pub fn clear_failed_downloads(state: State<'_, AppState>) -> AppResult<usize> {
    Ok(clear_queue(&state.download_scheduler))
}

fn clear_queue(scheduler: &DownloadScheduler) -> usize {
    let queue = scheduler.failed_queue();
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    let count = queue.len();
    queue.clear();
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use download_scheduler::{DownloadError, DownloadRequest};

    #[test]
    fn clearing_counts_distinct_failures_and_forgets_private_requests() {
        let scheduler = DownloadScheduler::new(DownloadPolicy::default());
        for id in ["a", "b", "a"] {
            scheduler.failed_queue().lock().unwrap().record_failure(
                &DownloadRequest {
                    id: id.into(),
                    ..Default::default()
                },
                &DownloadError::network_timeout("timeout"),
                1,
            );
        }
        assert_eq!(clear_queue(&scheduler), 2);
        assert_eq!(clear_queue(&scheduler), 0);
        let client = scheduler.build_client(HTTP_USER_AGENT).unwrap();
        let err = tauri::async_runtime::block_on(scheduler.retry_failed_download(
            &client,
            "a",
            &AtomicBool::new(false),
        ))
        .unwrap_err();
        assert_eq!(err.status_code, Some(404));
    }
}
