use crate::core::{env_detector, version_installer, version_scanner};
use crate::error::{AppError, AppResult};
use crate::models::{
    AddonOpResult, AttachAddonRequest, InstallVersionRequest, InstallVersionResult,
    InstalledVersion, ProgressEvent, RemoteAddonsBundle, RemoteMcVersion,
};
use crate::AppState;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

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
pub fn rename_game_version(root_path: String, old_id: String, new_id: String) -> AppResult<()> {
    version_scanner::validate_version_id(&old_id)?;
    version_scanner::validate_version_id(&new_id)?;
    version_scanner::rename_version(&PathBuf::from(root_path.trim()), &old_id, &new_id)
}

#[tauri::command]
pub fn delete_game_version(root_path: String, version_id: String) -> AppResult<()> {
    version_scanner::validate_version_id(&version_id)?;
    version_scanner::delete_version(&PathBuf::from(root_path.trim()), &version_id)
}

#[tauri::command]
pub async fn fetch_remote_mc_versions(
    state: State<'_, AppState>,
) -> AppResult<Vec<RemoteMcVersion>> {
    let mirror = state
        .db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    version_installer::fetch_remote_mc_versions(&mirror).await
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
    version_installer::fetch_remote_addons(&mirror, &mc_version).await
}

type CancelSlot = Mutex<Option<Arc<AtomicBool>>>;

struct InstallGuard<'a> {
    slot: &'a CancelSlot,
    flag: Arc<AtomicBool>,
}

impl<'a> InstallGuard<'a> {
    fn start(slot: &'a CancelSlot) -> AppResult<Self> {
        let mut active = slot
            .lock()
            .map_err(|_| AppError::Other("安装状态锁异常".into()))?;
        if active.is_some() {
            return Err(AppError::InvalidInput(
                "已有同类安装任务正在进行，请等待完成或先取消。".into(),
            ));
        }
        let flag = Arc::new(AtomicBool::new(false));
        *active = Some(flag.clone());
        Ok(Self { slot, flag })
    }
}

impl Drop for InstallGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(true, Ordering::Release);
        if let Ok(mut active) = self.slot.lock() {
            *active = None;
        }
    }
}

fn request_cancel(slot: &CancelSlot) -> AppResult<bool> {
    let active = slot
        .lock()
        .map_err(|_| AppError::Other("安装状态锁异常".into()))?;
    if let Some(flag) = active.as_ref() {
        flag.store(true, Ordering::Release);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
pub fn cancel_version_install(state: State<'_, AppState>) -> AppResult<bool> {
    request_cancel(&state.version_install_cancel)
}

#[tauri::command]
pub fn cancel_addon_attach(state: State<'_, AppState>) -> AppResult<bool> {
    request_cancel(&state.addon_attach_cancel)
}

#[derive(Clone)]
struct InstallProgress {
    app: AppHandle,
    task: &'static str,
    id: String,
}

impl InstallProgress {
    fn start(app: AppHandle, task: &'static str, label: String) -> Self {
        let progress = Self {
            app,
            task,
            id: uuid::Uuid::new_v4().to_string(),
        };
        progress.running(ProgressEvent::new(task, 0, 100, label));
        progress
    }

    fn running(&self, mut event: ProgressEvent) {
        // The shared loader and OptiFine downloads use the version task name.
        event.task = self.task.into();
        self.emit(event, "running");
    }

    fn finish<T>(&self, result: &AppResult<T>, label: String) {
        let (status, label) = match result {
            Ok(_) => ("completed", label),
            Err(AppError::Cancelled(message)) => ("cancelled", message.clone()),
            Err(err) => ("failed", err.to_string()),
        };
        self.emit(
            ProgressEvent::new(self.task, if result.is_ok() { 100 } else { 0 }, 100, label),
            status,
        );
    }

    fn emit(&self, event: ProgressEvent, status: &str) {
        let event = event
            .with_task_id(&self.id)
            .with_status(status)
            .with_cancellable(status == "running");
        let _ = self.app.emit("task-progress", event);
    }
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
    let guard = InstallGuard::start(&state.version_install_cancel)?;
    let progress = InstallProgress::start(
        app,
        "install-version",
        format!("正在准备安装 {}", req.version_name),
    );
    let running = progress.clone();
    let result = version_installer::install_new_version_cancellable(
        &state.db,
        state.storage.data_dir(),
        &req,
        &mirror,
        Some(guard.flag.clone()),
        move |evt| running.running(evt),
    )
    .await;
    progress.finish(&result, format!("版本 {} 安装完成", req.version_name));
    result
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
    let guard = InstallGuard::start(&state.addon_attach_cancel)?;
    let progress = InstallProgress::start(
        app,
        "attach-addon",
        format!("正在安装 {} 组件", req.addon_kind),
    );
    let result =
        version_installer::attach_addon_cancellable(&req, &mirror, Some(&guard.flag), |evt| {
            progress.running(evt)
        })
        .await;
    progress.finish(&result, format!("{} 组件安装完成", req.addon_kind));
    result
}

#[tauri::command]
pub fn remove_version_addon(
    root_path: String,
    version_id: String,
    addon_kind: String,
) -> AppResult<AddonOpResult> {
    version_scanner::validate_version_id(&version_id)?;
    version_installer::remove_addon_from_version(
        &PathBuf::from(root_path.trim()),
        &version_id,
        &addon_kind,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_slot_prevents_overlap_and_releases_after_cancellation() -> AppResult<()> {
        let slot = Mutex::new(None);
        assert!(!request_cancel(&slot)?);
        let first = InstallGuard::start(&slot)?;
        assert!(InstallGuard::start(&slot).is_err());
        assert!(request_cancel(&slot)?);
        assert!(first.flag.load(Ordering::Acquire));
        assert!(InstallGuard::start(&slot).is_err());
        drop(first);
        assert!(!request_cancel(&slot)?);
        let next = InstallGuard::start(&slot)?;
        assert!(!next.flag.load(Ordering::Acquire));
        Ok(())
    }
}
