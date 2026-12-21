use super::download::{parse_curseforge_repair_download, parse_modrinth_repair_download};
use super::search::{merge_page, search_window, CF_SEARCH_LIMIT, COMBINED_SEARCH_LIMIT};
use super::{parse_modrinth_hit, resolve_trusted_repair_download};
use crate::core::storage::CasStorage;
use crate::core::sync_engine;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{ModInfo, ModLoader, PresetModItem, PresetSummary};
use rayon::prelude::*;
use serde_json::json;

#[cfg(test)]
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

#[cfg(test)]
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

#[test]
fn parse_modrinth_repair_download_prefers_matching_sha512_and_enforces_allowlist() {
    let primary_sha = "a".repeat(128);
    let secondary_sha = "b".repeat(128);
    let doc = json!({
        "files": [
            {
                "filename": "mod-primary.jar",
                "url": "https://cdn.modrinth.com/data/abc/versions/v1/mod-primary.jar",
                "primary": true,
                "size": 1000,
                "hashes": { "sha512": primary_sha, "sha1": "1111" }
            },
            {
                "filename": "mod-extra.jar",
                "url": "https://cdn.modrinth.com/data/abc/versions/v1/mod-extra.jar",
                "primary": false,
                "size": 2000,
                "hashes": { "sha512": secondary_sha, "sha1": "2222" }
            }
        ]
    });

    // Matching SHA-512 selects the exact secondary file
    let secondary =
        parse_modrinth_repair_download(&doc, Some(&secondary_sha.to_uppercase())).unwrap();
    assert_eq!(secondary.file_name, "mod-extra.jar");
    assert_eq!(secondary.size, 2000);
    assert_eq!(secondary.sha512.as_deref(), Some(secondary_sha.as_str()));

    // Without expected SHA-512, falls back to primary file
    let primary = parse_modrinth_repair_download(&doc, None).unwrap();
    assert_eq!(primary.file_name, "mod-primary.jar");
    assert_eq!(primary.size, 1000);

    // Untrusted host must be rejected
    let evil = json!({
        "files": [{
            "filename": "evil.jar",
            "url": "https://evil.example.com/evil.jar",
            "primary": true,
            "size": 100,
            "hashes": { "sha512": primary_sha }
        }]
    });
    assert!(parse_modrinth_repair_download(&evil, None).is_err());
}

#[test]
fn parse_curseforge_repair_download_falls_back_to_cdn_and_validates_inputs() {
    let doc = json!({
        "id": 5123456u64,
        "fileName": "cool mod.jar",
        "downloadUrl": null,
        "fileLength": 4096u64,
        "hashes": [
            { "algo": 1, "value": "deadbeef" },
            { "algo": 2, "value": "cafebabe" }
        ]
    });
    let parsed = parse_curseforge_repair_download(&doc).unwrap();
    assert_eq!(
        parsed.url,
        "https://edge.forgecdn.net/files/5123/456/cool%20mod.jar"
    );
    assert_eq!(parsed.file_name, "cool mod.jar");
    assert_eq!(parsed.size, 4096);
    assert_eq!(parsed.sha1.as_deref(), Some("deadbeef"));
    assert_eq!(parsed.md5.as_deref(), Some("cafebabe"));

    // Path traversal filename must be rejected
    let bad_name = json!({
        "id": 5123456u64,
        "fileName": "../escape.jar",
        "downloadUrl": "https://edge.forgecdn.net/files/5123/456/escape.jar",
        "fileLength": 100u64,
        "hashes": [{ "algo": 1, "value": "deadbeef" }]
    });
    assert!(parse_curseforge_repair_download(&bad_name).is_err());

    // Whitespace CurseForge API key fails immediately without network I/O
    let client = reqwest::Client::new();
    let err = tauri::async_runtime::block_on(resolve_trusted_repair_download(
        &client,
        "curseforge",
        "12345",
        None,
        Some("5123456"),
        None,
        Some("   "),
    ))
    .unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)));
}
