use crate::core::{link_resolver, protocol_handler};
use crate::error::{AppError, AppResult};
use crate::models::{AppConfig, ProtocolHandlerStatus, ResolvedExternalLink};
use crate::AppState;
use std::sync::atomic::Ordering;
use tauri::State;

#[tauri::command]
pub fn get_protocol_handler_statuses(
    state: State<'_, AppState>,
) -> AppResult<Vec<ProtocolHandlerStatus>> {
    protocol_handler::get_protocol_handler_statuses(&state.db)
}

#[tauri::command]
pub fn register_protocol_handler(
    state: State<'_, AppState>,
    scheme: String,
) -> AppResult<ProtocolHandlerStatus> {
    protocol_handler::register_protocol_handler(&state.db, &scheme)
}

#[tauri::command]
pub fn unregister_protocol_handler(
    state: State<'_, AppState>,
    scheme: String,
) -> AppResult<ProtocolHandlerStatus> {
    protocol_handler::unregister_protocol_handler(&state.db, &scheme)
}

#[tauri::command]
pub fn get_mrpack_association_status(
    state: State<'_, AppState>,
) -> AppResult<ProtocolHandlerStatus> {
    protocol_handler::get_mrpack_association_status(&state.db)
}

#[tauri::command]
pub fn register_mrpack_association(
    state: State<'_, AppState>,
) -> AppResult<ProtocolHandlerStatus> {
    protocol_handler::register_mrpack_association(&state.db)
}

#[tauri::command]
pub fn unregister_mrpack_association(
    state: State<'_, AppState>,
) -> AppResult<ProtocolHandlerStatus> {
    protocol_handler::unregister_mrpack_association(&state.db)
}

#[tauri::command]
pub fn set_protocol_prompt_dismissed(
    state: State<'_, AppState>,
    dismissed: bool,
) -> AppResult<AppConfig> {
    state.db.set_setting(
        "protocol_prompt_dismissed",
        Some(if dismissed { "true" } else { "false" }),
    )?;
    state
        .db
        .get_config(&state.storage.data_dir().to_string_lossy())
}

#[tauri::command]
pub fn take_pending_deep_links(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let mut links = state
        .pending_deep_links
        .lock()
        .map_err(|_| AppError::Other("深链队列锁异常".into()))?;
    state.frontend_ready.store(true, Ordering::Release);
    Ok(links.drain(..).collect())
}

#[tauri::command]
pub fn take_pending_modpack_files(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    let mut files = state
        .pending_modpack_files
        .lock()
        .map_err(|_| AppError::Other("整合包启动队列锁异常".into()))?;
    state.modpack_frontend_ready.store(true, Ordering::Release);
    Ok(files.drain(..).collect())
}

#[tauri::command]
pub async fn resolve_external_link(
    state: State<'_, AppState>,
    url: String,
) -> AppResult<ResolvedExternalLink> {
    link_resolver::resolve_external_link(&state.db, &url).await
}
