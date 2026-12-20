use crate::core::{modpack, share_engine};
use crate::error::{AppError, AppResult};
use crate::models::{
    CompleteManualModsResult, ExportModpackRequest, ExportModpackResult, ExportResult,
    ImportPreview, ImportResult, InstallModpackRequest, InstallModpackResult, ModpackPreview,
    VersionExportInspect,
};
use crate::AppState;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
    let export_lock = state.storage.cas_lock.clone();
    let out = PathBuf::from(output_path);

    tauri::async_runtime::spawn_blocking(move || {
        let _cas_guard = export_lock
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
    let zp = PathBuf::from(zip_path);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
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

#[tauri::command]
pub async fn preview_modpack(
    state: State<'_, AppState>,
    file_path: String,
) -> AppResult<ModpackPreview> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let fp = PathBuf::from(file_path);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
        modpack::installer::preview_modpack(&db, &storage, &fp)
    })
    .await
    .map_err(|e| AppError::Other(format!("预览整合包异常: {e}")))?
}

#[tauri::command]
pub async fn install_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    req: InstallModpackRequest,
) -> AppResult<InstallModpackResult> {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .modpack_install_cancel
            .lock()
            .map_err(|_| AppError::Other("安装状态锁异常".into()))?;
        if slot.is_some() {
            return Err(AppError::InvalidInput(
                "当前已有整合包正在安装，请等待完成或先取消。".into(),
            ));
        }
        *slot = Some(cancel_flag.clone());
    }

    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.storage.cas_lock.clone();
    let app_for_evt = app.clone();

    struct InstallSlot<'a>(&'a std::sync::Mutex<Option<Arc<AtomicBool>>>);
    impl Drop for InstallSlot<'_> {
        fn drop(&mut self) {
            if let Ok(mut slot) = self.0.lock() {
                if let Some(cancel) = slot.take() {
                    cancel.store(true, Ordering::Release);
                }
            }
        }
    }
    let _slot = InstallSlot(&state.modpack_install_cancel);
    modpack::installer::install_modpack(db, storage, cas_lock, cancel_flag, req, move |evt| {
        let _ = app_for_evt.emit("task-progress", evt);
    })
    .await
}

#[tauri::command]
pub fn cancel_modpack_install(state: State<'_, AppState>) -> AppResult<bool> {
    let slot = state
        .modpack_install_cancel
        .lock()
        .map_err(|_| AppError::Other("安装状态锁异常".into()))?;
    if let Some(flag) = slot.as_ref() {
        flag.store(true, Ordering::Relaxed);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub async fn complete_manual_modpack_mods(
    state: State<'_, AppState>,
    version_dir: String,
    preset_id: Option<String>,
    jar_paths: Vec<String>,
) -> AppResult<CompleteManualModsResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let vdir = PathBuf::from(version_dir);
    let paths: Vec<PathBuf> = jar_paths.into_iter().map(PathBuf::from).collect();

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
        modpack::installer::complete_manual_mods(&db, &storage, &vdir, preset_id.as_deref(), &paths)
    })
    .await
    .map_err(|e| AppError::Other(format!("补齐手动模组异常: {e}")))?
}

#[tauri::command]
pub async fn inspect_version_for_export(
    root_path: String,
    version_id: String,
) -> AppResult<VersionExportInspect> {
    let root = PathBuf::from(root_path);
    tauri::async_runtime::spawn_blocking(move || {
        modpack::exporter::inspect_version_for_export(&root, &version_id)
    })
    .await
    .map_err(|e| AppError::Other(format!("扫描版本导出内容异常: {e}")))?
}

#[tauri::command]
pub async fn export_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    req: ExportModpackRequest,
) -> AppResult<ExportModpackResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let cas_lock = state.storage.cas_lock.clone();
    let app_for_evt = app.clone();

    modpack::exporter::export_modpack(db, storage, cas_lock, req, move |evt| {
        let _ = app_for_evt.emit("task-progress", evt);
    })
    .await
}

#[tauri::command]
pub fn list_installed_modpacks(
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::db::queries::InstalledModpack>> {
    state.db.list_installed_modpacks()
}

#[tauri::command]
pub async fn check_modpack_upstream_update(
    state: State<'_, AppState>,
    installed_id: String,
) -> AppResult<Option<crate::models::MarketVersionFile>> {
    modpack::upgrade::check_modpack_upstream_update(&state.db, &installed_id).await
}

#[tauri::command]
pub async fn preview_modpack_upgrade(
    state: State<'_, AppState>,
    installed_id: String,
    new_pack_path: String,
) -> AppResult<modpack::upgrade::ModpackUpgradePreview> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    tauri::async_runtime::spawn_blocking(move || {
        modpack::upgrade::preview_modpack_upgrade(
            &db,
            &storage,
            &installed_id,
            &PathBuf::from(new_pack_path),
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("升级预览异常：{e}")))?
}

#[tauri::command]
pub async fn apply_modpack_upgrade(
    state: State<'_, AppState>,
    req: modpack::upgrade::UpgradeRequest,
) -> AppResult<modpack::upgrade::ModpackUpgradeResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let games = state.running_games.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(dir) = db.get_installed_modpack(&req.installed_id)?.version_dir {
            if games.list().iter().any(|game| {
                crate::core::storage::paths_equal(
                    std::path::Path::new(&dir),
                    std::path::Path::new(&game.game_dir),
                )
            }) {
                return Err(AppError::InvalidInput(
                    "请先关闭该版本正在运行的游戏".into(),
                ));
            }
        }
        modpack::upgrade::apply_modpack_upgrade(&db, &storage, req)
    })
    .await
    .map_err(|e| AppError::Other(format!("整合包升级异常：{e}")))?
}
