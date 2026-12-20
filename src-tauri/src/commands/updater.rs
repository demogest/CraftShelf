use crate::core::app_updater;
use crate::core::updater_config::{
    normalize_and_validate_custom_mirror, parse_semver_version, validate_mirror_mode,
    validate_update_channel, MIRROR_MODE_CUSTOM, SETTING_UPDATE_AUTO_CHECK,
    SETTING_UPDATE_CHANNEL, SETTING_UPDATE_CUSTOM_FALLBACK, SETTING_UPDATE_CUSTOM_MIRROR_URL,
    SETTING_UPDATE_IGNORED_VERSION, SETTING_UPDATE_MIRROR_MODE,
};
use crate::error::{AppError, AppResult};
use crate::models::{
    AppConfig, AppUpdateInfo, ApplyAppUpdateResult, MirrorTestResult, UpdateSettingsInput,
};
use crate::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};

struct AppUpdateSlotGuard {
    slot: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl Drop for AppUpdateSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.lock() {
            *guard = None;
        }
    }
}

fn acquire_app_update_slot(
    slot: &Arc<Mutex<Option<Arc<AtomicBool>>>>,
) -> AppResult<(Arc<AtomicBool>, AppUpdateSlotGuard)> {
    let mut guard = slot
        .lock()
        .map_err(|_| AppError::Other("应用更新状态锁异常".into()))?;
    if guard.is_some() {
        return Err(AppError::InvalidInput(
            "当前已有应用更新任务正在进行，请等待完成或先取消".into(),
        ));
    }
    let flag = Arc::new(AtomicBool::new(false));
    *guard = Some(flag.clone());
    Ok((flag, AppUpdateSlotGuard { slot: slot.clone() }))
}

fn cancel_app_update_slot(slot: &Arc<Mutex<Option<Arc<AtomicBool>>>>) -> AppResult<bool> {
    let guard = slot
        .lock()
        .map_err(|_| AppError::Other("应用更新状态锁异常".into()))?;
    if let Some(flag) = guard.as_ref() {
        flag.store(true, Ordering::Relaxed);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub async fn check_app_update(state: State<'_, AppState>) -> AppResult<AppUpdateInfo> {
    app_updater::check_for_updates(&state.db).await
}

#[tauri::command]
pub async fn download_and_apply_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<ApplyAppUpdateResult> {
    let (cancel_flag, _slot_guard) = acquire_app_update_slot(&state.app_update_cancel)?;
    app_updater::download_and_apply_update(&app, &state.db, cancel_flag).await
}

#[tauri::command]
pub fn cancel_app_update(state: State<'_, AppState>) -> AppResult<bool> {
    cancel_app_update_slot(&state.app_update_cancel)
}

#[tauri::command]
pub fn save_update_settings(
    state: State<'_, AppState>,
    input: UpdateSettingsInput,
) -> AppResult<AppConfig> {
    let mode = validate_mirror_mode(&input.mirror_mode)?;

    let cleaned_custom = input
        .custom_mirror_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let normalized_custom = match (mode, cleaned_custom) {
        (MIRROR_MODE_CUSTOM, None) => {
            return Err(AppError::InvalidInput(
                "选择自定义镜像模式时必须填写有效的加速镜像站地址".into(),
            ));
        }
        (_, Some(raw)) => Some(normalize_and_validate_custom_mirror(raw)?),
        (_, None) => None,
    };

    let auto_check_val = if input.auto_check { "1" } else { "0" };
    let fallback_val = if input.custom_fallback { "1" } else { "0" };
    let validated_channel = match input.channel.as_deref() {
        Some(ch) if !ch.trim().is_empty() => Some(validate_update_channel(ch)?),
        _ => None,
    };

    let mut pairs: Vec<(&str, Option<&str>)> = vec![
        (SETTING_UPDATE_AUTO_CHECK, Some(auto_check_val)),
        (SETTING_UPDATE_MIRROR_MODE, Some(mode)),
        (SETTING_UPDATE_CUSTOM_MIRROR_URL, normalized_custom.as_deref()),
        (SETTING_UPDATE_CUSTOM_FALLBACK, Some(fallback_val)),
    ];
    if let Some(ch) = validated_channel {
        pairs.push((SETTING_UPDATE_CHANNEL, Some(ch)));
    }
    state.db.set_settings_atomic(&pairs)?;

    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub fn set_ignored_update_version(
    state: State<'_, AppState>,
    version: Option<String>,
) -> AppResult<AppConfig> {
    let cleaned = version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match cleaned {
        Some(ver_str) => {
            let parsed = parse_semver_version(ver_str)?;
            let normalized = parsed.to_string();
            state
                .db
                .set_setting(SETTING_UPDATE_IGNORED_VERSION, Some(&normalized))?;
        }
        None => {
            state.db.set_setting(SETTING_UPDATE_IGNORED_VERSION, None)?;
        }
    }

    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub async fn test_update_mirror(
    mode: String,
    custom_url: Option<String>,
    channel: Option<String>,
) -> AppResult<MirrorTestResult> {
    app_updater::test_mirror_connection(&mode, custom_url.as_deref(), channel.as_deref()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_update_slot_prevents_concurrency_and_supports_cancel() {
        let slot: Arc<Mutex<Option<Arc<AtomicBool>>>> = Arc::new(Mutex::new(None));
        assert!(!cancel_app_update_slot(&slot).unwrap());

        let (flag, guard) = acquire_app_update_slot(&slot).unwrap();
        assert!(!flag.load(Ordering::Relaxed));
        assert!(acquire_app_update_slot(&slot).is_err());

        assert!(cancel_app_update_slot(&slot).unwrap());
        assert!(flag.load(Ordering::Relaxed));

        drop(guard);
        assert!(!cancel_app_update_slot(&slot).unwrap());
        assert!(acquire_app_update_slot(&slot).is_ok());
    }
}
