use super::resources::ensure_download;
use super::{merge_version_docs, RunningGameRegistry};
use crate::core::task_manager::TaskHandle;
use crate::core::version_installer::{self as installer, urls_for, verified, DownloadContext};
use crate::core::version_scanner::{safe_join_under, validate_version_id, version_dir};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;

pub(crate) fn validate_metadata_paths(root: &Path, doc: &Value) -> AppResult<()> {
    if !doc.is_object() {
        return Err(AppError::InvalidInput("无效版本配置".into()));
    }
    for field in [
        doc.get("jar"),
        doc.get("inheritsFrom"),
        doc["assetIndex"].get("id"),
    ]
    .into_iter()
    .flatten()
    {
        validate_version_id(field.as_str().unwrap_or(""))?;
    }
    let libs = safe_join_under(root, "libraries")?;
    for lib in doc["libraries"].as_array().into_iter().flatten() {
        let downloads = &lib["downloads"];
        for item in downloads.get("artifact").into_iter().chain(
            downloads["classifiers"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values()),
        ) {
            if let Some(path) = item.get("path") {
                safe_join_under(&libs, path.as_str().unwrap_or(""))?;
            }
        }
    }
    Ok(())
}

fn load_valid_local_version_json(root: &Path, path: &Path) -> Option<Value> {
    if !path.is_file() {
        return None;
    }
    let raw = fs::read(path).ok()?;
    let parsed: Value = serde_json::from_slice(&raw).ok()?;
    if !parsed.is_object() {
        return None;
    }
    validate_metadata_paths(root, &parsed).ok()?;
    Some(parsed)
}

pub(super) async fn resolve_versions(
    ctx: &DownloadContext,
    client: &Client,
    root: &Path,
    id: &str,
    child: Value,
    mirror: &str,
) -> AppResult<Vec<Value>> {
    resolve_versions_inner(ctx, client, root, id, child, mirror, false).await
}

async fn resolve_versions_inner(
    ctx: &DownloadContext,
    client: &Client,
    root: &Path,
    id: &str,
    child: Value,
    mirror: &str,
    repair_corrupt_parents: bool,
) -> AppResult<Vec<Value>> {
    let mut seen = HashSet::from([id.to_lowercase()]);
    let mut docs = vec![child];
    while let Some(parent) = docs
        .last()
        .and_then(|doc| doc["inheritsFrom"].as_str())
        .map(str::to_owned)
    {
        if !seen.insert(parent.to_lowercase()) {
            return Err(AppError::InvalidInput(format!(
                "检测到版本循环继承：{parent}"
            )));
        }
        if docs.len() > 5 {
            return Err(AppError::InvalidInput("版本继承超过 5 层".into()));
        }
        let path = safe_join_under(&version_dir(root, &parent)?, &format!("{parent}.json"))?;
        let mut doc: Value = if repair_corrupt_parents {
            match load_valid_local_version_json(root, &path) {
                Some(valid) => valid,
                None => {
                    ctx.checkpoint().await?;
                    let entry = installer::fetch_mc_versions(client, mirror, Some((ctx, root)))
                        .await?
                        .into_iter()
                        .find(|v| v.id == parent)
                        .ok_or_else(|| AppError::NotFound(format!("缺少父版本配置：{parent}")))?;
                    installer::fetch_json_cancellable(
                        client,
                        &urls_for(&entry.url, mirror),
                        Some((ctx, root)),
                    )
                    .await?
                }
            }
        } else if path.is_file() {
            serde_json::from_slice(&fs::read(path)?)?
        } else {
            ctx.checkpoint().await?;
            let entry = installer::fetch_mc_versions(client, mirror, Some((ctx, root)))
                .await?
                .into_iter()
                .find(|v| v.id == parent)
                .ok_or_else(|| AppError::NotFound(format!("缺少父版本配置：{parent}")))?;
            installer::fetch_json_cancellable(
                client,
                &urls_for(&entry.url, mirror),
                Some((ctx, root)),
            )
            .await?
        };
        if !doc.is_object() {
            return Err(AppError::InvalidInput(format!("无效父版本：{parent}")));
        }
        doc["id"] = json!(parent);
        docs.push(doc);
    }
    for doc in &docs {
        validate_metadata_paths(root, doc)?;
    }
    docs.reverse();
    Ok(docs)
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairVersionAssetsResult {
    pub version_id: String,
    pub repaired_version_json: bool,
    pub repaired_parent_jsons: usize,
    pub repaired_client_jar: bool,
    pub repaired_asset_index: bool,
    pub repaired_libraries_dir: bool,
}

fn write_version_json_atomic(path: &Path, doc: &Value) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    let payload = serde_json::to_vec_pretty(doc)?;
    if let Err(e) = fs::write(&tmp, payload).and_then(|_| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// Verify and repair missing version metadata (for vanilla or missing inherited parent JSON),
/// client JAR, asset index JSON, and libraries directory for a game version via `DownloadScheduler`.
pub(crate) async fn repair_version_assets(
    db: &Database,
    storage: &crate::core::storage::CasStorage,
    running: &RunningGameRegistry,
    game_root_id: Option<&str>,
    version_id: &str,
    ctx: &DownloadContext,
    task: &Arc<TaskHandle>,
) -> AppResult<RepairVersionAssetsResult> {
    let ver_id = version_id.trim();
    validate_version_id(ver_id)?;
    let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
    let root_id = game_root_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(cfg.active_game_root_id.as_deref())
        .ok_or_else(|| AppError::NotFound("未配置游戏根目录，无法修复版本文件".into()))?;
    let root_record = db
        .list_saved_game_roots()?
        .into_iter()
        .find(|r| r.id == root_id)
        .ok_or_else(|| AppError::NotFound(format!("未找到游戏根目录：{root_id}")))?;
    let root = std::path::absolute(root_record.path.trim())?;
    crate::core::destructive_guard::ensure_version_not_running(
        running,
        &root,
        ver_id,
        "修复版本文件",
    )?;

    let emit_prog = |current: usize, total: usize, label: String| {
        task.set_progress(current, total, label, Some("repair".into()), None, None);
    };
    emit_prog(1, 5, format!("正在检查版本 {ver_id} 元数据…"));

    let mirror = db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT_LAUNCHER)?;
    let mut outcome = RepairVersionAssetsResult {
        version_id: ver_id.to_owned(),
        ..Default::default()
    };

    let ver_dir = version_dir(&root, ver_id)?;
    let json_path = safe_join_under(&ver_dir, &format!("{ver_id}.json"))?;
    let child_doc: Value = match load_valid_local_version_json(&root, &json_path) {
        Some(parsed) => parsed,
        None => {
            ctx.checkpoint().await?;
            let entry = installer::fetch_mc_versions(&client, &mirror, Some((ctx, &root)))
                .await?
                .into_iter()
                .find(|v| v.id == ver_id)
                .ok_or_else(|| {
                    AppError::NotFound(format!(
                        "未找到或无法解析 {ver_id} 的本地版本配置，且该版本不是官方原版 ID；请通过「安装版本」重新安装。"
                    ))
                })?;
            let mut fetched = installer::fetch_json_cancellable(
                &client,
                &urls_for(&entry.url, &mirror),
                Some((ctx, &root)),
            )
            .await?;
            if !fetched.is_object() {
                return Err(AppError::InvalidInput(format!(
                    "远端版本配置无效：{ver_id}"
                )));
            }
            fetched["id"] = json!(ver_id);
            validate_metadata_paths(&root, &fetched)?;
            write_version_json_atomic(&json_path, &fetched)?;
            outcome.repaired_version_json = true;
            fetched
        }
    };

    emit_prog(2, 5, format!("正在校验 {ver_id} 继承链…"));
    let docs =
        resolve_versions_inner(ctx, &client, &root, ver_id, child_doc, &mirror, true).await?;
    for doc in &docs {
        if let Some(id) = doc["id"].as_str() {
            if id != ver_id {
                let parent_path = safe_join_under(&version_dir(&root, id)?, &format!("{id}.json"))?;
                if load_valid_local_version_json(&root, &parent_path).is_none() {
                    write_version_json_atomic(&parent_path, doc)?;
                    outcome.repaired_parent_jsons += 1;
                }
            }
        }
    }

    let mut merged = docs
        .first()
        .cloned()
        .ok_or_else(|| AppError::Other("缺少版本配置".into()))?;
    for child in docs.iter().skip(1) {
        merged = merge_version_docs(&merged, child);
    }

    let strict_meta = |meta: &Value| -> Value {
        let mut cloned = meta.clone();
        if let Some(obj) = cloned.as_object_mut() {
            obj.insert("strictHash".into(), json!(true));
        }
        cloned
    };

    let jar_id = merged["jar"].as_str().unwrap_or(ver_id);
    let client_jar = safe_join_under(&version_dir(&root, jar_id)?, &format!("{jar_id}.jar"))?;
    let client_meta = &merged["downloads"]["client"];
    if !verified(&client_jar, client_meta)? {
        emit_prog(3, 5, format!("正在补全客户端文件 {jar_id}.jar…"));
        ensure_download(
            ctx,
            &client,
            &mirror,
            &client_jar,
            &strict_meta(client_meta),
        )
        .await?;
        outcome.repaired_client_jar = true;
    }

    let libs_dir = safe_join_under(&root, "libraries")?;
    if merged["libraries"]
        .as_array()
        .is_some_and(|libs| !libs.is_empty())
        && !libs_dir.is_dir()
    {
        emit_prog(4, 5, "正在创建依赖库目录…".into());
        fs::create_dir_all(&libs_dir)?;
        outcome.repaired_libraries_dir = true;
    }

    if let Some(index) = merged.get("assetIndex") {
        if let Some(index_id) = index["id"].as_str() {
            validate_version_id(index_id)?;
            let index_path = safe_join_under(&root, &format!("assets/indexes/{index_id}.json"))?;
            if !verified(&index_path, index)? {
                emit_prog(5, 5, format!("正在补全资源索引 {index_id}.json…"));
                ensure_download(ctx, &client, &mirror, &index_path, &strict_meta(index)).await?;
                outcome.repaired_asset_index = true;
            }
        }
    }

    Ok(outcome)
}
