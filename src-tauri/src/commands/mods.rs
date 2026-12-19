use crate::core::sync_engine;
use crate::error::{AppError, AppResult};
use crate::models::{BatchImportResult, GcResult, ModInfo};
use crate::AppState;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub async fn list_library_mods(state: State<'_, AppState>) -> AppResult<Vec<ModInfo>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || db.get_all_mods())
        .await
        .map_err(|e| AppError::Other(format!("读取模组库异常: {e}")))?
}

#[tauri::command]
pub async fn import_jar_files(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
    preset_id: Option<String>,
) -> AppResult<BatchImportResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.cas_lock.clone();
    let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();

    tauri::async_runtime::spawn_blocking(move || {
        let _cas_guard = cas_lock
            .read()
            .map_err(|_| AppError::Other("仓库锁异常".into()))?;
        sync_engine::import_jar_paths(
            &db,
            &storage,
            &path_bufs,
            preset_id.as_deref(),
            |evt| {
                let _ = app.emit("task-progress", evt);
            },
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("任务执行异常: {e}")))?
}

#[tauri::command]
pub async fn delete_library_mods(
    state: State<'_, AppState>,
    hashes: Vec<String>,
) -> AppResult<GcResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.cas_lock.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let _cas_guard = cas_lock
            .write()
            .map_err(|_| AppError::Other("仓库锁异常".into()))?;
        let deleted_hashes = db.delete_mods_by_hashes_returning(&hashes)?;
        let mut freed_bytes = 0u64;
        for h in &deleted_hashes {
            freed_bytes = freed_bytes.saturating_add(storage.remove_blob_and_icon(h).unwrap_or(0));
        }
        Ok(GcResult {
            removed_mods: deleted_hashes.len(),
            freed_bytes,
        })
    })
    .await
    .map_err(|e| AppError::Other(format!("删除模组异常: {e}")))?
}

#[tauri::command]
pub async fn gc_orphan_mods(state: State<'_, AppState>) -> AppResult<GcResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.cas_lock.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let _cas_guard = cas_lock
            .write()
            .map_err(|_| AppError::Other("仓库锁异常".into()))?;
        let orphans = db.delete_orphan_mods_atomic()?;
        if orphans.is_empty() {
            return Ok(GcResult {
                removed_mods: 0,
                freed_bytes: 0,
            });
        }
        let mut freed_bytes = 0u64;
        for h in &orphans {
            freed_bytes = freed_bytes.saturating_add(storage.remove_blob_and_icon(h).unwrap_or(0));
        }
        Ok(GcResult {
            removed_mods: orphans.len(),
            freed_bytes,
        })
    })
    .await
    .map_err(|e| AppError::Other(format!("清理孤立模组异常: {e}")))?
}
