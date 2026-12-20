use crate::core::analyzer::analyze_preset;
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::share_engine::{
    confirm_import_zip, export_preset_text, export_preset_zip, preview_import_zip,
};
use crate::core::storage::CasStorage;
use crate::core::sync_engine::{apply_preset, import_jar_paths, preview_switch};
use crate::db::Database;
use crate::models::{CreatePresetInput, ModLoader};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn create_test_jar(dir: &Path, filename: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.join(filename);
    let file = File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    path
}

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE,
    0x42, 0x60, 0x82,
];

#[test]
fn test_parse_all_loaders_and_icon_and_manifest_version() {
    let tmp = TempDir::new().unwrap();

    // 1. Fabric
    let fabric_json = r#"{
        "schemaVersion": 1,
        "id": "sodium",
        "version": "0.6.0",
        "name": "Sodium",
        "description": "§aModern rendering engine for Minecraft",
        "authors": ["jellysquid3", {"name": "IMS"}],
        "license": "LGPL-3.0",
        "contact": {"homepage": "https://modrinth.com/mod/sodium", "sources": "https://github.com/CaffeineMC/sodium"},
        "icon": "assets/sodium/icon.png",
        "depends": {"minecraft": "~1.21.1", "fabricloader": ">=0.16.0", "indigo_core": ">=1.0"}
    }"#;
    let fabric_jar = create_test_jar(
        tmp.path(),
        "sodium-fabric-0.6.0.jar",
        &[
            ("fabric.mod.json", fabric_json.as_bytes()),
            ("assets/sodium/icon.png", TINY_PNG),
        ],
    );
    let (h1, sz1) = CasStorage::hash_file(&fabric_jar).unwrap();
    let p1 = parse_mod_from_file(&fabric_jar, h1, sz1);
    assert_eq!(p1.info.loader, ModLoader::Fabric);
    assert_eq!(p1.info.mod_id, "sodium");
    assert_eq!(p1.info.name, "Sodium");
    assert_eq!(p1.info.description, "Modern rendering engine for Minecraft");
    assert_eq!(p1.info.authors, vec!["jellysquid3", "IMS"]);
    assert_eq!(p1.info.mc_version.as_deref(), Some("~1.21.1"));
    assert!(p1.info.has_icon);
    assert_eq!(p1.icon_bytes.as_deref(), Some(TINY_PNG));

    // 2. NeoForge with ${file.jarVersion} resolved via MANIFEST.MF
    let neo_toml = r#"
license = "MIT"
[[mods]]
modId = "jei"
version = "${file.jarVersion}"
displayName = "Just Enough Items"
authors = "mezz, contrib"
description = "View Items and Recipes"
logoFile = "logo.png"

[[dependencies.jei]]
modId = "minecraft"
type = "required"
versionRange = "[1.21.1,)"
"#;
    let manifest = "Manifest-Version: 1.0\r\nImplementation-Version: 19.21.0.247\r\n";
    let neo_jar = create_test_jar(
        tmp.path(),
        "jei-neoforge.jar",
        &[
            ("META-INF/neoforge.mods.toml", neo_toml.as_bytes()),
            ("META-INF/MANIFEST.MF", manifest.as_bytes()),
            ("logo.png", TINY_PNG),
        ],
    );
    let (h2, sz2) = CasStorage::hash_file(&neo_jar).unwrap();
    let p2 = parse_mod_from_file(&neo_jar, h2, sz2);
    assert_eq!(p2.info.loader, ModLoader::Neoforge);
    assert_eq!(p2.info.version, "19.21.0.247");
    assert_eq!(p2.info.authors, vec!["mezz", "contrib"]);
    assert!(p2.info.has_icon);

    // 3. Quilt
    let quilt_json = r#"{
        "schema_version": 1,
        "quilt_loader": {
            "id": "qsl_demo",
            "version": "1.2.3",
            "metadata": {
                "name": "Quilt Demo",
                "description": "Demo quilt mod",
                "contributors": {"AuthorA": "Owner"}
            },
            "depends": [{"id": "minecraft", "versions": ">=1.20.4"}]
        }
    }"#;
    let quilt_jar = create_test_jar(
        tmp.path(),
        "qsl-demo.jar",
        &[("quilt.mod.json", quilt_json.as_bytes())],
    );
    let (h3, sz3) = CasStorage::hash_file(&quilt_jar).unwrap();
    let p3 = parse_mod_from_file(&quilt_jar, h3, sz3);
    assert_eq!(p3.info.loader, ModLoader::Quilt);
    assert_eq!(p3.info.name, "Quilt Demo");
    assert_eq!(p3.info.mc_version.as_deref(), Some(">=1.20.4"));

    // 4. Legacy Forge mcmod.info
    let legacy_json = r#"[{
        "modid": "twilightforest",
        "name": "The Twilight Forest",
        "version": "3.11.1021",
        "mcversion": "1.12.2",
        "description": "A realm of twilight",
        "authorList": ["Benimatic"]
    }]"#;
    let legacy_jar = create_test_jar(
        tmp.path(),
        "twilightforest-1.12.2.jar",
        &[("mcmod.info", legacy_json.as_bytes())],
    );
    let (h4, sz4) = CasStorage::hash_file(&legacy_jar).unwrap();
    let p4 = parse_mod_from_file(&legacy_jar, h4, sz4);
    assert_eq!(p4.info.loader, ModLoader::ForgeLegacy);
    assert_eq!(p4.info.mc_version.as_deref(), Some("1.12.2"));
}

#[test]
fn test_dedup_preset_switching_protection_and_analyzer() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let mods_src = tmp.path().join("src_jars");
    let game_mods = tmp.path().join("game_mods");
    fs::create_dir_all(&mods_src).unwrap();
    fs::create_dir_all(&game_mods).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    let jar_a = create_test_jar(
        &mods_src,
        "alpha-1.0.jar",
        &[(
            "fabric.mod.json",
            br#"{"id":"alpha","name":"Alpha","version":"1.0","depends":{"missing_lib":">=1.0"}}"#,
        )],
    );
    let jar_b = create_test_jar(
        &mods_src,
        "beta-2.0.jar",
        &[(
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId=\"beta\"\nversion=\"2.0\"\ndisplayName=\"Beta\"\n",
        )],
    );
    let jar_untracked = create_test_jar(
        &game_mods,
        "manual-added.jar",
        &[(
            "fabric.mod.json",
            br#"{"id":"manual","name":"Manual Mod","version":"0.1"}"#,
        )],
    );
    assert!(jar_untracked.exists());

    // Create Preset A (Fabric) and import jar_a twice -> verify dedup
    let preset_a = db
        .create_preset(&CreatePresetInput {
            name: "原版优化".into(),
            description: "Fabric 优化".into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();

    let res1 =
        import_jar_paths(&db, &storage, &[jar_a.clone()], Some(&preset_a.id), |_| {}).unwrap();
    assert_eq!(res1.imported_new, 1);
    let res2 =
        import_jar_paths(&db, &storage, &[jar_a.clone()], Some(&preset_a.id), |_| {}).unwrap();
    assert_eq!(res2.imported_new, 0);
    assert_eq!(res2.reused_existing, 1);

    // Create Preset B (NeoForge) with jar_b
    let preset_b = db
        .create_preset(&CreatePresetInput {
            name: "科技整合".into(),
            description: "NeoForge 整合".into(),
            mc_version: "1.21.1".into(),
            loader: "neoforge".into(),
            accent_color: "#F97316".into(),
        })
        .unwrap();
    import_jar_paths(&db, &storage, &[jar_b.clone()], Some(&preset_b.id), |_| {}).unwrap();

    // Verify analyzer detects missing dependency `missing_lib` on Preset A
    let mods_a = db.get_preset_mods(&preset_a.id).unwrap();
    let issues_a = analyze_preset("fabric", &mods_a);
    assert!(issues_a
        .iter()
        .any(|i| i.kind == "missing_dependency" && i.message.contains("missing_lib")));

    // Preview switch to Preset A: detects untracked manual-added.jar!
    let preview = preview_switch(&db, &preset_a.id, &game_mods, "omit").unwrap();
    assert_eq!(preview.untracked_files, vec!["manual-added.jar"]);
    assert_eq!(preview.to_add.len(), 1);
    assert!(!preview.is_in_sync);

    // Apply Preset A: protects manual-added.jar into library, writes alpha-1.0.jar
    let apply_a = apply_preset(&db, &storage, &preset_a.id, &game_mods, "omit").unwrap();
    assert_eq!(apply_a.protected_untracked, 1);
    assert_eq!(apply_a.added, 1);
    assert!(game_mods.join("alpha-1.0.jar").exists());
    assert!(!game_mods.join("manual-added.jar").exists());
    // Untracked mod was safely preserved in central library!
    assert_eq!(db.get_all_mods().unwrap().len(), 3);

    // Switch to Preset B: removes alpha-1.0.jar, adds beta-2.0.jar
    let apply_b = apply_preset(&db, &storage, &preset_b.id, &game_mods, "omit").unwrap();
    assert_eq!(apply_b.removed, 1);
    assert_eq!(apply_b.added, 1);
    assert!(!game_mods.join("alpha-1.0.jar").exists());
    assert!(game_mods.join("beta-2.0.jar").exists());

    // Now preview Preset B again -> in sync!
    let preview_b = preview_switch(&db, &preset_b.id, &game_mods, "omit").unwrap();
    assert!(preview_b.is_in_sync);
}

#[test]
fn test_export_and_import_preset_zip_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let src_data = tmp.path().join("data_src");
    let dst_data = tmp.path().join("data_dst");
    let jars_dir = tmp.path().join("jars");
    fs::create_dir_all(&jars_dir).unwrap();

    let storage_src = CasStorage::new(&src_data).unwrap();
    let db_src = Database::open(&storage_src.db_path()).unwrap();

    let jar1 = create_test_jar(
        &jars_dir,
        "iris-1.8.jar",
        &[
            (
                "fabric.mod.json",
                br#"{"id":"iris","name":"Iris Shaders","version":"1.8.0","icon":"icon.png"}"#,
            ),
            ("icon.png", TINY_PNG),
        ],
    );
    let jar2 = create_test_jar(
        &jars_dir,
        "lithium-0.14.jar",
        &[(
            "fabric.mod.json",
            br#"{"id":"lithium","name":"Lithium","version":"0.14.0"}"#,
        )],
    );

    let preset = db_src
        .create_preset(&CreatePresetInput {
            name: "光影生存预设".into(),
            description: "含光影与服务端优化".into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            accent_color: "#38BDF8".into(),
        })
        .unwrap();

    import_jar_paths(
        &db_src,
        &storage_src,
        &[jar1, jar2],
        Some(&preset.id),
        |_| {},
    )
    .unwrap();
    let mods = db_src.get_preset_mods(&preset.id).unwrap();
    let lithium_hash = mods
        .iter()
        .find(|m| m.mod_info.mod_id == "lithium")
        .unwrap()
        .mod_hash
        .clone();
    db_src
        .set_preset_mods_enabled(&preset.id, &[lithium_hash], false)
        .unwrap();

    // Export Markdown text check
    let md = export_preset_text(&db_src, &preset.id, "markdown").unwrap();
    assert!(md.contains("光影生存预设"));
    assert!(md.contains("Iris Shaders"));
    assert!(md.contains("Lithium"));

    // Export complete .mcpreset.zip including disabled mods
    let zip_out = tmp.path().join("shader-pack.mcpreset.zip");
    let exp = export_preset_zip(&db_src, &storage_src, &preset.id, &zip_out, true, |_| {}).unwrap();
    assert_eq!(exp.mod_count, 2);
    assert!(zip_out.exists());

    // Import into a brand new clean storage + DB
    let storage_dst = CasStorage::new(&dst_data).unwrap();
    let db_dst = Database::open(&storage_dst.db_path()).unwrap();

    let preview = preview_import_zip(&db_dst, &zip_out).unwrap();
    assert_eq!(preview.name, "光影生存预设");
    assert_eq!(preview.total_mods, 2);
    assert_eq!(preview.enabled_mods, 1);
    assert_eq!(preview.new_to_library, 2);
    assert_eq!(preview.already_in_library, 0);

    let imported = confirm_import_zip(
        &db_dst,
        &storage_dst,
        &zip_out,
        Some("好友分享的光影包".into()),
        |_| {},
    )
    .unwrap();
    assert_eq!(imported.preset.name, "好友分享的光影包");
    assert_eq!(imported.preset.total_mods, 2);
    assert_eq!(imported.preset.enabled_mods, 1);
    assert_eq!(imported.imported_new, 2);

    // Verify icons and blobs exist in destination CAS
    let dst_mods = db_dst.get_preset_mods(&imported.preset.id).unwrap();
    let iris = dst_mods
        .iter()
        .find(|m| m.mod_info.mod_id == "iris")
        .unwrap();
    assert!(iris.enabled);
    assert!(storage_dst.blob_path(&iris.mod_hash).unwrap().exists());
    assert_eq!(
        storage_dst.read_icon(&iris.mod_hash).unwrap().as_deref(),
        Some(TINY_PNG)
    );
    let lithium = dst_mods
        .iter()
        .find(|m| m.mod_info.mod_id == "lithium")
        .unwrap();
    assert!(!lithium.enabled);
}

#[test]
fn test_java_release_parser_and_compat_matrix() {
    use crate::core::env_detector::{
        check_java_compat, parse_java_release_file, required_java_for_mc,
    };
    use crate::models::JavaRuntime;

    let rel21 = "JAVA_VERSION=\"21.0.5\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\nOS_ARCH=\"amd64\"\n";
    let (maj, full, vendor, arch) = parse_java_release_file(rel21).unwrap();
    assert_eq!(maj, 21);
    assert_eq!(full, "21.0.5");
    assert_eq!(vendor, "Eclipse Adoptium");
    assert_eq!(arch, "x64");

    let rel8 =
        "JAVA_VERSION=\"1.8.0_412\"\nIMPLEMENTOR=\"Oracle Corporation\"\nOS_ARCH=\"x86_64\"\n";
    let (maj8, _, _, _) = parse_java_release_file(rel8).unwrap();
    assert_eq!(maj8, 8);

    assert_eq!(required_java_for_mc("1.12.2"), (8, 8));
    assert_eq!(required_java_for_mc("1.16.5"), (8, 8));
    assert_eq!(required_java_for_mc("1.18.2"), (17, 17));
    assert_eq!(required_java_for_mc("1.20.1"), (17, 17));
    assert_eq!(required_java_for_mc("1.20.5"), (21, 21));
    assert_eq!(required_java_for_mc("1.21.4"), (21, 21));

    let only_j21 = vec![JavaRuntime {
        path: "C:\\Java\\21\\bin\\java.exe".into(),
        major_version: 21,
        full_version: "21.0.5".into(),
        vendor: "Eclipse Adoptium".into(),
        arch: "x64".into(),
        is_jdk: true,
        source: "test".into(),
        valid: true,
        managed_id: None,
        install_dir: Some("C:\\Java\\21".into()),
    }];
    assert_eq!(check_java_compat("1.21.1", &only_j21, None).status, "ok");
    assert_eq!(check_java_compat("1.20.1", &only_j21, None).status, "ok");
    assert_eq!(
        check_java_compat("1.12.2", &only_j21, None).status,
        "warning"
    );
    assert_eq!(check_java_compat("1.21.1", &[], None).status, "missing");
}

#[test]
fn test_pcl2_and_hmcl_config_parsers() {
    use crate::core::mc_locator::{parse_hmcl_config, parse_pcl2_launch_folders};

    let pcl_raw = "官方目录>C:\\Users\\Demo\\.minecraft\\|整合包>D:\\Games\\MC\\.minecraft";
    let pcl_dirs = parse_pcl2_launch_folders(pcl_raw);
    assert_eq!(pcl_dirs.len(), 2);
    assert_eq!(pcl_dirs[0].0, "PCL2 · 官方目录");
    assert_eq!(pcl_dirs[0].1, PathBuf::from("C:\\Users\\Demo\\.minecraft"));
    assert_eq!(pcl_dirs[1].0, "PCL2 · 整合包");

    let hmcl_raw = r#"{"configurations":{"Default":{"gameDir":"E:\\MC\\.minecraft"}}}"#;
    let hmcl_dirs = parse_hmcl_config(hmcl_raw);
    assert_eq!(hmcl_dirs.len(), 1);
    assert_eq!(hmcl_dirs[0].0, "HMCL · Default");
    assert_eq!(hmcl_dirs[0].1, PathBuf::from("E:\\MC\\.minecraft"));
}

#[test]
fn test_version_scanner_patch_rename_and_delete() {
    use crate::core::version_installer::{
        merge_loader_profile_into_version, patch_version_doc_optifine,
        remove_addon_from_version_doc,
    };
    use crate::core::version_scanner::{delete_version, rename_version, scan_installed_versions};

    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join(".minecraft");
    let v1 = root.join("versions").join("1.20.1-Forge");
    fs::create_dir_all(v1.join("mods")).unwrap();
    fs::create_dir_all(v1.join("shaderpacks")).unwrap();
    fs::write(v1.join("mods").join("OptiFine_1.20.1_HD_U_I6.jar"), b"fake").unwrap();
    fs::write(v1.join("shaderpacks").join("Complementary.zip"), b"fake").unwrap();

    let v1_json = serde_json::json!({
        "id": "1.20.1-Forge",
        "type": "release",
        "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
        "patches": [
            {"id": "game", "version": "1.20.1"},
            {"id": "forge", "version": "47.3.0"}
        ],
        "libraries": [
            {"name": "net.minecraftforge:fmlloader:1.20.1-47.3.0"}
        ]
    });
    fs::write(
        v1.join("1.20.1-Forge.json"),
        serde_json::to_string_pretty(&v1_json).unwrap(),
    )
    .unwrap();

    let scanned = scan_installed_versions(&root, &[], None).unwrap();
    assert_eq!(scanned.len(), 1);
    let item = &scanned[0];
    assert_eq!(item.mc_version, "1.20.1");
    assert!(item.is_isolated);
    assert_eq!(item.mod_count, 1);
    assert_eq!(item.shader_count, 1);
    assert!(item
        .addons
        .iter()
        .any(|a| a.kind == "forge" && a.version == "47.3.0"));
    assert!(item
        .addons
        .iter()
        .any(|a| a.kind == "optifine" && a.version == "HD_U_I6" && a.install_mode == "mod_jar"));

    // Patch & remove test on vanilla doc
    let mut vanilla = serde_json::json!({
        "id": "1.21.1",
        "mainClass": "net.minecraft.client.main.Main",
        "libraries": [],
        "arguments": {"game": [], "jvm": []}
    });
    let fabric_prof = serde_json::json!({
        "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
        "libraries": [{"name": "net.fabricmc:fabric-loader:0.16.9"}]
    });
    merge_loader_profile_into_version(&mut vanilla, "1.21.1", "fabric", "0.16.9", &fabric_prof);
    patch_version_doc_optifine(&mut vanilla, "1.21.1", "HD_U_J1");
    assert!(vanilla["patches"].as_array().unwrap().len() == 3);

    assert!(remove_addon_from_version_doc(&mut vanilla, "optifine"));
    assert!(remove_addon_from_version_doc(&mut vanilla, "fabric"));
    assert_eq!(vanilla["mainClass"], "net.minecraft.client.main.Main");

    // Rename & delete
    rename_version(&root, "1.20.1-Forge", "1.20.1-MyPack").unwrap();
    assert!(root
        .join("versions")
        .join("1.20.1-MyPack")
        .join("1.20.1-MyPack.json")
        .is_file());
    delete_version(&root, "1.20.1-MyPack").unwrap();
    assert!(!root.join("versions").join("1.20.1-MyPack").exists());
}

#[test]
fn test_cn_mod_dict_expansion() {
    use crate::core::cn_mod_dict::expand_cn_query;

    assert_eq!(expand_cn_query("机械动力").as_deref(), Some("create"));
    assert_eq!(expand_cn_query("钠").as_deref(), Some("sodium"));
    assert_eq!(expand_cn_query("玉").as_deref(), Some("jade"));
    // Single-character entries must only match exact queries, never unrelated substrings
    assert_eq!(expand_cn_query("玉米"), None);
    assert_eq!(expand_cn_query("碳酸钠"), None);
    assert_eq!(
        expand_cn_query("农夫乐事").as_deref(),
        Some("farmer's delight")
    );
    assert_eq!(
        expand_cn_query("暮色森林").as_deref(),
        Some("twilight forest")
    );
    // Pure English query should not be expanded
    assert_eq!(expand_cn_query("sodium"), None);
    assert_eq!(expand_cn_query("   "), None);
}

#[test]
fn test_market_parsers_and_curseforge_cdn_fallback() {
    use crate::core::marketplace::{
        curseforge_cdn_fallback, parse_curseforge_mod, parse_modrinth_hit,
    };

    let mr_hit = serde_json::json!({
        "project_id": "AANobbMI",
        "slug": "sodium",
        "title": "Sodium",
        "description": "The fastest rendering optimization mod",
        "author": "jellysquid3",
        "icon_url": "https://cdn.modrinth.com/data/AANobbMI/icon.png",
        "downloads": 50000000,
        "follows": 120000,
        "date_modified": "2026-10-01T00:00:00Z",
        "categories": ["fabric", "neoforge", "optimization"],
        "versions": ["1.21.1", "1.21.4"],
        "project_type": "mod"
    });
    let p1 = parse_modrinth_hit(&mr_hit, "mod").unwrap();
    assert_eq!(p1.source, "modrinth");
    assert_eq!(p1.name, "Sodium");
    assert!(p1.loaders.contains(&"fabric".to_string()));
    assert_eq!(p1.page_url, "https://modrinth.com/mod/sodium");

    let cf_mod = serde_json::json!({
        "id": 328085,
        "slug": "create",
        "name": "Create",
        "summary": "Aesthetic Technology",
        "authors": [{"name": "simibubi"}],
        "downloadCount": 88000000,
        "thumbsUpCount": 9000,
        "dateModified": "2026-09-12T00:00:00Z",
        "categories": [{"name": "Technology"}],
        "latestFilesIndexes": [{"gameVersion": "1.20.1", "modLoader": 1}],
        "links": {"websiteUrl": "https://www.curseforge.com/minecraft/mc-mods/create"}
    });
    let p2 = parse_curseforge_mod(&cf_mod, "mod").unwrap();
    assert_eq!(p2.source, "curseforge");
    assert_eq!(p2.id, "328085");
    assert!(p2.loaders.contains(&"forge".to_string()));

    let cdn = curseforge_cdn_fallback(5213456, "create 1.20.1.jar");
    assert_eq!(
        cdn,
        "https://edge.forgecdn.net/files/5213/456/create%201.20.1.jar"
    );

    use crate::core::marketplace::{diagnose_curseforge_key_format, sanitize_curseforge_key};
    assert_eq!(
        sanitize_curseforge_key("  \"$2a$10$abc123\u{200B}\"\r\n"),
        "$2a$10$abc123"
    );
    let uuid_diag = diagnose_curseforge_key_format("12345678-1234-1234-1234-123456789abc");
    assert!(uuid_diag.as_deref().unwrap_or("").contains("UUID"));
    assert!(diagnose_curseforge_key_format("$2a$10$abcdefghijklmnopqrstuv1234567890").is_none());
}

#[test]
fn test_sha512_file_helper() {
    let tmp = TempDir::new().unwrap();
    // Known NIST SHA-512 test vectors
    let empty_f = tmp.path().join("empty.bin");
    fs::write(&empty_f, b"").unwrap();
    assert_eq!(
        CasStorage::sha512_file(&empty_f).unwrap(),
        "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
    );

    let abc_f = tmp.path().join("abc.bin");
    fs::write(&abc_f, b"abc").unwrap();
    assert_eq!(
        CasStorage::sha512_file(&abc_f).unwrap(),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
}

#[test]
fn test_dep_resolver_token_normalization_and_local_index() {
    use crate::core::dep_resolver::{is_builtin_mod_id, normalized_tokens, LocalInstallIndex};

    // Normalization matches Cloth Config API <-> cloth-config <-> cloth-config2
    let t1 = normalized_tokens("Cloth Config API");
    let t2 = normalized_tokens("cloth-config2");
    assert!(t1.iter().any(|x| t2.contains(x)));

    let t3 = normalized_tokens("Architectury API");
    let t4 = normalized_tokens("architectury");
    assert!(t3.iter().any(|x| t4.contains(x)));

    assert!(is_builtin_mod_id("minecraft"));
    assert!(is_builtin_mod_id("fabricloader"));
    assert!(!is_builtin_mod_id("fabric-api-base"));
    assert!(!is_builtin_mod_id("fabric-api"));
    assert!(!is_builtin_mod_id("cloth-config"));

    // Verify LocalInstallIndex checks BOTH preset, target mods dir, and central library!
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let ver_mods = tmp.path().join("ver_mods");
    let src_jars = tmp.path().join("src");
    fs::create_dir_all(&ver_mods).unwrap();
    fs::create_dir_all(&src_jars).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    // Put Cloth Config into central library ONLY (not in ver_mods)
    let cloth_jar = create_test_jar(
        &src_jars,
        "cloth-config-15.0.jar",
        &[(
            "fabric.mod.json",
            br#"{"id":"cloth-config","name":"Cloth Config API","version":"15.0.0"}"#,
        )],
    );
    import_jar_paths(&db, &storage, &[cloth_jar], None, |_| {}).unwrap();

    // Put Fabric API directly in target version mods_dir
    let _fapi = create_test_jar(
        &ver_mods,
        "fabric-api-0.104.jar",
        &[(
            "fabric.mod.json",
            br#"{"id":"fabric-api","name":"Fabric API","version":"0.104.0"}"#,
        )],
    );

    let index = LocalInstallIndex::build(
        &db,
        "version",
        None,
        Some(&ver_mods.to_string_lossy()),
        Some("fabric"),
    );

    // Fabric API -> installed in ver_mods!
    assert_eq!(
        index.check_candidates(&["Fabric API", "fabric-api"]).0,
        "installed"
    );
    // Cloth Config -> found in central library for zero-download reuse!
    let (st_cloth, lib_mod) = index.check_candidates(&["Cloth Config", "cloth-config2"]);
    assert_eq!(st_cloth, "in_library");
    assert!(lib_mod.is_some());
    // GeckoLib -> missing!
    assert_eq!(
        index.check_candidates(&["GeckoLib", "geckolib"]).0,
        "missing"
    );

    // Advanced alias, bracket-stripping & scoring checks:
    use crate::core::dep_resolver::{expand_equivalence_tokens, score_candidate_match};
    use crate::models::MarketProject;
    use std::collections::HashSet;

    // Bracketed Forge/NeoForge titles match plain modId
    let curios_t = expand_equivalence_tokens("Curios API (Forge/NeoForge)");
    assert!(curios_t.contains(&"curios".to_string()));
    let yacl_t = expand_equivalence_tokens("YetAnotherConfigLib (YACL)");
    assert!(
        yacl_t.contains(&"yetanotherconfiglibv3".to_string())
            || yacl_t.contains(&"yacl".to_string())
    );
    let moonlight_t = expand_equivalence_tokens("Moonlight Lib [Forge]");
    assert!(moonlight_t.contains(&"selene".to_string()));

    // Verify "the-ponderer" beats "ponder" when resolving `ponderer`!
    let target_ponderer: HashSet<String> =
        expand_equivalence_tokens("ponderer").into_iter().collect();
    let proj_ponder = MarketProject {
        source: "modrinth".into(),
        id: "1".into(),
        slug: "ponder".into(),
        name: "Ponder".into(),
        summary: String::new(),
        author: "Create".into(),
        icon_url: None,
        downloads: 5_000_000,
        follows: 0,
        updated_at: String::new(),
        categories: Vec::new(),
        loaders: vec!["neoforge".into()],
        game_versions: vec!["1.21.1".into()],
        project_type: "mod".into(),
        page_url: String::new(),
    };
    let proj_the_ponderer = MarketProject {
        source: "modrinth".into(),
        id: "2".into(),
        slug: "the-ponderer".into(),
        name: "Ponderer".into(),
        summary: String::new(),
        author: "Author".into(),
        icon_url: None,
        downloads: 50_000,
        follows: 0,
        updated_at: String::new(),
        categories: Vec::new(),
        loaders: vec!["neoforge".into()],
        game_versions: vec!["1.21.1".into()],
        project_type: "mod".into(),
        page_url: String::new(),
    };
    assert!(
        score_candidate_match(&target_ponderer, &proj_the_ponderer)
            > score_candidate_match(&target_ponderer, &proj_ponder)
    );
    assert_eq!(score_candidate_match(&target_ponderer, &proj_ponder), 0);

    // Verify Jar-in-Jar detection requires an actual embedded nested jar (never trusts metadata.json alone)
    let jij_meta_unbacked = r#"{"jars":[{"identifier":{"group":"dev.engine-room.flywheel","artifact":"flywheel-neoforge-1.21.1"},"path":"META-INF/jarjar/missing.jar"}]}"#;
    let create_unbacked = create_test_jar(
        &src_jars,
        "create-unbacked-1.21.1.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                b"[[mods]]\nmodId=\"create\"\nversion=\"6.0\"\ndisplayName=\"Create\"\n",
            ),
            (
                "META-INF/jarjar/metadata.json",
                jij_meta_unbacked.as_bytes(),
            ),
        ],
    );
    let (uh, usz) = CasStorage::hash_file(&create_unbacked).unwrap();
    let parsed_unbacked = parse_mod_from_file(&create_unbacked, uh, usz);
    assert!(
        !parsed_unbacked
            .info
            .dependencies
            .iter()
            .any(|d| d.kind == "provides" && d.mod_id == "flywheel"),
        "missing nested jar file must not fabricate a provides entry"
    );

    let mut nested_buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut nested_buf);
        zw.start_file("META-INF/neoforge.mods.toml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(
            b"[[mods]]\nmodId=\"flywheel\"\nversion=\"1.0.1\"\ndisplayName=\"Flywheel\"\n",
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let jij_meta = r#"{"jars":[{"identifier":{"group":"org.example","artifact":"embedded-0"},"path":"META-INF/jarjar/embedded-0.jar"}]}"#;
    let create_jar = create_test_jar(
        &src_jars,
        "create-1.21.1.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                b"[[mods]]\nmodId=\"create\"\nversion=\"6.0\"\ndisplayName=\"Create\"\n",
            ),
            ("META-INF/jarjar/metadata.json", jij_meta.as_bytes()),
            ("META-INF/jarjar/embedded-0.jar", nested_buf.get_ref()),
        ],
    );
    let (ch, csz) = CasStorage::hash_file(&create_jar).unwrap();
    let parsed_create = parse_mod_from_file(&create_jar, ch, csz);
    assert!(parsed_create
        .info
        .dependencies
        .iter()
        .any(|d| d.kind == "provides" && d.mod_id == "flywheel"));
}

#[test]
fn test_create_nested_jij_flywheel_and_db_metadata_upgrade() {
    use crate::core::analyzer::analyze_preset;
    use crate::core::mod_parser::{upgrade_cached_mods_metadata, MOD_PARSER_VERSION};
    use crate::models::{CreatePresetInput, ModDependency};
    use std::io::Cursor;

    fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    // Innermost (depth 2): Flywheel 1.0.1 jar
    let flywheel_bytes = build_zip_bytes(&[(
        "META-INF/neoforge.mods.toml",
        b"[[mods]]\nmodId=\"flywheel\"\nversion=\"1.0.1\"\ndisplayName=\"Flywheel\"\n",
    )]);

    // Middle (depth 1): Ponder 1.0.0 jar bundling Flywheel under an anonymous nested jar filename
    let ponder_jij = r#"{"jars":[{"identifier":{"group":"org.example","artifact":"nested-lib-b"},"path":"META-INF/jarjar/nested-b.jar"}]}"#;
    let ponder_bytes = build_zip_bytes(&[
        (
            "META-INF/neoforge.mods.toml",
            b"[[mods]]\nmodId=\"ponder\"\nversion=\"1.0.0\"\ndisplayName=\"Ponder\"\n",
        ),
        ("META-INF/jarjar/metadata.json", ponder_jij.as_bytes()),
        ("META-INF/jarjar/nested-b.jar", &flywheel_bytes),
    ]);

    // Outer (depth 0): Create 6.0.0 jar requiring flywheel [1.0.0,2.0) & ponder [1.0.0,), bundling Ponder anonymously!
    let create_toml = r#"
[[mods]]
modId="create"
version="6.0.0"
displayName="Create"

[[dependencies.create]]
modId="flywheel"
type="required"
versionRange="[1.0.0,2.0)"

[[dependencies.create]]
modId="ponder"
type="required"
versionRange="[1.0.0,)"
"#;
    let create_jij = r#"{"jars":[{"identifier":{"group":"org.example","artifact":"nested-lib-a"},"path":"META-INF/jarjar/nested-a.jar"}]}"#;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let src_dir = tmp.path().join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let create_jar = create_test_jar(
        &src_dir,
        "create-1.21.1-6.0.0.jar",
        &[
            ("META-INF/neoforge.mods.toml", create_toml.as_bytes()),
            ("META-INF/jarjar/metadata.json", create_jij.as_bytes()),
            ("META-INF/jarjar/nested-a.jar", &ponder_bytes),
        ],
    );

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();
    let preset = db
        .create_preset(&CreatePresetInput {
            name: "Create 6 Pack".into(),
            description: String::new(),
            mc_version: "1.21.1".into(),
            loader: "neoforge".into(),
            accent_color: "#10b981".into(),
        })
        .unwrap();

    // 1. Fresh import resolves depth-2 nested flywheel & ponder -> 0 missing dependencies!
    import_jar_paths(&db, &storage, &[create_jar], Some(&preset.id), |_| {}).unwrap();
    let mods = db.get_preset_mods(&preset.id).unwrap();
    assert_eq!(mods.len(), 1);
    assert!(mods[0]
        .mod_info
        .dependencies
        .iter()
        .any(|d| d.kind == "provides" && d.mod_id == "flywheel"));
    assert!(mods[0]
        .mod_info
        .dependencies
        .iter()
        .any(|d| d.kind == "provides" && d.mod_id == "ponder"));
    let issues = analyze_preset("neoforge", &mods);
    assert!(
        issues.iter().all(|i| i.kind != "missing_dependency"),
        "expected no missing deps for Create 6 with bundled Ponder+Flywheel, got: {issues:?}"
    );

    // 2. Simulate an OLD DB row (imported before JiJ support) with an older range and no `provides`
    let mut stale_info = mods[0].mod_info.clone();
    stale_info.dependencies = vec![ModDependency {
        mod_id: "flywheel".into(),
        version_range: "[0.6.8,0.6.9)".into(),
        mandatory: true,
        kind: "depends".into(),
        loader: None,
    }];
    db.upsert_mod(&stale_info).unwrap();
    db.set_setting("mod_parser_version", None).unwrap();

    let stale_mods = db.get_preset_mods(&preset.id).unwrap();
    assert!(analyze_preset("neoforge", &stale_mods)
        .iter()
        .any(|i| i.kind == "missing_dependency" && i.message.contains("flywheel")));

    // 3. Startup auto-upgrade re-parses CAS blob and eliminates the false missing_dependency!
    upgrade_cached_mods_metadata(&db, &storage);
    assert_eq!(
        db.get_setting("mod_parser_version").unwrap().as_deref(),
        Some(MOD_PARSER_VERSION)
    );
    let refreshed_mods = db.get_preset_mods(&preset.id).unwrap();
    assert!(analyze_preset("neoforge", &refreshed_mods)
        .iter()
        .all(|i| i.kind != "missing_dependency"));
}

#[test]
fn test_game_launcher_helpers_and_data_dir_migration() {
    use crate::core::game_launcher::{
        build_jvm_and_game_args, maven_name_to_rel_path, merge_version_docs, offline_player_uuid,
        rules_allow_current_os,
    };
    use crate::core::storage::migrate_data_directory;

    // 1. Standard Minecraft OfflinePlayer v3 UUID format & determinism
    let u1 = offline_player_uuid("Steve");
    let u2 = offline_player_uuid("Steve");
    assert_eq!(u1, u2);
    assert_eq!(u1.len(), 36);
    assert_eq!(u1.chars().nth(14), Some('3')); // UUID v3
    assert!(matches!(u1.chars().nth(19), Some('8' | '9' | 'a' | 'b'))); // RFC 4122 variant

    // 2. Maven coordinate resolution
    let (rel, key) = maven_name_to_rel_path("net.neoforged:neoforge:21.1.72:universal").unwrap();
    assert_eq!(
        rel,
        "net/neoforged/neoforge/21.1.72/neoforge-21.1.72-universal.jar"
    );
    assert_eq!(key, "net.neoforged:neoforge:universal");

    // 3. OS rules evaluation
    let win_only = vec![serde_json::json!({"action": "allow", "os": {"name": "windows"}})];
    let osx_only = vec![serde_json::json!({"action": "allow", "os": {"name": "osx"}})];
    if cfg!(target_os = "windows") {
        assert!(rules_allow_current_os(Some(&win_only), false));
        assert!(!rules_allow_current_os(Some(&osx_only), false));
    }

    // 4. Child inheritsFrom merging + NeoForge arg substitution
    let parent = serde_json::json!({
        "id": "1.21.1",
        "mainClass": "net.minecraft.client.main.Main",
        "assetIndex": {"id": "17"},
        "libraries": [
            {"name": "org.ow2.asm:asm:9.5"},
            {"name": "com.mojang:brigadier:1.2.9"}
        ],
        "arguments": {
            "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
            "game": ["--username", "${auth_player_name}", "--gameDir", "${game_directory}"]
        }
    });
    let child = serde_json::json!({
        "id": "1.21.1-NeoForge",
        "inheritsFrom": "1.21.1",
        "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
        "libraries": [
            {"name": "org.ow2.asm:asm:9.7"}
        ],
        "arguments": {
            "jvm": ["-p", "${library_directory}/asm-9.7.jar${classpath_separator}${library_directory}/b.jar"],
            "game": ["--launchTarget", "forgeclient"]
        }
    });
    let merged = merge_version_docs(&parent, &child);
    let lib_names: Vec<&str> = merged["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["name"].as_str())
        .collect();
    assert!(lib_names.contains(&"org.ow2.asm:asm:9.7"));
    assert!(!lib_names.contains(&"org.ow2.asm:asm:9.5"));
    assert!(lib_names.contains(&"com.mojang:brigadier:1.2.9"));

    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("mc");
    let ver_dir = root.join("versions").join("1.21.1-NeoForge");
    let natives_dir = ver_dir.join("natives");
    let (mc, args) = build_jvm_and_game_args(
        &merged,
        &root,
        &ver_dir,
        "1.21.1-NeoForge",
        &ver_dir,
        &natives_dir,
        "a.jar;b.jar",
        "Steve",
        &u1,
        4096,
        512,
        1280,
        720,
        "",
    )
    .unwrap();
    assert_eq!(mc, "cpw.mods.bootstraplauncher.BootstrapLauncher");
    assert!(args.iter().any(|a| a == "-Xmx4096M"));
    assert!(args.iter().any(|a| a == "Steve"));
    assert!(args.iter().any(|a| a == "forgeclient"));
    assert!(args.iter().all(|a| !a.contains("${library_directory}")));

    // 5. Data directory migration copies DB & vault and writes pointer file
    let old_data = tmp.path().join("old_app_data");
    let new_data = tmp.path().join("d_drive_data");
    let storage = CasStorage::new(&old_data).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();
    let _ = storage.store_blob_from_bytes(b"sample-jar-bytes").unwrap();
    db.checkpoint_wal().unwrap();

    let copied = migrate_data_directory(&old_data, &old_data, &new_data, false).unwrap();
    assert!(copied >= 2);
    assert!(new_data.join("craftshelf.db").is_file());
    assert!(old_data.join("data_dir.txt").is_file());
}

#[test]
fn test_p0_1_fs_safety_and_share_zip_slip_rejection() {
    use crate::core::fs_safety::{safe_join, sanitize_single_filename};

    // Valid filenames pass
    assert_eq!(
        sanitize_single_filename("sodium-fabric-0.6.0.jar").unwrap(),
        "sodium-fabric-0.6.0.jar"
    );
    // Traversal, absolute paths, separators, reserved device names, trailing dots/spaces rejected
    for bad in [
        "",
        "   ",
        ".",
        "..",
        "../evil.jar",
        r"..\evil.jar",
        "sub/evil.jar",
        r"C:\evil.jar",
        "CON.jar",
        "nul.jar.disabled",
        "COM1.jar",
        "LPT9.jar",
        "bad.jar.",
        "bad.jar ",
        "bad\0.jar",
    ] {
        assert!(
            sanitize_single_filename(bad).is_err(),
            "expected sanitize_single_filename to reject {bad:?}"
        );
    }

    let tmp = TempDir::new().unwrap();
    let base = tmp.path().join("mods");
    fs::create_dir_all(&base).unwrap();
    assert_eq!(safe_join(&base, "ok.jar").unwrap(), base.join("ok.jar"));
    for bad_rel in [
        "../evil.jar",
        r"C:\evil.jar",
        "/evil.jar",
        "a/../../evil.jar",
        "CON.jar",
    ] {
        assert!(
            safe_join(&base, bad_rel).is_err(),
            "expected safe_join to reject {bad_rel:?}"
        );
    }

    // Share engine must reject malicious file_name in manifest.json during both preview & confirm
    let data_dir = tmp.path().join("data");
    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();
    let valid_hash = CasStorage::hash_bytes(b"fake-jar");

    for evil_name in ["../evil.jar", r"C:\evil.jar", "CON.jar"] {
        let evil_zip = tmp
            .path()
            .join(format!("evil-{}.mcpreset.zip", evil_name.len()));
        let manifest = serde_json::json!({
            "schemaVersion": 1,
            "appName": "CraftShelf",
            "exportedAt": "2026-01-01T00:00:00Z",
            "name": "Evil Pack",
            "description": "",
            "mcVersion": "1.21.1",
            "loader": "fabric",
            "accentColor": "#10B981",
            "includeDisabled": true,
            "mods": [{
                "hash": valid_hash,
                "fileName": evil_name,
                "enabled": true,
                "modId": "evil",
                "name": "Evil",
                "version": "1.0",
                "loader": "fabric",
                "fileSize": 8
            }]
        });
        let f = File::create(&evil_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("manifest.json", opts).unwrap();
        zw.write_all(manifest.to_string().as_bytes()).unwrap();
        zw.finish().unwrap();

        assert!(preview_import_zip(&db, &evil_zip).is_err());
        assert!(confirm_import_zip(&db, &storage, &evil_zip, None, |_| {}).is_err());
    }
    assert!(db.list_presets().unwrap().is_empty());
}

#[test]
fn test_p0_2_migrate_data_dir_rejects_recursion_and_cleans_wal() {
    use crate::core::storage::{migrate_data_directory, migrate_data_directory_with_db};

    let tmp = TempDir::new().unwrap();
    let cur = tmp.path().join("cur_data");
    let child = cur.join("nested_target");
    let parent = tmp.path();
    let valid_dst = tmp.path().join("clean_target");

    let storage = CasStorage::new(&cur).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();
    db.create_preset(&CreatePresetInput {
        name: "Migrated Pack".into(),
        description: String::new(),
        mc_version: "1.21.1".into(),
        loader: "neoforge".into(),
        accent_color: "#10B981".into(),
    })
    .unwrap();
    let _ = storage.store_blob_from_bytes(b"blob-data").unwrap();

    // Reject same directory, descendant directory, and ancestor directory
    assert!(migrate_data_directory(&cur, &cur, &cur, false).is_err());
    assert!(migrate_data_directory(&cur, &cur, &child, false).is_err());
    assert!(migrate_data_directory(&cur, &cur, parent, false).is_err());

    // Pre-plant stale -wal/-shm files in destination and verify atomic backup removes them
    fs::create_dir_all(&valid_dst).unwrap();
    fs::write(valid_dst.join("craftshelf.db-wal"), b"stale-wal-garbage").unwrap();
    fs::write(valid_dst.join("craftshelf.db-shm"), b"stale-shm-garbage").unwrap();

    let copied = migrate_data_directory_with_db(Some(&db), &cur, &cur, &valid_dst, false).unwrap();
    assert!(copied >= 2);
    assert!(valid_dst.join("craftshelf.db").is_file());
    assert!(!valid_dst.join("craftshelf.db-wal").exists());
    assert!(!valid_dst.join("craftshelf.db-shm").exists());

    // Verify backed-up DB opens cleanly and contains the preset
    let migrated_db = Database::open(&valid_dst.join("craftshelf.db")).unwrap();
    let presets = migrated_db.list_presets().unwrap();
    assert_eq!(presets.len(), 1);
    assert_eq!(presets[0].name, "Migrated Pack");
}

#[test]
fn test_p1_l1_merge_and_auto_repair_orphaned_jpms_args() {
    use crate::core::game_launcher::{build_jvm_and_game_args, repair_orphaned_jpms_args};
    use crate::core::version_installer::merge_loader_profile_into_version;

    // 1. Fresh merge_loader_profile_into_version must keep repeated --add-opens / --add-exports pairs
    let mut vanilla = serde_json::json!({
        "id": "1.21.1",
        "mainClass": "net.minecraft.client.main.Main",
        "libraries": [],
        "arguments": { "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"], "game": [] }
    });
    let neoforge_prof = serde_json::json!({
        "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
        "libraries": [{"name": "net.neoforged:neoforge:21.1.72:universal"}],
        "arguments": {
            "jvm": [
                "--add-opens", "java.base/java.util.jar=cpw.mods.securejarhandler",
                "--add-opens", "java.base/java.lang.invoke=cpw.mods.securejarhandler",
                "--add-exports", "java.base/sun.security.util=cpw.mods.securejarhandler",
                "--add-exports", "jdk.naming.dns/com.sun.jndi.dns=java.naming"
            ],
            "game": ["--launchTarget", "forgeclient"]
        }
    });
    merge_loader_profile_into_version(
        &mut vanilla,
        "1.21.1",
        "neoforge",
        "21.1.72",
        &neoforge_prof,
    );
    let jvm_arr: Vec<&str> = vanilla["arguments"]["jvm"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        jvm_arr.iter().filter(|&&a| a == "--add-opens").count(),
        2,
        "expected both --add-opens flags preserved, got: {jvm_arr:?}"
    );
    assert_eq!(
        jvm_arr.iter().filter(|&&a| a == "--add-exports").count(),
        2,
        "expected both --add-exports flags preserved, got: {jvm_arr:?}"
    );

    // 2. Direct repair helper restores orphaned JPMS specs cleanly
    let broken = vec![
        "--add-modules".to_string(),
        "ALL-MODULE-PATH".to_string(),
        "--add-opens".to_string(),
        "java.base/java.util.jar=cpw.mods.securejarhandler".to_string(),
        "java.base/java.lang.invoke=cpw.mods.securejarhandler".to_string(),
        "--add-exports".to_string(),
        "java.base/sun.security.util=cpw.mods.securejarhandler".to_string(),
        "jdk.naming.dns/com.sun.jndi.dns=java.naming".to_string(),
    ];
    let fixed = repair_orphaned_jpms_args(broken);
    assert_eq!(
        fixed,
        vec![
            "--add-modules",
            "ALL-MODULE-PATH",
            "--add-opens",
            "java.base/java.util.jar=cpw.mods.securejarhandler",
            "--add-opens",
            "java.base/java.lang.invoke=cpw.mods.securejarhandler",
            "--add-exports",
            "java.base/sun.security.util=cpw.mods.securejarhandler",
            "--add-exports",
            "jdk.naming.dns/com.sun.jndi.dns=java.naming",
        ]
    );

    // 3. End-to-end build_jvm_and_game_args auto-repairs an ALREADY-BROKEN version.json
    let broken_doc = serde_json::json!({
        "id": "1.21.1-NeoForge",
        "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
        "assetIndex": {"id": "17"},
        "arguments": {
            "jvm": [
                "--add-opens",
                "java.base/java.util.jar=cpw.mods.securejarhandler",
                "java.base/java.lang.invoke=cpw.mods.securejarhandler",
                "-cp",
                "${classpath}"
            ],
            "game": ["--launchTarget", "forgeclient"]
        }
    });
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("mc");
    let ver_dir = root.join("versions").join("1.21.1-NeoForge");
    let natives = ver_dir.join("natives");
    let (mc, launch_args) = build_jvm_and_game_args(
        &broken_doc,
        &root,
        &ver_dir,
        "1.21.1-NeoForge",
        &ver_dir,
        &natives,
        "a.jar",
        "Steve",
        "00000000-0000-3000-8000-000000000000",
        4096,
        512,
        1280,
        720,
        "",
    )
    .unwrap();
    assert_eq!(mc, "cpw.mods.bootstraplauncher.BootstrapLauncher");
    let idx = launch_args
        .iter()
        .position(|a| a == "java.base/java.lang.invoke=cpw.mods.securejarhandler")
        .expect("expected invoke spec in launch args");
    assert_eq!(
        launch_args[idx - 1],
        "--add-opens",
        "expected --add-opens auto-inserted before orphaned JPMS spec"
    );
}

#[test]
fn test_p1_s1_s2_share_hash_mismatch_and_apply_preset_protection() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let game_mods = tmp.path().join("game_mods");
    fs::create_dir_all(&game_mods).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    // 1. Share import rejects tampered JAR (hash mismatch) and rolls back created preset
    let declared_hash = CasStorage::hash_bytes(b"original-content");
    let tampered_zip = tmp.path().join("tampered.mcpreset.zip");
    let manifest = serde_json::json!({
        "schemaVersion": 1,
        "appName": "CraftShelf",
        "exportedAt": "2026-01-01T00:00:00Z",
        "name": "Tampered Pack",
        "description": "",
        "mcVersion": "1.21.1",
        "loader": "fabric",
        "accentColor": "#10B981",
        "includeDisabled": true,
        "mods": [{
            "hash": declared_hash,
            "fileName": "tampered.jar",
            "enabled": true,
            "modId": "tampered",
            "name": "Tampered",
            "version": "1.0",
            "loader": "fabric",
            "fileSize": 16
        }]
    });
    {
        let f = File::create(&tampered_zip).unwrap();
        let mut zw = ZipWriter::new(f);
        let opts = SimpleFileOptions::default();
        zw.start_file("manifest.json", opts).unwrap();
        zw.write_all(manifest.to_string().as_bytes()).unwrap();
        zw.start_file("mods/tampered.jar", opts).unwrap();
        zw.write_all(b"TAMPERED-MALICIOUS-BYTES").unwrap();
        zw.finish().unwrap();
    }
    assert!(confirm_import_zip(&db, &storage, &tampered_zip, None, |_| {}).is_err());
    // Created preset must have been rolled back cleanly!
    assert!(db.list_presets().unwrap().is_empty());

    // 2. apply_preset refuses invalid preset_id WITHOUT wiping existing files in game_mods
    let existing_jar = create_test_jar(
        &game_mods,
        "precious-player-mod.jar",
        &[(
            "fabric.mod.json",
            br#"{"id":"precious","name":"Precious","version":"1.0"}"#,
        )],
    );
    assert!(existing_jar.is_file());
    assert!(apply_preset(&db, &storage, "nonexistent-preset-id", &game_mods, "omit").is_err());
    assert!(
        existing_jar.is_file(),
        "apply_preset must NOT delete existing mods when preset_id is invalid"
    );
}

#[test]
fn test_managed_javas_db_crud_and_config_java_install_dir() {
    let tmp = TempDir::new().unwrap();
    let db = Database::open(&tmp.path().join("test.db")).unwrap();

    let cfg0 = db.get_config(&tmp.path().to_string_lossy()).unwrap();
    assert_eq!(cfg0.java_install_dir, None);

    db.set_setting(
        crate::core::java_config::SETTING_JAVA_INSTALL_DIR,
        Some(r"D:\JavaRuntimes"),
    )
    .unwrap();
    let cfg1 = db.get_config(&tmp.path().to_string_lossy()).unwrap();
    assert_eq!(cfg1.java_install_dir.as_deref(), Some(r"D:\JavaRuntimes"));

    let rec = crate::models::ManagedJavaRecord {
        id: "mj-21".into(),
        major_version: 21,
        full_version: "21.0.6+7".into(),
        image_type: "jre".into(),
        arch: "x64".into(),
        vendor: crate::core::java_config::JAVA_VENDOR_ADOPTIUM.into(),
        install_dir: "runtimes/temurin-21-jre-x64".into(),
        java_exe_path: "runtimes/temurin-21-jre-x64/bin/java.exe".into(),
        installed_at: "2026-12-19T00:00:00Z".into(),
    };
    db.upsert_managed_java(&rec).unwrap();
    let list = db.list_managed_javas().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].full_version, "21.0.6+7");

    // Reinstall at same install_dir updates in-place via ON CONFLICT(install_dir)
    let mut updated = rec.clone();
    updated.id = "mj-21-new".into();
    updated.full_version = "21.0.7+6".into();
    db.upsert_managed_java(&updated).unwrap();
    let list2 = db.list_managed_javas().unwrap();
    assert_eq!(list2.len(), 1);
    assert_eq!(list2[0].id, "mj-21-new");
    assert_eq!(list2[0].full_version, "21.0.7+6");

    assert_eq!(db.delete_managed_java_by_id("mj-21-new").unwrap(), 1);
    assert!(db.list_managed_javas().unwrap().is_empty());
}

#[test]
fn test_migrate_data_dir_copies_runtimes_and_rebases_default_java() {
    use crate::core::java_config::{
        DEFAULT_RUNTIMES_SUBDIR, MANAGED_JAVA_MARKER, SETTING_DEFAULT_JAVA_PATH,
    };

    let base = TempDir::new().unwrap();
    let old_data = base.path().join("old_data");
    let new_data = base.path().join("new_data");
    let app_data = base.path().join("app_data");
    let ext_dir = base.path().join("external_java");
    let ext_java = ext_dir.join("bin").join("java.exe");

    fs::create_dir_all(old_data.join("vault").join("blobs")).unwrap();
    let rt_dir = old_data
        .join(DEFAULT_RUNTIMES_SUBDIR)
        .join("temurin-21-jre-x64");
    fs::create_dir_all(rt_dir.join("bin")).unwrap();
    fs::write(rt_dir.join("bin").join("java.exe"), b"bin").unwrap();
    fs::write(rt_dir.join(MANAGED_JAVA_MARKER), b"{}").unwrap();
    fs::create_dir_all(ext_java.parent().unwrap()).unwrap();
    fs::write(&ext_java, b"ext").unwrap();

    let db = Database::open(&old_data.join("craftshelf.db")).unwrap();
    let old_default = rt_dir.join("bin").join("java.exe");
    db.set_setting(
        SETTING_DEFAULT_JAVA_PATH,
        Some(&old_default.to_string_lossy()),
    )
    .unwrap();
    db.upsert_managed_java(&crate::models::ManagedJavaRecord {
        id: "ext-1".into(),
        major_version: 17,
        full_version: "17.0.14".into(),
        image_type: "jre".into(),
        arch: "x64".into(),
        vendor: "Eclipse Adoptium".into(),
        install_dir: ext_dir.to_string_lossy().to_string(),
        java_exe_path: ext_java.to_string_lossy().to_string(),
        installed_at: "2026-12-19T00:00:00Z".into(),
    })
    .unwrap();

    crate::core::storage::migrate_data_directory_with_db(
        Some(&db),
        &old_data,
        &app_data,
        &new_data,
        false,
    )
    .unwrap();
    assert!(new_data
        .join(DEFAULT_RUNTIMES_SUBDIR)
        .join("temurin-21-jre-x64")
        .join("bin")
        .join("java.exe")
        .is_file());

    let migrated_db = Database::open(&new_data.join("craftshelf.db")).unwrap();
    let new_default = migrated_db
        .get_setting(SETTING_DEFAULT_JAVA_PATH)
        .unwrap()
        .unwrap();
    assert!(
        new_default
            .to_lowercase()
            .starts_with(&new_data.to_string_lossy().to_lowercase()),
        "expected rebased default_java_path under new_data, got: {new_default}"
    );
    let ext_row = migrated_db
        .find_managed_java_by_id("ext-1")
        .unwrap()
        .unwrap();
    assert_eq!(ext_row.java_exe_path, ext_java.to_string_lossy());
}

#[test]
fn test_portable_default_java_path_and_runtimes_dir_init() {
    use crate::core::env_detector::{
        display_path, resolve_default_java_path, store_default_java_path,
    };
    use crate::core::java_config::{DEFAULT_RUNTIMES_SUBDIR, MANAGED_JAVA_MARKER};

    let base = TempDir::new().unwrap();
    let old_data = base.path().join("drive_d_data");
    let new_data = base.path().join("drive_e_data");
    let storage_old = CasStorage::new(&old_data).unwrap();
    let _storage_new = CasStorage::new(&new_data).unwrap();
    assert!(
        storage_old
            .data_dir()
            .join(DEFAULT_RUNTIMES_SUBDIR)
            .is_dir(),
        "CasStorage::new must create runtimes directory for fresh installs"
    );

    let java_bin = if cfg!(windows) { "java.exe" } else { "java" };
    for root in [&old_data, &new_data] {
        let rt = root
            .join(DEFAULT_RUNTIMES_SUBDIR)
            .join("temurin-21-jre-x64");
        fs::create_dir_all(rt.join("bin")).unwrap();
        fs::write(rt.join("bin").join(java_bin), b"fake").unwrap();
        fs::write(
            rt.join("release"),
            "JAVA_VERSION=\"21.0.6\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\nOS_ARCH=\"amd64\"",
        )
        .unwrap();
        fs::write(rt.join(MANAGED_JAVA_MARKER), r#"{"managedId":"mj-21"}"#).unwrap();
    }

    let db = Database::open(&new_data.join("craftshelf.db")).unwrap();
    let old_exe = old_data
        .join(DEFAULT_RUNTIMES_SUBDIR)
        .join("temurin-21-jre-x64")
        .join("bin")
        .join(java_bin);
    store_default_java_path(&db, &old_data, Some(&old_exe.to_string_lossy())).unwrap();

    // Must be stored as relative path inside <data_dir>/runtimes
    let raw_stored = db
        .get_setting(crate::core::java_config::SETTING_DEFAULT_JAVA_PATH)
        .unwrap()
        .unwrap();
    assert!(!Path::new(&raw_stored).is_absolute());

    let canon_lower = |p: &str| display_path(&fs::canonicalize(p).unwrap()).to_lowercase();
    let new_canon = display_path(&fs::canonicalize(&new_data).unwrap()).to_lowercase();

    // When read under new_data (while old_data still exists), must resolve to new_data!
    let resolved = resolve_default_java_path(&db, &new_data).unwrap().unwrap();
    assert!(
        canon_lower(&resolved).starts_with(&new_canon),
        "expected resolved path ({resolved}) to live under {}",
        new_data.display()
    );

    // AppConfig also exposes resolved absolute path for UI matching
    let cfg = db.get_config(&new_data.to_string_lossy()).unwrap();
    let cfg_default = cfg.default_java_path.unwrap();
    assert!(
        canon_lower(&cfg_default).starts_with(&new_canon),
        "expected config default_java_path ({cfg_default}) to live under {}",
        new_data.display()
    );

    // pick_best_java fast path must pick new_data's java, NOT old_data's java
    let picked = crate::core::game_launcher::pick_best_java(
        &db,
        &new_data,
        "1.21.4",
        None,
        &serde_json::json!({}),
    )
    .unwrap();
    assert!(
        canon_lower(&picked.path).starts_with(&new_canon),
        "expected picked java path ({}) to live under {}",
        picked.path,
        new_data.display()
    );
}

#[test]
fn protocol_prompt_defaults_and_persists_in_config() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("settings.db");
    for value in [None, Some("true"), Some("false")] {
        let db = Database::open(&path).unwrap();
        if value.is_some() {
            db.set_setting("protocol_prompt_dismissed", value).unwrap();
        }
        drop(db);
        let config = Database::open(&path).unwrap().get_config("data").unwrap();
        assert_eq!(config.protocol_prompt_dismissed, value == Some("true"));
        let json = serde_json::to_value(config).unwrap();
        assert_eq!(json["protocolPromptDismissed"], value == Some("true"));
    }
}

#[test]
fn test_onboarding_completed_setting_roundtrip() {
    let tmp = TempDir::new().unwrap();
    let db = Database::open(&tmp.path().join("craftshelf.db")).unwrap();
    let data_dir = tmp.path().to_string_lossy().to_string();

    // Fresh DB defaults to false
    let cfg0 = db.get_config(&data_dir).unwrap();
    assert!(!cfg0.onboarding_completed);

    // Persisting "1" marks onboarding completed
    db.set_setting("onboarding_completed", Some("1")).unwrap();
    let cfg1 = db.get_config(&data_dir).unwrap();
    assert!(cfg1.onboarding_completed);

    // Resetting to "0" clears onboarding completed
    db.set_setting("onboarding_completed", Some("0")).unwrap();
    let cfg2 = db.get_config(&data_dir).unwrap();
    assert!(!cfg2.onboarding_completed);
}

#[test]
fn test_auth_crypto_roundtrip_and_corruption() {
    use crate::core::auth_crypto::{can_decrypt, decrypt_secret, encrypt_secret};

    let secret = "M.C519_BAY.0.U.-dummy-refresh-token-value-12345";
    let enc = encrypt_secret(secret).unwrap();
    assert_ne!(enc, secret);
    assert!(!enc.contains(secret));
    assert!(can_decrypt(&enc));
    assert_eq!(decrypt_secret(&enc).unwrap(), secret);

    // Corrupted payloads fail safely without panicking
    assert!(!can_decrypt("invalid-prefix:abc"));
    assert!(decrypt_secret("dpapi:v1:not-valid-base64!!!").is_err());
    assert!(decrypt_secret("dpapi:v1:AAAA").is_err());
}

#[test]
fn test_ms_auth_helpers_uuid_jwt_xsts_and_client_id() {
    use crate::core::ms_auth::{
        describe_xsts_error, extract_xuid_from_jwt, format_dashed_uuid, resolve_client_id,
        strip_uuid_dashes, validate_client_id_format,
    };
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;

    // UUID formatting & stripping
    let hex = "069a79f444e94726a5befca90e38aaf5";
    let dashed = format_dashed_uuid(hex).unwrap();
    assert_eq!(dashed, "069a79f4-44e9-4726-a5be-fca90e38aaf5");
    assert_eq!(strip_uuid_dashes(&dashed).unwrap(), hex);
    assert!(strip_uuid_dashes("not-a-uuid").is_err());

    // JWT xuid extraction
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(r#"{"xuid":"2535412345678901","sub":"abc"}"#);
    let fake_jwt = format!("{header}.{payload}.signature");
    assert_eq!(
        extract_xuid_from_jwt(&fake_jwt).as_deref(),
        Some("2535412345678901")
    );
    assert_eq!(extract_xuid_from_jwt("invalid-jwt"), None);

    // XSTS error mapping
    assert!(describe_xsts_error(2148916233).unwrap().contains("Xbox"));
    assert!(describe_xsts_error(2148916235).unwrap().contains("地区"));
    assert!(describe_xsts_error(2148916236).unwrap().contains("成年人"));
    assert!(describe_xsts_error(2148916238).unwrap().contains("儿童"));
    assert!(describe_xsts_error(9999999).is_none());

    // Client ID validation & resolution
    let valid_id = "12345678-1234-ABCD-1234-1234567890ab";
    assert_eq!(
        validate_client_id_format(valid_id).unwrap(),
        "12345678-1234-abcd-1234-1234567890ab"
    );
    assert!(validate_client_id_format("not-a-valid-uuid").is_err());

    let tmp = TempDir::new().unwrap();
    let db = Database::open(&tmp.path().join("craftshelf.db")).unwrap();

    // Compile-time feature gate helper consistency (never breaks when enabled in future builds)
    assert!(!crate::core::app_config::parse_bool_flag(None));
    assert!(!crate::core::app_config::parse_bool_flag(Some("")));
    assert!(!crate::core::app_config::parse_bool_flag(Some("false")));
    assert!(!crate::core::app_config::parse_bool_flag(Some("0")));
    assert!(crate::core::app_config::parse_bool_flag(Some("true")));
    assert!(crate::core::app_config::parse_bool_flag(Some("TRUE")));
    assert!(crate::core::app_config::parse_bool_flag(Some(" 1 ")));

    let cfg = crate::core::ms_auth::get_config_status(&db).unwrap();
    assert_eq!(cfg.enabled, crate::core::ms_auth::ms_auth_enabled());

    // Parameterized config status validation matrix
    let disabled_cfg = crate::core::ms_auth::compute_config_status(false, Some(valid_id), None);
    assert!(!disabled_cfg.enabled);
    assert!(disabled_cfg.effective_configured);
    assert_eq!(disabled_cfg.source, "builtin");
    assert_eq!(disabled_cfg.reason.as_deref(), Some("disabled"));

    let missing_cfg = crate::core::ms_auth::compute_config_status(true, None, None);
    assert!(missing_cfg.enabled);
    assert!(!missing_cfg.effective_configured);
    assert_eq!(missing_cfg.source, "none");
    assert_eq!(missing_cfg.reason.as_deref(), Some("missing"));

    let invalid_cfg = crate::core::ms_auth::compute_config_status(true, Some("not-a-uuid"), None);
    assert!(!invalid_cfg.effective_configured);
    assert!(!invalid_cfg.has_builtin_client_id);
    assert_eq!(invalid_cfg.reason.as_deref(), Some("invalid"));

    let custom_override = crate::core::ms_auth::compute_config_status(
        true,
        Some(valid_id),
        Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"),
    );
    assert!(custom_override.effective_configured);
    assert!(custom_override.has_builtin_client_id);
    assert_eq!(custom_override.source, "custom");
    assert_eq!(custom_override.reason, None);

    // Invalid custom Client ID must NOT silently fall back to valid builtin ID
    let invalid_custom_over_builtin =
        crate::core::ms_auth::compute_config_status(true, Some(valid_id), Some("bad-custom-id"));
    assert!(!invalid_custom_over_builtin.effective_configured);
    assert!(invalid_custom_over_builtin.has_builtin_client_id);
    assert_eq!(invalid_custom_over_builtin.source, "none");
    assert_eq!(
        invalid_custom_over_builtin.reason.as_deref(),
        Some("invalid")
    );

    db.set_ms_auth_client_id(Some("12345678-1234-abcd-1234-1234567890ab"))
        .unwrap();
    assert_eq!(
        resolve_client_id(&db).unwrap(),
        "12345678-1234-abcd-1234-1234567890ab"
    );
    db.set_ms_auth_client_id(None).unwrap();

    // CurseForge API key encryption, transactional legacy migration, corrupted ciphertext recovery, and non-exposure
    let sample_cf_key = "$2a$10$abcdefghijklmnopqrstuvwxyz1234567890ABCDEFGHIJKLMNOPQ";
    db.set_setting(
        crate::core::app_config::SETTING_CURSEFORGE_API_KEY_LEGACY,
        Some(sample_cf_key),
    )
    .unwrap();
    // Unmigrated plaintext must NOT be reported as encrypted-configured
    assert!(
        !db.get_config(&tmp.path().to_string_lossy())
            .unwrap()
            .has_curseforge_api_key
    );
    // Even if an undecryptable/corrupted encrypted blob exists alongside legacy plaintext,
    // migration must overwrite it with a valid encrypted copy and remove legacy plaintext atomically.
    db.set_setting(
        crate::core::app_config::SETTING_CURSEFORGE_API_KEY_ENC,
        Some("dpapi:v1:!!!not-valid-base64!!!"),
    )
    .unwrap();
    crate::core::app_config::migrate_legacy_curseforge_key(&db).unwrap();
    assert!(db
        .get_setting(crate::core::app_config::SETTING_CURSEFORGE_API_KEY_LEGACY)
        .unwrap()
        .is_none());
    let stored_enc = db
        .get_setting(crate::core::app_config::SETTING_CURSEFORGE_API_KEY_ENC)
        .unwrap()
        .expect("encrypted CurseForge key should be stored");
    assert_ne!(stored_enc, sample_cf_key);
    assert_eq!(
        crate::core::app_config::get_curseforge_api_key(&db)
            .unwrap()
            .as_deref(),
        Some(sample_cf_key)
    );
    let app_cfg = db.get_config(&tmp.path().to_string_lossy()).unwrap();
    assert!(app_cfg.has_curseforge_api_key);
    crate::core::app_config::set_curseforge_api_key(&db, None).unwrap();
    assert!(
        !db.get_config(&tmp.path().to_string_lossy())
            .unwrap()
            .has_curseforge_api_key
    );
}

#[test]
fn test_accounts_db_migration_lifecycle_and_safe_summary() {
    use crate::core::auth_crypto::encrypt_secret;
    use crate::core::ms_auth::{account_to_summary, compute_token_status};
    use chrono::{Duration, Utc};

    let tmp = TempDir::new().unwrap();
    let db = Database::open(&tmp.path().join("craftshelf.db")).unwrap();

    // Seed legacy offline player name and verify automatic migration
    db.set_setting("launch_player_name", Some("LegacySteve"))
        .unwrap();
    db.ensure_default_offline_account().unwrap();

    let all0 = db.list_account_records().unwrap();
    assert_eq!(all0.len(), 1);
    assert_eq!(all0[0].account_type, "offline");
    assert_eq!(all0[0].username, "LegacySteve");
    assert_eq!(
        db.get_active_account_id().unwrap().as_deref(),
        Some(all0[0].id.as_str())
    );

    // Rename offline account
    let renamed = db.update_offline_account(&all0[0].id, "NewSteve").unwrap();
    assert_eq!(renamed.username, "NewSteve");
    assert_eq!(
        db.get_setting("launch_player_name").unwrap().as_deref(),
        Some("NewSteve")
    );

    // Upsert Microsoft account
    let refresh_enc = encrypt_secret("super-secret-refresh-token").unwrap();
    let mc_enc = encrypt_secret("super-secret-mc-jwt").unwrap();
    let future_exp = (Utc::now() + Duration::hours(12)).to_rfc3339();
    let ms1 = db
        .upsert_microsoft_account(
            "Notch",
            "069a79f4-44e9-4726-a5be-fca90e38aaf5",
            Some("2535400000000001"),
            &refresh_enc,
            &mc_enc,
            &future_exp,
            Some("https://textures.minecraft.net/texture/demo"),
            true,
            true,
        )
        .unwrap();
    assert_eq!(ms1.account_type, "microsoft");
    assert_eq!(
        db.get_active_account_id().unwrap().as_deref(),
        Some(ms1.id.as_str())
    );
    assert_eq!(compute_token_status(&ms1, Utc::now()), "valid");

    // Upsert same Microsoft UUID updates in place rather than duplicating
    let past_exp = (Utc::now() - Duration::minutes(10)).to_rfc3339();
    let ms2 = db
        .upsert_microsoft_account(
            "NotchRenamed",
            "069a79f4-44e9-4726-a5be-fca90e38aaf5",
            Some("2535400000000001"),
            &refresh_enc,
            &mc_enc,
            &past_exp,
            None,
            false,
            false,
        )
        .unwrap();
    assert_eq!(ms2.id, ms1.id);
    assert_eq!(ms2.username, "NotchRenamed");
    assert!(ms2.has_avatar); // retains existing avatar flag when refresh didn't re-download
    assert_eq!(compute_token_status(&ms2, Utc::now()), "needs_refresh");

    // Verify AccountSummary JSON never leaks secrets
    let summary = account_to_summary(&ms2, Some(&ms2.id));
    let json = serde_json::to_string(&summary).unwrap();
    assert!(!json.contains("super-secret-refresh-token"));
    assert!(!json.contains("super-secret-mc-jwt"));
    assert!(!json.contains("refreshToken"));
    assert!(!json.contains("accessToken"));

    // Undecryptable refresh token degrades to relogin_required
    let mut broken = ms2.clone();
    broken.ms_refresh_token_enc = Some("dpapi:v1:corrupted".to_string());
    assert_eq!(
        compute_token_status(&broken, Utc::now()),
        "relogin_required"
    );

    // Deleting active Microsoft account falls back active_account_id to remaining offline account
    db.delete_account(&ms2.id).unwrap();
    assert_eq!(
        db.get_active_account_id().unwrap().as_deref(),
        Some(renamed.id.as_str())
    );
}

#[test]
fn test_launch_args_microsoft_vs_offline_auth_context() {
    use crate::core::game_launcher::{build_jvm_and_game_args_with_auth, LaunchAuthContext};

    let tmp = TempDir::new().unwrap();
    let p = tmp.path();
    let doc = serde_json::json!({
        "id": "1.21.4",
        "mainClass": "net.minecraft.client.main.Main",
        "arguments": {
            "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
            "game": [
                "--username", "${auth_player_name}",
                "--uuid", "${auth_uuid}",
                "--accessToken", "${auth_access_token}",
                "--userType", "${user_type}",
                "--xuid", "${auth_xuid}",
                "--clientId", "${clientid}"
            ]
        }
    });

    // Microsoft official auth context
    let ms_auth = LaunchAuthContext::microsoft(
        "OfficialPlayer",
        "069a79f444e94726a5befca90e38aaf5",
        "eyJ.real.token",
        "2535400000000001",
        "12345678-1234-abcd-1234-1234567890ab",
    );
    let (_, ms_args) = build_jvm_and_game_args_with_auth(
        &doc, p, p, "1.21.4", p, p, "cp.jar", &ms_auth, 4096, 512, 1280, 720, "",
    )
    .unwrap();
    assert!(ms_args
        .windows(2)
        .any(|w| w == ["--username", "OfficialPlayer"]));
    assert!(ms_args
        .windows(2)
        .any(|w| w == ["--uuid", "069a79f444e94726a5befca90e38aaf5"]));
    assert!(ms_args
        .windows(2)
        .any(|w| w == ["--accessToken", "eyJ.real.token"]));
    assert!(ms_args.windows(2).any(|w| w == ["--userType", "msa"]));
    assert!(ms_args
        .windows(2)
        .any(|w| w == ["--xuid", "2535400000000001"]));

    // Offline auth context
    let off_auth =
        LaunchAuthContext::offline("OfflineSteve", "11111111-2222-3333-4444-555555555555");
    let (_, off_args) = build_jvm_and_game_args_with_auth(
        &doc, p, p, "1.21.4", p, p, "cp.jar", &off_auth, 4096, 512, 1280, 720, "",
    )
    .unwrap();
    assert!(off_args.windows(2).any(|w| w == ["--userType", "legacy"]));
    assert!(off_args.windows(2).any(|w| w == ["--accessToken", "0"]));
    assert!(off_args.windows(2).any(|w| w == ["--xuid", "0"]));
}

#[test]
fn test_avatar_storage_validation_and_persistence() {
    let tmp = TempDir::new().unwrap();
    let storage = CasStorage::new(tmp.path()).unwrap();

    let uuid = "069a79f4-44e9-4726-a5be-fca90e38aaf5";
    storage.store_avatar(uuid, TINY_PNG).unwrap();
    assert_eq!(
        storage.read_avatar(uuid).unwrap().as_deref(),
        Some(TINY_PNG)
    );

    // Path traversal or invalid UUID rejected
    assert!(storage.avatar_path("../evil").is_err());
    assert!(storage.store_avatar("not-hex", TINY_PNG).is_err());

    storage.remove_avatar(uuid);
    assert!(storage.read_avatar(uuid).unwrap().is_none());
}

#[test]
fn test_updater_db_settings_persistence_and_config_contract() {
    use crate::core::updater_config::{
        MIRROR_MODE_AUTO, MIRROR_MODE_CUSTOM, MIRROR_MODE_OFFICIAL, SETTING_UPDATE_AUTO_CHECK,
        SETTING_UPDATE_CHANNEL, SETTING_UPDATE_CUSTOM_FALLBACK, SETTING_UPDATE_CUSTOM_MIRROR_URL,
        SETTING_UPDATE_IGNORED_VERSION, SETTING_UPDATE_MIRROR_MODE, UPDATE_CHANNEL_CI,
        UPDATE_CHANNEL_STABLE,
    };

    let tmp = TempDir::new().unwrap();
    let storage = CasStorage::new(tmp.path()).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();
    let data_dir = storage.data_dir().to_string_lossy().to_string();

    // 1. Safe backward-compatible defaults on a fresh DB
    let cfg = db.get_config(&data_dir).unwrap();
    assert_eq!(cfg.app_version, crate::core::app_config::APP_VERSION);
    assert!(matches!(cfg.install_kind.as_str(), "portable" | "nsis"));
    assert!(cfg.update_auto_check);
    assert_eq!(cfg.update_channel, UPDATE_CHANNEL_STABLE);
    assert_eq!(cfg.build_channel, UPDATE_CHANNEL_STABLE);
    assert_eq!(cfg.update_mirror_mode, MIRROR_MODE_AUTO);
    assert_eq!(cfg.update_custom_mirror_url, None);
    assert!(cfg.update_custom_fallback);
    assert_eq!(cfg.update_ignored_version, None);

    // Verify camelCase JSON contract matches frontend TypeScript types 1:1
    let json_val = serde_json::to_value(&cfg).unwrap();
    assert!(json_val.get("appVersion").is_some());
    assert!(json_val.get("installKind").is_some());
    assert_eq!(json_val["updateAutoCheck"], serde_json::json!(true));
    assert_eq!(json_val["updateChannel"], serde_json::json!("stable"));
    assert_eq!(json_val["buildChannel"], serde_json::json!("stable"));
    assert_eq!(json_val["updateMirrorMode"], serde_json::json!("auto"));
    assert_eq!(json_val["updateCustomMirrorUrl"], serde_json::Value::Null);
    assert_eq!(json_val["updateCustomFallback"], serde_json::json!(true));
    assert_eq!(json_val["updateIgnoredVersion"], serde_json::Value::Null);

    // 2. Persist custom mirror settings atomically and verify roundtrip
    db.set_settings_atomic(&[
        (SETTING_UPDATE_AUTO_CHECK, Some("0")),
        (SETTING_UPDATE_CHANNEL, Some(UPDATE_CHANNEL_CI)),
        (SETTING_UPDATE_MIRROR_MODE, Some(MIRROR_MODE_CUSTOM)),
        (
            SETTING_UPDATE_CUSTOM_MIRROR_URL,
            Some("https://mirror.example.com/{path}"),
        ),
        (SETTING_UPDATE_CUSTOM_FALLBACK, Some("0")),
        (SETTING_UPDATE_IGNORED_VERSION, Some("0.2.0")),
    ])
    .unwrap();

    let cfg2 = db.get_config(&data_dir).unwrap();
    assert!(!cfg2.update_auto_check);
    assert_eq!(cfg2.update_channel, UPDATE_CHANNEL_CI);
    assert_eq!(cfg2.update_mirror_mode, MIRROR_MODE_CUSTOM);
    assert_eq!(
        cfg2.update_custom_mirror_url.as_deref(),
        Some("https://mirror.example.com/{path}")
    );
    assert!(!cfg2.update_custom_fallback);
    assert_eq!(cfg2.update_ignored_version.as_deref(), Some("0.2.0"));

    // 3. Switch to official & clear ignored version
    db.set_settings_atomic(&[
        (SETTING_UPDATE_AUTO_CHECK, Some("1")),
        (SETTING_UPDATE_MIRROR_MODE, Some(MIRROR_MODE_OFFICIAL)),
        (SETTING_UPDATE_IGNORED_VERSION, None),
    ])
    .unwrap();

    let cfg3 = db.get_config(&data_dir).unwrap();
    assert!(cfg3.update_auto_check);
    assert_eq!(cfg3.update_mirror_mode, MIRROR_MODE_OFFICIAL);
    assert_eq!(cfg3.update_ignored_version, None);
}

#[test]
fn test_updater_ipc_models_json_contract() {
    use crate::models::{
        AppUpdateInfo, AppUpdateProgressEvent, ApplyAppUpdateResult, ChangelogItem,
        ChangelogSection, MirrorTestResult, UpdateSettingsInput,
    };

    let info = AppUpdateInfo {
        has_update: true,
        current_version: "0.1.0".into(),
        latest_version: "0.2.0".into(),
        tag: "v0.2.0".into(),
        channel: "stable".into(),
        commit: None,
        pub_date: "2026-12-19T12:00:00Z".into(),
        release_url: "https://github.com/demogest/CraftShelf/releases/tag/v0.2.0".into(),
        notes: "## 更新日志".into(),
        changelog_sections: vec![ChangelogSection {
            kind: "feat".into(),
            title: "新功能".into(),
            items: vec![ChangelogItem {
                scope: Some("updater".into()),
                summary: "自动更新".into(),
                hash: "1234567".into(),
            }],
        }],
        install_kind: "portable".into(),
        asset_filename: "CraftShelf-Portable-v0.2.0-win-x64.zip".into(),
        asset_size: 1024,
        asset_sha256: "a".repeat(64),
        source_label: "内置镜像 (gh-proxy.org)".into(),
        is_ignored: false,
        is_dev_build: true,
        signature_verified: true,
    };
    let v = serde_json::to_value(&info).unwrap();
    for key in [
        "hasUpdate",
        "currentVersion",
        "latestVersion",
        "tag",
        "channel",
        "commit",
        "pubDate",
        "releaseUrl",
        "notes",
        "changelogSections",
        "installKind",
        "assetFilename",
        "assetSize",
        "assetSha256",
        "sourceLabel",
        "isIgnored",
        "isDevBuild",
        "signatureVerified",
    ] {
        assert!(v.get(key).is_some(), "missing camelCase key: {key}");
    }

    let evt = AppUpdateProgressEvent {
        stage: "downloading".into(),
        downloaded_bytes: 512,
        total_bytes: 1024,
        speed_bytes_per_sec: 256,
        source_label: "GitHub 官方直连".into(),
        message: "downloading".into(),
    };
    let ev = serde_json::to_value(&evt).unwrap();
    for key in [
        "stage",
        "downloadedBytes",
        "totalBytes",
        "speedBytesPerSec",
        "sourceLabel",
        "message",
    ] {
        assert!(ev.get(key).is_some(), "missing camelCase key: {key}");
    }

    let test_res = MirrorTestResult {
        ok: true,
        source_label: "GitHub 官方直连".into(),
        latency_ms: 120,
        latest_version: Some("0.2.0".into()),
        error: None,
    };
    let tr = serde_json::to_value(&test_res).unwrap();
    for key in ["ok", "sourceLabel", "latencyMs", "latestVersion", "error"] {
        assert!(tr.get(key).is_some(), "missing camelCase key: {key}");
    }

    let apply_res = ApplyAppUpdateResult {
        started_external_updater: false,
        install_kind: "portable".into(),
        message: "dev".into(),
    };
    let ar = serde_json::to_value(&apply_res).unwrap();
    for key in ["startedExternalUpdater", "installKind", "message"] {
        assert!(ar.get(key).is_some(), "missing camelCase key: {key}");
    }

    let settings: UpdateSettingsInput = serde_json::from_value(serde_json::json!({
        "autoCheck": true,
        "mirrorMode": "custom",
        "customMirrorUrl": "https://mirror.example.com/{path}",
        "customFallback": true
    }))
    .unwrap();
    assert!(settings.auto_check);
    assert_eq!(settings.mirror_mode, "custom");
}

#[test]
fn test_mod_icon_resolution_fallbacks_and_edge_cases() {
    use std::io::Cursor;

    fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    let tmp = TempDir::new().unwrap();

    // 1. XaeroPlus pattern: logoFile = "icon.png" while actual icon lives at assets/<modId>/icon.png
    let xp_jar = create_test_jar(
        tmp.path(),
        "XaeroPlus-2.37.4.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "javafml"
loaderVersion = "[1,)"
[[mods]]
modId = "xaeroplus"
version = "2.37.4"
displayName = "XaeroPlus"
logoFile = "icon.png"
"#,
            ),
            ("assets/xaeroplus/icon.png", TINY_PNG),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&xp_jar).unwrap();
    let parsed = parse_mod_from_file(&xp_jar, h, sz);
    assert!(
        parsed.info.has_icon,
        "XaeroPlus icon should resolve from assets/xaeroplus/icon.png"
    );
    assert_eq!(parsed.icon_bytes.as_deref(), Some(TINY_PNG));

    // 2. Xaero's World Map pattern: broken logoFile = "xaeroworldmap.png", actual icon at assets/<modId>/icon.png
    let xwm_jar = create_test_jar(
        tmp.path(),
        "XaerosWorldMap-1.47.0.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "javafml"
loaderVersion = "[4,)"
[[mods]]
modId = "xaeroworldmap"
version = "1.47.0"
displayName = "Xaero's World Map"
logoFile = "xaeroworldmap.png"
"#,
            ),
            ("assets/xaeroworldmap/icon.png", TINY_PNG),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&xwm_jar).unwrap();
    let parsed = parse_mod_from_file(&xwm_jar, h, sz);
    assert!(
        parsed.info.has_icon,
        "Xaero's World Map icon should fall back to assets/xaeroworldmap/icon.png"
    );
    assert_eq!(parsed.icon_bytes.as_deref(), Some(TINY_PNG));

    // 3. Xaero's Minimap pattern: no logoFile field at all, icon at assets/<modId>/icon.png
    let xmm_jar = create_test_jar(
        tmp.path(),
        "Xaeros_Minimap-26.6.0.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "javafml"
loaderVersion = "[4,)"
[[mods]]
modId = "xaerominimap"
version = "26.6.0"
displayName = "Xaero's Minimap"
"#,
            ),
            ("assets/xaerominimap/icon.png", TINY_PNG),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&xmm_jar).unwrap();
    let parsed = parse_mod_from_file(&xmm_jar, h, sz);
    assert!(
        parsed.info.has_icon,
        "Xaero's Minimap icon should resolve from assets/xaerominimap/icon.png"
    );
    assert_eq!(parsed.icon_bytes.as_deref(), Some(TINY_PNG));

    // 4. NeoForge iconFile + case-insensitive / backslash path normalization
    let icon_field_jar = create_test_jar(
        tmp.path(),
        "neo-iconfile.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "javafml"
loaderVersion = "[4,)"
[[mods]]
modId = "demo_icon"
version = "1.0.0"
displayName = "Demo Icon"
iconFile = "META-INF\\CustomLogo.PNG"
"#,
            ),
            ("meta-inf/customlogo.png", TINY_PNG),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&icon_field_jar).unwrap();
    let parsed = parse_mod_from_file(&icon_field_jar, h, sz);
    assert!(
        parsed.info.has_icon,
        "NeoForge iconFile with different case/slashes should resolve"
    );
    assert_eq!(parsed.icon_bytes.as_deref(), Some(TINY_PNG));

    // 5. Fabric icon map falls back to next valid size when highest-res path is missing
    let fab_jar = create_test_jar(
        tmp.path(),
        "fab-fallback.jar",
        &[
            (
                "fabric.mod.json",
                br#"{"id":"fabdemo","version":"1.0","name":"FabDemo","icon":{"128":"assets/fabdemo/missing.png","64":"assets/fabdemo/icon64.png"}}"#,
            ),
            ("assets/fabdemo/icon64.png", TINY_PNG),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&fab_jar).unwrap();
    let parsed = parse_mod_from_file(&fab_jar, h, sz);
    assert!(
        parsed.info.has_icon,
        "Fabric icon map should fall back to next available size"
    );
    assert_eq!(parsed.icon_bytes.as_deref(), Some(TINY_PNG));

    // 6. Corrupt / non-image file must not be treated as a valid icon
    let bad_jar = create_test_jar(
        tmp.path(),
        "bad-icon.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
[[mods]]
modId = "badicon"
version = "1.0"
displayName = "Bad Icon"
logoFile = "logo.png"
"#,
            ),
            ("logo.png", b"this is plain text not png"),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&bad_jar).unwrap();
    let parsed = parse_mod_from_file(&bad_jar, h, sz);
    assert!(
        !parsed.info.has_icon,
        "Non-image bytes must not set has_icon"
    );
    assert!(parsed.icon_bytes.is_none());

    // 7. Jar-in-Jar primary mod falls back to outer archive assets/<modId>/icon.png
    let inner_bytes = build_zip_bytes(&[(
        "META-INF/neoforge.mods.toml",
        br#"
[[mods]]
modId = "wrappedmod"
version = "1.0.0"
displayName = "Wrapped Mod"
"#,
    )]);
    let jij_meta = r#"{"jars":[{"identifier":{"group":"org.test","artifact":"wrapped"},"path":"META-INF/jarjar/wrapped.jar"}]}"#;
    let outer_jar = create_test_jar(
        tmp.path(),
        "wrapped-outer.jar",
        &[
            ("META-INF/jarjar/metadata.json", jij_meta.as_bytes()),
            ("META-INF/jarjar/wrapped.jar", &inner_bytes),
            ("assets/wrappedmod/icon.png", TINY_PNG),
        ],
    );
    let (h, sz) = CasStorage::hash_file(&outer_jar).unwrap();
    let parsed = parse_mod_from_file(&outer_jar, h, sz);
    assert_eq!(parsed.info.mod_id, "wrappedmod");
    assert!(
        parsed.info.has_icon,
        "Jar-in-Jar primary mod should fall back to outer archive icon"
    );
    assert_eq!(parsed.icon_bytes.as_deref(), Some(TINY_PNG));
}

#[test]
fn test_upgrade_cached_mods_backfills_missing_icons() {
    use crate::core::mod_parser::{upgrade_cached_mods_metadata, MOD_PARSER_VERSION};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let src_dir = tmp.path().join("src");
    fs::create_dir_all(&src_dir).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    let xmm_jar = create_test_jar(
        &src_dir,
        "Xaeros_Minimap-26.6.0.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "javafml"
loaderVersion = "[4,)"
[[mods]]
modId = "xaerominimap"
version = "26.6.0"
displayName = "Xaero's Minimap"
"#,
            ),
            ("assets/xaerominimap/icon.png", TINY_PNG),
        ],
    );
    import_jar_paths(&db, &storage, &[xmm_jar], None, |_| {}).unwrap();

    // Simulate an old cached DB entry from parser version 4 with missing icon
    let mut mod_info = db.get_all_mods().unwrap().into_iter().next().unwrap();
    let hash = mod_info.hash.clone();
    let _ = fs::remove_file(storage.icon_path(&hash).unwrap());
    mod_info.has_icon = false;
    db.with_conn(|conn| {
        conn.execute("UPDATE mods SET has_icon = 0 WHERE hash = ?1", [&hash])?;
        Ok(())
    })
    .unwrap();
    db.set_setting("mod_parser_version", Some("4")).unwrap();

    assert!(!db.get_all_mods().unwrap()[0].has_icon);
    assert!(storage.read_icon(&hash).unwrap().is_none());

    // Startup upgrade should re-parse and backfill the icon
    upgrade_cached_mods_metadata(&db, &storage);

    assert_eq!(
        db.get_setting("mod_parser_version").unwrap().as_deref(),
        Some(MOD_PARSER_VERSION)
    );
    let updated = db.get_all_mods().unwrap().into_iter().next().unwrap();
    assert!(
        updated.has_icon,
        "DB row should have has_icon = true after upgrade"
    );
    assert_eq!(storage.read_icon(&hash).unwrap().as_deref(), Some(TINY_PNG));
}

#[test]
fn test_detect_image_mime_types() {
    use crate::core::mod_parser::detect_image_mime;

    assert_eq!(detect_image_mime(TINY_PNG), Some("image/png"));
    assert_eq!(
        detect_image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]),
        Some("image/jpeg")
    );
    assert_eq!(
        detect_image_mime(b"RIFF\x24\x00\x00\x00WEBP"),
        Some("image/webp")
    );
    assert_eq!(detect_image_mime(b"GIF89a\x01\x00"), Some("image/gif"));
    assert_eq!(detect_image_mime(b"plain text"), None);
    assert_eq!(detect_image_mime(b""), None);
}

fn build_zip_bytes_for_test(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn test_neoforge_toml_provides_and_nested_ffapi_modules() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();

    let inner_base = build_zip_bytes_for_test(&[
        (
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\r\nImplementation-Version: 0.4.42+d1308ded19\r\n\r\n",
        ),
        (
            "META-INF/neoforge.mods.toml",
            br#"
modLoader = "javafml"
loaderVersion = "[1,)"
[[mods]]
modId = "fabric_api_base"
version = "${file.jarVersion}"
displayName = "Forgified Fabric API Base"
provides = ["fabric-api-base"]
"#,
        ),
    ]);
    let jij_meta = r#"{"jars":[{"identifier":{"group":"org.sinytra.forgified-fabric-api","artifact":"fabric-api-base"},"path":"META-INF/jars/fabric-api-base-0.4.42.jar"}]}"#;
    let ffapi_jar = create_test_jar(
        &src,
        "forgified-fabric-api-0.107.0+2.0.25+1.21.1.jar",
        &[
            (
                "META-INF/MANIFEST.MF",
                b"Manifest-Version: 1.0\r\nImplementation-Version: 0.107.0+2.0.25+1.21.1\r\n\r\n",
            ),
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "lowcodefml"
loaderVersion = "[1,)"
[[mods]]
modId = "fabric_api"
version = "${file.jarVersion}"
displayName = "Forgified Fabric API"
provides = ["fabric", "fabric-api"]
"#,
            ),
            ("META-INF/jarjar/metadata.json", jij_meta.as_bytes()),
            ("META-INF/jars/fabric-api-base-0.4.42.jar", &inner_base),
        ],
    );

    let (h, sz) = CasStorage::hash_file(&ffapi_jar).unwrap();
    let parsed = parse_mod_from_file(&ffapi_jar, h, sz);
    assert_eq!(parsed.info.loader, ModLoader::Neoforge);
    assert_eq!(parsed.info.mod_id, "fabric_api");
    let provides: Vec<&str> = parsed
        .info
        .dependencies
        .iter()
        .filter(|d| d.kind == "provides")
        .map(|d| d.mod_id.as_str())
        .collect();
    assert!(
        provides.contains(&"fabric"),
        "expected provides `fabric`, got: {provides:?}"
    );
    assert!(
        provides.contains(&"fabric-api"),
        "expected provides `fabric-api`, got: {provides:?}"
    );
    assert!(
        provides.contains(&"fabric_api_base"),
        "expected provides `fabric_api_base`, got: {provides:?}"
    );
    assert!(
        provides.contains(&"fabric-api-base"),
        "expected provides `fabric-api-base`, got: {provides:?}"
    );
}

#[test]
fn test_multiloader_universal_jar_neoforge_and_fabric_presets() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    // Multi-loader universal jar like worldedit-mod-7.3.8.jar (both fabric.mod.json and neoforge.mods.toml)
    let worldedit_jar = create_test_jar(
        &src,
        "worldedit-mod-7.3.8.jar",
        &[
            (
                "fabric.mod.json",
                br#"{
                  "schemaVersion": 1,
                  "id": "worldedit",
                  "version": "7.3.8",
                  "name": "WorldEdit",
                  "depends": {
                    "fabricloader": ">=0.4.0",
                    "fabric-api-base": "*",
                    "fabric-command-api-v2": "*"
                  }
                }"#,
            ),
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "javafml"
loaderVersion = "[3,)"
[[mods]]
modId = "worldedit"
version = "7.3.8"
displayName = "WorldEdit"
[[dependencies.worldedit]]
modId = "minecraft"
type = "required"
versionRange = "[1.21,1.22)"
[[dependencies.worldedit]]
modId = "neoforge"
type = "required"
versionRange = "[21.0.16-beta,)"
"#,
            ),
        ],
    );

    // Multi-loader jar with outer fabric.mod.json + jarjar NeoForge inner jar like CustomWindowTitle
    let cwt_neo_inner = build_zip_bytes_for_test(&[(
        "META-INF/neoforge.mods.toml",
        br#"
modLoader = "javafml"
loaderVersion = "[4,)"
[[mods]]
modId = "customwindowtitle"
version = "1.4.1"
displayName = "Custom Window Title"
"#,
    )]);
    let cwt_jij = r#"{"jars":[{"identifier":{"group":"com.chylex.customwindowtitle","artifact":"customwindowtitle"},"path":"jars/CustomWindowTitle-NeoForge.jar"}]}"#;
    let cwt_jar = create_test_jar(
        &src,
        "CustomWindowTitle-1.21.4+v1.4.1.jar",
        &[
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"customwindowtitle_multiloader","name":"Custom Window Title (Multiloader)","version":"1.4.1"}"#,
            ),
            ("META-INF/jarjar/metadata.json", cwt_jij.as_bytes()),
            ("jars/CustomWindowTitle-NeoForge.jar", &cwt_neo_inner),
        ],
    );

    let neo_preset = db
        .create_preset(&CreatePresetInput {
            name: "NeoForge Pack".into(),
            description: String::new(),
            mc_version: "1.21.1".into(),
            loader: "neoforge".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();
    let fab_preset = db
        .create_preset(&CreatePresetInput {
            name: "Fabric Pack".into(),
            description: String::new(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();

    import_jar_paths(
        &db,
        &storage,
        &[worldedit_jar.clone(), cwt_jar.clone()],
        Some(&neo_preset.id),
        |_| {},
    )
    .unwrap();
    import_jar_paths(
        &db,
        &storage,
        &[worldedit_jar],
        Some(&fab_preset.id),
        |_| {},
    )
    .unwrap();

    // NeoForge preset: zero loader mismatch, zero missing Fabric deps!
    let neo_mods = db.get_preset_mods(&neo_preset.id).unwrap();
    let neo_issues = analyze_preset("neoforge", &neo_mods);
    assert!(
        neo_issues.is_empty(),
        "universal jars in NeoForge preset should have 0 issues, got: {neo_issues:?}"
    );

    // Fabric preset: zero loader mismatch, AND Fabric-side deps ARE checked!
    let fab_mods = db.get_preset_mods(&fab_preset.id).unwrap();
    let fab_issues = analyze_preset("fabric", &fab_mods);
    assert!(
        fab_issues.iter().all(|i| i.kind != "loader_mismatch"),
        "universal jar should be compatible with Fabric preset, got: {fab_issues:?}"
    );
    assert!(
        fab_issues
            .iter()
            .any(|i| i.kind == "missing_dependency" && i.message.contains("fabric-api-base")),
        "Fabric preset should still check Fabric-side deps of universal jar, got: {fab_issues:?}"
    );
}

#[test]
fn test_neoforge_sinytra_connector_with_ffapi_cloth_config_and_fabric_mods() {
    use crate::core::dep_resolver::{resolve_missing_preset_dependencies, LocalInstallIndex};

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    // 1. Sinytra Connector (jarjar outer wrapping inner connector mod)
    let connector_inner = build_zip_bytes_for_test(&[(
        "META-INF/neoforge.mods.toml",
        br#"
modLoader = "javafml"
loaderVersion = "*"
[[mods]]
modId = "connector"
version = "2.0.0-beta.7+1.21.1"
displayName = "Sinytra Connector"
"#,
    )]);
    let connector_jij = r#"{"jars":[{"identifier":{"group":"org.sinytra","artifact":"connector-mod"},"path":"META-INF/jarjar/org.sinytra.connector-mod.jar"}]}"#;
    let connector_jar = create_test_jar(
        &src,
        "connector-2.0.0-beta.7+1.21.1-full.jar",
        &[
            ("META-INF/jarjar/metadata.json", connector_jij.as_bytes()),
            (
                "META-INF/jarjar/org.sinytra.connector-mod.jar",
                &connector_inner,
            ),
        ],
    );

    // 2. Forgified Fabric API with `provides = ["fabric", "fabric-api"]` and nested `fabric-api-base`
    let ffapi_base = build_zip_bytes_for_test(&[(
        "META-INF/neoforge.mods.toml",
        br#"
modLoader = "javafml"
loaderVersion = "[1,)"
[[mods]]
modId = "fabric_api_base"
version = "0.4.42"
displayName = "Forgified Fabric API Base"
provides = ["fabric-api-base"]
"#,
    )]);
    let ffapi_jij = r#"{"jars":[{"identifier":{"group":"org.sinytra.forgified-fabric-api","artifact":"fabric-api-base"},"path":"META-INF/jars/fabric-api-base.jar"}]}"#;
    let ffapi_jar = create_test_jar(
        &src,
        "forgified-fabric-api-0.107.0+2.0.25+1.21.1.jar",
        &[
            (
                "META-INF/neoforge.mods.toml",
                br#"
modLoader = "lowcodefml"
loaderVersion = "[1,)"
[[mods]]
modId = "fabric_api"
version = "0.107.0"
displayName = "Forgified Fabric API"
provides = ["fabric", "fabric-api"]
"#,
            ),
            ("META-INF/jarjar/metadata.json", ffapi_jij.as_bytes()),
            ("META-INF/jars/fabric-api-base.jar", &ffapi_base),
        ],
    );

    // 3. Cloth Config NeoForge (`modId = "cloth_config"`)
    let cloth_jar = create_test_jar(
        &src,
        "cloth-config-15.0.140-neoforge.jar",
        &[(
            "META-INF/neoforge.mods.toml",
            br#"
modLoader = "javafml"
loaderVersion = "[1,)"
[[mods]]
modId = "cloth_config"
version = "15.0.140"
displayName = "Cloth Config v15 API"
"#,
        )],
    );

    // 4. Fabric mods running via Sinytra Connector
    let tcd_jar = create_test_jar(
        &src,
        "tcdcommons-3.12.5+fabric-1.21.jar",
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"tcdcommons","version":"3.12.5","name":"TCD Commons API","depends":{"fabric-api":"*"}}"#,
        )],
    );
    let betterstats_jar = create_test_jar(
        &src,
        "betterstats-3.13.8+fabric-1.21.jar",
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"betterstats","version":"3.13.8","name":"Better Statistics Screen","depends":{"fabric-api":"*","tcdcommons":">=3.12.2"}}"#,
        )],
    );
    let bubbles_jar = create_test_jar(
        &src,
        "make_bubbles_pop-0.3.0-fabric.jar",
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"make_bubbles_pop","version":"0.3.0","name":"Make Bubbles Pop","depends":{"fabric":"*"}}"#,
        )],
    );
    let status_bars_jar = create_test_jar(
        &src,
        "status-effect-bars-1.0.6.jar",
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"status-effect-bars","version":"1.0.6","name":"Status Effect Bars","depends":{"cloth-config2":"*"}}"#,
        )],
    );

    let preset = db
        .create_preset(&CreatePresetInput {
            name: "NeoForge Connector Pack".into(),
            description: String::new(),
            mc_version: "1.21.1".into(),
            loader: "neoforge".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();

    import_jar_paths(
        &db,
        &storage,
        &[
            connector_jar,
            ffapi_jar,
            cloth_jar,
            tcd_jar,
            betterstats_jar,
            bubbles_jar.clone(),
            status_bars_jar,
        ],
        Some(&preset.id),
        |_| {},
    )
    .unwrap();

    let mods = db.get_preset_mods(&preset.id).unwrap();
    let issues = analyze_preset("neoforge", &mods);
    assert!(
        issues.is_empty(),
        "NeoForge + Sinytra Connector + FFAPI pack should have 0 issues, got: {issues:?}"
    );

    let index =
        LocalInstallIndex::try_build(&db, "preset", Some(&preset.id), None, Some("neoforge"))
            .unwrap();
    for expected in [
        "fabric",
        "fabric-api",
        "fabric-api-base",
        "tcdcommons",
        "cloth-config2",
    ] {
        assert!(
            index.has_id(expected),
            "LocalInstallIndex should recognize `{expected}` as satisfied"
        );
    }

    let plan =
        tauri::async_runtime::block_on(resolve_missing_preset_dependencies(&db, &preset.id, None))
            .unwrap();
    assert!(
        plan.items.is_empty(),
        "resolve_missing_preset_dependencies should report 0 pending items, got: {:?}",
        plan.items
    );

    // Non-connector NeoForge preset with a mistaken Fabric-only mod should report loader_mismatch,
    // NOT bogus `missing_dependency` for `fabric`!
    let plain_neo = db
        .create_preset(&CreatePresetInput {
            name: "Plain NeoForge".into(),
            description: String::new(),
            mc_version: "1.21.1".into(),
            loader: "neoforge".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();
    import_jar_paths(&db, &storage, &[bubbles_jar], Some(&plain_neo.id), |_| {}).unwrap();
    let plain_mods = db.get_preset_mods(&plain_neo.id).unwrap();
    let plain_issues = analyze_preset("neoforge", &plain_mods);
    assert!(
        plain_issues.iter().any(|i| i.kind == "loader_mismatch"),
        "non-connector NeoForge preset should warn loader_mismatch for Fabric mod"
    );
    assert!(
        plain_issues.iter().all(|i| i.kind != "missing_dependency"),
        "non-connector NeoForge preset should not report bogus missing_dependency for incompatible Fabric mod: {plain_issues:?}"
    );
}

#[test]
fn test_forge_maven_soft_version_and_multi_range_dependency_checks() {
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();

    let storage = CasStorage::new(&data_dir).unwrap();
    let db = Database::open(&storage.db_path()).unwrap();

    // 1. Real-world repro: Egg's Zombies declares bare `versionRange="4.8.2"` in mods.toml
    // (Maven soft requirement -> matches any version, including geckolib 4.8.6).
    let geckolib_jar = create_test_jar(
        &src,
        "geckolib-forge-1.20.1-4.8.6.jar",
        &[(
            "META-INF/mods.toml",
            br#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="geckolib"
version="4.8.6"
displayName="GeckoLib 4"
[[dependencies.geckolib]]
modId="forge"
mandatory=true
versionRange="[47.1,)"
"#,
        )],
    );
    let eggs_zombies_jar = create_test_jar(
        &src,
        "EggsZombies-1.20.1-1.0.jar",
        &[(
            "META-INF/mods.toml",
            br#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="eggszombies"
version="1.0"
displayName="Egg's Zombies"
[[dependencies.eggszombies]]
modId="forge"
mandatory=true
versionRange="[47,)"
[[dependencies.eggszombies]]
modId="geckolib"
mandatory=true
versionRange="4.8.2"
"#,
        )],
    );
    // 2. Hard exact Maven range `[4.8.2]` must still report version_conflict against 4.8.6.
    let exact_req_jar = create_test_jar(
        &src,
        "ExactGeckoUser-1.20.1-1.0.jar",
        &[(
            "META-INF/mods.toml",
            br#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="exactgeckouser"
version="1.0"
displayName="Exact Gecko User"
[[dependencies.exactgeckouser]]
modId="geckolib"
mandatory=true
versionRange="[4.8.2]"
"#,
        )],
    );
    // 3. Multi-interval Maven range `(,4.8.0],[4.8.5,)` should match 4.8.6, while `(,4.8.0],[4.9.0,)` conflicts.
    let multi_ok_jar = create_test_jar(
        &src,
        "MultiOk-1.20.1-1.0.jar",
        &[(
            "META-INF/mods.toml",
            br#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="multiok"
version="1.0"
displayName="Multi Ok"
[[dependencies.multiok]]
modId="geckolib"
mandatory=true
versionRange="(,4.8.0],[4.8.5,)"
"#,
        )],
    );
    let multi_bad_jar = create_test_jar(
        &src,
        "MultiBad-1.20.1-1.0.jar",
        &[(
            "META-INF/mods.toml",
            br#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="multibad"
version="1.0"
displayName="Multi Bad"
[[dependencies.multibad]]
modId="geckolib"
mandatory=true
versionRange="(,4.8.0],[4.9.0,)"
"#,
        )],
    );

    let forge_preset = db
        .create_preset(&CreatePresetInput {
            name: "Forge Soft Req".into(),
            description: String::new(),
            mc_version: "1.20.1".into(),
            loader: "forge".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();
    import_jar_paths(
        &db,
        &storage,
        &[geckolib_jar, eggs_zombies_jar, multi_ok_jar],
        Some(&forge_preset.id),
        |_| {},
    )
    .unwrap();
    let mods = db.get_preset_mods(&forge_preset.id).unwrap();
    let issues = analyze_preset("forge", &mods);
    assert!(
        issues.is_empty(),
        "Forge bare versionRange (Maven soft requirement) and matching multi-interval range should not conflict, got: {issues:?}"
    );

    // Adding hard-exact `[4.8.2]` and mismatched multi-interval `(,4.8.0],[4.9.0,)` should conflict.
    import_jar_paths(
        &db,
        &storage,
        &[exact_req_jar, multi_bad_jar],
        Some(&forge_preset.id),
        |_| {},
    )
    .unwrap();
    let strict_mods = db.get_preset_mods(&forge_preset.id).unwrap();
    let strict_issues = analyze_preset("forge", &strict_mods);
    assert!(
        strict_issues
            .iter()
            .any(|i| i.kind == "version_conflict" && i.message.contains("Exact Gecko User")),
        "Maven bracketed [4.8.2] must still report version_conflict, got: {strict_issues:?}"
    );
    assert!(
        strict_issues
            .iter()
            .any(|i| i.kind == "version_conflict" && i.message.contains("Multi Bad")),
        "Maven multi-interval (,4.8.0],[4.9.0,) must report version_conflict for 4.8.6, got: {strict_issues:?}"
    );

    // 4. Fabric bare version `4.8.2` must REMAIN an exact match requirement (conflict against 4.8.6).
    let fab_gecko = create_test_jar(
        &src,
        "geckolib-fabric-1.20.1-4.8.6.jar",
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"geckolib","version":"4.8.6","name":"GeckoLib 4"}"#,
        )],
    );
    let fab_dep = create_test_jar(
        &src,
        "fab-exact-dep-1.0.jar",
        &[(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"fabexact","version":"1.0","name":"Fab Exact","depends":{"geckolib":"4.8.2"}}"#,
        )],
    );
    let fab_preset = db
        .create_preset(&CreatePresetInput {
            name: "Fabric Exact".into(),
            description: String::new(),
            mc_version: "1.20.1".into(),
            loader: "fabric".into(),
            accent_color: "#10B981".into(),
        })
        .unwrap();
    import_jar_paths(
        &db,
        &storage,
        &[fab_gecko, fab_dep],
        Some(&fab_preset.id),
        |_| {},
    )
    .unwrap();
    let fab_mods = db.get_preset_mods(&fab_preset.id).unwrap();
    let fab_issues = analyze_preset("fabric", &fab_mods);
    assert!(
        fab_issues
            .iter()
            .any(|i| i.kind == "version_conflict" && i.message.contains("Fab Exact")),
        "Fabric bare version must remain exact match and report version_conflict, got: {fab_issues:?}"
    );
}
