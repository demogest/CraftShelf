use super::args::{quote_java_argfile_token, split_arguments, write_classpath_jar};
use super::auth::redact_game_line;
use super::forge_installer::{build_jvm_proxy_args, build_jvm_proxy_args_with_system};
use super::forge_workspace::patch_installer_jar_skip_mojmaps;
use super::process::{
    classify_game_exit, cleanup_stale_launch_argfiles, create_launch_argfile,
    is_regular_non_symlink, remove_regular_file,
};
use super::resources::candidate_library_urls;
use super::rules::merge_for_arch;
use super::{
    build_jvm_and_game_args, build_jvm_and_game_args_with_auth, detect_missing_forge_processor,
    load_launch_profile, repair_version_assets, save_launch_profile, ForgeInstallerProgressTracker,
    LaunchAuthContext, RunningGameRegistry,
};
use crate::core::version_installer::DownloadContext;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{ProgressEvent, RunningGameInfo};
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zip::ZipArchive;

#[cfg(target_os = "windows")]
use super::process::CREATE_NO_WINDOW;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[test]
fn yggdrasil_agent_precedes_main_class_and_logs_hide_tokens() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let p = dir.path();
    let jar = p.join("agent with spaces.jar");
    fs::write(&jar, b"PK\x03\x04")?;
    let db = Database::open(&p.join("accounts.db"))?;
    let session = crate::core::yggdrasil_auth::YggdrasilAuthResult {
        api_root: "https://skin.example/api/".into(),
        access_token_enc: crate::core::auth_crypto::encrypt_secret("private-access")?,
        client_token: "private-client".into(),
        selected_profile: Some(crate::core::yggdrasil_auth::YggdrasilProfile {
            name: "Alex".into(),
            id: "123456781234123412341234567890ab".into(),
            uuid_dashed: "12345678-1234-1234-1234-1234567890ab".into(),
        }),
        available_profiles: vec![],
        user_id: None,
    };
    let account = db.upsert_yggdrasil_account(&session, "Skin", Some("e30="))?;
    let auth = LaunchAuthContext::yggdrasil(&account, &jar)?;
    let doc = json!({"mainClass":"Main","arguments":{"game":[
        "${auth_player_name}", "${auth_uuid}", "${user_type}", "--accessToken", "${auth_access_token}"
    ]}});
    let (_, args) = build_jvm_and_game_args_with_auth(
        &doc, p, p, "test", p, p, "cp", &auth, 2048, 512, 0, 0, "",
    )?;
    let main = args.iter().position(|arg| arg == "Main").unwrap();
    assert!(args[..main].iter().any(|a| a.starts_with("-javaagent:")
        && a.ends_with("agent with spaces.jar=https://skin.example/api/")));
    assert!(args[..main]
        .iter()
        .any(|a| a == "-Dauthlibinjector.yggdrasil.prefetched=e30="));
    assert_eq!(
        &args[main + 1..],
        [
            "Alex",
            "123456781234123412341234567890ab",
            "mojang",
            "--accessToken",
            "private-access"
        ]
    );
    assert!(!args[..main].join(" ").contains("private-access"));
    assert!(!args.join(" ").contains("private-client"));
    let log = redact_game_line(
        "token:private-access:uuid private-access",
        &auth.access_token,
    );
    assert!(!log.contains("private-access"));
    Ok(())
}

#[test]
fn windows_arguments_and_manifest() -> AppResult<()> {
    assert_eq!(
        split_arguments(r#"-Ddir="C:\Game Files\mods" '-Dlabel=a b' "" "#)?,
        [r"-Ddir=C:\Game Files\mods", "-Dlabel=a b", ""]
    );
    assert!(split_arguments("'unclosed").is_err());
    assert_eq!(quote_java_argfile_token("a'b\\c\""), "\"a'b\\\\c\\\"\"");
    let dir = tempfile::tempdir()?;
    let jar = dir.path().join("classpath.jar");
    write_classpath_jar(
        &jar,
        &[
            dir.path().join("a b#中文.jar"),
            dir.path().join("x".repeat(90)),
        ],
    )?;
    let mut archive = ZipArchive::new(File::open(jar)?)?;
    let mut manifest = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("META-INF/MANIFEST.MF")?, &mut manifest)?;
    assert!(manifest.lines().all(|s| s.len() <= 70));
    assert!(manifest.replace("\r\n ", "").contains("a%20b%23"));
    assert!(manifest.ends_with("\r\n\r\n"));
    Ok(())
}

#[test]
fn inherited_arch_and_legacy_arguments() -> AppResult<()> {
    let parent = json!({"id":"base","mainClass":"Main","libraries":[{"name":"a:b:1"}],"minecraftArguments":"--username ${auth_player_name}"});
    let child = json!({"arguments":{"game":[]},"libraries":[{"name":"a:b:2","rules":[{"action":"allow","os":{"arch":"x86"}}]}]});
    let doc = merge_for_arch(&parent, &child, "amd64");
    assert_eq!(doc["libraries"][0]["name"], "a:b:1");
    assert_eq!(doc["jar"], "base");
    let dir = tempfile::tempdir()?;
    let p = dir.path();
    let (_, args) = build_jvm_and_game_args(
        &doc, p, p, "child", p, p, "cp", "Steve", "uuid", 2048, 512, 0, 0, "",
    )?;
    assert!(args.ends_with(&["--username".into(), "Steve".into()]));
    Ok(())
}
#[test]
fn universal_is_not_a_patched_client() -> AppResult<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("libraries/net/neoforged/neoforge/21.1.72");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("neoforge-21.1.72-universal.jar"), b"universal")?;
    let doc = json!({"libraries":[{"name":"net.neoforged:neoforge:21.1.72:universal"}]});
    assert!(detect_missing_forge_processor(&doc, root.path())?.is_some());
    fs::write(dir.join("neoforge-21.1.72-client.jar"), b"patched")?;
    assert!(detect_missing_forge_processor(&doc, root.path())?.is_none());
    Ok(())
}

#[test]
fn forge_installer_progress_tracker_monotonic_and_parses_phases() {
    let ip = json!({
        "libraries": [
            {"name": "org.ow2.asm:asm:9.7"},
            {"name": "net.neoforged:installertools:2.1.2"}
        ],
        "processors": [
            {"sides": ["client"], "jar": "a"},
            {"sides": ["server"], "jar": "server_only"},
            {"jar": "both_sides"}
        ]
    });
    let profile = json!({
        "libraries": [
            {"name": "org.ow2.asm:asm:9.7"},
            {"name": "cpw.mods:modlauncher:11.0.4"}
        ]
    });
    let (libs, procs) = ForgeInstallerProgressTracker::count_installer_work(&ip, &profile);
    assert_eq!(libs, 3);
    assert_eq!(procs, 2);

    let mut tracker = ForgeInstallerProgressTracker::new("neoforge", "21.1.137", libs, procs);
    assert!(tracker.on_line("   ").is_none());
    assert!(tracker
        .on_line("==========================================")
        .is_none());
    assert!(tracker
        .on_line("File exists: Checksum validated.")
        .is_none());

    let mut last_pct = 0usize;
    let sample_lines = [
        "Considering minecraft client jar",
        "Considering library org.ow2.asm:asm:9.7",
        "Downloading library from https://maven.neoforged.net/releases/org/ow2/asm/asm/9.7/asm-9.7.jar",
        "Considering library net.neoforged:installertools:2.1.2",
        "Considering library cpw.mods:modlauncher:11.0.4",
        "Building Processors",
        "  MainClass: net.neoforged.installertools.ConsoleTool",
        "  Task: DOWNLOAD_MOJMAPS",
        "  MainClass: net.minecraftforge.binarypatcher.BinaryPatcher",
        "  Task: BINPATCH",
        "Patching client.jar",
    ];

    let mut saw_mojmaps = false;
    let mut saw_binpatch = false;
    for line in sample_lines {
        let (pct, label, detail, _major) = tracker
            .on_line(line)
            .unwrap_or_else(|| panic!("expected output for line: {line}"));
        assert!(
            pct >= last_pct && pct <= 95,
            "progress must be monotonic and <=95: {pct} after {last_pct} on `{line}`"
        );
        assert!(detail.is_some());
        if label.contains("Mojang") {
            saw_mojmaps = true;
        }
        if label.contains("二进制补丁") {
            saw_binpatch = true;
        }
        last_pct = pct;
    }
    assert!(saw_mojmaps);
    assert!(saw_binpatch);
    assert!(last_pct >= 70);

    let (hb_pct, hb_label) = tracker.heartbeat(75);
    assert_eq!(hb_pct, last_pct);
    assert!(hb_label.contains("1m 15s"));

    let evt_plain = ProgressEvent::new("install-modpack", 20, 100, "test");
    let serialized = serde_json::to_value(&evt_plain).unwrap();
    assert!(serialized.get("stage").is_none());
    assert!(serialized.get("detail").is_none());

    let evt_rich = evt_plain
        .with_stage("env")
        .with_detail(Some("Task: BINPATCH".to_string()));
    let serialized_rich = serde_json::to_value(&evt_rich).unwrap();
    assert_eq!(serialized_rich["stage"], "env");
    assert_eq!(serialized_rich["detail"], "Task: BINPATCH");
}

#[test]
fn manual_stop_is_not_classified_as_crash() -> AppResult<()> {
    // Pure exit classification checks
    let (code, crashed, msg) = classify_game_exit("1.21.1", &Ok(Some(1)), true);
    assert_eq!(code, Some(1));
    assert!(!crashed);
    assert!(msg.contains("已手动停止"));

    let (_, crashed_none, _) = classify_game_exit("1.21.1", &Ok(None), true);
    assert!(!crashed_none);

    let (_, crashed_err, _) = classify_game_exit("1.21.1", &Err("wait err".into()), true);
    assert!(!crashed_err);

    let (_, crashed_normal, msg_normal) = classify_game_exit("1.21.1", &Ok(Some(0)), false);
    assert!(!crashed_normal);
    assert!(msg_normal.contains("正常退出"));

    let (_, crashed_unexpected, msg_crash) = classify_game_exit("1.21.1", &Ok(Some(1)), false);
    assert!(crashed_unexpected);
    assert!(msg_crash.contains("异常退出"));

    // End-to-end RunningGameRegistry stop-intent check with a real short-lived process
    #[cfg(target_os = "windows")]
    let child = Command::new("cmd")
        .args(["/C", "ping -n 30 127.0.0.1 >nul"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    #[cfg(not(target_os = "windows"))]
    let child = Command::new("sleep").arg("30").spawn()?;

    let pid = child.id();
    let registry = RunningGameRegistry::default();
    let instance_id = "test-stop-intent".to_string();
    let child_arc = Arc::new(Mutex::new(child));
    registry.insert(
        RunningGameInfo {
            instance_id: instance_id.clone(),
            version_id: "1.21.1".to_string(),
            root_path: String::new(),
            pid,
            player_name: "Tester".to_string(),
            account_type: "offline".to_string(),
            java_path: String::new(),
            game_dir: String::new(),
            started_at: Utc::now().to_rfc3339(),
        },
        child_arc.clone(),
    );

    assert!(!registry.is_user_stopped(&instance_id));
    registry.stop(&instance_id)?;
    assert!(registry.is_user_stopped(&instance_id));

    let status = child_arc.lock().unwrap().wait()?;
    let user_stopped = registry.remove_and_check_stopped(&instance_id);
    assert!(user_stopped);

    let (_, crashed_after_stop, _) = classify_game_exit("1.21.1", &Ok(status.code()), user_stopped);
    assert!(!crashed_after_stop);
    assert!(registry.stop(&instance_id).is_err());

    Ok(())
}

#[test]
fn argfile_secure_removal_and_stale_cleanup() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let active_path = dir.path().join(".craftshelf-active-1.args");
    let stale_path = dir.path().join(".craftshelf-stale-2.args");
    let other_path = dir.path().join("unrelated.txt");

    let argfile_path = dir.path().join(".craftshelf-guard-3.args");
    {
        let _guard = create_launch_argfile(&argfile_path, b"--accessToken secret-token")?;
        assert!(argfile_path.is_file());
    }
    assert!(!argfile_path.exists());

    fs::write(&active_path, b"--accessToken active")?;
    fs::write(&stale_path, b"--accessToken stale")?;
    fs::write(&other_path, b"keep-me")?;

    let mut active = HashSet::new();
    active.insert("active-1".to_string());

    // With large max_age, fresh stale file is preserved to avoid racing concurrent spawns
    let removed_none =
        cleanup_stale_launch_argfiles(dir.path(), &active, Duration::from_secs(3600));
    assert_eq!(removed_none, 0);
    assert!(stale_path.is_file());

    // With zero max_age, inactive stale file is removed while active & unrelated files survive
    let removed_one = cleanup_stale_launch_argfiles(dir.path(), &active, Duration::ZERO);
    assert_eq!(removed_one, 1);
    assert!(!stale_path.exists());
    assert!(active_path.is_file());
    assert!(other_path.is_file());

    // Safe no-op on non-existent directory/file and directories
    assert!(!remove_regular_file(
        &dir.path().join("does-not-exist.args")
    ));
    assert!(!remove_regular_file(dir.path()));
    assert_eq!(
        cleanup_stale_launch_argfiles(&dir.path().join("missing-dir"), &active, Duration::ZERO),
        0
    );

    // create_launch_argfile must refuse to clobber an existing file at the same path
    let collision = dir.path().join(".craftshelf-collision.args");
    fs::write(&collision, b"pre-existing-content")?;
    assert!(create_launch_argfile(&collision, b"new-secret").is_err());
    assert_eq!(fs::read(&collision)?, b"pre-existing-content");
    let _ = fs::remove_file(&collision);

    // cleanup_stale_launch_argfiles must never follow or delete symlinks
    #[cfg(unix)]
    {
        let target = dir.path().join("target.txt");
        let link = dir.path().join(".craftshelf-symlink.args");
        fs::write(&target, b"keep-target")?;
        std::os::unix::fs::symlink(&target, &link)?;
        assert_eq!(
            cleanup_stale_launch_argfiles(dir.path(), &active, Duration::ZERO),
            0
        );
        assert!(target.is_file());
        assert_eq!(fs::read(&target)?, b"keep-target");
        assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
        assert!(!is_regular_non_symlink(&link));
    }
    #[cfg(windows)]
    {
        let target = dir.path().join("target.txt");
        let link = dir.path().join(".craftshelf-symlink.args");
        fs::write(&target, b"keep-target")?;
        if std::os::windows::fs::symlink_file(&target, &link).is_ok() {
            assert_eq!(
                cleanup_stale_launch_argfiles(dir.path(), &active, Duration::ZERO),
                0
            );
            assert!(target.is_file());
            assert_eq!(fs::read(&target)?, b"keep-target");
            assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());
            assert!(!is_regular_non_symlink(&link));
        }
    }

    Ok(())
}

#[test]
fn stop_does_not_mask_already_exited_process_as_user_stopped() -> AppResult<()> {
    #[cfg(target_os = "windows")]
    let child = Command::new("cmd")
        .args(["/C", "exit 1"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    #[cfg(not(target_os = "windows"))]
    let child = Command::new("sh").args(["-c", "exit 1"]).spawn()?;

    let pid = child.id();
    let child_arc = Arc::new(Mutex::new(child));
    // Wait until the process has actually exited while still registered.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if child_arc.lock().unwrap().try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(child_arc.lock().unwrap().try_wait()?.is_some());

    let registry = RunningGameRegistry::default();
    let instance_id = "test-already-crashed".to_string();
    registry.insert(
        RunningGameInfo {
            instance_id: instance_id.clone(),
            version_id: "1.21.1".to_string(),
            root_path: String::new(),
            pid,
            player_name: "Tester".to_string(),
            account_type: "offline".to_string(),
            java_path: String::new(),
            game_dir: String::new(),
            started_at: Utc::now().to_rfc3339(),
        },
        child_arc.clone(),
    );

    let stop_res = registry.stop(&instance_id);
    assert!(matches!(stop_res, Err(AppError::NotFound(_))));
    assert!(!registry.is_user_stopped(&instance_id));

    let exit_code = child_arc.lock().unwrap().try_wait()?.and_then(|s| s.code());
    let user_stopped = registry.remove_and_check_stopped(&instance_id);
    assert!(!user_stopped);

    let (code, crashed, _) = classify_game_exit("1.21.1", &Ok(exit_code), user_stopped);
    assert_eq!(code, Some(1));
    assert!(crashed);
    Ok(())
}

#[cfg(target_os = "windows")]
#[test]
fn java_can_read_argfile_while_launch_guard_holds_handle() -> AppResult<()> {
    let java_check = Command::new("java")
        .arg("-version")
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    if !matches!(java_check, Ok(ref o) if o.status.success()) {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let argfile_path = dir.path().join(".craftshelf-jdk-test.args");
    let guard = create_launch_argfile(&argfile_path, b"-version\n")?;
    let out = Command::new("java")
        .env("JDK_JAVA_OPTIONS", "-Dcraftshelf.test=1")
        .arg(format!("@{}", guard.path.display()))
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "java @argfile failed while LaunchArgFile held handle open: stderr={stderr}"
    );
    assert!(
        argfile_path.exists(),
        "argfile should persist until guard drops"
    );
    drop(guard);
    assert!(
        !argfile_path.exists(),
        "argfile must be removed when guard drops"
    );
    Ok(())
}

#[test]
fn candidate_library_urls_orders_mirrors_and_deduplicates() {
    let rel = "net/neoforged/installertools/2.1.2/installertools-2.1.2.jar";
    let lib = json!({
        "name": "net.neoforged:installertools:2.1.2",
        "downloads": {
            "artifact": {
                "path": rel,
                "url": format!("https://maven.neoforged.net/releases/{rel}")
            }
        }
    });

    let bmcl_urls = candidate_library_urls(&lib, rel, "bmclapi");
    let unique_bmcl: HashSet<&String> = bmcl_urls.iter().collect();
    assert_eq!(
        unique_bmcl.len(),
        bmcl_urls.len(),
        "bmclapi urls must be deduplicated"
    );
    assert_eq!(
        bmcl_urls[..4],
        [
            format!("https://bmclapi2.bangbang93.com/maven/{rel}"),
            format!("https://maven.aliyun.com/repository/public/{rel}"),
            format!("https://mirrors.cloud.tencent.com/nexus/repository/maven-public/{rel}"),
            format!("https://repo.huaweicloud.com/repository/maven/{rel}"),
        ]
    );
    assert!(bmcl_urls[4..].contains(&format!("https://maven.neoforged.net/releases/{rel}")));
    assert!(bmcl_urls[4..].contains(&format!("https://libraries.minecraft.net/{rel}")));
    assert!(bmcl_urls[4..].contains(&format!("https://repo1.maven.org/maven2/{rel}")));

    let official_urls = candidate_library_urls(&lib, rel, "official");
    let unique_official: HashSet<&String> = official_urls.iter().collect();
    assert_eq!(
        unique_official.len(),
        official_urls.len(),
        "official urls must be deduplicated"
    );
    assert_eq!(
        official_urls[..3],
        [
            format!("https://maven.neoforged.net/releases/{rel}"),
            format!("https://libraries.minecraft.net/{rel}"),
            format!("https://repo1.maven.org/maven2/{rel}"),
        ]
    );
    assert_eq!(
        official_urls[3..],
        [
            format!("https://bmclapi2.bangbang93.com/maven/{rel}"),
            format!("https://maven.aliyun.com/repository/public/{rel}"),
            format!("https://mirrors.cloud.tencent.com/nexus/repository/maven-public/{rel}"),
            format!("https://repo.huaweicloud.com/repository/maven/{rel}"),
        ]
    );
}

#[test]
fn patch_installer_jar_skip_mojmaps_removes_only_mojmaps_processor() -> AppResult<()> {
    let dir = tempfile::tempdir()?;
    let jar_path = dir.path().join("installer.jar");
    let lzma_payload: Vec<u8> = vec![0x5d, 0x00, 0x00, 0x80, 0x00, 0xfe, 0xed, 0xfa, 0xce];
    let version_json = br#"{"id":"neoforge-21.1.72","libraries":[]}"#;
    let bundled_jar = b"PK\x03\x04fake-bundled-artifact";
    let install_profile = json!({
        "spec": 1,
        "minecraft": "1.21.1",
        "processors": [
            {
                "sides": ["client"],
                "jar": "net.neoforged.installertools:installertools:2.1.2",
                "args": ["--task", "download_mojmaps", "--version", "1.21.1", "--side", "client", "--output", "{MOJMAPS}"]
            },
            {
                "sides": ["client"],
                "jar": "net.neoforged.installertools:installertools:2.1.2",
                "args": ["--task", "MERGE_MAPPING", "--left", "{MOJMAPS}"]
            },
            {
                "sides": ["client"],
                "jar": "net.neoforged.installertools:binarypatcher:2.1.2",
                "args": ["--task", "BINPATCH", "--clean", "{MINECRAFT_JAR}"]
            }
        ]
    });

    {
        let mut writer = zip::ZipWriter::new(File::create(&jar_path)?);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("install_profile.json", opts)?;
        writer.write_all(&serde_json::to_vec_pretty(&install_profile)?)?;
        writer.start_file("version.json", opts)?;
        writer.write_all(version_json)?;
        writer.start_file(
            "data/client.lzma",
            opts.compression_method(zip::CompressionMethod::Stored),
        )?;
        writer.write_all(&lzma_payload)?;
        writer.start_file("maven/net/neoforged/test/test-1.0.jar", opts)?;
        writer.write_all(bundled_jar)?;
        writer.finish()?;
    }

    assert!(patch_installer_jar_skip_mojmaps(&jar_path)?);
    // Second pass should be a no-op.
    assert!(!patch_installer_jar_skip_mojmaps(&jar_path)?);

    let mut archive = ZipArchive::new(File::open(&jar_path)?)?;
    let patched_ip: Value = serde_json::from_reader(archive.by_name("install_profile.json")?)?;
    let procs = patched_ip["processors"].as_array().unwrap();
    assert_eq!(procs.len(), 2);
    assert_eq!(procs[0]["args"][1], "MERGE_MAPPING");
    assert_eq!(procs[1]["args"][1], "BINPATCH");

    let mut read_version = Vec::new();
    std::io::Read::read_to_end(&mut archive.by_name("version.json")?, &mut read_version)?;
    assert_eq!(read_version, version_json);

    let mut read_lzma = Vec::new();
    std::io::Read::read_to_end(&mut archive.by_name("data/client.lzma")?, &mut read_lzma)?;
    assert_eq!(read_lzma, lzma_payload);

    let mut read_bundled = Vec::new();
    std::io::Read::read_to_end(
        &mut archive.by_name("maven/net/neoforged/test/test-1.0.jar")?,
        &mut read_bundled,
    )?;
    assert_eq!(read_bundled, bundled_jar);

    Ok(())
}

#[test]
fn build_jvm_proxy_args_handles_direct_system_and_custom_policies() {
    use crate::core::download_scheduler::{DownloadPolicy, ProxyMode};

    let direct = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        custom_proxy_url: Some("http://127.0.0.1:7890".to_string()),
        ..DownloadPolicy::default()
    };
    assert!(build_jvm_proxy_args(&direct).is_empty());

    let system = DownloadPolicy {
        proxy_mode: ProxyMode::System,
        ..DownloadPolicy::default()
    };
    assert_eq!(
        build_jvm_proxy_args_with_system(&system, None),
        vec!["-Djava.net.useSystemProxies=true"]
    );
    assert_eq!(
        build_jvm_proxy_args_with_system(
            &system,
            Some(("127.0.0.1:7890".to_string(), "<local>".to_string())),
        ),
        vec![
            "-Djava.net.useSystemProxies=true",
            "-Dhttp.proxyHost=127.0.0.1",
            "-Dhttp.proxyPort=7890",
            "-Dhttps.proxyHost=127.0.0.1",
            "-Dhttps.proxyPort=7890",
            "-Dhttp.nonProxyHosts=localhost|127.0.0.1",
        ]
    );
    // Wildcard bypass and embedded credentials must not produce explicit proxyHost/Port flags.
    assert_eq!(
        build_jvm_proxy_args_with_system(
            &system,
            Some(("127.0.0.1:7890".to_string(), "*".to_string())),
        ),
        vec!["-Djava.net.useSystemProxies=true"]
    );
    assert_eq!(
        build_jvm_proxy_args_with_system(
            &system,
            Some(("http://user:pass@127.0.0.1:7890".to_string(), String::new())),
        ),
        vec!["-Djava.net.useSystemProxies=true"]
    );
    let live_system = build_jvm_proxy_args(&system);
    assert_eq!(
        live_system.first().map(String::as_str),
        Some("-Djava.net.useSystemProxies=true")
    );

    let custom_ok = DownloadPolicy {
        proxy_mode: ProxyMode::Custom,
        custom_proxy_url: Some("http://127.0.0.1:8080".to_string()),
        ..DownloadPolicy::default()
    };
    assert_eq!(
        build_jvm_proxy_args(&custom_ok),
        vec![
            "-Dhttp.proxyHost=127.0.0.1",
            "-Dhttp.proxyPort=8080",
            "-Dhttps.proxyHost=127.0.0.1",
            "-Dhttps.proxyPort=8080",
            "-Dhttp.nonProxyHosts=localhost|127.0.0.1",
        ]
    );

    let custom_creds = DownloadPolicy {
        proxy_mode: ProxyMode::Custom,
        custom_proxy_url: Some("http://alice:secret@127.0.0.1:8080".to_string()),
        ..DownloadPolicy::default()
    };
    assert!(build_jvm_proxy_args(&custom_creds).is_empty());

    let custom_socks = DownloadPolicy {
        proxy_mode: ProxyMode::Custom,
        custom_proxy_url: Some("socks5://127.0.0.1:1080".to_string()),
        ..DownloadPolicy::default()
    };
    assert!(build_jvm_proxy_args(&custom_socks).is_empty());
}

#[test]
fn launch_profile_persists_pre_launch_health_check_flag() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("test.db")).unwrap();

    let initial = load_launch_profile(&db);
    assert!(!initial.pre_launch_health_check);

    let mut enabled = initial.clone();
    enabled.pre_launch_health_check = true;
    let saved = save_launch_profile(&db, &enabled).unwrap();
    assert!(saved.pre_launch_health_check);
    assert!(load_launch_profile(&db).pre_launch_health_check);

    let mut disabled = saved;
    disabled.pre_launch_health_check = false;
    let saved_off = save_launch_profile(&db, &disabled).unwrap();
    assert!(!saved_off.pre_launch_health_check);
    assert!(!load_launch_profile(&db).pre_launch_health_check);
}

#[test]
fn repair_version_assets_blocks_when_version_is_running() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("test.db")).unwrap();
    let storage = crate::core::storage::CasStorage::new(dir.path().join("data")).unwrap();
    let mc_root = dir.path().join("mc");
    fs::create_dir_all(mc_root.join("versions/1.21")).unwrap();
    let root = db
        .upsert_game_root("MC", &mc_root.to_string_lossy(), "custom", false)
        .unwrap();
    let running = RunningGameRegistry::default();
    let dummy_child = Command::new(if cfg!(windows) { "cmd" } else { "true" })
        .args(if cfg!(windows) {
            &["/C", "exit", "0"][..]
        } else {
            &[][..]
        })
        .spawn()
        .unwrap();
    running.insert(
        RunningGameInfo {
            instance_id: "inst-1".into(),
            version_id: "1.21".into(),
            root_path: mc_root.to_string_lossy().into_owned(),
            game_dir: mc_root.to_string_lossy().into_owned(),
            pid: dummy_child.id(),
            player_name: "Steve".into(),
            account_type: "offline".into(),
            java_path: "java".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
        },
        Arc::new(Mutex::new(dummy_child)),
    );

    let scheduler = Arc::new(crate::core::download_scheduler::DownloadScheduler::new(
        Default::default(),
    ));
    let manager = Arc::new(crate::core::task_manager::TaskManager::new());
    let task = Arc::new(
        manager
            .start_task(
                None,
                crate::core::task_manager::TaskSpec {
                    kind: "repair-version-assets".into(),
                    title: "test".into(),
                    label: "test".into(),
                    total: 5,
                    exclusive_key: Some("test-repair".into()),
                    cancellable: true,
                    pausable: true,
                    initial_status: crate::core::task_manager::TaskStatus::Running,
                },
            )
            .unwrap(),
    );
    let ctx = DownloadContext::managed(&scheduler, &task);
    let err = tauri::async_runtime::block_on(repair_version_assets(
        &db,
        &storage,
        &running,
        Some(&root.id),
        "1.21",
        &ctx,
        &task,
    ))
    .unwrap_err();
    assert!(matches!(err, AppError::GameRunning(_)));
}

#[test]
fn repair_version_assets_restores_missing_libraries_dir_without_network() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("test.db")).unwrap();
    let storage = crate::core::storage::CasStorage::new(dir.path().join("data")).unwrap();
    let mc_root = dir.path().join("mc");
    let ver_dir = mc_root.join("versions/1.21");
    fs::create_dir_all(&ver_dir).unwrap();
    fs::create_dir_all(mc_root.join("assets/indexes")).unwrap();
    fs::write(
        ver_dir.join("1.21.json"),
        serde_json::to_vec(&json!({
            "id": "1.21",
            "libraries": [{"name": "com.example:lib:1.0"}],
            "assetIndex": {"id": "17"},
            "downloads": {"client": {"url": "https://piston-data.mojang.com/client.jar"}}
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(ver_dir.join("1.21.jar"), b"fake-client-jar").unwrap();
    fs::write(mc_root.join("assets/indexes/17.json"), b"{}").unwrap();

    let root = db
        .upsert_game_root("MC", &mc_root.to_string_lossy(), "custom", false)
        .unwrap();
    let running = RunningGameRegistry::default();
    let scheduler = Arc::new(crate::core::download_scheduler::DownloadScheduler::new(
        Default::default(),
    ));
    let manager = Arc::new(crate::core::task_manager::TaskManager::new());
    let task = Arc::new(
        manager
            .start_task(
                None,
                crate::core::task_manager::TaskSpec {
                    kind: "repair-version-assets".into(),
                    title: "test".into(),
                    label: "test".into(),
                    total: 5,
                    exclusive_key: Some("test-repair-libs".into()),
                    cancellable: true,
                    pausable: true,
                    initial_status: crate::core::task_manager::TaskStatus::Running,
                },
            )
            .unwrap(),
    );
    let ctx = DownloadContext::managed(&scheduler, &task);
    let res = tauri::async_runtime::block_on(repair_version_assets(
        &db,
        &storage,
        &running,
        Some(&root.id),
        "1.21",
        &ctx,
        &task,
    ))
    .unwrap();
    assert!(res.repaired_libraries_dir);
    assert!(!res.repaired_client_jar);
    assert!(mc_root.join("libraries").is_dir());
}

#[test]
fn repair_version_assets_downloads_missing_and_corrupted_inherited_client_jar_and_asset_index() {
    use crate::core::download_scheduler::Sha1Hasher;
    use std::io::{Read, Write};

    let sha1_hex = |data: &[u8]| {
        let mut h = Sha1Hasher::new();
        h.update(data);
        hex::encode(h.finalize())
    };

    let mut jar_cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut jar_cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
        zip.write_all(b"Manifest-Version: 1.0\r\n").unwrap();
        zip.finish().unwrap();
    }
    let jar_bytes = jar_cursor.into_inner();
    let jar_sha1 = sha1_hex(&jar_bytes);
    let index_bytes = br#"{"objects":{}}"#.to_vec();
    let index_sha1 = sha1_hex(&index_bytes);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let jar_body = jar_bytes.clone();
    let index_body = index_bytes.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut buf = [0u8; 2048];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            let (status, body) = if first_line.contains("/client.jar") {
                ("200 OK", jar_body.as_slice())
            } else if first_line.contains("/17.json") {
                ("200 OK", index_body.as_slice())
            } else {
                ("404 Not Found", &b""[..])
            };
            let hdr = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(body);
            let _ = stream.flush();
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(&dir.path().join("test.db")).unwrap();
    let storage = crate::core::storage::CasStorage::new(dir.path().join("data")).unwrap();
    let mc_root = dir.path().join("mc");
    let parent_dir = mc_root.join("versions/1.21");
    let child_dir = mc_root.join("versions/fabric-1.21");
    fs::create_dir_all(&parent_dir).unwrap();
    fs::create_dir_all(&child_dir).unwrap();
    fs::create_dir_all(mc_root.join("libraries")).unwrap();

    fs::write(
        parent_dir.join("1.21.json"),
        serde_json::to_vec(&json!({
            "id": "1.21",
            "libraries": [{"name": "com.example:lib:1.0"}],
            "assetIndex": {
                "id": "17",
                "url": format!("http://{addr}/17.json"),
                "sha1": index_sha1,
                "size": index_bytes.len()
            },
            "downloads": {
                "client": {
                    "url": format!("http://{addr}/client.jar"),
                    "sha1": jar_sha1,
                    "size": jar_bytes.len()
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(
        child_dir.join("fabric-1.21.json"),
        serde_json::to_vec(&json!({
            "id": "fabric-1.21",
            "inheritsFrom": "1.21",
            "mainClass": "net.fabricmc.loader.impl.launch.knot.KnotClient",
            "libraries": []
        }))
        .unwrap(),
    )
    .unwrap();

    let root = db
        .upsert_game_root("MC", &mc_root.to_string_lossy(), "custom", false)
        .unwrap();
    let running = RunningGameRegistry::default();
    let scheduler = Arc::new(
        crate::core::download_scheduler::DownloadScheduler::new(Default::default())
            .with_allow_http_loopback(true),
    );
    let manager = Arc::new(crate::core::task_manager::TaskManager::new());
    let make_task = |key: &str| {
        Arc::new(
            manager
                .start_task(
                    None,
                    crate::core::task_manager::TaskSpec {
                        kind: "repair-version-assets".into(),
                        title: "test".into(),
                        label: "test".into(),
                        total: 5,
                        exclusive_key: Some(key.into()),
                        cancellable: true,
                        pausable: true,
                        initial_status: crate::core::task_manager::TaskStatus::Running,
                    },
                )
                .unwrap(),
        )
    };

    // 1. Missing client.jar (inherited from parent 1.21) and missing assetIndex 17.json
    let task1 = make_task("repair-missing-http");
    let ctx1 = DownloadContext::managed(&scheduler, &task1);
    let res1 = tauri::async_runtime::block_on(repair_version_assets(
        &db,
        &storage,
        &running,
        Some(&root.id),
        "fabric-1.21",
        &ctx1,
        &task1,
    ))
    .unwrap();
    assert!(res1.repaired_client_jar);
    assert!(res1.repaired_asset_index);
    assert_eq!(fs::read(parent_dir.join("1.21.jar")).unwrap(), jar_bytes);
    assert_eq!(
        fs::read(mc_root.join("assets/indexes/17.json")).unwrap(),
        index_bytes
    );

    // 2. Same-length corrupted client.jar and corrupted assetIndex must be detected & repaired
    let tampered_jar = vec![b'X'; jar_bytes.len()];
    let tampered_idx = vec![b'Y'; index_bytes.len()];
    fs::write(parent_dir.join("1.21.jar"), &tampered_jar).unwrap();
    fs::write(mc_root.join("assets/indexes/17.json"), &tampered_idx).unwrap();
    let task2 = make_task("repair-corrupted-http");
    let ctx2 = DownloadContext::managed(&scheduler, &task2);
    let res2 = tauri::async_runtime::block_on(repair_version_assets(
        &db,
        &storage,
        &running,
        Some(&root.id),
        "fabric-1.21",
        &ctx2,
        &task2,
    ))
    .unwrap();
    assert!(res2.repaired_client_jar);
    assert!(res2.repaired_asset_index);
    assert_eq!(fs::read(parent_dir.join("1.21.jar")).unwrap(), jar_bytes);
    assert_eq!(
        fs::read(mc_root.join("assets/indexes/17.json")).unwrap(),
        index_bytes
    );
}
