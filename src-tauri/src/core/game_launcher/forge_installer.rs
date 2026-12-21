use super::forge_workspace::prepare_forge_installer_workspace;
use super::{maven_name_to_rel_path, validate_metadata_paths, ForgeInstallerProgressTracker};
use crate::core::version_installer::{
    self as installer, verified, DownloadContext, StagingDir, TempFile,
};
use crate::core::version_scanner::{self, safe_join_under, validate_version_id};
use crate::error::{AppError, AppResult};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use uuid::Uuid;
use zip::ZipArchive;

#[cfg(target_os = "windows")]
use super::process::CREATE_NO_WINDOW;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

/// Detect whether this Forge/NeoForge version needs its official installer processors run
/// (e.g. missing patched Minecraft client jar / srg jar in `libraries/`).
pub(crate) fn detect_missing_forge_processor(
    doc: &Value,
    root: &Path,
) -> AppResult<Option<(String, String, String)>> {
    let libs_dir = safe_join_under(root, "libraries")?;
    let libs = doc["libraries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();

    let mut loader_kind: Option<String> = None;
    let mut loader_ver: Option<String> = None;
    let mut mc_ver: Option<String> = None;

    if let Some(patches) = doc.get("patches").and_then(|p| p.as_array()) {
        for p in patches {
            let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let pv = p.get("version").and_then(|v| v.as_str()).unwrap_or("");
            match pid {
                "game" if !pv.is_empty() => mc_ver = Some(pv.to_string()),
                "neoforge" | "forge" if !pv.is_empty() && pv != "local" => {
                    loader_kind = Some(pid.to_string());
                    loader_ver = Some(pv.to_string());
                }
                _ => {}
            }
        }
    }

    if loader_kind.is_none() {
        for lib in libs {
            let name = lib.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let parts: Vec<&str> = name.split(':').collect();
            if parts.len() >= 3 {
                if parts[0] == "net.neoforged" && parts[1] == "neoforge" {
                    loader_kind = Some("neoforge".to_string());
                    loader_ver = Some(parts[2].to_string());
                } else if parts[0] == "net.minecraftforge"
                    && matches!(parts[1], "forge" | "fmlloader")
                {
                    loader_kind = Some("forge".to_string());
                    let v = parts[2];
                    if let Some((mc, fv)) = v.split_once('-') {
                        mc_ver.get_or_insert_with(|| mc.to_string());
                        loader_ver = Some(fv.to_string());
                    } else {
                        loader_ver = Some(v.to_string());
                    }
                }
            }
        }
    }

    let (Some(lk), Some(lv)) = (loader_kind, loader_ver) else {
        return Ok(None);
    };
    validate_version_id(&lv)?;
    let mc = mc_ver
        .or_else(|| doc["inheritsFrom"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let patch = doc["patches"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["id"] == lk))
        .unwrap_or(&Value::Null);
    let mut outputs = Vec::new();
    for output in patch["processorOutputs"].as_array().into_iter().flatten() {
        let rel = output
            .as_str()
            .ok_or_else(|| AppError::InvalidInput("无效的补丁输出路径".into()))?;
        outputs.push(rel.to_owned());
    }
    let mut patched = patch["hasPatchedOutput"] == true
        || outputs
            .iter()
            .any(|p| p.ends_with("-client.jar") || p.contains("minecraft-client-patched"));
    for lib in libs {
        let name = lib["name"].as_str().unwrap_or("");
        let artifact = &lib["downloads"]["artifact"];
        let client_jar = name.starts_with("net.neoforged:minecraft-client-patched:")
            || ((name.starts_with("net.neoforged:neoforge:")
                || name.starts_with("net.minecraftforge:forge:"))
                && name.ends_with(":client"));
        patched |= client_jar;
        if client_jar || name.starts_with("net.minecraft:client:") || artifact["url"] == "" {
            let rel = artifact["path"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| maven_name_to_rel_path(name).map(|m| m.0))
                .ok_or_else(|| AppError::InvalidInput(format!("非法补丁库：{name}")))?;
            if !verified(&safe_join_under(&libs_dir, &rel)?, artifact)? {
                return Ok(Some((lk, lv, mc)));
            }
        }
    }
    // Profiles predating processor metadata often list only the universal jar.
    if !patched && lk == "neoforge" {
        outputs.push(format!(
            "net/neoforged/neoforge/{lv}/neoforge-{lv}-client.jar"
        ));
    } else if !patched
        && lk == "forge"
        && (patch["processors"] == true
            || lv
                .split('.')
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|major| major >= 26))
    {
        let mc = if mc.is_empty() {
            version_scanner::infer_mc_version(doc, "")
        } else {
            mc.clone()
        };
        validate_version_id(&mc)?;
        outputs.push(format!(
            "net/minecraftforge/forge/{mc}-{lv}/forge-{mc}-{lv}-client.jar"
        ));
    }
    for rel in outputs {
        let path = safe_join_under(&libs_dir, &rel)?;
        if !verified(&path, &Value::Null)? {
            return Ok(Some((lk, lv, mc)));
        }
    }
    Ok(None)
}

fn parse_http_proxy_host_port(raw: &str) -> Option<(String, u16)> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.trim();
    if host.is_empty() {
        return None;
    }
    let port = url.port_or_known_default()?;
    if port == 0 {
        return None;
    }
    Some((host.to_string(), port))
}

fn push_jvm_http_proxy_args(args: &mut Vec<String>, http: (&str, u16), https: (&str, u16)) {
    args.push(format!("-Dhttp.proxyHost={}", http.0));
    args.push(format!("-Dhttp.proxyPort={}", http.1));
    args.push(format!("-Dhttps.proxyHost={}", https.0));
    args.push(format!("-Dhttps.proxyPort={}", https.1));
    args.push("-Dhttp.nonProxyHosts=localhost|127.0.0.1".to_string());
}

pub(super) fn build_jvm_proxy_args_with_system(
    policy: &crate::core::download_scheduler::DownloadPolicy,
    system_proxy: Option<(String, String)>,
) -> Vec<String> {
    use crate::core::download_scheduler::ProxyMode;
    match policy.proxy_mode {
        ProxyMode::Direct => Vec::new(),
        ProxyMode::System => {
            let mut args = vec!["-Djava.net.useSystemProxies=true".to_string()];
            if let Some((server, _rules)) =
                system_proxy.filter(|(_, rules)| !rules.split(';').any(|r| r.trim() == "*"))
            {
                let http_proxy = crate::core::marketplace::proxy_for(&server, "http")
                    .and_then(|u| parse_http_proxy_host_port(&u));
                let https_proxy = crate::core::marketplace::proxy_for(&server, "https")
                    .and_then(|u| parse_http_proxy_host_port(&u));
                let eff_http = http_proxy.clone().or_else(|| https_proxy.clone());
                let eff_https = https_proxy.or(http_proxy);
                if let (Some((h_host, h_port)), Some((s_host, s_port))) = (eff_http, eff_https) {
                    push_jvm_http_proxy_args(&mut args, (&h_host, h_port), (&s_host, s_port));
                }
            }
            args
        }
        ProxyMode::Custom => {
            let mut args = Vec::new();
            if let Some((host, port)) = policy
                .custom_proxy_url
                .as_deref()
                .and_then(parse_http_proxy_host_port)
            {
                push_jvm_http_proxy_args(&mut args, (&host, port), (&host, port));
            }
            args
        }
    }
}

pub(super) fn build_jvm_proxy_args(
    policy: &crate::core::download_scheduler::DownloadPolicy,
) -> Vec<String> {
    build_jvm_proxy_args_with_system(policy, crate::core::marketplace::proxy_settings())
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_forge_installer_headless<F>(
    ctx: &DownloadContext,
    java_exe: &str,
    root: &Path,
    loader_kind: &str,
    loader_ver: &str,
    mc_ver: &str,
    mirror: &str,
    keep_version_id: Option<&str>,
    existing_installer: Option<&Path>,
    on_progress: F,
) -> AppResult<()>
where
    F: Fn(usize, String, Option<String>) + Send + Sync + 'static,
{
    validate_version_id(loader_ver)?;
    validate_version_id(mc_ver)?;
    if !matches!(loader_kind, "forge" | "neoforge") {
        return Err(AppError::InvalidInput("不支持的加载器".into()));
    }
    ctx.checkpoint().await?;
    let on_progress = Arc::new(on_progress);
    let libs = safe_join_under(root, "libraries")?;
    // The official installer may overwrite an existing version of the same name.
    // Give it an isolated game root and import only regular library files.
    let stage = StagingDir::create(root)?;
    let work = std::path::absolute(&stage.0)?;
    fs::write(work.join("launcher_profiles.json"), r#"{"profiles":{}}"#)?;
    let jar = work.join("installer.jar");

    if let Some(src_installer) = existing_installer.filter(|p| p.is_file()) {
        on_progress(
            5,
            format!("已复用本地 {loader_kind} {loader_ver} 安装包，正在准备补丁环境..."),
            None,
        );
        fs::copy(src_installer, &jar)?;
    } else {
        on_progress(
            2,
            format!("正在下载 {loader_kind} {loader_ver} 补丁安装包..."),
            None,
        );
        let prog_dl = on_progress.clone();
        installer::download_verified_installer(
            ctx,
            root,
            loader_kind,
            mc_ver,
            loader_ver,
            mirror,
            &jar,
            "forge-installer",
            &format!("正在下载 {loader_kind} {loader_ver} 补丁安装包"),
            &move |evt| {
                let dl_pct = if evt.total > 0 {
                    (evt.current.saturating_mul(3) / evt.total).min(3)
                } else {
                    2
                };
                prog_dl(2 + dl_pct, evt.label, evt.detail);
            },
        )
        .await?;
    }
    ctx.checkpoint().await?;

    let (ip, profile) = installer::validate_downloaded_installer(&jar)?;
    if !ip.get("processors").is_some_and(Value::is_array) {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少 processors 处理器配置".into(),
        ));
    }
    installer::validate_installer_matches_target(
        &ip,
        &profile,
        loader_kind,
        mc_ver,
        Some(loader_ver),
    )?;
    validate_metadata_paths(root, &profile)?;
    validate_metadata_paths(root, &ip)?;
    let bundled = installer::bundled_artifacts(&ZipArchive::new(File::open(&jar)?)?, &libs, &ip)?;
    let outputs = installer::processor_outputs(&ip)?;
    let (expected_libs, mut expected_processors) =
        ForgeInstallerProgressTracker::count_installer_work(&ip, &profile);

    if prepare_forge_installer_workspace(
        ctx,
        root,
        &libs,
        &work,
        &jar,
        &ip,
        &profile,
        &bundled,
        &outputs,
        mc_ver,
        mirror,
        keep_version_id,
        &on_progress,
    )
    .await?
    {
        expected_processors = expected_processors.saturating_sub(1).max(1);
    }

    let jvm_proxy_args = build_jvm_proxy_args(&ctx.scheduler.policy());

    let java = java_exe.to_owned();
    let loader_kind_owned = loader_kind.to_owned();
    let loader_ver_owned = loader_ver.to_owned();
    let cancel_bg = ctx.cancel.clone();
    let pause_bg = ctx.pause.clone();
    ctx.checkpoint().await?;
    let prog_bg = on_progress.clone();

    tauri::async_runtime::spawn_blocking(move || -> AppResult<()> {
        let _stage = stage;
        let checkpoint = || -> AppResult<()> {
            while pause_bg.as_ref().is_some_and(|p| p.load(Ordering::Acquire))
                && !cancel_bg.load(Ordering::Acquire)
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            if cancel_bg.load(Ordering::Acquire) {
                return Err(AppError::Cancelled("已取消加载器安装".into()));
            }
            Ok(())
        };
        let log_path = work.join("install.log");
        let mut log_file = File::create_new(&log_path)?;

        let mut tracker = ForgeInstallerProgressTracker::new(
            &loader_kind_owned,
            &loader_ver_owned,
            expected_libs,
            expected_processors,
        );
        prog_bg(
            10,
            format!("正在启动 {loader_kind_owned} {loader_ver_owned} 补丁安装器..."),
            Some(format!(
                "待处理依赖约 {expected_libs} 项，补丁处理器 {expected_processors} 项"
            )),
        );

        let mut cmd = Command::new(java);
        cmd.current_dir(&work);
        for arg in &jvm_proxy_args {
            cmd.arg(arg);
        }
        cmd.arg("-jar")
            .arg(&jar)
            .arg("--installClient")
            .arg(&work)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        checkpoint()?;
        let mut child = cmd.spawn()?;

        let (tx, rx) = mpsc::channel::<String>();
        let stdout_handle = child.stdout.take().map(|out| {
            let tx_c = tx.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    if tx_c.send(line).is_err() {
                        break;
                    }
                }
            })
        });
        let stderr_handle = child.stderr.take().map(|err| {
            let tx_c = tx.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    if tx_c.send(line).is_err() {
                        break;
                    }
                }
            })
        });
        drop(tx);

        let start = Instant::now();
        let mut last_emit = Instant::now();
        let mut last_line_emit = Instant::now() - Duration::from_secs(1);

        let drain_lines = |rx: &mpsc::Receiver<String>,
                           log_file: &mut File,
                           tracker: &mut ForgeInstallerProgressTracker,
                           last_emit: &mut Instant,
                           last_line_emit: &mut Instant| {
            let mut deferred: Option<(usize, String, Option<String>)> = None;
            while let Ok(line) = rx.try_recv() {
                let _ = writeln!(log_file, "{line}");
                if let Some((pct, label, detail, major)) = tracker.on_line(&line) {
                    if major || last_line_emit.elapsed() >= Duration::from_millis(120) {
                        prog_bg(pct, label, detail);
                        *last_emit = Instant::now();
                        *last_line_emit = Instant::now();
                        deferred = None;
                    } else {
                        deferred = Some((pct, label, detail));
                    }
                }
            }
            if let Some((pct, label, detail)) = deferred {
                if last_line_emit.elapsed() >= Duration::from_millis(120) {
                    prog_bg(pct, label, detail);
                    *last_emit = Instant::now();
                    *last_line_emit = Instant::now();
                }
            }
        };

        let status = loop {
            drain_lines(
                &rx,
                &mut log_file,
                &mut tracker,
                &mut last_emit,
                &mut last_line_emit,
            );

            if cancel_bg.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(AppError::Cancelled("已取消加载器安装".into()));
            }

            if let Some(st) = child.try_wait()? {
                break st;
            }

            if start.elapsed() > Duration::from_secs(600) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(AppError::Other("加载器安装超时（10 分钟）".into()));
            }

            if last_emit.elapsed() >= Duration::from_secs(2) {
                let (pct, label) = tracker.heartbeat(start.elapsed().as_secs());
                prog_bg(pct, label, None);
                last_emit = Instant::now();
            }

            std::thread::sleep(Duration::from_millis(150));
        };

        if let Some(h) = stdout_handle {
            let _ = h.join();
        }
        if let Some(h) = stderr_handle {
            let _ = h.join();
        }
        drain_lines(
            &rx,
            &mut log_file,
            &mut tracker,
            &mut last_emit,
            &mut last_line_emit,
        );
        let _ = log_file.flush();
        drop(log_file);
        drop(cmd);

        if !status.success() {
            let bytes = fs::read(&log_path)?;
            let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(1200)..]);
            return Err(AppError::Other(format!(
                "加载器补丁安装失败（{status}）：{tail}"
            )));
        }

        prog_bg(95, "正在校验补丁产物并写入游戏运行库...".to_string(), None);
        let source = safe_join_under(&work, "libraries")?;
        for rel in outputs {
            if !verified(&safe_join_under(&source, &rel)?, &Value::Null)? {
                return Err(AppError::Other(format!("安装器未生成 {rel}")));
            }
        }

        let mut files_to_copy = Vec::new();
        for entry in walkdir::WalkDir::new(&source).follow_links(false) {
            let entry = entry.map_err(|e| AppError::Other(e.to_string()))?;
            if entry.file_type().is_file() {
                files_to_copy.push(entry.into_path());
            }
        }
        let total_files = files_to_copy.len().max(1);
        for (idx, src_path) in files_to_copy.into_iter().enumerate() {
            checkpoint()?;
            let rel = src_path
                .strip_prefix(&source)
                .map_err(|e| AppError::Other(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let src = safe_join_under(&source, &rel)?;
            let dest = safe_join_under(&libs, &rel)?;
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p)?;
            }
            let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
            fs::rename(src, &tmp.0)?;
            fs::rename(&tmp.0, dest)?;
            if idx % 10 == 0 || idx + 1 == total_files {
                let copy_pct = 95 + (((idx + 1).saturating_mul(4)) / total_files).min(4);
                prog_bg(
                    copy_pct,
                    format!("正在写入补丁运行库 ({}/{total_files})...", idx + 1),
                    None,
                );
            }
        }
        prog_bg(
            100,
            format!("{loader_kind_owned} {loader_ver_owned} 补丁运行库初始化完成"),
            None,
        );
        Ok(())
    })
    .await
    .map_err(|e| AppError::Other(format!("安装器线程异常：{e}")))?
}
