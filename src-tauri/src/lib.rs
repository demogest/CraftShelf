pub mod commands;
pub mod core;
pub mod db;
pub mod error;
pub mod models;

#[cfg(test)]
mod tests;

use crate::core::download_scheduler::{
    cleanup_expired_resume_artifacts, load_download_policy, DownloadScheduler, ResumeStore,
    DEFAULT_RESUME_TTL,
};
use crate::core::env_detector::display_path;
use crate::core::game_launcher::RunningGameRegistry;
use crate::core::protocol_handler::{
    extract_launch_payload_from_args, extract_launch_payload_from_args_with_cwd, LaunchPayload,
};
use crate::core::storage::{
    resolve_data_dir_detailed, validate_existing_or_creatable_custom_data_dir, CasStorage,
    DataDirRecoveryState, DataDirSource,
};
use crate::core::task_manager::TaskManager;
use crate::db::Database;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

pub struct AppState {
    pub db: Arc<Database>,
    pub storage: Arc<CasStorage>,
    pub running_games: Arc<RunningGameRegistry>,
    pub download_scheduler: Arc<DownloadScheduler>,
    pub task_manager: Arc<TaskManager>,
    pub data_dir_recovery: Arc<Mutex<Option<DataDirRecoveryState>>>,
    pub default_app_data_dir: std::path::PathBuf,
    pub pending_deep_links: Arc<Mutex<VecDeque<String>>>,
    pub pending_modpack_files: Arc<Mutex<VecDeque<String>>>,
    pub frontend_ready: Arc<AtomicBool>,
    pub modpack_frontend_ready: Arc<AtomicBool>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The single-instance callback may arrive before setup manages AppState.
    let pending_deep_links = Arc::new(Mutex::new(VecDeque::new()));
    let pending_modpack_files = Arc::new(Mutex::new(VecDeque::new()));
    let frontend_ready = Arc::new(AtomicBool::new(false));
    let modpack_frontend_ready = Arc::new(AtomicBool::new(false));
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = {
        let pending = pending_deep_links.clone();
        let pending_packs = pending_modpack_files.clone();
        let ready = frontend_ready.clone();
        let packs_ready = modpack_frontend_ready.clone();
        builder.plugin(tauri_plugin_single_instance::init(move |app, argv, cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
            let cwd_path = (!cwd.trim().is_empty()).then(|| Path::new(cwd.as_str()));
            match extract_launch_payload_from_args_with_cwd(argv.into_iter().skip(1), cwd_path) {
                Some(LaunchPayload::DeepLink(url)) => {
                    // Serialize the readiness check with the initial drain.
                    let mut queue = pending.lock().unwrap_or_else(|e| e.into_inner());
                    if ready.load(std::sync::atomic::Ordering::Acquire) {
                        drop(queue);
                        if let Err(err) = app.emit("deep-link-received", url) {
                            eprintln!("发送深链事件失败: {err}");
                        }
                    } else {
                        queue.push_back(url);
                    }
                }
                Some(LaunchPayload::ModpackFile(path)) => {
                    let file_path = display_path(&path);
                    let mut queue = pending_packs.lock().unwrap_or_else(|e| e.into_inner());
                    if packs_ready.load(std::sync::atomic::Ordering::Acquire) {
                        drop(queue);
                        if let Err(err) = app.emit("modpack-file-received", file_path) {
                            eprintln!("发送整合包文件事件失败: {err}");
                        }
                    } else {
                        queue.push_back(file_path);
                    }
                }
                None => {}
            }
        }))
    };
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            match extract_launch_payload_from_args(std::env::args().skip(1)) {
                Some(LaunchPayload::DeepLink(url)) => {
                    pending_deep_links
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push_front(url);
                }
                Some(LaunchPayload::ModpackFile(path)) => {
                    pending_modpack_files
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push_front(display_path(&path));
                }
                None => {}
            }
            let default_app_data = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
            let resolved_dir = resolve_data_dir_detailed(&default_app_data);
            let preferred_dir = resolved_dir.path.clone();

            let init_preferred = || -> crate::error::AppResult<(CasStorage, Database)> {
                if resolved_dir.source != DataDirSource::Default {
                    validate_existing_or_creatable_custom_data_dir(&preferred_dir)?;
                }
                let s = CasStorage::new(&preferred_dir)?;
                let d = Database::open(&s.db_path())?;
                Ok((s, d))
            };

            let mut recovery_state: Option<DataDirRecoveryState> = None;
            let (storage, db) = match init_preferred() {
                Ok(pair) => pair,
                Err(err) if resolved_dir.source != DataDirSource::Default => {
                    let source_label = match resolved_dir.source {
                        DataDirSource::ExePointer => "exe_pointer",
                        DataDirSource::AppDataPointer => "appdata_pointer",
                        DataDirSource::PortableAuto => "portable_auto",
                        DataDirSource::Default => "default",
                    };
                    eprintln!(
                        "[CraftShelf] 无法初始化自定义数据目录 ({}): {err}，已暂时回退至默认数据目录 ({})",
                        preferred_dir.display(),
                        default_app_data.display()
                    );
                    recovery_state = Some(DataDirRecoveryState {
                        needs_recovery: true,
                        configured_dir: display_path(&preferred_dir),
                        default_dir: display_path(&default_app_data),
                        active_dir: display_path(&default_app_data),
                        source: source_label.to_string(),
                        error_message: err.to_string(),
                        pointer_file: resolved_dir
                            .pointer_file
                            .as_ref()
                            .map(|p| display_path(p)),
                    });
                    let fallback_storage = CasStorage::new(&default_app_data)?;
                    let fallback_db = Database::open(&fallback_storage.db_path())?;
                    (fallback_storage, fallback_db)
                }
                Err(err) => return Err(Box::new(err)),
            };

            let db_arc = Arc::new(db);
            let storage_arc = Arc::new(storage);
            let downloads_resume_dir = storage_arc.data_dir().join("downloads");
            let _ = cleanup_expired_resume_artifacts(&downloads_resume_dir, DEFAULT_RESUME_TTL);
            let download_policy = load_download_policy(&db_arc);
            let download_scheduler = Arc::new(
                DownloadScheduler::new(download_policy)
                    .with_resume_store(ResumeStore::new(&downloads_resume_dir)),
            );
            let task_manager = Arc::new(TaskManager::new());
            let tasks_state_path = storage_arc.data_dir().join("tasks_state.json");
            let _ = task_manager.load_resumable_state(&tasks_state_path, 7 * 86_400);
            crate::core::marketplace::cleanup_stale_tmp_modpacks(&storage_arc);
            // Recover any modpack 3-way upgrade interrupted by power loss or process termination
            match crate::core::modpack::upgrade::recover_interrupted_modpack_upgrades(
                storage_arc.data_dir(),
            ) {
                Ok(recovered) if !recovered.is_empty() => {
                    eprintln!(
                        "[CraftShelf] 启动时已自动恢复 {} 个未完成的整合包升级事务",
                        recovered.len()
                    );
                }
                Err(err) => {
                    eprintln!("[CraftShelf] 恢复未完成的整合包升级日志失败: {err}");
                }
                _ => {}
            }
            // Clean up any leftover portable self-update temporary / backup binaries from a prior update
            crate::core::app_updater::cleanup_stale_update_artifacts();

            // Transparently encrypt any legacy plaintext CurseForge API key on startup
            if let Err(err) = crate::core::app_config::migrate_legacy_curseforge_key(&db_arc) {
                eprintln!("[CraftShelf] 迁移旧版 CurseForge API Key 至加密存储失败: {err}");
            }

            // Run metadata cache upgrade off the main UI startup thread
            {
                let db_bg = db_arc.clone();
                let storage_bg = storage_arc.clone();
                let app_bg = app.handle().clone();
                std::thread::spawn(move || {
                    if let Ok(_guard) = storage_bg.begin_write() {
                        if crate::core::mod_parser::upgrade_cached_mods_metadata(&db_bg, &storage_bg)
                        {
                            let _ = app_bg.emit("mods-metadata-upgraded", ());
                        }
                    }
                });
            }

            app.manage(AppState {
                db: db_arc,
                storage: storage_arc,
                running_games: Arc::new(RunningGameRegistry::default()),
                download_scheduler,
                task_manager,
                data_dir_recovery: Arc::new(Mutex::new(recovery_state)),
                default_app_data_dir: default_app_data,
                pending_deep_links,
                pending_modpack_files,
                frontend_ready,
                modpack_frontend_ready,
            });
            Ok(())
        })
        .register_uri_scheme_protocol("modicon", |ctx, req| {
            let state = ctx.app_handle().state::<AppState>();
            let raw = req.uri().path().trim_start_matches('/');
            let hash = raw.strip_suffix(".png").unwrap_or(raw);
            match state.storage.read_icon(hash) {
                Ok(Some(bytes)) => {
                    let content_type =
                        crate::core::mod_parser::detect_image_mime(&bytes).unwrap_or("image/png");
                    tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", content_type)
                        .header("X-Content-Type-Options", "nosniff")
                        .header("Cache-Control", "public, max-age=31536000, immutable")
                        .body(bytes)
                        .unwrap_or_default()
                }
                _ => tauri::http::Response::builder()
                    .status(404)
                    .header("X-Content-Type-Options", "nosniff")
                    .body(Vec::new())
                    .unwrap_or_default(),
            }
        })
        .register_uri_scheme_protocol("mcskin", |ctx, req| {
            let state = ctx.app_handle().state::<AppState>();
            let raw = req.uri().path().trim_start_matches('/');
            let uuid_hex = raw.strip_suffix(".png").unwrap_or(raw);
            match state.storage.read_avatar(uuid_hex) {
                Ok(Some(bytes)) => tauri::http::Response::builder()
                    .status(200)
                    .header("Content-Type", "image/png")
                    .header("Access-Control-Allow-Origin", "*")
                    .header("X-Content-Type-Options", "nosniff")
                    .header("Cache-Control", "no-cache")
                    .body(bytes)
                    .unwrap_or_default(),
                _ => tauri::http::Response::builder()
                    .status(404)
                    .header("X-Content-Type-Options", "nosniff")
                    .body(Vec::new())
                    .unwrap_or_default(),
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::assets::list_instance_assets,
            commands::assets::toggle_instance_asset,
            commands::assets::delete_instance_asset,
            commands::assets::import_instance_assets,
            commands::assets::list_world_saves_detailed,
            commands::assets::backup_world_save,
            commands::assets::get_world_backup_vault_config,
            commands::assets::set_world_backup_vault_dir,
            commands::assets::list_vault_world_backups,
            commands::assets::backup_world_to_vault,
            commands::assets::restore_vault_world_backup,
            commands::assets::delete_vault_world_backup,
            commands::assets::list_world_save_backups,
            commands::assets::restore_world_save_backup,
            commands::assets::delete_world_save,
            commands::assets::list_instance_screenshots,
            commands::assets::list_instance_configs,
            commands::assets::read_instance_config,
            commands::assets::save_instance_config,
            commands::auth::list_accounts,
            commands::auth::set_active_account,
            commands::auth::create_offline_account,
            commands::auth::update_offline_account,
            commands::auth::delete_account,
            commands::auth::get_ms_auth_config,
            commands::auth::set_ms_auth_client_id,
            commands::auth::start_microsoft_login,
            commands::auth::poll_microsoft_login,
            commands::auth::cancel_microsoft_login,
            commands::auth::refresh_microsoft_account,
            commands::auth::discover_yggdrasil_server,
            commands::auth::login_yggdrasil_account,
            commands::auth::refresh_yggdrasil_account,
            commands::auth::ensure_authlib_injector_ready,
            commands::config::get_config,
            commands::config::set_game_mods_dir,
            commands::config::set_disabled_mode,
            commands::config::set_theme,
            commands::config::set_onboarding_completed,
            commands::config::detect_minecraft_dirs,
            commands::config::open_local_path,
            commands::config::get_exe_dir,
            commands::config::migrate_data_dir,
            commands::config::restart_app,
            commands::config::get_platform_capabilities,
            commands::config::get_data_dir_recovery_state,
            commands::config::resolve_data_dir_recovery,
            commands::downloads::get_download_policy,
            commands::downloads::save_download_policy,
            commands::downloads::list_failed_downloads,
            commands::downloads::retry_failed_download,
            commands::downloads::clear_failed_downloads,
            commands::tasks::list_tasks,
            commands::tasks::cancel_task,
            commands::tasks::pause_task,
            commands::tasks::resume_task,
            commands::tasks::dismiss_task,
            commands::tasks::clear_completed_tasks,
            commands::tasks::retry_task_failed_item,
            commands::health::check_instance_health,
            commands::health::apply_health_fix_plan,
            commands::health::repair_version_assets,
            commands::bisect::start_mod_bisect,
            commands::bisect::get_mod_bisect_session,
            commands::bisect::record_mod_bisect_verdict,
            commands::bisect::undo_mod_bisect_step,
            commands::bisect::finish_mod_bisect_session,
            commands::bisect::disable_bisect_culprits,
            commands::asset_updates::check_instance_asset_updates,
            commands::asset_updates::apply_instance_asset_updates,
            commands::launch::get_launch_profile,
            commands::launch::save_launch_profile,
            commands::launch::launch_game,
            commands::launch::list_running_games,
            commands::launch::stop_running_game,
            commands::crash::analyze_game_crash,
            commands::crash::export_sanitized_crash_report,
            commands::mods::list_library_mods,
            commands::mods::import_jar_files,
            commands::mods::delete_library_mods,
            commands::mods::gc_orphan_mods,
            commands::cas::audit_cas_integrity,
            commands::cas::quarantine_corrupted_blobs,
            commands::cas::repair_corrupted_blobs,
            commands::cas::preview_cas_gc,
            commands::cas::execute_cas_gc,
            commands::cas::retry_failed_cas_deletions,
            commands::cas::get_preset_sync_mode,
            commands::cas::set_preset_sync_mode,
            commands::presets::list_presets,
            commands::presets::get_preset_detail,
            commands::presets::create_preset,
            commands::presets::update_preset,
            commands::presets::set_preset_target_mods_dir,
            commands::presets::delete_preset,
            commands::presets::clone_preset,
            commands::presets::add_library_mods_to_preset,
            commands::presets::set_preset_mods_enabled,
            commands::presets::remove_mods_from_preset,
            commands::presets::scan_game_dir,
            commands::presets::preview_switch_preset,
            commands::presets::apply_preset,
            commands::presets::create_preset_snapshot,
            commands::presets::list_preset_snapshots,
            commands::presets::diff_preset_snapshot,
            commands::presets::restore_preset_snapshot,
            commands::presets::delete_preset_snapshot,
            commands::presets::delete_expired_snapshots,
            commands::share::export_preset_zip,
            commands::share::preview_import_zip,
            commands::share::confirm_import_zip,
            commands::share::export_preset_text,
            commands::share::preview_modpack,
            commands::share::list_installed_modpacks,
            commands::share::check_modpack_upstream_update,
            commands::share::preview_modpack_upgrade,
            commands::share::apply_modpack_upgrade,
            commands::share::install_modpack,
            commands::share::cancel_modpack_install,
            commands::share::complete_manual_modpack_mods,
            commands::share::inspect_version_for_export,
            commands::share::export_modpack,
            commands::env::get_system_env,
            commands::env::scan_java_runtimes,
            commands::env::add_custom_java,
            commands::env::remove_custom_java,
            commands::env::set_default_java,
            commands::env::set_java_install_dir,
            commands::env::fetch_remote_java_releases,
            commands::env::install_java_runtime,
            commands::env::cancel_java_install,
            commands::env::uninstall_managed_java,
            commands::env::set_download_mirror,
            commands::env::scan_game_roots,
            commands::env::add_game_root,
            commands::env::remove_game_root,
            commands::env::set_active_game_root,
            commands::versions::list_installed_versions,
            commands::versions::rename_game_version,
            commands::versions::delete_game_version,
            commands::versions::delete_game_version_safe,
            commands::versions::fetch_remote_mc_versions,
            commands::versions::fetch_remote_addons,
            commands::versions::install_game_version,
            commands::versions::cancel_version_install,
            commands::versions::attach_version_addon,
            commands::versions::cancel_addon_attach,
            commands::versions::remove_version_addon,
            commands::protocol::get_protocol_handler_statuses,
            commands::protocol::register_protocol_handler,
            commands::protocol::unregister_protocol_handler,
            commands::protocol::get_mrpack_association_status,
            commands::protocol::register_mrpack_association,
            commands::protocol::unregister_mrpack_association,
            commands::protocol::set_protocol_prompt_dismissed,
            commands::protocol::take_pending_deep_links,
            commands::protocol::take_pending_modpack_files,
            commands::protocol::resolve_external_link,
            commands::market::list_version_saves,
            commands::market::download_market_modpack,
            commands::market::cancel_market_modpack_download,
            commands::market::set_curseforge_api_key,
            commands::market::search_market,
            commands::market::get_market_project_versions,
            commands::market::install_market_item,
            commands::market::check_preset_updates_v2,
            commands::market::apply_preset_updates_v2,
            commands::market::resolve_market_dependencies,
            commands::market::resolve_missing_preset_dependencies,
            commands::market::install_resolved_dependencies,
            commands::updater::check_app_update,
            commands::updater::download_and_apply_app_update,
            commands::updater::cancel_app_update,
            commands::updater::save_update_settings,
            commands::updater::set_ignored_update_version,
            commands::updater::test_update_mirror,
        ])
        .run(tauri::generate_context!())
        .expect("error while running CraftShelf application");
}
