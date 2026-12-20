use crate::core::{analyzer, destructive_guard, snapshots, sync_engine};
use crate::error::{AppError, AppResult};
use crate::models::{
    CreatePresetInput, PresetDetail, PresetSummary, ScanDirResult, SyncPreview, SyncResult,
    UpdatePresetInput,
};
use crate::AppState;
use rusqlite::OptionalExtension;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub fn create_preset_snapshot(
    state: State<'_, AppState>,
    preset_id: String,
    label: String,
    reason: String,
) -> AppResult<String> {
    let _guard = state.storage.begin_write()?;
    snapshots::create_preset_snapshot(&state.db, &preset_id, &label, &reason)
}

#[tauri::command]
pub fn list_preset_snapshots(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<Vec<snapshots::Snapshot>> {
    snapshots::list_preset_snapshots(&state.db, &preset_id)
}

#[tauri::command]
pub fn diff_preset_snapshot(
    state: State<'_, AppState>,
    preset_id: String,
    snapshot_id: String,
) -> AppResult<snapshots::SnapshotDiff> {
    snapshots::diff_preset_snapshot(&state.db, &preset_id, &snapshot_id)
}

#[tauri::command]
pub async fn restore_preset_snapshot(
    state: State<'_, AppState>,
    preset_id: String,
    snapshot_id: String,
) -> AppResult<bool> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let running = state.running_games.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
        let mods = cfg
            .game_mods_dir
            .as_deref()
            .map(Path::new)
            .filter(|_| cfg.active_preset_id.as_deref() == Some(preset_id.as_str()));
        // A modpack rollback writes its own instance even if another preset is active.
        if let Some(target) = rollback_mods_dir(&db, &snapshot_id)? {
            destructive_guard::ensure_mods_dir_not_running(&running, &target, "恢复整合包快照")?;
        }
        if let Some(dir) = mods {
            destructive_guard::ensure_mods_dir_not_running(&running, dir, "恢复预设快照")?;
        }
        snapshots::restore_preset_snapshot(
            &db,
            &storage,
            &preset_id,
            &snapshot_id,
            mods,
            &cfg.disabled_mode,
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("恢复快照异常：{e}")))?
}

fn rollback_mods_dir(db: &crate::db::Database, snapshot_id: &str) -> AppResult<Option<PathBuf>> {
    db.with_conn(|conn| {
        let version_dir: Option<Option<String>> = conn.query_row(
            "SELECT json_extract(baseline, '$.versionDir') FROM modpack_rollbacks WHERE snapshot_id=?1",
            [snapshot_id], |row| row.get(0),
        ).optional()?;
        Ok(version_dir.flatten().map(|dir| Path::new(&dir).join("mods")))
    })
}

#[tauri::command]
pub fn delete_expired_snapshots(
    state: State<'_, AppState>,
    preset_id: String,
    before: String,
) -> AppResult<usize> {
    let _guard = state.storage.begin_write()?;
    snapshots::delete_expired_snapshots(&state.db, &preset_id, &before)
}

#[tauri::command]
pub fn delete_preset_snapshot(state: State<'_, AppState>, snapshot_id: String) -> AppResult<()> {
    let _guard = state.storage.begin_write()?;
    snapshots::delete_preset_snapshot(&state.db, &snapshot_id)
}

#[tauri::command]
pub fn list_presets(state: State<'_, AppState>) -> AppResult<Vec<PresetSummary>> {
    state.db.list_presets()
}

#[tauri::command]
pub async fn get_preset_detail(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<PresetDetail> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let preset = db.get_preset_summary(&preset_id)?;
        let mods = db.get_preset_mods(&preset_id)?;
        let issues = analyzer::analyze_preset(&preset.loader, &mods);
        Ok(PresetDetail {
            preset,
            mods,
            issues,
        })
    })
    .await
    .map_err(|e| AppError::Other(format!("加载预设详情异常: {e}")))?
}

#[tauri::command]
pub fn create_preset(
    state: State<'_, AppState>,
    input: CreatePresetInput,
) -> AppResult<PresetSummary> {
    let _guard = state.storage.begin_write()?;
    state.db.create_preset(&input)
}

#[tauri::command]
pub fn update_preset(
    state: State<'_, AppState>,
    input: UpdatePresetInput,
) -> AppResult<PresetSummary> {
    let _guard = state.storage.begin_write()?;
    state.db.update_preset(&input)
}

#[tauri::command]
pub fn delete_preset(state: State<'_, AppState>, preset_id: String) -> AppResult<()> {
    let _guard = state.storage.begin_write()?;
    state.db.delete_preset(&preset_id)
}

#[tauri::command]
pub fn clone_preset(
    state: State<'_, AppState>,
    source_id: String,
    new_name: String,
) -> AppResult<PresetSummary> {
    let _guard = state.storage.begin_write()?;
    state.db.clone_preset(&source_id, &new_name)
}

#[tauri::command]
pub async fn add_library_mods_to_preset(
    state: State<'_, AppState>,
    preset_id: String,
    mod_hashes: Vec<String>,
) -> AppResult<usize> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
        db.add_library_mods_to_preset_batch(&preset_id, &mod_hashes)
    })
    .await
    .map_err(|e| AppError::Other(format!("添加模组到预设异常: {e}")))?
}

#[tauri::command]
pub fn set_preset_mods_enabled(
    state: State<'_, AppState>,
    preset_id: String,
    mod_hashes: Vec<String>,
    enabled: bool,
) -> AppResult<()> {
    let _guard = state.storage.begin_write()?;
    state
        .db
        .set_preset_mods_enabled(&preset_id, &mod_hashes, enabled)
}

#[tauri::command]
pub fn remove_mods_from_preset(
    state: State<'_, AppState>,
    preset_id: String,
    mod_hashes: Vec<String>,
) -> AppResult<()> {
    let _guard = state.storage.begin_write()?;
    state.db.remove_mods_from_preset(&preset_id, &mod_hashes)
}

#[tauri::command]
pub async fn scan_game_dir(
    app: AppHandle,
    state: State<'_, AppState>,
    dir_path: String,
    create_preset_name: Option<String>,
) -> AppResult<ScanDirResult> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    let pb = PathBuf::from(dir_path.trim());

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
        sync_engine::scan_game_dir(&db, &storage, &pb, create_preset_name, |evt| {
            let _ = app.emit("task-progress", evt);
        })
    })
    .await
    .map_err(|e| AppError::Other(format!("扫描任务异常: {e}")))?
}

#[tauri::command]
pub async fn preview_switch_preset(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<SyncPreview> {
    let db = state.db.clone();
    let data_dir = state.storage.data_dir().to_string_lossy().to_string();
    let cfg = db.get_config(&data_dir)?;
    let Some(game_dir) = cfg.game_mods_dir else {
        return Err(AppError::InvalidInput(
            "请先在设置或侧边栏绑定游戏 mods 目录".into(),
        ));
    };
    let disabled_mode = cfg.disabled_mode;

    tauri::async_runtime::spawn_blocking(move || {
        sync_engine::preview_switch(&db, &preset_id, &PathBuf::from(game_dir), &disabled_mode)
    })
    .await
    .map_err(|e| AppError::Other(format!("预览任务异常: {e}")))?
}

#[tauri::command]
pub async fn apply_preset(state: State<'_, AppState>, preset_id: String) -> AppResult<SyncResult> {
    let running = state.running_games.clone();
    let db = state.db.clone();
    let storage = state.storage.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;

        let data_dir = storage.data_dir().to_string_lossy().to_string();
        let cfg = db.get_config(&data_dir)?;
        let Some(game_dir) = cfg.game_mods_dir else {
            return Err(AppError::InvalidInput("请先绑定游戏 mods 目录".into()));
        };
        let disabled_mode = cfg.disabled_mode;

        destructive_guard::ensure_mods_dir_not_running(&running, Path::new(&game_dir), "同步预设")?;
        sync_engine::apply_preset_locked(
            &db,
            &storage,
            &preset_id,
            &PathBuf::from(game_dir),
            &disabled_mode,
        )
    })
    .await
    .map_err(|e| AppError::Other(format!("同步任务异常: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_targets_its_own_version_even_without_bound_mods() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::Database::open(&dir.path().join("test.db")).unwrap();
        let preset = db
            .create_preset(&CreatePresetInput {
                name: "test".into(),
                description: String::new(),
                mc_version: String::new(),
                loader: "fabric".into(),
                accent_color: String::new(),
            })
            .unwrap();
        let id = snapshots::create_preset_snapshot(&db, &preset.id, "snapshot", "manual").unwrap();
        assert_eq!(rollback_mods_dir(&db, &id).unwrap(), None);
        let version = dir.path().join("versions/pack");
        let baseline = serde_json::json!({"versionDir":version}).to_string();
        db.with_conn(|conn| {
            conn.execute("INSERT INTO modpack_rollbacks(snapshot_id,baseline,target_revision) VALUES (?1,?2,'r')",[&id,&baseline])?;
            Ok(())
        }).unwrap();
        assert_eq!(
            rollback_mods_dir(&db, &id).unwrap(),
            Some(version.join("mods"))
        );
    }
}
