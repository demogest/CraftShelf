use crate::core::instance_assets::{
    Asset, ConfigEntry, DeletedWorld, FileInfo, Instance, Kind, Listing, World,
};
use crate::error::{AppError, AppResult};
use crate::AppState;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::State;

// Serialize operations so two commands cannot race a rename, a .bak rotation
// or a staged world restore, even when different versions share a game root.
static ASSET_LOCK: Mutex<()> = Mutex::new(());

async fn run<T: Send + 'static>(
    state: State<'_, AppState>,
    game_dir: String,
    op: impl FnOnce(&Instance) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ASSET_LOCK
            .lock()
            .map_err(|_| AppError::Other("实例资产锁异常".into()))?;
        let game = Instance::open(Path::new(&game_dir))?;
        if !db
            .list_saved_game_roots()?
            .iter()
            .any(|root| same_directory(&game.root, Path::new(&root.path)))
        {
            return Err(AppError::InvalidInput(
                "请选择已登记的游戏根目录或其版本目录".into(),
            ));
        }
        op(&game)
    })
    .await
    .map_err(|e| AppError::Other(format!("实例资产操作异常: {e}")))?
}

fn same_directory(canonical: &Path, other: &Path) -> bool {
    let Ok(path) = other.canonicalize() else {
        return false;
    };
    #[cfg(windows)]
    {
        canonical.as_os_str().eq_ignore_ascii_case(path.as_os_str())
    }
    #[cfg(not(windows))]
    {
        canonical == path
    }
}

fn ensure_stopped(
    game: &Instance,
    running: impl IntoIterator<Item = impl AsRef<Path>>,
) -> AppResult<()> {
    if running
        .into_iter()
        .any(|path| same_directory(&game.game_dir, path.as_ref()))
    {
        return Err(AppError::InvalidInput(
            "该游戏目录正在使用中，请先关闭游戏再删除或还原存档".into(),
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn list_instance_assets(
    state: State<'_, AppState>,
    game_dir: String,
    kind: Kind,
    save_name: Option<String>,
) -> AppResult<Listing<Asset>> {
    run(state, game_dir, move |game| {
        game.list_assets(kind, save_name.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn toggle_instance_asset(
    state: State<'_, AppState>,
    game_dir: String,
    kind: Kind,
    file_name: String,
    enabled: bool,
    save_name: Option<String>,
) -> AppResult<String> {
    run(state, game_dir, move |game| {
        game.toggle(kind, &file_name, enabled, save_name.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn delete_instance_asset(
    state: State<'_, AppState>,
    game_dir: String,
    kind: Kind,
    file_name: String,
    save_name: Option<String>,
) -> AppResult<()> {
    run(state, game_dir, move |game| {
        game.delete_asset(kind, &file_name, save_name.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn import_instance_assets(
    state: State<'_, AppState>,
    game_dir: String,
    kind: Kind,
    source_paths: Vec<PathBuf>,
    save_name: Option<String>,
) -> AppResult<Vec<String>> {
    run(state, game_dir, move |game| {
        game.import(kind, &source_paths, save_name.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn list_world_saves_detailed(
    state: State<'_, AppState>,
    game_dir: String,
) -> AppResult<Listing<World>> {
    run(state, game_dir, move |game| game.worlds()).await
}

#[tauri::command]
pub async fn backup_world_save(
    state: State<'_, AppState>,
    game_dir: String,
    save_name: String,
) -> AppResult<FileInfo> {
    run(state, game_dir, move |game| game.backup(&save_name)).await
}

#[tauri::command]
pub async fn list_world_save_backups(
    state: State<'_, AppState>,
    game_dir: String,
    save_name: String,
) -> AppResult<Listing<FileInfo>> {
    run(state, game_dir, move |game| game.list_backups(&save_name)).await
}

#[tauri::command]
pub async fn restore_world_save_backup(
    state: State<'_, AppState>,
    game_dir: String,
    save_name: String,
    backup_file_name: String,
) -> AppResult<()> {
    let running = state.running_games.clone();
    run(state, game_dir, move |game| {
        game.restore(&save_name, &backup_file_name, || {
            ensure_stopped(game, running.list().into_iter().map(|info| info.game_dir))
        })
    })
    .await
}

#[tauri::command]
pub async fn delete_world_save(
    state: State<'_, AppState>,
    game_dir: String,
    save_name: String,
    backup_first: bool,
) -> AppResult<DeletedWorld> {
    let running = state.running_games.clone();
    run(state, game_dir, move |game| {
        game.delete_world(&save_name, backup_first, || {
            ensure_stopped(game, running.list().into_iter().map(|info| info.game_dir))
        })
    })
    .await
}

#[tauri::command]
pub async fn list_instance_screenshots(
    state: State<'_, AppState>,
    game_dir: String,
) -> AppResult<Listing<FileInfo>> {
    run(state, game_dir, move |game| game.screenshots()).await
}

#[tauri::command]
pub async fn list_instance_configs(
    state: State<'_, AppState>,
    game_dir: String,
) -> AppResult<Listing<ConfigEntry>> {
    run(state, game_dir, move |game| game.configs()).await
}

#[tauri::command]
pub async fn read_instance_config(
    state: State<'_, AppState>,
    game_dir: String,
    rel_path: String,
) -> AppResult<String> {
    run(state, game_dir, move |game| game.read_config(&rel_path)).await
}

#[tauri::command]
pub async fn save_instance_config(
    state: State<'_, AppState>,
    game_dir: String,
    rel_path: String,
    content: String,
) -> AppResult<()> {
    run(state, game_dir, move |game| {
        game.save_config(&rel_path, &content)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_game_blocks_shared_dir_but_not_other_versions() -> AppResult<()> {
        let root = tempfile::tempdir()?;
        let version = root.path().join("versions/V");
        std::fs::create_dir_all(&version)?;
        let game = Instance::open(&version)?;
        let running = root.path().join(".");
        assert!(ensure_stopped(&game, [&running]).is_err());
        std::fs::create_dir(version.join("mods"))?;
        let isolated = Instance::open(&version)?;
        ensure_stopped(&isolated, [&running])?;
        assert!(ensure_stopped(&isolated, [&version]).is_err());
        Ok(())
    }
}
