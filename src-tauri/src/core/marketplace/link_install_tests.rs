use super::download::{download_to_temp_file, Expected, MAX_DOWNLOAD};
use super::search::{curseforge_search_params, modrinth_search_facets};
use super::targets::{install_resource, TaskDir};
use super::{
    cleanup_stale_tmp_modpacks, download_market_modpack, list_version_saves, parse_modrinth_hit,
    validate_filename, validate_install, validate_modpack_filename,
};
use crate::core::modpack::remote::DownloadJob;
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::AppError;
use crate::models::{InstallMarketItemRequest, MarketSearchRequest};
use serde_json::json;
use std::collections::HashMap;
use std::fs::{self, File};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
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
fn market_rejects_oversize_and_pack_only_hosts_before_scheduling() {
    let dir = tempdir().unwrap();
    let job = DownloadJob::test(dir.path());
    let dest = dir.path().join("pack.zip");
    let valid = "https://cdn.modrinth.com/pack.zip";
    for (url, size) in [
        (valid, 0),
        (valid, MAX_DOWNLOAD + 1),
        ("https://github.com/example/pack.zip", 1),
    ] {
        let expected = Expected {
            size,
            ..Default::default()
        };
        let result = tauri::async_runtime::block_on(download_to_temp_file(
            &job,
            url,
            &dest,
            expected,
            (1, 1),
        ));
        assert!(matches!(result, Err(AppError::InvalidInput(_))));
    }
    assert_eq!(job.scheduler.peak_active_count(), 0);
    assert!(!dest.exists());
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
    let job = DownloadJob::test(tmp.path());
    job.cancel_for_test();
    let result =
        tauri::async_runtime::block_on(download_market_modpack(&job, db, storage, req, None));
    assert!(matches!(result, Err(AppError::Cancelled(_))));
    assert!(!tmp.path().join("tmp_modpacks").exists());
}
