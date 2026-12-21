use super::assets::run_locked;
use crate::core::asset_updates::{
    self, ApplyAssetUpdatesRequest, ApplyAssetUpdatesResult, AssetUpdateCheckReport,
    CheckAssetUpdatesRequest,
};
use crate::{error::AppResult, AppState};
use tauri::State;

#[tauri::command]
pub async fn check_instance_asset_updates(
    state: State<'_, AppState>,
    request: CheckAssetUpdatesRequest,
) -> AppResult<AssetUpdateCheckReport> {
    // Release the shared asset lock before querying platform APIs.
    let scan = run_locked(state.clone(), move |db, _| {
        asset_updates::AssetScan::read(db, request)
    })
    .await?;
    scan.check(&state.db, &state.download_scheduler).await
}

#[tauri::command]
pub async fn apply_instance_asset_updates(
    state: State<'_, AppState>,
    request: ApplyAssetUpdatesRequest,
) -> AppResult<ApplyAssetUpdatesResult> {
    let scheduler = state.download_scheduler.clone();
    let running = state.running_games.clone();
    run_locked(state, move |db, _| {
        tauri::async_runtime::block_on(asset_updates::apply_instance_asset_updates(
            db, &scheduler, &running, request,
        ))
    })
    .await
}
