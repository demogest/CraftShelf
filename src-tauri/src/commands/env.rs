use crate::core::java_config::{
    IMAGE_TYPE_JRE, MIRROR_BMCLAPI, MIRROR_OFFICIAL, SETTING_DOWNLOAD_MIRROR,
    SETTING_JAVA_INSTALL_DIR,
};
use crate::core::storage::{CasStorage, PendingInstall};
use crate::core::{env_detector, java_installer, mc_locator};
use crate::error::{AppError, AppResult};
use crate::models::{
    AppConfig, GameRoot, InstallJavaRequest, InstallJavaResult, JavaRuntime, RemoteJavaRelease,
    SystemEnvSummary,
};
use crate::AppState;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

struct JavaInstallSlotGuard {
    _reservation: PendingInstall,
    slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl Drop for JavaInstallSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }
}

fn acquire_java_install_slot(
    storage: &CasStorage,
    slot: &Arc<Mutex<Option<Arc<AtomicBool>>>>,
) -> AppResult<(Arc<AtomicBool>, JavaInstallSlotGuard)> {
    // The installer writes its download, staging directory and final swap under
    // runtimes/. Exclude migration for that whole interval without holding locks.
    let reservation = storage.reserve_install()?;
    let mut guard = slot
        .lock()
        .map_err(|_| AppError::Other("Java 安装状态锁异常".into()))?;
    if guard.is_some() {
        return Err(AppError::InvalidInput(
            "当前已有 Java 安装任务正在进行，请等待完成或先取消".into(),
        ));
    }
    let flag = Arc::new(AtomicBool::new(false));
    *guard = Some(flag.clone());
    Ok((
        flag,
        JavaInstallSlotGuard {
            slot: slot.clone(),
            _reservation: reservation,
        },
    ))
}

fn cancel_java_install_slot(slot: &Arc<Mutex<Option<Arc<AtomicBool>>>>) -> AppResult<bool> {
    let guard = slot
        .lock()
        .map_err(|_| AppError::Other("Java 安装状态锁异常".into()))?;
    if let Some(flag) = guard.as_ref() {
        flag.store(true, Ordering::Relaxed);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub fn get_system_env() -> AppResult<SystemEnvSummary> {
    Ok(env_detector::get_system_env_summary())
}

#[tauri::command]
pub async fn scan_java_runtimes(state: State<'_, AppState>) -> AppResult<Vec<JavaRuntime>> {
    let custom = state.db.list_custom_javas()?;
    let managed = state.db.list_managed_javas()?;
    let data_dir = state.storage.data_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        env_detector::detect_java_runtimes_with_managed(&custom, &managed, &data_dir)
    })
    .await
    .map_err(|e| AppError::Other(format!("扫描 Java 异常: {e}")))
}

#[tauri::command]
pub fn add_custom_java(state: State<'_, AppState>, path: String) -> AppResult<Vec<JavaRuntime>> {
    let trimmed = path.trim();
    let pb = PathBuf::from(trimmed);
    if !pb.is_file() {
        return Err(AppError::NotFound("所选 Java 可执行文件不存在".into()));
    }
    state.db.add_custom_java(trimmed)?;
    let custom = state.db.list_custom_javas()?;
    let managed = state.db.list_managed_javas()?;
    Ok(env_detector::detect_java_runtimes_with_managed(
        &custom,
        &managed,
        state.storage.data_dir(),
    ))
}

#[tauri::command]
pub fn remove_custom_java(state: State<'_, AppState>, path: String) -> AppResult<()> {
    state.db.remove_custom_java(path.trim())
}

#[tauri::command]
pub fn set_default_java(state: State<'_, AppState>, path: Option<String>) -> AppResult<AppConfig> {
    env_detector::store_default_java_path(
        &state.db,
        state.storage.data_dir(),
        path.as_deref(),
    )?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_java_install_dir(
    state: State<'_, AppState>,
    path: Option<String>,
) -> AppResult<AppConfig> {
    let cleaned = path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    match cleaned {
        Some(custom_path) => {
            let pb = PathBuf::from(&custom_path);
            java_installer::ensure_writable_install_root(&pb)?;
            let default_root = java_installer::default_java_install_root(state.storage.data_dir());
            if crate::core::storage::paths_equal(&pb, &default_root) {
                state.db.set_setting(SETTING_JAVA_INSTALL_DIR, None)?;
            } else {
                state
                    .db
                    .set_setting(SETTING_JAVA_INSTALL_DIR, Some(&custom_path))?;
            }
        }
        None => {
            state.db.set_setting(SETTING_JAVA_INSTALL_DIR, None)?;
        }
    }

    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub async fn fetch_remote_java_releases(
    state: State<'_, AppState>,
    image_type: Option<String>,
) -> AppResult<Vec<RemoteJavaRelease>> {
    let mirror = state
        .db
        .get_setting(SETTING_DOWNLOAD_MIRROR)?
        .unwrap_or_else(|| MIRROR_BMCLAPI.to_string());
    let img = image_type.as_deref().unwrap_or(IMAGE_TYPE_JRE);
    java_installer::fetch_remote_java_releases(&mirror, img).await
}

#[tauri::command]
pub async fn install_java_runtime(
    app: AppHandle,
    state: State<'_, AppState>,
    req: InstallJavaRequest,
) -> AppResult<InstallJavaResult> {
    state.storage.ensure_writable()?;
    let (cancel_flag, _slot_guard) =
        acquire_java_install_slot(&state.storage, &state.java_install_cancel)?;
    let mirror = state
        .db
        .get_setting(SETTING_DOWNLOAD_MIRROR)?
        .unwrap_or_else(|| MIRROR_BMCLAPI.to_string());
    // The reservation keeps this check valid through the swap and DB registration.
    state.storage.ensure_writable()?;
    java_installer::install_java_runtime(
        &state.db,
        state.storage.data_dir(),
        &state.running_games,
        &mirror,
        &req,
        cancel_flag,
        |evt| {
            let _ = app.emit("task-progress", evt);
        },
    )
    .await
}

#[tauri::command]
pub fn cancel_java_install(state: State<'_, AppState>) -> AppResult<bool> {
    cancel_java_install_slot(&state.java_install_cancel)
}

#[tauri::command]
pub async fn uninstall_managed_java(
    state: State<'_, AppState>,
    managed_id: Option<String>,
    install_dir: String,
) -> AppResult<Vec<JavaRuntime>> {
    state.storage.ensure_writable()?;
    let db = state.db.clone();
    let storage = state.storage.clone();
    let running_games = state.running_games.clone();
    tauri::async_runtime::spawn_blocking(move || {
        uninstall_java_from_storage(
            &storage,
            &db,
            &running_games,
            managed_id.as_deref(),
            &install_dir,
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("卸载 Java 异常: {e}")))?
}

fn uninstall_java_from_storage(
    storage: &CasStorage,
    db: &crate::db::Database,
    running_games: &crate::core::game_launcher::RunningGameRegistry,
    managed_id: Option<&str>,
    install_dir: &str,
) -> AppResult<Vec<JavaRuntime>> {
    // begin_write rechecks ensure_writable after waiting for migration.
    let _guard = storage.begin_write()?;
    java_installer::uninstall_managed_java(
        db,
        storage.data_dir(),
        running_games,
        managed_id,
        install_dir,
    )
}

#[tauri::command]
pub fn set_download_mirror(state: State<'_, AppState>, mirror: String) -> AppResult<AppConfig> {
    if mirror != MIRROR_BMCLAPI && mirror != MIRROR_OFFICIAL {
        return Err(AppError::InvalidInput(format!("不支持的下载源: {mirror}")));
    }
    state
        .db
        .set_setting(SETTING_DOWNLOAD_MIRROR, Some(&mirror))?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub async fn scan_game_roots(state: State<'_, AppState>) -> AppResult<Vec<GameRoot>> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let detected = mc_locator::detect_game_roots();
        for root in detected {
            let _ = db.upsert_game_root(&root.name, &root.path, &root.launcher_type, true);
        }
        let mut saved = db.list_saved_game_roots()?;
        for r in &mut saved {
            r.version_count = mc_locator::count_versions_in_root(&PathBuf::from(&r.path));
        }
        // Auto-select first root if none is active
        if db.get_setting("active_game_root_id")?.is_none() {
            if let Some(first) = saved.first() {
                let _ = db.set_setting("active_game_root_id", Some(&first.id));
            }
        }
        Ok(saved)
    })
    .await
    .map_err(|e| AppError::Other(format!("扫描游戏根目录异常: {e}")))?
}

#[tauri::command]
pub fn add_game_root(
    state: State<'_, AppState>,
    name: String,
    path: String,
) -> AppResult<GameRoot> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("游戏目录路径不能为空".into()));
    }
    let pb = PathBuf::from(trimmed);
    if !pb.exists() {
        std::fs::create_dir_all(&pb)?;
    } else if !pb.is_dir() {
        return Err(AppError::InvalidInput("所选路径已存在但不是文件夹".into()));
    }

    let label = if name.trim().is_empty() {
        pb.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "自定义目录".to_string())
    } else {
        name.trim().to_string()
    };
    let mut root = state.db.upsert_game_root(&label, trimmed, "custom", false)?;
    root.version_count = mc_locator::count_versions_in_root(&pb);
    state.db.set_setting("active_game_root_id", Some(&root.id))?;
    Ok(root)
}

#[tauri::command]
pub fn remove_game_root(state: State<'_, AppState>, root_id: String) -> AppResult<()> {
    state.db.delete_game_root(&root_id)
}

#[tauri::command]
pub fn set_active_game_root(state: State<'_, AppState>, root_id: String) -> AppResult<AppConfig> {
    state.db.set_setting("active_game_root_id", Some(&root_id))?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_install_slot_prevents_concurrency_and_supports_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = CasStorage::new(tmp.path()).unwrap();
        let slot: Arc<Mutex<Option<Arc<AtomicBool>>>> = Arc::new(Mutex::new(None));
        assert!(!cancel_java_install_slot(&slot).unwrap());

        let (flag, guard) = acquire_java_install_slot(&storage, &slot).unwrap();
        assert!(acquire_java_install_slot(&storage, &slot).is_err());
        assert!(storage.begin_maintenance().is_err());
        assert!(storage.begin_write().is_ok());
        assert!(!flag.load(Ordering::Relaxed));
        assert!(cancel_java_install_slot(&slot).unwrap());
        assert!(flag.load(Ordering::Relaxed));

        drop(guard);
        assert!(!cancel_java_install_slot(&slot).unwrap());
        assert!(storage.begin_maintenance().is_ok());
        let (_flag2, guard2) = acquire_java_install_slot(&storage, &slot).unwrap();
        drop(guard2);
        storage.mark_migrated();
        assert!(acquire_java_install_slot(&storage, &slot).is_err());
        assert!(slot.lock().unwrap().is_none());
    }

    #[test]
    fn java_uninstall_after_freeze_keeps_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = CasStorage::new(tmp.path()).unwrap();
        let db = crate::db::Database::open(&storage.db_path()).unwrap();
        let runtime = java_installer::default_java_install_root(tmp.path()).join("test-java");
        std::fs::create_dir(&runtime).unwrap();
        let marker = runtime.join(crate::core::java_config::MANAGED_JAVA_MARKER);
        std::fs::write(&marker, b"{}").unwrap();
        storage.ensure_writable().unwrap();
        // Migration completed while the uninstall was queued on the blocking pool.
        storage.mark_migrated();
        let result = uninstall_java_from_storage(
            &storage,
            &db,
            &Default::default(),
            None,
            &runtime.to_string_lossy(),
        );
        assert!(marker.is_file());
        assert!(result.is_err());
    }
}
