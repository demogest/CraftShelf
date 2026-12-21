use super::mirror::{catalog_client, loader_url, BMCLAPI_BASE};
use super::{fetch_json_cancellable, installer_urls, urls_for, DownloadContext};
use crate::core::download_scheduler::{redact_urls_in_message, DownloadScheduler};
use crate::core::version_scanner::validate_version_id;
use crate::error::{AppError, AppResult};
use crate::models::{RemoteAddonOption, RemoteAddonsBundle, RemoteMcVersion};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::Path;

pub async fn fetch_remote_mc_versions(
    mirror: &str,
    scheduler: &DownloadScheduler,
) -> AppResult<Vec<RemoteMcVersion>> {
    let policy = scheduler.policy();
    let _ = crate::core::mirror_router::probe_group(
        crate::core::mirror_router::MirrorGroup::Minecraft,
        &policy,
        mirror,
    )
    .await;
    let client = catalog_client(Some(scheduler))?;
    let _permit = scheduler.acquire_permit().await;
    fetch_mc_versions(&client, mirror, None).await
}

pub(crate) async fn fetch_mc_versions(
    client: &Client,
    mirror: &str,
    job: Option<(&DownloadContext, &Path)>,
) -> AppResult<Vec<RemoteMcVersion>> {
    let doc = fetch_json_cancellable(
        client,
        &urls_for(
            "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
            mirror,
        ),
        job,
    )
    .await?;
    if !doc["versions"].is_array() {
        return Err(AppError::Other("版本清单格式错误".into()));
    }
    let mut out = Vec::new();
    if let Some(arr) = doc.get("versions").and_then(|v| v.as_array()) {
        for item in arr {
            let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let version_type = item
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("release")
                .to_string();
            let release_time = item
                .get("releaseTime")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let vurl = item
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            out.push(RemoteMcVersion {
                id: id.to_string(),
                version_type,
                release_time,
                url: vurl,
            });
        }
    }
    Ok(out)
}

pub async fn fetch_remote_addons(mirror: &str, mc_version: &str) -> AppResult<RemoteAddonsBundle> {
    fetch_addon_catalog(mirror, mc_version, None).await
}

pub(super) fn merge_addon_catalog_results(
    mc_version: &str,
    fabric: AppResult<Vec<RemoteAddonOption>>,
    quilt: AppResult<Vec<RemoteAddonOption>>,
    forge: AppResult<Vec<RemoteAddonOption>>,
    neoforge: AppResult<Vec<RemoteAddonOption>>,
    optifine: AppResult<Vec<RemoteAddonOption>>,
) -> AppResult<RemoteAddonsBundle> {
    let mut succeeded = 0usize;
    let mut errors = Vec::new();
    let mut unpack = |kind: &str, res: AppResult<Vec<RemoteAddonOption>>| match res {
        Ok(list) => {
            succeeded += 1;
            list
        }
        Err(err) => {
            let detail = redact_urls_in_message(&err.to_string());
            eprintln!("[CraftShelf] 获取 {mc_version} {kind} 加载器列表失败：{detail}");
            errors.push(format!("{kind}: {detail}"));
            Vec::new()
        }
    };

    let fabric = unpack("fabric", fabric);
    let quilt = unpack("quilt", quilt);
    let forge = unpack("forge", forge);
    let neoforge = unpack("neoforge", neoforge);
    let optifine = unpack("optifine", optifine);

    if succeeded == 0 {
        return Err(AppError::Other(format!(
            "获取加载器列表全部失败：{}",
            errors.join("；")
        )));
    }

    Ok(RemoteAddonsBundle {
        mc_version: mc_version.into(),
        fabric,
        quilt,
        forge,
        neoforge,
        optifine,
    })
}

pub(crate) async fn fetch_addon_catalog(
    mirror: &str,
    mc_version: &str,
    scheduler: Option<&DownloadScheduler>,
) -> AppResult<RemoteAddonsBundle> {
    let client = catalog_client(scheduler)?;
    validate_version_id(mc_version)?;
    let (fabric, quilt, forge, neoforge, optifine) = futures_util::join!(
        fetch_options(scheduler, &client, mirror, mc_version, "fabric"),
        fetch_options(scheduler, &client, mirror, mc_version, "quilt"),
        fetch_options(scheduler, &client, mirror, mc_version, "forge"),
        fetch_options(scheduler, &client, mirror, mc_version, "neoforge"),
        fetch_options(scheduler, &client, mirror, mc_version, "optifine")
    );
    merge_addon_catalog_results(mc_version, fabric, quilt, forge, neoforge, optifine)
}

pub(crate) async fn fetch_single_addon_options(
    mirror: &str,
    mc_version: &str,
    kind: &str,
    scheduler: Option<&DownloadScheduler>,
) -> AppResult<Vec<RemoteAddonOption>> {
    let normalized = kind.trim().to_ascii_lowercase();
    if !matches!(
        normalized.as_str(),
        "fabric" | "quilt" | "forge" | "neoforge" | "optifine"
    ) {
        return Err(AppError::InvalidInput(format!(
            "不支持的加载器类型：{kind}"
        )));
    }
    let client = catalog_client(scheduler)?;
    validate_version_id(mc_version)?;
    fetch_options(scheduler, &client, mirror, mc_version, &normalized).await
}

async fn official_loader_list(client: &Client, kind: &str, mc: &str) -> AppResult<Vec<Value>> {
    let (base, prefix) = if kind == "forge" {
        (
            "https://maven.minecraftforge.net/net/minecraftforge/forge",
            format!("{mc}-"),
        )
    } else {
        let parts: Vec<_> = mc.split('.').collect();
        if parts.first() != Some(&"1") || parts.len() < 2 || parts[1].parse::<u32>().is_err() {
            return Ok(vec![]);
        }
        (
            "https://maven.neoforged.net/releases/net/neoforged/neoforge",
            format!("{}.{}.", parts[1], parts.get(2).unwrap_or(&"0")),
        )
    };
    let xml = async {
        client
            .get(format!("{base}/maven-metadata.xml"))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    }
    .await
    .map_err(|e| AppError::Other(format!("{kind} Maven 清单请求失败：{e}")))?;
    if !xml.contains("<versions>") || !xml.contains("</versions>") {
        return Err(AppError::Other(format!("{kind} Maven 清单无效")));
    }
    let mut versions: Vec<_> = xml
        .split("<version>")
        .skip(1)
        .filter_map(|v| v.split_once("</version>").map(|(s, _)| s.trim()))
        .filter(|v| v.starts_with(&prefix))
        .map(|v| {
            if kind == "forge" {
                &v[prefix.len()..]
            } else {
                v
            }
        })
        .collect();
    versions.sort_by_cached_key(|v| {
        std::cmp::Reverse(
            v.split('.')
                .map(|s| {
                    s.split('-')
                        .next()
                        .unwrap_or("")
                        .parse::<u32>()
                        .unwrap_or(0)
                })
                .collect::<Vec<_>>(),
        )
    });
    Ok(versions.into_iter().map(|v| json!({"version":v})).collect())
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum NatToken {
    Text(String),
    Num(u64),
}

fn natural_tokens(s: &str) -> Vec<NatToken> {
    let mut tokens = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_ascii_digit() {
            let mut num = 0u64;
            while let Some(&d) = chars.peek() {
                if let Some(digit) = d.to_digit(10) {
                    num = num.saturating_mul(10).saturating_add(digit as u64);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(NatToken::Num(num));
        } else if matches!(ch, '_' | '-' | '.') {
            chars.next();
        } else {
            let mut text = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_digit() || matches!(c, '_' | '-' | '.') {
                    break;
                }
                text.push(c.to_ascii_uppercase());
                chars.next();
            }
            if !text.is_empty() {
                tokens.push(NatToken::Text(text));
            }
        }
    }
    tokens
}

fn optifine_sort_key(item: &Value) -> (Vec<NatToken>, bool, u64) {
    let t = item["type"].as_str().unwrap_or("");
    let p = item["patch"].as_str().unwrap_or("");
    let combined = if t.is_empty() {
        p.to_string()
    } else if p.is_empty() {
        t.to_string()
    } else {
        format!("{t}_{p}")
    };
    if let Some((base, suffix)) = combined.rsplit_once('_').filter(|(_, r)| {
        r.get(..3)
            .is_some_and(|pre| pre.eq_ignore_ascii_case("pre"))
    }) {
        let preview_num =
            suffix[3..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .fold(0u64, |acc, c| {
                    acc.saturating_mul(10)
                        .saturating_add(c.to_digit(10).unwrap_or(0) as u64)
                });
        (natural_tokens(base), false, preview_num)
    } else {
        (natural_tokens(&combined), true, 0)
    }
}

pub(super) fn sort_optifine_items(list: &mut [Value]) {
    list.sort_by_key(|v| std::cmp::Reverse(optifine_sort_key(v)));
}

async fn fetch_options(
    scheduler: Option<&DownloadScheduler>,
    client: &Client,
    mirror: &str,
    mc: &str,
    kind: &str,
) -> AppResult<Vec<RemoteAddonOption>> {
    let _permit = match scheduler {
        Some(scheduler) => Some(scheduler.acquire_permit().await),
        None => None,
    };
    let bmcl = match kind {
        "forge" => format!("{BMCLAPI_BASE}/forge/minecraft/{mc}"),
        "neoforge" => format!("{BMCLAPI_BASE}/neoforge/list/{mc}"),
        "optifine" => format!("{BMCLAPI_BASE}/optifine/{mc}"),
        _ => loader_url(kind, mc),
    };
    let api = async {
        let data = fetch_json_cancellable(client, &urls_for(&bmcl, mirror), None).await?;
        let mut list = data
            .as_array()
            .cloned()
            .ok_or_else(|| AppError::Other(format!("{kind} 接口返回格式错误")))?;
        if kind == "forge" {
            list.sort_by_key(|v| std::cmp::Reverse(v["build"].as_u64().unwrap_or_default()));
        } else if kind == "optifine" {
            sort_optifine_items(&mut list);
        } else if kind == "neoforge" {
            list.reverse();
        }
        Ok::<_, AppError>(list)
    };
    let items = if matches!(kind, "forge" | "neoforge") {
        if mirror == "official" {
            match official_loader_list(client, kind, mc).await {
                Ok(v) => v,
                Err(_) => api.await?,
            }
        } else {
            match api.await {
                Ok(v) => v,
                Err(_) => official_loader_list(client, kind, mc).await?,
            }
        }
    } else {
        api.await?
    };
    let mut out = vec![];
    for item in items.into_iter().take(30) {
        let invalid = || AppError::Other(format!("{kind} 版本信息不完整"));
        let (version, raw_id, download_url) = match kind {
            "optifine" => {
                let t = item["type"].as_str().ok_or_else(invalid)?;
                let p = item["patch"].as_str().ok_or_else(invalid)?;
                (
                    format!("{t}_{p}"),
                    format!("{t}/{p}"),
                    Some(format!("{bmcl}/{t}/{p}")),
                )
            }
            "forge" | "neoforge" => {
                let v = item["version"]
                    .as_str()
                    .or_else(|| item["rawVersion"].as_str())
                    .ok_or_else(invalid)?;
                let raw = item["rawVersion"].as_str().unwrap_or(v);
                let id = item["build"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| raw.to_owned());
                (
                    v.to_owned(),
                    id,
                    installer_urls(kind, mc, raw, mirror).into_iter().next(),
                )
            }
            _ => {
                let v = item["loader"]["version"].as_str().ok_or_else(invalid)?;
                (v.into(), v.into(), None)
            }
        };
        out.push(RemoteAddonOption {
            kind: kind.into(),
            version,
            raw_id,
            mc_version: mc.into(),
            download_url,
            recommended: out.is_empty() && (kind != "fabric" || item["loader"]["stable"] == true),
        });
    }
    Ok(out)
}
