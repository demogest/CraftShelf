use crate::core::mod_updates;
use crate::core::{app_config, dep_resolver, marketplace};
use crate::error::{AppError, AppResult};
use crate::models::{
    AppConfig, ApplyUpdateItem, ApplyUpdatesResult, DependencyPlan, DownloadMarketModpackRequest,
    InstallMarketItemRequest, InstallMarketItemResult, MarketSearchRequest, MarketSearchResult,
    MarketVersionFile, ModUpdateItem, ModpackPreview, ResolveDependenciesRequest,
    ResolvedDependencyItem, WorldSaveInfo,
};
use crate::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

#[tauri::command]
pub async fn set_curseforge_api_key(
    state: State<'_, AppState>,
    api_key: Option<String>,
) -> AppResult<AppConfig> {
    let cleaned = api_key.map(|s| marketplace::sanitize_curseforge_key(&s));

    if let Some(ref key) = cleaned {
        // Real-time validate format & live CurseForge API before saving!
        marketplace::verify_curseforge_api_key(key).await?;
    }

    let _guard = state.storage.begin_write()?;
    app_config::set_curseforge_api_key(&state.db, cleaned.as_deref())?;
    let dir = state.storage.data_dir().to_string_lossy().to_string();
    state.db.get_config(&dir)
}

#[tauri::command]
pub async fn search_market(
    state: State<'_, AppState>,
    req: MarketSearchRequest,
) -> AppResult<MarketSearchResult> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    marketplace::search_market(&req, cf_key.as_deref()).await
}

#[tauri::command]
pub async fn get_market_project_versions(
    state: State<'_, AppState>,
    source: String,
    project_id: String,
    mc_version: Option<String>,
    loader: Option<String>,
    target_preset_id: Option<String>,
) -> AppResult<Vec<MarketVersionFile>> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    marketplace::get_project_versions(
        &state.db,
        &source,
        &project_id,
        mc_version.as_deref(),
        loader.as_deref(),
        target_preset_id.as_deref(),
        cf_key.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn install_market_item(
    app: AppHandle,
    state: State<'_, AppState>,
    req: InstallMarketItemRequest,
) -> AppResult<InstallMarketItemResult> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    marketplace::install_market_item(&state.db, &state.storage, &req, cf_key.as_deref(), |evt| {
        let _ = app.emit("task-progress", evt);
    })
    .await
}

#[tauri::command]
pub async fn check_preset_updates_v2(
    state: State<'_, AppState>,
    preset_id: String,
    release_channel: mod_updates::Channel,
) -> AppResult<mod_updates::PresetUpdateCheckResult> {
    mod_updates::check_preset_updates_v2(&state.db, &state.storage, &preset_id, release_channel)
        .await
}

#[tauri::command]
pub async fn apply_preset_updates_v2(
    state: State<'_, AppState>,
    preset_id: String,
    items: Vec<mod_updates::Selection>,
    create_snapshot_first: bool,
) -> AppResult<mod_updates::ApplyUpdatesResult> {
    let cfg = state
        .db
        .get_config(&state.storage.data_dir().to_string_lossy())?;
    mod_updates::apply_preset_updates_v2(
        &state.db,
        &state.storage,
        &preset_id,
        &items,
        create_snapshot_first,
        cfg.game_mods_dir.as_deref().map(std::path::Path::new),
        &cfg.disabled_mode,
    )
    .await
}

#[tauri::command]
pub async fn check_preset_updates(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<Vec<ModUpdateItem>> {
    marketplace::check_preset_updates(&state.db, &state.storage, &preset_id).await
}

#[tauri::command]
pub async fn apply_preset_updates(
    app: AppHandle,
    state: State<'_, AppState>,
    preset_id: String,
    items: Vec<ApplyUpdateItem>,
) -> AppResult<ApplyUpdatesResult> {
    marketplace::apply_preset_updates(&state.db, &state.storage, &preset_id, &items, |evt| {
        let _ = app.emit("task-progress", evt);
    })
    .await
}

#[tauri::command]
pub async fn resolve_market_dependencies(
    state: State<'_, AppState>,
    req: ResolveDependenciesRequest,
) -> AppResult<DependencyPlan> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    marketplace::validate_target(
        &req.target_kind,
        req.target_preset_id.as_deref(),
        req.target_mods_dir.as_deref(),
    )?;
    dep_resolver::resolve_market_dependencies(&state.db, &req, cf_key.as_deref()).await
}

#[tauri::command]
pub async fn resolve_missing_preset_dependencies(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<DependencyPlan> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    dep_resolver::resolve_missing_preset_dependencies(&state.db, &preset_id, cf_key.as_deref())
        .await
}

#[tauri::command]
pub async fn install_resolved_dependencies(
    app: AppHandle,
    state: State<'_, AppState>,
    preset_id: String,
    items: Vec<ResolvedDependencyItem>,
) -> AppResult<InstallMarketItemResult> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    let summary = state.db.get_preset_summary(&preset_id)?;
    let mut installed_files = Vec::new();
    let mut deps_installed = 0usize;
    let mut skipped_existing = 0;
    let mut reused = 0usize;
    let mut unresolved = Vec::new();
    let start = std::time::Instant::now();

    for dep in items {
        if dep.status == "installed" {
            skipped_existing += 1;
            continue;
        }
        // Missing-preset plans retain the requested manifest ID in slug, even
        // when the search result has a different marketplace slug.
        let requested = dep.slug.as_str();
        if dep.status == "in_library" {
            let hash = dep
                .local_mod_hash
                .as_deref()
                .ok_or_else(|| crate::error::AppError::InvalidInput("缺少仓库哈希".into()))?;
            let _guard = state.storage.begin_write()?;
            let info = dep_resolver::reuse_checked(
                &state.db,
                &state.storage,
                hash,
                "preset",
                Some(&preset_id),
                None,
                Some(requested),
                Some(&summary.loader),
            )?;
            reused += 1;
            deps_installed += 1;
            installed_files.push(info.default_file_name);
            continue;
        }
        if let (Some(fname), Some(url), Some(vid)) = (
            dep.matched_file_name.clone(),
            dep.matched_download_url.clone(),
            dep.matched_version_id.clone(),
        ) {
            let sub_req = InstallMarketItemRequest {
                source: dep.source.clone(),
                project_id: dep.project_id.clone(),
                project_type: "mod".to_string(),
                version_id: vid,
                file_name: fname,
                download_url: url,
                icon_url: dep.icon_url.clone(),
                target_kind: "preset".to_string(),
                target_preset_id: Some(preset_id.clone()),
                target_save_name: None,
                target_version_dir: None,
                target_mods_dir: None,
                auto_sync_preset: false,
                install_dependencies: false,
                selected_dependencies: None,
                mc_version: if summary.mc_version.is_empty() {
                    None
                } else {
                    Some(summary.mc_version.clone())
                },
                loader: Some(summary.loader.clone()),
            };
            marketplace::validate_install(&sub_req)?;
            match marketplace::install_single(
                &state.db,
                &state.storage,
                &sub_req,
                cf_key.as_deref(),
                Some(requested),
                (1, 1, &|evt| {
                    let _ = app.emit("task-progress", evt);
                }),
            )
            .await
            {
                Ok(Some(info)) => {
                    deps_installed += 1;
                    installed_files.push(info.default_file_name);
                }
                Ok(None) => unresolved.push(requested.to_owned()),
                Err(crate::error::AppError::InvalidInput(msg)) => {
                    unresolved.push(format!("{requested} ({msg})"))
                }
                Err(err) => return Err(err),
            }
        } else {
            unresolved.push(requested.to_owned());
        }
    }

    let synced_to_game =
        deps_installed > 0 && marketplace::sync_active(&state.db, &state.storage, &preset_id)?;

    Ok(InstallMarketItemResult {
        installed_files,
        dependencies_installed: deps_installed,
        reused_from_library: reused,
        skipped_existing,
        auto_discovered_from_jar: Vec::new(),
        unresolved_dependencies: unresolved,
        synced_to_game,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

#[tauri::command]
pub fn list_version_saves(version_dir: String) -> AppResult<Vec<WorldSaveInfo>> {
    marketplace::list_version_saves(std::path::Path::new(&version_dir))
}

// Release the slot even when the command future is dropped during download.
struct DownloadGuard<'a>(&'a Mutex<Option<Arc<AtomicBool>>>);

impl Drop for DownloadGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = None;
        }
    }
}

#[tauri::command]
pub async fn download_market_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    req: DownloadMarketModpackRequest,
) -> AppResult<ModpackPreview> {
    let key = app_config::get_curseforge_api_key(&state.db)?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = state
            .market_modpack_download_cancel
            .lock()
            .map_err(|_| AppError::Other("下载状态锁异常".into()))?;
        if slot.is_some() {
            return Err(AppError::InvalidInput(
                "当前已有整合包正在下载，请等待完成或先取消。".into(),
            ));
        }
        *slot = Some(cancel.clone());
    }
    let _guard = DownloadGuard(&state.market_modpack_download_cancel);
    marketplace::download_market_modpack(
        state.db.clone(),
        state.storage.clone(),
        cancel,
        req,
        key.as_deref(),
        |event| {
            let _ = app.emit("task-progress", event);
        },
    )
    .await
}

#[tauri::command]
pub fn cancel_market_modpack_download(state: State<'_, AppState>) -> AppResult<bool> {
    let slot = state
        .market_modpack_download_cancel
        .lock()
        .map_err(|_| AppError::Other("下载状态锁异常".into()))?;
    if let Some(flag) = slot.as_ref() {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(slot.is_some())
}
