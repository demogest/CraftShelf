use crate::core::{env_detector, version_installer, version_scanner};
use crate::error::{AppError, AppResult};
use crate::models::{
    AddonOpResult, AttachAddonRequest, InstallVersionRequest, InstallVersionResult,
    InstalledVersion, RemoteAddonsBundle, RemoteMcVersion,
};
use crate::AppState;
use std::path::PathBuf;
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
        let runtimes =
            env_detector::detect_java_runtimes_with_managed(&custom_javas, &managed_javas, &data_dir);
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
    let app_for_evt = app.clone();
    version_installer::install_new_version(
        &state.db,
        state.storage.data_dir(),
        &req,
        &mirror,
        move |evt| {
            let _ = app_for_evt.emit("task-progress", evt);
        },
    )
    .await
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
    version_installer::attach_addon_to_version(&req, &mirror, |evt| {
        let _ = app.emit("task-progress", evt);
    })
    .await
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
