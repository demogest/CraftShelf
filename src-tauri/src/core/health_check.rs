//! Local, read-only launch diagnostics. IPC accepts only targets and action IDs.
//! Rebuild the plan before applying so callers cannot supply their own fix payloads.
use super::{
    analyzer,
    cas_governance::{self, CasBlobIssueKind},
    destructive_guard, env_detector,
    game_launcher::{self, RunningGameRegistry},
    storage::{paths_equal, CasStorage},
    sync_engine,
    version_scanner::{self, safe_join_under, version_dir},
};
use crate::{
    db::Database,
    error::{AppError, AppResult},
    models::{AppConfig, JavaRuntime, PresetModItem},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HealthSeverity {
    Blocking,
    Warning,
    Suggestion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HealthCategory {
    Mod,
    Java,
    Version,
    Assets,
    Sync,
    Storage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthIssue {
    pub id: String,
    pub severity: HealthSeverity,
    pub category: HealthCategory,
    pub code: String,
    pub title: String,
    pub detail: String,
    pub affected_mod_hashes: Vec<String>,
    pub fix_action_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FixActionKind {
    DisableMods {
        preset_id: String,
        mod_hashes: Vec<String>,
        mod_names: Vec<String>,
    },
    SyncPreset {
        preset_id: String,
        game_mods_dir: String,
    },
    OpenMissingDepsModal {
        preset_id: String,
    },
    SelectJava {
        java_path: String,
        major_version: u32,
        target_version_id: Option<String>,
    },
    InstallJava {
        recommended_major: u32,
    },
    VerifyVersionAssets {
        version_id: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixAction {
    pub id: String,
    pub label: String,
    pub description: String,
    pub safe_auto_apply: bool,
    pub destructive: bool,
    pub kind: FixActionKind,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceHealthReport {
    pub checked_at: String,
    pub preset_id: Option<String>,
    pub version_id: Option<String>,
    pub can_launch: bool,
    pub blocking_count: usize,
    pub warning_count: usize,
    pub suggestion_count: usize,
    pub issues: Vec<HealthIssue>,
    pub fix_plan: Vec<FixAction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyFixPlanRequest {
    pub preset_id: Option<String>,
    pub game_root_id: Option<String>,
    pub version_id: Option<String>,
    pub action_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyFixPlanResult {
    pub applied_actions: Vec<String>,
    pub skipped_actions: Vec<String>,
    pub errors: Vec<String>,
    pub refreshed_report: Option<InstanceHealthReport>,
}

impl FixAction {
    fn new(kind: FixActionKind, label: impl Into<String>, description: impl Into<String>) -> Self {
        let safe_auto_apply = matches!(
            kind,
            FixActionKind::DisableMods { .. }
                | FixActionKind::SelectJava { .. }
                | FixActionKind::SyncPreset { .. }
        );
        // Include the preview text, which also identifies the Java settings scope.
        let description = description.into();
        let payload = serde_json::to_vec(&(&kind, &description))
            .expect("fix payload contains only JSON primitives");
        Self {
            id: hex::encode(Sha256::digest(payload)),
            label: label.into(),
            description,
            safe_auto_apply,
            destructive: false,
            kind,
        }
    }
}

impl InstanceHealthReport {
    fn issue(
        &mut self,
        severity: HealthSeverity,
        category: HealthCategory,
        code: &str,
        title: &str,
        detail: impl Into<String>,
        fix: Option<FixAction>,
    ) -> &mut HealthIssue {
        match severity {
            HealthSeverity::Blocking => self.blocking_count += 1,
            HealthSeverity::Warning => self.warning_count += 1,
            HealthSeverity::Suggestion => self.suggestion_count += 1,
        }
        let fix_action_id = fix.map(|action| {
            let id = action.id.clone();
            if !self.fix_plan.iter().any(|a| a.id == id) {
                self.fix_plan.push(action);
            }
            id
        });
        let issue = HealthIssue {
            id: format!("{code}-{}", self.issues.len()),
            severity,
            category,
            code: code.into(),
            title: title.into(),
            detail: detail.into(),
            affected_mod_hashes: vec![],
            fix_action_id,
        };
        self.issues.push(issue);
        self.issues.last_mut().unwrap()
    }
}

fn check_mods(
    report: &mut InstanceHealthReport,
    storage: &CasStorage,
    preset_id: &str,
    loader: &str,
    mods: &[PresetModItem],
) -> AppResult<()> {
    let mut missing = HashSet::new();
    for item in mods.iter().filter(|m| m.enabled) {
        match cas_governance::inspect_blob(storage, &item.mod_hash) {
            Ok(None) => {}
            Ok(Some(CasBlobIssueKind::Missing)) => {
                missing.insert(&item.mod_hash);
                report
                    .issue(
                        HealthSeverity::Blocking,
                        HealthCategory::Storage,
                        "missing_cas_blob",
                        "中央仓库缺少模组文件",
                        format!("请重新导入 {}（{}）。", item.mod_info.name, item.file_name),
                        None,
                    )
                    .affected_mod_hashes
                    .push(item.mod_hash.clone());
            }
            Ok(Some(CasBlobIssueKind::HashMismatch { .. })) => {
                missing.insert(&item.mod_hash);
                report
                    .issue(
                        HealthSeverity::Blocking,
                        HealthCategory::Storage,
                        "corrupted_cas_blob",
                        "中央仓库模组文件已损坏",
                        format!(
                            "{}（{}）校验哈希不匹配，请在模组库 CAS 健康检查中隔离并重新导入。",
                            item.mod_info.name, item.file_name
                        ),
                        None,
                    )
                    .affected_mod_hashes
                    .push(item.mod_hash.clone());
            }
            Ok(Some(CasBlobIssueKind::Unreadable { error })) => {
                missing.insert(&item.mod_hash);
                report
                    .issue(
                        HealthSeverity::Blocking,
                        HealthCategory::Storage,
                        "corrupted_cas_blob",
                        "中央仓库模组文件无法读取",
                        format!(
                            "无法读取 {}（{}）：{error}",
                            item.mod_info.name, item.file_name
                        ),
                        None,
                    )
                    .affected_mod_hashes
                    .push(item.mod_hash.clone());
            }
            Err(error) => {
                missing.insert(&item.mod_hash);
                report
                    .issue(
                        HealthSeverity::Blocking,
                        HealthCategory::Storage,
                        "corrupted_cas_blob",
                        "中央仓库模组文件无法读取",
                        format!(
                            "无法读取 {}（{}）：{error}",
                            item.mod_info.name, item.file_name
                        ),
                        None,
                    )
                    .affected_mod_hashes
                    .push(item.mod_hash.clone());
            }
        }
    }

    let mut issues = analyzer::analyze_preset(loader, mods);
    issues.sort_by(|a, b| (&a.kind, &a.mod_hashes).cmp(&(&b.kind, &b.mod_hashes)));
    for issue in issues {
        let code = issue.kind.as_str();
        let title = match code {
            "duplicate_mod_id" => "模组 ID 重复",
            "version_conflict" => "依赖版本冲突",
            "mod_conflict" => "模组冲突",
            "loader_mismatch" => "加载器不匹配",
            "missing_dependency" => "缺少前置依赖",
            "mod_discouraged" => "不建议同时使用的模组",
            _ => "模组检查",
        };
        let blocking = issue.severity == "error"
            && matches!(
                code,
                "duplicate_mod_id" | "version_conflict" | "mod_conflict"
            );
        let severity = if blocking {
            HealthSeverity::Blocking
        } else {
            HealthSeverity::Warning
        };
        let fix = if code == "missing_dependency" {
            Some(FixAction::new(
                FixActionKind::OpenMissingDepsModal {
                    preset_id: preset_id.into(),
                },
                "补齐依赖",
                "查看并选择需要安装的前置模组。",
            ))
        } else if blocking && issue.mod_hashes.len() > 1 {
            // The analyzer puts the dependent first for version conflicts. Keep its
            // providers available for other dependents. For duplicates prefer a present blob.
            let hashes = &issue.mod_hashes;
            let targets = if code == "version_conflict" {
                vec![hashes[0].clone()]
            } else {
                let keep = hashes
                    .iter()
                    .find(|h| !missing.contains(*h))
                    .unwrap_or(&hashes[0]);
                hashes.iter().filter(|h| *h != keep).cloned().collect()
            };
            let (names, versions): (Vec<_>, Vec<_>) = targets
                .iter()
                .filter_map(|hash| mods.iter().find(|m| m.mod_hash == *hash))
                .map(|m| {
                    let info = &m.mod_info;
                    (
                        info.name.clone(),
                        format!("{} ({})", info.name, info.version),
                    )
                })
                .unzip();
            let description = format!("仅在此预设中禁用 {}，保留仓库文件。", versions.join("、"));
            Some(FixAction::new(
                FixActionKind::DisableMods {
                    preset_id: preset_id.into(),
                    mod_hashes: targets,
                    mod_names: names,
                },
                "禁用冲突模组",
                description,
            ))
        } else {
            None
        };
        report
            .issue(
                severity,
                HealthCategory::Mod,
                code,
                title,
                issue.message,
                fix,
            )
            .affected_mod_hashes = issue.mod_hashes;
    }
    Ok(())
}

fn version_issue(
    report: &mut InstanceHealthReport,
    id: &str,
    severity: HealthSeverity,
    category: HealthCategory,
    code: &str,
    title: &str,
    detail: String,
) {
    let fix = FixAction::new(
        FixActionKind::VerifyVersionAssets {
            version_id: id.into(),
        },
        "修复版本文件",
        format!("检查并补全 {id} 的版本、依赖库和资源文件。"),
    );
    report.issue(severity, category, code, title, detail, Some(fix));
}

/// Read only the requested local chain. Launch may download missing parents,
/// but a preview must never start downloads or modify the installation.
fn check_version(
    report: &mut InstanceHealthReport,
    root: &Path,
    id: &str,
) -> AppResult<Option<(String, Option<u32>)>> {
    let mut chain = Vec::new();
    let mut current = id.to_owned();
    let mut seen = HashSet::new();
    let mut major = None;
    loop {
        let path = safe_join_under(&version_dir(root, &current)?, &format!("{current}.json"))?;
        let invalid = |report: &mut InstanceHealthReport, reason: String| {
            version_issue(
                report,
                id,
                HealthSeverity::Blocking,
                HealthCategory::Version,
                "version_json_invalid",
                "版本配置无效",
                format!("{}：{reason}", path.display()),
            );
        };
        if chain.len() > 5 || !seen.insert(current.to_lowercase()) {
            invalid(report, "版本循环继承或继承超过 5 层".into());
            return Ok(None);
        }
        if !path.is_file() {
            version_issue(
                report,
                id,
                HealthSeverity::Blocking,
                HealthCategory::Version,
                "version_json_missing",
                "缺少版本配置",
                path.display().to_string(),
            );
            return Ok(None);
        }
        let read = || -> AppResult<Value> {
            let doc = serde_json::from_slice(&fs::read(&path)?)?;
            game_launcher::validate_metadata_paths(root, &doc)?;
            Ok(doc)
        };
        let mut doc = match read() {
            Ok(doc) => doc,
            Err(e) => {
                invalid(report, e.to_string());
                return Ok(None);
            }
        };
        major = major.or_else(|| {
            doc["javaVersion"]["majorVersion"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
        });
        if current != id {
            doc["id"] = Value::String(current.clone());
        }
        if let Some(parent) = doc["inheritsFrom"].as_str() {
            current = parent.to_owned();
            chain.push(doc);
            continue;
        }
        let mc = version_scanner::infer_mc_version(&doc, &current);
        for child in chain.iter().rev() {
            doc = game_launcher::merge_version_docs(&doc, child);
        }
        let jar = doc["jar"].as_str().unwrap_or(id);
        let client = safe_join_under(&version_dir(root, jar)?, &format!("{jar}.jar"))?;
        if !client.is_file() {
            version_issue(
                report,
                id,
                HealthSeverity::Blocking,
                HealthCategory::Version,
                "client_jar_missing",
                "缺少客户端 JAR",
                client.display().to_string(),
            );
        }
        if doc["libraries"]
            .as_array()
            .is_some_and(|libs| !libs.is_empty())
            && !safe_join_under(root, "libraries")?.is_dir()
        {
            version_issue(
                report,
                id,
                HealthSeverity::Warning,
                HealthCategory::Assets,
                "libraries_missing",
                "缺少依赖库目录",
                root.join("libraries").display().to_string(),
            );
        }
        if let Some(index) = doc["assetIndex"]["id"].as_str() {
            let path = safe_join_under(root, &format!("assets/indexes/{index}.json"))?;
            if !path.is_file() {
                version_issue(
                    report,
                    id,
                    HealthSeverity::Warning,
                    HealthCategory::Assets,
                    "asset_index_missing",
                    "缺少资源索引",
                    path.display().to_string(),
                );
            }
        }
        return Ok(Some((mc, major)));
    }
}

fn check_java(
    report: &mut InstanceHealthReport,
    db: &Database,
    data_dir: &Path,
    mc: &str,
    major: Option<u32>,
) -> AppResult<()> {
    let profile = game_launcher::load_launch_profile(db).java_path;
    let default = env_detector::resolve_default_java_path(db, data_dir)?;
    let configured = profile.as_deref().or(default.as_deref());
    let probe =
        |path: &str| env_detector::probe_java_executable(Path::new(path.trim()), "用户指定");
    let selected = configured.and_then(probe);
    let check =
        |runtimes: &[JavaRuntime]| env_detector::check_java_requirement(mc, runtimes, None, major);
    let compat = check(selected.as_slice());
    let recommended = compat.recommended_major.max(compat.required_major);
    if selected
        .as_ref()
        .is_some_and(|rt| compat.status == "ok" && rt.major_version == recommended)
    {
        return Ok(());
    }

    // A launch profile overrides the global default. Try the default before a full scan.
    let mut candidates: Vec<_> = default
        .as_deref()
        .filter(|_| profile.is_some())
        .and_then(probe)
        .into_iter()
        .collect();
    if check(&candidates).matched_java_path.is_none() {
        candidates.extend(env_detector::detect_java_runtimes_with_managed(
            &db.list_custom_javas()?,
            &db.list_managed_javas()?,
            data_dir,
        ));
    }
    let available = check(&candidates);
    let alternative = candidates
        .iter()
        .find(|rt| Some(&rt.path) == available.matched_java_path.as_ref());
    let current = if configured.is_some() {
        selected.as_ref()
    } else {
        alternative
    };
    let (severity, code, title, detail) = match current {
        Some(rt) if configured.is_none() || compat.status == "ok" => {
            if rt.major_version == recommended {
                return Ok(());
            }
            (
                HealthSeverity::Suggestion,
                "java_non_optimal",
                "可优化 Java 版本",
                format!(
                    "当前 Java {} 可运行 MC {mc}，推荐 Java {recommended}。",
                    rt.major_version
                ),
            )
        }
        Some(rt) => (
            if compat.status == "warning" && rt.major_version > recommended {
                HealthSeverity::Warning
            } else {
                HealthSeverity::Blocking
            },
            "java_incompatible",
            "Java 版本不兼容",
            format!("当前 Java {}，{}", rt.major_version, compat.message),
        ),
        None => (
            HealthSeverity::Blocking,
            "java_missing",
            "没有可用的 Java",
            configured
                .map(|path| format!("无法识别配置的 Java：{path}"))
                .unwrap_or(available.message),
        ),
    };
    let fix = match alternative
        .filter(|rt| severity != HealthSeverity::Suggestion || rt.major_version == recommended)
    {
        Some(rt) => {
            let scope = if profile.is_some() {
                "启动配置"
            } else {
                "全局默认设置"
            };
            FixAction::new(
                FixActionKind::SelectJava {
                    java_path: rt.path.clone(),
                    major_version: rt.major_version,
                    target_version_id: report.version_id.clone(),
                },
                format!("使用 Java {}", rt.major_version),
                format!("更新{scope}中的 Java 路径为 {}。", rt.path),
            )
        }
        None => FixAction::new(
            FixActionKind::InstallJava {
                recommended_major: recommended,
            },
            format!("安装 Java {recommended}"),
            "打开 Java 管理页面选择安装版本。",
        ),
    };
    report.issue(
        severity,
        HealthCategory::Java,
        code,
        title,
        detail,
        Some(fix),
    );
    Ok(())
}

struct VersionDirs {
    root: PathBuf,
    mods: PathBuf,
}

fn resolve_version_dirs(
    db: &Database,
    cfg: &AppConfig,
    root_id: Option<&str>,
    version_id: Option<&str>,
) -> AppResult<Option<VersionDirs>> {
    let Some(version) = version_id else {
        return Ok(None);
    };
    version_scanner::validate_version_id(version)?;
    let Some(root_id) = root_id.or(cfg.active_game_root_id.as_deref()) else {
        return Ok(None);
    };
    let saved = db
        .list_saved_game_roots()?
        .into_iter()
        .find(|r| r.id == root_id)
        .ok_or_else(|| AppError::NotFound(format!("未找到游戏根目录：{root_id}")))?;
    let root = PathBuf::from(saved.path);
    let ver_dir = version_dir(&root, version)?;
    let isolated = ver_dir.join("mods").is_dir()
        || ver_dir.join("saves").is_dir()
        || ver_dir.join("PCL").join("Setup.ini").is_file();
    let mods = safe_join_under(if isolated { &ver_dir } else { &root }, "mods")?;
    Ok(Some(VersionDirs { root, mods }))
}

fn sync_target(
    db: &Database,
    cfg: &AppConfig,
    preset_id: &str,
    version: Option<VersionDirs>,
) -> AppResult<Option<PathBuf>> {
    if let Some(dirs) = version {
        return Ok(Some(dirs.mods));
    }
    Ok(db.resolve_preset_mods_dir(preset_id)?.or_else(|| {
        cfg.game_mods_dir
            .as_deref()
            .filter(|d| !d.trim().is_empty() && cfg.active_preset_id.as_deref() == Some(preset_id))
            .map(PathBuf::from)
    }))
}

pub fn check_instance_health(
    db: &Database,
    storage: &CasStorage,
    preset_id: Option<&str>,
    game_root_id: Option<&str>,
    version_id: Option<&str>,
) -> AppResult<InstanceHealthReport> {
    let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
    let dirs = resolve_version_dirs(db, &cfg, game_root_id, version_id)?;
    // An empty ID explicitly requests a version-only check.
    let preset_id = match (preset_id, &dirs) {
        (Some(""), _) => None,
        (Some(id), _) => Some(id.to_owned()),
        (None, Some(dirs)) => db.get_active_preset_for_dir(&dirs.mods)?.or_else(|| {
            let legacy = cfg.game_mods_dir.as_deref()?;
            cfg.active_preset_id
                .as_ref()
                .filter(|_| paths_equal(Path::new(legacy), &dirs.mods))
                .cloned()
        }),
        (None, None) if version_id.is_none() => cfg.active_preset_id.clone(),
        (None, None) => None,
    };
    let mut report = InstanceHealthReport {
        checked_at: chrono::Utc::now().to_rfc3339(),
        preset_id: preset_id.clone(),
        version_id: version_id.map(str::to_owned),
        ..Default::default()
    };
    let mut mc = String::new();
    if let Some(id) = preset_id.as_deref() {
        let preset = db.get_preset_summary(id)?;
        let mods = db.get_preset_mods(id)?;
        check_mods(&mut report, storage, id, &preset.loader, &mods)?;
        mc = preset.mc_version;
    }
    let mut major = None;
    if let Some(version) = version_id {
        if let Some(dirs) = &dirs {
            if let Some((base, required)) = check_version(&mut report, &dirs.root, version)? {
                mc = base;
                major = required;
            }
        }
        if mc.trim().is_empty() {
            mc = version_scanner::infer_mc_version(&Value::Null, version);
        }
    }
    check_java(&mut report, db, storage.data_dir(), &mc, major)?;

    let target = match preset_id.as_deref() {
        Some(id) => sync_target(db, &cfg, id, dirs)?,
        None => None,
    };
    if let (Some(id), Some(dir)) = (preset_id, target) {
        let preview = sync_engine::preview_switch(db, &id, &dir, &cfg.disabled_mode)?;
        if !preview.is_in_sync {
            let dir = &preview.game_mods_dir;
            let mut fix = FixAction::new(
                FixActionKind::SyncPreset {
                    preset_id: id,
                    game_mods_dir: dir.clone(),
                },
                "同步预设",
                format!("将预设同步至 {dir}，未追踪的模组将先备份至仓库。"),
            );
            // Bind approval to the previewed delta as well as the destination.
            fix.id = hex::encode(Sha256::digest(serde_json::to_vec(&preview)?));
            fix.destructive = !preview.to_remove.is_empty();
            report.issue(
                HealthSeverity::Warning,
                HealthCategory::Sync,
                "preset_out_of_sync",
                "预设尚未同步",
                format!(
                    "将添加 {} 个文件，从 mods 目录移除 {} 个文件。",
                    preview.to_add.len(),
                    preview.to_remove.len()
                ),
                Some(fix),
            );
        }
    }
    report.can_launch = report.blocking_count == 0;
    Ok(report)
}

fn apply_action(
    db: &Database,
    storage: &CasStorage,
    running: &RunningGameRegistry,
    request: &ApplyFixPlanRequest,
    kind: &FixActionKind,
) -> AppResult<()> {
    match kind {
        FixActionKind::DisableMods {
            preset_id,
            mod_hashes,
            ..
        } => db.set_preset_mods_enabled(preset_id, mod_hashes, false),
        FixActionKind::SelectJava {
            java_path,
            major_version,
            ..
        } => {
            let valid = env_detector::probe_java_executable(Path::new(java_path), "用户指定")
                .is_some_and(|rt| rt.valid && rt.major_version == *major_version);
            if !valid {
                return Err(AppError::InvalidInput(format!("Java 已失效：{java_path}")));
            }
            if game_launcher::load_launch_profile(db).java_path.is_some() {
                db.set_setting("launch_java_path", Some(java_path))
            } else {
                env_detector::store_default_java_path(db, storage.data_dir(), Some(java_path))
            }
        }
        FixActionKind::SyncPreset {
            preset_id,
            game_mods_dir,
        } => {
            let dir = Path::new(game_mods_dir);
            let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
            let dirs = resolve_version_dirs(
                db,
                &cfg,
                request.game_root_id.as_deref(),
                request.version_id.as_deref(),
            )?;
            let expected = sync_target(db, &cfg, preset_id, dirs)?;
            if expected
                .as_deref()
                .is_none_or(|path| !paths_equal(path, dir))
            {
                return Err(AppError::InvalidInput(
                    "绑定目录已更改，请重新检查。".into(),
                ));
            }
            destructive_guard::ensure_mods_dir_not_running(running, dir, "同步预设")?;
            sync_engine::apply_preset(db, storage, preset_id, dir, &cfg.disabled_mode)?;
            Ok(())
        }
        _ => Err(AppError::InvalidInput("该操作需要手动完成。".into())),
    }
}

pub fn apply_health_fix_plan(
    db: &Database,
    storage: &CasStorage,
    running: &RunningGameRegistry,
    request: ApplyFixPlanRequest,
) -> AppResult<ApplyFixPlanResult> {
    let check = || {
        check_instance_health(
            db,
            storage,
            request.preset_id.as_deref(),
            request.game_root_id.as_deref(),
            request.version_id.as_deref(),
        )
    };
    let report = check()?;
    let mut result = ApplyFixPlanResult::default();
    let mut selected = HashSet::new();
    for id in &request.action_ids {
        if selected.insert(id)
            && !report
                .fix_plan
                .iter()
                .any(|fix| fix.id == *id && fix.safe_auto_apply)
        {
            result.skipped_actions.push(id.clone());
        }
    }
    // Plan order ensures the sync sees any selected preset changes.
    for action in report.fix_plan {
        if !action.safe_auto_apply || !selected.contains(&action.id) {
            continue;
        }
        match apply_action(db, storage, running, &request, &action.kind) {
            Ok(()) => result.applied_actions.push(action.id),
            Err(e) => result
                .errors
                .push(format!("{} ({}): {e}", action.label, action.id)),
        }
    }
    match check() {
        Ok(report) => result.refreshed_report = Some(report),
        Err(e) => result.errors.push(format!("刷新启动检查失败：{e}")),
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CreatePresetInput, ModDependency, ModInfo, ModLoader};

    struct Fixture {
        db: Database,
        storage: CasStorage,
        preset: String,
        root_id: String,
        dir: tempfile::TempDir,
    }

    fn java(home: &Path, major: u32) -> String {
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(
            home.join("release"),
            format!("JAVA_VERSION=\"{major}.0.1\""),
        )
        .unwrap();
        let exe = home
            .join("bin")
            .join(if cfg!(windows) { "java.exe" } else { "java" });
        fs::write(&exe, []).unwrap();
        env_detector::display_path(&fs::canonicalize(&exe).unwrap())
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path();
            let db = Database::open(&path.join("test.db")).unwrap();
            let storage = CasStorage::new(path.join("data")).unwrap();
            let preset = db
                .create_preset(&CreatePresetInput {
                    name: "Health".into(),
                    description: String::new(),
                    mc_version: "1.21".into(),
                    loader: "fabric".into(),
                    accent_color: String::new(),
                })
                .unwrap()
                .id;
            db.set_setting("active_preset_id", Some(&preset)).unwrap();
            db.set_setting("launch_java_path", Some(&java(&path.join("jdk"), 21)))
                .unwrap();
            let root_id = db
                .upsert_game_root("Game", path.to_str().unwrap(), "custom", false)
                .unwrap()
                .id;
            Self {
                db,
                storage,
                preset,
                root_id,
                dir,
            }
        }

        fn add_mod(&self, name: &str, id: &str, dependencies: Vec<ModDependency>) -> String {
            let (hash, _) = self.storage.store_blob_from_bytes(name.as_bytes()).unwrap();
            let file = format!("{name}.jar");
            self.db
                .upsert_mod(&ModInfo {
                    hash: hash.clone(),
                    mod_id: id.into(),
                    name: name.into(),
                    version: "1.0".into(),
                    loader: ModLoader::Fabric,
                    supported_loaders: vec![],
                    description: String::new(),
                    authors: vec![],
                    mc_version: None,
                    license: None,
                    homepage: None,
                    sources: None,
                    file_size: name.len() as u64,
                    default_file_name: file.clone(),
                    has_icon: false,
                    dependencies,
                    imported_at: String::new(),
                    preset_count: 0,
                    preset_names: vec![],
                })
                .unwrap();
            self.db
                .add_mod_to_preset(&self.preset, &hash, &file, true)
                .unwrap();
            hash
        }

        fn check(&self) -> InstanceHealthReport {
            check_instance_health(&self.db, &self.storage, None, None, None).unwrap()
        }

        fn version(&self) -> InstanceHealthReport {
            check_instance_health(
                &self.db,
                &self.storage,
                None,
                Some(&self.root_id),
                Some("custom"),
            )
            .unwrap()
        }

        fn apply(&self, ids: Vec<String>) -> ApplyFixPlanResult {
            apply_health_fix_plan(
                &self.db,
                &self.storage,
                &RunningGameRegistry::default(),
                ApplyFixPlanRequest {
                    preset_id: Some(self.preset.clone()),
                    game_root_id: None,
                    version_id: None,
                    action_ids: ids,
                },
            )
            .unwrap()
        }
    }

    #[test]
    fn healthy_active_preset_and_missing_enabled_blob() {
        let f = Fixture::new();
        let hash = f.add_mod("A", "a", vec![]);
        let report = f.check();
        assert_eq!(report.preset_id.as_deref(), Some(f.preset.as_str()));
        assert!(report.can_launch);
        assert_eq!(
            (
                report.blocking_count,
                report.warning_count,
                report.suggestion_count
            ),
            (0, 0, 0)
        );
        fs::remove_file(f.storage.blob_path(&hash).unwrap()).unwrap();
        let broken = f.check();
        assert!(!broken.can_launch);
        assert_eq!(broken.blocking_count, 1);
        assert_eq!(broken.issues[0].code, "missing_cas_blob");
        assert_eq!(
            broken.issues[0].affected_mod_hashes,
            std::slice::from_ref(&hash)
        );
        f.db.set_preset_mods_enabled(&f.preset, &[hash], false)
            .unwrap();
        assert!(f.check().can_launch);
    }

    #[test]
    fn disable_only_previewed_duplicates_and_keep_all_blobs() {
        let f = Fixture::new();
        let a = f.add_mod("A", "same", vec![]);
        let b = f.add_mod("B", "Same", vec![]);
        let c = f.add_mod("C", "same", vec![]);
        let report = f.check();
        assert!(!report.can_launch);
        assert_eq!(report.issues[0].code, "duplicate_mod_id");
        let fix = &report.fix_plan[0];
        assert!(fix.safe_auto_apply && !fix.destructive);
        assert_eq!(report.issues[0].fix_action_id.as_ref(), Some(&fix.id));
        let wire = serde_json::to_value(fix).unwrap();
        assert_eq!(wire["kind"]["type"], "disableMods");
        assert_eq!(wire["kind"]["modHashes"], serde_json::json!([b, c]));
        assert_eq!(wire["kind"]["modNames"], serde_json::json!(["B", "C"]));
        let result = f.apply(vec![fix.id.clone(), fix.id.clone()]);
        assert_eq!(result.applied_actions, std::slice::from_ref(&fix.id));
        assert!(result.errors.is_empty());
        assert!(result.refreshed_report.unwrap().can_launch);
        let mods = f.db.get_preset_mods(&f.preset).unwrap();
        assert_eq!(mods.iter().filter(|m| m.enabled).count(), 1);
        assert!(mods.iter().any(|m| m.enabled && m.mod_hash == a));
        for hash in [a, b, c] {
            assert!(f.storage.blob_path(&hash).unwrap().is_file());
        }
        assert_eq!(
            f.apply(vec![fix.id.clone()]).skipped_actions,
            std::slice::from_ref(&fix.id)
        );
    }

    #[test]
    fn java_selection_is_bound_to_the_previewed_settings_scope() {
        let f = Fixture::new();
        let old = java(&f.dir.path().join("old"), 8);
        let new = java(&f.dir.path().join("new"), 21);
        f.db.add_custom_java(&new).unwrap();
        f.db.set_setting("launch_java_path", Some(&old)).unwrap();
        env_detector::store_default_java_path(&f.db, f.storage.data_dir(), Some(&old)).unwrap();
        let id = f.check().fix_plan.remove(0).id;
        f.db.set_setting("launch_java_path", None).unwrap();
        assert_eq!(f.apply(vec![id.clone()]).skipped_actions, [id]);
        assert_eq!(
            env_detector::resolve_default_java_path(&f.db, f.storage.data_dir()).unwrap(),
            Some(old)
        );
        let result = f.apply(vec![f.check().fix_plan.remove(0).id]);
        assert!(result.refreshed_report.unwrap().can_launch);
        assert!(f.db.get_setting("launch_java_path").unwrap().is_none());
    }

    #[test]
    fn missing_dependency_and_unknown_ids_are_skipped() {
        let f = Fixture::new();
        f.add_mod(
            "A",
            "a",
            vec![ModDependency {
                mod_id: "absent".into(),
                version_range: "*".into(),
                mandatory: true,
                kind: "depends".into(),
                loader: None,
            }],
        );
        let report = f.check();
        assert!(report.can_launch);
        assert_eq!(report.warning_count, 1);
        let action = &report.fix_plan[0];
        assert!(matches!(
            action.kind,
            FixActionKind::OpenMissingDepsModal { .. }
        ));
        let ids = vec![action.id.clone(), "forged".into()];
        let result = f.apply(ids.clone());
        assert_eq!(result.skipped_actions, ids);
        assert!(result.applied_actions.is_empty());
    }

    #[test]
    fn incompatible_profile_can_select_compatible_default() {
        let f = Fixture::new();
        let good = java(&f.dir.path().join("new"), 21);
        env_detector::store_default_java_path(&f.db, f.storage.data_dir(), Some(&good)).unwrap();
        f.db.set_setting(
            "launch_java_path",
            Some(&java(&f.dir.path().join("old"), 8)),
        )
        .unwrap();
        let report = f.check();
        assert!(!report.can_launch);
        let fix = &report.fix_plan[0];
        assert!(
            matches!(&fix.kind,FixActionKind::SelectJava{major_version:21,java_path,..} if java_path==&good)
        );
        let result = f.apply(vec![fix.id.clone()]);
        assert!(result.refreshed_report.unwrap().can_launch);
        assert_eq!(f.db.get_setting("launch_java_path").unwrap(), Some(good));
    }

    #[test]
    fn missing_and_invalid_json_then_inherited_jar_libraries_and_assets() {
        let f = Fixture::new();
        let root = f.dir.path();
        let child = root.join("versions/custom");
        let base = root.join("versions/1.21");
        assert_eq!(f.version().issues[0].code, "version_json_missing");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("custom.json"), "{").unwrap();
        let invalid = f.version();
        assert!(!invalid.can_launch);
        assert_eq!(invalid.issues[0].code, "version_json_invalid");
        fs::write(child.join("custom.json"), r#"{"inheritsFrom":"1.21"}"#).unwrap();
        fs::create_dir_all(&base).unwrap();
        fs::write(
            base.join("1.21.json"),
            r#"{"id":"1.21","libraries":[{"name":"net.test:a:1"}],"assetIndex":{"id":"17"}}"#,
        )
        .unwrap();
        let report = f.version();
        assert!(report
            .issues
            .iter()
            .any(|i| i.code == "client_jar_missing" && i.severity == HealthSeverity::Blocking));
        assert!(report.issues.iter().any(|i| i.code == "libraries_missing"));
        assert!(report
            .issues
            .iter()
            .any(|i| i.code == "asset_index_missing" && i.severity == HealthSeverity::Warning));
        assert_eq!(report.fix_plan.len(), 1);
        assert!(!report.fix_plan[0].safe_auto_apply);
        fs::write(base.join("1.21.jar"), []).unwrap();
        fs::create_dir(root.join("libraries")).unwrap();
        fs::create_dir_all(root.join("assets/indexes")).unwrap();
        fs::write(root.join("assets/indexes/17.json"), "{}").unwrap();
        assert!(f.version().issues.is_empty());
    }

    #[test]
    fn drift_requires_explicit_selection_and_rechecks_after_sync() {
        let f = Fixture::new();
        let mods = f.dir.path().join("mods");
        f.db.set_setting("game_mods_dir", mods.to_str()).unwrap();
        f.add_mod("A", "a", vec![]);
        let report = f.check();
        assert_eq!(report.issues[0].code, "preset_out_of_sync");
        assert_eq!(report.warning_count, 1);
        assert!(matches!(
            report.fix_plan[0].kind,
            FixActionKind::SyncPreset { .. }
        ));
        assert!(f.apply(vec![]).applied_actions.is_empty());
        assert!(!mods.join("A.jar").exists());
        let result = f.apply(vec![report.fix_plan[0].id.clone()]);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.refreshed_report.unwrap().warning_count, 0);
        assert_eq!(fs::read(mods.join("A.jar")).unwrap(), b"A");
    }

    #[test]
    fn isolated_versions_check_and_sync_only_their_own_presets() -> AppResult<()> {
        let mut f = Fixture::new();
        let versions = f.dir.path().join("versions");
        let a = versions.join("A").join("mods");
        let b = versions.join("B").join("mods");
        fs::create_dir_all(&a)?;
        fs::create_dir_all(versions.join("B").join("saves"))?;
        let preset_a = f.preset.clone();
        let preset_b = f.db.clone_preset(&preset_a, "Health B")?.id;
        f.add_mod("Alpha", "alpha", vec![]);
        f.preset = preset_b.clone();
        f.add_mod("Beta", "beta", vec![]);
        // Legacy settings still point at A throughout both checks.
        f.db.set_setting("game_mods_dir", a.to_str())?;
        let check = |preset: Option<&str>, version: &str| {
            check_instance_health(&f.db, &f.storage, preset, Some(&f.root_id), Some(version))
        };
        for (version, dir, id) in [("A", &a, &preset_a), ("B", &b, &preset_b)] {
            let base = versions.join(version);
            fs::write(base.join(format!("{version}.json")), r#"{"id":"1.21"}"#)?;
            fs::write(base.join(format!("{version}.jar")), [])?;
            if version == "B" {
                assert!(check(None, version)?.preset_id.is_none());
            }
            f.db.set_preset_target_mods_dir(id, dir.to_str())?;
            f.db.set_active_preset_for_dir(dir, id)?;
            let report = check(None, version)?;
            assert_eq!(report.preset_id.as_ref(), Some(id));
            let targets_dir = |action: &FixAction| {
                matches!(&action.kind, FixActionKind::SyncPreset { preset_id, game_mods_dir }
                    if preset_id == id && paths_equal(Path::new(game_mods_dir), dir))
            };
            let bound = check_instance_health(&f.db, &f.storage, Some(id), None, None)?;
            assert!(bound.fix_plan.iter().any(targets_dir));
            let sync = report
                .fix_plan
                .iter()
                .find(|action| targets_dir(action))
                .unwrap();
            let result = apply_health_fix_plan(
                &f.db,
                &f.storage,
                &RunningGameRegistry::default(),
                ApplyFixPlanRequest {
                    preset_id: None,
                    game_root_id: Some(f.root_id.clone()),
                    version_id: Some(version.into()),
                    action_ids: vec![sync.id.clone()],
                },
            )?;
            assert!(result.errors.is_empty(), "{:?}", result.errors);
            assert_eq!(result.applied_actions, std::slice::from_ref(&sync.id));
            let refreshed = result.refreshed_report.unwrap();
            assert!(!refreshed
                .issues
                .iter()
                .any(|i| i.code == "preset_out_of_sync"));
        }
        assert_eq!(fs::read(a.join("Alpha.jar"))?, b"Alpha");
        assert_eq!(fs::read(b.join("Beta.jar"))?, b"Beta");
        assert!(!a.join("Beta.jar").exists() && !b.join("Alpha.jar").exists());
        assert!(f.db.is_preset_active_in_dir(&preset_a, &a)?);
        assert!(f.db.is_preset_active_in_dir(&preset_b, &b)?);
        assert_eq!(
            f.db.get_setting("active_preset_id")?,
            Some(preset_a.clone())
        );
        // Explicitly checking A against B must preview B without changing either directory.
        assert!(check(Some(&preset_a), "B")?.fix_plan.iter().any(|action| {
            matches!(&action.kind, FixActionKind::SyncPreset { game_mods_dir, .. }
                if paths_equal(Path::new(game_mods_dir), &b))
        }));
        Ok(())
    }

    #[test]
    fn version_conflict_preserves_the_shared_provider() {
        let f = Fixture::new();
        let dependent = f.add_mod(
            "Dependent",
            "dependent",
            vec![ModDependency {
                mod_id: "api".into(),
                version_range: ">=2.0".into(),
                mandatory: true,
                kind: "depends".into(),
                loader: None,
            }],
        );
        let provider = f.add_mod("API", "api", vec![]);
        let report = f.check();
        assert!(!report.can_launch);
        assert_eq!(report.issues[0].code, "version_conflict");
        assert!(
            matches!(&report.fix_plan[0].kind, FixActionKind::DisableMods {mod_hashes,..}
            if mod_hashes == std::slice::from_ref(&dependent))
        );
        let result = f.apply(vec![report.fix_plan[0].id.clone()]);
        assert!(result.refreshed_report.unwrap().can_launch);
        assert!(f
            .db
            .get_preset_mods(&f.preset)
            .unwrap()
            .iter()
            .any(|m| m.enabled && m.mod_hash == provider));
    }

    #[test]
    fn changed_sync_preview_and_running_game_prevent_writes() {
        use std::sync::{Arc, Mutex};
        let f = Fixture::new();
        let mods = f.dir.path().join("mods");
        f.db.set_setting("game_mods_dir", mods.to_str()).unwrap();
        f.add_mod("A", "a", vec![]);
        let initial = f.check().fix_plan.remove(0).id;
        f.add_mod("B", "b", vec![]);
        assert_eq!(f.apply(vec![initial.clone()]).skipped_actions, [initial]);

        let running = RunningGameRegistry::default();
        // Registry membership is the guard's source of truth. Reap the test child immediately.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        child.wait().unwrap();
        let path = f.dir.path().to_string_lossy().into_owned();
        running.insert(
            crate::models::RunningGameInfo {
                instance_id: "active".into(),
                version_id: "1.21".into(),
                root_path: path.clone(),
                game_dir: path,
                pid: child.id(),
                player_name: String::new(),
                account_type: String::new(),
                java_path: String::new(),
                started_at: String::new(),
            },
            Arc::new(Mutex::new(child)),
        );
        let result = apply_health_fix_plan(
            &f.db,
            &f.storage,
            &running,
            ApplyFixPlanRequest {
                preset_id: None,
                game_root_id: None,
                version_id: None,
                action_ids: vec![f.check().fix_plan.remove(0).id],
            },
        )
        .unwrap();
        assert!(result.applied_actions.is_empty());
        assert_eq!(result.errors.len(), 1);
        assert!(!mods.exists());
    }

    #[test]
    fn version_java_override_and_invalid_metadata() {
        let f = Fixture::new();
        let child = f.dir.path().join("versions/custom");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("custom.jar"), []).unwrap();
        fs::write(
            child.join("custom.json"),
            r#"{"id":"1.21","javaVersion":{"majorVersion":99}}"#,
        )
        .unwrap();
        let report = f.version();
        assert_eq!(report.blocking_count, 1);
        assert_eq!(report.issues[0].code, "java_incompatible");
        assert!(matches!(
            report.fix_plan[0].kind,
            FixActionKind::InstallJava { .. }
        ));
        assert!(!report.fix_plan[0].safe_auto_apply);
        for doc in [
            r#"{"inheritsFrom":"custom"}"#,
            r#"{"assetIndex":{"id":"../outside"}}"#,
            "null",
        ] {
            fs::write(child.join("custom.json"), doc).unwrap();
            let report = f.version();
            assert!(!report.can_launch);
            assert_eq!(report.issues[0].code, "version_json_invalid");
        }
    }

    #[test]
    fn valid_newer_java_is_only_a_suggestion_and_invalid_path_blocks() {
        let f = Fixture::new();
        let good = java(&f.dir.path().join("default"), 21);
        env_detector::store_default_java_path(&f.db, f.storage.data_dir(), Some(&good)).unwrap();
        f.db.set_setting(
            "launch_java_path",
            Some(&java(&f.dir.path().join("later"), 25)),
        )
        .unwrap();
        let report = f.check();
        assert!(report.can_launch);
        assert_eq!(report.suggestion_count, 1);
        assert_eq!(report.issues[0].code, "java_non_optimal");
        f.db.set_setting("launch_java_path", Some("missing.exe"))
            .unwrap();
        let report = f.check();
        assert!(!report.can_launch);
        assert_eq!(report.issues[0].code, "java_missing");
        assert!(matches!(
            report.fix_plan[0].kind,
            FixActionKind::SelectJava { .. }
        ));
    }

    #[test]
    fn corrupted_cas_blob_blocks_without_mutating_disk() {
        let f = Fixture::new();
        let hash = f.add_mod("Tampered", "tampered", vec![]);
        let raw_path = f
            .storage
            .data_dir()
            .join(format!("vault/blobs/{}/{hash}.jar", &hash[..2]));
        fs::write(&raw_path, b"corrupted-bytes").unwrap();
        let report = f.check();
        assert!(!report.can_launch);
        assert_eq!(report.blocking_count, 1);
        assert_eq!(report.issues[0].code, "corrupted_cas_blob");
        assert_eq!(report.issues[0].affected_mod_hashes, vec![hash]);
        // Strictly read-only: must not quarantine or move the corrupted blob.
        assert!(raw_path.is_file());
        assert_eq!(fs::read(&raw_path).unwrap(), b"corrupted-bytes");
        assert!(!f.storage.data_dir().join("vault/corrupted").exists());
    }

    #[test]
    fn empty_preset_id_runs_version_only_check_without_active_preset() {
        let f = Fixture::new();
        // Create a blocking missing-blob issue in the active preset
        let hash = f.add_mod("BrokenMod", "broken_mod", vec![]);
        fs::remove_file(f.storage.blob_path(&hash).unwrap()).unwrap();

        // Create a healthy standalone version inside Fixture's registered game root
        let root_path = f.dir.path();
        let ver_dir = root_path.join("versions/1.20.4");
        fs::create_dir_all(&ver_dir).unwrap();
        fs::create_dir_all(root_path.join("libraries")).unwrap();
        fs::write(
            ver_dir.join("1.20.4.json"),
            r#"{"id":"1.20.4","javaVersion":{"majorVersion":21},"libraries":[]}"#,
        )
        .unwrap();
        fs::write(ver_dir.join("1.20.4.jar"), b"jar").unwrap();

        // This shared version can inherit the legacy preset only for the matching directory.
        f.db.set_setting("game_mods_dir", root_path.join("mods").to_str())
            .unwrap();
        let with_active =
            check_instance_health(&f.db, &f.storage, None, Some(&f.root_id), Some("1.20.4"))
                .unwrap();
        assert_eq!(with_active.preset_id.as_deref(), Some(f.preset.as_str()));
        assert!(!with_active.can_launch);

        // Explicit `Some("")` checks only the version + Java, ignoring the unrelated active preset
        let version_only = check_instance_health(
            &f.db,
            &f.storage,
            Some(""),
            Some(&f.root_id),
            Some("1.20.4"),
        )
        .unwrap();
        assert!(version_only.preset_id.is_none());
        assert!(version_only.can_launch);
        assert_eq!(version_only.blocking_count, 0);
    }
}
