use super::detect::detect_and_parse_modpack;
use super::exporter::{export_modpack, inspect_version_for_export};
use super::hash::{compute_file_hashes, curseforge_murmur2_bytes, curseforge_murmur2_file};
use super::installer::{complete_manual_mods, install_modpack, preview_modpack};
use super::remote::validate_modpack_download_url;
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::models::{
    CreatePresetInput, ExportModpackRequest, InstallModpackRequest, ModpackFormat,
};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn build_zip(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let p = dir.join(name);
    let f = File::create(&p).unwrap();
    let mut z = ZipWriter::new(f);
    let opts = SimpleFileOptions::default();
    for (entry_name, bytes) in entries {
        z.start_file(*entry_name, opts).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap();
    p
}

fn make_fabric_jar_bytes(mod_id: &str, name: &str, version: &str, mc_ver: &str) -> Vec<u8> {
    let cursor = std::io::Cursor::new(Vec::new());
    let mut z = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default();
    let json = format!(
        r#"{{"schemaVersion":1,"id":"{mod_id}","version":"{version}","name":"{name}","depends":{{"minecraft":"{mc_ver}","fabricloader":">=0.15.0"}}}}"#
    );
    z.start_file("fabric.mod.json", opts).unwrap();
    z.write_all(json.as_bytes()).unwrap();
    z.finish().unwrap().into_inner()
}

#[test]
fn test_curseforge_murmur2_normalization_and_file_parity() {
    let tmp = TempDir::new().unwrap();
    let raw = b"hello \t\r\n world";
    let clean = b"helloworld";
    assert_eq!(
        curseforge_murmur2_bytes(raw),
        curseforge_murmur2_bytes(clean)
    );

    let file_path = tmp.path().join("sample.bin");
    fs::write(&file_path, raw).unwrap();
    let from_file = curseforge_murmur2_file(&file_path).unwrap();
    assert_eq!(from_file, curseforge_murmur2_bytes(raw));

    let hashes = compute_file_hashes(&file_path).unwrap();
    assert_eq!(hashes.curseforge_murmur2, from_file);
    assert_eq!(hashes.size, raw.len() as u64);
    assert_eq!(hashes.sha256.len(), 64);
    assert_eq!(hashes.sha512.len(), 128);
    assert_eq!(hashes.sha1.len(), 40);
    assert_eq!(hashes.md5.len(), 32);
}

#[test]
fn test_detect_all_modpack_formats_and_wrapper_stripping() {
    let tmp = TempDir::new().unwrap();
    let sodium_jar = make_fabric_jar_bytes("sodium", "Sodium", "0.6.0", "1.21.1");

    // 1. Modrinth .mrpack (with client-overrides + server-only filtering)
    let mr_index = r#"{
        "formatVersion": 1,
        "game": "minecraft",
        "versionId": "2.0.0",
        "name": "Test MRPack",
        "summary": "Fast Fabric pack",
        "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.5" },
        "files": [
            {
                "path": "mods/sodium.jar",
                "hashes": { "sha1": "aaaa", "sha512": "bbbb" },
                "env": { "client": "required", "server": "unsupported" },
                "downloads": ["https://cdn.modrinth.com/data/x/sodium.jar"],
                "fileSize": 100
            },
            {
                "path": "mods/server-only.jar",
                "hashes": { "sha1": "cccc", "sha512": "dddd" },
                "env": { "client": "unsupported", "server": "required" },
                "downloads": ["https://cdn.modrinth.com/data/y/server.jar"],
                "fileSize": 200
            }
        ]
    }"#;
    let mrpack = build_zip(
        tmp.path(),
        "demo.mrpack",
        &[
            ("modrinth.index.json", mr_index.as_bytes()),
            ("overrides/mods/sodium.jar", &sodium_jar),
            ("overrides/config/sodium.json", b"{}"),
            ("client-overrides/options.txt", b"fov:1.0\n"),
        ],
    );
    let parsed_mr = detect_and_parse_modpack(&mrpack).unwrap();
    assert_eq!(parsed_mr.format, ModpackFormat::Mrpack);
    assert_eq!(parsed_mr.mc_version.as_deref(), Some("1.21.1"));
    assert_eq!(parsed_mr.loader.as_deref(), Some("fabric"));
    assert_eq!(parsed_mr.loader_version.as_deref(), Some("0.16.5"));
    assert_eq!(parsed_mr.bundled_mods.len(), 1);
    assert_eq!(parsed_mr.remote_files.len(), 1); // server-only skipped
    assert_eq!(parsed_mr.override_file_count, 2);

    // 2. MCBBS takes priority over CurseForge manifest.json when both exist (HMCL behavior)
    let mcbbs_meta = r#"{
        "manifestType": "minecraftModpack",
        "manifestVersion": 2,
        "name": "HMCL Dual Pack",
        "version": "1.2",
        "author": "Tester",
        "addons": [
            { "id": "game", "version": "1.20.1" },
            { "id": "forge", "version": "1.20.1-47.3.0" },
            { "id": "optifine", "version": "HD_U_I6" }
        ],
        "files": []
    }"#;
    let cf_compat = r#"{
        "manifestType": "minecraftModpack",
        "manifestVersion": 1,
        "minecraft": { "version": "1.20.1", "modLoaders": [{"id": "forge-47.3.0", "primary": true}] },
        "name": "CF Compat",
        "files": []
    }"#;
    let mcbbs_zip = build_zip(
        tmp.path(),
        "hmcl-dual.zip",
        &[
            ("mcbbs.packmeta", mcbbs_meta.as_bytes()),
            ("manifest.json", cf_compat.as_bytes()),
            ("overrides/mods/test.jar", &sodium_jar),
        ],
    );
    let parsed_mcbbs = detect_and_parse_modpack(&mcbbs_zip).unwrap();
    assert_eq!(parsed_mcbbs.format, ModpackFormat::Mcbbs);
    assert_eq!(parsed_mcbbs.loader.as_deref(), Some("forge"));
    assert_eq!(parsed_mcbbs.loader_version.as_deref(), Some("47.3.0"));
    assert_eq!(parsed_mcbbs.optifine_version.as_deref(), Some("HD_U_I6"));

    // 3. CurseForge .zip
    let cf_zip = build_zip(
        tmp.path(),
        "cf.zip",
        &[
            ("manifest.json", cf_compat.as_bytes()),
            ("overrides/config/a.toml", b"k=1\n"),
        ],
    );
    let parsed_cf = detect_and_parse_modpack(&cf_zip).unwrap();
    assert_eq!(parsed_cf.format, ModpackFormat::Curseforge);
    assert_eq!(parsed_cf.mc_version.as_deref(), Some("1.20.1"));
    assert_eq!(parsed_cf.loader.as_deref(), Some("forge"));
    assert_eq!(parsed_cf.loader_version.as_deref(), Some("47.3.0"));

    // 4. MultiMC / Prism wrapped inside a single top-level folder
    let inst_cfg = "InstanceType=OneSix\nname=Prism Pack\nnotes=Line1\\nLine2\n";
    let mmc_json = r#"{
        "formatVersion": 1,
        "components": [
            { "uid": "net.minecraft", "version": "1.21.1", "important": true },
            { "uid": "net.neoforged", "version": "21.1.72" }
        ]
    }"#;
    let mmc_zip = build_zip(
        tmp.path(),
        "prism.zip",
        &[
            ("MyPrismInstance/instance.cfg", inst_cfg.as_bytes()),
            ("MyPrismInstance/mmc-pack.json", mmc_json.as_bytes()),
            ("MyPrismInstance/.minecraft/mods/demo.jar", &sodium_jar),
            ("MyPrismInstance/.minecraft/config/c.json", b"{}"),
        ],
    );
    let parsed_mmc = detect_and_parse_modpack(&mmc_zip).unwrap();
    assert_eq!(parsed_mmc.format, ModpackFormat::Multimc);
    assert_eq!(parsed_mmc.name, "Prism Pack");
    assert_eq!(parsed_mmc.description, "Line1\nLine2");
    assert_eq!(parsed_mmc.loader.as_deref(), Some("neoforge"));
    assert_eq!(parsed_mmc.loader_version.as_deref(), Some("21.1.72"));
    assert_eq!(parsed_mmc.bundled_mods.len(), 1);

    // 5. Legacy HMCL modpack.json
    let hmcl_json = r#"{"name":"Old HMCL","version":"1.0","gameVersion":"1.21.1","author":"Bob"}"#;
    let hmcl_zip = build_zip(
        tmp.path(),
        "old-hmcl.zip",
        &[
            ("modpack.json", hmcl_json.as_bytes()),
            ("minecraft/mods/sodium.jar", &sodium_jar),
        ],
    );
    let parsed_hmcl = detect_and_parse_modpack(&hmcl_zip).unwrap();
    assert_eq!(parsed_hmcl.format, ModpackFormat::Hmcl);
    assert_eq!(parsed_hmcl.mc_version.as_deref(), Some("1.21.1"));
    assert_eq!(parsed_hmcl.loader.as_deref(), Some("fabric")); // inferred from bundled jar

    // 6. Generic raw ZIP (no manifest, wrapped in single folder)
    let generic_zip = build_zip(
        tmp.path(),
        "friend-pack.zip",
        &[
            ("FriendPack/mods/sodium-0.6.0.jar", &sodium_jar),
            ("FriendPack/mods/disabled-mod.jar.disabled", &sodium_jar),
            ("FriendPack/config/test.cfg", b"ok=true\n"),
        ],
    );
    let parsed_gen = detect_and_parse_modpack(&generic_zip).unwrap();
    assert_eq!(parsed_gen.format, ModpackFormat::GenericZip);
    assert_eq!(parsed_gen.mc_version.as_deref(), Some("1.21.1"));
    assert_eq!(parsed_gen.loader.as_deref(), Some("fabric"));
    assert_eq!(parsed_gen.bundled_mods.len(), 2);
    assert!(parsed_gen.needs_mc_confirm);
}

#[test]
fn test_security_rejects_zip_slip_and_untrusted_urls() {
    let tmp = TempDir::new().unwrap();
    let evil_mr = r#"{
        "formatVersion": 1,
        "name": "Evil",
        "dependencies": { "minecraft": "1.21.1" },
        "files": [
            {
                "path": "../../evil.jar",
                "hashes": { "sha1": "aaaa", "sha512": "bbbb" },
                "downloads": ["https://cdn.modrinth.com/data/x/evil.jar"],
                "fileSize": 10
            }
        ]
    }"#;
    let evil_zip = build_zip(
        tmp.path(),
        "evil.mrpack",
        &[("modrinth.index.json", evil_mr.as_bytes())],
    );
    assert!(detect_and_parse_modpack(&evil_zip).is_err());

    assert!(validate_modpack_download_url("https://cdn.modrinth.com/data/a/b.jar").is_ok());
    assert!(validate_modpack_download_url(
        "https://github.com/org/repo/releases/download/v1/a.jar"
    )
    .is_ok());
    assert!(validate_modpack_download_url("http://cdn.modrinth.com/data/a/b.jar").is_err());
    assert!(validate_modpack_download_url("https://127.0.0.1/evil.jar").is_err());
    assert!(validate_modpack_download_url("https://evil.example.com/a.jar").is_err());
}

#[test]
fn test_bundled_jar_priority_skips_remote_download_in_preset_mode() {
    let tmp = TempDir::new().unwrap();
    let storage = Arc::new(CasStorage::new(tmp.path().join("data")).unwrap());
    let db = Arc::new(Database::open(&storage.db_path()).unwrap());
    let cas_lock = Arc::new(RwLock::new(()));

    let bundled_jar = make_fabric_jar_bytes("sodium", "Sodium Bundled", "0.6.0-local", "1.21.1");
    // Remote URL intentionally points to an unreachable/invalid host; because the bundled JAR
    // already provides `mods/sodium.jar`, installer MUST prioritize bundled JAR and never hit network!
    let mr_index = r#"{
        "formatVersion": 1,
        "name": "Bundled Wins Pack",
        "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.5" },
        "files": [
            {
                "path": "mods/sodium.jar",
                "hashes": { "sha1": "0000", "sha512": "0000" },
                "downloads": ["https://cdn.modrinth.com/data/does-not-exist/sodium.jar"],
                "fileSize": 999999
            }
        ]
    }"#;
    let pack = build_zip(
        tmp.path(),
        "bundled-wins.mrpack",
        &[
            ("modrinth.index.json", mr_index.as_bytes()),
            ("overrides/mods/sodium.jar", &bundled_jar),
        ],
    );

    let preview = preview_modpack(&db, &storage, &pack).unwrap();
    assert_eq!(preview.bundled_mod_count, 1);
    assert_eq!(preview.remote_mod_count, 0); // shadowed by bundled JAR

    let rt = tauri::async_runtime::handle();
    let res = rt
        .block_on(install_modpack(
            db.clone(),
            storage.clone(),
            cas_lock,
            Arc::new(AtomicBool::new(false)),
            InstallModpackRequest {
                file_path: pack.to_string_lossy().to_string(),
                mode: "preset_only".to_string(),
                root_path: None,
                version_name: "Bundled Wins".to_string(),
                mc_version: "1.21.1".to_string(),
                loader_kind: Some("fabric".to_string()),
                loader_version: Some("0.16.5".to_string()),
                optifine_version: None,
                create_preset: true,
                preset_name: Some("Bundled Wins".to_string()),
                download_remote_in_preset_mode: true,
            },
            |_| {},
        ))
        .unwrap();

    assert_eq!(res.bundled_mods_installed, 1);
    assert_eq!(res.downloaded_mods, 0);
    assert!(res.failed_files.is_empty());
    let preset = res.preset.unwrap();
    assert_eq!(preset.total_mods, 1);
    let mods = db.get_preset_mods(&preset.id).unwrap();
    assert_eq!(mods[0].mod_info.version, "0.6.0-local");
}

#[test]
fn test_export_all_formats_round_trip_and_sensitive_file_exclusion() {
    let tmp = TempDir::new().unwrap();
    let storage = Arc::new(CasStorage::new(tmp.path().join("data")).unwrap());
    let db = Arc::new(Database::open(&storage.db_path()).unwrap());
    let cas_lock = Arc::new(RwLock::new(()));

    // Create a mock isolated installed version with mods + overrides + sensitive files
    let mc_root = tmp.path().join(".minecraft");
    let ver_dir = mc_root.join("versions").join("FabricPack");
    fs::create_dir_all(ver_dir.join("mods")).unwrap();
    fs::create_dir_all(ver_dir.join("config")).unwrap();
    fs::create_dir_all(ver_dir.join("shaderpacks")).unwrap();
    fs::create_dir_all(ver_dir.join("logs")).unwrap();
    fs::create_dir_all(ver_dir.join("saves").join("world1")).unwrap();

    let ver_json = r#"{
        "id": "FabricPack",
        "type": "release",
        "patches": [
            { "id": "game", "version": "1.21.1" },
            { "id": "fabric", "version": "0.16.5" }
        ]
    }"#;
    fs::write(ver_dir.join("FabricPack.json"), ver_json).unwrap();
    fs::write(ver_dir.join("FabricPack.jar"), b"fake-client").unwrap();
    let jar_bytes = make_fabric_jar_bytes("sodium", "Sodium", "0.6.0", "1.21.1");
    fs::write(ver_dir.join("mods").join("sodium.jar"), &jar_bytes).unwrap();
    fs::write(
        ver_dir.join("mods").join("disabled.jar.disabled"),
        &jar_bytes,
    )
    .unwrap();
    fs::write(
        ver_dir.join("config").join("sodium.json"),
        b"{\"fps\":true}",
    )
    .unwrap();
    fs::write(ver_dir.join("shaderpacks").join("bsl.zip"), b"shader-data").unwrap();
    fs::write(ver_dir.join("logs").join("latest.log"), b"secret-log").unwrap();
    fs::write(ver_dir.join("usercache.json"), b"secret-user").unwrap();
    fs::write(
        ver_dir.join("saves").join("world1").join("level.dat"),
        b"save",
    )
    .unwrap();

    let inspect = inspect_version_for_export(&mc_root, "FabricPack").unwrap();
    assert_eq!(inspect.mc_version, "1.21.1");
    assert_eq!(inspect.loader, "fabric");
    assert_eq!(inspect.loader_version, "0.16.5");
    assert_eq!(inspect.mod_count, 2);
    assert_eq!(inspect.enabled_mod_count, 1);
    assert!(inspect
        .override_entries
        .iter()
        .any(|e| e.rel_path == "config" && e.default_selected));
    assert!(inspect
        .override_entries
        .iter()
        .any(|e| e.rel_path == "saves" && !e.default_selected));
    assert!(!inspect
        .override_entries
        .iter()
        .any(|e| e.rel_path == "logs" || e.rel_path == "usercache.json"));

    let rt = tauri::async_runtime::handle();
    for (fmt_str, expected_fmt, ext) in [
        ("mrpack", ModpackFormat::Mrpack, "mrpack"),
        ("mcbbs", ModpackFormat::Mcbbs, "zip"),
        ("multimc", ModpackFormat::Multimc, "zip"),
        ("curseforge", ModpackFormat::Curseforge, "zip"),
        ("craftshelf", ModpackFormat::Craftshelf, "mcpreset.zip"),
    ] {
        let out_file = tmp.path().join(format!("out-{fmt_str}.{ext}"));
        let res = rt
            .block_on(export_modpack(
                db.clone(),
                storage.clone(),
                cas_lock.clone(),
                ExportModpackRequest {
                    source_kind: "version".to_string(),
                    preset_id: None,
                    root_path: Some(mc_root.to_string_lossy().to_string()),
                    version_id: Some("FabricPack".to_string()),
                    format: fmt_str.to_string(),
                    package_mode: "bundled".to_string(),
                    output_path: out_file.to_string_lossy().to_string(),
                    name: "My Export Pack".to_string(),
                    pack_version: "1.0.0".to_string(),
                    author: "Alice".to_string(),
                    description: "Round trip test".to_string(),
                    mc_version: "1.21.1".to_string(),
                    loader: "fabric".to_string(),
                    loader_version: Some("0.16.5".to_string()),
                    include_disabled: true,
                    // Intentionally try passing forbidden entries to verify exporter drops them
                    include_overrides: vec![
                        "config".to_string(),
                        "shaderpacks".to_string(),
                        "logs".to_string(),
                        "usercache.json".to_string(),
                    ],
                    server_subset_only: false,
                },
                |_| {},
            ))
            .unwrap();

        assert_eq!(res.format, expected_fmt);
        assert_eq!(res.bundled_mod_count, 2);
        assert_eq!(res.remote_mod_count, 0);
        if expected_fmt != ModpackFormat::Craftshelf {
            assert_eq!(res.override_file_count, 2); // only config/sodium.json + shaderpacks/bsl.zip
        }

        // Round-trip parse with detect_and_parse_modpack
        let reparsed = detect_and_parse_modpack(&out_file).unwrap();
        assert_eq!(reparsed.format, expected_fmt);
        assert_eq!(reparsed.mc_version.as_deref(), Some("1.21.1"));
        assert_eq!(reparsed.loader.as_deref(), Some("fabric"));
        assert_eq!(reparsed.bundled_mods.len(), 2);
    }

    // Also test complete_manual_mods
    let preset = db
        .create_preset(&CreatePresetInput {
            name: "ManualTest".to_string(),
            description: String::new(),
            mc_version: "1.21.1".to_string(),
            loader: "fabric".to_string(),
            accent_color: "#10B981".to_string(),
        })
        .unwrap();
    let manual_jar = tmp.path().join("extra-mod.jar");
    fs::write(
        &manual_jar,
        make_fabric_jar_bytes("extra", "Extra Mod", "1.0.0", "1.21.1"),
    )
    .unwrap();
    let completed =
        complete_manual_mods(&db, &storage, &ver_dir, Some(&preset.id), &[manual_jar]).unwrap();
    assert_eq!(completed.added_count, 1);
    assert!(ver_dir.join("mods").join("extra-mod.jar").is_file());
    assert_eq!(db.get_preset_mods(&preset.id).unwrap().len(), 1);
}
