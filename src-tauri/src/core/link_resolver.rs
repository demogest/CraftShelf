use super::app_config;
use super::marketplace::{self, checked_response, network_error, CURSEFORGE_API, MODRINTH_API};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{MarketProject, MarketVersionFile, ResolvedExternalLink};
use percent_encoding::percent_decode_str;
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub enum ParsedExternalLink {
    Modrinth {
        project_ref: Option<String>,
        version_hint: Option<String>,
        type_hint: Option<String>,
    },
    CurseForge {
        project: CurseForgeProject,
        file_id: Option<u64>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum CurseForgeProject {
    Id(u64),
    Slug(String, Option<u32>),
}

fn invalid() -> AppError {
    AppError::InvalidInput("无效或不支持的 Modrinth / CurseForge 链接".into())
}

fn decode(s: &str) -> AppResult<String> {
    let decoded = percent_decode_str(s).decode_utf8().map_err(|_| invalid())?;
    if decoded.is_empty()
        || decoded == "."
        || decoded.contains("..")
        || decoded.contains(['/', '\\', '%'])
        || decoded.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    Ok(decoded.into_owned())
}

fn identifier(s: &str) -> AppResult<String> {
    if s.len() > 128
        || !s.bytes().any(|b| b.is_ascii_alphanumeric())
        || s.contains("..")
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
    {
        return Err(invalid());
    }
    Ok(s.to_owned())
}

fn numeric(s: &str) -> AppResult<u64> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    s.parse().ok().filter(|n| *n > 0).ok_or_else(invalid)
}

fn parameter(query: &str, names: &[&str]) -> AppResult<Option<String>> {
    let mut result = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key)?;
        if names.iter().any(|name| key.eq_ignore_ascii_case(name)) {
            if result.is_some() {
                return Err(invalid());
            }
            result = Some(decode(value)?);
        }
    }
    Ok(result)
}

fn modrinth(
    project: Option<&str>,
    version: Option<&str>,
    kind: Option<&str>,
) -> AppResult<ParsedExternalLink> {
    if project.is_none() && version.is_none() {
        return Err(invalid());
    }
    Ok(ParsedExternalLink::Modrinth {
        project_ref: project.map(identifier).transpose()?,
        version_hint: version.map(identifier).transpose()?,
        type_hint: kind.filter(|s| *s != "project").map(str::to_owned),
    })
}

fn modrinth_project(kind: &str, parts: &[&str]) -> AppResult<ParsedExternalLink> {
    if !matches!(
        kind,
        "project" | "mod" | "modpack" | "shader" | "resourcepack" | "datapack" | "plugin"
    ) {
        return Err(invalid());
    }
    match parts {
        [id] | [id, "versions" | "changelog" | "gallery"] => modrinth(Some(id), None, Some(kind)),
        [id, "version", version] => modrinth(Some(id), Some(version), Some(kind)),
        _ => Err(invalid()),
    }
}

fn curseforge_web(parts: &[&str]) -> AppResult<ParsedExternalLink> {
    let (project, tail) = match parts {
        ["projects", id, tail @ ..] => {
            let project = if id.bytes().all(|b| b.is_ascii_digit()) {
                CurseForgeProject::Id(numeric(id)?)
            } else {
                CurseForgeProject::Slug(identifier(id)?, None)
            };
            (project, tail)
        }
        ["minecraft", section, slug, tail @ ..] => {
            let hint = match *section {
                "mc-mods" => 6,
                "modpacks" => 4471,
                "shaders" => 6552,
                "texture-packs" => 12,
                "data-packs" => 6945,
                "customization" => 4546,
                _ => return Err(invalid()),
            };
            (CurseForgeProject::Slug(identifier(slug)?, Some(hint)), tail)
        }
        _ => return Err(invalid()),
    };
    let file_id = match tail {
        [] => None,
        ["files" | "download", id] => Some(numeric(id)?),
        _ => return Err(invalid()),
    };
    Ok(ParsedExternalLink::CurseForge { project, file_id })
}

pub fn parse_external_link(raw: &str) -> AppResult<ParsedExternalLink> {
    let raw = raw.trim().trim_matches(['<', '>', '"', '\'']).trim();
    if raw.len() > 8192 || raw.contains('\\') || raw.chars().any(char::is_control) {
        return Err(invalid());
    }
    // Match the literal authority and decode segments before any URL parser
    // can collapse dot segments or normalize credentials and backslashes.
    let raw = raw.split('#').next().unwrap_or_default();
    let (address, query) = raw.split_once('?').unwrap_or((raw, ""));
    let (scheme, rest) = address.split_once("://").ok_or_else(invalid)?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.strip_suffix('/').unwrap_or(path);
    let decoded = if path.is_empty() {
        Vec::new()
    } else {
        path.split('/').map(decode).collect::<AppResult<Vec<_>>>()?
    };
    let parts: Vec<_> = decoded.iter().map(String::as_str).collect();
    let host = host.to_ascii_lowercase();
    match (
        scheme.to_ascii_lowercase().as_str(),
        host.as_str(),
        parts.as_slice(),
    ) {
        ("modrinth", "install", []) => {
            let project = parameter(query, &["project", "slug", "i"])?;
            let version = parameter(query, &["version", "v"])?;
            modrinth(project.as_deref(), version.as_deref(), None)
        }
        ("modrinth", "version", [id]) => modrinth(None, Some(id), None),
        ("modrinth", kind, parts) => modrinth_project(kind, parts),
        ("http" | "https", "modrinth.com" | "www.modrinth.com", [kind, tail @ ..]) => {
            modrinth_project(kind, tail)
        }
        ("http" | "https", "cdn.modrinth.com", ["data", id, "versions", version, _]) => {
            modrinth(Some(id), Some(version), None)
        }
        ("curseforge", "install", []) => {
            let project = parameter(query, &["addonId", "projectId"])?.ok_or_else(invalid)?;
            let file = parameter(query, &["fileId"])?;
            Ok(ParsedExternalLink::CurseForge {
                project: CurseForgeProject::Id(numeric(&project)?),
                file_id: file.as_deref().map(numeric).transpose()?,
            })
        }
        (
            "http" | "https",
            "www.curseforge.com" | "legacy.curseforge.com" | "curseforge.com",
            parts,
        ) => curseforge_web(parts),
        _ => Err(invalid()),
    }
}

async fn fetch(request: RequestBuilder, service: &str) -> AppResult<Value> {
    let resp = request.send().await.map_err(network_error)?;
    checked_response(resp, service)
        .await?
        .json()
        .await
        .map_err(network_error)
}

fn modrinth_modes(
    project: &mut MarketProject,
    pinned: Option<&MarketVersionFile>,
    hint: Option<&str>,
) -> (bool, bool) {
    if !matches!(project.project_type.as_str(), "mod" | "datapack") {
        return (false, false);
    }
    let loaders = |values: &[String]| {
        let has_mod = values.iter().any(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "fabric" | "forge" | "neoforge" | "quilt"
            )
        });
        let has_pack = values.iter().any(|s| s.eq_ignore_ascii_case("datapack"));
        (has_mod, has_pack)
    };
    let (has_mod, has_pack) = loaders(&project.loaders);
    let pinned_pack = pinned.is_some_and(|v| loaders(&v.loaders) == (false, true));
    let pack_mode = pinned_pack || has_pack || project.project_type == "datapack";
    let mod_mode = has_mod || !pack_mode;
    let kind = if pack_mode && (!mod_mode || pinned_pack || hint == Some("datapack")) {
        "datapack"
    } else {
        "mod"
    };
    project.project_type = kind.into();
    project.page_url = format!("https://modrinth.com/{kind}/{}", project.slug);
    (mod_mode, pack_mode)
}

async fn resolve_modrinth(
    client: &Client,
    project_ref: Option<String>,
    version_hint: Option<String>,
) -> AppResult<(MarketProject, Option<MarketVersionFile>)> {
    let mut pinned = None;
    let reference = match project_ref {
        Some(reference) => reference,
        None => {
            let id = version_hint.as_deref().ok_or_else(invalid)?;
            let version = marketplace::pinned_version(client, "modrinth", "", id, None).await?;
            let reference = identifier(&version.project_id)?;
            pinned = Some(version);
            reference
        }
    };
    let doc = fetch(
        client.get(format!("{MODRINTH_API}/project/{reference}")),
        "Modrinth",
    )
    .await?;
    let mut project = marketplace::parse_modrinth_hit(&doc, "unknown").ok_or_else(invalid)?;
    let id = identifier(&project.id)?;
    if let Some(hint) = version_hint.filter(|_| pinned.is_none()) {
        let version = fetch(
            client.get(format!("{MODRINTH_API}/project/{id}/version/{hint}")),
            "Modrinth",
        )
        .await?;
        if version["project_id"] != id {
            return Err(AppError::Other("Modrinth 版本不属于指定项目".into()));
        }
        let versions =
            marketplace::parse_modrinth_versions(client, &id, &Default::default(), vec![version])
                .await?;
        pinned = Some(
            versions
                .into_iter()
                .next()
                .ok_or_else(|| AppError::NotFound("找不到指定版本的文件".into()))?,
        );
    }
    if pinned.as_ref().is_some_and(|v| v.project_id != id) {
        return Err(invalid());
    }
    let request = client
        .get(format!("{MODRINTH_API}/project/{id}/members"))
        .timeout(Duration::from_secs(3));
    let members = fetch(request, "Modrinth").await.ok();
    project.author = members
        .as_ref()
        .and_then(Value::as_array)
        .and_then(|members| {
            members.iter().find(|m| {
                m["role"]
                    .as_str()
                    .is_some_and(|r| r.eq_ignore_ascii_case("owner"))
            })
        })
        .and_then(|owner| owner["user"]["username"].as_str())
        .unwrap_or("Modrinth")
        .into();
    Ok((project, pinned))
}

fn curseforge_type(class_id: Option<u64>) -> &'static str {
    match class_id {
        Some(6) => "mod",
        Some(4471) => "modpack",
        Some(6552) => "shader",
        Some(12) => "resourcepack",
        Some(6945) => "datapack",
        _ => "unknown",
    }
}

async fn curseforge_project(
    client: &Client,
    key: &str,
    reference: CurseForgeProject,
) -> AppResult<MarketProject> {
    let request = |path: &str| {
        client
            .get(format!("{CURSEFORGE_API}/mods/{path}"))
            .header("x-api-key", key)
    };
    let item = match reference {
        CurseForgeProject::Id(id) => {
            let mut doc = fetch(request(&id.to_string()), "CurseForge").await?;
            if doc["data"]["id"] != id {
                return Err(invalid());
            }
            doc["data"].take()
        }
        CurseForgeProject::Slug(slug, hint) => {
            let mut found = None;
            for class in hint.map(Some).into_iter().chain([None]) {
                let mut search = request("search").query(&[("gameId", "432"), ("slug", &slug)]);
                if let Some(class) = class {
                    search = search.query(&[("classId", class)]);
                }
                let doc = fetch(search, "CurseForge").await?;
                found = doc["data"]
                    .as_array()
                    .and_then(|items| {
                        items.iter().find(|item| {
                            item["slug"]
                                .as_str()
                                .is_some_and(|s| s.eq_ignore_ascii_case(&slug))
                        })
                    })
                    .cloned();
                if found.is_some() {
                    break;
                }
            }
            found.ok_or_else(|| AppError::NotFound(format!("找不到 CurseForge 项目 {slug}")))?
        }
    };
    marketplace::parse_curseforge_mod(&item, curseforge_type(item["classId"].as_u64()))
        .ok_or_else(invalid)
}

pub async fn resolve_external_link(
    db: &Database,
    raw_url: &str,
) -> AppResult<ResolvedExternalLink> {
    let parsed = parse_external_link(raw_url)?;
    let mut result = ResolvedExternalLink {
        raw_url: raw_url.into(),
        source: String::new(),
        project: None,
        pinned_version: None,
        pinned_version_id: None,
        supported: false,
        unsupported_reason: None,
        needs_curseforge_key: false,
        supports_mod_mode: false,
        supports_datapack_mode: false,
    };
    let (project, pinned) = match parsed {
        ParsedExternalLink::Modrinth {
            project_ref,
            version_hint,
            type_hint,
        } => {
            let client = marketplace::build_client()?;
            let (mut project, pinned) =
                resolve_modrinth(&client, project_ref, version_hint).await?;
            (result.supports_mod_mode, result.supports_datapack_mode) =
                modrinth_modes(&mut project, pinned.as_ref(), type_hint.as_deref());
            (project, pinned)
        }
        ParsedExternalLink::CurseForge { project, file_id } => {
            let Some(key) = app_config::get_curseforge_api_key(db)? else {
                result.source = "curseforge".into();
                result.needs_curseforge_key = true;
                return Ok(result);
            };
            let client = marketplace::build_client()?;
            let key = marketplace::sanitize_curseforge_key(&key);
            let project = curseforge_project(&client, &key, project).await?;
            let pinned = match file_id {
                Some(id) => Some(
                    marketplace::pinned_version(
                        &client,
                        "curseforge",
                        &project.id,
                        &id.to_string(),
                        Some(&key),
                    )
                    .await?,
                ),
                None => None,
            };
            result.supports_mod_mode = project.project_type == "mod";
            result.supports_datapack_mode = project.project_type == "datapack";
            (project, pinned)
        }
    };
    result.source = project.source.clone();
    result.supported = matches!(
        project.project_type.as_str(),
        "mod" | "modpack" | "resourcepack" | "shader" | "datapack"
    );
    if !result.supported {
        result.unsupported_reason =
            Some("暂不支持自动安装服务端插件、世界存档等资源，请在原站页面下载。".into());
    }
    result.project = Some(project);
    result.pinned_version_id = pinned.as_ref().map(|v| v.version_id.clone());
    result.pinned_version = pinned;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn modrinth_projects_and_versions() {
        for kind in [
            "mod",
            "modpack",
            "datapack",
            "project",
            "shader",
            "resourcepack",
            "plugin",
        ] {
            for prefix in ["modrinth://", "https://modrinth.com/"] {
                let link =
                    format!("  <{prefix}{kind}/my%2Dproject/version/1.2%2Bbuild/?x=1#files> ");
                assert_eq!(
                    parse_external_link(&link).unwrap(),
                    ParsedExternalLink::Modrinth {
                        project_ref: Some("my-project".into()),
                        version_hint: Some("1.2+build".into()),
                        type_hint: (kind != "project").then(|| kind.into())
                    }
                );
            }
        }
        for suffix in ["", "/", "/versions", "/gallery/", "/changelog#abc"] {
            assert_eq!(
                parse_external_link(&format!("'http://MODRINTH.com/mod/X{suffix}'")).unwrap(),
                modrinth(Some("X"), None, Some("mod")).unwrap()
            );
        }
    }

    #[test]
    fn modrinth_cdn_and_install_aliases() {
        for raw in [
            "https://cdn.modrinth.com/data/P/versions/V/mod%20file.jar",
            "modrinth://install?project=P&version=V",
            "MODRINTH://install?slug=P&v=V",
            "modrinth://install?i=%50&v=%56",
        ] {
            assert_eq!(
                parse_external_link(raw).unwrap(),
                modrinth(Some("P"), Some("V"), None).unwrap()
            );
        }
        for raw in ["modrinth://version/V", "modrinth://install?version=V"] {
            assert_eq!(
                parse_external_link(raw).unwrap(),
                modrinth(None, Some("V"), None).unwrap()
            );
        }
        assert_eq!(
            parse_external_link("modrinth://install?slug=my-mod").unwrap(),
            modrinth(Some("my-mod"), None, None).unwrap()
        );
    }

    #[test]
    fn curseforge_sections_and_file_ids() {
        for (section, class) in [
            ("mc-mods", 6),
            ("modpacks", 4471),
            ("shaders", 6552),
            ("texture-packs", 12),
            ("data-packs", 6945),
            ("customization", 4546),
        ] {
            for host in [
                "curseforge.com",
                "www.curseforge.com",
                "legacy.curseforge.com",
            ] {
                let raw =
                    format!("https://{host}/minecraft/{section}/my-pack/files/456/?a=1#files");
                assert_eq!(
                    parse_external_link(&raw).unwrap(),
                    ParsedExternalLink::CurseForge {
                        project: CurseForgeProject::Slug("my-pack".into(), Some(class)),
                        file_id: Some(456)
                    }
                );
            }
        }
        for raw in [
            "curseforge://install?ADDONID=123&FileId=456",
            "CURSEFORGE://INSTALL?projectId=123&fileID=456",
            "https://legacy.curseforge.com/projects/123/download/456",
        ] {
            assert_eq!(
                parse_external_link(raw).unwrap(),
                ParsedExternalLink::CurseForge {
                    project: CurseForgeProject::Id(123),
                    file_id: Some(456)
                }
            );
        }
        assert_eq!(
            parse_external_link("https://curseforge.com/projects/my-mod").unwrap(),
            ParsedExternalLink::CurseForge {
                project: CurseForgeProject::Slug("my-mod".into(), None),
                file_id: None
            }
        );
        assert_eq!(
            parse_external_link("curseforge://install?addonId=1").unwrap(),
            ParsedExternalLink::CurseForge {
                project: CurseForgeProject::Id(1),
                file_id: None
            }
        );
    }

    #[test]
    fn rejects_unsafe_or_ambiguous_links_before_normalization() {
        for raw in [
            "ftp://modrinth.com/mod/test",
            "https://evil.com/mod/test",
            "https://modrinth.com.example/mod/test",
            "https://evil@modrinth.com/mod/test",
            "https://modrinth.com:443/mod/test",
            "http://www.curseforge.com.evil/projects/123",
            "https://modrinth.com/a/../mod/test",
            "https://modrinth.com/mod/%2E%2E/mod/test",
            "modrinth://mod/a%2fb",
            "modrinth://mod/foo%5Cbar",
            "modrinth://mod/X/version/a%3Fb",
            "modrinth://mod/a%00",
            "modrinth://mod/a%ff",
            "modrinth://project/a%252fb",
            "modrinth://version/a..b",
            "modrinth://mod/a/b",
            "modrinth://install?slug=x&project=y",
            "modrinth://install?i=..",
            "modrinth://install",
            "modrinth://install?version=a%0db",
            "modrinth://mod/a\nb",
            "https://cdn.modrinth.com/data/p/versions/v/%2fescape",
            "https://cdn.modrinth.com/data/p/versions/v/",
            "curseforge://install?addonId=1&fileId=abc",
            "curseforge://install?addonId=0",
            "curseforge://install?addonId=1&projectId=2",
            "curseforge://install?fileId=34",
            "https://curseforge.com/minecraft/worlds/xyz",
            "https://curseforge.com/projects/t/files/1%2f2",
        ] {
            assert!(parse_external_link(raw).is_err(), "{raw}");
        }
        assert!(parse_external_link(&format!("modrinth://mod/{}", "x".repeat(129))).is_err());
    }

    #[test]
    fn classifies_pure_dual_and_pinned_datapacks() {
        let project = |kind: &str, loaders: &[&str]| {
            marketplace::parse_modrinth_hit(&json!({
            "id":"p","slug":"pack","project_type":kind,"loaders":loaders,"categories":["worldgen"],
            "versions":["version-id"], "game_versions":["1.21"]
        }), "unknown").unwrap()
        };
        let mut pure = project("mod", &["datapack"]);
        assert_eq!(pure.game_versions, ["1.21"]);
        assert_eq!(modrinth_modes(&mut pure, None, None), (false, true));
        assert_eq!(pure.page_url, "https://modrinth.com/datapack/pack");
        let pinned = tauri::async_runtime::block_on(marketplace::parse_modrinth_versions(
            &Client::new(),
            "p",
            &Default::default(),
            vec![json!({"id":"v", "files":[{"filename":"pack.zip"}], "loaders":["datapack"]})],
        ))
        .unwrap()
        .remove(0);
        for loader in ["fabric", "forge", "neoforge", "quilt"] {
            let mut dual = project("mod", &[loader, "datapack"]);
            assert_eq!(modrinth_modes(&mut dual, None, None), (true, true));
            assert_eq!(dual.project_type, "mod");
            assert_eq!(
                modrinth_modes(&mut dual, None, Some("datapack")),
                (true, true)
            );
            assert_eq!(dual.project_type, "datapack");
            assert_eq!(
                modrinth_modes(&mut dual, Some(&pinned), Some("mod")),
                (true, true)
            );
            assert_eq!(dual.project_type, "datapack");
        }
        assert_eq!(
            modrinth_modes(&mut project("mod", &["forge"]), None, Some("datapack")),
            (true, false)
        );
        assert_eq!(
            modrinth_modes(&mut project("plugin", &["datapack"]), None, None),
            (false, false)
        );
    }

    #[test]
    fn curseforge_missing_key_and_class_mapping() {
        let db = Database::open(std::path::Path::new(":memory:")).unwrap();
        let result = tauri::async_runtime::block_on(resolve_external_link(
            &db,
            "curseforge://install?addonId=42",
        ))
        .unwrap();
        assert!(result.needs_curseforge_key && result.project.is_none());
        let json = serde_json::to_value(result).unwrap();
        assert_eq!(json["needsCurseforgeKey"], true);
        assert!(json.get("pinnedVersionId").unwrap().is_null());
        for kind in ["mod", "modpack", "datapack", "resourcepack", "shader"] {
            assert_eq!(
                curseforge_type(Some(marketplace::curseforge_class_id(kind).into())),
                kind
            );
        }
        assert_eq!(curseforge_type(Some(4546)), "unknown");
    }
}
