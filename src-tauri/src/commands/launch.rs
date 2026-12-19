use crate::core::game_launcher;
use crate::error::AppResult;
use crate::models::{LaunchGameRequest, LaunchProfileConfig, RunningGameInfo};
use crate::AppState;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn get_launch_profile(state: State<'_, AppState>) -> AppResult<LaunchProfileConfig> {
    Ok(game_launcher::load_launch_profile(&state.db))
}

#[tauri::command]
pub fn save_launch_profile(
    state: State<'_, AppState>,
    profile: LaunchProfileConfig,
) -> AppResult<LaunchProfileConfig> {
    game_launcher::save_launch_profile(&state.db, &profile)
}

#[tauri::command]
pub async fn launch_game(
    app: AppHandle,
    state: State<'_, AppState>,
    req: LaunchGameRequest,
) -> AppResult<RunningGameInfo> {
    crate::core::version_scanner::validate_version_id(&req.version_id)?;
    game_launcher::launch_game(
        app,
        &state.db,
        &state.storage,
        state.running_games.clone(),
        req,
    )
    .await
}

#[tauri::command]
pub fn list_running_games(state: State<'_, AppState>) -> AppResult<Vec<RunningGameInfo>> {
    Ok(state.running_games.list())
}

#[tauri::command]
pub fn stop_running_game(state: State<'_, AppState>, instance_id: String) -> AppResult<()> {
    state.running_games.stop(&instance_id)
}
