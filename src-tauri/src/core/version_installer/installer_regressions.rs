use super::archive::{
    extract_forge_installer_into_version, MAX_INSTALLER_ENTRY_BYTES, MAX_INSTALLER_ZIP_ENTRIES,
};
use super::catalog::{merge_addon_catalog_results, sort_optifine_items};
use super::installer_download::{
    build_installer_client, build_installer_redirect_policy,
    format_official_installer_fallback_error, official_maven_url, InstallerVerification,
    MAX_INSTALLER_REDIRECTS,
};
use super::loaders::split_optifine_version;
use super::mirror::{catalog_client, BMCLAPI_BASE};
use super::transfers::source_host_label;
use super::verify::{file_sha1, file_sha256};
use super::*;
use crate::core::download_scheduler::{
    DownloadPolicy, DownloadRequest, DownloadScheduler, ProxyMode,
};
use crate::core::game_launcher::maven_name_to_rel_path;
use crate::error::{AppError, AppResult};
use crate::models::{AttachAddonRequest, RemoteAddonOption};
use reqwest::Client;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn scheduled_download_validates_hashes_archive_and_limit_before_publication() -> AppResult<()> {
    let root = tempfile::tempdir()?;
    let source = root.path().join("source.jar");
    build_test_zip(&source, &[("manifest", b"data")])?;
    let dest = root.path().join("client.jar");
    let bytes = fs::read(&source)?;
    let valid =
        json!({"sha1":file_sha1(&source)?,"sha256":file_sha256(&source)?,"size":bytes.len()});
    let mut bad = valid.clone();
    bad["sha1"] = json!("0".repeat(40));
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/client.jar", listener.local_addr()?);
    let worker = std::thread::spawn(move || {
        for body in [
            bytes.as_slice(),
            bytes.as_slice(),
            b"invalid archive",
            bytes.as_slice(),
        ] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 2048];
            assert!(socket.read(&mut request).unwrap() > 0);
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            let _ = socket.write_all(body);
        }
    });
    let scheduler = Arc::new(
        DownloadScheduler::new(DownloadPolicy {
            max_retries: 0,
            proxy_mode: ProxyMode::Direct,
            ..Default::default()
        })
        .with_allow_http_loopback(true),
    );
    let client = scheduler.build_client("test")?;
    let ctx = DownloadContext::standalone(scheduler.clone(), Arc::default());
    tauri::async_runtime::block_on(async {
        for (meta, ok) in [(valid, true), (bad, false), (Value::Null, false)] {
            let result = download(
                &ctx,
                &client,
                std::slice::from_ref(&url),
                &dest,
                &meta,
                "",
                "",
                &|_| {},
                None,
            )
            .await;
            assert_eq!(result.is_ok(), ok, "{result:?}");
            assert_eq!(fs::read(&dest)?, fs::read(&source)?);
        }
        let request = DownloadRequest {
            id: "limited".into(),
            url,
            dest_path: root.path().join("limited"),
            ..Default::default()
        };
        assert!(matches!(
            ctx.transfer(&client, request, Some(2), None).await,
            Err(AppError::InvalidInput(_))
        ));
        assert!(!ctx.cancel.load(Ordering::Acquire));
        assert!(!root.path().join("limited").exists());
        Ok::<(), AppError>(())
    })?;
    worker.join().unwrap();
    assert_eq!(scheduler.peak_active_count(), 1);
    assert_eq!(scheduler.active_count(), 0);
    Ok(())
}

#[test]
fn installer_mirror_requires_official_digest() -> AppResult<()> {
    for kind in ["forge", "neoforge"] {
        let only = InstallerVerification::OfficialSourceStructureOnly;
        let official = official_installer_url(kind, "1.21.1", "21.1.72");
        for preferred in ["official", "bmclapi"] {
            assert_eq!(
                only.sources(kind, "1.21.1", "21.1.72", preferred)?,
                vec![official.clone()]
            );
        }
        for checksum in [
            InstallerChecksum::Sha1("a".repeat(40)),
            InstallerChecksum::Sha256("b".repeat(64)),
        ] {
            let urls = InstallerVerification::OfficialDigest(checksum)
                .sources(kind, "1.21.1", "21.1.72", "bmclapi")?;
            assert!(urls[0].starts_with(BMCLAPI_BASE));
            assert_eq!(urls[1], official);
        }
        assert!(official_maven_url(&validate_installer_url(&official)?));
    }
    for url in [
        BMCLAPI_BASE,
        "https://edge.example.org/",
        "https://maven.minecraftforge.net:8443/",
        "https://maven.neoforged.net.evil.example/",
    ] {
        assert!(!official_maven_url(&reqwest::Url::parse(url).unwrap()));
    }
    Ok(())
}

#[test]
fn cancelled_metadata_fetch_skips_all_mirrors() -> AppResult<()> {
    let root = tempfile::tempdir()?;
    let ctx = DownloadContext::standalone(
        Arc::new(DownloadScheduler::new(Default::default())),
        Arc::new(AtomicBool::new(true)),
    );
    let client = catalog_client(Some(&ctx.scheduler))?;
    let result = tauri::async_runtime::block_on(fetch_json_cancellable(
        &client,
        &["invalid-url".into()],
        Some((&ctx, root.path())),
    ));
    assert!(matches!(result, Err(AppError::Cancelled(_))));
    Ok(())
}

#[test]
fn cancelled_version_commit_discards_staged_files() -> AppResult<()> {
    let versions = tempfile::tempdir()?;
    let stage = StagingDir::create(versions.path())?;
    let target = versions.path().join("v");
    fs::write(stage.0.join("v.jar"), b"client")?;
    fs::write(stage.0.join("v.json"), b"{}")?;
    let result = stage.commit(&target, Some(&AtomicBool::new(true)));
    assert!(matches!(result, Err(AppError::Cancelled(_))));
    assert_eq!(fs::read_dir(versions.path())?.count(), 0);
    Ok(())
}

#[test]
fn cancelled_addon_preserves_current_json_and_existing_backup() -> AppResult<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("versions/v");
    fs::create_dir_all(&dir)?;
    let original = br#"{ "id": "1.20.1", "mainClass": "net.minecraft.client.main.Main" }"#;
    fs::write(dir.join("v.json"), original)?;
    fs::write(dir.join("v.orig.json"), b"older")?;
    let jar = root.path().join("OptiFine_test.jar");
    build_test_zip(&jar, &[("test", b"data")])?;
    let req = AttachAddonRequest {
        root_path: root.path().to_string_lossy().into_owned(),
        version_id: "v".into(),
        addon_kind: "optifine".into(),
        addon_version: Some("HD_U_I5".into()),
        install_mode: Some("mod_jar".into()),
        local_installer_path: Some(jar.to_string_lossy().into_owned()),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let ctx = DownloadContext::standalone(
        Arc::new(DownloadScheduler::new(DownloadPolicy::default())),
        cancel.clone(),
    );
    let result =
        tauri::async_runtime::block_on(attach_addon_cancellable(&req, "official", &ctx, |event| {
            if event.stage.as_deref() == Some("commit") {
                assert!(root.path().join("mods/OptiFine_test.jar").is_file());
                cancel.store(true, Ordering::Release);
            }
        }));
    assert!(matches!(result, Err(AppError::Cancelled(_))), "{result:?}");
    assert_eq!(fs::read(dir.join("v.json"))?, original);
    assert_eq!(fs::read(dir.join("v.orig.json"))?, b"older");
    assert_eq!(fs::read_dir(&dir)?.count(), 2);
    assert_eq!(fs::read_dir(root.path().join("mods"))?.count(), 0);
    assert!(jar.exists());
    Ok(())
}

#[test]
fn upgrade_preserves_option_value_pairs() {
    let mut doc = json!({"arguments":{"game":["--username","Alex"],"jvm":["-Xss1M"]}});
    for version in ["1", "2", "2"] {
        let profile = json!({"libraries":[{"name":format!("net.neoforged:neoforge:{version}")},{"name":format!("a:helper:{version}")}],
            "arguments":{"jvm":["--add-opens","a/b=x","--add-opens","c/d=x","--add-exports","a/b=x"],
                "game":["--launchTarget","client","--fml.neoForgeVersion",version]}});
        merge_loader_profile_into_version(&mut doc, "1.21.1", "neoforge", version, &profile);
    }
    assert_eq!(
        doc["arguments"]["jvm"],
        json!([
            "-Xss1M",
            "--add-opens",
            "a/b=x",
            "--add-opens",
            "c/d=x",
            "--add-exports",
            "a/b=x"
        ])
    );
    assert_eq!(
        doc["libraries"],
        json!([{"name":"net.neoforged:neoforge:2"},{"name":"a:helper:2"}])
    );
    assert!(remove_addon_from_version_doc(&mut doc, "neoforge"));
    assert_eq!(doc["arguments"]["game"], json!(["--username", "Alex"]));
    assert_eq!(doc["arguments"]["jvm"], json!(["-Xss1M"]));
}

#[test]
fn checks_hash_size_and_utf8() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("asset");
    fs::write(&path, b"abc")?;
    let expected = json!({"size":3,"sha1":"a9993e364706816aba3e25717850c26c9cd0d89d"});
    assert!(verified(&path, &expected)?);
    fs::write(&path, b"abd")?;
    assert!(!verified(&path, &expected)?);
    assert!(!valid_hash(&format!("中{}", "0".repeat(37))));
    fs::write(
        &path,
        b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
    )?;
    assert_eq!(
        file_sha1(&path)?,
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );
    Ok(())
}

#[test]
fn legacy_forge_extracts_install_path() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("installer.jar");
    let mut zip = zip::ZipWriter::new(File::create(&path)?);
    let options = zip::write::SimpleFileOptions::default();
    let coord = "net.minecraftforge:forge:1.12.2-14.23.5.2860";
    zip.add_directory("maven/", options)?;
    zip.start_file("install_profile.json", options)?;
    serde_json::to_writer(
        &mut zip,
        &json!({"install":{"path":coord,"filePath":"universal.jar"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":coord}]}}),
    )?;
    zip.start_file("universal.jar", options)?;
    zip.write_all(b"legacy")?;
    zip.finish()?;
    let mut doc = json!({});
    assert_eq!(
        extract_forge_installer_into_version(&path, dir.path(), &mut doc, "1.12.2", "forge")?,
        "14.23.5.2860"
    );
    assert_eq!(
        fs::read(
            dir.path()
                .join("libraries")
                .join(maven_name_to_rel_path(coord).unwrap().0)
        )?,
        b"legacy"
    );
    Ok(())
}
#[test]
fn uninstall_preserves_shared_jars_and_forge() -> AppResult<()> {
    let root = tempfile::tempdir()?;
    let version = root.path().join("versions/v");
    let mods = root.path().join("mods");
    fs::create_dir_all(&version)?;
    fs::create_dir_all(&mods)?;
    fs::write(mods.join("OptiFine_owned.jar"), b"mine")?;
    fs::write(mods.join("OptiFine_other.jar"), b"other")?;
    let file = version.join("v.json");
    write_version_json(
        &file,
        &json!({"mainClass":"net.minecraft.launchwrapper.Launch","patches":[{"id":"forge"},{"id":"optifine","fileName":"OptiFine_owned.jar","isolated":false}]}),
    )?;
    remove_addon_from_version(root.path(), "v", "optifine")?;
    assert!(!mods.join("OptiFine_owned.jar").exists());
    assert!(mods.join("OptiFine_other.jar").exists());
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(file)?)?["mainClass"],
        "net.minecraft.launchwrapper.Launch"
    );
    Ok(())
}

#[test]
fn optifine_preview_split_and_descending_sort_order() -> AppResult<()> {
    assert_eq!(split_optifine_version("HD_U_J1_pre9")?, ("HD_U_J1", "pre9"));
    assert_eq!(split_optifine_version("HD_U_J1")?, ("HD_U", "J1"));
    assert_eq!(split_optifine_version("HD_U_J1/pre9")?, ("HD_U_J1", "pre9"));
    assert_eq!(split_optifine_version("HD_U_I6")?, ("HD_U", "I6"));
    assert_eq!(
        split_optifine_version("HD_U_G9_PRE32")?,
        ("HD_U_G9", "PRE32")
    );

    let mut list = vec![
        json!({"type": "HD_U_J1", "patch": "pre9"}),
        json!({"type": "HD_U_J1", "patch": "pre10"}),
        json!({"type": "HD_U_J1", "patch": "pre15"}),
        json!({"type": "HD_U", "patch": "J1"}),
        json!({"type": "HD_U", "patch": "I6"}),
        json!({"type": "HD_U", "patch": "J2"}),
    ];
    sort_optifine_items(&mut list);
    let ordered: Vec<String> = list
        .iter()
        .map(|v| {
            format!(
                "{}/{}",
                v["type"].as_str().unwrap(),
                v["patch"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        ordered,
        vec![
            "HD_U/J2",
            "HD_U/J1",
            "HD_U_J1/pre15",
            "HD_U_J1/pre10",
            "HD_U_J1/pre9",
            "HD_U/I6",
        ]
    );
    Ok(())
}

fn build_test_zip(path: &Path, entries: &[(&str, &[u8])]) -> AppResult<()> {
    let mut zip = zip::ZipWriter::new(File::create(path)?);
    let options = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        zip.start_file(*name, options)?;
        zip.write_all(data)?;
    }
    zip.finish()?;
    Ok(())
}

#[test]
fn installer_url_whitelist_enforcement() {
    assert!(validate_installer_url(
        "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.72/neoforge-21.1.72-installer.jar"
    )
    .is_ok());
    assert!(validate_installer_url(
        "https://maven.minecraftforge.net/net/minecraftforge/forge/1.20.1-47.3.0/forge-1.20.1-47.3.0-installer.jar"
    )
    .is_ok());
    assert!(validate_installer_url(
        "https://bmclapi2.bangbang93.com/neoforge/version/21.1.72/download/installer.jar"
    )
    .is_ok());
    assert!(validate_installer_url(
        "https://files.minecraftforge.net/maven/net/minecraftforge/forge/test.jar"
    )
    .is_ok());

    // Reject HTTP, untrusted domains, credentials, custom ports, and backslashes
    assert!(validate_installer_url("http://maven.neoforged.net/installer.jar").is_err());
    assert!(validate_installer_url("https://evil.example.com/installer.jar").is_err());
    assert!(validate_installer_url("https://user:pass@maven.neoforged.net/a.jar").is_err());
    assert!(validate_installer_url("https://maven.neoforged.net:8443/a.jar").is_err());
    assert!(validate_installer_url("https://maven.neoforged.net/a\\b.jar").is_err());

    // Post-redirect final URLs allow HTTPS OpenBMCLAPI edge nodes, reject HTTP downgrade & credentials
    let edge_https = reqwest::Url::parse("https://edge-01.openbmclapi.example/file.jar").unwrap();
    let edge_http = reqwest::Url::parse("http://edge-01.openbmclapi.example/file.jar").unwrap();
    let edge_creds =
        reqwest::Url::parse("https://user:pass@edge-01.openbmclapi.example/file.jar").unwrap();
    assert!(validate_installer_final_url(&edge_https).is_ok());
    assert!(validate_installer_final_url(&edge_http).is_err());
    assert!(validate_installer_final_url(&edge_creds).is_err());
}

#[test]
fn downloaded_installer_zip_and_manifest_validation() -> AppResult<()> {
    let dir = tempfile::tempdir()?;

    // 1. Valid modern NeoForge installer
    let modern = dir.path().join("modern.jar");
    build_test_zip(
        &modern,
        &[
            (
                "install_profile.json",
                br#"{"spec":1,"processors":[],"json":"/version.json"}"#,
            ),
            (
                "version.json",
                br#"{"id":"neoforge-21.1.72","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
            ),
        ],
    )?;
    assert!(validate_downloaded_installer(&modern).is_ok());
    assert!(verified(&modern, &json!({"installer": true}))?);
    assert!(verified_cached(&modern, &json!({"installer": true}))?);

    // 2. Valid legacy Forge installer
    let legacy = dir.path().join("legacy.jar");
    build_test_zip(
        &legacy,
        &[
            (
                "install_profile.json",
                br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":"universal.jar"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
            ),
            ("universal.jar", b"jar-bytes"),
        ],
    )?;
    assert!(validate_downloaded_installer(&legacy).is_ok());

    // 3. Non-ZIP file rejected
    let not_zip = dir.path().join("not_zip.jar");
    fs::write(&not_zip, b"not a zip archive")?;
    assert!(validate_downloaded_installer(&not_zip).is_err());

    // 4. Missing install_profile.json rejected
    let no_ip = dir.path().join("no_ip.jar");
    build_test_zip(
        &no_ip,
        &[(
            "version.json",
            br#"{"mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"a:b:1"}]}"#,
        )],
    )?;
    assert!(validate_downloaded_installer(&no_ip).is_err());

    // 5. Missing mainClass rejected
    let no_main = dir.path().join("no_main.jar");
    build_test_zip(
        &no_main,
        &[
            ("install_profile.json", br#"{"processors":[]}"#),
            ("version.json", br#"{"libraries":[{"name":"a:b:1"}]}"#),
        ],
    )?;
    assert!(validate_downloaded_installer(&no_main).is_err());

    // 6. Invalid mainClass rejected (spaces, leading/trailing whitespace, digit-leading segment)
    for bad_mc in [
        br#"{"mainClass":"bad class name","libraries":[{"name":"a:b:1"}]}"#.as_slice(),
        br#"{"mainClass":" net.minecraft.client.main.Main\n","libraries":[{"name":"a:b:1"}]}"#
            .as_slice(),
        br#"{"mainClass":"123.Invalid","libraries":[{"name":"a:b:1"}]}"#.as_slice(),
    ] {
        let bad_main = dir.path().join("bad_main.jar");
        build_test_zip(
            &bad_main,
            &[
                ("install_profile.json", br#"{"processors":[]}"#),
                ("version.json", bad_mc),
            ],
        )?;
        assert!(validate_downloaded_installer(&bad_main).is_err());
    }

    // 7. Zip-slip entry rejected
    let slip = dir.path().join("slip.jar");
    build_test_zip(
        &slip,
        &[
            ("install_profile.json", br#"{"processors":[]}"#),
            (
                "version.json",
                br#"{"mainClass":"net.minecraft.client.main.Main","libraries":[{"name":"a:b:1"}]}"#,
            ),
            ("../evil.jar", b"evil"),
        ],
    )?;
    assert!(validate_downloaded_installer(&slip).is_err());

    // 8. Missing referenced install.filePath rejected
    let missing_fp = dir.path().join("missing_fp.jar");
    build_test_zip(
        &missing_fp,
        &[(
            "install_profile.json",
            br#"{"install":{"filePath":"universal.jar"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"a:b:1"}]}}"#,
        )],
    )?;
    assert!(validate_downloaded_installer(&missing_fp).is_err());

    // 9. Unsafe ip["json"] path rejected
    let bad_json_path = dir.path().join("bad_json_path.jar");
    build_test_zip(
        &bad_json_path,
        &[
            (
                "install_profile.json",
                br#"{"processors":[],"json":"../evil.json"}"#,
            ),
            (
                "version.json",
                br#"{"mainClass":"a.B","libraries":[{"name":"a:b:1"}]}"#,
            ),
        ],
    )?;
    assert!(validate_downloaded_installer(&bad_json_path).is_err());

    Ok(())
}

#[test]
fn verified_cached_strict_hash_mode() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("lib.jar");
    fs::write(&path, b"abc")?;
    let valid_meta = json!({"size": 3, "sha1": "a9993e364706816aba3e25717850c26c9cd0d89d"});
    let strict_meta = json!({
        "size": 3,
        "sha1": "a9993e364706816aba3e25717850c26c9cd0d89d",
        "strictHash": true
    });

    // Valid content passes both fast and strict modes
    assert!(verified_cached_with_options(&path, &valid_meta, false)?);
    assert!(verified_cached_with_options(&path, &valid_meta, true)?);
    assert!(verified_cached(&path, &strict_meta)?);

    // Same length, corrupted bytes: fast check accepts, strict check rejects
    fs::write(&path, b"xyz")?;
    assert!(verified_cached_with_options(&path, &valid_meta, false)?);
    assert!(verified_cached(&path, &valid_meta)?);
    assert!(!verified_cached_with_options(&path, &valid_meta, true)?);
    assert!(!verified_cached(&path, &strict_meta)?);

    Ok(())
}

#[test]
fn installer_redirect_policy_enforces_https_creds_and_hop_limit() -> AppResult<()> {
    let https_url =
        reqwest::Url::parse("https://edge-01.openbmclapi.example/installer.jar").unwrap();
    let http_url = reqwest::Url::parse("http://edge-01.openbmclapi.example/installer.jar").unwrap();
    let ftp_url = reqwest::Url::parse("ftp://edge-01.openbmclapi.example/installer.jar").unwrap();
    let creds_url =
        reqwest::Url::parse("https://user:pass@edge-01.openbmclapi.example/installer.jar").unwrap();

    // Up to MAX_INSTALLER_REDIRECTS HTTPS hops are allowed
    for hop in 1..=MAX_INSTALLER_REDIRECTS {
        assert!(installer_redirect_action(&https_url, hop).is_ok());
    }
    // Exceeding MAX_INSTALLER_REDIRECTS is rejected
    assert!(installer_redirect_action(&https_url, MAX_INSTALLER_REDIRECTS + 1).is_err());

    // Any HTTP/non-HTTPS hop or URL credentials are rejected immediately (prevents HTTPS -> HTTP -> HTTPS)
    assert!(installer_redirect_action(&http_url, 1).is_err());
    assert!(installer_redirect_action(&ftp_url, 1).is_err());
    assert!(installer_redirect_action(&creds_url, 1).is_err());

    // Building dedicated installer client succeeds
    let _client = build_installer_client(&DownloadPolicy::default(), true)?;

    // Real reqwest redirect policy test against a local loopback listener:
    // verify non-HTTPS hop, credentialed hop, and hop limit abort before contacting target.
    let spawn_redirect_server = |locations: Vec<String>| {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_c = hits.clone();
        std::thread::spawn(move || {
            for _ in 0..locations.len() + 2 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let idx = hits_c.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                if let Some(loc) = locations.get(idx) {
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp.as_bytes());
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                }
            }
        });
        (port, hits)
    };

    let policy_client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .redirect(build_installer_redirect_policy(false))
        .build()
        .map_err(|e| AppError::Other(e.to_string()))?;

    // Hop 1 redirects to HTTP (simulates HTTPS -> HTTP -> HTTPS downgrade attempt)
    let (downgrade_port, downgrade_hits) =
        spawn_redirect_server(vec!["http://127.0.0.1:1/downgraded".to_string()]);
    // Hop 1 redirects to HTTPS URL containing embedded credentials
    let (cred_port, cred_hits) =
        spawn_redirect_server(vec!["https://user:pass@127.0.0.1:1/cred".to_string()]);

    tauri::async_runtime::block_on(async {
        let err_chain = |e: &reqwest::Error| {
            let mut parts = vec![e.to_string()];
            let mut cur = std::error::Error::source(e);
            while let Some(src) = cur {
                parts.push(src.to_string());
                cur = src.source();
            }
            parts.join(" | ")
        };

        let err = policy_client
            .get(format!("http://127.0.0.1:{downgrade_port}/start"))
            .send()
            .await
            .unwrap_err();
        assert!(err.is_redirect());
        let detail = err_chain(&err);
        assert!(detail.contains("非 HTTPS"), "unexpected err: {detail}");
        assert_eq!(downgrade_hits.load(Ordering::SeqCst), 1);

        let err = policy_client
            .get(format!("http://127.0.0.1:{cred_port}/start"))
            .send()
            .await
            .unwrap_err();
        assert!(err.is_redirect());
        let detail = err_chain(&err);
        assert!(detail.contains("凭据"), "unexpected err: {detail}");
        assert_eq!(cred_hits.load(Ordering::SeqCst), 1);
    });

    Ok(())
}

#[test]
fn installer_zip_bomb_limits_target_matching_and_checksums() -> AppResult<()> {
    let dir = tempfile::tempdir()?;

    // 1. Legacy installer with missing or empty install.filePath is rejected
    let legacy_missing_fp = dir.path().join("legacy_missing_fp.jar");
    build_test_zip(
        &legacy_missing_fp,
        &[(
            "install_profile.json",
            br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
        )],
    )?;
    assert!(validate_downloaded_installer(&legacy_missing_fp).is_err());

    let legacy_empty_fp = dir.path().join("legacy_empty_fp.jar");
    build_test_zip(
        &legacy_empty_fp,
        &[(
            "install_profile.json",
            br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":"   "},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
        )],
    )?;
    assert!(validate_downloaded_installer(&legacy_empty_fp).is_err());

    // 2. Entry count exceeding MAX_INSTALLER_ZIP_ENTRIES is rejected
    let many_entries = dir.path().join("many_entries.jar");
    {
        let mut zip = zip::ZipWriter::new(File::create(&many_entries)?);
        let options = zip::write::SimpleFileOptions::default();
        for i in 0..=MAX_INSTALLER_ZIP_ENTRIES {
            zip.start_file(format!("e/{i}"), options)?;
        }
        zip.finish()?;
    }
    assert!(validate_downloaded_installer(&many_entries).is_err());

    // 3. Target MC version, loader type, and version matching
    let neo_jar = dir.path().join("neo.jar");
    build_test_zip(
        &neo_jar,
        &[
            (
                "install_profile.json",
                br#"{"spec":1,"minecraft":"1.21.1","processors":[],"json":"/version.json"}"#,
            ),
            (
                "version.json",
                br#"{"id":"neoforge-21.1.72","inheritsFrom":"1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
            ),
        ],
    )?;
    let (ip, profile) = validate_downloaded_installer(&neo_jar)?;
    assert_eq!(
        validate_installer_matches_target(&ip, &profile, "neoforge", "1.21.1", Some("21.1.72"))?,
        "21.1.72"
    );
    // Wrong MC version
    assert!(validate_installer_matches_target(
        &ip,
        &profile,
        "neoforge",
        "1.20.1",
        Some("21.1.72")
    )
    .is_err());
    // Wrong loader version
    assert!(validate_installer_matches_target(
        &ip,
        &profile,
        "neoforge",
        "1.21.1",
        Some("21.1.99")
    )
    .is_err());
    // Wrong loader type
    assert!(
        validate_installer_matches_target(&ip, &profile, "forge", "1.21.1", Some("21.1.72"))
            .is_err()
    );

    // verified() enforces sha256 and expected loader metadata
    let good_sha256 = file_sha256(&neo_jar)?;
    let bad_sha256 = "0".repeat(64);
    assert!(verified(
        &neo_jar,
        &json!({
            "installer": true,
            "sha256": good_sha256,
            "expectedLoaderKind": "neoforge",
            "expectedMcVersion": "1.21.1",
            "expectedLoaderVersion": "21.1.72"
        })
    )?);
    assert!(!verified(
        &neo_jar,
        &json!({
            "installer": true,
            "sha256": bad_sha256
        })
    )?);
    assert!(!verified(
        &neo_jar,
        &json!({
            "installer": true,
            "expectedLoaderKind": "neoforge",
            "expectedMcVersion": "1.21.1",
            "expectedLoaderVersion": "21.1.99"
        })
    )?);

    // 4. Missing declared MC version is rejected
    let missing_mc_jar = dir.path().join("missing_mc.jar");
    build_test_zip(
        &missing_mc_jar,
        &[
            (
                "install_profile.json",
                br#"{"spec":1,"processors":[],"json":"/version.json"}"#,
            ),
            (
                "version.json",
                br#"{"id":"neoforge-21.1.72","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
            ),
        ],
    )?;
    let (mm_ip, mm_profile) = validate_downloaded_installer(&missing_mc_jar)?;
    assert!(validate_installer_matches_target(
        &mm_ip,
        &mm_profile,
        "neoforge",
        "1.21.1",
        Some("21.1.72")
    )
    .is_err());

    // 5. Cross-loader library mismatch in version.json is rejected
    let cross_lib_jar = dir.path().join("cross_lib.jar");
    build_test_zip(
        &cross_lib_jar,
        &[
            (
                "install_profile.json",
                br#"{"spec":1,"minecraft":"1.21.1","processors":[],"json":"/version.json"}"#,
            ),
            (
                "version.json",
                br#"{"id":"custom-loader","inheritsFrom":"1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#,
            ),
        ],
    )?;
    let (cl_ip, cl_profile) = validate_downloaded_installer(&cross_lib_jar)?;
    assert!(
        validate_installer_matches_target(&cl_ip, &cl_profile, "forge", "1.21.1", None).is_err()
    );

    // 6. Legacy install.filePath pointing to a directory entry is rejected
    let legacy_dir_fp = dir.path().join("legacy_dir_fp.jar");
    {
        let mut zip = zip::ZipWriter::new(File::create(&legacy_dir_fp)?);
        let options = zip::write::SimpleFileOptions::default();
        zip.add_directory("maven/", options)?;
        zip.start_file("install_profile.json", options)?;
        zip.write_all(br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":"maven/"},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#)?;
        zip.finish()?;
    }
    assert!(validate_downloaded_installer(&legacy_dir_fp).is_err());

    // 7. Legacy install.filePath with surrounding whitespace validates & extracts consistently
    let legacy_ws_fp = dir.path().join("legacy_ws_fp.jar");
    build_test_zip(
        &legacy_ws_fp,
        &[
            (
                "install_profile.json",
                br#"{"install":{"path":"net.minecraftforge:forge:1.12.2-14.23.5.2860","filePath":" universal.jar "},"versionInfo":{"mainClass":"net.minecraft.launchwrapper.Launch","libraries":[{"name":"net.minecraftforge:forge:1.12.2-14.23.5.2860"}]}}"#,
            ),
            ("universal.jar", b"legacy-ws"),
        ],
    )?;
    let mut ws_doc = json!({});
    assert_eq!(
        extract_forge_installer_into_version(
            &legacy_ws_fp,
            dir.path(),
            &mut ws_doc,
            "1.12.2",
            "forge"
        )?,
        "14.23.5.2860"
    );

    // 8. Per-entry uncompressed size exceeding MAX_INSTALLER_ENTRY_BYTES is rejected
    let big_entry_jar = dir.path().join("big_entry.jar");
    {
        let mut zip = zip::ZipWriter::new(File::create(&big_entry_jar)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        zip.start_file("install_profile.json", options)?;
        zip.write_all(
            br#"{"spec":1,"minecraft":"1.21.1","processors":[],"json":"/version.json"}"#,
        )?;
        zip.start_file("version.json", options)?;
        zip.write_all(br#"{"id":"neoforge-21.1.72","inheritsFrom":"1.21.1","mainClass":"cpw.mods.bootstraplauncher.BootstrapLauncher","libraries":[{"name":"net.neoforged:neoforge:21.1.72"}]}"#)?;
        zip.start_file("maven/bomb.bin", options)?;
        let zeros = vec![0u8; 1024 * 1024];
        let mut written: u64 = 0;
        let target = MAX_INSTALLER_ENTRY_BYTES + 1;
        while written < target {
            let chunk = (target - written).min(zeros.len() as u64) as usize;
            zip.write_all(&zeros[..chunk])?;
            written += chunk as u64;
        }
        zip.finish()?;
    }
    assert!(validate_downloaded_installer(&big_entry_jar).is_err());

    // 9. Maven sidecar checksum parser
    let sha256_sample = "a".repeat(64);
    let sha1_sample = "b".repeat(40);
    assert_eq!(
        parse_maven_checksum(
            &format!("{sha256_sample}  neoforge-21.1.72-installer.jar\n"),
            64
        ),
        Some(sha256_sample.clone())
    );
    assert_eq!(
        parse_maven_checksum(&sha1_sample.to_ascii_uppercase(), 40),
        Some(sha1_sample)
    );
    assert_eq!(parse_maven_checksum("not-a-hash", 40), None);
    assert_eq!(parse_maven_checksum(&"z".repeat(64), 64), None);

    Ok(())
}

#[test]
fn rewrite_url_for_mirror_handles_assets_and_official_mode() {
    let asset_url = "https://resources.download.minecraft.net/ab/abcdef0123456789";
    assert_eq!(
        rewrite_url_for_mirror(asset_url, "bmclapi"),
        "https://bmclapi2.bangbang93.com/assets/ab/abcdef0123456789"
    );
    assert_eq!(rewrite_url_for_mirror(asset_url, "official"), asset_url);
    assert_eq!(
        urls_for(asset_url, "bmclapi"),
        vec![
            "https://bmclapi2.bangbang93.com/assets/ab/abcdef0123456789".to_string(),
            asset_url.to_string(),
        ]
    );
    assert_eq!(
        rewrite_url_for_mirror(
            "https://files.minecraftforge.net/maven/net/minecraftforge/forge/test.jar",
            "bmclapi"
        ),
        "https://bmclapi2.bangbang93.com/maven/net/minecraftforge/forge/test.jar"
    );
    // Host spoofing prefix must not be rewritten
    let spoofed = "https://resources.download.minecraft.net.evil.example/ab/cd";
    assert_eq!(rewrite_url_for_mirror(spoofed, "bmclapi"), spoofed);
}

#[test]
fn fetch_json_cancellable_reports_all_failed_source_hosts() -> AppResult<()> {
    let spawn_status_server = |status_line: &'static str| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (port, handle)
    };

    let (port1, h1) = spawn_status_server("502 Bad Gateway");
    let (port2, h2) = spawn_status_server("503 Service Unavailable");

    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| AppError::Other(e.to_string()))?;
    let urls = vec![
        format!("http://127.0.0.1:{port1}/bmcl"),
        format!("http://127.0.0.1:{port2}/official"),
    ];

    let err =
        tauri::async_runtime::block_on(fetch_json_cancellable(&client, &urls, None)).unwrap_err();
    let _ = h1.join();
    let _ = h2.join();

    let msg = err.to_string();
    assert!(
        msg.contains(&format!("127.0.0.1:{port1}")),
        "missing first host in error: {msg}"
    );
    assert!(
        msg.contains(&format!("127.0.0.1:{port2}")),
        "missing second host in error: {msg}"
    );
    assert!(msg.contains("502"), "missing 502 status in error: {msg}");
    assert!(msg.contains("503"), "missing 503 status in error: {msg}");

    assert_eq!(
        source_host_label("https://bmclapi2.bangbang93.com/mc/game/version_manifest_v2.json"),
        "bmclapi2.bangbang93.com"
    );
    let label = source_host_label("https://user:secret@meta.quiltmc.org/v3?token=topsecret");
    assert_eq!(label, "meta.quiltmc.org");
    assert!(!label.contains("secret"));

    Ok(())
}

#[test]
fn merge_addon_catalog_results_tolerates_partial_loader_failures() -> AppResult<()> {
    let sample = |kind: &str, version: &str| RemoteAddonOption {
        kind: kind.into(),
        version: version.into(),
        raw_id: version.into(),
        mc_version: "1.21.1".into(),
        download_url: None,
        recommended: true,
    };

    // 1 failure (Quilt 404) + 4 successes -> Ok with empty quilt list
    let bundle = merge_addon_catalog_results(
        "1.21.1",
        Ok(vec![sample("fabric", "0.16.10")]),
        Err(AppError::Other("bmclapi2.bangbang93.com: HTTP 404".into())),
        Ok(vec![sample("forge", "52.0.28")]),
        Ok(vec![sample("neoforge", "21.1.72")]),
        Ok(vec![]),
    )?;
    assert_eq!(bundle.mc_version, "1.21.1");
    assert_eq!(bundle.fabric.len(), 1);
    assert!(bundle.quilt.is_empty());
    assert_eq!(bundle.forge.len(), 1);
    assert_eq!(bundle.neoforge.len(), 1);
    assert!(bundle.optifine.is_empty());

    // 4 failures + 1 empty success -> still Ok
    let minimal = merge_addon_catalog_results(
        "1.21.1",
        Err(AppError::Other("fabric down".into())),
        Err(AppError::Other("quilt down".into())),
        Err(AppError::Other("forge down".into())),
        Err(AppError::Other("neoforge down".into())),
        Ok(vec![]),
    )?;
    assert!(minimal.fabric.is_empty());
    assert!(minimal.optifine.is_empty());

    // All 5 fail -> Err with combined loader details
    let all_err = merge_addon_catalog_results(
        "1.21.1",
        Err(AppError::Other("fabric timeout".into())),
        Err(AppError::Other("quilt 404".into())),
        Err(AppError::Other("forge 502".into())),
        Err(AppError::Other("neoforge 503".into())),
        Err(AppError::Other("optifine reset".into())),
    )
    .unwrap_err();
    let detail = all_err.to_string();
    for expected in [
        "fabric: fabric timeout",
        "quilt: quilt 404",
        "forge: forge 502",
        "neoforge: neoforge 503",
        "optifine: optifine reset",
    ] {
        assert!(
            detail.contains(expected),
            "missing `{expected}` in {detail}"
        );
    }

    // Single-loader helper validates kind early
    let invalid = tauri::async_runtime::block_on(fetch_single_addon_options(
        "bmclapi",
        "1.21.1",
        "liteloader",
        None,
    ));
    assert!(matches!(invalid, Err(AppError::InvalidInput(_))));

    // Official-only fallback error hint mentions official Maven host and local installer
    let wrapped = format_official_installer_fallback_error(
        "neoforge",
        AppError::Other("connect timeout".into()),
    );
    let wrapped_msg = wrapped.to_string();
    assert!(wrapped_msg.contains("maven.neoforged.net"), "{wrapped_msg}");
    assert!(wrapped_msg.contains("代理"), "{wrapped_msg}");
    assert!(wrapped_msg.contains("本地安装器"), "{wrapped_msg}");
    assert!(wrapped_msg.contains("connect timeout"), "{wrapped_msg}");

    Ok(())
}
