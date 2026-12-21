use super::rules::{arch_bits, rules_for_arch};
use super::{current_os_name, maven_name_to_rel_path};
use crate::core::mirror_router;
use crate::core::version_installer::{
    self as installer, download, urls_for, verified_cached, DownloadContext, TempFile,
};
use crate::core::version_scanner::{safe_join_under, validate_version_id};
use crate::error::{AppError, AppResult};
use futures_util::stream::{self, StreamExt};
use rayon::prelude::*;
use reqwest::Client;
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use uuid::Uuid;
use zip::ZipArchive;

const BMCLAPI_BASE: &str = "https://bmclapi2.bangbang93.com";

pub(super) async fn ensure_download(
    ctx: &DownloadContext,
    client: &Client,
    mirror: &str,
    dest: &Path,
    meta: &Value,
) -> AppResult<()> {
    if verified_cached(dest, meta)? {
        return Ok(());
    }
    let url = meta["url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::NotFound(format!("缺少有效文件和下载地址：{}", dest.display())))?;
    download(
        ctx,
        client,
        &urls_for(url, mirror),
        dest,
        meta,
        "",
        "",
        &|_| {},
        None,
    )
    .await
}

pub(super) fn candidate_library_urls(lib: &Value, rel_path: &str, mirror: &str) -> Vec<String> {
    let mut official_urls = Vec::new();
    if let Some(u) = lib
        .get("downloads")
        .and_then(|d| d.get("artifact"))
        .and_then(|a| a.get("url"))
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
    {
        official_urls.push(u.to_string());
    }
    if let Some(base) = lib
        .get("url")
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
    {
        let base_clean = base.trim_end_matches('/');
        official_urls.push(format!("{base_clean}/{rel_path}"));
    }
    // Standard Maven repositories by group prefix
    let name = lib.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if name.starts_with("net.fabricmc:") {
        official_urls.push(format!("https://maven.fabricmc.net/{rel_path}"));
    } else if name.starts_with("org.quiltmc:") {
        official_urls.push(format!(
            "https://maven.quiltmc.org/repository/release/{rel_path}"
        ));
    } else if name.starts_with("net.neoforged") {
        official_urls.push(format!("https://maven.neoforged.net/releases/{rel_path}"));
    } else if name.starts_with("net.minecraftforge") {
        official_urls.push(format!("https://maven.minecraftforge.net/{rel_path}"));
    }
    official_urls.push(format!("https://libraries.minecraft.net/{rel_path}"));
    official_urls.push(format!("https://repo1.maven.org/maven2/{rel_path}"));

    let mut mirror_urls = Vec::new();
    for u in &official_urls {
        let rewritten = installer::rewrite_url_for_mirror(u, "bmclapi");
        if rewritten != *u {
            mirror_urls.push(rewritten);
        }
    }
    mirror_urls.push(format!("{BMCLAPI_BASE}/maven/{rel_path}"));
    mirror_urls.push(format!(
        "https://maven.aliyun.com/repository/public/{rel_path}"
    ));
    mirror_urls.push(format!(
        "https://mirrors.cloud.tencent.com/nexus/repository/maven-public/{rel_path}"
    ));
    mirror_urls.push(format!(
        "https://repo.huaweicloud.com/repository/maven/{rel_path}"
    ));

    let ordered_groups: [&[String]; 2] = if mirror == "bmclapi" {
        [&mirror_urls, &official_urls]
    } else {
        [&official_urls, &mirror_urls]
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for group in ordered_groups {
        for url in group {
            if seen.insert(url.clone()) {
                out.push(url.clone());
            }
        }
    }
    mirror_router::rank_urls(out, mirror)
}

pub(super) fn extract_natives_jar(jar_path: &Path, natives_dir: &Path) -> AppResult<()> {
    let file = File::open(jar_path)?;
    let mut archive = ZipArchive::new(file)?;
    fs::create_dir_all(natives_dir)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        if name.starts_with("META-INF/") || name.contains("..") {
            continue;
        }
        let lower = name.to_lowercase();
        let is_native = lower.ends_with(".dll")
            || lower.ends_with(".so")
            || lower.ends_with(".dylib")
            || lower.ends_with(".jnilib");
        if !is_native {
            continue;
        }
        let fname = Path::new(&name)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or(name);
        let dest = safe_join_under(natives_dir, &fname)?;
        if dest.exists() {
            continue;
        }
        let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
        std::io::copy(&mut entry, &mut File::create_new(&tmp.0)?)?;
        fs::rename(&tmp.0, dest)?;
    }
    Ok(())
}

pub(super) async fn download_resources(
    ctx: &DownloadContext,
    client: &Client,
    pending: Vec<(PathBuf, Vec<String>, Value)>,
    label: &str,
    emit_prog: &(impl Fn(usize, usize, String) + Sync),
) -> AppResult<()> {
    let total = pending.len();
    if total == 0 {
        return Ok(());
    }
    let report = |done| {
        emit_prog(
            done,
            total,
            format!("正在补全{label} ({done} / {total})..."),
        )
    };
    report(0);
    // Keep polling the entire batch on pause so every scheduled transfer
    // can return its permit before waiting for resume.
    let mut work = stream::iter(pending.into_iter().map(|(path, urls, meta)| async move {
        download(ctx, client, &urls, &path, &meta, "", "", &|_| {}, None).await
    }))
    .buffer_unordered(crate::core::download_scheduler::MAX_CONCURRENCY);
    let mut last = Instant::now();
    let mut failed = 0;
    let mut preview = Vec::new();
    let mut done = 0;
    while let Some(result) = work.next().await {
        if ctx.cancel.load(Ordering::Acquire) {
            return Err(AppError::Cancelled("资源补全已取消".into()));
        }
        if let Err(err) = result {
            failed += 1;
            if preview.len() < 3 {
                preview.push(err.to_string());
            }
        }
        done += 1;
        if done == total || last.elapsed() >= Duration::from_millis(200) {
            report(done);
            last = Instant::now();
        }
    }
    ctx.checkpoint().await?;
    if failed > 0 {
        return Err(AppError::Other(format!(
            "{failed} 个{label}补全失败：{}",
            preview.join("；")
        )));
    }
    Ok(())
}

pub(crate) async fn prepare_resources(
    ctx: &DownloadContext,
    client: &Client,
    root: &Path,
    doc: &Value,
    mirror: &str,
    arch: &str,
    emit_prog: impl Fn(usize, usize, String) + Sync,
) -> AppResult<(Vec<PathBuf>, Vec<PathBuf>)> {
    ctx.checkpoint().await?;
    let libs_dir = safe_join_under(root, "libraries")?;
    let mut classpath_entries: Vec<PathBuf> = Vec::new();
    let mut seen_cp: HashSet<String> = HashSet::new();
    let mut missing_downloads = Vec::new();
    let mut native_jars_to_extract = Vec::new();
    let mut seen_natives = HashSet::new();
    let os = current_os_name();
    for lib in doc["libraries"].as_array().into_iter().flatten() {
        if !rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch) {
            continue;
        }
        let name = lib["name"].as_str().unwrap_or("");
        let artifact = &lib["downloads"]["artifact"];
        if let Some(cls) = name.split(':').nth(3).filter(|s| s.starts_with("natives-")) {
            let required = if cls.ends_with("-arm64") || cls.ends_with("-aarch64") {
                Some("arm64")
            } else if cls.ends_with("-x86") {
                Some("x86")
            } else if matches!(cls, "natives-windows" | "natives-macos" | "natives-linux")
                && name.starts_with("org.lwjgl:")
            {
                Some("x64")
            } else {
                None
            };
            if required.is_some_and(|a| a != arch) {
                continue;
            }
        }
        if lib.get("natives").is_none() || !artifact.is_null() {
            let coord = maven_name_to_rel_path(name);
            let rel = artifact["path"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| coord.as_ref().map(|m| m.0.clone()))
                .ok_or_else(|| AppError::InvalidInput(format!("无效的依赖坐标：{name}")))?;
            let path = safe_join_under(&libs_dir, &rel)?;
            let key = coord.map(|m| m.1).unwrap_or_else(|| rel.clone());
            if seen_cp.insert(key) {
                if !verified_cached(&path, artifact)? {
                    missing_downloads.push((
                        path.clone(),
                        candidate_library_urls(lib, &rel, mirror),
                        artifact.clone(),
                    ));
                }
                if name.contains(&format!("natives-{os}"))
                    || (os == "osx" && name.contains("natives-macos"))
                {
                    native_jars_to_extract.push(path.clone());
                }
                classpath_entries.push(path);
            }
        }
        if let Some(raw) = lib["natives"][os].as_str() {
            let cls = raw.replace("${arch}", arch_bits(arch));
            let meta = &lib["downloads"]["classifiers"][&cls];
            let coord = maven_name_to_rel_path(&format!("{name}:{cls}"));
            let rel = meta["path"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| coord.as_ref().map(|m| m.0.clone()))
                .ok_or_else(|| AppError::InvalidInput(format!("无效的原生库：{name} {cls}")))?;
            let dest = safe_join_under(&libs_dir, &rel)?;
            if seen_natives.insert(coord.map(|m| m.1).unwrap_or_else(|| rel.clone())) {
                if !verified_cached(&dest, meta)? {
                    let urls = if let Some(url) = meta["url"].as_str().filter(|s| !s.is_empty()) {
                        urls_for(url, mirror)
                    } else {
                        let mut classifier = lib.clone();
                        if let Some(obj) = classifier.as_object_mut() {
                            obj.remove("downloads");
                        }
                        candidate_library_urls(&classifier, &rel, mirror)
                    };
                    missing_downloads.push((dest.clone(), urls, meta.clone()));
                }
                native_jars_to_extract.push(dest);
            }
        }
    }

    if !missing_downloads.is_empty() {
        emit_prog(
            0,
            missing_downloads.len(),
            "正在探测最佳运行库镜像源...".to_string(),
        );
        let policy = ctx.scheduler.policy();
        let _ =
            mirror_router::probe_group(mirror_router::MirrorGroup::Maven, &policy, mirror).await;
        for (_, urls, _) in &mut missing_downloads {
            let taken = std::mem::take(urls);
            *urls = mirror_router::rank_urls(taken, mirror);
        }
    }
    download_resources(ctx, client, missing_downloads, "运行库", &emit_prog).await?;
    ctx.checkpoint().await?;
    if let Some(index) = doc.get("assetIndex") {
        let id = index["id"].as_str().unwrap_or("legacy");
        validate_version_id(id)?;
        let path = safe_join_under(root, &format!("assets/indexes/{id}.json"))?;
        ensure_download(ctx, client, mirror, &path, index).await?;
        let data: Value = serde_json::from_slice(&fs::read(path)?)?;
        let objects = data["objects"]
            .as_object()
            .ok_or_else(|| AppError::Other("资源索引无效".into()))?;
        let mut unique_objects: Vec<(&str, &Value)> = Vec::with_capacity(objects.len());
        let mut hashes = HashSet::with_capacity(objects.len());
        let base = safe_join_under(root, "assets/objects")?;
        for obj in objects.values() {
            let hash = obj["hash"]
                .as_str()
                .filter(|s| installer::valid_hash(s))
                .ok_or_else(|| AppError::InvalidInput("资源索引包含非法 SHA-1".into()))?;
            if hashes.insert(hash) {
                unique_objects.push((hash, obj));
            }
        }
        let mut pending: Vec<(PathBuf, Vec<String>, Value)> = unique_objects
            .into_par_iter()
            .filter_map(|(hash, obj)| {
                let prefix = &hash[..2];
                let rel = format!("{prefix}/{hash}");
                let dest = match safe_join_under(&base, &rel) {
                    Ok(d) => d,
                    Err(e) => return Some(Err(e)),
                };
                match verified_cached(&dest, obj) {
                    Ok(true) => None,
                    Ok(false) => {
                        let urls = installer::ordered_urls(
                            format!("https://resources.download.minecraft.net/{rel}"),
                            format!("{BMCLAPI_BASE}/assets/{rel}"),
                            mirror,
                        );
                        Some(Ok((dest, urls, obj.clone())))
                    }
                    Err(e) => Some(Err(e)),
                }
            })
            .collect::<AppResult<Vec<_>>>()?;
        if !pending.is_empty() {
            let policy = ctx.scheduler.policy();
            let _ =
                mirror_router::probe_group(mirror_router::MirrorGroup::Minecraft, &policy, mirror)
                    .await;
            for (_, urls, _) in &mut pending {
                let taken = std::mem::take(urls);
                *urls = mirror_router::rank_urls(taken, mirror);
            }
        }
        download_resources(ctx, client, pending, "游戏资源文件", &emit_prog).await?;
    }

    ctx.checkpoint().await?;
    Ok((classpath_entries, native_jars_to_extract))
}
