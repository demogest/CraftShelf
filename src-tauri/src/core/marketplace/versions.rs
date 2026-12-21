use super::{
    checked_response, curseforge_cdn_fallback, curseforge_loader_type, network_error,
    sanitize_curseforge_key, scheduled_client, CURSEFORGE_API, MODRINTH_API,
};
use crate::core::download_scheduler::DownloadScheduler;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{MarketDependency, MarketVersionFile, ModLoader};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Return explicit incompatibilities with projects or manifest tokens in the target preset.
pub fn detect_market_incompatibilities(
    installed_project_ids: &HashSet<(String, String)>,
    installed_tokens: &HashSet<String>,
    version: &MarketVersionFile,
) -> Vec<MarketDependency> {
    version
        .dependencies
        .iter()
        .filter(|dep| dep.dependency_type == "incompatible")
        .filter(|dep| {
            (!dep.project_id.is_empty()
                && installed_project_ids.contains(&(dep.source.clone(), dep.project_id.clone())))
                || market_token_matches(installed_tokens, &dep.name)
                || market_token_matches(installed_tokens, &dep.project_id)
        })
        .cloned()
        .collect()
}

fn market_token_matches(tokens: &HashSet<String>, value: &str) -> bool {
    let lower = value.trim().to_lowercase();
    // MarketDependency retains the title but not the slug. Check common manifest
    // spellings of the full title without stripping words or version numbers.
    !lower.is_empty()
        && (tokens.contains(&lower)
            || tokens.contains(&lower.replace(['-', ' '], "_"))
            || tokens.contains(&lower.replace(['_', ' '], "-"))
            || tokens.contains(&lower.replace(['-', '_', ' '], "")))
}

pub async fn get_project_versions(
    scheduler: &DownloadScheduler,
    db: &Database,
    source: &str,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    target_preset_id: Option<&str>,
    cf_api_key: Option<&str>,
) -> AppResult<Vec<MarketVersionFile>> {
    let client = scheduled_client(scheduler)?;

    // Collect installed mod IDs & names in target preset to badge dependencies as `already_installed`
    let mut installed_tokens: HashSet<String> = HashSet::new();
    if let Some(pid) = target_preset_id {
        let summary = db.get_preset_summary(pid)?;
        let loader = loader
            .filter(|s| !matches!(s.trim(), "" | "mixed" | "all"))
            .unwrap_or(&summary.loader);
        let enabled: Vec<_> = db
            .get_preset_mods(pid)?
            .into_iter()
            .filter(|m| m.enabled)
            .collect();
        let has_connector = enabled
            .iter()
            .any(|m| crate::core::analyzer::is_sinytra_connector(&m.mod_info));
        for m in enabled.into_iter().filter(|m| {
            m.mod_info.loader != ModLoader::Unknown
                && crate::core::analyzer::mod_compatible_with_target(
                    &m.mod_info,
                    loader,
                    has_connector,
                )
        }) {
            installed_tokens.insert(m.mod_info.mod_id.to_lowercase());
            installed_tokens.extend(
                m.mod_info
                    .dependencies
                    .iter()
                    .filter(|d| {
                        d.kind == "provides"
                            && crate::core::analyzer::dep_applies_to_target(
                                &m.mod_info,
                                d,
                                loader,
                                has_connector,
                            )
                    })
                    .map(|d| d.mod_id.to_lowercase()),
            );
        }
    }

    let _permit = scheduler.acquire_permit().await;
    if source == "curseforge" {
        let key = cf_api_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AppError::InvalidInput("未配置 CurseForge API Key".into()))?;
        return get_curseforge_versions(
            &client,
            key,
            project_id,
            mc_version,
            loader,
            &installed_tokens,
        )
        .await;
    }

    get_modrinth_versions(&client, project_id, mc_version, loader, &installed_tokens).await
}

pub(crate) async fn get_modrinth_versions(
    client: &Client,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    installed_tokens: &HashSet<String>,
) -> AppResult<Vec<MarketVersionFile>> {
    let mut query_params: Vec<(&str, String)> = Vec::new();
    if let Some(mc) = mc_version.map(str::trim).filter(|s| !s.is_empty()) {
        query_params.push(("game_versions", serde_json::to_string(&vec![mc])?));
    }
    if let Some(l) = loader
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all" && *s != "mixed")
    {
        let norm = match l {
            "forge-legacy" => "forge",
            s if s.eq_ignore_ascii_case("datapack") => "datapack",
            other => other,
        };
        query_params.push(("loaders", serde_json::to_string(&vec![norm])?));
    }

    let resp = client
        .get(format!("{MODRINTH_API}/project/{project_id}/version"))
        .query(&query_params)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("获取 Modrinth 版本列表失败: {e}")))?;
    let resp = checked_response(resp, "Modrinth").await?;

    let arr: Vec<Value> = resp
        .json()
        .await
        .map_err(|e| AppError::Other(format!("解析 Modrinth 版本失败: {e}")))?;

    parse_modrinth_versions(client, project_id, installed_tokens, arr).await
}

type DependencyMetadata = (String, String, Option<String>);

fn modrinth_dependency(dep: &Value) -> Option<(&str, &str)> {
    let kind = dep["dependency_type"].as_str().unwrap_or("optional");
    let id = dep["project_id"].as_str().unwrap_or("");
    if !matches!(kind, "required" | "optional" | "incompatible")
        || (id.is_empty() && dep["version_id"].as_str().is_none())
    {
        return None;
    }
    Some((id, kind))
}

pub(in crate::core) async fn parse_modrinth_versions(
    client: &Client,
    project_id: &str,
    installed_tokens: &HashSet<String>,
    arr: Vec<Value>,
) -> AppResult<Vec<MarketVersionFile>> {
    // Batch-resolve dependency project metadata (name + icon) in one call
    let mut dep_ids: HashSet<String> = HashSet::new();
    for v in arr.iter().take(30) {
        if let Some(deps) = v.get("dependencies").and_then(|d| d.as_array()) {
            for (pid, _) in deps.iter().filter_map(modrinth_dependency) {
                if !pid.is_empty() {
                    dep_ids.insert(pid.to_string());
                }
            }
        }
    }

    let mut dep_meta = HashMap::new();
    if !dep_ids.is_empty() {
        let ids_vec: Vec<String> = dep_ids.into_iter().collect();
        for chunk in ids_vec.chunks(100) {
            let resp = client
                .get(format!("{MODRINTH_API}/projects"))
                .query(&[("ids", serde_json::to_string(chunk)?)])
                .send()
                .await
                .map_err(network_error)?;
            let projs = checked_response(resp, "Modrinth")
                .await?
                .json::<Vec<Value>>()
                .await
                .map_err(network_error)?;
            for p in projs {
                if let Some(pid) = p.get("id").and_then(|v| v.as_str()) {
                    let title = p
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or(pid)
                        .to_string();
                    let slug = p
                        .get("slug")
                        .and_then(|v| v.as_str())
                        .unwrap_or(pid)
                        .to_string();
                    let icon = p
                        .get("icon_url")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string());
                    dep_meta.insert(pid.to_string(), (title, slug, icon));
                }
            }
        }
    }

    Ok(modrinth_version_files(
        project_id,
        installed_tokens,
        arr,
        &dep_meta,
    ))
}

pub(super) fn modrinth_version_files(
    project_id: &str,
    installed_tokens: &HashSet<String>,
    arr: Vec<Value>,
    dep_meta: &HashMap<String, DependencyMetadata>,
) -> Vec<MarketVersionFile> {
    let mut out = Vec::new();
    for v in arr.into_iter().take(30) {
        let Some(ver_id) = v.get("id").and_then(|x| x.as_str()) else {
            continue;
        };
        let files = v.get("files").and_then(|x| x.as_array());
        let primary = files.and_then(|list| {
            list.iter()
                .find(|f| f.get("primary").and_then(|p| p.as_bool()) == Some(true))
                .or_else(|| list.first())
        });
        let Some(file_obj) = primary else {
            continue;
        };
        let file_name = file_obj
            .get("filename")
            .and_then(|x| x.as_str())
            .unwrap_or("mod.jar")
            .to_string();
        let download_url = file_obj
            .get("url")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string());
        let file_size = file_obj.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
        let sha512 = file_obj
            .get("hashes")
            .and_then(|h| h.get("sha512"))
            .and_then(|x| x.as_str())
            .map(|s| s.to_string());

        let mut dependencies = Vec::new();
        if let Some(deps) = v.get("dependencies").and_then(|x| x.as_array()) {
            for dep in deps {
                let Some((dpid, dtype)) = modrinth_dependency(dep) else {
                    continue;
                };
                let dvid = dep
                    .get("version_id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let (dname, dslug, dicon) = dep_meta
                    .get(dpid)
                    .cloned()
                    .unwrap_or_else(|| (dpid.to_string(), dpid.to_string(), None));
                let already = market_token_matches(installed_tokens, &dname)
                    || market_token_matches(installed_tokens, &dslug);
                dependencies.push(MarketDependency {
                    source: "modrinth".to_string(),
                    project_id: dpid.to_string(),
                    version_id: dvid,
                    name: dname,
                    icon_url: dicon,
                    dependency_type: dtype.to_string(),
                    already_installed: already,
                });
            }
        }

        out.push(MarketVersionFile {
            source: "modrinth".to_string(),
            project_id: project_id.to_string(),
            version_id: ver_id.to_string(),
            name: v
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or(&file_name)
                .to_string(),
            version_number: v
                .get("version_number")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            release_type: v
                .get("version_type")
                .and_then(|x| x.as_str())
                .unwrap_or("release")
                .to_string(),
            file_name,
            download_url,
            file_size,
            sha512,
            date_published: v
                .get("date_published")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            game_versions: v
                .get("game_versions")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|i| i.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            loaders: v
                .get("loaders")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|i| i.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default(),
            dependencies,
        });
    }

    out
}

pub(crate) async fn get_curseforge_versions(
    client: &Client,
    api_key: &str,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    installed_tokens: &HashSet<String>,
) -> AppResult<Vec<MarketVersionFile>> {
    let mut params: Vec<(&str, String)> = vec![("pageSize", "30".to_string())];
    if let Some(mc) = mc_version.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(("gameVersion", mc.to_string()));
    }
    if let Some(l) = loader {
        if let Some(lt) = curseforge_loader_type(l) {
            params.push(("modLoaderType", lt.to_string()));
        }
    }

    let clean_key = sanitize_curseforge_key(api_key);
    let resp = client
        .get(format!("{CURSEFORGE_API}/mods/{project_id}/files"))
        .header("x-api-key", &clean_key)
        .header("Accept", "application/json")
        .query(&params)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("获取 CurseForge 文件列表失败: {e}")))?;
    let resp = checked_response(resp, "CurseForge").await?;

    let doc: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Other(format!("解析 CurseForge 文件失败: {e}")))?;
    let arr = doc["data"]
        .as_array()
        .cloned()
        .ok_or_else(|| AppError::Other("CurseForge 缺少文件列表".into()))?;

    parse_curseforge_versions(client, project_id, installed_tokens, arr, &clean_key).await
}

fn curseforge_dependency(dep: &Value) -> Option<(u64, &'static str)> {
    let kind = match dep["relationType"].as_u64()? {
        2 => "optional",
        3 => "required",
        5 => "incompatible",
        _ => return None,
    };
    Some((dep["modId"].as_u64()?, kind))
}

async fn parse_curseforge_versions(
    client: &Client,
    project_id: &str,
    installed_tokens: &HashSet<String>,
    arr: Vec<Value>,
    clean_key: &str,
) -> AppResult<Vec<MarketVersionFile>> {
    // Collect dependency mod IDs to resolve titles/icons in one batch POST
    let mut dep_ids: HashSet<u64> = HashSet::new();
    for f in &arr {
        if let Some(deps) = f.get("dependencies").and_then(|d| d.as_array()) {
            dep_ids.extend(
                deps.iter()
                    .filter_map(curseforge_dependency)
                    .map(|(id, _)| id),
            );
        }
    }

    let mut dep_meta = HashMap::new();
    if !dep_ids.is_empty() {
        let ids_vec: Vec<u64> = dep_ids.into_iter().collect();
        for chunk in ids_vec.chunks(100) {
            let resp = client
                .post(format!("{CURSEFORGE_API}/mods"))
                .header("x-api-key", clean_key)
                .json(&json!({"modIds":chunk}))
                .send()
                .await
                .map_err(network_error)?;
            let doc = checked_response(resp, "CurseForge")
                .await?
                .json::<Value>()
                .await
                .map_err(network_error)?;
            let list = doc["data"]
                .as_array()
                .ok_or_else(|| AppError::Other("CurseForge 缺少 data".into()))?;
            for m in list {
                if let Some(mid) = m.get("id").and_then(|v| v.as_u64()) {
                    let name = m
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Unknown")
                        .to_string();
                    let slug = m
                        .get("slug")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let icon = m
                        .get("logo")
                        .and_then(|l| l.get("thumbnailUrl"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    dep_meta.insert(mid, (name, slug, icon));
                }
            }
        }
    }

    Ok(curseforge_version_files(
        project_id,
        installed_tokens,
        arr,
        &dep_meta,
    ))
}

pub(super) fn curseforge_version_files(
    project_id: &str,
    installed_tokens: &HashSet<String>,
    arr: Vec<Value>,
    dep_meta: &HashMap<u64, DependencyMetadata>,
) -> Vec<MarketVersionFile> {
    let mut out = Vec::new();
    for f in arr {
        let Some(fid) = f.get("id").and_then(|v| v.as_u64()) else {
            continue;
        };
        let file_name = f
            .get("fileName")
            .and_then(|v| v.as_str())
            .unwrap_or("mod.jar")
            .to_string();
        let display_name = f
            .get("displayName")
            .and_then(|v| v.as_str())
            .unwrap_or(&file_name)
            .to_string();
        let download_url = f
            .get("downloadUrl")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .or_else(|| Some(curseforge_cdn_fallback(fid, &file_name)));

        let release_type = match f.get("releaseType").and_then(|v| v.as_u64()).unwrap_or(1) {
            1 => "release",
            2 => "beta",
            _ => "alpha",
        }
        .to_string();

        let raw_gvs: Vec<String> = f
            .get("gameVersions")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        let mut game_versions = Vec::new();
        let mut loaders = Vec::new();
        for token in raw_gvs {
            let lower = token.to_lowercase();
            if ["fabric", "forge", "neoforge", "quilt"].contains(&lower.as_str()) {
                loaders.push(lower);
            } else if token
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
            {
                game_versions.push(token);
            }
        }

        let mut dependencies = Vec::new();
        if let Some(deps) = f.get("dependencies").and_then(|d| d.as_array()) {
            for (mid, kind) in deps.iter().filter_map(curseforge_dependency) {
                let (dname, dslug, dicon) = dep_meta
                    .get(&mid)
                    .cloned()
                    .unwrap_or_else(|| (format!("CurseForge #{mid}"), String::new(), None));
                let already = market_token_matches(installed_tokens, &dname)
                    || market_token_matches(installed_tokens, &dslug);
                dependencies.push(MarketDependency {
                    source: "curseforge".to_string(),
                    project_id: mid.to_string(),
                    version_id: None,
                    name: dname,
                    icon_url: dicon,
                    dependency_type: kind.into(),
                    already_installed: already,
                });
            }
        }

        out.push(MarketVersionFile {
            source: "curseforge".to_string(),
            project_id: project_id.to_string(),
            version_id: fid.to_string(),
            name: display_name,
            version_number: file_name.clone(),
            release_type,
            file_name,
            download_url,
            file_size: f.get("fileLength").and_then(|v| v.as_u64()).unwrap_or(0),
            sha512: None,
            date_published: f
                .get("fileDate")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            game_versions,
            loaders,
            dependencies,
        });
    }

    out
}

pub(super) async fn version_document(
    client: &Client,
    source: &str,
    pid: &str,
    vid: &str,
    key: Option<&str>,
) -> AppResult<Value> {
    let valid_id = |id: &str| {
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    if !valid_id(vid) || (!pid.is_empty() && !valid_id(pid)) {
        return Err(AppError::InvalidInput("无效项目或版本 ID".into()));
    }
    let (request, service) =
        match source {
            "modrinth" => (
                client.get(format!("{MODRINTH_API}/version/{vid}")),
                "Modrinth",
            ),
            "curseforge" => (
                client
                    .get(format!("{CURSEFORGE_API}/mods/{pid}/files/{vid}"))
                    .header(
                        "x-api-key",
                        sanitize_curseforge_key(key.ok_or_else(|| {
                            AppError::InvalidInput("缺少 CurseForge API Key".into())
                        })?),
                    ),
                "CurseForge",
            ),
            _ => return Err(AppError::InvalidInput("未知下载平台".into())),
        };
    let resp = request.send().await.map_err(network_error)?;
    let mut doc: Value = checked_response(resp, service)
        .await?
        .json()
        .await
        .map_err(network_error)?;
    if source == "curseforge" {
        doc = doc["data"].take();
        if doc["id"].as_u64().map(|v| v.to_string()).as_deref() != Some(vid)
            || doc["modId"].as_u64().map(|v| v.to_string()).as_deref() != Some(pid)
        {
            return Err(AppError::Other("CurseForge 文件不属于指定项目".into()));
        }
    } else if doc["id"] != vid || (!pid.is_empty() && doc["project_id"] != pid) {
        return Err(AppError::Other("Modrinth 版本不属于指定项目".into()));
    }
    Ok(doc)
}

pub(crate) async fn pinned_version(
    client: &Client,
    source: &str,
    pid: &str,
    vid: &str,
    key: Option<&str>,
) -> AppResult<MarketVersionFile> {
    let doc = version_document(client, source, pid, vid, key).await?;
    let installed = HashSet::new();
    let versions = if source == "curseforge" {
        parse_curseforge_versions(
            client,
            pid,
            &installed,
            vec![doc],
            &sanitize_curseforge_key(key.unwrap_or_default()),
        )
        .await?
    } else {
        let actual = doc["project_id"]
            .as_str()
            .ok_or_else(|| AppError::Other("版本缺少项目 ID".into()))?
            .to_owned();
        parse_modrinth_versions(client, &actual, &installed, vec![doc]).await?
    };
    versions
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("版本 {vid} 缺少可下载文件")))
}
