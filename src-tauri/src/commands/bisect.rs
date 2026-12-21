use crate::core::mod_bisect::{
    self, BisectSessionState, BisectVerdict, DisableCulpritsResult, StartBisectRequest,
};
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::AppState;
use tauri::State;

async fn run<T: Send + 'static>(
    state: State<'_, AppState>,
    task: impl FnOnce(&Database, &CasStorage) -> AppResult<T> + Send + 'static,
) -> AppResult<T> {
    let db = state.db.clone();
    let storage = state.storage.clone();
    tauri::async_runtime::spawn_blocking(move || task(&db, &storage))
        .await
        .map_err(|e| AppError::Other(format!("模组二分排查任务异常：{e}")))?
}

#[tauri::command]
pub async fn start_mod_bisect(
    state: State<'_, AppState>,
    request: StartBisectRequest,
) -> AppResult<BisectSessionState> {
    run(state, move |db, storage| {
        mod_bisect::start_mod_bisect(db, storage, request)
    })
    .await
}

#[tauri::command]
pub async fn get_mod_bisect_session(
    state: State<'_, AppState>,
    preset_id: Option<String>,
) -> AppResult<Option<BisectSessionState>> {
    run(state, move |db, storage| {
        mod_bisect::get_mod_bisect_session(db, storage, preset_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn record_mod_bisect_verdict(
    state: State<'_, AppState>,
    session_id: String,
    verdict: BisectVerdict,
) -> AppResult<BisectSessionState> {
    run(state, move |db, storage| {
        mod_bisect::record_mod_bisect_verdict(db, storage, &session_id, verdict)
    })
    .await
}

#[tauri::command]
pub async fn undo_mod_bisect_step(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<BisectSessionState> {
    run(state, move |db, storage| {
        mod_bisect::undo_mod_bisect_step(db, storage, &session_id)
    })
    .await
}

#[tauri::command]
pub async fn finish_mod_bisect_session(
    state: State<'_, AppState>,
    session_id: String,
) -> AppResult<()> {
    run(state, move |db, storage| {
        mod_bisect::finish_mod_bisect_session(db, storage, &session_id)
    })
    .await
}

#[tauri::command]
pub async fn disable_bisect_culprits(
    state: State<'_, AppState>,
    session_id: String,
    mod_hashes: Vec<String>,
) -> AppResult<DisableCulpritsResult> {
    let running = state.running_games.clone();
    run(state, move |db, storage| {
        mod_bisect::disable_bisect_culprits(db, storage, &running, &session_id, &mod_hashes)
    })
    .await
}
