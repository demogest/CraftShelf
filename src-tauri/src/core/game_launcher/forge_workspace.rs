use super::forge_progress::strip_prefix_ignore_ascii_case;
use super::maven_name_to_rel_path;
use super::resources::{candidate_library_urls, download_resources, ensure_download};
use super::rules::rules_for_arch;
use crate::core::version_installer::{
    self as installer, urls_for, verified, verified_cached, DownloadContext, TempFile,
};
use crate::core::version_scanner::{safe_join_under, validate_version_id, version_dir};
use crate::error::{AppError, AppResult};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;
use zip::ZipArchive;

fn is_download_mojmaps_processor(proc: &Value) -> bool {
    let Some(args) = proc.get("args").and_then(Value::as_array) else {
        return false;
    };
    if args.iter().any(|arg| {
        arg.as_str().is_some_and(|s| {
            strip_prefix_ignore_ascii_case(s, "--task=")
                .is_some_and(|v| v.eq_ignore_ascii_case("DOWNLOAD_MOJMAPS"))
        })
    }) {
        return true;
    }
    args.windows(2).any(|pair| {
        pair[0]
            .as_str()
            .is_some_and(|a| a.eq_ignore_ascii_case("--task"))
            && pair[1]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("DOWNLOAD_MOJMAPS"))
    })
}

pub(super) fn patch_installer_jar_skip_mojmaps(jar_path: &Path) -> AppResult<bool> {
    let mut archive = ZipArchive::new(File::open(jar_path)?)?;
    let mut ip: Value = {
        let mut entry = archive.by_name("install_profile.json")?;
        serde_json::from_reader(&mut entry)?
    };
    let Some(processors) = ip.get_mut("processors").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let before = processors.len();
    processors.retain(|proc| !is_download_mojmaps_processor(proc));
    if processors.len() == before {
        return Ok(false);
    }
    let patched_bytes = serde_json::to_vec_pretty(&ip)?;

    let tmp = TempFile(jar_path.with_file_name(format!("{}.patch.tmp", Uuid::new_v4())));
    {
        let mut writer = zip::ZipWriter::new(File::create_new(&tmp.0)?);
        let json_opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name()?.into_owned();
            if name == "install_profile.json" {
                writer.start_file(&name, json_opts)?;
                writer.write_all(&patched_bytes)?;
            } else if entry.is_dir() {
                writer.add_directory(name, zip::write::SimpleFileOptions::default())?;
            } else {
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(entry.compression());
                writer.start_file(&name, opts)?;
                std::io::copy(&mut entry, &mut writer)?;
            }
        }
        writer.finish()?;
    }
    // Release file handle before replacing jar_path on Windows.
    drop(archive);
    fs::rename(&tmp.0, jar_path)?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn prepare_forge_installer_workspace<F>(
    ctx: &DownloadContext,
    root: &Path,
    libs: &Path,
    work: &Path,
    jar: &Path,
    ip: &Value,
    profile: &Value,
    bundled: &[(String, PathBuf)],
    outputs: &[String],
    mc_ver: &str,
    mirror: &str,
    keep_version_id: Option<&str>,
    on_progress: &Arc<F>,
) -> AppResult<bool>
where
    F: Fn(usize, String, Option<String>) + Send + Sync + 'static,
{
    ctx.checkpoint().await?;
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT_LAUNCHER)?;

    on_progress(
        6,
        "正在通过镜像预下载加载器依赖与映射表...".to_string(),
        None,
    );

    // 1. Seed libraries from local root cache or download via configured mirrors + proxy.
    let work_libs = safe_join_under(work, "libraries")?;
    fs::create_dir_all(&work_libs)?;
    let bundled_paths: HashSet<String> = bundled
        .iter()
        .filter_map(|(_, dest)| {
            dest.strip_prefix(libs)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    let output_paths: HashSet<String> = outputs.iter().cloned().collect();
    let arch = std::env::consts::ARCH;
    let mut seen_rel: HashSet<String> = HashSet::new();
    let mut missing_lib_downloads: Vec<(PathBuf, Vec<String>, Value)> = Vec::new();

    for doc in [ip, profile] {
        for lib in doc["libraries"].as_array().into_iter().flatten() {
            if !rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch) {
                continue;
            }
            let name = lib["name"].as_str().unwrap_or("");
            let artifact = &lib["downloads"]["artifact"];
            if lib.get("natives").is_some() && artifact.is_null() {
                continue;
            }
            let rel = artifact["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| maven_name_to_rel_path(name).map(|m| m.0));
            let Some(rel) = rel else {
                continue;
            };
            if !seen_rel.insert(rel.clone()) {
                continue;
            }
            if bundled_paths.contains(&rel) || output_paths.contains(&rel) {
                continue;
            }
            let work_dest = safe_join_under(&work_libs, &rel)?;
            let root_src = safe_join_under(libs, &rel)?;
            if root_src.is_file() && verified_cached(&root_src, artifact)? {
                if let Some(parent) = work_dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&root_src, &work_dest)?;
                continue;
            }
            let has_empty_artifact_url = artifact
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|u| u.is_empty());
            let has_lib_url = lib
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|u| !u.is_empty());
            if has_empty_artifact_url && !has_lib_url {
                continue;
            }
            if !verified_cached(&work_dest, artifact)? {
                missing_lib_downloads.push((
                    work_dest,
                    candidate_library_urls(lib, &rel, mirror),
                    artifact.clone(),
                ));
            }
        }
    }

    if !missing_lib_downloads.is_empty() {
        let prog_libs = on_progress.clone();
        match download_resources(
            ctx,
            &client,
            missing_lib_downloads,
            "补丁依赖库",
            &move |done, total, msg| {
                let pct = 6 + ((done.saturating_mul(2)) / total.max(1)).min(2);
                prog_libs(pct, msg, None);
            },
        )
        .await
        {
            Ok(()) => {}
            Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
            Err(_) => {
                // Allow optional/unmirrored libraries to fall back to the installer itself.
            }
        }
    }
    ctx.checkpoint().await?;

    // 2. Seed vanilla <mc_ver>.json and <mc_ver>.jar into <work>/versions/<mc_ver>/.
    on_progress(
        8,
        format!("正在通过镜像预备 Minecraft {mc_ver} 核心文件与映射表..."),
        None,
    );

    let mojmaps_rel = ip
        .get("data")
        .and_then(|d| d.get("MOJMAPS"))
        .and_then(|m| m.get("client"))
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix('[').and_then(|r| r.strip_suffix(']')))
        .and_then(|coord| maven_name_to_rel_path(coord).map(|(rel, _)| rel));

    let root_mc_dir = version_dir(root, mc_ver)?;
    let root_mc_json = safe_join_under(&root_mc_dir, &format!("{mc_ver}.json"))?;
    let local_vanilla: Option<Value> = if root_mc_json.is_file() {
        fs::read(&root_mc_json)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|doc| {
                let has_client = doc["downloads"]["client"]["url"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty());
                let has_mappings = mojmaps_rel.is_none()
                    || (doc["downloads"]["client_mappings"]["url"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                        && doc["downloads"]["client_mappings"]["sha1"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty()));
                has_client && has_mappings
            })
    } else {
        None
    };

    let vanilla_doc = match local_vanilla {
        Some(doc) => doc,
        None => {
            ctx.checkpoint().await?;
            let versions =
                match installer::fetch_mc_versions(&client, mirror, Some((ctx, root))).await {
                    Ok(v) => v,
                    Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                    Err(_) => return Ok(false),
                };
            let Some(entry) = versions.into_iter().find(|v| v.id == mc_ver) else {
                return Ok(false);
            };
            match installer::fetch_json_cancellable(
                &client,
                &urls_for(&entry.url, mirror),
                Some((ctx, root)),
            )
            .await
            {
                Ok(doc) => doc,
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(_) => return Ok(false),
            }
        }
    };

    let work_mc_dir = safe_join_under(work, &format!("versions/{mc_ver}"))?;
    fs::create_dir_all(&work_mc_dir)?;
    let work_mc_json = safe_join_under(&work_mc_dir, &format!("{mc_ver}.json"))?;
    fs::write(&work_mc_json, serde_json::to_vec_pretty(&vanilla_doc)?)?;

    let client_meta = &vanilla_doc["downloads"]["client"];
    if client_meta.is_object() {
        let work_client_jar = safe_join_under(&work_mc_dir, &format!("{mc_ver}.jar"))?;
        let mut copied = false;
        let mut candidate_jars = vec![safe_join_under(&root_mc_dir, &format!("{mc_ver}.jar"))?];
        if let Some(keep_id) = keep_version_id {
            if validate_version_id(keep_id).is_ok() {
                if let Ok(keep_dir) = version_dir(root, keep_id) {
                    if let Ok(keep_jar) = safe_join_under(&keep_dir, &format!("{keep_id}.jar")) {
                        if !candidate_jars.contains(&keep_jar) {
                            candidate_jars.push(keep_jar);
                        }
                    }
                }
            }
        }
        for src_jar in candidate_jars {
            if src_jar.is_file() && verified(&src_jar, client_meta)? {
                fs::copy(&src_jar, &work_client_jar)?;
                copied = true;
                break;
            }
        }
        if !copied {
            match ensure_download(ctx, &client, mirror, &work_client_jar, client_meta).await {
                Ok(()) => {}
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(_) => {}
            }
        }
    }
    ctx.checkpoint().await?;

    // 3. Pre-download & SHA-1 verify client_mappings (MOJMAPS) and patch staging installer.jar
    // so installertools skips contacting launchermeta.mojang.com directly.
    let mappings_meta = vanilla_doc
        .get("downloads")
        .and_then(|d| d.get("client_mappings"))
        .filter(|m| {
            m.is_object()
                && m.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                && m.get("sha1")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
        });

    let mut mojmaps_patched = false;
    if let (Some(mojmaps_rel), Some(mappings_meta)) = (mojmaps_rel, mappings_meta) {
        let work_mojmaps = safe_join_under(&work_libs, &mojmaps_rel)?;
        let root_mojmaps = safe_join_under(libs, &mojmaps_rel)?;
        let mut prepared = false;
        if root_mojmaps.is_file() && verified(&root_mojmaps, mappings_meta)? {
            if let Some(parent) = work_mojmaps.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&root_mojmaps, &work_mojmaps)?;
            prepared = true;
        } else {
            match ensure_download(ctx, &client, mirror, &work_mojmaps, mappings_meta).await {
                Ok(()) => prepared = true,
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(_) => {}
            }
        }
        if prepared && work_mojmaps.is_file() && verified(&work_mojmaps, mappings_meta)? {
            mojmaps_patched = patch_installer_jar_skip_mojmaps(jar)?;
        }
    }

    on_progress(
        9,
        "已完成镜像预下载，即将启动本地补丁处理器...".to_string(),
        None,
    );
    Ok(mojmaps_patched)
}
