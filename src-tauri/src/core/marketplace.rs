use crate::core::cn_mod_dict::expand_cn_query;
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::storage::CasStorage;
use crate::core::sync_engine;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    ApplyUpdateItem, ApplyUpdatesResult, DownloadMarketModpackRequest, InstallMarketItemRequest,
    InstallMarketItemResult, MarketDependency, MarketProject, MarketSearchRequest,
    MarketSearchResult, MarketVersionFile, ModInfo, ModLoader, ModUpdateItem, ModpackPreview,
    PresetModItem, PresetSummary, ProgressEvent, WorldSaveInfo,
};
use futures_util::StreamExt;
use rayon::prelude::*;
use reqwest::{Client, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha512};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub(super) const MODRINTH_API: &str = "https://api.modrinth.com/v2";
pub(super) const CURSEFORGE_API: &str = "https://api.curseforge.com/v1";

pub fn sanitize_curseforge_key(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}')
        })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn diagnose_curseforge_key_format(key: &str) -> Option<String> {
    if key.is_empty() {
        return Some("API Key 不能为空".into());
    }
    let is_uuid = key.len() == 36
        && key.chars().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    if is_uuid {
        return Some(
            "你粘贴的是 UUID 格式的网页上传 Token（curseforge.com/account/api-tokens），该 Token 仅用于上传模组、无法用于搜索下载！请前往 console.curseforge.com → API Keys 复制以 `$2a$10$` 开头的 60 位 Core API Key。".into(),
        );
    }
    let bytes = key.as_bytes();
    if key.len() < 30
        || !matches!(key.get(..4), Some("$2a$" | "$2b$" | "$2y$"))
        || !bytes[4..6].iter().all(u8::is_ascii_digit)
        || bytes[6] != b'$'
        || !bytes[7..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/'))
    {
        return Some(
            "该内容不符合 CurseForge Core API Key 格式（应以 `$2a$10$` 开头、约 60 位）。请确认是从 console.curseforge.com → API Keys 复制的密钥值，而非 Key 名称或组织 ID。".into(),
        );
    }
    None
}

fn summarize_http_error_body(body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if lower.contains("cloudflare") || lower.contains("cf-ray") || lower.contains("<html") {
        return "（疑似 Cloudflare 防护拦截了当前 IP/代理节点，请尝试切换代理节点或直连后重试）"
            .to_string();
    }
    let clean: String = trimmed.chars().take(160).collect();
    format!("（服务端返回: {clean}）")
}

pub async fn verify_curseforge_api_key(raw_key: &str) -> AppResult<String> {
    let key = sanitize_curseforge_key(raw_key);
    if let Some(msg) = diagnose_curseforge_key_format(&key) {
        return Err(AppError::InvalidInput(msg));
    }
    let client = build_client()?;
    let resp = client
        .get(format!("{CURSEFORGE_API}/mods/search"))
        .header("x-api-key", &key)
        .header("Accept", "application/json")
        .query(&[("gameId", "432"), ("classId", "6"), ("pageSize", "1")])
        .send()
        .await
        .map_err(|e| {
            AppError::Other(format!("连接 CurseForge 失败（请检查网络或代理设置）: {e}"))
        })?;

    let doc: Value = checked_response(resp, "CurseForge")
        .await?
        .json()
        .await
        .map_err(|e| AppError::Other(format!("CurseForge 验证响应不是 JSON：{e}")))?;
    if !doc["data"].is_array() {
        return Err(AppError::Other("CurseForge 验证响应缺少有效 data".into()));
    }
    Ok(key)
}

pub(crate) async fn checked_response(
    resp: reqwest::Response,
    service: &str,
) -> AppResult<reqwest::Response> {
    let status = resp.status().as_u16();
    if status == 200 {
        return Ok(resp);
    }
    let retry = resp
        .headers()
        .get("Retry-After")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("稍后")
        .to_owned();
    let detail = match status {
        429 => format!("请求过于频繁，Retry-After: {retry}"),
        403 if service == "CurseForge" => {
            let mut resp = resp;
            let detail = match resp.chunk().await {
                Ok(Some(body)) => summarize_http_error_body(&String::from_utf8_lossy(&body)),
                Ok(None) => String::new(),
                Err(e) => format!("（读取错误详情失败：{e}）"),
            };
            format!("拒绝访问，请检查 Core API Key 权限、有效期和代理节点{detail}")
        }
        403 | 404 if service == "下载服务器" => {
            "文件不可用或分发受限，请在原站页面下载".to_owned()
        }
        403 => "拒绝访问，请检查分发权限或代理".to_owned(),
        _ => "服务返回异常".to_owned(),
    };
    Err(AppError::Other(format!(
        "{service} HTTP {status}：{detail}"
    )))
}

#[cfg(windows)]
pub(crate) fn proxy_settings() -> Option<(String, String)> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    if key.get_value::<u32, _>("ProxyEnable").ok()? == 0 {
        return None;
    }
    Some((
        key.get_value("ProxyServer").ok()?,
        key.get_value("ProxyOverride").unwrap_or_default(),
    ))
}
#[cfg(not(windows))]
pub(crate) fn proxy_settings() -> Option<(String, String)> {
    None
}

pub(crate) fn proxy_for(server: &str, scheme: &str) -> Option<String> {
    let mut socks = None;
    for part in server.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (protocol, address) = part.split_once('=').unwrap_or((scheme, part));
        let address = address.trim();
        if address.is_empty() {
            continue;
        }
        let normalized = |prefix: &str| {
            if address.contains("://") {
                address.to_owned()
            } else {
                format!("{prefix}://{address}")
            }
        };
        if protocol.trim().eq_ignore_ascii_case(scheme) {
            return Some(normalized("http"));
        }
        if protocol.trim().eq_ignore_ascii_case("socks") {
            socks = Some(normalized("socks5h"));
        }
    }
    socks
}

pub(crate) fn bypass_proxy(rules: &str, url: &Url) -> bool {
    let host = url.host_str().unwrap_or("");
    let authority = format!("{host}:{}", url.port_or_known_default().unwrap_or(0));
    rules.split(';').map(str::trim).any(|rule| {
        let rule = rule.to_ascii_lowercase();
        let rule = rule
            .strip_prefix(&format!("{}://", url.scheme()))
            .unwrap_or(&rule);
        if rule == "<local>" {
            return !host.contains(['.', ':']);
        }
        let target = if rule.contains(':') {
            authority.as_str()
        } else {
            host
        };
        if let Some((left, right)) = rule.split_once('*') {
            target.starts_with(left) && target.ends_with(right)
        } else {
            target == rule
        }
    })
}

// Legacy callers make HTTPS requests and accept only one proxy URL.
pub fn detect_windows_system_proxy() -> Option<String> {
    let (server, rules) = proxy_settings()?;
    if rules.split(';').any(|r| r.trim() == "*") {
        return None;
    }
    proxy_for(&server, "https")
}

pub(crate) fn build_client() -> AppResult<Client> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let mut builder = Client::builder()
        .user_agent(crate::core::app_config::HTTP_USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            // Never forward API credentials across hosts. Recheck every CDN redirect.
            let url = attempt.url();
            let same_origin = attempt
                .previous()
                .first()
                .is_some_and(|first| first.origin() == url.origin());
            if attempt.previous().len() >= 5
                || (!same_origin
                    && !(attempt.previous().first().is_some_and(trusted_download)
                        && trusted_download(url)
                        && attempt.previous()[0].host_str() != Some("api.curseforge.com")))
            {
                attempt.error("不安全的重定向")
            } else {
                attempt.follow()
            }
        }));
    if let Some((server, rules)) =
        proxy_settings().filter(|(_, rules)| !rules.split(';').any(|r| r.trim() == "*"))
    {
        if let Some(proxy) = proxy_for(&server, "https") {
            reqwest::Proxy::https(&proxy).map_err(|e| {
                AppError::Other(format!(
                    "系统代理不可用（当前构建需要 HTTP/HTTPS 代理）：{e}"
                ))
            })?;
        }
        builder = builder.proxy(reqwest::Proxy::custom(move |url| {
            if bypass_proxy(&rules, url) {
                None
            } else {
                proxy_for(&server, url.scheme())
            }
        }));
    }
    let client = builder
        .build()
        .map_err(|e| AppError::Other(format!("初始化 HTTP 客户端失败: {e}")))?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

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

fn modrinth_search_facets(req: &MarketSearchRequest) -> Vec<Vec<String>> {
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

const CF_SEARCH_LIMIT: usize = 10_000;
// At most ten sequential 40-result requests per source for a merged page.
const COMBINED_SEARCH_LIMIT: usize = 400;

fn search_window(page: usize, page_size: usize, limit: usize) -> AppResult<(usize, usize)> {
    let size = page_size.clamp(1, 40);
    let offset = page.saturating_sub(1).saturating_mul(size);
    if offset >= limit {
        return Err(AppError::InvalidInput(format!(
            "搜索仅支持前 {limit} 条结果，请缩小搜索范围"
        )));
    }
    Ok((offset, size.min(limit - offset)))
}

fn curseforge_search_params(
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

fn merge_page(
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
    req: &MarketSearchRequest,
    cf_api_key: Option<&str>,
) -> AppResult<MarketSearchResult> {
    let client = build_client()?;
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
            Some(search_source(&client, req, effective_query, None, combined_end).await)
        } else {
            None
        }
    };
    let cf_fut = async {
        if want_cf {
            if let Some(key) = cf_key {
                Some(search_source(&client, req, effective_query, Some(key), combined_end).await)
            } else {
                None
            }
        } else {
            None
        }
    };

    let (mr_res, cf_res) = futures_util::join!(modrinth_fut, cf_fut);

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

pub async fn get_project_versions(
    db: &Database,
    source: &str,
    project_id: &str,
    mc_version: Option<&str>,
    loader: Option<&str>,
    target_preset_id: Option<&str>,
    cf_api_key: Option<&str>,
) -> AppResult<Vec<MarketVersionFile>> {
    let client = build_client()?;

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

pub(super) async fn parse_modrinth_versions(
    client: &Client,
    project_id: &str,
    installed_tokens: &HashSet<String>,
    arr: Vec<Value>,
) -> AppResult<Vec<MarketVersionFile>> {
    // Batch-resolve dependency project metadata (name + icon) in one call
    let mut dep_ids: HashSet<String> = HashSet::new();
    for v in arr.iter().take(30) {
        if let Some(deps) = v.get("dependencies").and_then(|d| d.as_array()) {
            for dep in deps {
                if let Some(pid) = dep.get("project_id").and_then(|x| x.as_str()) {
                    dep_ids.insert(pid.to_string());
                }
            }
        }
    }

    let mut dep_meta: HashMap<String, (String, String, Option<String>)> = HashMap::new();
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
                let dtype = dep
                    .get("dependency_type")
                    .and_then(|x| x.as_str())
                    .unwrap_or("optional");
                if dtype != "required" && dtype != "optional" {
                    continue;
                }
                let dpid = dep["project_id"].as_str().unwrap_or("");
                if dpid.is_empty() && dep["version_id"].as_str().is_none() {
                    continue;
                }
                let dvid = dep
                    .get("version_id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let (dname, dslug, dicon) = dep_meta
                    .get(dpid)
                    .cloned()
                    .unwrap_or_else(|| (dpid.to_string(), dpid.to_string(), None));
                let already = installed_tokens.contains(&dname.to_lowercase())
                    || installed_tokens.contains(&dslug.to_lowercase())
                    || installed_tokens.contains(&dslug.replace('-', "_").to_lowercase());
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

    Ok(out)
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
            for dep in deps {
                let rel = dep
                    .get("relationType")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if rel == 3 || rel == 2 {
                    if let Some(mid) = dep.get("modId").and_then(|v| v.as_u64()) {
                        dep_ids.insert(mid);
                    }
                }
            }
        }
    }

    let mut dep_meta: HashMap<u64, (String, String, Option<String>)> = HashMap::new();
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
            for dep in deps {
                let rel = dep
                    .get("relationType")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if rel != 3 && rel != 2 {
                    continue;
                }
                let Some(mid) = dep.get("modId").and_then(|v| v.as_u64()) else {
                    continue;
                };
                let (dname, dslug, dicon) = dep_meta
                    .get(&mid)
                    .cloned()
                    .unwrap_or_else(|| (format!("CurseForge #{mid}"), String::new(), None));
                let already = installed_tokens.contains(&dname.to_lowercase())
                    || (!dslug.is_empty() && installed_tokens.contains(&dslug.to_lowercase()));
                dependencies.push(MarketDependency {
                    source: "curseforge".to_string(),
                    project_id: mid.to_string(),
                    version_id: None,
                    name: dname,
                    icon_url: dicon,
                    dependency_type: if rel == 3 { "required" } else { "optional" }.to_string(),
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

    Ok(out)
}

pub(crate) fn network_error(e: reqwest::Error) -> AppError {
    let what = if e.is_timeout() {
        "网络超时"
    } else if e.is_decode() {
        "解析服务响应失败"
    } else {
        "网络请求失败"
    };
    AppError::Other(format!("{what}：{e}"))
}

fn trusted_download(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(
            url.host_str(),
            Some(
                "cdn.modrinth.com"
                    | "edge.forgecdn.net"
                    | "mediafilez.forgecdn.net"
                    | "media.forgecdn.net"
                    | "api.curseforge.com"
            )
        )
}

fn validate_url(raw: &str) -> AppResult<()> {
    if !raw
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        || raw.chars().any(char::is_control)
        || raw.contains('\\')
        || !Url::parse(raw).is_ok_and(|u| trusted_download(&u))
    {
        return Err(AppError::InvalidInput(
            "下载地址必须使用受信任平台的 HTTPS 链接".into(),
        ));
    }
    Ok(())
}

pub(crate) fn validate_filename(name: &str) -> AppResult<()> {
    validate_archive_name(name, &["jar", "zip"])
}

pub(crate) fn validate_modpack_filename(name: &str) -> AppResult<()> {
    validate_archive_name(name, &["mrpack", "zip"])
}

fn validate_archive_name(name: &str, extensions: &[&str]) -> AppResult<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if device
        || stem.is_empty()
        || name.trim() != name
        || name.ends_with('.')
        || name.contains("..")
        // Leave room for the temporary suffix used when materializing a CAS blob.
        || name.encode_utf16().count() > 210
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || !name.rsplit_once('.').is_some_and(|(_, ext)| {
            extensions.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
    {
        return Err(AppError::InvalidInput(format!("不安全的文件名 {name}")));
    }
    Ok(())
}

pub(crate) fn valid_dir(raw: Option<&str>) -> AppResult<PathBuf> {
    let dir = Path::new(raw.unwrap_or_default());
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || !dir.is_dir()
        || dir.is_symlink()
    {
        return Err(AppError::InvalidInput(format!(
            "目标目录无效：{}",
            dir.display()
        )));
    }
    Ok(dir.canonicalize()?)
}

pub(crate) fn validate_target(
    kind: &str,
    preset: Option<&str>,
    mods: Option<&str>,
) -> AppResult<()> {
    match kind {
        "preset" if preset.is_some_and(|p| !p.trim().is_empty()) => (),
        "library" => (),
        "version" => {
            valid_dir(mods)?;
        }
        _ => return Err(AppError::InvalidInput("缺少有效安装目标".into())),
    }
    Ok(())
}

struct TaskDir {
    path: PathBuf,
    keep: bool,
}
impl TaskDir {
    fn create(parent: PathBuf) -> AppResult<Self> {
        fs::create_dir_all(&parent)?;
        let dir = parent.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        Ok(Self {
            path: dir,
            keep: false,
        })
    }

    fn keep(mut self) {
        self.keep = true;
    }
}
impl Drop for TaskDir {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        if let Err(err) = fs::remove_dir_all(&self.path) {
            eprintln!("清理下载临时目录失败：{err}");
        }
    }
}

async fn version_document(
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

#[derive(Default)]
struct Expected {
    size: u64,
    sha512: Option<String>,
    sha1: Option<String>,
    md5: Option<String>,
}
impl Expected {
    fn modrinth(file: &Value) -> AppResult<Self> {
        let sha512 = file["hashes"]["sha512"]
            .as_str()
            .ok_or_else(|| AppError::Other("缺少 SHA-512".into()))?;
        Ok(Self {
            size: file["size"].as_u64().unwrap_or(0),
            sha512: Some(sha512.to_owned()),
            sha1: file["hashes"]["sha1"].as_str().map(str::to_owned),
            ..Self::default()
        })
    }
    fn curseforge(file: &Value) -> AppResult<Self> {
        let mut result = Self {
            size: file["fileLength"].as_u64().unwrap_or(0),
            ..Self::default()
        };
        for hash in file["hashes"].as_array().into_iter().flatten() {
            let dest = match hash["algo"].as_u64() {
                Some(1) => &mut result.sha1,
                Some(2) => &mut result.md5,
                _ => continue,
            };
            *dest = Some(hash["value"].as_str().unwrap_or("").to_owned());
        }
        if result.sha1.is_none() && result.md5.is_none() {
            return Err(AppError::Other("CurseForge 缺少文件校验值".into()));
        }
        Ok(result)
    }
}

// The IPC models do not carry checksums. Bind the URL and filename to the
// upstream version before trusting any bytes returned by its CDN.
async fn expected_file(
    client: &Client,
    source: &str,
    pid: &str,
    vid: &str,
    key: Option<&str>,
    (name, url): (&str, &str),
    validate_name: fn(&str) -> AppResult<()>,
) -> AppResult<Expected> {
    validate_url(url)?;
    validate_name(name)?;
    if pid.is_empty() {
        return Err(AppError::InvalidInput("缺少项目 ID".into()));
    }
    let doc = version_document(client, source, pid, vid, key).await?;
    if source == "curseforge" {
        let fallback = curseforge_cdn_fallback(doc["id"].as_u64().unwrap_or_default(), name);
        if doc["fileName"] == name
            && doc["downloadUrl"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(&fallback)
                == url
        {
            return Expected::curseforge(&doc);
        }
    } else if let Some(file) = doc["files"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["filename"] == name && f["url"] == url)
    {
        return Expected::modrinth(file);
    }
    Err(AppError::InvalidInput(
        "下载链接或文件名与平台版本不符".into(),
    ))
}

// Streaming legacy checksums for the two algorithms exposed by CurseForge.
// Keep at most one partial block, regardless of HTTP chunk boundaries.
pub(crate) struct LegacyDigest {
    sha1: bool,
    state: [u32; 5],
    tail: Vec<u8>,
    len: u64,
}
impl LegacyDigest {
    pub(crate) fn new(sha1: bool) -> Self {
        Self {
            sha1,
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            tail: Vec::with_capacity(64),
            len: 0,
        }
    }
    pub(crate) fn update(&mut self, mut input: &[u8]) {
        self.len += input.len() as u64;
        if !self.tail.is_empty() {
            let n = (64 - self.tail.len()).min(input.len());
            self.tail.extend_from_slice(&input[..n]);
            if self.tail.len() < 64 {
                return;
            }
            Self::block(self.sha1, &mut self.state, &self.tail);
            self.tail.clear();
            input = &input[n..];
        }
        let mut chunks = input.chunks_exact(64);
        for chunk in &mut chunks {
            Self::block(self.sha1, &mut self.state, chunk);
        }
        self.tail.extend_from_slice(chunks.remainder());
    }
    pub(crate) fn finish(mut self) -> String {
        let bits = self.len * 8;
        let mut padding = [0u8; 128];
        padding[0] = 0x80;
        let n = if self.tail.len() < 56 { 56 } else { 120 } - self.tail.len();
        let length = if self.sha1 {
            bits.to_be_bytes()
        } else {
            bits.to_le_bytes()
        };
        padding[n..n + 8].copy_from_slice(&length);
        self.update(&padding[..n + 8]);
        if self.sha1 {
            hex::encode(
                self.state
                    .into_iter()
                    .flat_map(u32::to_be_bytes)
                    .collect::<Vec<_>>(),
            )
        } else {
            hex::encode(
                self.state
                    .into_iter()
                    .take(4)
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
        }
    }
    fn block(sha1: bool, state: &mut [u32; 5], chunk: &[u8]) {
        let [a0, b0, c0, d0, e0] = *state;
        if sha1 {
            let [mut a, mut b, mut c, mut d, mut e] = *state;
            let mut w = [0u32; 80];
            for (i, word) in chunk.chunks_exact(4).enumerate() {
                w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }
            for (i, word) in w.into_iter().enumerate() {
                let (f, k) = match i {
                    0..=19 => ((b & c) | (!b & d), 0x5a827999),
                    20..=39 => (b ^ c ^ d, 0x6ed9eba1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdc),
                    _ => (b ^ c ^ d, 0xca62c1d6),
                };
                let t = a
                    .rotate_left(5)
                    .wrapping_add(f)
                    .wrapping_add(e)
                    .wrapping_add(word)
                    .wrapping_add(k);
                [a, b, c, d, e] = [t, a, b.rotate_left(30), c, d];
            }
            for (slot, value) in state.iter_mut().zip([a, b, c, d, e]) {
                *slot = slot.wrapping_add(value);
            }
            return;
        }
        const S: [u32; 64] = [
            7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
            5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
            6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
        ];
        const K: [u32; 64] = [
            0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
            0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
            0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
            0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
            0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
            0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
            0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
            0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
            0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
            0xeb86d391,
        ];

        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let off = i * 4;
            *word =
                u32::from_le_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = if i < 16 {
                ((b & c) | ((!b) & d), i)
            } else if i < 32 {
                ((d & b) | ((!d) & c), (5 * i + 1) % 16)
            } else if i < 48 {
                (b ^ c ^ d, (3 * i + 5) % 16)
            } else {
                (c ^ (b | (!d)), (7 * i) % 16)
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }

        *state = [
            a0.wrapping_add(a),
            b0.wrapping_add(b),
            c0.wrapping_add(c),
            d0.wrapping_add(d),
            e0,
        ];
    }
}

fn format_download_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
async fn download_to_temp_file<F: Fn(ProgressEvent)>(
    client: &Client,
    url: &str,
    dest: &Path,
    expected: Expected,
    (idx, total): (usize, usize),
    cancel: Option<&AtomicBool>,
    progress: &F,
) -> AppResult<()> {
    check_download_cancel(cancel)?;
    validate_url(url)?;
    if expected.size == 0 || expected.size > MAX_DOWNLOAD {
        return Err(AppError::InvalidInput("文件大小无效或超过 512 MiB".into()));
    }
    let resp = checked_response(
        client.get(url).send().await.map_err(network_error)?,
        "下载服务器",
    )
    .await?;
    if !trusted_download(resp.url())
        || resp.content_length().is_some_and(|n| n != expected.size)
        || resp
            .headers()
            .get("Content-Type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("html"))
    {
        return Err(AppError::Other("下载响应地址、类型或长度异常".into()));
    }
    write_verified_archive(resp, dest, expected, idx, total, cancel, progress).await
}

async fn write_verified_archive<F: Fn(ProgressEvent)>(
    resp: reqwest::Response,
    dest: &Path,
    expected: Expected,
    idx: usize,
    total: usize,
    cancel: Option<&AtomicBool>,
    progress: &F,
) -> AppResult<()> {
    let mut file = File::create_new(dest)?;
    let mut stream = resp.bytes_stream();
    let mut sha512 = Sha512::new();
    let mut sha1 = expected.sha1.as_ref().map(|_| LegacyDigest::new(true));
    let mut md5 = expected.md5.as_ref().map(|_| LegacyDigest::new(false));
    let mut size = 0u64;
    let file_name = dest
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let total_units = total.max(1).saturating_mul(100);
    let base_units = idx.saturating_sub(1).saturating_mul(100);
    let format_dl_label = |downloaded: u64| {
        if total <= 1 {
            format!(
                "正在下载 {file_name} ({} / {})",
                format_download_size(downloaded),
                format_download_size(expected.size)
            )
        } else {
            format!(
                "[{idx}/{total}] 正在下载 {file_name} ({} / {})",
                format_download_size(downloaded),
                format_download_size(expected.size)
            )
        }
    };
    progress(ProgressEvent::new(
        "market-download",
        base_units,
        total_units,
        format_dl_label(0),
    ));
    let mut last_emit = Instant::now();
    while let Some(chunk) = stream.next().await {
        check_download_cancel(cancel)?;
        let bytes = chunk.map_err(network_error)?;
        size += bytes.len() as u64;
        if size > expected.size || size > MAX_DOWNLOAD {
            return Err(AppError::Other("下载超出预期大小".into()));
        }
        sha512.update(&bytes);
        for digest in [&mut sha1, &mut md5].into_iter().flatten() {
            digest.update(&bytes);
        }
        file.write_all(&bytes)?;
        if last_emit.elapsed() >= Duration::from_millis(120) {
            let file_pct = ((size.saturating_mul(100)) / expected.size).min(99) as usize;
            progress(ProgressEvent::new(
                "market-download",
                base_units + file_pct,
                total_units,
                format_dl_label(size),
            ));
            last_emit = Instant::now();
        }
    }
    check_download_cancel(cancel)?;
    file.flush()?;
    drop(file);
    progress(ProgressEvent::new(
        "market-download",
        base_units + 100,
        total_units,
        if total <= 1 {
            format!("正在校验 {file_name}...")
        } else {
            format!("[{idx}/{total}] 正在校验 {file_name}...")
        },
    ));
    let actual = hex::encode(sha512.finalize());
    if size == 0
        || size != expected.size
        || expected
            .sha512
            .is_some_and(|s| !s.eq_ignore_ascii_case(&actual))
        || expected
            .sha1
            .zip(sha1)
            .is_some_and(|(s, h)| !s.eq_ignore_ascii_case(&h.finish()))
        || expected
            .md5
            .zip(md5)
            .is_some_and(|(s, h)| !s.eq_ignore_ascii_case(&h.finish()))
    {
        return Err(AppError::Other("文件大小或哈希校验失败".into()));
    }
    let mut header = [0u8; 4];
    File::open(dest)?.read_exact(&mut header)?;
    if header != *b"PK\x03\x04" || zip::ZipArchive::new(File::open(dest)?)?.is_empty() {
        return Err(AppError::Other("下载的 JAR/ZIP 无效或为空".into()));
    }
    Ok(())
}

pub(crate) fn validate_install(req: &InstallMarketItemRequest) -> AppResult<()> {
    validate_url(&req.download_url)?;
    validate_filename(&req.file_name)?;
    match req.project_type.as_str() {
        "mod" => validate_target(
            &req.target_kind,
            req.target_preset_id.as_deref(),
            req.target_mods_dir.as_deref(),
        ),
        "datapack" => {
            let base = valid_dir(req.target_version_dir.as_deref())?;
            datapack_dir(&base, req).map(|_| ())
        }
        "shader" | "resourcepack" => valid_dir(req.target_version_dir.as_deref()).map(|_| ()),
        _ => Err(AppError::InvalidInput("未知项目类型".into())),
    }
}

pub(crate) fn sync_active(db: &Database, storage: &CasStorage, pid: &str) -> AppResult<bool> {
    let _guard = storage.begin_write()?;
    let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
    if cfg.active_preset_id.as_deref() == Some(pid) {
        if let Some(dir) = cfg.game_mods_dir {
            sync_engine::apply_preset_locked(
                db,
                storage,
                pid,
                Path::new(&dir),
                &cfg.disabled_mode,
            )?;
            return Ok(true);
        }
    }
    Ok(false)
}

async fn fetch_market_icon(client: &Client, icon_url: &str) -> Option<Vec<u8>> {
    const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;
    validate_url(icon_url).ok()?;
    let mut resp = client
        .get(icon_url)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_ICON_BYTES as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if bytes.len().saturating_add(chunk.len()) > MAX_ICON_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    crate::core::mod_parser::detect_image_mime(&bytes).map(|_| bytes)
}

fn ingest(
    storage: &CasStorage,
    path: &Path,
    required: Option<&str>,
    loader: Option<&str>,
) -> AppResult<ModInfo> {
    let mut parsed = parse_mod_from_file(path, String::new(), path.metadata()?.len());
    if let Some(id) = required {
        if !crate::core::dep_resolver::provides_id(&parsed.info, id)
            || !crate::core::analyzer::mod_compatible_with_target(
                &parsed.info,
                loader.unwrap_or(""),
                false,
            )
        {
            return Err(AppError::InvalidInput(format!(
                "下载的 JAR 未提供兼容依赖 {id}"
            )));
        }
    }
    let (hash, _, _) = storage.store_blob_from_file(path)?;
    if let Some(bytes) = parsed.icon_bytes {
        storage.store_icon(&hash, &bytes)?;
    }
    parsed.info.hash = hash;
    Ok(parsed.info)
}

pub(crate) async fn install_single<F: Fn(ProgressEvent)>(
    db: &Database,
    storage: &CasStorage,
    req: &InstallMarketItemRequest,
    key: Option<&str>,
    required: Option<&str>,
    (idx, total, progress): (usize, usize, &F),
) -> AppResult<Option<ModInfo>> {
    validate_install(req)?;
    let client = build_client()?;
    let name = &req.file_name;
    let expected = expected_file(
        &client,
        &req.source,
        &req.project_id,
        &req.version_id,
        key,
        (name, &req.download_url),
        validate_filename,
    )
    .await?;
    let temp = TaskDir::create(std::env::temp_dir().join("craftshelf-downloads"))?;
    let path = temp.path.join(name);
    download_to_temp_file(
        &client,
        &req.download_url,
        &path,
        expected,
        (idx, total),
        None,
        progress,
    )
    .await?;
    let icon = match req
        .icon_url
        .as_deref()
        .filter(|s| !s.trim().is_empty() && req.project_type == "mod")
    {
        Some(url) => fetch_market_icon(&client, url).await,
        None => None,
    };
    let _guard = storage.begin_write()?;
    if req.project_type != "mod" {
        install_resource(req, &path)?;
        return Ok(None);
    }
    let mut info = ingest(storage, &path, required, req.loader.as_deref())?;
    if !info.has_icon {
        if let Some(bytes) = icon {
            info.has_icon = storage.store_icon(&info.hash, &bytes).is_ok();
        }
    }
    db.upsert_mod(&info)?;
    if req.target_kind == "preset" {
        db.add_mod_to_preset(
            req.target_preset_id.as_deref().unwrap_or_default(),
            &info.hash,
            name,
            true,
        )?;
    } else if req.target_kind == "version" {
        storage.materialize_blob(
            &info.hash,
            &valid_dir(req.target_mods_dir.as_deref())?.join(name),
        )?;
    }
    Ok(Some(info))
}

async fn install_dependency<F: Fn(ProgressEvent)>(
    db: &Database,
    storage: &CasStorage,
    req: &InstallMarketItemRequest,
    dep: &crate::models::ResolvedDependencyItem,
    key: Option<&str>,
    required: Option<&str>,
    (idx, total, progress): (usize, usize, &F),
) -> AppResult<ModInfo> {
    let missing = || AppError::InvalidInput(format!("依赖 {} 缺少安装信息", dep.name));
    if dep.status == "in_library" {
        let hash = dep.local_mod_hash.as_deref().ok_or_else(missing)?;
        let _guard = storage.begin_write()?;
        return crate::core::dep_resolver::reuse_checked(
            db,
            storage,
            hash,
            &req.target_kind,
            req.target_preset_id.as_deref(),
            req.target_mods_dir.as_deref(),
            required,
            req.loader.as_deref(),
        );
    }
    let sub = InstallMarketItemRequest {
        source: dep.source.clone(),
        project_id: dep.project_id.clone(),
        version_id: dep.matched_version_id.clone().ok_or_else(missing)?,
        file_name: dep.matched_file_name.clone().ok_or_else(missing)?,
        download_url: dep.matched_download_url.clone().ok_or_else(missing)?,
        icon_url: dep.icon_url.clone(),
        project_type: "mod".into(),
        target_kind: req.target_kind.clone(),
        target_preset_id: req.target_preset_id.clone(),
        target_mods_dir: req.target_mods_dir.clone(),
        target_save_name: None,
        target_version_dir: None,
        auto_sync_preset: false,
        install_dependencies: false,
        selected_dependencies: None,
        loader: req.loader.clone(),
        mc_version: req.mc_version.clone(),
    };
    install_single(db, storage, &sub, key, required, (idx, total, progress))
        .await?
        .ok_or_else(missing)
}

pub async fn install_market_item<F>(
    db: &Database,
    storage: &CasStorage,
    req: &InstallMarketItemRequest,
    cf_api_key: Option<&str>,
    on_progress: F,
) -> AppResult<InstallMarketItemResult>
where
    F: Fn(ProgressEvent),
{
    use crate::core::dep_resolver::{
        is_builtin_mod_id, resolve_market_dependencies, try_search_by_mod_id, LocalInstallIndex,
    };
    use crate::models::ResolveDependenciesRequest;
    let start = Instant::now();
    validate_install(req)?;
    let mut installed_files = Vec::new();
    let mut skipped_existing = 0;
    let mut reused_from_library = 0;
    let mut auto_discovered_from_jar = Vec::new();
    let mut unresolved_dependencies = Vec::new();
    let mut parsed = Vec::new();
    let audit = req.install_dependencies && req.project_type == "mod";
    let deps = if !audit {
        Vec::new()
    } else if let Some(selected) = &req.selected_dependencies {
        selected.clone()
    } else {
        resolve_market_dependencies(
            db,
            &ResolveDependenciesRequest {
                source: req.source.clone(),
                project_id: req.project_id.clone(),
                project_name: req.file_name.clone(),
                version_id: req.version_id.clone(),
                mc_version: req.mc_version.clone(),
                loader: req.loader.clone(),
                target_kind: req.target_kind.clone(),
                target_preset_id: req.target_preset_id.clone(),
                target_mods_dir: req.target_mods_dir.clone(),
            },
            cf_api_key,
        )
        .await?
        .items
        .into_iter()
        .filter(|d| d.dependency_type == "required")
        .collect()
    };
    for dep in deps.iter().filter(|d| d.status == "missing") {
        if let Some(url) = dep.matched_download_url.as_deref() {
            validate_url(url)?;
        }
        if let Some(name) = dep.matched_file_name.as_deref() {
            validate_filename(name)?;
        }
    }
    let mut seen = HashSet::from([req.download_url.clone()]);
    let total = deps.len() + 1;
    if let Some(info) =
        install_single(db, storage, req, cf_api_key, None, (1, total, &on_progress)).await?
    {
        parsed.push(info);
    }
    installed_files.push(req.file_name.clone());
    for (i, dep) in deps.iter().enumerate() {
        if dep.status == "installed"
            || dep
                .matched_download_url
                .as_ref()
                .is_some_and(|u| dep.status != "in_library" && !seen.insert(u.clone()))
        {
            skipped_existing += 1;
            continue;
        }
        if dep.status == "unavailable" {
            unresolved_dependencies.push(dep.name.clone());
            continue;
        }
        let info = install_dependency(
            db,
            storage,
            req,
            dep,
            cf_api_key,
            None,
            (i + 2, total, &on_progress),
        )
        .await?;
        reused_from_library += usize::from(dep.status == "in_library");
        installed_files.push(info.default_file_name.clone());
        parsed.push(info);
    }
    if audit {
        let mut index = LocalInstallIndex::try_build(
            db,
            &req.target_kind,
            req.target_preset_id.as_deref(),
            req.target_mods_dir.as_deref(),
            req.loader.as_deref(),
        )?;
        for info in &parsed {
            index.mark_info(info, req.loader.as_deref());
        }
        let mut checked = HashSet::new();
        let target_loader = req.loader.as_deref().unwrap_or("");
        for parent in &parsed {
            for d in &parent.dependencies {
                let id = &d.mod_id;
                if !d.mandatory
                    || d.kind != "depends"
                    || !crate::core::analyzer::dep_applies_to_target(
                        parent,
                        d,
                        target_loader,
                        index.has_connector,
                    )
                    || is_builtin_mod_id(id)
                    || index.has_id(id)
                    || !checked.insert(id.to_ascii_lowercase())
                {
                    continue;
                }
                let result = try_search_by_mod_id(
                    id,
                    &parent.name,
                    req.mc_version.as_deref(),
                    req.loader.as_deref(),
                    &index,
                    cf_api_key,
                )
                .await;
                let dep = match result {
                    Ok(Some(dep)) if dep.status != "unavailable" => dep,
                    Err(err) => {
                        unresolved_dependencies.push(format!("{id} ({err})"));
                        continue;
                    }
                    _ => {
                        unresolved_dependencies.push(id.clone());
                        continue;
                    }
                };
                match install_dependency(
                    db,
                    storage,
                    req,
                    &dep,
                    cf_api_key,
                    Some(id),
                    (1, 1, &on_progress),
                )
                .await
                {
                    Ok(info) => {
                        index.mark_info(&info, req.loader.as_deref());
                        reused_from_library += usize::from(dep.status == "in_library");
                        auto_discovered_from_jar.push(dep.name);
                        installed_files.push(info.default_file_name);
                    }
                    Err(err) => unresolved_dependencies.push(format!("{id} ({err})")),
                }
            }
        }
    }
    let dependencies_installed = installed_files.len() - 1;
    let synced_to_game =
        if req.project_type == "mod" && req.target_kind == "preset" && req.auto_sync_preset {
            sync_active(
                db,
                storage,
                req.target_preset_id.as_deref().unwrap_or_default(),
            )?
        } else {
            false
        };

    Ok(InstallMarketItemResult {
        installed_files,
        dependencies_installed,
        reused_from_library,
        skipped_existing,
        auto_discovered_from_jar,
        unresolved_dependencies,
        synced_to_game,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn hash_updates<'a>(
    storage: &CasStorage,
    summary: &'a PresetSummary,
    mods: &'a [PresetModItem],
) -> Vec<(&'a str, String, &'a PresetModItem)> {
    mods.par_iter()
        .map(|item| {
            let loader = match item.mod_info.loader {
                ModLoader::ForgeLegacy => "forge",
                ModLoader::Unknown => match summary.loader.as_str() {
                    "forge-legacy" => "forge",
                    "forge" | "fabric" | "neoforge" | "quilt" => summary.loader.as_str(),
                    _ => {
                        return Err(AppError::Other(format!(
                            "{} 未检查：无法确定加载器",
                            item.file_name
                        )))
                    }
                },
                ref loader => loader.as_str(),
            };
            let sha = storage
                .verify_blob(&item.mod_hash)
                .and_then(|p| CasStorage::sha512_file(&p))
                .map_err(|e| AppError::Other(format!("{} 未检查：{e}", item.file_name)))?;
            Ok((loader, sha, item))
        })
        .filter_map(|res| match res {
            Ok(item) => Some(item),
            Err(e) => {
                eprintln!("{e}");
                None
            }
        })
        .collect()
}

async fn lookup_updates<'a>(
    storage: &CasStorage,
    summary: &'a PresetSummary,
    mods: &'a [PresetModItem],
) -> AppResult<Vec<(&'a PresetModItem, String, Value)>> {
    let hashed = {
        let _guard = storage.begin_write()?;
        hash_updates(storage, summary, mods)
    };
    if hashed.is_empty() {
        return Ok(vec![]);
    }
    let mut groups = HashMap::new();
    for (loader, sha, item) in hashed {
        groups
            .entry(loader)
            .or_insert_with(Vec::new)
            .push((sha, item));
    }
    let client = build_client()?;
    let versions: Vec<_> = Some(summary.mc_version.trim())
        .filter(|s| !s.is_empty())
        .into_iter()
        .collect();
    let mut out = Vec::new();
    for (loader, group) in groups {
        for batch in group.chunks(100) {
            let hashes: Vec<_> = batch.iter().map(|(sha, _)| sha).collect();
            let request = json!({
                "hashes":hashes, "algorithm":"sha512",
                "loaders":[loader], "game_versions":versions
            });
            let resp = client
                .post(format!("{MODRINTH_API}/version_files/update"))
                .json(&request)
                .send()
                .await
                .map_err(network_error)?;
            let mut results = checked_response(resp, "Modrinth")
                .await?
                .json::<HashMap<String, Value>>()
                .await
                .map_err(network_error)?;
            for (sha, item) in batch {
                // Unknown hashes (e.g. CurseForge-only mods) have no Modrinth release.
                if let Some(doc) = results.remove(sha) {
                    out.push((*item, sha.clone(), doc));
                } else {
                    eprintln!("{} 未检查：Modrinth 未返回匹配文件", item.file_name);
                }
            }
        }
    }
    Ok(out)
}

pub async fn check_preset_updates(
    db: &Database,
    storage: &CasStorage,
    preset_id: &str,
) -> AppResult<Vec<ModUpdateItem>> {
    let summary = db.get_preset_summary(preset_id)?;
    let mods = db.get_preset_mods(preset_id)?;
    if mods.is_empty() {
        return Ok(Vec::new());
    }

    let checked = lookup_updates(storage, &summary, &mods).await?;
    let mut updates = Vec::new();
    for (item, old_sha512, ver_doc) in checked {
        let parsed = (|| -> AppResult<Option<ModUpdateItem>> {
            let old_sha256 = &item.mod_hash;
            let mod_name = &item.mod_info.name;
            let current_version = &item.mod_info.version;
            let primary = ver_doc
                .get("files")
                .and_then(|f| f.as_array())
                .and_then(|list| {
                    list.iter()
                        .find(|x| x.get("primary").and_then(|p| p.as_bool()) == Some(true))
                        .or_else(|| list.first())
                });
            let file_obj = primary
                .ok_or_else(|| AppError::Other(format!("{mod_name} 更新未检查：文件列表为空")))?;
            Expected::modrinth(file_obj)?;
            let new_sha512 = file_obj
                .get("hashes")
                .and_then(|h| h.get("sha512"))
                .and_then(|s| s.as_str())
                .unwrap_or("");
            if new_sha512.eq_ignore_ascii_case(&old_sha512) {
                return Ok(None);
            }
            let download_url = file_obj["url"]
                .as_str()
                .ok_or_else(|| AppError::Other(format!("{mod_name} 更新缺少下载链接")))?;
            validate_url(download_url)?;
            let latest_file_name = file_obj
                .get("filename")
                .and_then(|f| f.as_str())
                .ok_or_else(|| AppError::Other(format!("{mod_name} 更新缺少文件名")))?
                .to_string();
            validate_filename(&latest_file_name)?;
            let file_size = file_obj.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
            let latest_version = ver_doc
                .get("version_number")
                .and_then(|v| v.as_str())
                .unwrap_or("new")
                .to_string();
            let latest_version_id = ver_doc
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let project_id = ver_doc
                .get("project_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let changelog = ver_doc
                .get("changelog")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .chars()
                .take(180)
                .collect::<String>();

            Ok(Some(ModUpdateItem {
                mod_hash: old_sha256.clone(),
                mod_name: mod_name.clone(),
                current_version: current_version.clone(),
                latest_version,
                latest_version_id,
                latest_file_name,
                download_url: download_url.to_string(),
                file_size,
                project_id,
                changelog_preview: changelog,
            }))
        })();
        match parsed {
            Ok(Some(update)) => updates.push(update),
            Ok(None) => {}
            Err(e) => eprintln!("{} 未检查：{e}", item.file_name),
        }
    }

    updates.sort_by_key(|item| item.mod_name.to_lowercase());
    Ok(updates)
}

fn swap_update(db: &Database, pid: &str, old: &str, info: &ModInfo) -> AppResult<()> {
    let authors_json = serde_json::to_string(&info.authors)?;
    let deps_json = serde_json::to_string(&info.dependencies)?;
    let supported_loaders_json = serde_json::to_string(&info.supported_loaders)?;
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        let enabled: i64 = tx.query_row(
            "SELECT enabled FROM preset_mods WHERE preset_id=?1 AND mod_hash=?2",
            [pid, old],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO mods (
                    hash, mod_id, name, version, description, authors_json, loader,
                    mc_version, license, homepage, sources, file_size,
                    default_file_name, has_icon, dependencies_json, supported_loaders_json, imported_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                ON CONFLICT(hash) DO UPDATE SET
                    mod_id = excluded.mod_id,
                    name = excluded.name,
                    version = excluded.version,
                    description = excluded.description,
                    authors_json = excluded.authors_json,
                    loader = excluded.loader,
                    mc_version = excluded.mc_version,
                    license = excluded.license,
                    homepage = excluded.homepage,
                    sources = excluded.sources,
                    has_icon = MAX(mods.has_icon, excluded.has_icon),
                    dependencies_json = excluded.dependencies_json,
                    supported_loaders_json = excluded.supported_loaders_json",
            rusqlite::params![
                info.hash,
                info.mod_id,
                info.name,
                info.version,
                info.description,
                authors_json,
                info.loader.as_str(),
                info.mc_version,
                info.license,
                info.homepage,
                info.sources,
                info.file_size as i64,
                info.default_file_name,
                if info.has_icon { 1i64 } else { 0i64 },
                deps_json,
                supported_loaders_json,
                info.imported_at,
            ],
        )?;

        // An existing destination hash is a conflict: roll back, never merge enabled states.
        let changed = tx.execute(
            "UPDATE preset_mods SET mod_hash=?1,file_name=?2,enabled=?3
             WHERE preset_id=?4 AND mod_hash=?5",
            rusqlite::params![info.hash, info.default_file_name, enabled, pid, old],
        )?;
        if changed != 1 {
            return Err(AppError::Other("原模组已不在该预设中".into()));
        }
        tx.execute(
            "UPDATE presets SET updated_at=?1 WHERE id=?2",
            rusqlite::params![chrono::Utc::now().to_rfc3339(), pid],
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub async fn apply_preset_updates<F>(
    db: &Database,
    storage: &CasStorage,
    preset_id: &str,
    items: &[ApplyUpdateItem],
    on_progress: F,
) -> AppResult<ApplyUpdatesResult>
where
    F: Fn(ProgressEvent),
{
    let start = Instant::now();
    let client = build_client()?;
    let selected: HashSet<_> = items
        .iter()
        .filter(|i| {
            validate_url(&i.download_url).is_ok() && validate_filename(&i.file_name).is_ok()
        })
        .map(|i| i.old_mod_hash.as_str())
        .collect();
    let mods: Vec<_> = db
        .get_preset_mods(preset_id)?
        .into_iter()
        .filter(|m| selected.contains(m.mod_hash.as_str()))
        .collect();
    let summary = db.get_preset_summary(preset_id)?;
    let mut verified = HashMap::new();
    for (item, old_sha, doc) in lookup_updates(storage, &summary, &mods).await? {
        verified.insert(item.mod_hash.as_str(), (old_sha, doc));
    }
    let mut updated_count = 0;
    let mut failed_items = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let result: AppResult<()> = async {
            validate_filename(&item.file_name)?;
            validate_url(&item.download_url)?;
            let (old_sha, doc) = verified
                .get(item.old_mod_hash.as_str())
                .ok_or_else(|| AppError::NotFound("找不到原模组或兼容更新".into()))?;
            let file = doc["files"]
                .as_array()
                .and_then(|files| {
                    files
                        .iter()
                        .find(|f| f["primary"] == true)
                        .or_else(|| files.first())
                })
                .filter(|f| f["filename"] == item.file_name && f["url"] == item.download_url)
                .ok_or_else(|| AppError::InvalidInput("更新已变化，请重新检查".into()))?;
            let expected = Expected::modrinth(file)?;
            if expected
                .sha512
                .as_ref()
                .is_some_and(|h| h.eq_ignore_ascii_case(old_sha))
            {
                return Err(AppError::InvalidInput("已经是当前版本".into()));
            }
            let temp = TaskDir::create(std::env::temp_dir().join("craftshelf-updates"))?;
            let path = temp.path.join(&item.file_name);
            download_to_temp_file(
                &client,
                &item.download_url,
                &path,
                expected,
                (idx + 1, items.len()),
                None,
                &on_progress,
            )
            .await?;
            let _guard = storage.begin_write()?;
            let info = ingest(storage, &path, None, None)?;
            swap_update(db, preset_id, &item.old_mod_hash, &info)
        }
        .await;
        match result {
            Ok(()) => updated_count += 1,
            Err(e) => failed_items.push(format!("{}: {e}", item.file_name)),
        }
    }
    if updated_count > 0 {
        if let Err(e) = sync_active(db, storage, preset_id) {
            failed_items.push(format!("更新已提交，游戏目录同步失败：{e}"));
        }
    }

    Ok(ApplyUpdatesResult {
        updated_count,
        failed_items,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn real_directory(path: &Path) -> AppResult<bool> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions are reparse points but aren't always reported as symlinks.
        if meta.file_attributes() & 0x400 != 0 {
            return Ok(false);
        }
    }
    Ok(meta.is_dir())
}

fn save_path(saves: &Path, name: &str) -> AppResult<PathBuf> {
    super::fs_safety::sanitize_single_filename(name)?;
    let path = saves.join(name);
    if name.contains("..") || !real_directory(&path)? || !path.canonicalize()?.starts_with(saves) {
        return Err(AppError::InvalidInput("存档目录无效或不安全".into()));
    }
    Ok(path)
}

pub fn list_version_saves(version_dir: &Path) -> AppResult<Vec<WorldSaveInfo>> {
    let base = valid_dir(version_dir.to_str())?;
    let saves = base.join("saves");
    if !real_directory(&saves)? {
        return Ok(Vec::new());
    }
    let mut worlds = Vec::new();
    for entry in fs::read_dir(&saves)? {
        let entry = entry?;
        let Ok(folder_name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(path) = save_path(&saves, &folder_name) else {
            continue;
        };
        worlds.push(WorldSaveInfo {
            folder_name,
            path: path.to_string_lossy().into_owned(),
            has_level_dat: path
                .join("level.dat")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file()),
        });
    }
    worlds.sort_by(|a, b| {
        b.has_level_dat
            .cmp(&a.has_level_dat)
            .then_with(|| a.folder_name.cmp(&b.folder_name))
    });
    Ok(worlds)
}

fn datapack_dir(base: &Path, req: &InstallMarketItemRequest) -> AppResult<PathBuf> {
    validate_archive_name(&req.file_name, &["zip"])?;
    let parent = if let Some(name) = &req.target_save_name {
        let saves = base.join("saves");
        if !real_directory(&saves)? {
            return Err(AppError::InvalidInput("存档根目录无效".into()));
        }
        save_path(&saves, name)?
    } else {
        base.to_owned()
    };
    let dest = parent.join("datapacks");
    if dest.symlink_metadata().is_ok() && !real_directory(&dest)? {
        return Err(AppError::InvalidInput("数据包目录无效".into()));
    }
    Ok(dest)
}

fn install_resource(req: &InstallMarketItemRequest, path: &Path) -> AppResult<()> {
    let base = valid_dir(req.target_version_dir.as_deref())?;
    let dir = match req.project_type.as_str() {
        "datapack" => datapack_dir(&base, req)?,
        "shader" => base.join("shaderpacks"),
        "resourcepack" => base.join("resourcepacks"),
        _ => return Err(AppError::InvalidInput("未知资源类型".into())),
    };
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    if !dir.starts_with(&base) {
        return Err(AppError::InvalidInput("目标目录超出版本目录".into()));
    }
    let dest = dir.join(&req.file_name);
    if dest.is_symlink() {
        return Err(AppError::InvalidInput("目标文件为符号链接".into()));
    }
    // Stage on the destination volume. Replacing a hard link must never
    // truncate the file it already points to.
    let stage = TaskDir::create(dir)?;
    let staged = stage.path.join(&req.file_name);
    fs::copy(path, &staged)?;
    fs::rename(staged, dest)?;
    Ok(())
}

fn check_download_cancel(cancel: Option<&AtomicBool>) -> AppResult<()> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(AppError::Cancelled("整合包下载已取消".into()));
    }
    Ok(())
}

pub async fn download_market_modpack<F: Fn(ProgressEvent)>(
    db: Arc<Database>,
    storage: Arc<CasStorage>,
    cancel_flag: Arc<AtomicBool>,
    req: DownloadMarketModpackRequest,
    cf_key: Option<&str>,
    progress: F,
) -> AppResult<ModpackPreview> {
    let cancel = Some(cancel_flag.as_ref());
    check_download_cancel(cancel)?;
    let client = build_client()?;
    let expected = expected_file(
        &client,
        &req.source,
        &req.project_id,
        &req.version_id,
        cf_key,
        (&req.file_name, &req.download_url),
        validate_modpack_filename,
    )
    .await?;
    check_download_cancel(cancel)?;
    storage.ensure_writable()?;
    let root = storage.data_dir().join("tmp_modpacks");
    fs::create_dir_all(&root)?;
    if !real_directory(&root)? {
        return Err(AppError::InvalidInput("整合包缓存目录无效".into()));
    }
    let temp = TaskDir::create(root)?;
    let marker = temp.path.join(".partial");
    File::create_new(&marker)?;
    let path = temp.path.join(&req.file_name);
    download_to_temp_file(
        &client,
        &req.download_url,
        &path,
        expected,
        (1, 1),
        cancel,
        &progress,
    )
    .await?;
    check_download_cancel(cancel)?;
    let preview = tauri::async_runtime::spawn_blocking(move || {
        let _guard = storage.begin_write()?;
        super::modpack::installer::preview_modpack(&db, &storage, &path)
    })
    .await
    .map_err(|err| AppError::Other(format!("预览整合包异常: {err}")))??;
    check_download_cancel(cancel)?;
    fs::remove_file(marker)?;
    // Keep verified market identity with the temporary archive through the preview dialog.
    fs::write(temp.path.join(".origin.json"), serde_json::to_vec(&req)?)?;
    // The subsequent install command reads the preview's archive path.
    temp.keep();
    Ok(preview)
}

pub fn cleanup_stale_tmp_modpacks(storage: &CasStorage) {
    let root = storage.data_dir().join("tmp_modpacks");
    if !real_directory(&root).unwrap_or(false) {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        let expired = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= Duration::from_secs(24 * 3600));
        if real_directory(&path).unwrap_or(false) {
            let empty = fs::read_dir(&path).is_ok_and(|mut d| d.next().is_none());
            if expired || empty || path.join(".partial").is_file() {
                let _ = fs::remove_dir_all(path);
            }
        } else if expired && meta.is_file() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod link_install_tests {
    use super::*;
    use tempfile::tempdir;

    fn search_request(kind: &str) -> MarketSearchRequest {
        MarketSearchRequest {
            query: String::new(),
            source: "all".into(),
            project_type: kind.into(),
            mc_version: Some("1.21.1".into()),
            loader: Some("fabric".into()),
            sort_by: "downloads".into(),
            page: 1,
            page_size: 18,
        }
    }

    #[test]
    fn catalog_modrinth_facets_use_loader_only_for_modpacks_and_mods() {
        assert_eq!(
            modrinth_search_facets(&search_request("modpack")),
            [
                ["project_type:modpack"],
                ["versions:1.21.1"],
                ["categories:fabric"]
            ]
        );
        assert_eq!(
            modrinth_search_facets(&search_request("datapack")),
            vec![
                vec!["categories:datapack", "project_type:datapack"],
                vec!["versions:1.21.1"]
            ]
        );
    }

    #[test]
    fn catalog_curseforge_classes_and_loader_filters() {
        for (kind, class, loader) in [("modpack", "4471", Some("4")), ("datapack", "6945", None)] {
            let params: HashMap<_, _> = curseforge_search_params(&search_request(kind), "")
                .unwrap()
                .into_iter()
                .collect();
            assert_eq!(params["classId"], class);
            assert_eq!(params["gameVersion"], "1.21.1");
            assert_eq!(params.get("modLoaderType").map(String::as_str), loader);
        }
    }

    #[test]
    fn catalog_dual_mode_merges_categories_and_loaders_and_follows_search_mode() {
        let hit = json!({
            "project_id":"P", "project_type":"mod", "slug":"terralith",
            "loaders":["Fabric"], "categories":["fabric","worldgen","datapack"],
            "display_categories":["worldgen"]
        });
        for kind in ["mod", "datapack"] {
            let p = parse_modrinth_hit(&hit, kind).unwrap();
            assert_eq!(p.project_type, kind);
            assert_eq!(p.page_url, format!("https://modrinth.com/{kind}/terralith"));
            assert_eq!(p.loaders, ["fabric", "datapack"]);
        }
    }

    #[test]
    fn catalog_datapack_only_mod_is_never_queued_as_a_mod() {
        let hit = json!({"id":"P","project_type":"mod","categories":["datapack"]});
        for kind in ["datapack", "mod"] {
            let p = parse_modrinth_hit(&hit, kind).unwrap();
            assert_eq!(p.project_type, "datapack");
            assert_eq!(p.loaders, ["datapack"]);
        }
    }

    fn datapack_request(version: &Path) -> InstallMarketItemRequest {
        // Older clients don't send targetSaveName.
        serde_json::from_value(json!({
            "source": "modrinth", "projectId": "P", "versionId": "V", "fileName": "world.zip",
            "downloadUrl": "https://cdn.modrinth.com/data/P/versions/V/world.zip",
            "projectType": "datapack", "targetKind": "version", "targetVersionDir": version,
            "autoSyncPreset": false, "installDependencies": false
        }))
        .unwrap()
    }

    #[test]
    fn modpack_names_have_separate_extension_policy() {
        for name in ["Pack 1.2.mrpack", "整合包.ZIP", "my-pack.MRPACK"] {
            validate_modpack_filename(name).unwrap();
        }
        for name in [
            "pack.jar",
            "pack.zip.exe",
            "pack..zip",
            "NUL.zip",
            "com1.mrpack",
            "a/b.zip",
            r"..\a.mrpack",
            "a:stream.zip",
            "a\n.zip",
            ".zip",
            "x.zip ",
        ] {
            assert!(validate_modpack_filename(name).is_err(), "{name}");
        }
        assert!(validate_filename("pack.mrpack").is_err());
        assert!(validate_filename("mod.jar").is_ok());
    }

    #[test]
    fn project_pages_match_type_and_search_loader_categories() {
        for kind in [
            "modpack",
            "plugin",
            "datapack",
            "shader",
            "resourcepack",
            "mod",
        ] {
            let p = parse_modrinth_hit(
                &json!({"project_id":"P","categories":["fabric","worldgen"]}),
                kind,
            )
            .unwrap();
            assert_eq!(p.page_url, format!("https://modrinth.com/{kind}/P"));
            if kind == "datapack" {
                assert_eq!(p.loaders, ["fabric", "datapack"]);
            } else {
                assert_eq!(p.loaders, ["fabric"]);
            }
        }
    }

    #[test]
    fn lists_worlds_first_and_installs_locally_or_globally() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        assert!(list_version_saves(base).unwrap().is_empty());
        assert!(list_version_saves(Path::new("relative")).is_err());
        let world = base.join("saves/My World");
        fs::create_dir_all(&world).unwrap();
        fs::write(world.join("level.dat"), b"level").unwrap();
        fs::create_dir(base.join("saves/Empty")).unwrap();
        fs::write(base.join("saves/other.txt"), b"").unwrap();
        let saves = list_version_saves(base).unwrap();
        assert_eq!(saves.len(), 2);
        assert_eq!(saves[0].folder_name, "My World");
        assert!(saves[0].has_level_dat && !saves[1].has_level_dat);
        assert_eq!(Path::new(&saves[0].path), world.canonicalize().unwrap());
        let mut req = datapack_request(base);
        let src = base.join("new.zip");
        fs::write(&src, b"new").unwrap();
        validate_install(&req).unwrap();
        install_resource(&req, &src).unwrap();
        assert_eq!(fs::read(base.join("datapacks/world.zip")).unwrap(), b"new");
        req.target_save_name = Some("My World".into());
        validate_install(&req).unwrap();
        let dest = world.join("datapacks/world.zip");
        fs::create_dir(world.join("datapacks")).unwrap();
        let old = base.join("old.zip");
        fs::write(&old, b"old").unwrap();
        fs::hard_link(&old, &dest).unwrap();
        install_resource(&req, &src).unwrap();
        assert_eq!(fs::read(dest).unwrap(), b"new");
        assert_eq!(fs::read(old).unwrap(), b"old");
    }

    #[test]
    fn rejects_unsafe_saves_and_non_zip_datapacks() {
        let tmp = tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("saves/a..b")).unwrap();
        let mut req = datapack_request(tmp.path());
        for name in [
            "",
            ".",
            "..",
            "a..b",
            "not-there",
            "../escape",
            "x/y",
            r"x\y",
            "D:folder",
            "a\nb",
        ] {
            req.target_save_name = Some(name.into());
            assert!(validate_install(&req).is_err(), "{name}");
        }
        req.target_save_name = None;
        req.file_name = "dual.jar".into();
        assert!(validate_install(&req).is_err());
        req.file_name = "world.zip".into();
        req.target_version_dir = None;
        assert!(validate_install(&req).is_err());
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn rejects_linked_save_directories() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as symlink_dir;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir;
        let tmp = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let saves = tmp.path().join("saves");
        fs::create_dir(&saves).unwrap();
        if let Err(err) = symlink_dir(outside.path(), saves.join("alias")) {
            // Windows may require Developer Mode for unprivileged symlinks.
            if cfg!(windows) && err.raw_os_error() == Some(1314) {
                return;
            }
            panic!("{err}");
        }
        assert!(list_version_saves(tmp.path()).unwrap().is_empty());
        let mut req = datapack_request(tmp.path());
        req.target_save_name = Some("alias".into());
        assert!(validate_install(&req).is_err());
        req.target_save_name = None;
        symlink_dir(outside.path(), tmp.path().join("datapacks")).unwrap();
        assert!(validate_install(&req).is_err());
    }

    #[test]
    fn cleanup_keeps_preview_and_removes_incomplete_and_expired_downloads() {
        let tmp = tempdir().unwrap();
        let storage = CasStorage::new(tmp.path()).unwrap();
        let root = tmp.path().join("tmp_modpacks");
        cleanup_stale_tmp_modpacks(&storage);
        assert!(!root.exists());
        let ready = TaskDir::create(root.clone()).unwrap();
        let preview = ready.path.join("pack.mrpack");
        fs::write(&preview, b"preview").unwrap();
        ready.keep();
        fs::create_dir(root.join("empty")).unwrap();
        fs::create_dir(root.join("failed")).unwrap();
        fs::write(root.join("failed/.partial"), b"").unwrap();
        let expired = root.join("expired.zip");
        File::create(&expired)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(90000))
            .unwrap();
        cleanup_stale_tmp_modpacks(&storage);
        assert!(preview.exists());
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn streamed_archive_requires_size_hash_zip_and_checks_cancellation() {
        let tmp = tempdir().unwrap();
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        writer
            .start_file(
                "modrinth.index.json",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.write_all(b"{}").unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        let digest = |data: &[u8]| hex::encode(Sha512::digest(data));
        let verify = |data: &[u8], size, hash, cancel: bool| {
            let dir = TaskDir::create(tmp.path().to_owned()).unwrap();
            let dest = dir.path.join("test.mrpack");
            let response = tauri::http::Response::new(data.to_vec()).into();
            let expected = Expected {
                size,
                sha512: Some(hash),
                ..Expected::default()
            };
            let flag = AtomicBool::new(false);
            let result = tauri::async_runtime::block_on(write_verified_archive(
                response,
                &dest,
                expected,
                1,
                1,
                Some(&flag),
                &|_| flag.store(cancel, Ordering::Relaxed),
            ));
            if result.is_ok() {
                assert_eq!(fs::read(dest).unwrap(), data);
            }
            result
        };
        let size = bytes.len() as u64;
        verify(&bytes, size, digest(&bytes), false).unwrap();
        assert!(verify(&bytes, size + 1, digest(&bytes), false).is_err());
        assert!(verify(&bytes, size - 1, digest(&bytes), false).is_err());
        assert!(verify(&bytes, size, digest(b"wrong"), false).is_err());
        assert!(verify(b"html", 4, digest(b"html"), false).is_err());
        assert!(matches!(
            verify(&bytes, size, digest(&bytes), true),
            Err(AppError::Cancelled(_))
        ));
    }

    #[test]
    fn cancelled_modpack_never_starts_download() {
        let tmp = tempdir().unwrap();
        let storage = Arc::new(CasStorage::new(tmp.path()).unwrap());
        let db = Arc::new(Database::open(&storage.db_path()).unwrap());
        let req = serde_json::from_value(json!({
            "source":"modrinth","projectId":"p","versionId":"v","fileName":"p.mrpack",
            "downloadUrl":"https://cdn.modrinth.com/p.mrpack"
        }))
        .unwrap();
        let result = tauri::async_runtime::block_on(download_market_modpack(
            db,
            storage,
            Arc::new(AtomicBool::new(true)),
            req,
            None,
            |_| panic!("unexpected progress"),
        ));
        assert!(matches!(result, Err(AppError::Cancelled(_))));
        assert!(!tmp.path().join("tmp_modpacks").exists());
    }
}

#[cfg(test)]
mod reliability_tests {
    use super::*;
    #[test]
    fn swap_persists_supported_loaders_and_preserves_disabled_state() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = db
            .create_preset(&crate::models::CreatePresetInput {
                name: "test".into(),
                description: String::new(),
                mc_version: String::new(),
                loader: "mixed".into(),
                accent_color: String::new(),
            })
            .unwrap();
        let src = tmp.path().join("old.jar.disabled");
        std::fs::write(&src, b"old").unwrap();
        sync_engine::import_jar_paths(&db, &cas, &[src], Some(&p.id), |_| {}).unwrap();
        let mut info = db.get_preset_mods(&p.id).unwrap().remove(0).mod_info;
        let old = info.hash.clone();
        info.hash = cas.store_blob_from_bytes(b"new").unwrap().0;
        info.loader = ModLoader::Fabric;
        info.supported_loaders = vec![ModLoader::Fabric, ModLoader::Quilt];
        swap_update(&db, &p.id, &old, &info).unwrap();
        let item = db.get_preset_mods(&p.id).unwrap().remove(0);
        assert!(!item.enabled);
        assert_eq!(item.mod_info.supported_loaders, info.supported_loaders);
        let mut unknown = item.clone();
        unknown.mod_info.loader = ModLoader::Unknown;
        let mut missing = item.clone();
        missing.mod_hash = "0".repeat(64);
        let mods = [unknown, missing, item];
        let hashes = hash_updates(&cas, &p, &mods);
        assert_eq!(hashes.len(), 1);
        assert_eq!(hashes[0].0, "fabric");
    }

    #[test]
    fn combined_pages_interleave_then_drain_short_source() {
        let projects = |ids: &[u64]| {
            ids.iter()
                .map(|id| {
                    parse_modrinth_hit(&json!({"id":id.to_string(),"downloads":id}), "mod").unwrap()
                })
                .collect::<Vec<_>>()
        };
        let page = |sort, offset| {
            merge_page(
                projects(&[8, 6, 4, 3, 1]),
                projects(&[9, 7]),
                sort,
                offset,
                3,
            )
            .into_iter()
            .map(|p| p.downloads)
            .collect::<Vec<_>>()
        };
        assert_eq!(page("relevance", 0), [8, 9, 6]);
        assert_eq!(page("relevance", 3), [7, 4, 3]);
        assert_eq!(page("relevance", 6), [1]);
        assert!(page("relevance", 9).is_empty());
        assert_eq!(page("downloads", 0), [9, 8, 7]);
        assert_eq!(page("downloads", 3), [6, 4, 3]);
    }

    #[test]
    fn combined_search_rejects_extreme_pages_and_trims_tail() {
        assert!(search_window(usize::MAX, 40, COMBINED_SEARCH_LIMIT).is_err());
        assert!(search_window(11, 40, COMBINED_SEARCH_LIMIT).is_err());
        assert_eq!(
            search_window(23, 18, COMBINED_SEARCH_LIMIT).unwrap(),
            (396, 4)
        );
        assert_eq!(
            search_window(0, 99, COMBINED_SEARCH_LIMIT).unwrap(),
            (0, 40)
        );
    }

    #[test]
    fn curseforge_search_never_exceeds_ten_thousand() {
        assert_eq!(search_window(250, 40, CF_SEARCH_LIMIT).unwrap(), (9960, 40));
        assert_eq!(search_window(556, 18, CF_SEARCH_LIMIT).unwrap(), (9990, 10));
        assert!(search_window(251, 40, CF_SEARCH_LIMIT).is_err());
    }
}
