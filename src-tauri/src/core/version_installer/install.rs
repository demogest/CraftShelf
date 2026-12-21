use super::loaders::{add_loader, check_optifine, host_arch, install_optifine};
use super::patches::ensure_patches_array;
use super::transfers::check_cancelled;
use super::{
    download, fetch_json_cancellable, fetch_mc_versions, urls_for, write_version_json,
    DownloadContext, StagingDir,
};
use crate::core::version_scanner::{safe_join_under, validate_version_id, version_dir};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    CreatePresetInput, InstallVersionRequest, InstallVersionResult, ProgressEvent,
};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub(crate) async fn install_new_version<F>(
    db: &Database,
    data_dir: &Path,
    req: &InstallVersionRequest,
    mirror: &str,
    ctx: &DownloadContext,
    on_progress: F,
) -> AppResult<InstallVersionResult>
where
    F: Fn(ProgressEvent) + Send + Sync + 'static,
{
    let start = Instant::now();
    let on_progress = Arc::new(on_progress);
    ctx.checkpoint().await?;

    let vname = req.version_name.trim();
    validate_version_id(&req.mc_version)?;
    let root = PathBuf::from(req.root_path.trim());
    let target = version_dir(&root, vname)?;
    if target.exists() {
        return Err(AppError::InvalidInput(format!("版本 {vname} 已存在")));
    }
    let kind = req
        .loader_kind
        .as_deref()
        .unwrap_or("none")
        .trim()
        .to_ascii_lowercase();
    let optifine = req
        .optifine_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if optifine.is_some() {
        check_optifine(&kind, false)?;
    }
    let versions = safe_join_under(&root, "versions")?;
    fs::create_dir_all(&versions)?;
    let stage = StagingDir::create(&versions)?;
    let ver_dir = &stage.0;

    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT)?;
    let mut notes = Vec::new();

    // 0. Auto-probe Minecraft & Maven mirror reachability (TTL-cached)
    on_progress(ProgressEvent::new(
        "install-version",
        1,
        100,
        "正在自动探测最佳下载镜像源...",
    ));
    let policy = ctx.scheduler.policy();
    let _ = futures_util::join!(
        crate::core::mirror_router::probe_group(
            crate::core::mirror_router::MirrorGroup::Minecraft,
            &policy,
            mirror,
        ),
        crate::core::mirror_router::probe_group(
            crate::core::mirror_router::MirrorGroup::Maven,
            &policy,
            mirror,
        ),
    );
    ctx.checkpoint().await?;

    // 1. Fetch manifest and locate target MC version JSON (0..=5%)
    on_progress(ProgressEvent::new(
        "install-version",
        2,
        100,
        format!("正在获取 Minecraft {} 元数据...", req.mc_version),
    ));

    let all_mc = fetch_mc_versions(&client, mirror, Some((ctx, &root))).await?;
    ctx.checkpoint().await?;
    let mc_entry = all_mc
        .into_iter()
        .find(|v| v.id == req.mc_version)
        .ok_or_else(|| AppError::NotFound(format!("未找到 Minecraft 版本 {}", req.mc_version)))?;

    let mut ver_doc = fetch_json_cancellable(
        &client,
        &urls_for(&mc_entry.url, mirror),
        Some((ctx, &root)),
    )
    .await?;
    if !ver_doc.is_object() {
        return Err(AppError::Other("无效的版本配置".into()));
    }
    crate::core::game_launcher::validate_metadata_paths(&root, &ver_doc)?;
    ver_doc["id"] = json!(vname);
    ensure_patches_array(&mut ver_doc, &req.mc_version);
    let meta = &ver_doc["downloads"]["client"];
    let url = meta["url"]
        .as_str()
        .ok_or_else(|| AppError::Other("缺少客户端 JAR 下载地址".into()))?;

    // 2. Download Minecraft client core (5..=30%)
    let prog_client = on_progress.clone();
    download(
        ctx,
        &client,
        &urls_for(url, mirror),
        &safe_join_under(ver_dir, &format!("{vname}.jar"))?,
        meta,
        "install-version",
        "正在下载 Minecraft 客户端核心",
        &move |evt| {
            let scaled = 5 + ((evt.current.saturating_mul(25)) / evt.total.max(1)).min(25);
            prog_client(ProgressEvent::new(
                "install-version",
                scaled,
                100,
                evt.label,
            ));
        },
        Some(&versions),
    )
    .await?;
    ctx.checkpoint().await?;

    // Generated Forge coordinates may only become available at first launch.
    // Resolve the base dependencies separately from the loader profile.
    crate::core::game_launcher::prepare_resources(
        ctx,
        &client,
        &root,
        &ver_doc,
        mirror,
        host_arch(),
        |_, _, label| {
            on_progress(ProgressEvent::new("install-version", 30, 100, label));
        },
    )
    .await?;

    // 3. Loader integration + optional Forge/NeoForge processor patching (30..=90%)
    if !kind.is_empty() && kind != "none" {
        let version = req.loader_version.as_deref().unwrap_or("").trim();
        on_progress(ProgressEvent::new(
            "install-version",
            31,
            100,
            format!("正在准备 {kind} {version} 加载器..."),
        ));
        let prog_loader = on_progress.clone();
        let (installed, installer_tmp) = add_loader(
            &client,
            &root,
            &mut ver_doc,
            &req.mc_version,
            &kind,
            version,
            None,
            mirror,
            ctx,
            &move |evt| {
                let scaled = 31 + ((evt.current.saturating_mul(12)) / evt.total.max(1)).min(12);
                prog_loader(ProgressEvent::new(
                    "install-version",
                    scaled,
                    100,
                    evt.label,
                ));
            },
        )
        .await?;
        ctx.checkpoint().await?;
        on_progress(ProgressEvent::new(
            "install-version",
            45,
            100,
            format!("已解析 {kind} {installed} 配置文件"),
        ));
        notes.push(format!("已集成 {kind} {installed}"));
        if let Some((lk, lv, _)) =
            crate::core::game_launcher::detect_missing_forge_processor(&ver_doc, &root)?
        {
            match crate::core::game_launcher::pick_best_java(
                db,
                data_dir,
                &req.mc_version,
                None,
                &ver_doc,
            ) {
                Ok(java) => {
                    on_progress(ProgressEvent::new(
                        "install-version",
                        46,
                        100,
                        format!("正在初始化 {lk} {lv} 补丁运行库..."),
                    ));
                    let prog_patch = on_progress.clone();
                    crate::core::game_launcher::run_forge_installer_headless(
                        ctx,
                        &java.path,
                        &root,
                        &lk,
                        &lv,
                        &req.mc_version,
                        mirror,
                        Some(vname),
                        installer_tmp.as_ref().map(|t| t.0.as_path()),
                        move |pct, label, detail| {
                            let scaled = 46 + ((pct.saturating_mul(44)) / 100).min(44);
                            prog_patch(
                                ProgressEvent::new("install-version", scaled, 100, label)
                                    .with_detail(detail),
                            );
                        },
                    )
                    .await
                    .map_err(|err| check_cancelled(Some(&ctx.cancel)).err().unwrap_or(err))?;
                    ctx.checkpoint().await?;
                    if crate::core::game_launcher::detect_missing_forge_processor(&ver_doc, &root)?
                        .is_some()
                    {
                        return Err(AppError::Other(format!("{lk} 安装器未生成所需客户端补丁")));
                    }
                    notes.push(format!("已初始化 {lk} 客户端补丁"));
                }
                Err(AppError::InvalidInput(reason)) => {
                    notes.push(format!("警告：{reason}。首次启动时需补齐 {lk} 补丁"))
                }
                Err(e) => return Err(e),
            }
        }
        drop(installer_tmp);
    }

    ctx.checkpoint().await?;
    let mods_dir = safe_join_under(if req.isolated { ver_dir } else { &root }, "mods")?;
    fs::create_dir_all(&mods_dir)?;
    let mut pending = None;
    if let Some(ver) = optifine {
        ctx.checkpoint().await?;
        let prog_of = on_progress.clone();
        pending = install_optifine(
            &client,
            &root,
            &mods_dir,
            req.isolated,
            &mut ver_doc,
            &req.mc_version,
            ver,
            None,
            matches!(kind.as_str(), "forge" | "neoforge"),
            ctx,
            &move |evt| {
                let scaled = 90 + ((evt.current.saturating_mul(6)) / evt.total.max(1)).min(6);
                prog_of(ProgressEvent::new(
                    "install-version",
                    scaled,
                    100,
                    evt.label,
                ));
            },
        )
        .await?;
        notes.push(format!("已安装 OptiFine {ver}"));
    }

    on_progress(ProgressEvent::new(
        "install-version",
        97,
        100,
        format!("正在写入版本 {vname} 配置..."),
    ));
    ctx.checkpoint().await?;
    write_version_json(
        &safe_join_under(ver_dir, &format!("{vname}.json"))?,
        &ver_doc,
    )?;
    ctx.begin_commit().await?;
    if target.exists() {
        return Err(AppError::InvalidInput(format!("版本 {vname} 已存在")));
    }
    stage.commit(&target, Some(&ctx.cancel))?;
    if let Some(mut guard) = pending {
        guard.commit();
    }
    let ver_dir = target;
    let mods_dir = if req.isolated {
        ver_dir.join("mods")
    } else {
        mods_dir
    };

    // 7. Optionally create (or reuse) a linked CraftShelf Mod Preset and bind game_mods_dir
    let created_preset_id = if req.create_preset {
        let preset_loader = req
            .loader_kind
            .as_deref()
            .filter(|s| !s.is_empty() && *s != "none")
            .unwrap_or("mixed")
            .to_string();
        let existing_preset = db.list_presets().ok().and_then(|list| {
            list.into_iter()
                .find(|p| p.name.eq_ignore_ascii_case(vname))
        });
        let preset = if let Some(existing) = existing_preset {
            Ok(existing)
        } else {
            db.create_preset(&CreatePresetInput {
                name: vname.to_string(),
                description: format!("绑定自游戏版本 {vname} (MC {})", req.mc_version),
                mc_version: req.mc_version.clone(),
                loader: preset_loader,
                accent_color: "#10B981".to_string(),
            })
        };
        match preset {
            Ok(preset) => {
                if let Err(e) = db
                    .set_setting("game_mods_dir", Some(&mods_dir.to_string_lossy()))
                    .and_then(|_| db.set_setting("active_preset_id", Some(&preset.id)))
                {
                    notes.push(format!("版本已安装，绑定预设失败：{e}"));
                }
                Some(preset.id)
            }
            Err(e) => {
                notes.push(format!("版本已安装，创建预设失败：{e}"));
                None
            }
        }
    } else {
        None
    };

    on_progress(ProgressEvent::new(
        "install-version",
        100,
        100,
        format!("版本 {vname} 安装完成"),
    ));

    Ok(InstallVersionResult {
        version_id: vname.to_string(),
        version_dir: ver_dir.to_string_lossy().to_string(),
        mods_dir: mods_dir.to_string_lossy().to_string(),
        created_preset_id,
        notes,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
