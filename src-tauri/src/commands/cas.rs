use crate::core::app_config;
use crate::core::cas_governance::{
    self as cas, CasAuditReport, CasGcPreview, CasGcResult, CasQuarantineResult, CasRepairResult,
};
use crate::core::modpack::remote::DownloadJob;
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::AppState;
use tauri::{AppHandle, State};

async fn run<T: Send + 'static>(
    state: State<'_, AppState>,
    task: impl FnOnce(&Database, &CasStorage) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    tauri::async_runtime::spawn_blocking(move || task(&db, &storage))
        .await
        .map_err(|e| AppError::Other(format!("CAS 任务执行异常: {e}")))?
}

#[tauri::command]
pub async fn audit_cas_integrity(state: State<'_, AppState>) -> AppResult<CasAuditReport> {
    run(state, cas::audit_cas_integrity).await
}

#[tauri::command]
pub async fn quarantine_corrupted_blobs(
    state: State<'_, AppState>,
    hashes: Vec<String>,
) -> AppResult<CasQuarantineResult> {
    run(state, move |db, storage| {
        cas::quarantine_corrupted_blobs(db, storage, &hashes)
    })
    .await
}

#[tauri::command]
pub async fn repair_corrupted_blobs(
    app: AppHandle,
    state: State<'_, AppState>,
    hashes: Vec<String>,
) -> AppResult<CasRepairResult> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    let job = DownloadJob::start(&state, app, "cas-repair", "修复损坏的模组文件", None)?;
    let result =
        cas::repair_corrupted_blobs(&job, &state.db, &state.storage, &hashes, cf_key.as_deref())
            .await;
    job.finish(result)
}

#[tauri::command]
pub async fn preview_cas_gc(state: State<'_, AppState>) -> AppResult<CasGcPreview> {
    run(state, cas::preview_cas_gc).await
}

#[tauri::command]
pub async fn execute_cas_gc(state: State<'_, AppState>) -> AppResult<CasGcResult> {
    run(state, cas::execute_cas_gc).await
}

#[tauri::command]
pub async fn retry_failed_cas_deletions(state: State<'_, AppState>) -> AppResult<CasGcResult> {
    run(state, cas::retry_failed_gc_deletions).await
}

#[tauri::command]
pub async fn get_preset_sync_mode(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<String> {
    run(state, move |db, _| {
        cas::get_preset_sync_mode(db, &preset_id)
    })
    .await
}

#[tauri::command]
pub async fn set_preset_sync_mode(
    state: State<'_, AppState>,
    preset_id: String,
    mode: String,
) -> AppResult<String> {
    run(state, move |db, storage| {
        let _guard = storage.begin_write()?;
        cas::set_preset_sync_mode(db, &preset_id, &mode)
    })
    .await
}
