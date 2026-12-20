use crate::core::task_manager::{TaskHandle, TaskManager, TaskSpec, TaskStatus};
use crate::core::version_installer::DownloadContext;
use crate::core::{destructive_guard, env_detector, version_installer, version_scanner};
use crate::error::{AppError, AppResult};
use crate::models::{
    AddonOpResult, AttachAddonRequest, InstallVersionRequest, InstallVersionResult,
    InstalledVersion, RemoteAddonsBundle, RemoteMcVersion,
};
use crate::AppState;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};

const INSTALL: &str = "install-version";
const ATTACH: &str = "attach-addon";

pub(super) fn start_task(
    manager: &TaskManager,
    app: Option<AppHandle>,
    kind: &str,
    title: String,
    key: &str,
) -> AppResult<Arc<TaskHandle>> {
    manager
        .start_task(
            app,
            TaskSpec {
                kind: kind.into(),
                label: title.clone(),
                title,
                total: 100,
                exclusive_key: Some(key.into()),
                cancellable: true,
                pausable: true,
                initial_status: TaskStatus::Running,
            },
        )
        .map(Arc::new)
}

// Cancellation can win while an in-flight metadata request or blocking
// worker is returning an error. Keep the command and registry in agreement.
pub(super) fn finish_task<T>(
    task: &TaskHandle,
    result: AppResult<T>,
    label: impl Into<String>,
) -> AppResult<T> {
    let result = if task.is_cancelled() {
        Err(AppError::Cancelled("任务已取消".into()))
    } else {
        result
    };
    let label = label.into();
    if result.is_ok() {
        task.set_progress(100, 100, &label, None, None, None);
    }
    task.finish_result(&result, label);
    result
}

fn guard_version(
    state: &AppState,
    root: &std::path::Path,
    id: &str,
    action: &str,
) -> AppResult<()> {
    destructive_guard::validate_managed_version_dir(root, id)?;
    destructive_guard::ensure_version_not_running(&state.running_games, root, id, action)
}

#[tauri::command]
pub async fn list_installed_versions(
    state: State<'_, AppState>,
    root_path: String,
) -> AppResult<Vec<InstalledVersion>> {
    let db = state.db.clone();
    let data_dir = state.storage.data_dir().to_path_buf();
    let pb = PathBuf::from(root_path.trim());
    tauri::async_runtime::spawn_blocking(move || {
        let custom_javas = db.list_custom_javas()?;
        let managed_javas = db.list_managed_javas()?;
        let runtimes = env_detector::detect_java_runtimes_with_managed(
            &custom_javas,
            &managed_javas,
            &data_dir,
        );
        let default_java = env_detector::resolve_default_java_path(&db, &data_dir)?;
        version_scanner::scan_installed_versions(&pb, &runtimes, default_java.as_deref())
    })
    .await
    .map_err(|e| AppError::Other(format!("扫描版本异常: {e}")))?
}

#[tauri::command]
pub fn rename_game_version(
    state: State<'_, AppState>,
    root_path: String,
    old_id: String,
    new_id: String,
) -> AppResult<()> {
    let root = PathBuf::from(root_path.trim());
    guard_version(&state, &root, &old_id, "重命名版本")?;
    destructive_guard::validate_managed_version_dir(&root, &new_id)?;
    version_scanner::rename_version(&root, &old_id, &new_id)
}

#[tauri::command]
pub fn delete_game_version(
    state: State<'_, AppState>,
    root_path: String,
    version_id: String,
) -> AppResult<()> {
    let root = PathBuf::from(root_path.trim());
    guard_version(&state, &root, &version_id, "删除版本")?;
    version_scanner::delete_version(&root, &version_id)
}

#[tauri::command]
pub async fn fetch_remote_mc_versions(
    state: State<'_, AppState>,
) -> AppResult<Vec<RemoteMcVersion>> {
    let mirror = state
        .db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    version_installer::fetch_remote_mc_versions(&mirror, &state.download_scheduler).await
}

#[tauri::command]
pub async fn fetch_remote_addons(
    state: State<'_, AppState>,
    mc_version: String,
) -> AppResult<RemoteAddonsBundle> {
    let mirror = state
        .db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    version_installer::fetch_addon_catalog(&mirror, &mc_version, Some(&state.download_scheduler))
        .await
}

#[tauri::command]
pub fn cancel_version_install(state: State<'_, AppState>) -> AppResult<bool> {
    state.task_manager.cancel_by_exclusive_key(INSTALL)
}

#[tauri::command]
pub fn cancel_addon_attach(state: State<'_, AppState>) -> AppResult<bool> {
    state.task_manager.cancel_by_exclusive_key(ATTACH)
}

#[tauri::command]
pub async fn install_game_version(
    app: AppHandle,
    state: State<'_, AppState>,
    req: InstallVersionRequest,
) -> AppResult<InstallVersionResult> {
    version_scanner::validate_version_id(&req.version_name)?;
    let mirror = state
        .db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    let task = start_task(
        &state.task_manager,
        Some(app),
        INSTALL,
        format!("正在准备安装 {}", req.version_name),
        INSTALL,
    )?;
    let ctx = DownloadContext::managed(&state.download_scheduler, &task);
    let progress = task.clone();
    let result = version_installer::install_new_version(
        &state.db,
        state.storage.data_dir(),
        &req,
        &mirror,
        &ctx,
        move |evt| progress.emit_progress_event(evt),
    )
    .await;
    finish_task(&task, result, format!("版本 {} 安装完成", req.version_name))
}

#[tauri::command]
pub async fn attach_version_addon(
    app: AppHandle,
    state: State<'_, AppState>,
    req: AttachAddonRequest,
) -> AppResult<AddonOpResult> {
    version_scanner::validate_version_id(&req.version_id)?;
    let mirror = state
        .db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    let task = start_task(
        &state.task_manager,
        Some(app),
        ATTACH,
        format!("正在安装 {} 组件", req.addon_kind),
        ATTACH,
    )?;
    let ctx = DownloadContext::managed(&state.download_scheduler, &task);
    let result = version_installer::attach_addon_cancellable(&req, &mirror, &ctx, |evt| {
        task.emit_progress_event(evt)
    })
    .await;
    finish_task(&task, result, format!("{} 组件安装完成", req.addon_kind))
}

#[tauri::command]
pub fn remove_version_addon(
    state: State<'_, AppState>,
    root_path: String,
    version_id: String,
    addon_kind: String,
) -> AppResult<AddonOpResult> {
    let root = PathBuf::from(root_path.trim());
    guard_version(&state, &root, &version_id, "移除组件")?;
    version_installer::remove_addon_from_version(&root, &version_id, &addon_kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_slot_prevents_overlap_and_releases_after_cancellation() -> AppResult<()> {
        let manager = TaskManager::new();
        let start = || start_task(&manager, None, INSTALL, "版本".into(), INSTALL);
        assert!(!manager.cancel_by_exclusive_key(INSTALL)?);
        let first = start()?;
        assert!(start().is_err());
        assert!(manager.cancel_by_exclusive_key(INSTALL)?);
        assert!(first.is_cancelled());
        assert!(start().is_err());
        let result = finish_task::<()>(&first, Err(AppError::Other("网络中断".into())), "完成");
        assert!(matches!(result, Err(AppError::Cancelled(_))));
        assert_eq!(
            manager.get_task(first.task_id()).unwrap().status,
            TaskStatus::Cancelled
        );
        assert!(!manager.cancel_by_exclusive_key(INSTALL)?);
        let next = start()?;
        assert!(!next.is_cancelled());
        Ok(())
    }

    #[test]
    fn addon_progress_keeps_identity_and_commit_prevents_cancel() -> AppResult<()> {
        let manager = TaskManager::new();
        let handle = start_task(&manager, None, ATTACH, "组件".into(), ATTACH)?;
        manager.pause_task(handle.task_id())?;
        handle.emit_progress_event(crate::models::ProgressEvent::new(INSTALL, 5, 100, "加载器"));
        let snapshot = manager.get_task(handle.task_id()).unwrap();
        assert_eq!(snapshot.kind, ATTACH);
        assert_eq!(snapshot.status, TaskStatus::Paused);
        manager.resume_task(handle.task_id())?;
        let scheduler = Arc::new(crate::core::download_scheduler::DownloadScheduler::new(
            Default::default(),
        ));
        let ctx = DownloadContext::managed(&scheduler, &handle);
        tauri::async_runtime::block_on(ctx.begin_commit())?;
        assert!(manager.cancel_by_exclusive_key(ATTACH).is_err());
        finish_task(&handle, Ok(()), "完成")?;
        assert_eq!(manager.get_task(handle.task_id()).unwrap().current, 100);
        assert_eq!(
            manager.get_task(handle.task_id()).unwrap().status,
            TaskStatus::Completed
        );
        Ok(())
    }
}
