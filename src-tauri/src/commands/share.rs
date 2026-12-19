use crate::core::share_engine;
use crate::error::{AppError, AppResult};
use crate::models::{ExportResult, ImportPreview, ImportResult};
use crate::AppState;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub async fn export_preset_zip(
    app: AppHandle,
    state: State<'_, AppState>,
    preset_id: String,
    output_path: String,
    include_disabled: bool,
) -> AppResult<ExportResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.cas_lock.clone();
    let out = PathBuf::from(output_path);

    tauri::async_runtime::spawn_blocking(move || {
        let _cas_guard = cas_lock
            .read()
            .map_err(|_| AppError::Other("仓库锁异常".into()))?;
        share_engine::export_preset_zip(&db, &storage, &preset_id, &out, include_disabled, |evt| {
            let _ = app.emit("task-progress", evt);
        })
    })
    .await
    .map_err(|e| AppError::Other(format!("导出任务异常: {e}")))?
}

#[tauri::command]
pub async fn preview_import_zip(
    state: State<'_, AppState>,
    zip_path: String,
) -> AppResult<ImportPreview> {
    let db = state.db.clone();
    let zp = PathBuf::from(zip_path);
    tauri::async_runtime::spawn_blocking(move || share_engine::preview_import_zip(&db, &zp))
        .await
        .map_err(|e| AppError::Other(format!("预览导入包异常: {e}")))?
}

#[tauri::command]
pub async fn confirm_import_zip(
    app: AppHandle,
    state: State<'_, AppState>,
    zip_path: String,
    custom_name: Option<String>,
) -> AppResult<ImportResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.cas_lock.clone();
    let zp = PathBuf::from(zip_path);

    tauri::async_runtime::spawn_blocking(move || {
        let _cas_guard = cas_lock
            .read()
            .map_err(|_| AppError::Other("仓库锁异常".into()))?;
        share_engine::confirm_import_zip(&db, &storage, &zp, custom_name, |evt| {
            let _ = app.emit("task-progress", evt);
        })
    })
    .await
    .map_err(|e| AppError::Other(format!("导入任务异常: {e}")))?
}

#[tauri::command]
pub fn export_preset_text(
    state: State<'_, AppState>,
    preset_id: String,
    format: String,
) -> AppResult<String> {
    share_engine::export_preset_text(&state.db, &preset_id, &format)
}
