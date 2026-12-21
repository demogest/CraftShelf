use super::args::{build_for_arch, quote_java_argfile_token, write_classpath_jar};
use super::auth::redact_game_line;
use super::process::{
    classify_game_exit, cleanup_stale_launch_argfiles, create_launch_argfile, LaunchArgFile,
    LAUNCH_ARGFILE_FALLBACK_CLEANUP_DELAY, STALE_ARGFILE_MAX_AGE,
};
use super::profile::record_clean_launch_history;
use super::resources::{ensure_download, extract_natives_jar};
use super::rules::{arch_bits, merge_for_arch, rules_for_arch};
use super::versions::resolve_versions;
use super::{
    detect_missing_forge_processor, ensure_injector, ensure_yggdrasil_session, load_launch_profile,
    offline_player_uuid, pick_best_java, prepare_resources, run_forge_installer_headless,
    LaunchAuthContext, RunningGameRegistry,
};
use crate::core::ms_auth;
use crate::core::task_manager::TaskHandle;
use crate::core::version_installer::{DownloadContext, StagingDir, TempFile};
use crate::core::version_scanner::{self, safe_join_under, version_dir};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    GameExitEvent, GameLogEvent, LaunchGameRequest, ProgressEvent, RunningGameInfo,
};
use chrono::Utc;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

#[cfg(target_os = "windows")]
use super::process::CREATE_NO_WINDOW;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

pub(crate) async fn launch_game(
    app: AppHandle,
    db: &Database,
    storage: &crate::core::storage::CasStorage,
    registry: Arc<RunningGameRegistry>,
    req: LaunchGameRequest,
    ctx: &DownloadContext,
    task: &Arc<TaskHandle>,
) -> AppResult<RunningGameInfo> {
    if req.root_path.trim().is_empty() {
        return Err(AppError::InvalidInput("游戏根目录不能为空".into()));
    }
    let root = std::path::absolute(req.root_path.trim())?;
    let ver_id = req.version_id.trim().to_string();
    let ver_dir = version_dir(&root, &ver_id)?;
    let json_path = safe_join_under(&ver_dir, &format!("{ver_id}.json"))?;
    if !json_path.is_file() {
        return Err(AppError::NotFound(format!(
            "未找到版本配置文件：{}",
            json_path.display()
        )));
    }

    let emit_prog = |current: usize, total: usize, label: String| {
        task.set_progress(current, total, label, None, None, None);
    };

    emit_prog(1, 5, format!("正在准备启动 {ver_id}..."));

    // 1. Resolve version isolation
    let isolated_mods = ver_dir.join("mods");
    let is_isolated = isolated_mods.is_dir()
        || ver_dir.join("saves").is_dir()
        || ver_dir.join("PCL").join("Setup.ini").is_file();
    let game_dir = if is_isolated {
        ver_dir.clone()
    } else {
        root.clone()
    };
    // 2. Load & merge version JSON (resolving inheritsFrom if needed)
    let raw_child = fs::read_to_string(&json_path)?;
    let child_doc: Value = serde_json::from_str(&raw_child)?;
    let mirror = db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    ctx.checkpoint().await?;
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT_LAUNCHER)?;

    let docs = resolve_versions(ctx, &client, &root, &ver_id, child_doc, &mirror).await?;
    ctx.checkpoint().await?;

    // 3. Pick best compatible Java, resolve active account & launch profile settings
    let saved_profile = load_launch_profile(db);
    let _ = db.ensure_default_offline_account();
    let resolved_account = if let Some(aid) = req
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(
            db.get_account_record(aid)?
                .ok_or_else(|| AppError::NotFound(format!("所选账号不存在: {aid}")))?,
        )
    } else {
        db.get_active_account()?
    };

    let (auth_ctx, active_account_id) = match resolved_account {
        Some(acc) if acc.account_type == "yggdrasil" => {
            emit_prog(1, 5, "正在检查 authlib-injector…".into());
            let installed = ensure_injector(ctx, db, storage).await?;
            emit_prog(1, 5, "正在验证外置登录凭证…".into());
            let updated = ensure_yggdrasil_session(db, storage, &acc.id).await?;
            let auth = LaunchAuthContext::yggdrasil(&updated, Path::new(&installed.jar_path))?;
            (auth, Some(updated.id))
        }
        Some(acc) if acc.account_type == "microsoft" => {
            emit_prog(
                1,
                5,
                format!("正在验证/刷新微软正版凭证 ({})...", acc.username),
            );
            let (_updated_rec, session) =
                ms_auth::ensure_valid_mc_session(db, storage, &acc.id, false).await?;
            let client_id = ms_auth::resolve_client_id(db).unwrap_or_else(|_| "0".to_string());
            (
                LaunchAuthContext::microsoft(
                    session.username,
                    session.uuid_hex,
                    session.access_token,
                    session.xuid,
                    client_id,
                ),
                Some(acc.id),
            )
        }
        Some(acc) => {
            let effective_name = req
                .player_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&acc.username)
                .to_string();
            let uuid = offline_player_uuid(&effective_name);
            (
                LaunchAuthContext::offline(effective_name, uuid),
                Some(acc.id),
            )
        }
        None => {
            let effective_name = req
                .player_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&saved_profile.player_name)
                .to_string();
            let uuid = offline_player_uuid(&effective_name);
            (LaunchAuthContext::offline(effective_name, uuid), None)
        }
    };
    ctx.checkpoint().await?;
    let player_name = auth_ctx.player_name.clone();
    let max_memory_mb = req
        .max_memory_mb
        .unwrap_or(saved_profile.max_memory_mb)
        .clamp(512, 65536);
    let min_memory_mb = saved_profile.min_memory_mb.clamp(256, max_memory_mb);
    let window_width = req.window_width.unwrap_or(saved_profile.window_width);
    let window_height = req.window_height.unwrap_or(saved_profile.window_height);
    let extra_jvm_args = req
        .extra_jvm_args
        .unwrap_or_else(|| saved_profile.extra_jvm_args.clone());

    let base = docs
        .first()
        .ok_or_else(|| AppError::Other("缺少版本配置".into()))?;
    let mc_ver = version_scanner::infer_mc_version(base, &ver_id);
    let explicit_java = req
        .java_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .or(saved_profile.java_path.as_deref());
    let requirement = docs
        .iter()
        .rev()
        .find(|d| d["javaVersion"]["majorVersion"].is_u64())
        .unwrap_or(base);
    let java = pick_best_java(db, storage.data_dir(), &mc_ver, explicit_java, requirement)?;
    let java_exe = java.path;
    let arch = &java.arch;
    if arch_bits(arch) == "32" && max_memory_mb > 1536 {
        return Err(AppError::InvalidInput(
            "32 位 Java 请将内存上限设为 1536 MB 或更低，或选择 64 位 Java".into(),
        ));
    }
    let mut doc = base.clone();
    for child in docs.iter().skip(1) {
        doc = merge_for_arch(&doc, child, arch);
    }
    if let Some(libs) = doc.get_mut("libraries").and_then(Value::as_array_mut) {
        libs.retain(|lib| rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch));
    }

    // 4. Auto-complete Forge/NeoForge installer processors if patched jars are not generated yet
    if let Some((lk, lv, detected_mc)) = detect_missing_forge_processor(&doc, &root)? {
        let effective_mc = if detected_mc.is_empty() {
            mc_ver.clone()
        } else {
            detected_mc
        };
        emit_prog(
            20,
            100,
            format!("首次初始化 {lk} {lv} (适配 MC {effective_mc}) 补丁库..."),
        );
        let app_patch = task.clone();
        run_forge_installer_headless(
            ctx,
            &java_exe,
            &root,
            &lk,
            &lv,
            &effective_mc,
            &mirror,
            Some(&ver_id),
            None,
            move |pct, label, detail| {
                let mapped = 20 + (pct.saturating_mul(35) / 100).min(35);
                app_patch.emit_progress_event(
                    ProgressEvent::new("launch-game", mapped, 100, label).with_detail(detail),
                );
            },
        )
        .await?;
        if detect_missing_forge_processor(&doc, &root)?.is_some() {
            return Err(AppError::Other(format!("{lk} 安装器未生成所需客户端补丁")));
        }
    }

    // Use the most specific explicit jar, falling back to the parent on inherited versions.
    let jar_id = doc["jar"].as_str().unwrap_or(&ver_id);
    let client_jar = safe_join_under(&version_dir(&root, jar_id)?, &format!("{jar_id}.jar"))?;
    ensure_download(
        ctx,
        &client,
        &mirror,
        &client_jar,
        &doc["downloads"]["client"],
    )
    .await?;

    let (mut classpath_entries, native_jars_to_extract) =
        prepare_resources(ctx, &client, &root, &doc, &mirror, arch, emit_prog).await?;
    let native_base = safe_join_under(&ver_dir, &format!("natives/{arch}"))?;
    fs::create_dir_all(&native_base)?;
    let native_stage = StagingDir::create(&native_base)?;
    let natives_dir = native_stage.0.clone();
    for njar in native_jars_to_extract {
        ctx.checkpoint().await?;
        extract_natives_jar(&njar, &natives_dir)?;
    }

    // 8. Assemble Classpath + Arguments
    let main_class_preview = doc.get("mainClass").and_then(|v| v.as_str()).unwrap_or("");
    let is_bootstrap_launcher = main_class_preview.contains("bootstraplauncher");
    if client_jar.is_file() && !is_bootstrap_launcher {
        classpath_entries.push(client_jar.clone());
    }
    let cp_sep = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };
    if let Some(missing) = classpath_entries.iter().find(|p| !p.is_file()) {
        return Err(AppError::NotFound(format!(
            "运行库文件缺失：{}",
            missing.display()
        )));
    }
    let classpath_str = classpath_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(cp_sep);

    let (main_class, mut args) = build_for_arch(
        &doc,
        &root,
        &ver_dir,
        &ver_id,
        &game_dir,
        &natives_dir,
        &classpath_str,
        &auth_ctx,
        max_memory_mb,
        min_memory_mb,
        window_width,
        window_height,
        &extra_jvm_args,
        arch,
    )?;

    emit_prog(5, 5, format!("正在拉起 Minecraft {ver_id}..."));

    let instance_id = Uuid::new_v4().to_string();
    let mut cmd = Command::new(&java_exe);
    cmd.current_dir(&game_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Always clean up stale launch argfiles from previous abnormal exits on every launch.
    let args_dir = std::env::temp_dir().join("craftshelf-launch");
    let active_ids: HashSet<String> = registry.list().into_iter().map(|g| g.instance_id).collect();
    cleanup_stale_launch_argfiles(&args_dir, &active_ids, STALE_ARGFILE_MAX_AGE);

    let mut classpath_jar_file: Option<TempFile> = None;
    let mut argfile_guard: Option<LaunchArgFile> = None;
    let total: usize = args.iter().map(|a| a.encode_utf16().count() + 3).sum();
    if cfg!(windows) && total > 20_000 {
        if java.major_version >= 9 {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&args_dir)?;
            }
            #[cfg(not(unix))]
            {
                fs::create_dir_all(&args_dir)?;
            }
            let argfile_path =
                safe_join_under(&args_dir, &format!(".craftshelf-{instance_id}.args"))?;
            let content = args
                .iter()
                .map(|s| quote_java_argfile_token(s))
                .collect::<Vec<_>>()
                .join("\n");
            let temp = create_launch_argfile(&argfile_path, content.as_bytes())?;
            cmd.arg(format!("@{}", temp.path.display()));
            argfile_guard = Some(temp);
        } else {
            let temp = TempFile(safe_join_under(
                &ver_dir,
                &format!(".craftshelf-{instance_id}.jar"),
            )?);
            write_classpath_jar(&temp.0, &classpath_entries)?;
            for i in 1..args.len() {
                if matches!(args[i - 1].as_str(), "-cp" | "-classpath") && args[i] == classpath_str
                {
                    args[i] = temp.0.to_string_lossy().into_owned();
                }
            }
            cmd.args(&args);
            classpath_jar_file = Some(temp);
        }
    } else {
        cmd.args(&args);
    }

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    ctx.begin_commit().await?;
    // Apply the preset only after all launch inputs and downloads are ready.
    let mods_dir = safe_join_under(&game_dir, "mods")?;
    fs::create_dir_all(&mods_dir)?;
    if let Some(pid) = req.sync_preset_id.as_deref() {
        let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
        crate::core::sync_engine::apply_preset(db, storage, pid, &mods_dir, &cfg.disabled_mode)?;
        db.set_setting("game_mods_dir", Some(&mods_dir.to_string_lossy()))?;
        db.set_setting("active_preset_id", Some(pid))?;
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Other(format!("拉起 Java 进程失败 ({java_exe}): {e}")))?;

    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    if let Some(ref aid) = active_account_id {
        let _ = db.touch_account_last_used(aid);
    }

    let info = RunningGameInfo {
        instance_id: instance_id.clone(),
        version_id: ver_id.clone(),
        root_path: root.to_string_lossy().to_string(),
        pid,
        player_name: player_name.clone(),
        account_type: auth_ctx.account_type.clone(),
        java_path: java_exe.clone(),
        game_dir: game_dir.to_string_lossy().to_string(),
        started_at: Utc::now().to_rfc3339(),
    };

    let child_arc = Arc::new(Mutex::new(child));
    registry.insert(info.clone(), child_arc.clone());

    let account_mode_label = match auth_ctx.account_type.as_str() {
        "microsoft" => "微软正版",
        "yggdrasil" => "外置登录",
        _ => "离线模式",
    };
    let _ = app.emit(
        "game-log",
        GameLogEvent {
            instance_id: instance_id.clone(),
            version_id: ver_id.clone(),
            stream: "system".to_string(),
            line: format!(
                "[CraftShelf] 启动 {ver_id} (PID {pid}) · 玩家: {player_name} ({account_mode_label}) · 内存: {max_memory_mb}MB · 主类: {main_class} · 目录: {}",
                game_dir.display()
            ),
        },
    );

    // Clean up Java 9+ @argfile on process exit, with a generous fallback delay so OpenJDK
    // finishes parsing @argfile even if startup prints JDK_JAVA_OPTIONS / stderr lines early.
    let argfile_notify_tx = if let Some(guard) = argfile_guard.take() {
        let (tx, rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _ = rx.recv_timeout(LAUNCH_ARGFILE_FALLBACK_CLEANUP_DELAY);
            drop(guard);
        });
        Some(tx)
    } else {
        None
    };

    let log_token = if auth_ctx.account_type == "offline" {
        String::new()
    } else {
        auth_ctx.access_token
    };
    // Stream stdout
    if let Some(out) = stdout {
        let token = log_token.clone();
        let app_c = app.clone();
        let iid = instance_id.clone();
        let vid = ver_id.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(out);
            for bytes in reader.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&bytes);
                let _ = app_c.emit(
                    "game-log",
                    GameLogEvent {
                        instance_id: iid.clone(),
                        version_id: vid.clone(),
                        stream: "stdout".to_string(),
                        line: redact_game_line(line.trim_end_matches('\r'), &token),
                    },
                );
            }
        });
    }

    // Stream stderr
    if let Some(err) = stderr {
        let token = log_token;
        let app_c = app.clone();
        let iid = instance_id.clone();
        let vid = ver_id.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(err);
            for bytes in reader.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&bytes);
                let _ = app_c.emit(
                    "game-log",
                    GameLogEvent {
                        instance_id: iid.clone(),
                        version_id: vid.clone(),
                        stream: "stderr".to_string(),
                        line: redact_game_line(line.trim_end_matches('\r'), &token),
                    },
                );
            }
        });
    }

    // Monitor process exit
    {
        let app_c = app.clone();
        let reg_c = registry.clone();
        let iid = instance_id.clone();
        let vid = ver_id.clone();
        let launched_game_dir = game_dir.clone();
        std::thread::spawn(move || {
            let result = loop {
                std::thread::sleep(Duration::from_millis(500));
                let status = child_arc
                    .lock()
                    .map_err(|_| "游戏进程锁异常".to_string())
                    .and_then(|mut c| c.try_wait().map_err(|e| e.to_string()));
                match status {
                    Ok(None) => continue,
                    Ok(Some(st)) => break Ok(st.code()),
                    Err(e) => break Err(e),
                }
            };
            let user_stopped = reg_c.remove_and_check_stopped(&iid);
            if let Some(tx) = argfile_notify_tx {
                let _ = tx.send(());
            }
            drop(classpath_jar_file);
            drop(native_stage);
            let (exit_code, crashed, msg) = classify_game_exit(&vid, &result, user_stopped);
            if !crashed && exit_code == Some(0) {
                record_clean_launch_history(&app_c, &launched_game_dir, &vid);
            }
            let _ = app_c.emit(
                "game-exit",
                GameExitEvent {
                    instance_id: iid,
                    version_id: vid,
                    exit_code,
                    crashed,
                    message: msg,
                },
            );
        });
    }

    Ok(info)
}
