use crate::core::ms_auth;
use crate::error::{AppError, AppResult};
use crate::models::{AccountSummary, DeviceCodeStartInfo, MsAuthConfigStatus};
use crate::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};

struct CancelSlotGuard {
    slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    flag: Arc<AtomicBool>,
}

impl Drop for CancelSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock() {
            if guard.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, &self.flag)) {
                *guard = None;
            }
        }
    }
}

fn build_summaries(state: &AppState) -> AppResult<Vec<AccountSummary>> {
    state.db.ensure_default_offline_account()?;
    let active_id = state.db.get_active_account_id()?;
    let records = state.db.list_account_records()?;
    Ok(records
        .iter()
        .map(|rec| ms_auth::account_to_summary(rec, active_id.as_deref()))
        .collect())
}

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> AppResult<Vec<AccountSummary>> {
    build_summaries(&state)
}

#[tauri::command]
pub fn set_active_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<Vec<AccountSummary>> {
    let id = account_id.trim();
    if let Some(rec) = state.db.get_account_record(id)? {
        if rec.account_type == "microsoft" {
            ms_auth::ensure_ms_auth_enabled()?;
        }
    }
    state.db.set_active_account(id)?;
    build_summaries(&state)
}

#[tauri::command]
pub fn create_offline_account(
    state: State<'_, AppState>,
    username: String,
) -> AppResult<AccountSummary> {
    let created = state.db.create_offline_account(&username)?;
    state.db.set_active_account(&created.id)?;
    let active_id = state.db.get_active_account_id()?;
    Ok(ms_auth::account_to_summary(&created, active_id.as_deref()))
}

#[tauri::command]
pub fn update_offline_account(
    state: State<'_, AppState>,
    account_id: String,
    username: String,
) -> AppResult<AccountSummary> {
    let updated = state
        .db
        .update_offline_account(account_id.trim(), &username)?;
    let active_id = state.db.get_active_account_id()?;
    Ok(ms_auth::account_to_summary(&updated, active_id.as_deref()))
}

#[tauri::command]
pub fn delete_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<Vec<AccountSummary>> {
    if let Some(removed) = state.db.delete_account(account_id.trim())? {
        if removed.account_type == "microsoft" {
            state.storage.remove_avatar(&removed.uuid);
            if let Some(enc) = removed.ms_refresh_token_enc.as_deref() {
                let _ = crate::core::auth_crypto::delete_secret(enc);
            }
            if let Some(enc) = removed.mc_access_token_enc.as_deref() {
                let _ = crate::core::auth_crypto::delete_secret(enc);
            }
        }
    }
    build_summaries(&state)
}

#[tauri::command]
pub fn get_ms_auth_config(state: State<'_, AppState>) -> AppResult<MsAuthConfigStatus> {
    ms_auth::get_config_status(&state.db)
}

#[tauri::command]
pub fn set_ms_auth_client_id(
    state: State<'_, AppState>,
    client_id: Option<String>,
) -> AppResult<MsAuthConfigStatus> {
    match client_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let normalized = ms_auth::validate_client_id_format(raw)?;
            state.db.set_ms_auth_client_id(Some(&normalized))?;
        }
        None => {
            state.db.set_ms_auth_client_id(None)?;
        }
    }
    ms_auth::get_config_status(&state.db)
}

#[tauri::command]
pub async fn start_microsoft_login(state: State<'_, AppState>) -> AppResult<DeviceCodeStartInfo> {
    ms_auth::start_device_code_login(&state.db).await
}

#[tauri::command]
pub async fn poll_microsoft_login(
    app: AppHandle,
    state: State<'_, AppState>,
    device_code: String,
    interval: u64,
    expires_in: u64,
) -> AppResult<AccountSummary> {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .ms_login_cancel
            .lock()
            .map_err(|_| AppError::Other("微软登录状态锁异常".into()))?;
        if let Some(prev) = slot.replace(cancel_flag.clone()) {
            prev.store(true, Ordering::Relaxed);
        }
    }
    let _guard = CancelSlotGuard {
        slot: state.ms_login_cancel.clone(),
        flag: cancel_flag.clone(),
    };

    ms_auth::poll_and_complete_login(
        &app,
        &state.db,
        &state.storage,
        cancel_flag,
        device_code.trim(),
        interval,
        expires_in,
    )
    .await
}

#[tauri::command]
pub fn cancel_microsoft_login(state: State<'_, AppState>) -> AppResult<bool> {
    let slot = state
        .ms_login_cancel
        .lock()
        .map_err(|_| AppError::Other("微软登录状态锁异常".into()))?;
    if let Some(flag) = slot.as_ref() {
        flag.store(true, Ordering::Relaxed);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
pub async fn refresh_microsoft_account(
    state: State<'_, AppState>,
    account_id: String,
) -> AppResult<AccountSummary> {
    ms_auth::refresh_microsoft_account(&state.db, &state.storage, account_id.trim()).await
}
