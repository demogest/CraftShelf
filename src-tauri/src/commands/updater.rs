use crate::core::app_updater;
use crate::core::platform_capabilities;
use crate::core::task_manager::{TaskSpec, TaskStatus};
use crate::core::updater_config::{
    normalize_and_validate_custom_mirror, parse_semver_version, validate_mirror_mode,
    validate_update_channel, MIRROR_MODE_CUSTOM, SETTING_UPDATE_AUTO_CHECK, SETTING_UPDATE_CHANNEL,
    SETTING_UPDATE_CUSTOM_FALLBACK, SETTING_UPDATE_CUSTOM_MIRROR_URL,
    SETTING_UPDATE_IGNORED_VERSION, SETTING_UPDATE_MIRROR_MODE,
};
use crate::error::{AppError, AppResult};
use crate::models::{
    AppConfig, AppUpdateInfo, ApplyAppUpdateResult, MirrorTestResult, UpdateSettingsInput,
};
use crate::AppState;
use tauri::{AppHandle, State};

const UPDATE_KEY: &str = "app-update";

fn update_spec() -> TaskSpec {
    TaskSpec {
        kind: UPDATE_KEY.into(),
        title: "应用更新".into(),
        label: "正在获取签名清单".into(),
        total: 0,
        exclusive_key: Some(UPDATE_KEY.into()),
        cancellable: true,
        pausable: false,
        initial_status: TaskStatus::Running,
    }
}

#[tauri::command]
pub async fn check_app_update(state: State<'_, AppState>) -> AppResult<AppUpdateInfo> {
    platform_capabilities::ensure_app_updater_supported()?;
    app_updater::check_for_updates(&state.db, &state.download_scheduler).await
}

#[tauri::command]
pub async fn download_and_apply_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<ApplyAppUpdateResult> {
    platform_capabilities::ensure_app_updater_supported()?;
    let task = state
        .task_manager
        .start_task(Some(app.clone()), update_spec())?;
    let result =
        app_updater::download_and_apply_update(&app, &state.db, &state.download_scheduler, &task)
            .await;
    let result = if task.is_cancelled() {
        Err(AppError::Cancelled("已取消应用更新".into()))
    } else {
        result
    };
    task.finish_result(&result, "更新包已验证");
    result
}

#[tauri::command]
pub fn cancel_app_update(state: State<'_, AppState>) -> AppResult<bool> {
    state.task_manager.cancel_by_exclusive_key(UPDATE_KEY)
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
        (
            SETTING_UPDATE_CUSTOM_MIRROR_URL,
            normalized_custom.as_deref(),
        ),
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
    let cleaned = version.as_deref().map(str::trim).filter(|s| !s.is_empty());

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
    state: State<'_, AppState>,
    mode: String,
    custom_url: Option<String>,
    channel: Option<String>,
) -> AppResult<MirrorTestResult> {
    app_updater::test_mirror_connection(
        &state.download_scheduler,
        &mode,
        custom_url.as_deref(),
        channel.as_deref(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_update_slot_prevents_concurrency_and_supports_cancel() {
        let manager = crate::core::task_manager::TaskManager::new();
        assert!(!manager.cancel_by_exclusive_key(UPDATE_KEY).unwrap());
        let task = manager.start_task(None, update_spec()).unwrap();
        assert!(manager.start_task(None, update_spec()).is_err());
        assert!(manager.cancel_by_exclusive_key(UPDATE_KEY).unwrap());
        assert!(task.is_cancelled());
        assert!(task.try_set_status(TaskStatus::Committing, None).is_err());
        task.finish_cancelled("已取消");
        let next = manager.start_task(None, update_spec()).unwrap();
        next.try_set_status(TaskStatus::Committing, None).unwrap();
        assert!(manager.cancel_by_exclusive_key(UPDATE_KEY).is_err());
        next.finish_ok("完成");
        assert!(!manager.cancel_by_exclusive_key(UPDATE_KEY).unwrap());
    }
}
