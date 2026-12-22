use crate::core::env_detector;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{JavaRuntime, LaunchProfileConfig};
use serde_json::Value;
use std::path::Path;
use tauri::{AppHandle, Manager};

pub fn load_launch_profile(db: &Database) -> LaunchProfileConfig {
    let sys = env_detector::get_system_env_summary();
    let default_max = (sys.recommended_max_mb as u32).clamp(2048, 8192);
    let player_name = db
        .get_setting("launch_player_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Player".to_string());
    let max_memory_mb = db
        .get_setting("launch_max_memory_mb")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(default_max);
    let min_memory_mb = db
        .get_setting("launch_min_memory_mb")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(512);
    let java_path = db
        .get_setting("launch_java_path")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    let window_width = db
        .get_setting("launch_window_width")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1280);
    let window_height = db
        .get_setting("launch_window_height")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(720);
    let extra_jvm_args = db
        .get_setting("launch_extra_jvm_args")
        .ok()
        .flatten()
        .unwrap_or_default();
    let pre_launch_health_check = db
        .get_setting("launch_pre_launch_health_check")
        .ok()
        .flatten()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE"));

    LaunchProfileConfig {
        player_name,
        max_memory_mb,
        min_memory_mb,
        java_path,
        window_width,
        window_height,
        extra_jvm_args,
        pre_launch_health_check,
    }
}

pub fn save_launch_profile(
    db: &Database,
    cfg: &LaunchProfileConfig,
) -> AppResult<LaunchProfileConfig> {
    let clean_name = cfg.player_name.trim();
    if clean_name.is_empty() {
        return Err(AppError::InvalidInput("玩家名称不能为空".into()));
    }
    let max_mem = cfg.max_memory_mb.clamp(512, 65536);
    let min_mem = cfg.min_memory_mb.clamp(256, max_mem);
    let w = cfg.window_width.clamp(640, 7680);
    let h = cfg.window_height.clamp(480, 4320);

    db.set_setting("launch_player_name", Some(clean_name))?;
    db.set_setting("launch_max_memory_mb", Some(&max_mem.to_string()))?;
    db.set_setting("launch_min_memory_mb", Some(&min_mem.to_string()))?;
    db.set_setting(
        "launch_java_path",
        cfg.java_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    )?;
    db.set_setting("launch_window_width", Some(&w.to_string()))?;
    db.set_setting("launch_window_height", Some(&h.to_string()))?;
    db.set_setting("launch_extra_jvm_args", Some(cfg.extra_jvm_args.trim()))?;
    db.set_setting(
        "launch_pre_launch_health_check",
        Some(if cfg.pre_launch_health_check {
            "true"
        } else {
            "false"
        }),
    )?;

    Ok(load_launch_profile(db))
}

pub(crate) fn pick_best_java(
    db: &Database,
    data_dir: &Path,
    mc_version: &str,
    explicit_java: Option<&str>,
    doc: &Value,
) -> AppResult<JavaRuntime> {
    if let Some(path) = explicit_java.map(str::trim).filter(|p| !p.is_empty()) {
        return env_detector::probe_java_executable(Path::new(path), "用户指定")
            .ok_or_else(|| AppError::InvalidInput(format!("指定的 Java 无效或无法识别：{path}")));
    }
    let default = env_detector::resolve_default_java_path(db, data_dir)?;
    let major = doc["javaVersion"]["majorVersion"]
        .as_u64()
        .and_then(|m| u32::try_from(m).ok());
    // Fast path: if default Java is configured and satisfies this MC version, skip full disk/registry scan
    if let Some(def_path) = default.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(rt) = env_detector::probe_java_executable(Path::new(def_path), "默认 Java") {
            let quick = env_detector::check_java_requirement(
                mc_version,
                std::slice::from_ref(&rt),
                Some(def_path),
                major,
            );
            if quick.status == "ok" {
                return Ok(rt);
            }
        }
    }
    let runtimes = env_detector::detect_java_runtimes_with_managed(
        &db.list_custom_javas()?,
        &db.list_managed_javas()?,
        data_dir,
    );
    let compat =
        env_detector::check_java_requirement(mc_version, &runtimes, default.as_deref(), major);
    runtimes
        .into_iter()
        .find(|r| Some(&r.path) == compat.matched_java_path.as_ref())
        .ok_or(AppError::InvalidInput(compat.message))
}

pub(super) fn record_clean_launch_history(app: &AppHandle, game_dir: &Path, version_id: &str) {
    let Some(state) = app.try_state::<crate::AppState>() else {
        return;
    };
    let db = &state.db;
    let game_dir_str = game_dir.to_string_lossy();
    let expected = game_dir.join("mods");
    let linked_preset_id = db
        .get_active_preset_for_dir(&expected)
        .ok()
        .flatten()
        .or_else(|| {
            db.get_installed_modpack_by_version_dir(&game_dir_str)
                .ok()
                .flatten()
                .and_then(|pack| pack.preset_id)
        })
        .or_else(|| {
            let cfg = db
                .get_config(&state.storage.data_dir().to_string_lossy())
                .ok()?;
            let mods_dir = cfg.game_mods_dir?;
            if crate::core::storage::paths_equal(Path::new(&mods_dir), &expected) {
                cfg.active_preset_id
            } else {
                None
            }
        });

    let (mods, latest_snapshot_id) = match linked_preset_id.as_deref() {
        Some(pid) => {
            let mods = db.get_preset_mods(pid).unwrap_or_default();
            let snap_id = crate::core::snapshots::list_preset_snapshots(db, pid)
                .ok()
                .and_then(|list| list.into_iter().next())
                .map(|s| s.id);
            (mods, snap_id)
        }
        None => (Vec::new(), None),
    };

    let _ = crate::core::launch_history::record_successful_launch(
        db,
        &format!("version:{version_id}"),
        linked_preset_id.clone(),
        Some(version_id.to_string()),
        Some(game_dir),
        &mods,
        latest_snapshot_id.clone(),
    );
    if let Some(pid) = linked_preset_id {
        let _ = crate::core::launch_history::record_successful_launch(
            db,
            &format!("preset:{pid}"),
            Some(pid),
            Some(version_id.to_string()),
            Some(game_dir),
            &mods,
            latest_snapshot_id,
        );
    }
}
