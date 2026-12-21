use super::{
    checked_response, sanitize_curseforge_key, scheduled_client, CURSEFORGE_API, MODRINTH_API,
};
use crate::core::cn_mod_dict::expand_cn_query;
use crate::core::download_scheduler::DownloadScheduler;
use crate::error::{AppError, AppResult};
use crate::models::{MarketProject, MarketSearchRequest, MarketSearchResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashSet;

pub fn curseforge_class_id(project_type: &str) -> u32 {
    match project_type {
        "modpack" => 4471,
        "datapack" => 6945,
        "shader" => 6552,
        "resourcepack" => 12,
        _ => 6, // Mods
    }
}

pub fn curseforge_loader_type(loader: &str) -> Option<u32> {
    match loader.trim().to_lowercase().as_str() {
        "forge" | "forge-legacy" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

pub fn curseforge_cdn_fallback(file_id: u64, file_name: &str) -> String {
    let head = file_id / 1000;
    let tail = file_id % 1000;
    let mut encoded = String::new();
    for b in file_name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    format!("https://edge.forgecdn.net/files/{head}/{tail}/{encoded}")
}

pub fn parse_modrinth_hit(hit: &Value, default_type: &str) -> Option<MarketProject> {
    let id = hit
        .get("project_id")
        .or_else(|| hit.get("id"))?
        .as_str()?
        .to_string();
    let slug = hit
        .get("slug")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_string();
    let name = hit
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or(&slug)
        .to_string();
    let summary = hit
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let author = hit
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown")
        .to_string();
    let icon_url = hit
        .get("icon_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let downloads = hit.get("downloads").and_then(|v| v.as_u64()).unwrap_or(0);
    let follows = hit
        .get("follows")
        .or_else(|| hit.get("followers"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let updated_at = hit
        .get("date_modified")
        .or_else(|| hit.get("updated"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let categories: Vec<String> = hit
        .get("display_categories")
        .or_else(|| hit.get("categories"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let known_loaders = [
        "fabric", "forge", "neoforge", "quilt", "iris", "optifine", "datapack",
    ];
    // Search hits can split loader tags between fields, even when display_categories omits them.
    let mut loaders = Vec::new();
    for tag in ["loaders", "categories", "display_categories"]
        .iter()
        .filter_map(|key| hit.get(*key)?.as_array())
        .flatten()
        .filter_map(Value::as_str)
    {
        let loader = tag.to_ascii_lowercase();
        if known_loaders.contains(&loader.as_str()) && !loaders.contains(&loader) {
            loaders.push(loader);
        }
    }

    let game_versions: Vec<String> = hit
        .get("game_versions")
        .or_else(|| hit.get("versions"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let mut ptype = hit
        .get("project_type")
        .and_then(Value::as_str)
        .unwrap_or(default_type);
    if matches!(ptype, "mod" | "datapack") && matches!(default_type, "mod" | "datapack") {
        let pack_tag = loaders.iter().any(|l| l == "datapack");
        if pack_tag || ptype == "datapack" || default_type == "datapack" {
            if !pack_tag {
                loaders.push("datapack".into());
            }
            let has_mod = loaders
                .iter()
                .any(|l| matches!(l.as_str(), "fabric" | "forge" | "neoforge" | "quilt"));
            ptype = if has_mod && default_type == "mod" {
                "mod"
            } else {
                "datapack"
            };
        }
    }
    let url_seg = match ptype {
        "modpack" => "modpack",
        "datapack" => "datapack",
        "plugin" => "plugin",
        "shader" => "shader",
        "resourcepack" => "resourcepack",
        _ => "mod",
    };

    Some(MarketProject {
        source: "modrinth".to_string(),
        id,
        slug: slug.clone(),
        name,
        summary,
        author,
        icon_url,
        downloads,
        follows,
        updated_at,
        categories,
        loaders,
        game_versions,
        project_type: ptype.into(),
        page_url: format!("https://modrinth.com/{url_seg}/{slug}"),
    })
}

pub fn parse_curseforge_mod(item: &Value, project_type: &str) -> Option<MarketProject> {
    let id_num = item.get("id")?.as_u64()?;
    let id = id_num.to_string();
    let slug = item
        .get("slug")
        .and_then(|v| v.as_str())
        .unwrap_or(&id)
        .to_string();
    let name = item
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&slug)
        .to_string();
    let summary = item
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let author = item
        .get("authors")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|a| a.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown")
        .to_string();
    let icon_url = item
        .get("logo")
        .and_then(|l| l.get("thumbnailUrl").or_else(|| l.get("url")))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let downloads = item
        .get("downloadCount")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let follows = item
        .get("thumbsUpCount")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let updated_at = item
        .get("dateModified")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let categories: Vec<String> = item
        .get("categories")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    c.get("name")
                        .and_then(|n| n.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default();

    let mut loader_set = HashSet::new();
    let mut ver_set = Vec::new();
    if let Some(indexes) = item.get("latestFilesIndexes").and_then(|v| v.as_array()) {
        for idx in indexes {
            if let Some(gv) = idx.get("gameVersion").and_then(|v| v.as_str()) {
                if !ver_set.iter().any(|x| x == gv) {
                    ver_set.push(gv.to_string());
                }
            }
            if let Some(lt) = idx.get("modLoader").and_then(|v| v.as_u64()) {
                let lname = match lt {
                    1 => Some("forge"),
                    4 => Some("fabric"),
                    5 => Some("quilt"),
                    6 => Some("neoforge"),
                    _ => None,
                };
                if let Some(n) = lname {
                    loader_set.insert(n.to_string());
                }
            }
        }
    }

    let section = match project_type {
        "modpack" => "modpacks",
        "datapack" => "data-packs",
        "shader" => "shaders",
        "resourcepack" => "texture-packs",
        _ => "mc-mods",
    };
    let page_url = item
        .get("links")
        .and_then(|l| l.get("websiteUrl"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/{section}/{slug}"));

    Some(MarketProject {
        source: "curseforge".to_string(),
        id,
        slug,
        name,
        summary,
        author,
        icon_url,
        downloads,
        follows,
        updated_at,
        categories,
        loaders: loader_set.into_iter().collect(),
        game_versions: ver_set,
        project_type: project_type.to_string(),
        page_url,
    })
}

pub(super) fn modrinth_search_facets(req: &MarketSearchRequest) -> Vec<Vec<String>> {
    // Modrinth v2 also indexes datapacks as mods. A single facet group is an OR.
    let mut facets = if req.project_type == "datapack" {
        vec![vec![
            "categories:datapack".into(),
            "project_type:datapack".into(),
        ]]
    } else {
        vec![vec![format!("project_type:{}", req.project_type)]]
    };
    if let Some(mc) = req
        .mc_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        facets.push(vec![format!("versions:{mc}")]);
    }
    if matches!(req.project_type.as_str(), "mod" | "modpack") {
        if let Some(loader) = req
            .loader
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all" && *s != "mixed")
        {
            let norm = if loader == "forge-legacy" {
                "forge"
            } else {
                loader
            };
            facets.push(vec![format!("categories:{norm}")]);
        }
    }

    facets
}

async fn search_modrinth(
    client: &Client,
    req: &MarketSearchRequest,
    effective_query: &str,
) -> AppResult<(Vec<MarketProject>, usize)> {
    let facets = modrinth_search_facets(req);
    let index = match req.sort_by.as_str() {
        "downloads" => "downloads",
        "updated" => "updated",
        "follows" => "follows",
        _ => "relevance",
    };
    let page_size = req.page_size.clamp(1, 40);
    let offset = req.page.saturating_sub(1).saturating_mul(page_size);
    let facets_str = serde_json::to_string(&facets)?;

    let resp = client
        .get(format!("{MODRINTH_API}/search"))
        .query(&[
            ("query", effective_query),
            ("facets", facets_str.as_str()),
            ("index", index),
            ("limit", &page_size.to_string()),
            ("offset", &offset.to_string()),
        ])
        .send()
        .await
        .map_err(|e| AppError::Other(format!("Modrinth 搜索失败: {e}")))?;
    let resp = checked_response(resp, "Modrinth").await?;

    let doc: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Other(format!("解析 Modrinth 搜索结果失败: {e}")))?;
    let total = doc.get("total_hits").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let items = doc
        .get("hits")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|h| parse_modrinth_hit(h, &req.project_type))
                .collect()
        })
        .ok_or_else(|| AppError::Other("Modrinth 搜索响应缺少结果列表".into()))?;

    Ok((items, total))
}

pub(super) const CF_SEARCH_LIMIT: usize = 10_000;
// At most ten sequential 40-result requests per source for a merged page.
pub(super) const COMBINED_SEARCH_LIMIT: usize = 400;

pub(super) fn search_window(
    page: usize,
    page_size: usize,
    limit: usize,
) -> AppResult<(usize, usize)> {
    let size = page_size.clamp(1, 40);
    let offset = page.saturating_sub(1).saturating_mul(size);
    if offset >= limit {
        return Err(AppError::InvalidInput(format!(
            "搜索仅支持前 {limit} 条结果，请缩小搜索范围"
        )));
    }
    Ok((offset, size.min(limit - offset)))
}

pub(super) fn curseforge_search_params(
    req: &MarketSearchRequest,
    effective_query: &str,
) -> AppResult<Vec<(&'static str, String)>> {
    let class_id = curseforge_class_id(&req.project_type);
    let sort_field = match req.sort_by.as_str() {
        "downloads" => "6",
        "updated" => "3",
        "follows" => "2",
        _ => "1",
    };
    let (index, page_size) = search_window(req.page, req.page_size, CF_SEARCH_LIMIT)?;

    let mut params: Vec<(&str, String)> = vec![
        ("gameId", "432".to_string()),
        ("classId", class_id.to_string()),
        ("sortField", sort_field.to_string()),
        ("sortOrder", "desc".to_string()),
        ("index", index.to_string()),
        ("pageSize", page_size.to_string()),
    ];
    if !effective_query.trim().is_empty() {
        params.push(("searchFilter", effective_query.trim().to_string()));
    }
    if let Some(mc) = req
        .mc_version
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        params.push(("gameVersion", mc.to_string()));
    }
    if matches!(req.project_type.as_str(), "mod" | "modpack") {
        if let Some(loader) = req.loader.as_deref() {
            if let Some(lt) = curseforge_loader_type(loader) {
                params.push(("modLoaderType", lt.to_string()));
            }
        }
    }

    Ok(params)
}

async fn search_curseforge(
    client: &Client,
    api_key: &str,
    req: &MarketSearchRequest,
    effective_query: &str,
) -> AppResult<(Vec<MarketProject>, usize)> {
    let params = curseforge_search_params(req, effective_query)?;
    let clean_key = sanitize_curseforge_key(api_key);
    let resp = client
        .get(format!("{CURSEFORGE_API}/mods/search"))
        .header("x-api-key", &clean_key)
        .header("Accept", "application/json")
        .query(&params)
        .send()
        .await
        .map_err(|e| AppError::Other(format!("CurseForge 搜索失败: {e}")))?;

    let resp = checked_response(resp, "CurseForge").await?;
    let doc: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Other(format!("解析 CurseForge 搜索结果失败: {e}")))?;
    let total = doc
        .get("pagination")
        .and_then(|p| p.get("totalCount"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let items = doc
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| parse_curseforge_mod(m, &req.project_type))
                .collect()
        })
        .ok_or_else(|| AppError::Other("CurseForge 搜索响应缺少结果列表".into()))?;

    Ok((items, total))
}

// A global page may consist entirely of one source. Fetch each sorted prefix
// through the requested end before applying the global offset exactly once.
async fn search_source(
    client: &Client,
    req: &MarketSearchRequest,
    query: &str,
    key: Option<&str>,
    combined_end: Option<usize>,
) -> AppResult<(Vec<MarketProject>, usize)> {
    let mut page = req.clone();
    if let Some(end) = combined_end {
        page.page = 1;
        page.page_size = end.min(40);
    }
    let mut items = Vec::new();
    loop {
        let (batch, total) = match key {
            Some(k) => search_curseforge(client, k, &page, query).await?,
            None => search_modrinth(client, &page, query).await?,
        };
        let empty = batch.is_empty();
        items.extend(batch);
        if empty
            || combined_end
                .is_none_or(|end| page.page.saturating_mul(page.page_size) >= total.min(end))
        {
            return Ok((items, total));
        }
        page.page += 1;
    }
}

pub(super) fn merge_page(
    mr_items: Vec<MarketProject>,
    cf_items: Vec<MarketProject>,
    sort: &str,
    offset: usize,
    size: usize,
) -> Vec<MarketProject> {
    let mut items = Vec::with_capacity(mr_items.len() + cf_items.len());
    if sort == "downloads" {
        items.extend(mr_items);
        items.extend(cf_items);
        items.sort_by_key(|item| std::cmp::Reverse(item.downloads));
    } else if sort == "updated" {
        items.extend(mr_items);
        items.extend(cf_items);
        items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    } else {
        // Interleave Modrinth and CurseForge relevance results fairly
        let mut i = 0;
        let mut j = 0;
        while i < mr_items.len() || j < cf_items.len() {
            if i < mr_items.len() {
                items.push(mr_items[i].clone());
                i += 1;
            }
            if j < cf_items.len() {
                items.push(cf_items[j].clone());
                j += 1;
            }
        }
    }

    items.into_iter().skip(offset).take(size).collect()
}

pub async fn search_market(
    scheduler: &DownloadScheduler,
    req: &MarketSearchRequest,
    cf_api_key: Option<&str>,
) -> AppResult<MarketSearchResult> {
    search_with_client(
        &scheduled_client(scheduler)?,
        req,
        cf_api_key,
        Some(scheduler),
    )
    .await
}

pub(crate) async fn search_with_client(
    client: &Client,
    req: &MarketSearchRequest,
    cf_api_key: Option<&str>,
    scheduler: Option<&DownloadScheduler>,
) -> AppResult<MarketSearchResult> {
    let cf_key = cf_api_key.map(str::trim).filter(|s| !s.is_empty());
    let curseforge_enabled = cf_key.is_some();

    let expanded_query = expand_cn_query(&req.query);
    let effective_query = expanded_query.as_deref().unwrap_or(req.query.trim());

    let want_modrinth = req.source == "all" || req.source == "modrinth";
    let want_cf = req.source == "all" || req.source == "curseforge";

    let mut warnings = Vec::new();
    if req.source == "curseforge" && cf_key.is_none() {
        return Ok(MarketSearchResult {
            items: Vec::new(),
            total_hits: 0,
            expanded_query,
            curseforge_enabled: false,
            warnings: vec![
                "尚未配置 CurseForge API Key：请在右上角配置免费 API Key 后即可启用 CurseForge 检索。".into(),
            ],
        });
    }

    let combined = req.source == "all" && curseforge_enabled;
    let (offset, size) = if combined {
        search_window(req.page, req.page_size, COMBINED_SEARCH_LIMIT)?
    } else {
        (0, req.page_size.clamp(1, 40))
    };
    let combined_end = combined.then_some(offset + size);
    let modrinth_fut = async {
        if want_modrinth {
            let _permit = if let Some(s) = scheduler {
                Some(s.acquire_permit().await)
            } else {
                None
            };
            Some(search_source(client, req, effective_query, None, combined_end).await)
        } else {
            None
        }
    };
    let cf_fut = async {
        if want_cf {
            if let Some(key) = cf_key {
                let _permit = if let Some(s) = scheduler {
                    Some(s.acquire_permit().await)
                } else {
                    None
                };
                Some(search_source(client, req, effective_query, Some(key), combined_end).await)
            } else {
                None
            }
        } else {
            None
        }
    };

    // Dependency resolution owns one scheduler permit across both lookups.
    let (mr_res, cf_res) = if scheduler.is_some() {
        futures_util::join!(modrinth_fut, cf_fut)
    } else {
        (modrinth_fut.await, cf_fut.await)
    };

    let mut mr_items = Vec::new();
    let mut cf_items = Vec::new();
    let mut total_hits = 0usize;

    if let Some(res) = mr_res {
        match res {
            Ok((items, total)) => {
                mr_items = items;
                total_hits = total_hits.saturating_add(total);
            }
            Err(e) => warnings.push(format!("Modrinth 暂不可用: {e}")),
        }
    }

    if let Some(res) = cf_res {
        match res {
            Ok((items, total)) => {
                cf_items = items;
                total_hits = total_hits.saturating_add(total);
            }
            Err(e) => warnings.push(format!("CurseForge 暂不可用: {e}")),
        }
    }

    if combined && total_hits > COMBINED_SEARCH_LIMIT {
        warnings.push(format!(
            "聚合搜索仅显示前 {COMBINED_SEARCH_LIMIT} 条结果，请缩小搜索范围或选择单个平台。"
        ));
        total_hits = COMBINED_SEARCH_LIMIT;
    } else if req.source == "curseforge" {
        total_hits = total_hits.min(CF_SEARCH_LIMIT);
    }
    let items = merge_page(mr_items, cf_items, &req.sort_by, offset, size);

    Ok(MarketSearchResult {
        items,
        total_hits,
        expanded_query,
        curseforge_enabled,
        warnings,
    })
}
