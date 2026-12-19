use crate::core::{env_detector, mc_locator};
use crate::error::{AppError, AppResult};
use crate::models::{AppConfig, GameRoot, JavaRuntime, SystemEnvSummary};
use crate::AppState;
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub fn get_system_env() -> AppResult<SystemEnvSummary> {
    Ok(env_detector::get_system_env_summary())
}

#[tauri::command]
pub async fn scan_java_runtimes(state: State<'_, AppState>) -> AppResult<Vec<JavaRuntime>> {
    let custom = state.db.list_custom_javas()?;
    tauri::async_runtime::spawn_blocking(move || env_detector::detect_java_runtimes(&custom))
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
    Ok(env_detector::detect_java_runtimes(&custom))
}

#[tauri::command]
pub fn remove_custom_java(state: State<'_, AppState>, path: String) -> AppResult<()> {
    state.db.remove_custom_java(path.trim())
}

#[tauri::command]
pub fn set_default_java(state: State<'_, AppState>, path: Option<String>) -> AppResult<AppConfig> {
    state
        .db
        .set_setting("default_java_path", path.as_deref())?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_download_mirror(state: State<'_, AppState>, mirror: String) -> AppResult<AppConfig> {
    if mirror != "bmclapi" && mirror != "official" {
        return Err(AppError::InvalidInput(format!("不支持的下载源: {mirror}")));
    }
    state.db.set_setting("download_mirror", Some(&mirror))?;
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
