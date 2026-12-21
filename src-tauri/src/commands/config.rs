use crate::core::platform_capabilities::{current_platform_capabilities, PlatformCapabilities};
use crate::core::storage::{DataDirRecoveryState, DataDirSource};
use crate::core::{mc_locator, storage};
use crate::error::{AppError, AppResult};
use crate::models::{AppConfig, DetectedMcDir, MigrateDataDirResult};
use crate::AppState;
use std::path::{Component, Path, PathBuf, Prefix};
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub fn get_platform_capabilities() -> PlatformCapabilities {
    current_platform_capabilities()
}

#[tauri::command]
pub fn get_data_dir_recovery_state(state: State<'_, AppState>) -> Option<DataDirRecoveryState> {
    state
        .data_dir_recovery
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

#[tauri::command]
pub fn resolve_data_dir_recovery(
    state: State<'_, AppState>,
    action: String,
    new_path: Option<String>,
) -> AppResult<DataDirRecoveryState> {
    let _guard = state.storage.begin_write()?;
    let mut pending = state
        .data_dir_recovery
        .lock()
        .map_err(|_| AppError::Other("数据目录恢复状态锁异常".into()))?;
    resolve_recovery(
        &mut pending,
        &state.default_app_data_dir,
        &action,
        new_path.as_deref(),
    )
}

fn resolve_recovery(
    pending: &mut Option<DataDirRecoveryState>,
    default_dir: &Path,
    action: &str,
    new_path: Option<&str>,
) -> AppResult<DataDirRecoveryState> {
    let mut result = pending
        .as_ref()
        .filter(|s| s.needs_recovery)
        .cloned()
        .ok_or_else(|| AppError::InvalidInput("当前没有待恢复的数据目录".into()))?;
    match action {
        "retry" => {
            let original = Path::new(&result.configured_dir);
            if !original.is_dir() {
                return Err(AppError::DataDirUnavailable(
                    "原数据目录仍不可用，请检查路径或重新连接磁盘".into(),
                ));
            }
            storage::validate_existing_or_creatable_custom_data_dir(original)?;
        }
        "relocate" => {
            let path = Path::new(new_path.unwrap_or_default().trim());
            if !path.is_absolute() {
                return Err(AppError::InvalidInput(
                    "请选择新的数据目录（绝对路径）".into(),
                ));
            }
            let source = if result.source == "exe_pointer" {
                DataDirSource::ExePointer
            } else {
                DataDirSource::AppDataPointer
            };
            storage::validate_existing_or_creatable_custom_data_dir(path)?;
            storage::update_custom_data_dir_pointer(default_dir, path, source)?;
            result.configured_dir = path.to_string_lossy().into_owned();
            if source == DataDirSource::AppDataPointer {
                result.source = "appdata_pointer".into();
                result.pointer_file = Some(
                    default_dir
                        .join("data_dir.txt")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        "use_default" => {
            let was_portable_auto = result.source == "portable_auto";
            storage::clear_custom_data_dir_pointers(default_dir)?;
            if was_portable_auto
                || storage::resolve_data_dir_detailed(default_dir).source
                    == DataDirSource::PortableAuto
            {
                storage::update_custom_data_dir_pointer(
                    default_dir,
                    default_dir,
                    DataDirSource::AppDataPointer,
                )?;
            }
            result.configured_dir.clone_from(&result.default_dir);
            result.source = "default".into();
            result.pointer_file = None;
            result.error_message.clear();
            result.needs_recovery = false;
            *pending = None;
            return Ok(result);
        }
        _ => return Err(AppError::InvalidInput("未知的数据目录恢复操作".into())),
    }
    result.needs_recovery = false;
    result.error_message = "数据目录已就绪，请重启 CraftShelf 加载。".into();
    *pending = Some(result.clone());
    Ok(result)
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> AppResult<AppConfig> {
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_game_mods_dir(state: State<'_, AppState>, path: String) -> AppResult<AppConfig> {
    let _guard = state.storage.begin_write()?;
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("目录路径不能为空".into()));
    }
    let pb = PathBuf::from(trimmed);
    if !pb.exists() {
        std::fs::create_dir_all(&pb)?;
    }
    if !pb.is_dir() {
        return Err(AppError::InvalidInput("所选路径不是有效文件夹".into()));
    }
    state.db.set_setting("game_mods_dir", Some(trimmed))?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_disabled_mode(state: State<'_, AppState>, mode: String) -> AppResult<AppConfig> {
    let _guard = state.storage.begin_write()?;
    if mode != "omit" && mode != "rename_disabled" {
        return Err(AppError::InvalidInput(format!("不支持的禁用策略: {mode}")));
    }
    state.db.set_setting("disabled_mode", Some(&mode))?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_theme(state: State<'_, AppState>, theme: String) -> AppResult<AppConfig> {
    let _guard = state.storage.begin_write()?;
    if !matches!(theme.as_str(), "system" | "dark" | "light") {
        return Err(AppError::InvalidInput(format!("不支持的主题: {theme}")));
    }
    state.db.set_setting("theme", Some(&theme))?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_onboarding_completed(
    state: State<'_, AppState>,
    completed: bool,
) -> AppResult<AppConfig> {
    let _guard = state.storage.begin_write()?;
    state.db.set_setting(
        "onboarding_completed",
        Some(if completed { "1" } else { "0" }),
    )?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn detect_minecraft_dirs() -> AppResult<Vec<DetectedMcDir>> {
    Ok(mc_locator::detect_minecraft_dirs())
}

fn is_unc_or_device_path(raw: &str, pb: &std::path::Path) -> bool {
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return true;
    }
    for comp in pb.components() {
        if let Component::Prefix(p) = comp {
            if matches!(
                p.kind(),
                Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::DeviceNS(..)
            ) {
                return true;
            }
        }
    }
    false
}

#[tauri::command]
pub fn open_local_path(path: String) -> AppResult<()> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(AppError::InvalidInput("路径不能为空".into()));
    }
    let pb = PathBuf::from(trimmed);
    if is_unc_or_device_path(trimmed, &pb) {
        return Err(AppError::InvalidInput(
            "出于安全考虑，不支持打开网络共享 (UNC) 或设备路径".into(),
        ));
    }

    if !pb.exists() {
        let leaf = pb
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let is_mc_subdir = matches!(
            leaf.as_str(),
            "mods" | "shaderpacks" | "resourcepacks" | "saves"
        );
        if is_mc_subdir && pb.parent().map(|p| p.is_dir()).unwrap_or(false) {
            std::fs::create_dir_all(&pb)?;
        } else {
            return Err(AppError::NotFound(format!("目录不存在: {}", pb.display())));
        }
    }

    if !pb.is_dir() {
        return Err(AppError::InvalidInput(
            "仅支持打开本地文件夹，禁止直接启动或打开文件".into(),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&pb)
            .spawn()
            .map_err(|e| AppError::Other(format!("启动资源管理器失败: {e}")))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&pb)
            .spawn()
            .map_err(|e| AppError::Other(format!("打开访达失败: {e}")))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&pb)
            .spawn()
            .map_err(|e| AppError::Other(format!("打开文件管理器失败: {e}")))?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_exe_dir() -> AppResult<String> {
    let dir = storage::current_exe_dir()
        .ok_or_else(|| AppError::Other("无法获取当前程序所在目录".into()))?;
    Ok(dir.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn migrate_data_dir(
    app: AppHandle,
    state: State<'_, AppState>,
    target_dir: Option<String>,
    use_portable: bool,
) -> AppResult<MigrateDataDirResult> {
    let default_app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::Other(format!("无法获取默认数据目录: {e}")))?;
    let old_dir = state.storage.data_dir().to_path_buf();

    let dest = if use_portable {
        let exe_dir = storage::current_exe_dir()
            .ok_or_else(|| AppError::Other("无法获取程序所在目录".into()))?;
        exe_dir.join("CraftShelfData")
    } else {
        let raw = target_dir.unwrap_or_default();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(AppError::InvalidInput("请选择目标数据目录".into()));
        }
        PathBuf::from(trimmed)
    };

    let db = state.db.clone();
    let storage = state.storage.clone();

    let (copied_files, old_dir, dest) = tauri::async_runtime::spawn_blocking(move || {
        let copied = migrate_and_freeze(&storage, &db, &default_app_data, &dest, use_portable)?;
        Ok::<_, AppError>((copied, old_dir, dest))
    })
    .await
    .map_err(|e| AppError::Other(format!("数据目录迁移任务异常: {e}")))??;

    Ok(MigrateDataDirResult {
        old_data_dir: old_dir.to_string_lossy().to_string(),
        new_data_dir: dest.to_string_lossy().to_string(),
        copied_files,
        is_portable: use_portable,
    })
}

#[tauri::command]
pub fn restart_app(app: AppHandle) {
    app.restart();
}

// Also freeze writes through the shared SQLite connection from commands outside
// the CAS pipeline. VACUUM INTO uses a separate connection to the same WAL.
fn migrate_and_freeze(
    storage: &storage::CasStorage,
    db: &crate::db::Database,
    app_data: &std::path::Path,
    dest: &std::path::Path,
    portable: bool,
) -> AppResult<usize> {
    let _guard = storage.begin_maintenance()?;
    db.with_conn(|c| {
        c.pragma_update(None, "query_only", true)?;
        Ok(())
    })?;
    match storage::migrate_data_directory(storage.data_dir(), app_data, dest, portable) {
        Ok(count) => {
            storage.mark_migrated();
            Ok(count)
        }
        Err(err) => {
            db.with_conn(|c| {
                c.pragma_update(None, "query_only", false)?;
                Ok(())
            })?;
            Err(err)
        }
    }
}

#[cfg(test)]
mod reliability_tests {
    use super::*;
    #[test]
    fn only_successful_migration_freezes_old_database() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("data");
        let dst = tmp.path().join("dest");
        let storage = storage::CasStorage::new(&src).unwrap();
        let db = crate::db::Database::open(&storage.db_path()).unwrap();
        assert!(migrate_and_freeze(&storage, &db, &src, &src, false).is_err());
        db.set_setting("test", Some("first")).unwrap();
        migrate_and_freeze(&storage, &db, &src, &dst, false).unwrap();
        assert!(db.set_setting("test", Some("late")).is_err());
        assert!(storage.begin_write().is_err());
        let next = crate::db::Database::open(&dst.join("craftshelf.db")).unwrap();
        assert_eq!(next.get_setting("test").unwrap().as_deref(), Some("first"));
    }

    #[test]
    fn recovery_validates_before_updating_pointer_and_keeps_active_directory() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let old = base.join("missing");
        let new = base.join("new");
        let pointer = base.join("data_dir.txt");
        std::fs::write(&pointer, old.to_str().unwrap()).unwrap();
        let mut pending = Some(DataDirRecoveryState {
            needs_recovery: true,
            configured_dir: old.display().to_string(),
            default_dir: base.display().to_string(),
            active_dir: base.display().to_string(),
            source: "appdata_pointer".into(),
            error_message: "offline".into(),
            pointer_file: Some(pointer.display().to_string()),
        });
        for (action, path) in [
            ("retry", None),
            ("relocate", None),
            ("relocate", Some("relative")),
            ("unknown", None),
        ] {
            assert!(resolve_recovery(&mut pending, base, action, path).is_err());
            assert!(pending.as_ref().unwrap().needs_recovery);
            assert_eq!(
                std::fs::read_to_string(&pointer).unwrap(),
                old.to_str().unwrap()
            );
        }
        std::fs::create_dir(&old).unwrap();
        let retried = resolve_recovery(&mut pending.clone(), base, "retry", None).unwrap();
        assert!(!retried.needs_recovery && retried.error_message.contains("重启"));
        let moved = resolve_recovery(&mut pending, base, "relocate", new.to_str()).unwrap();
        assert!(!pending.unwrap().needs_recovery);
        assert_eq!(moved.active_dir, base.to_str().unwrap());
        assert_eq!(
            std::fs::read_to_string(&pointer).unwrap(),
            new.to_str().unwrap()
        );
        assert!(new.is_dir() && old.is_dir());
    }
}
