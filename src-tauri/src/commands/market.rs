use crate::core::mod_updates;
use crate::core::modpack::remote::DownloadJob;
use crate::core::{app_config, dep_resolver, marketplace};
use crate::error::AppResult;
use crate::models::{
    AppConfig, ApplyUpdateItem, ApplyUpdatesResult, DependencyPlan, DownloadMarketModpackRequest,
    InstallMarketItemRequest, InstallMarketItemResult, MarketSearchRequest, MarketSearchResult,
    MarketVersionFile, ModUpdateItem, ModpackPreview, ResolveDependenciesRequest,
    ResolvedDependencyItem, WorldSaveInfo,
};
use crate::AppState;
use tauri::{AppHandle, State};
const MARKET_PACK: &str = "market-modpack-download";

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
    marketplace::search_market(&state.download_scheduler, &req, cf_key.as_deref()).await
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
        &state.download_scheduler,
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
    let job = DownloadJob::start(&state, app, "market-download", "安装市场资源", None)?;
    let result =
        marketplace::install_market_item(&job, &state.db, &state.storage, &req, cf_key.as_deref())
            .await;
    job.finish(result)
}

#[tauri::command]
pub async fn check_preset_updates_v2(
    app: AppHandle,
    state: State<'_, AppState>,
    preset_id: String,
    release_channel: mod_updates::Channel,
) -> AppResult<mod_updates::PresetUpdateCheckResult> {
    let job = DownloadJob::start(&state, app, "check-mod-updates", "检查模组更新", None)?;
    let result = mod_updates::check_preset_updates_v2(
        &job,
        &state.db,
        &state.storage,
        &preset_id,
        release_channel,
    )
    .await;
    job.finish(result)
}

#[tauri::command]
pub async fn apply_preset_updates_v2(
    app: AppHandle,
    state: State<'_, AppState>,
    preset_id: String,
    items: Vec<mod_updates::Selection>,
    create_snapshot_first: bool,
) -> AppResult<mod_updates::ApplyUpdatesResult> {
    let cfg = state
        .db
        .get_config(&state.storage.data_dir().to_string_lossy())?;
    let job = DownloadJob::start(
        &state,
        app,
        "mod-updates",
        "应用模组更新",
        Some(&format!("mod-updates:{preset_id}")),
    )?;
    let result = mod_updates::apply_preset_updates_v2(
        &job,
        &state.db,
        &state.storage,
        &preset_id,
        &items,
        create_snapshot_first,
        cfg.game_mods_dir.as_deref().map(std::path::Path::new),
        &cfg.disabled_mode,
    )
    .await;
    job.finish(result)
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
    let job = DownloadJob::start(
        &state,
        app,
        "mod-updates",
        "应用模组更新",
        Some(&format!("mod-updates:{preset_id}")),
    )?;
    let result =
        marketplace::apply_preset_updates(&job, &state.db, &state.storage, &preset_id, &items)
            .await;
    job.finish(result)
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
    dep_resolver::resolve_market_dependencies(
        &state.download_scheduler,
        None,
        &state.db,
        &req,
        cf_key.as_deref(),
    )
    .await
}

#[tauri::command]
pub async fn resolve_missing_preset_dependencies(
    state: State<'_, AppState>,
    preset_id: String,
) -> AppResult<DependencyPlan> {
    let cf_key = app_config::get_curseforge_api_key(&state.db)?;
    dep_resolver::resolve_missing_with_scheduler(
        &state.download_scheduler,
        &state.db,
        &preset_id,
        cf_key.as_deref(),
    )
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
    let job = DownloadJob::start(&state, app, "install-dependencies", "批量安装依赖", None)?;
    let result = async {
        let summary = state.db.get_preset_summary(&preset_id)?;
        let mut staged = Vec::new();
        let mut local = Vec::new();
        let mut installed_files = Vec::new();
        let mut deps_installed = 0usize;
        let mut skipped_existing = 0;
        let mut reused = 0usize;
        let mut unresolved = Vec::new();
        let start = std::time::Instant::now();

        let total = items.len();
        for (idx, dep) in items.into_iter().enumerate() {
            job.task.wait_if_paused().await?;
            job.task.set_progress(
                idx,
                total,
                format!("正在准备 {}", dep.name),
                Some("prepare".into()),
                None,
                None,
            );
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
                dep_resolver::check_reuse(
                    &state.db,
                    &state.storage,
                    hash,
                    Some(requested),
                    Some(&summary.loader),
                )?;
                local.push((hash.to_owned(), requested.to_owned()));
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
                match marketplace::stage_single(
                    &job,
                    &sub_req,
                    cf_key.as_deref(),
                    Some(requested),
                    (idx + 1, total),
                )
                .await
                {
                    Ok(item) => staged.push((item, sub_req)),
                    Err(crate::error::AppError::InvalidInput(msg)) => {
                        unresolved.push(format!("{requested} ({msg})"))
                    }
                    Err(err) => return Err(err),
                }
            } else {
                unresolved.push(requested.to_owned());
            }
        }

        for item in &unresolved {
            job.failure(item);
        }
        job.commit().await?;
        for (hash, requested) in local {
            let _guard = state.storage.begin_write()?;
            let info = dep_resolver::reuse_checked(
                &state.db,
                &state.storage,
                &hash,
                "preset",
                Some(&preset_id),
                None,
                Some(&requested),
                Some(&summary.loader),
            )?;
            reused += 1;
            deps_installed += 1;
            installed_files.push(info.default_file_name);
        }
        for (item, req) in staged {
            if let Some(info) = item.commit(&state.db, &state.storage, &req)? {
                deps_installed += 1;
                installed_files.push(info.default_file_name);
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
    .await;
    job.finish(result)
}

#[tauri::command]
pub fn list_version_saves(version_dir: String) -> AppResult<Vec<WorldSaveInfo>> {
    marketplace::list_version_saves(std::path::Path::new(&version_dir))
}

#[tauri::command]
pub async fn download_market_modpack(
    app: AppHandle,
    state: State<'_, AppState>,
    req: DownloadMarketModpackRequest,
) -> AppResult<ModpackPreview> {
    let key = app_config::get_curseforge_api_key(&state.db)?;
    let job = DownloadJob::start(
        &state,
        app,
        MARKET_PACK,
        "下载市场整合包",
        Some(MARKET_PACK),
    )?;
    let result = marketplace::download_market_modpack(
        &job,
        state.db.clone(),
        state.storage.clone(),
        req,
        key.as_deref(),
    )
    .await;
    job.finish(result)
}

#[tauri::command]
pub fn cancel_market_modpack_download(state: State<'_, AppState>) -> AppResult<bool> {
    state.task_manager.cancel_by_exclusive_key(MARKET_PACK)
}
