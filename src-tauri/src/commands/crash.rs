use crate::core::{
    analyzer,
    crash_analyzer::{
        analyze_crash, build_sanitized_report, collect_crash_artifacts, CrashAnalysisInput,
        CrashAnalysisReport,
    },
    launch_history::{
        compute_config_digests, diff_since_last_good, get_last_good_launch, RecentChangesSummary,
    },
    snapshots,
};
use crate::{
    db::Database,
    error::{AppError, AppResult},
    models::PresetIssue,
    AppState,
};
use std::path::Path;
use tauri::State;

fn crash_context(
    db: &Database,
    data_dir: &Path,
    game_dir: &str,
    preset_id: Option<&str>,
    version_id: Option<&str>,
) -> AppResult<(Vec<PresetIssue>, Option<RecentChangesSummary>)> {
    // Isolated instances can have a linked pack or a bound mods directory even when IPC only supplies a version.
    let linked = if preset_id.is_none() {
        let expected = Path::new(game_dir).join("mods");
        match db.get_active_preset_for_dir(&expected)? {
            Some(active) => Some(active),
            None => db
                .get_installed_modpack_by_version_dir(game_dir)?
                .and_then(|pack| pack.preset_id)
                .or_else(|| {
                    let cfg = db.get_config(&data_dir.to_string_lossy()).ok()?;
                    let mods_dir = cfg.game_mods_dir?;
                    if crate::core::storage::paths_equal(Path::new(&mods_dir), &expected) {
                        cfg.active_preset_id
                    } else {
                        None
                    }
                }),
        }
    } else {
        None
    };
    let preset_id = preset_id.or(linked.as_deref());
    let mut baseline = None;
    for scope in [
        preset_id.map(|id| format!("preset:{id}")),
        version_id.map(|id| format!("version:{id}")),
    ]
    .into_iter()
    .flatten()
    {
        // An unreadable optional baseline must not block log diagnosis.
        if let Ok(Some(record)) = get_last_good_launch(db, &scope) {
            if record.scope_key == scope
                && record
                    .preset_id
                    .as_deref()
                    .zip(preset_id)
                    .is_none_or(|(a, b)| a == b)
                && record
                    .version_id
                    .as_deref()
                    .zip(version_id)
                    .is_none_or(|(a, b)| a == b)
            {
                baseline = Some(record);
                break;
            }
        }
    }
    let preset = if let Some(id) = preset_id {
        Some(db.get_preset_summary(id)?)
    } else if let Some(id) = baseline.as_ref().and_then(|r| r.preset_id.as_deref()) {
        // The preset recorded at launch may since have been deleted.
        db.get_preset_summary(id).ok()
    } else {
        None
    };
    let (issues, mods) = if let Some(preset) = &preset {
        let mods = db.get_preset_mods(&preset.id)?;
        (analyzer::analyze_preset(&preset.loader, &mods), mods)
    } else {
        (Vec::new(), Vec::new())
    };
    let Some(record) = &baseline else {
        return Ok((issues, None));
    };
    let latest = if let Some(preset) = &preset {
        snapshots::list_preset_snapshots(db, &preset.id)?
            .into_iter()
            .next()
            .map(|s| (s.id, s.label))
    } else {
        None
    };
    let configs = compute_config_digests(Path::new(game_dir));
    let mut changes = diff_since_last_good(record, &mods, &configs, latest);
    if preset.is_none() {
        // A version without a preset has no current mod inventory to compare.
        changes.removed_mods.clear();
    }
    Ok((issues, Some(changes)))
}

#[tauri::command]
pub async fn analyze_game_crash(
    state: State<'_, AppState>,
    game_dir: String,
    version_id: Option<String>,
    preset_id: Option<String>,
    launched_at_ms: Option<i64>,
    recent_logs: Vec<String>,
) -> AppResult<CrashAnalysisReport> {
    let db = state.db.clone();
    let data_dir = state.storage.data_dir().to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let (preset_issues, recent_changes) = crash_context(
            &db,
            &data_dir,
            &game_dir,
            preset_id.as_deref(),
            version_id.as_deref(),
        )?;
        Ok(analyze_crash(CrashAnalysisInput {
            artifacts: collect_crash_artifacts(Path::new(&game_dir), launched_at_ms),
            version_id,
            preset_issues,
            recent_changes,
            recent_logs,
        }))
    })
    .await
    .map_err(|e| AppError::Other(format!("崩溃诊断失败：{e}")))?
}

#[tauri::command]
pub fn export_sanitized_crash_report(
    report: CrashAnalysisReport,
    output_path: String,
) -> AppResult<String> {
    let path = Path::new(&output_path);
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("md") || s.eq_ignore_ascii_case("txt"))
        || path.symlink_metadata().is_ok_and(|meta| !meta.is_file())
    {
        return Err(AppError::InvalidInput("请保存为 .md 或 .txt 文件".into()));
    }
    // Rebuild at the IPC boundary instead of trusting the webview's preview.
    std::fs::write(path, build_sanitized_report(&report))?;
    Ok(output_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::crash_analyzer::{analyze_crash, CrashAnalysisInput};

    #[test]
    fn version_history_finds_latest_snapshot_of_recorded_preset() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_str().unwrap();
        let pid = db
            .create_preset(&crate::models::CreatePresetInput {
                name: "test".into(),
                description: String::new(),
                mc_version: "1.20".into(),
                loader: "fabric".into(),
                accent_color: "#10B981".into(),
            })
            .unwrap()
            .id;
        let old = snapshots::create_preset_snapshot(&db, &pid, "old", "manual").unwrap();
        crate::core::launch_history::record_successful_launch(
            &db,
            "version:v",
            Some(pid.clone()),
            Some("v".into()),
            Some(temp.path()),
            &[],
            Some(old),
        )
        .unwrap();
        let latest = snapshots::create_preset_snapshot(&db, &pid, "new", "manual").unwrap();
        std::fs::create_dir(temp.path().join("config")).unwrap();
        std::fs::write(temp.path().join("config/a"), "new").unwrap();
        let changes = crash_context(&db, temp.path(), dir, None, Some("v"))
            .unwrap()
            .1
            .unwrap();
        assert_eq!(changes.recommended_snapshot_id, Some(latest));
        assert_eq!(changes.recommended_snapshot_label.as_deref(), Some("new"));
        assert_eq!(changes.changed_configs, ["config/a"]);
        assert!(crash_context(&db, temp.path(), dir, None, Some("other"))
            .unwrap()
            .1
            .is_none());
    }

    #[test]
    fn bound_mods_dir_resolves_active_preset_issues_without_prior_clean_launch() {
        let db = Database::open(Path::new(":memory:")).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("versions/1.21");
        let mods_dir = game_dir.join("mods");
        std::fs::create_dir_all(&mods_dir).unwrap();
        let pid = db
            .create_preset(&crate::models::CreatePresetInput {
                name: "Bound".into(),
                description: String::new(),
                mc_version: "1.21".into(),
                loader: "fabric".into(),
                accent_color: "#10B981".into(),
            })
            .unwrap()
            .id;
        db.set_setting("active_preset_id", Some(&pid)).unwrap();
        db.set_setting("game_mods_dir", Some(&mods_dir.to_string_lossy()))
            .unwrap();
        for (hash, id, deps) in [
            (
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "alpha",
                vec![crate::models::ModDependency {
                    mod_id: "beta".into(),
                    version_range: "*".into(),
                    mandatory: true,
                    kind: "breaks".into(),
                    loader: None,
                }],
            ),
            (
                "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "beta",
                vec![],
            ),
        ] {
            db.upsert_mod(&crate::models::ModInfo {
                hash: hash.into(),
                mod_id: id.into(),
                name: id.into(),
                version: "1.0.0".into(),
                loader: crate::models::ModLoader::Fabric,
                supported_loaders: vec![],
                description: String::new(),
                authors: vec![],
                mc_version: None,
                license: None,
                homepage: None,
                sources: None,
                file_size: 1,
                default_file_name: format!("{id}.jar"),
                has_icon: false,
                dependencies: deps,
                imported_at: String::new(),
                preset_count: 0,
                preset_names: vec![],
            })
            .unwrap();
            db.add_mod_to_preset(&pid, hash, &format!("{id}.jar"), true)
                .unwrap();
        }
        let (issues, changes) = crash_context(
            &db,
            temp.path(),
            &game_dir.to_string_lossy(),
            None,
            Some("1.21"),
        )
        .unwrap();
        assert!(changes.is_none());
        assert!(issues.iter().any(|i| i.kind == "mod_conflict"));

        // The directory's active preset wins over the conflicting legacy preset.
        let other = db.clone_preset(&pid, "Other").unwrap();
        let hashes: Vec<_> = db
            .get_preset_mods(&other.id)
            .unwrap()
            .into_iter()
            .map(|item| item.mod_hash)
            .collect();
        db.remove_mods_from_preset(&other.id, &hashes).unwrap();
        db.set_active_preset_for_dir(&mods_dir, &other.id).unwrap();
        let (issues, _) = crash_context(
            &db,
            temp.path(),
            &game_dir.to_string_lossy(),
            None,
            Some("1.21"),
        )
        .unwrap();
        assert!(!issues.iter().any(|i| i.kind == "mod_conflict"));
    }

    #[test]
    fn export_rechecks_untrusted_ipc_input_and_rejects_non_report_paths() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("report.md");
        let mut r = analyze_crash(CrashAnalysisInput::default());
        r.sanitized_markdown.push_str("\nBearer secret");
        r.evidence_lines.push("Session ID: secret".into());
        export_sanitized_crash_report(r, file.display().to_string()).unwrap();
        let saved = std::fs::read_to_string(file).unwrap();
        assert!(saved.contains("诊断") && !saved.contains("secret"));
        let invalid = temp.path().join("game.jar");
        assert!(export_sanitized_crash_report(
            analyze_crash(CrashAnalysisInput::default()),
            invalid.display().to_string()
        )
        .is_err());
        assert!(!invalid.exists());
    }
}
