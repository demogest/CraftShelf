use super::archive::extract_forge_installer_into_version_with_expected;
use super::mirror::{loader_url, BMCLAPI_BASE};
use super::patches::{patch_mut, upsert_patch_entry};
use super::transfers::check_cancelled;
use super::verify::file_sha1;
use super::{
    download, download_verified_installer, fetch_json_cancellable,
    merge_loader_profile_into_version, patch_version_doc_optifine, urls_for, DownloadContext,
    TempFile,
};
use crate::core::version_scanner::{safe_join_under, validate_version_id};
use crate::error::{AppError, AppResult};
use crate::models::ProgressEvent;
use reqwest::Client;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zip::ZipArchive;

pub(super) fn host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn add_loader<F: Fn(ProgressEvent) + Sync>(
    client: &Client,
    root: &Path,
    doc: &mut Value,
    mc: &str,
    kind: &str,
    version: &str,
    local: Option<&Path>,
    mirror: &str,
    ctx: &DownloadContext,
    on_progress: &F,
) -> AppResult<(String, Option<TempFile>)> {
    ctx.checkpoint().await?;
    let cancel_flag = Some(ctx.cancel.as_ref());
    validate_version_id(mc)?;
    if local.is_none() {
        validate_version_id(version)?;
    }
    match kind {
        "fabric" | "quilt" if local.is_none() => {
            let url = format!("{}/{version}/profile/json", loader_url(kind, mc));
            let profile =
                fetch_json_cancellable(client, &urls_for(&url, mirror), Some((ctx, root))).await?;
            if !profile["mainClass"].is_string() {
                return Err(AppError::Other(format!("{kind} 配置无效")));
            }
            crate::core::game_launcher::validate_metadata_paths(root, &profile)?;
            crate::core::game_launcher::prepare_resources(
                ctx,
                client,
                root,
                &profile,
                mirror,
                host_arch(),
                |current, total, label| {
                    on_progress(ProgressEvent::new("install-version", current, total, label));
                },
            )
            .await?;
            merge_loader_profile_into_version(doc, mc, kind, version, &profile);
            Ok((version.into(), None))
        }
        "forge" | "neoforge" => {
            let mut downloaded_tmp: Option<TempFile> = None;
            let expected_ver = if local.is_none() { Some(version) } else { None };
            let path_buf: PathBuf = if let Some(path) = local {
                path.to_path_buf()
            } else {
                let tmp = TempFile(safe_join_under(
                    root,
                    &format!("{}.installer.jar", Uuid::new_v4()),
                )?);
                download_verified_installer(
                    ctx,
                    root,
                    kind,
                    mc,
                    version,
                    mirror,
                    &tmp.0,
                    "install-version",
                    &format!("正在下载 {kind} {version} 安装包"),
                    on_progress,
                )
                .await?;
                let p = tmp.0.clone();
                downloaded_tmp = Some(tmp);
                p
            };
            let ver = extract_forge_installer_into_version_with_expected(
                &path_buf,
                root,
                doc,
                mc,
                kind,
                expected_ver,
                cancel_flag,
            )?;
            Ok((ver, downloaded_tmp))
        }
        _ => Err(AppError::InvalidInput(format!("不支持此安装方式：{kind}"))),
    }
}

pub(super) fn check_optifine(loader: &str, as_mod: bool) -> AppResult<()> {
    if !as_mod && matches!(loader, "fabric" | "quilt") {
        return Err(AppError::InvalidInput(
            "Fabric / Quilt 不支持独立 OptiFine 补丁，请使用兼容的渲染模组。".into(),
        ));
    }
    Ok(())
}

pub(super) fn split_optifine_version(ver: &str) -> AppResult<(&str, &str)> {
    let (kind, patch) = ver
        .split_once('/')
        .or_else(|| {
            ver.rsplit_once('_').filter(|(_, right)| {
                right
                    .get(..3)
                    .is_some_and(|p| p.eq_ignore_ascii_case("pre"))
            })
        })
        .or_else(|| ver.strip_prefix("HD_U_").map(|p| ("HD_U", p)))
        .or_else(|| ver.split_once('_'))
        .unwrap_or(("HD_U", ver));
    validate_version_id(kind)?;
    validate_version_id(patch)?;
    Ok((kind, patch))
}

pub(super) struct PendingMod(Option<PathBuf>);
impl PendingMod {
    pub(super) fn commit(&mut self) {
        self.0 = None;
    }
}
impl Drop for PendingMod {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn install_optifine<F: Fn(ProgressEvent) + Sync>(
    client: &Client,
    root: &Path,
    mods: &Path,
    isolated: bool,
    doc: &mut Value,
    mc: &str,
    ver: &str,
    local: Option<&Path>,
    as_mod: bool,
    ctx: &DownloadContext,
    on_progress: &F,
) -> AppResult<Option<PendingMod>> {
    ctx.checkpoint().await?;
    let cancel = Some(ctx.cancel.as_ref());
    validate_version_id(mc)?;
    let (kind, patch) = split_optifine_version(ver)?;
    let version = format!("{kind}_{patch}");
    let name = local
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .filter(|n| {
            n.to_ascii_lowercase().starts_with("optifine")
                && n.to_ascii_lowercase().ends_with(".jar")
        })
        .map(str::to_owned)
        .unwrap_or_else(|| format!("OptiFine_{mc}_{version}.jar"));
    validate_version_id(&name)?;
    let dest = if as_mod {
        let path = safe_join_under(mods, &name)?;
        if path.exists() {
            return Err(AppError::InvalidInput(format!(
                "文件 {name} 已存在，无法确认归属，请先移除旧文件"
            )));
        }
        path
    } else {
        safe_join_under(
            root,
            &format!("libraries/optifine/OptiFine/{mc}_{version}/OptiFine-{mc}_{version}.jar"),
        )?
    };
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
    if let Some(path) = local {
        std::io::copy(&mut File::open(path)?, &mut File::create_new(&tmp.0)?)?;
    } else {
        download(
            ctx,
            client,
            &[format!("{BMCLAPI_BASE}/optifine/{mc}/{kind}/{patch}")],
            &tmp.0,
            &json!({"verifyZip":true}),
            "install-version",
            "正在下载 OptiFine",
            on_progress,
            None,
        )
        .await?;
    }
    check_cancelled(cancel)?;
    ZipArchive::new(File::open(&tmp.0)?)?;
    if as_mod {
        let hash = file_sha1(&tmp.0)?;
        check_cancelled(cancel)?;
        // create_new prevents concurrent installs from claiming another version's shared file.
        let mut out = File::create_new(&dest)?;
        let pending = PendingMod(Some(dest));
        let copied = std::io::copy(&mut File::open(&tmp.0)?, &mut out);
        drop(out);
        copied?;
        upsert_patch_entry(doc, mc, "optifine", &version);
        if let Some(p) = patch_mut(doc, "optifine") {
            p["fileName"] = json!(name);
            p["isolated"] = json!(isolated);
            p["fileSha1"] = json!(hash);
        }
        Ok(Some(pending))
    } else {
        check_cancelled(cancel)?;
        fs::rename(&tmp.0, dest)?;
        patch_version_doc_optifine(doc, mc, &version);
        Ok(None)
    }
}
