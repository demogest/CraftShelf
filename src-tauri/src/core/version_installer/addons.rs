use super::loaders::{add_loader, check_optifine, install_optifine};
use super::patches::{create_version_backup, patch_mut, prepare_version_json};
use super::verify::file_sha1;
use super::{
    backup_version_json, remove_addon_from_version_doc, write_version_json, DownloadContext,
};
use crate::core::version_scanner::{safe_join_under, validate_version_id, version_dir};
use crate::error::{AppError, AppResult};
use crate::models::{AddonOpResult, AttachAddonRequest, ProgressEvent};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) async fn attach_addon_cancellable<F: Fn(ProgressEvent) + Sync>(
    req: &AttachAddonRequest,
    mirror: &str,
    ctx: &DownloadContext,
    on_progress: F,
) -> AppResult<AddonOpResult> {
    ctx.checkpoint().await?;
    let root = PathBuf::from(req.root_path.trim());
    let dir = version_dir(&root, &req.version_id)?;
    let path = safe_join_under(&dir, &format!("{}.json", req.version_id))?;
    let mut doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
    if !doc.is_object() {
        return Err(AppError::InvalidInput("无效版本配置".into()));
    }
    crate::core::game_launcher::validate_metadata_paths(&root, &doc)?;
    let info = crate::core::version_scanner::scan_installed_versions(&root, &[], None)?
        .into_iter()
        .find(|v| v.id == req.version_id)
        .ok_or_else(|| AppError::NotFound(format!("未能解析版本 {}", req.version_id)))?;
    let mc = &info.mc_version;
    let kind = req.addon_kind.trim().to_ascii_lowercase();
    let local = req.local_installer_path.as_deref().map(Path::new);
    if local.is_some_and(|p| !p.is_file()) {
        return Err(AppError::NotFound("本地安装包不存在".into()));
    }
    let ver = req
        .addon_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT)?;
    let mut pending = None;
    let version = if kind == "optifine" {
        let mode = req.install_mode.as_deref().unwrap_or("auto");
        let as_mod = mode == "mod_jar"
            || (mode == "auto"
                && info
                    .addons
                    .iter()
                    .any(|a| matches!(a.kind.as_str(), "forge" | "neoforge")));
        for a in &info.addons {
            check_optifine(&a.kind, as_mod)?;
        }
        if patch_mut(&mut doc, "optifine").is_some_and(|p| p["fileName"].is_string()) {
            return Err(AppError::InvalidInput(
                "请先卸载已有的 OptiFine 模组，以免重复加载".into(),
            ));
        }
        let version = ver
            .or_else(|| {
                local?
                    .file_stem()?
                    .to_str()
                    .map(|s| s.strip_prefix(&format!("OptiFine_{mc}_")).unwrap_or(s))
            })
            .ok_or_else(|| AppError::InvalidInput("请选择 OptiFine 版本".into()))?;
        let mods = safe_join_under(if info.is_isolated { &dir } else { &root }, "mods")?;
        if as_mod {
            remove_addon_from_version_doc(&mut doc, "optifine");
        }
        pending = install_optifine(
            &client,
            &root,
            &mods,
            info.is_isolated,
            &mut doc,
            mc,
            version,
            local,
            as_mod,
            ctx,
            &on_progress,
        )
        .await?;
        version.to_owned()
    } else {
        if info
            .addons
            .iter()
            .any(|a| a.kind == "optifine" && a.install_mode == "version_json")
        {
            check_optifine(&kind, false)?;
        }
        add_loader(
            &client,
            &root,
            &mut doc,
            mc,
            &kind,
            ver.unwrap_or(""),
            local,
            mirror,
            ctx,
            &on_progress,
        )
        .await?
        .0
    };
    ctx.checkpoint().await?;
    // Keep the original in place until the atomic rename. Only this attempt's
    // backup can be discarded on cancellation, never a previous .orig.json.
    let tmp = prepare_version_json(&path, &doc)?;
    let backup = create_version_backup(&path)?;
    on_progress(
        ProgressEvent::new("attach-addon", 99, 100, format!("正在写入 {kind} 配置..."))
            .with_stage("commit"),
    );
    if let Err(err) = ctx.begin_commit().await {
        if let Some(backup) = backup {
            fs::remove_file(backup)?;
        }
        return Err(err);
    }
    fs::rename(&tmp.0, &path)?;
    if let Some(mut guard) = pending {
        guard.commit();
    }
    Ok(AddonOpResult {
        version_id: req.version_id.clone(),
        addon_kind: kind.clone(),
        message: format!("已安装 {kind} {version}，原配置已备份"),
    })
}

pub fn remove_addon_from_version(
    root_path: &Path,
    version_id: &str,
    addon_kind: &str,
) -> AppResult<AddonOpResult> {
    let dir = version_dir(root_path, version_id)?;
    let path = safe_join_under(&dir, &format!("{version_id}.json"))?;
    let mut doc: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let kind = addon_kind.trim().to_ascii_lowercase();
    let mut owned = None;
    if kind == "optifine" {
        if let Some(p) = patch_mut(&mut doc, "optifine") {
            if let Some(name) = p["fileName"].as_str() {
                validate_version_id(name)?;
                let lower = name.to_ascii_lowercase();
                if !lower.starts_with("optifine") || !lower.ends_with(".jar") {
                    return Err(AppError::InvalidInput("无效的 OptiFine 文件记录".into()));
                }
                let isolated = p["isolated"]
                    .as_bool()
                    .unwrap_or_else(|| dir.join("mods").is_dir());
                let target = safe_join_under(
                    if isolated { &dir } else { root_path },
                    &format!("mods/{name}"),
                )?;
                if target.is_file() {
                    if let Some(hash) = p["fileSha1"].as_str() {
                        if !file_sha1(&target)?.eq_ignore_ascii_case(hash) {
                            return Err(AppError::InvalidInput(
                                "OptiFine 文件已被替换，拒绝删除".into(),
                            ));
                        }
                    }
                    owned = Some(target);
                }
            }
        }
    }
    if !remove_addon_from_version_doc(&mut doc, &kind) {
        return Err(AppError::NotFound(format!(
            "未找到 {kind} 安装记录，已保留 mods 中的文件"
        )));
    }
    backup_version_json(&path)?;
    if let Some(file) = owned {
        let tmp = file.with_file_name(format!("{}.remove.tmp", Uuid::new_v4()));
        fs::rename(&file, &tmp)?;
        if let Err(e) = write_version_json(&path, &doc) {
            fs::rename(tmp, file)?;
            return Err(e);
        }
        fs::remove_file(tmp)?;
    } else {
        write_version_json(&path, &doc)?;
    }
    Ok(AddonOpResult {
        version_id: version_id.into(),
        addon_kind: kind.clone(),
        message: format!("已从 {version_id} 移除 {kind}，原配置已备份"),
    })
}
