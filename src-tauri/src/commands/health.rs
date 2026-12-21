use crate::core::game_launcher::{self, RepairVersionAssetsResult};
use crate::core::health_check::{
    self, ApplyFixPlanRequest, ApplyFixPlanResult, InstanceHealthReport,
};
use crate::core::storage::normalize_path_for_compare;
use crate::core::version_installer::DownloadContext;
use crate::core::version_scanner::validate_version_id;
use crate::error::{AppError, AppResult};
use crate::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn check_instance_health(
    state: State<'_, AppState>,
    preset_id: Option<String>,
    game_root_id: Option<String>,
    version_id: Option<String>,
) -> AppResult<InstanceHealthReport> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    tauri::async_runtime::spawn_blocking(move || {
        health_check::check_instance_health(
            &db,
            &storage,
            preset_id.as_deref(),
            game_root_id.as_deref(),
            version_id.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("启动检查任务异常：{e}")))?
}

#[tauri::command]
pub async fn apply_health_fix_plan(
    state: State<'_, AppState>,
    request: ApplyFixPlanRequest,
) -> AppResult<ApplyFixPlanResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let running = state.running_games.clone();
    tauri::async_runtime::spawn_blocking(move || {
        health_check::apply_health_fix_plan(&db, &storage, &running, request)
    })
    .await
    .map_err(|e| AppError::Other(format!("启动修复任务异常：{e}")))?
}

#[tauri::command]
pub async fn repair_version_assets(
    app: AppHandle,
    state: State<'_, AppState>,
    game_root_id: Option<String>,
    version_id: String,
) -> AppResult<RepairVersionAssetsResult> {
    validate_version_id(&version_id)?;
    let key = format!(
        "repair-version-assets:{}:{}",
        game_root_id.as_deref().unwrap_or("default"),
        normalize_path_for_compare(std::path::Path::new(version_id.trim())).display()
    );
    let task = super::versions::start_task(
        &state.task_manager,
        Some(app),
        "repair-version-assets",
        format!("修复版本文件 {}", version_id.trim()),
        &key,
    )?;
    let ctx = DownloadContext::managed(&state.download_scheduler, &task);
    let result = game_launcher::repair_version_assets(
        &state.db,
        &state.storage,
        &state.running_games,
        game_root_id.as_deref(),
        &version_id,
        &ctx,
        &task,
    )
    .await;
    super::versions::finish_task(&task, result, "版本文件修复完成")
}
