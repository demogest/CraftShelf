use crate::core::analyzer;
use crate::core::crash_analyzer::{
    analyze_crash, build_sanitized_report, collect_crash_artifacts, CrashAnalysisInput,
    CrashAnalysisReport,
};
use crate::error::{AppError, AppResult};
use crate::AppState;
use std::path::Path;
use tauri::State;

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
    tauri::async_runtime::spawn_blocking(move || {
        let preset_issues = if let Some(id) = preset_id {
            let preset = db.get_preset_summary(&id)?;
            analyzer::analyze_preset(&preset.loader, &db.get_preset_mods(&id)?)
        } else {
            Vec::new()
        };
        Ok(analyze_crash(CrashAnalysisInput {
            artifacts: collect_crash_artifacts(Path::new(&game_dir), launched_at_ms),
            version_id,
            preset_issues,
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
