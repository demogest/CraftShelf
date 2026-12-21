use crate::core::env_detector;
use crate::core::task_manager::TaskHandle;
use crate::core::version_installer::{
    self as installer, download, urls_for, verified, verified_cached, DownloadContext, StagingDir,
    TempFile,
};
use crate::core::version_scanner;
use crate::core::version_scanner::{safe_join_under, validate_version_id, version_dir};
use crate::core::{auth_crypto, authlib_injector, ms_auth, storage::CasStorage, yggdrasil_auth};
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{AccountRecord, JavaRuntime};
use crate::models::{
    GameExitEvent, GameLogEvent, LaunchGameRequest, LaunchProfileConfig, ProgressEvent,
    RunningGameInfo,
};
use chrono::Utc;
use futures_util::stream::{self, StreamExt};
use rayon::prelude::*;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;
use zip::ZipArchive;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const BMCLAPI_BASE: &str = "https://bmclapi2.bangbang93.com";

const LAUNCH_ARGFILE_FALLBACK_CLEANUP_DELAY: Duration = Duration::from_secs(120);
const STALE_ARGFILE_MAX_AGE: Duration = Duration::from_secs(60);

/// Return true only when `path` exists as a regular file (never a symlink or Windows reparse point).
fn is_regular_non_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return false;
        }
    }
    true
}

/// Remove a file only if `symlink_metadata()` confirms it is a regular non-symlink file.
/// Never reopens or overwrites unknown files by path.
fn remove_regular_file(path: &Path) -> bool {
    if !is_regular_non_symlink(path) {
        return false;
    }
    fs::remove_file(path).is_ok()
}

struct LaunchArgFile {
    path: PathBuf,
    handle: Option<File>,
}

impl LaunchArgFile {
    fn wipe_and_remove(&mut self) {
        if let Some(mut file) = self.handle.take() {
            let can_wipe = file
                .metadata()
                .map(|m| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        m.nlink() == 1
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = m;
                        true
                    }
                })
                .unwrap_or(false);
            if can_wipe {
                if let Ok(len) = file.metadata().map(|m| m.len()) {
                    if len > 0 && file.seek(SeekFrom::Start(0)).is_ok() {
                        let zeros = [0u8; 8192];
                        let mut remaining = len.min(4 * 1024 * 1024);
                        while remaining > 0 {
                            let chunk = remaining.min(zeros.len() as u64) as usize;
                            if file.write_all(&zeros[..chunk]).is_err() {
                                break;
                            }
                            remaining -= chunk as u64;
                        }
                        let _ = file.flush();
                        let _ = file.sync_all();
                    }
                }
            }
            drop(file);
        }
        remove_regular_file(&self.path);
    }
}

impl Drop for LaunchArgFile {
    fn drop(&mut self) {
        self.wipe_and_remove();
    }
}

fn create_launch_argfile(path: &Path, content: &[u8]) -> AppResult<LaunchArgFile> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    // Arm the RAII guard immediately after create_new succeeds so partial writes are wiped & unlinked on error.
    let mut guard = LaunchArgFile {
        path: path.to_path_buf(),
        handle: Some(file),
    };
    if let Some(ref mut f) = guard.handle {
        f.write_all(content)?;
        f.flush()?;
    }
    Ok(guard)
}

fn cleanup_stale_launch_argfiles(
    args_dir: &Path,
    active_instance_ids: &HashSet<String>,
    max_age: Duration,
) -> usize {
    let Ok(dir_meta) = fs::symlink_metadata(args_dir) else {
        return 0;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return 0;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (dir_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return 0;
        }
    }
    let cutoff = std::time::SystemTime::now().checked_sub(max_age);
    let mut removed = 0usize;
    let Ok(entries) = fs::read_dir(args_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(instance_id) = fname
            .strip_prefix(".craftshelf-")
            .and_then(|rest| rest.strip_suffix(".args"))
        else {
            continue;
        };
        if active_instance_ids.contains(instance_id) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                continue;
            }
        }
        let is_stale = cutoff
            .and_then(|c| meta.modified().ok().map(|m| m <= c))
            .unwrap_or(true);
        if is_stale && remove_regular_file(&path) {
            removed += 1;
        }
    }
    removed
}

fn classify_game_exit(
    version_id: &str,
    result: &Result<Option<i32>, String>,
    user_stopped: bool,
) -> (Option<i32>, bool, String) {
    let exit_code = result.as_ref().ok().copied().flatten();
    if user_stopped {
        return (exit_code, false, format!("游戏 {version_id} 已手动停止"));
    }
    let crashed = exit_code != Some(0);
    let msg = match result {
        Ok(Some(0)) => format!("游戏 {version_id} 已正常退出"),
        Ok(Some(code)) => format!("游戏 {version_id} 异常退出（退出码 {code}），请查看日志"),
        Ok(None) => format!("游戏 {version_id} 已被强制终止"),
        Err(e) => format!("无法获取游戏 {version_id} 进程状态：{e}"),
    };
    (exit_code, crashed, msg)
}

pub struct RunningGameEntry {
    pub info: RunningGameInfo,
    pub child: Arc<Mutex<Child>>,
    pub user_stopped: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct RunningGameRegistry {
    entries: Mutex<HashMap<String, RunningGameEntry>>,
}

impl RunningGameRegistry {
    pub fn list(&self) -> Vec<RunningGameInfo> {
        self.entries
            .lock()
            .map(|m| m.values().map(|e| e.info.clone()).collect())
            .unwrap_or_default()
    }

    pub fn insert(&self, info: RunningGameInfo, child: Arc<Mutex<Child>>) {
        if let Ok(mut m) = self.entries.lock() {
            m.insert(
                info.instance_id.clone(),
                RunningGameEntry {
                    info,
                    child,
                    user_stopped: Arc::new(AtomicBool::new(false)),
                },
            );
        }
    }

    pub fn remove(&self, instance_id: &str) {
        let _ = self.remove_and_check_stopped(instance_id);
    }

    pub fn remove_and_check_stopped(&self, instance_id: &str) -> bool {
        self.entries
            .lock()
            .ok()
            .and_then(|mut m| m.remove(instance_id))
            .is_some_and(|e| e.user_stopped.load(Ordering::SeqCst))
    }

    pub fn is_user_stopped(&self, instance_id: &str) -> bool {
        self.entries
            .lock()
            .ok()
            .and_then(|m| {
                m.get(instance_id)
                    .map(|e| e.user_stopped.load(Ordering::SeqCst))
            })
            .unwrap_or(false)
    }

    pub fn stop(&self, instance_id: &str) -> AppResult<()> {
        let (child, user_stopped) = self
            .entries
            .lock()
            .map_err(|_| AppError::Other("进程注册表锁异常".into()))?
            .get(instance_id)
            .map(|e| (e.child.clone(), e.user_stopped.clone()))
            .ok_or_else(|| AppError::NotFound("该游戏实例未在运行或已退出".into()))?;
        let mut proc = child
            .lock()
            .map_err(|_| AppError::Other("游戏进程锁异常".into()))?;
        if proc.try_wait()?.is_some() {
            return Err(AppError::NotFound("该游戏实例已退出".into()));
        }
        proc.kill()?;
        // Only record user stop intent after confirming the process was still alive and kill() succeeded.
        user_stopped.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// Pure-Rust RFC 1321 MD5 implementation for standard Minecraft OfflinePlayer v3 UUIDs.
fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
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

    let mut msg = input.to_vec();
    let bit_len = (msg.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.chunks_exact(64) {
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
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

/// Deterministic Minecraft OfflinePlayer v3 UUID (matches Java `UUID.nameUUIDFromBytes("OfflinePlayer:" + name)`).
pub fn offline_player_uuid(player_name: &str) -> String {
    let mut hash = md5_digest(format!("OfflinePlayer:{player_name}").as_bytes());
    hash[6] = (hash[6] & 0x0f) | 0x30; // version 3
    hash[8] = (hash[8] & 0x3f) | 0x80; // RFC 4122 variant
    let h = hex::encode(hash);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

pub fn load_launch_profile(db: &Database) -> LaunchProfileConfig {
    let sys = env_detector::get_system_env_summary();
    let default_max = (sys.recommended_max_mb as u32).clamp(2048, 8192);
    let player_name = db
        .get_setting("launch_player_name")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Player".to_string());
    let max_memory_mb = db
        .get_setting("launch_max_memory_mb")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(default_max);
    let min_memory_mb = db
        .get_setting("launch_min_memory_mb")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(512);
    let java_path = db
        .get_setting("launch_java_path")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    let window_width = db
        .get_setting("launch_window_width")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1280);
    let window_height = db
        .get_setting("launch_window_height")
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(720);
    let extra_jvm_args = db
        .get_setting("launch_extra_jvm_args")
        .ok()
        .flatten()
        .unwrap_or_default();

    LaunchProfileConfig {
        player_name,
        max_memory_mb,
        min_memory_mb,
        java_path,
        window_width,
        window_height,
        extra_jvm_args,
    }
}

pub fn save_launch_profile(
    db: &Database,
    cfg: &LaunchProfileConfig,
) -> AppResult<LaunchProfileConfig> {
    let clean_name = cfg.player_name.trim();
    if clean_name.is_empty() {
        return Err(AppError::InvalidInput("玩家名称不能为空".into()));
    }
    let max_mem = cfg.max_memory_mb.clamp(512, 65536);
    let min_mem = cfg.min_memory_mb.clamp(256, max_mem);
    let w = cfg.window_width.clamp(640, 7680);
    let h = cfg.window_height.clamp(480, 4320);

    db.set_setting("launch_player_name", Some(clean_name))?;
    db.set_setting("launch_max_memory_mb", Some(&max_mem.to_string()))?;
    db.set_setting("launch_min_memory_mb", Some(&min_mem.to_string()))?;
    db.set_setting(
        "launch_java_path",
        cfg.java_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    )?;
    db.set_setting("launch_window_width", Some(&w.to_string()))?;
    db.set_setting("launch_window_height", Some(&h.to_string()))?;
    db.set_setting("launch_extra_jvm_args", Some(cfg.extra_jvm_args.trim()))?;

    Ok(load_launch_profile(db))
}

pub fn current_os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

/// Evaluate Mojang `rules` array for the current OS and feature flags.
pub fn rules_allow_current_os(rules: Option<&[Value]>, has_custom_resolution: bool) -> bool {
    rules_for_arch(rules, has_custom_resolution, std::env::consts::ARCH)
}

fn rules_for_arch(rules: Option<&[Value]>, has_custom_resolution: bool, arch: &str) -> bool {
    let Some(rules) = rules else {
        return true;
    };
    if rules.is_empty() {
        return true;
    }
    let os_name = current_os_name();

    let mut allowed = false;

    for rule in rules {
        let action = rule
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("allow");

        let mut matches = true;
        if let Some(os) = rule.get("os").and_then(|v| v.as_object()) {
            if let Some(req_os) = os.get("name").and_then(|v| v.as_str()) {
                if req_os != os_name {
                    matches = false;
                }
            }
            if let Some(req_arch) = os.get("arch").and_then(|v| v.as_str()) {
                if env_detector::normalize_arch(req_arch) != env_detector::normalize_arch(arch) {
                    matches = false;
                }
            }
        }
        if let Some(features) = rule.get("features").and_then(|v| v.as_object()) {
            for (k, v) in features {
                let want = v.as_bool().unwrap_or(false);
                let actual = match k.as_str() {
                    "has_custom_resolution" => has_custom_resolution,
                    _ => false,
                };
                if want != actual {
                    matches = false;
                }
            }
        }
        if matches {
            allowed = action == "allow";
        }
    }
    allowed
}

/// Convert Maven coordinate `group:artifact:version[:classifier][@ext]` to relative path under `libraries/`.
pub fn maven_name_to_rel_path(name: &str) -> Option<(String, String)> {
    let (coord, ext) = match name.split_once('@') {
        Some((c, e)) => (c, e),
        None => (name, "jar"),
    };
    let parts: Vec<&str> = coord.split(':').collect();
    if !(3..=4).contains(&parts.len())
        || parts.iter().any(|s| validate_version_id(s).is_err())
        || parts[0].split('.').any(|s| s.is_empty())
        || validate_version_id(ext).is_err()
    {
        return None;
    }
    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let version = parts[2];
    let classifier = parts.get(3).copied().unwrap_or("");

    let file_name = if classifier.is_empty() {
        format!("{artifact}-{version}.{ext}")
    } else {
        format!("{artifact}-{version}-{classifier}.{ext}")
    };
    let rel_path = format!("{group_path}/{artifact}/{version}/{file_name}");
    let dedup_key = format!("{}:{}:{}", parts[0], artifact, classifier);
    Some((rel_path, dedup_key))
}

/// Merge a child version JSON (e.g. Fabric/Forge/NeoForge with `inheritsFrom`) over its parent vanilla JSON.
pub fn merge_version_docs(parent: &Value, child: &Value) -> Value {
    merge_for_arch(parent, child, std::env::consts::ARCH)
}

fn merge_for_arch(parent: &Value, child: &Value, arch: &str) -> Value {
    let mut inherited = None;
    for patch in child["patches"].as_array().into_iter().flatten() {
        if let Some(kind @ ("forge" | "neoforge" | "fabric" | "quilt")) = patch["id"].as_str() {
            if installer::has_loader(parent, kind) {
                installer::remove_addon_from_version_doc(
                    inherited.get_or_insert_with(|| parent.clone()),
                    kind,
                );
            }
        }
    }
    let parent = inherited.as_ref().unwrap_or(parent);
    let mut merged = parent.clone();
    let Some(obj) = merged.as_object_mut() else {
        return child.clone();
    };

    // Scalar overrides from child
    for key in [
        "id",
        "mainClass",
        "minecraftArguments",
        "type",
        "assets",
        "assetIndex",
        "downloads",
        "javaVersion",
        "jar",
    ] {
        if key == "downloads" && child["downloads"]["client"].is_null() {
            continue;
        }
        if let Some(v) = child.get(key) {
            obj.insert(key.to_string(), v.clone());
        }
    }

    if let Some(patches) = child["patches"].as_array() {
        let mut all = patches.clone();
        all.extend(
            parent["patches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| !patches.iter().any(|v| v["id"] == p["id"]))
                .cloned(),
        );
        obj.insert("patches".into(), Value::Array(all));
    }
    if !obj.contains_key("jar") {
        if let Some(id) = parent["id"]
            .as_str()
            .or_else(|| child["inheritsFrom"].as_str())
        {
            obj.insert("jar".into(), json!(id));
        }
    }
    // Merge libraries: child first so newer library versions override parent
    let mut libs = Vec::new();
    let mut seen_keys = HashSet::new();
    for src in [child, parent] {
        if let Some(arr) = src.get("libraries").and_then(|v| v.as_array()) {
            for lib in arr {
                if !rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch) {
                    continue;
                }
                let key = lib
                    .get("name")
                    .and_then(|v| v.as_str())
                    .and_then(|n| maven_name_to_rel_path(n).map(|(_, k)| k));
                if let Some(k) = key {
                    let has_natives = lib.get("natives").is_some();
                    let full_key = if has_natives {
                        format!("{k}::natives")
                    } else {
                        k
                    };
                    if seen_keys.insert(full_key) {
                        libs.push(lib.clone());
                    }
                } else {
                    libs.push(lib.clone());
                }
            }
        }
    }
    obj.insert("libraries".to_string(), Value::Array(libs));

    // Merge arguments.jvm and arguments.game (parent + child)
    if parent.get("arguments").is_some() || child.get("arguments").is_some() {
        let mut jvm = Vec::new();
        let mut game = Vec::new();
        for src in [parent, child] {
            if let Some(arr) = src
                .get("arguments")
                .and_then(|a| a.get("jvm"))
                .and_then(|v| v.as_array())
            {
                jvm.extend(arr.iter().cloned());
            }
            if let Some(arr) = src
                .get("arguments")
                .and_then(|a| a.get("game"))
                .and_then(|v| v.as_array())
            {
                game.extend(arr.iter().cloned());
            }
        }
        obj.insert("arguments".to_string(), json!({ "jvm": jvm, "game": game }));
    }

    merged
}

async fn ensure_download(
    ctx: &DownloadContext,
    client: &Client,
    mirror: &str,
    dest: &Path,
    meta: &Value,
) -> AppResult<()> {
    if verified_cached(dest, meta)? {
        return Ok(());
    }
    let url = meta["url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::NotFound(format!("缺少有效文件和下载地址：{}", dest.display())))?;
    download(
        ctx,
        client,
        &urls_for(url, mirror),
        dest,
        meta,
        "",
        "",
        &|_| {},
        None,
    )
    .await
}

fn candidate_library_urls(lib: &Value, rel_path: &str, mirror: &str) -> Vec<String> {
    let mut official_urls = Vec::new();
    if let Some(u) = lib
        .get("downloads")
        .and_then(|d| d.get("artifact"))
        .and_then(|a| a.get("url"))
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
    {
        official_urls.push(u.to_string());
    }
    if let Some(base) = lib
        .get("url")
        .and_then(|u| u.as_str())
        .filter(|s| !s.is_empty())
    {
        let base_clean = base.trim_end_matches('/');
        official_urls.push(format!("{base_clean}/{rel_path}"));
    }
    // Standard Maven repositories by group prefix
    let name = lib.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if name.starts_with("net.fabricmc:") {
        official_urls.push(format!("https://maven.fabricmc.net/{rel_path}"));
    } else if name.starts_with("org.quiltmc:") {
        official_urls.push(format!(
            "https://maven.quiltmc.org/repository/release/{rel_path}"
        ));
    } else if name.starts_with("net.neoforged") {
        official_urls.push(format!("https://maven.neoforged.net/releases/{rel_path}"));
    } else if name.starts_with("net.minecraftforge") {
        official_urls.push(format!("https://maven.minecraftforge.net/{rel_path}"));
    }
    official_urls.push(format!("https://libraries.minecraft.net/{rel_path}"));
    official_urls.push(format!("https://repo1.maven.org/maven2/{rel_path}"));

    let mut mirror_urls = Vec::new();
    for u in &official_urls {
        let rewritten = installer::rewrite_url_for_mirror(u, "bmclapi");
        if rewritten != *u {
            mirror_urls.push(rewritten);
        }
    }
    mirror_urls.push(format!("{BMCLAPI_BASE}/maven/{rel_path}"));
    mirror_urls.push(format!(
        "https://maven.aliyun.com/repository/public/{rel_path}"
    ));
    mirror_urls.push(format!(
        "https://mirrors.cloud.tencent.com/nexus/repository/maven-public/{rel_path}"
    ));
    mirror_urls.push(format!(
        "https://repo.huaweicloud.com/repository/maven/{rel_path}"
    ));

    let ordered_groups: [&[String]; 2] = if mirror == "bmclapi" {
        [&mirror_urls, &official_urls]
    } else {
        [&official_urls, &mirror_urls]
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for group in ordered_groups {
        for url in group {
            if seen.insert(url.clone()) {
                out.push(url.clone());
            }
        }
    }
    super::mirror_router::rank_urls(out, mirror)
}

fn extract_natives_jar(jar_path: &Path, natives_dir: &Path) -> AppResult<()> {
    let file = File::open(jar_path)?;
    let mut archive = ZipArchive::new(file)?;
    fs::create_dir_all(natives_dir)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        if name.starts_with("META-INF/") || name.contains("..") {
            continue;
        }
        let lower = name.to_lowercase();
        let is_native = lower.ends_with(".dll")
            || lower.ends_with(".so")
            || lower.ends_with(".dylib")
            || lower.ends_with(".jnilib");
        if !is_native {
            continue;
        }
        let fname = Path::new(&name)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or(name);
        let dest = safe_join_under(natives_dir, &fname)?;
        if dest.exists() {
            continue;
        }
        let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
        std::io::copy(&mut entry, &mut File::create_new(&tmp.0)?)?;
        fs::rename(&tmp.0, dest)?;
    }
    Ok(())
}

/// Detect whether this Forge/NeoForge version needs its official installer processors run
/// (e.g. missing patched Minecraft client jar / srg jar in `libraries/`).
pub(crate) fn detect_missing_forge_processor(
    doc: &Value,
    root: &Path,
) -> AppResult<Option<(String, String, String)>> {
    let libs_dir = safe_join_under(root, "libraries")?;
    let libs = doc["libraries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();

    let mut loader_kind: Option<String> = None;
    let mut loader_ver: Option<String> = None;
    let mut mc_ver: Option<String> = None;

    if let Some(patches) = doc.get("patches").and_then(|p| p.as_array()) {
        for p in patches {
            let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let pv = p.get("version").and_then(|v| v.as_str()).unwrap_or("");
            match pid {
                "game" if !pv.is_empty() => mc_ver = Some(pv.to_string()),
                "neoforge" | "forge" if !pv.is_empty() && pv != "local" => {
                    loader_kind = Some(pid.to_string());
                    loader_ver = Some(pv.to_string());
                }
                _ => {}
            }
        }
    }

    if loader_kind.is_none() {
        for lib in libs {
            let name = lib.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let parts: Vec<&str> = name.split(':').collect();
            if parts.len() >= 3 {
                if parts[0] == "net.neoforged" && parts[1] == "neoforge" {
                    loader_kind = Some("neoforge".to_string());
                    loader_ver = Some(parts[2].to_string());
                } else if parts[0] == "net.minecraftforge"
                    && matches!(parts[1], "forge" | "fmlloader")
                {
                    loader_kind = Some("forge".to_string());
                    let v = parts[2];
                    if let Some((mc, fv)) = v.split_once('-') {
                        mc_ver.get_or_insert_with(|| mc.to_string());
                        loader_ver = Some(fv.to_string());
                    } else {
                        loader_ver = Some(v.to_string());
                    }
                }
            }
        }
    }

    let (Some(lk), Some(lv)) = (loader_kind, loader_ver) else {
        return Ok(None);
    };
    validate_version_id(&lv)?;
    let mc = mc_ver
        .or_else(|| doc["inheritsFrom"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let patch = doc["patches"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["id"] == lk))
        .unwrap_or(&Value::Null);
    let mut outputs = Vec::new();
    for output in patch["processorOutputs"].as_array().into_iter().flatten() {
        let rel = output
            .as_str()
            .ok_or_else(|| AppError::InvalidInput("无效的补丁输出路径".into()))?;
        outputs.push(rel.to_owned());
    }
    let mut patched = patch["hasPatchedOutput"] == true
        || outputs
            .iter()
            .any(|p| p.ends_with("-client.jar") || p.contains("minecraft-client-patched"));
    for lib in libs {
        let name = lib["name"].as_str().unwrap_or("");
        let artifact = &lib["downloads"]["artifact"];
        let client_jar = name.starts_with("net.neoforged:minecraft-client-patched:")
            || ((name.starts_with("net.neoforged:neoforge:")
                || name.starts_with("net.minecraftforge:forge:"))
                && name.ends_with(":client"));
        patched |= client_jar;
        if client_jar || name.starts_with("net.minecraft:client:") || artifact["url"] == "" {
            let rel = artifact["path"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| maven_name_to_rel_path(name).map(|m| m.0))
                .ok_or_else(|| AppError::InvalidInput(format!("非法补丁库：{name}")))?;
            if !verified(&safe_join_under(&libs_dir, &rel)?, artifact)? {
                return Ok(Some((lk, lv, mc)));
            }
        }
    }
    // Profiles predating processor metadata often list only the universal jar.
    if !patched && lk == "neoforge" {
        outputs.push(format!(
            "net/neoforged/neoforge/{lv}/neoforge-{lv}-client.jar"
        ));
    } else if !patched
        && lk == "forge"
        && (patch["processors"] == true
            || lv
                .split('.')
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .is_some_and(|major| major >= 26))
    {
        let mc = if mc.is_empty() {
            version_scanner::infer_mc_version(doc, "")
        } else {
            mc.clone()
        };
        validate_version_id(&mc)?;
        outputs.push(format!(
            "net/minecraftforge/forge/{mc}-{lv}/forge-{mc}-{lv}-client.jar"
        ));
    }
    for rel in outputs {
        let path = safe_join_under(&libs_dir, &rel)?;
        if !verified(&path, &Value::Null)? {
            return Ok(Some((lk, lv, mc)));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallerPhase {
    Starting,
    ClientJar,
    Libraries,
    Processors,
}

pub(crate) struct ForgeInstallerProgressTracker {
    loader_kind: String,
    expected_libs: usize,
    expected_processors: usize,
    seen_libs: usize,
    seen_processors: usize,
    phase: InstallerPhase,
    current_pct: usize,
    current_label: String,
}

impl ForgeInstallerProgressTracker {
    pub(crate) fn new(
        loader_kind: &str,
        loader_ver: &str,
        expected_libs: usize,
        expected_processors: usize,
    ) -> Self {
        Self {
            loader_kind: loader_kind.to_string(),
            expected_libs: expected_libs.max(1),
            expected_processors: expected_processors.max(1),
            seen_libs: 0,
            seen_processors: 0,
            phase: InstallerPhase::Starting,
            current_pct: 10,
            current_label: format!("正在启动 {loader_kind} {loader_ver} 补丁安装器..."),
        }
    }

    pub(crate) fn count_installer_work(ip: &Value, profile: &Value) -> (usize, usize) {
        let mut lib_names = HashSet::new();
        for doc in [ip, profile] {
            if let Some(arr) = doc.get("libraries").and_then(Value::as_array) {
                for lib in arr {
                    if let Some(name) = lib.get("name").and_then(Value::as_str) {
                        lib_names.insert(name.to_string());
                    }
                }
            }
        }
        let processors = ip
            .get("processors")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|p| {
                        !p.get("sides")
                            .and_then(Value::as_array)
                            .is_some_and(|sides| !sides.iter().any(|s| s == "client"))
                    })
                    .count()
            })
            .unwrap_or(0);
        (lib_names.len().max(1), processors.max(1))
    }

    /// Returns `(pct, label, detail, is_major_transition)` for a line emitted by the Forge/NeoForge installer.
    pub(crate) fn on_line(&mut self, raw: &str) -> Option<(usize, String, Option<String>, bool)> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed
                .chars()
                .all(|c| matches!(c, '=' | '-' | '*' | '_' | ' '))
        {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "file exists: checksum validated." {
            return None;
        }

        let detail = Some(truncate_chars(trimmed, 140));
        let mut major = false;

        if lower.contains("downloading minecraft client")
            || lower.contains("considering minecraft client jar")
        {
            self.phase = InstallerPhase::ClientJar;
            self.current_pct = self.current_pct.max(12);
            self.current_label = "正在准备 Minecraft 客户端核心文件...".to_string();
            major = true;
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "considering library ") {
            self.phase = InstallerPhase::Libraries;
            self.seen_libs += 1;
            let denom = self.expected_libs.max(self.seen_libs).max(1);
            let lib_pct = 14 + ((self.seen_libs.saturating_mul(40)) / denom).min(40);
            self.current_pct = self.current_pct.max(lib_pct);
            let short = short_maven_artifact(rest);
            self.current_label = format!(
                "正在校验/准备补丁依赖库 ({}/{})：{short}",
                self.seen_libs, denom
            );
        } else if let Some(rest) =
            strip_prefix_ignore_ascii_case(trimmed, "downloading library from ")
        {
            self.phase = InstallerPhase::Libraries;
            let denom = self.expected_libs.max(self.seen_libs).max(1);
            let shown = self.seen_libs.max(1);
            let lib_pct = 14 + ((shown.saturating_mul(40)) / denom).min(40);
            self.current_pct = self.current_pct.max(lib_pct);
            let fname = rest
                .trim()
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("library");
            self.current_label = format!("正在联网下载补丁依赖库 ({shown}/{denom})：{fname}");
            major = true;
        } else if lower.contains("building processors") || lower.contains("running processors") {
            self.phase = InstallerPhase::Processors;
            self.current_pct = self.current_pct.max(55);
            self.current_label = format!(
                "正在准备执行 {} 补丁处理器（共 {} 项）...",
                self.loader_kind, self.expected_processors
            );
            major = true;
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "mainclass:")
            .or_else(|| strip_prefix_ignore_ascii_case(trimmed, "main class:"))
        {
            self.phase = InstallerPhase::Processors;
            self.seen_processors += 1;
            let denom = self.expected_processors.max(self.seen_processors).max(1);
            let proc_pct = 56 + (((self.seen_processors - 1).saturating_mul(36)) / denom).min(36);
            self.current_pct = self.current_pct.max(proc_pct);
            let friendly = friendly_processor_name(rest.trim());
            self.current_label = format!(
                "正在执行补丁处理器 ({}/{})：{friendly}",
                self.seen_processors, denom
            );
            major = true;
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "task:") {
            self.phase = InstallerPhase::Processors;
            let friendly = friendly_task_name(rest.trim());
            let denom = self.expected_processors.max(self.seen_processors).max(1);
            let shown = self.seen_processors.max(1);
            let proc_pct = 56 + ((shown.saturating_mul(36)) / denom).min(37);
            self.current_pct = self.current_pct.max(proc_pct);
            self.current_label = format!("正在执行补丁处理器 ({shown}/{denom})：{friendly}");
            major = true;
        } else if lower.starts_with("patching ")
            || lower.starts_with("splitting ")
            || lower.starts_with("remapping ")
            || lower.starts_with("extracting ")
        {
            if self.phase == InstallerPhase::Processors {
                self.current_pct = (self.current_pct + 1).min(94);
            }
        }

        Some((self.current_pct, self.current_label.clone(), detail, major))
    }

    pub(crate) fn heartbeat(&self, total_elapsed_secs: u64) -> (usize, String) {
        let elapsed_str = format_elapsed_short(total_elapsed_secs);
        (
            self.current_pct,
            format!(
                "{}（后台处理中 · 已运行 {elapsed_str}）",
                self.current_label
            ),
        )
    }
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}…")
    } else {
        truncated
    }
}

fn short_maven_artifact(coord: &str) -> String {
    let parts: Vec<&str> = coord.trim().split(':').collect();
    match parts.as_slice() {
        [_, artifact, version, ..] => format!("{artifact}-{version}"),
        _ => truncate_chars(coord.trim(), 48),
    }
}

fn friendly_processor_name(main_class: &str) -> String {
    let simple = main_class.rsplit('.').next().unwrap_or(main_class);
    match simple {
        "ConsoleTool" => "客户端资源与映射处理 (ConsoleTool)".to_string(),
        "BinaryPatcher" | "Patcher" => "应用二进制补丁 (BinaryPatcher)".to_string(),
        "JarSplitter" => "拆分客户端核心 JAR (JarSplitter)".to_string(),
        "SpecialSource" | "AutoRenamingTool" | "Main" => format!("重映射客户端类 ({simple})"),
        "FatJarExec" | "InstallerTools" => format!("构建补丁产物 ({simple})"),
        other => other.to_string(),
    }
}

fn friendly_task_name(task: &str) -> String {
    let upper = task.trim().to_ascii_uppercase();
    match upper.as_str() {
        "DOWNLOAD_MOJMAPS" => "下载 Mojang 官方映射表".to_string(),
        "MERGE_MAPPING" | "MERGE_MAPPINGS" => "合并混淆映射表".to_string(),
        "BINPATCH" | "APPLY_PATCHES" => "应用客户端二进制补丁".to_string(),
        "EXTRACT_CLIENT" | "BUNDLER_EXTRACT" | "EXTRACT_SERVER" => "提取客户端核心资源".to_string(),
        "SPLIT_CLIENT" => "拆分客户端 JAR".to_string(),
        "MCP_DATA" | "DECOMPILE" => "处理反混淆数据".to_string(),
        _ => task.trim().to_string(),
    }
}

fn format_elapsed_short(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

fn is_download_mojmaps_processor(proc: &Value) -> bool {
    let Some(args) = proc.get("args").and_then(Value::as_array) else {
        return false;
    };
    if args.iter().any(|arg| {
        arg.as_str().is_some_and(|s| {
            strip_prefix_ignore_ascii_case(s, "--task=")
                .is_some_and(|v| v.eq_ignore_ascii_case("DOWNLOAD_MOJMAPS"))
        })
    }) {
        return true;
    }
    args.windows(2).any(|pair| {
        pair[0]
            .as_str()
            .is_some_and(|a| a.eq_ignore_ascii_case("--task"))
            && pair[1]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("DOWNLOAD_MOJMAPS"))
    })
}

fn patch_installer_jar_skip_mojmaps(jar_path: &Path) -> AppResult<bool> {
    let mut archive = ZipArchive::new(File::open(jar_path)?)?;
    let mut ip: Value = {
        let mut entry = archive.by_name("install_profile.json")?;
        serde_json::from_reader(&mut entry)?
    };
    let Some(processors) = ip.get_mut("processors").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let before = processors.len();
    processors.retain(|proc| !is_download_mojmaps_processor(proc));
    if processors.len() == before {
        return Ok(false);
    }
    let patched_bytes = serde_json::to_vec_pretty(&ip)?;

    let tmp = TempFile(jar_path.with_file_name(format!("{}.patch.tmp", Uuid::new_v4())));
    {
        let mut writer = zip::ZipWriter::new(File::create_new(&tmp.0)?);
        let json_opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name()?.into_owned();
            if name == "install_profile.json" {
                writer.start_file(&name, json_opts)?;
                writer.write_all(&patched_bytes)?;
            } else if entry.is_dir() {
                writer.add_directory(name, zip::write::SimpleFileOptions::default())?;
            } else {
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(entry.compression());
                writer.start_file(&name, opts)?;
                std::io::copy(&mut entry, &mut writer)?;
            }
        }
        writer.finish()?;
    }
    // Release file handle before replacing jar_path on Windows.
    drop(archive);
    fs::rename(&tmp.0, jar_path)?;
    Ok(true)
}

fn parse_http_proxy_host_port(raw: &str) -> Option<(String, u16)> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.trim();
    if host.is_empty() {
        return None;
    }
    let port = url.port_or_known_default()?;
    if port == 0 {
        return None;
    }
    Some((host.to_string(), port))
}

fn push_jvm_http_proxy_args(args: &mut Vec<String>, http: (&str, u16), https: (&str, u16)) {
    args.push(format!("-Dhttp.proxyHost={}", http.0));
    args.push(format!("-Dhttp.proxyPort={}", http.1));
    args.push(format!("-Dhttps.proxyHost={}", https.0));
    args.push(format!("-Dhttps.proxyPort={}", https.1));
    args.push("-Dhttp.nonProxyHosts=localhost|127.0.0.1".to_string());
}

fn build_jvm_proxy_args_with_system(
    policy: &crate::core::download_scheduler::DownloadPolicy,
    system_proxy: Option<(String, String)>,
) -> Vec<String> {
    use crate::core::download_scheduler::ProxyMode;
    match policy.proxy_mode {
        ProxyMode::Direct => Vec::new(),
        ProxyMode::System => {
            let mut args = vec!["-Djava.net.useSystemProxies=true".to_string()];
            if let Some((server, _rules)) =
                system_proxy.filter(|(_, rules)| !rules.split(';').any(|r| r.trim() == "*"))
            {
                let http_proxy = crate::core::marketplace::proxy_for(&server, "http")
                    .and_then(|u| parse_http_proxy_host_port(&u));
                let https_proxy = crate::core::marketplace::proxy_for(&server, "https")
                    .and_then(|u| parse_http_proxy_host_port(&u));
                let eff_http = http_proxy.clone().or_else(|| https_proxy.clone());
                let eff_https = https_proxy.or(http_proxy);
                if let (Some((h_host, h_port)), Some((s_host, s_port))) = (eff_http, eff_https) {
                    push_jvm_http_proxy_args(&mut args, (&h_host, h_port), (&s_host, s_port));
                }
            }
            args
        }
        ProxyMode::Custom => {
            let mut args = Vec::new();
            if let Some((host, port)) = policy
                .custom_proxy_url
                .as_deref()
                .and_then(parse_http_proxy_host_port)
            {
                push_jvm_http_proxy_args(&mut args, (&host, port), (&host, port));
            }
            args
        }
    }
}

fn build_jvm_proxy_args(policy: &crate::core::download_scheduler::DownloadPolicy) -> Vec<String> {
    build_jvm_proxy_args_with_system(policy, crate::core::marketplace::proxy_settings())
}

#[allow(clippy::too_many_arguments)]
async fn prepare_forge_installer_workspace<F>(
    ctx: &DownloadContext,
    root: &Path,
    libs: &Path,
    work: &Path,
    jar: &Path,
    ip: &Value,
    profile: &Value,
    bundled: &[(String, PathBuf)],
    outputs: &[String],
    mc_ver: &str,
    mirror: &str,
    keep_version_id: Option<&str>,
    on_progress: &Arc<F>,
) -> AppResult<bool>
where
    F: Fn(usize, String, Option<String>) + Send + Sync + 'static,
{
    ctx.checkpoint().await?;
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT_LAUNCHER)?;

    on_progress(
        6,
        "正在通过镜像预下载加载器依赖与映射表...".to_string(),
        None,
    );

    // 1. Seed libraries from local root cache or download via configured mirrors + proxy.
    let work_libs = safe_join_under(work, "libraries")?;
    fs::create_dir_all(&work_libs)?;
    let bundled_paths: HashSet<String> = bundled
        .iter()
        .filter_map(|(_, dest)| {
            dest.strip_prefix(libs)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect();
    let output_paths: HashSet<String> = outputs.iter().cloned().collect();
    let arch = std::env::consts::ARCH;
    let mut seen_rel: HashSet<String> = HashSet::new();
    let mut missing_lib_downloads: Vec<(PathBuf, Vec<String>, Value)> = Vec::new();

    for doc in [ip, profile] {
        for lib in doc["libraries"].as_array().into_iter().flatten() {
            if !rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch) {
                continue;
            }
            let name = lib["name"].as_str().unwrap_or("");
            let artifact = &lib["downloads"]["artifact"];
            if lib.get("natives").is_some() && artifact.is_null() {
                continue;
            }
            let rel = artifact["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| maven_name_to_rel_path(name).map(|m| m.0));
            let Some(rel) = rel else {
                continue;
            };
            if !seen_rel.insert(rel.clone()) {
                continue;
            }
            if bundled_paths.contains(&rel) || output_paths.contains(&rel) {
                continue;
            }
            let work_dest = safe_join_under(&work_libs, &rel)?;
            let root_src = safe_join_under(libs, &rel)?;
            if root_src.is_file() && verified_cached(&root_src, artifact)? {
                if let Some(parent) = work_dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&root_src, &work_dest)?;
                continue;
            }
            let has_empty_artifact_url = artifact
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|u| u.is_empty());
            let has_lib_url = lib
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|u| !u.is_empty());
            if has_empty_artifact_url && !has_lib_url {
                continue;
            }
            if !verified_cached(&work_dest, artifact)? {
                missing_lib_downloads.push((
                    work_dest,
                    candidate_library_urls(lib, &rel, mirror),
                    artifact.clone(),
                ));
            }
        }
    }

    if !missing_lib_downloads.is_empty() {
        let prog_libs = on_progress.clone();
        match download_resources(
            ctx,
            &client,
            missing_lib_downloads,
            "补丁依赖库",
            &move |done, total, msg| {
                let pct = 6 + ((done.saturating_mul(2)) / total.max(1)).min(2);
                prog_libs(pct, msg, None);
            },
        )
        .await
        {
            Ok(()) => {}
            Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
            Err(_) => {
                // Allow optional/unmirrored libraries to fall back to the installer itself.
            }
        }
    }
    ctx.checkpoint().await?;

    // 2. Seed vanilla <mc_ver>.json and <mc_ver>.jar into <work>/versions/<mc_ver>/.
    on_progress(
        8,
        format!("正在通过镜像预备 Minecraft {mc_ver} 核心文件与映射表..."),
        None,
    );

    let mojmaps_rel = ip
        .get("data")
        .and_then(|d| d.get("MOJMAPS"))
        .and_then(|m| m.get("client"))
        .and_then(Value::as_str)
        .and_then(|s| s.strip_prefix('[').and_then(|r| r.strip_suffix(']')))
        .and_then(|coord| maven_name_to_rel_path(coord).map(|(rel, _)| rel));

    let root_mc_dir = version_dir(root, mc_ver)?;
    let root_mc_json = safe_join_under(&root_mc_dir, &format!("{mc_ver}.json"))?;
    let local_vanilla: Option<Value> = if root_mc_json.is_file() {
        fs::read(&root_mc_json)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|doc| {
                let has_client = doc["downloads"]["client"]["url"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty());
                let has_mappings = mojmaps_rel.is_none()
                    || (doc["downloads"]["client_mappings"]["url"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty())
                        && doc["downloads"]["client_mappings"]["sha1"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty()));
                has_client && has_mappings
            })
    } else {
        None
    };

    let vanilla_doc = match local_vanilla {
        Some(doc) => doc,
        None => {
            ctx.checkpoint().await?;
            let versions =
                match installer::fetch_mc_versions(&client, mirror, Some((ctx, root))).await {
                    Ok(v) => v,
                    Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                    Err(_) => return Ok(false),
                };
            let Some(entry) = versions.into_iter().find(|v| v.id == mc_ver) else {
                return Ok(false);
            };
            match installer::fetch_json_cancellable(
                &client,
                &urls_for(&entry.url, mirror),
                Some((ctx, root)),
            )
            .await
            {
                Ok(doc) => doc,
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(_) => return Ok(false),
            }
        }
    };

    let work_mc_dir = safe_join_under(work, &format!("versions/{mc_ver}"))?;
    fs::create_dir_all(&work_mc_dir)?;
    let work_mc_json = safe_join_under(&work_mc_dir, &format!("{mc_ver}.json"))?;
    fs::write(&work_mc_json, serde_json::to_vec_pretty(&vanilla_doc)?)?;

    let client_meta = &vanilla_doc["downloads"]["client"];
    if client_meta.is_object() {
        let work_client_jar = safe_join_under(&work_mc_dir, &format!("{mc_ver}.jar"))?;
        let mut copied = false;
        let mut candidate_jars = vec![safe_join_under(&root_mc_dir, &format!("{mc_ver}.jar"))?];
        if let Some(keep_id) = keep_version_id {
            if validate_version_id(keep_id).is_ok() {
                if let Ok(keep_dir) = version_dir(root, keep_id) {
                    if let Ok(keep_jar) = safe_join_under(&keep_dir, &format!("{keep_id}.jar")) {
                        if !candidate_jars.contains(&keep_jar) {
                            candidate_jars.push(keep_jar);
                        }
                    }
                }
            }
        }
        for src_jar in candidate_jars {
            if src_jar.is_file() && verified(&src_jar, client_meta)? {
                fs::copy(&src_jar, &work_client_jar)?;
                copied = true;
                break;
            }
        }
        if !copied {
            match ensure_download(ctx, &client, mirror, &work_client_jar, client_meta).await {
                Ok(()) => {}
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(_) => {}
            }
        }
    }
    ctx.checkpoint().await?;

    // 3. Pre-download & SHA-1 verify client_mappings (MOJMAPS) and patch staging installer.jar
    // so installertools skips contacting launchermeta.mojang.com directly.
    let mappings_meta = vanilla_doc
        .get("downloads")
        .and_then(|d| d.get("client_mappings"))
        .filter(|m| {
            m.is_object()
                && m.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
                && m.get("sha1")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
        });

    let mut mojmaps_patched = false;
    if let (Some(mojmaps_rel), Some(mappings_meta)) = (mojmaps_rel, mappings_meta) {
        let work_mojmaps = safe_join_under(&work_libs, &mojmaps_rel)?;
        let root_mojmaps = safe_join_under(libs, &mojmaps_rel)?;
        let mut prepared = false;
        if root_mojmaps.is_file() && verified(&root_mojmaps, mappings_meta)? {
            if let Some(parent) = work_mojmaps.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&root_mojmaps, &work_mojmaps)?;
            prepared = true;
        } else {
            match ensure_download(ctx, &client, mirror, &work_mojmaps, mappings_meta).await {
                Ok(()) => prepared = true,
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Err(_) => {}
            }
        }
        if prepared && work_mojmaps.is_file() && verified(&work_mojmaps, mappings_meta)? {
            mojmaps_patched = patch_installer_jar_skip_mojmaps(jar)?;
        }
    }

    on_progress(
        9,
        "已完成镜像预下载，即将启动本地补丁处理器...".to_string(),
        None,
    );
    Ok(mojmaps_patched)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_forge_installer_headless<F>(
    ctx: &DownloadContext,
    java_exe: &str,
    root: &Path,
    loader_kind: &str,
    loader_ver: &str,
    mc_ver: &str,
    mirror: &str,
    keep_version_id: Option<&str>,
    existing_installer: Option<&Path>,
    on_progress: F,
) -> AppResult<()>
where
    F: Fn(usize, String, Option<String>) + Send + Sync + 'static,
{
    validate_version_id(loader_ver)?;
    validate_version_id(mc_ver)?;
    if !matches!(loader_kind, "forge" | "neoforge") {
        return Err(AppError::InvalidInput("不支持的加载器".into()));
    }
    ctx.checkpoint().await?;
    let on_progress = Arc::new(on_progress);
    let libs = safe_join_under(root, "libraries")?;
    // The official installer may overwrite an existing version of the same name.
    // Give it an isolated game root and import only regular library files.
    let stage = StagingDir::create(root)?;
    let work = std::path::absolute(&stage.0)?;
    fs::write(work.join("launcher_profiles.json"), r#"{"profiles":{}}"#)?;
    let jar = work.join("installer.jar");

    if let Some(src_installer) = existing_installer.filter(|p| p.is_file()) {
        on_progress(
            5,
            format!("已复用本地 {loader_kind} {loader_ver} 安装包，正在准备补丁环境..."),
            None,
        );
        fs::copy(src_installer, &jar)?;
    } else {
        on_progress(
            2,
            format!("正在下载 {loader_kind} {loader_ver} 补丁安装包..."),
            None,
        );
        let prog_dl = on_progress.clone();
        installer::download_verified_installer(
            ctx,
            root,
            loader_kind,
            mc_ver,
            loader_ver,
            mirror,
            &jar,
            "forge-installer",
            &format!("正在下载 {loader_kind} {loader_ver} 补丁安装包"),
            &move |evt| {
                let dl_pct = if evt.total > 0 {
                    (evt.current.saturating_mul(3) / evt.total).min(3)
                } else {
                    2
                };
                prog_dl(2 + dl_pct, evt.label, evt.detail);
            },
        )
        .await?;
    }
    ctx.checkpoint().await?;

    let (ip, profile) = installer::validate_downloaded_installer(&jar)?;
    if !ip.get("processors").is_some_and(Value::is_array) {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少 processors 处理器配置".into(),
        ));
    }
    installer::validate_installer_matches_target(
        &ip,
        &profile,
        loader_kind,
        mc_ver,
        Some(loader_ver),
    )?;
    validate_metadata_paths(root, &profile)?;
    validate_metadata_paths(root, &ip)?;
    let bundled = installer::bundled_artifacts(&ZipArchive::new(File::open(&jar)?)?, &libs, &ip)?;
    let outputs = installer::processor_outputs(&ip)?;
    let (expected_libs, mut expected_processors) =
        ForgeInstallerProgressTracker::count_installer_work(&ip, &profile);

    if prepare_forge_installer_workspace(
        ctx,
        root,
        &libs,
        &work,
        &jar,
        &ip,
        &profile,
        &bundled,
        &outputs,
        mc_ver,
        mirror,
        keep_version_id,
        &on_progress,
    )
    .await?
    {
        expected_processors = expected_processors.saturating_sub(1).max(1);
    }

    let jvm_proxy_args = build_jvm_proxy_args(&ctx.scheduler.policy());

    let java = java_exe.to_owned();
    let loader_kind_owned = loader_kind.to_owned();
    let loader_ver_owned = loader_ver.to_owned();
    let cancel_bg = ctx.cancel.clone();
    let pause_bg = ctx.pause.clone();
    ctx.checkpoint().await?;
    let prog_bg = on_progress.clone();

    tauri::async_runtime::spawn_blocking(move || -> AppResult<()> {
        let _stage = stage;
        let checkpoint = || -> AppResult<()> {
            while pause_bg.as_ref().is_some_and(|p| p.load(Ordering::Acquire))
                && !cancel_bg.load(Ordering::Acquire)
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            if cancel_bg.load(Ordering::Acquire) {
                return Err(AppError::Cancelled("已取消加载器安装".into()));
            }
            Ok(())
        };
        let log_path = work.join("install.log");
        let mut log_file = File::create_new(&log_path)?;

        let mut tracker = ForgeInstallerProgressTracker::new(
            &loader_kind_owned,
            &loader_ver_owned,
            expected_libs,
            expected_processors,
        );
        prog_bg(
            10,
            format!("正在启动 {loader_kind_owned} {loader_ver_owned} 补丁安装器..."),
            Some(format!(
                "待处理依赖约 {expected_libs} 项，补丁处理器 {expected_processors} 项"
            )),
        );

        let mut cmd = Command::new(java);
        cmd.current_dir(&work);
        for arg in &jvm_proxy_args {
            cmd.arg(arg);
        }
        cmd.arg("-jar")
            .arg(&jar)
            .arg("--installClient")
            .arg(&work)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        checkpoint()?;
        let mut child = cmd.spawn()?;

        let (tx, rx) = mpsc::channel::<String>();
        let stdout_handle = child.stdout.take().map(|out| {
            let tx_c = tx.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    if tx_c.send(line).is_err() {
                        break;
                    }
                }
            })
        });
        let stderr_handle = child.stderr.take().map(|err| {
            let tx_c = tx.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    if tx_c.send(line).is_err() {
                        break;
                    }
                }
            })
        });
        drop(tx);

        let start = Instant::now();
        let mut last_emit = Instant::now();
        let mut last_line_emit = Instant::now() - Duration::from_secs(1);

        let drain_lines = |rx: &mpsc::Receiver<String>,
                           log_file: &mut File,
                           tracker: &mut ForgeInstallerProgressTracker,
                           last_emit: &mut Instant,
                           last_line_emit: &mut Instant| {
            let mut deferred: Option<(usize, String, Option<String>)> = None;
            while let Ok(line) = rx.try_recv() {
                let _ = writeln!(log_file, "{line}");
                if let Some((pct, label, detail, major)) = tracker.on_line(&line) {
                    if major || last_line_emit.elapsed() >= Duration::from_millis(120) {
                        prog_bg(pct, label, detail);
                        *last_emit = Instant::now();
                        *last_line_emit = Instant::now();
                        deferred = None;
                    } else {
                        deferred = Some((pct, label, detail));
                    }
                }
            }
            if let Some((pct, label, detail)) = deferred {
                if last_line_emit.elapsed() >= Duration::from_millis(120) {
                    prog_bg(pct, label, detail);
                    *last_emit = Instant::now();
                    *last_line_emit = Instant::now();
                }
            }
        };

        let status = loop {
            drain_lines(
                &rx,
                &mut log_file,
                &mut tracker,
                &mut last_emit,
                &mut last_line_emit,
            );

            if cancel_bg.load(Ordering::Acquire) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(AppError::Cancelled("已取消加载器安装".into()));
            }

            if let Some(st) = child.try_wait()? {
                break st;
            }

            if start.elapsed() > Duration::from_secs(600) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }
                return Err(AppError::Other("加载器安装超时（10 分钟）".into()));
            }

            if last_emit.elapsed() >= Duration::from_secs(2) {
                let (pct, label) = tracker.heartbeat(start.elapsed().as_secs());
                prog_bg(pct, label, None);
                last_emit = Instant::now();
            }

            std::thread::sleep(Duration::from_millis(150));
        };

        if let Some(h) = stdout_handle {
            let _ = h.join();
        }
        if let Some(h) = stderr_handle {
            let _ = h.join();
        }
        drain_lines(
            &rx,
            &mut log_file,
            &mut tracker,
            &mut last_emit,
            &mut last_line_emit,
        );
        let _ = log_file.flush();
        drop(log_file);
        drop(cmd);

        if !status.success() {
            let bytes = fs::read(&log_path)?;
            let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(1200)..]);
            return Err(AppError::Other(format!(
                "加载器补丁安装失败（{status}）：{tail}"
            )));
        }

        prog_bg(95, "正在校验补丁产物并写入游戏运行库...".to_string(), None);
        let source = safe_join_under(&work, "libraries")?;
        for rel in outputs {
            if !verified(&safe_join_under(&source, &rel)?, &Value::Null)? {
                return Err(AppError::Other(format!("安装器未生成 {rel}")));
            }
        }

        let mut files_to_copy = Vec::new();
        for entry in walkdir::WalkDir::new(&source).follow_links(false) {
            let entry = entry.map_err(|e| AppError::Other(e.to_string()))?;
            if entry.file_type().is_file() {
                files_to_copy.push(entry.into_path());
            }
        }
        let total_files = files_to_copy.len().max(1);
        for (idx, src_path) in files_to_copy.into_iter().enumerate() {
            checkpoint()?;
            let rel = src_path
                .strip_prefix(&source)
                .map_err(|e| AppError::Other(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let src = safe_join_under(&source, &rel)?;
            let dest = safe_join_under(&libs, &rel)?;
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p)?;
            }
            let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
            fs::rename(src, &tmp.0)?;
            fs::rename(&tmp.0, dest)?;
            if idx % 10 == 0 || idx + 1 == total_files {
                let copy_pct = 95 + (((idx + 1).saturating_mul(4)) / total_files).min(4);
                prog_bg(
                    copy_pct,
                    format!("正在写入补丁运行库 ({}/{total_files})...", idx + 1),
                    None,
                );
            }
        }
        prog_bg(
            100,
            format!("{loader_kind_owned} {loader_ver_owned} 补丁运行库初始化完成"),
            None,
        );
        Ok(())
    })
    .await
    .map_err(|e| AppError::Other(format!("安装器线程异常：{e}")))?
}

pub(crate) fn pick_best_java(
    db: &Database,
    data_dir: &Path,
    mc_version: &str,
    explicit_java: Option<&str>,
    doc: &Value,
) -> AppResult<JavaRuntime> {
    if let Some(path) = explicit_java.map(str::trim).filter(|p| !p.is_empty()) {
        return env_detector::probe_java_executable(Path::new(path), "用户指定")
            .ok_or_else(|| AppError::InvalidInput(format!("指定的 Java 无效或无法识别：{path}")));
    }
    let default = env_detector::resolve_default_java_path(db, data_dir)?;
    let major = doc["javaVersion"]["majorVersion"]
        .as_u64()
        .and_then(|m| u32::try_from(m).ok());
    // Fast path: if default Java is configured and satisfies this MC version, skip full disk/registry scan
    if let Some(def_path) = default.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(rt) = env_detector::probe_java_executable(Path::new(def_path), "默认 Java") {
            let quick = env_detector::check_java_requirement(
                mc_version,
                std::slice::from_ref(&rt),
                Some(def_path),
                major,
            );
            if quick.status == "ok" {
                return Ok(rt);
            }
        }
    }
    let runtimes = env_detector::detect_java_runtimes_with_managed(
        &db.list_custom_javas()?,
        &db.list_managed_javas()?,
        data_dir,
    );
    let compat =
        env_detector::check_java_requirement(mc_version, &runtimes, default.as_deref(), major);
    runtimes
        .into_iter()
        .find(|r| Some(&r.path) == compat.matched_java_path.as_ref())
        .ok_or(AppError::InvalidInput(compat.message))
}

fn is_jpms_module_spec(arg: &str) -> bool {
    if arg.is_empty() || arg.starts_with('-') {
        return false;
    }
    let Some((lhs, target)) = arg.split_once('=') else {
        return false;
    };
    let Some((module, pkg)) = lhs.split_once('/') else {
        return false;
    };
    if module.is_empty() || pkg.is_empty() || target.is_empty() {
        return false;
    }
    let valid_ident = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    let valid_target = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b','))
    };
    valid_ident(module) && valid_ident(pkg) && valid_target(target)
}

/// Auto-repair orphaned JPMS module flags (`<module>/<pkg>=<target>` missing their preceding
/// `--add-opens` / `--add-exports` / `--add-reads`) left behind by older buggy version.json merges.
pub fn repair_orphaned_jpms_args(args: Vec<String>) -> Vec<String> {
    let mut repaired = Vec::with_capacity(args.len());
    let mut last_jpms_flag: &str = "--add-opens";

    for arg in args {
        match arg.as_str() {
            "--add-opens" => last_jpms_flag = "--add-opens",
            "--add-exports" => last_jpms_flag = "--add-exports",
            "--add-reads" => last_jpms_flag = "--add-reads",
            _ => {
                if is_jpms_module_spec(&arg) {
                    let prev_is_jpms_flag = matches!(
                        repaired.last().map(String::as_str),
                        Some("--add-opens" | "--add-exports" | "--add-reads")
                    );
                    if !prev_is_jpms_flag {
                        repaired.push(last_jpms_flag.to_string());
                    }
                }
            }
        }
        repaired.push(arg);
    }

    repaired
}

fn expand_arg_items(
    items: &[Value],
    vars: &HashMap<&str, String>,
    has_custom_resolution: bool,
    arch: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Value::String(s) => out.push(substitute_vars(s, vars)),
            Value::Object(map) => {
                let rules = map
                    .get("rules")
                    .and_then(|r| r.as_array())
                    .map(|v| v.as_slice());
                if !rules_for_arch(rules, has_custom_resolution, arch) {
                    continue;
                }
                match map.get("value") {
                    Some(Value::String(s)) => out.push(substitute_vars(s, vars)),
                    Some(Value::Array(arr)) => {
                        for v in arr {
                            if let Some(s) = v.as_str() {
                                out.push(substitute_vars(s, vars));
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

fn substitute_vars(template: &str, vars: &HashMap<&str, String>) -> String {
    let mut result = template.to_string();
    for (k, v) in vars {
        let needle = format!("${{{k}}}");
        if result.contains(&needle) {
            result = result.replace(&needle, v);
        }
    }
    result
}

pub(crate) async fn ensure_injector(
    ctx: &DownloadContext,
    db: &Database,
    storage: &CasStorage,
) -> AppResult<authlib_injector::InstalledAuthlibMeta> {
    storage.ensure_writable()?;
    let _reservation = storage.reserve_install()?;
    let mirror = db.get_setting("download_mirror")?;
    let prefer_mirror = mirror.as_deref().unwrap_or("bmclapi") == "bmclapi";
    authlib_injector::ensure_authlib_injector(ctx, storage.data_dir(), prefer_mirror, false).await
}

fn external_secret(value: Option<&str>) -> AppResult<String> {
    value
        .and_then(|enc| auth_crypto::decrypt_secret(enc).ok())
        .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
        .ok_or_else(|| AppError::Other("无法读取外置登录凭证，请重新登录".into()))
}

fn external_root(account: &AccountRecord) -> AppResult<&str> {
    account
        .auth_server_url
        .as_deref()
        .filter(|_| account.account_type == "yggdrasil")
        .ok_or_else(|| AppError::InvalidInput("外置账号或认证服务器地址无效，请重新登录".into()))
}

pub(crate) async fn ensure_yggdrasil_session(
    db: &Database,
    storage: &CasStorage,
    id: &str,
) -> AppResult<AccountRecord> {
    storage.ensure_writable()?;
    let account = db
        .get_account_record(id)?
        .ok_or_else(|| AppError::NotFound("未找到外置账号".into()))?;
    let root = external_root(&account)?;
    let access = external_secret(account.mc_access_token_enc.as_deref())?;
    let client = external_secret(account.client_token_enc.as_deref())?;
    if yggdrasil_auth::validate(root, &access, &client)
        .await
        .map_err(|_| AppError::Other("无法校验外置登录凭证，请检查网络和认证服务器".into()))?
    {
        storage.ensure_writable()?;
        return Ok(account);
    }
    storage.ensure_writable()?;
    let renewed = yggdrasil_auth::refresh(root, &access, &client, None)
        .await
        .map_err(|_| AppError::Other("外置登录续期失败，请检查网络或重新登录".into()))?;
    let new_access = external_secret(Some(&renewed.access_token_enc))?;
    if renewed
        .selected_profile
        .as_ref()
        .is_some_and(|p| p.exposes_secret(&access) || p.exposes_secret(&new_access))
    {
        return Err(AppError::Other("认证服务器返回了不安全的角色信息".into()));
    }
    let _guard = storage.begin_write()?;
    db.update_yggdrasil_tokens(&account, &renewed)
}

fn redact_game_line(line: &str, token: &str) -> String {
    if token.is_empty() {
        line.to_owned()
    } else {
        line.replace(token, "<redacted>")
    }
}

/// Resolved authentication payload passed into Minecraft JVM/game argument expansion.
#[derive(Clone)]
pub struct LaunchAuthContext {
    pub player_name: String,
    pub uuid_arg: String,
    pub access_token: String,
    pub auth_session: String,
    pub user_type: String,
    pub xuid: String,
    pub client_id: String,
    pub account_type: String,
    agent_args: Vec<String>,
}

impl LaunchAuthContext {
    pub fn offline(player_name: impl Into<String>, player_uuid: impl Into<String>) -> Self {
        Self {
            player_name: player_name.into(),
            uuid_arg: player_uuid.into(),
            access_token: "0".to_string(),
            auth_session: "0".to_string(),
            user_type: "legacy".to_string(),
            xuid: "0".to_string(),
            client_id: "0".to_string(),
            account_type: "offline".to_string(),
            agent_args: Vec::new(),
        }
    }

    pub fn microsoft(
        player_name: impl Into<String>,
        uuid_hex: impl Into<String>,
        access_token: impl Into<String>,
        xuid: impl Into<String>,
        client_id: impl Into<String>,
    ) -> Self {
        let uuid_str = uuid_hex.into();
        let token_str = access_token.into();
        let auth_session = format!("token:{token_str}:{uuid_str}");
        Self {
            player_name: player_name.into(),
            uuid_arg: uuid_str,
            access_token: token_str,
            auth_session,
            user_type: "msa".to_string(),
            xuid: xuid.into(),
            client_id: client_id.into(),
            account_type: "microsoft".to_string(),
            agent_args: Vec::new(),
        }
    }

    pub(crate) fn yggdrasil(account: &AccountRecord, jar_path: &Path) -> AppResult<Self> {
        let api_root = external_root(account)?;
        let agent_args = authlib_injector::build_authlib_jvm_args(
            jar_path,
            api_root,
            account.prefetched_meta_b64.as_deref(),
        )?;
        let uuid_arg = ms_auth::strip_uuid_dashes(&account.uuid)?;
        let access_token = external_secret(account.mc_access_token_enc.as_deref())?;
        Ok(Self {
            player_name: account.username.clone(),
            auth_session: format!("token:{access_token}:{uuid_arg}"),
            uuid_arg,
            access_token,
            user_type: "mojang".into(),
            xuid: "0".into(),
            client_id: "0".into(),
            account_type: "yggdrasil".into(),
            agent_args,
        })
    }
}

pub fn build_jvm_and_game_args(
    doc: &Value,
    root: &Path,
    ver_dir: &Path,
    version_id: &str,
    game_dir: &Path,
    natives_dir: &Path,
    classpath_str: &str,
    player_name: &str,
    player_uuid: &str,
    max_memory_mb: u32,
    min_memory_mb: u32,
    window_width: u32,
    window_height: u32,
    extra_jvm_args: &str,
) -> AppResult<(String, Vec<String>)> {
    let auth = LaunchAuthContext::offline(player_name, player_uuid);
    build_jvm_and_game_args_with_auth(
        doc,
        root,
        ver_dir,
        version_id,
        game_dir,
        natives_dir,
        classpath_str,
        &auth,
        max_memory_mb,
        min_memory_mb,
        window_width,
        window_height,
        extra_jvm_args,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_jvm_and_game_args_with_auth(
    doc: &Value,
    root: &Path,
    ver_dir: &Path,
    version_id: &str,
    game_dir: &Path,
    natives_dir: &Path,
    classpath_str: &str,
    auth: &LaunchAuthContext,
    max_memory_mb: u32,
    min_memory_mb: u32,
    window_width: u32,
    window_height: u32,
    extra_jvm_args: &str,
) -> AppResult<(String, Vec<String>)> {
    build_for_arch(
        doc,
        root,
        ver_dir,
        version_id,
        game_dir,
        natives_dir,
        classpath_str,
        auth,
        max_memory_mb,
        min_memory_mb,
        window_width,
        window_height,
        extra_jvm_args,
        std::env::consts::ARCH,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_for_arch(
    doc: &Value,
    root: &Path,
    ver_dir: &Path,
    version_id: &str,
    game_dir: &Path,
    natives_dir: &Path,
    classpath_str: &str,
    auth: &LaunchAuthContext,
    max_memory_mb: u32,
    min_memory_mb: u32,
    window_width: u32,
    window_height: u32,
    extra_jvm_args: &str,
    arch: &str,
) -> AppResult<(String, Vec<String>)> {
    let main_class = doc
        .get("mainClass")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::Other("版本 JSON 缺少 mainClass 字段".into()))?
        .to_string();

    validate_version_id(version_id)?;
    let assets_dir = safe_join_under(root, "assets")?;
    let libraries_dir = safe_join_under(root, "libraries")?;
    let assets_index_name = doc
        .get("assetIndex")
        .and_then(|a| a.get("id"))
        .and_then(|v| v.as_str())
        .or_else(|| doc.get("assets").and_then(|v| v.as_str()))
        .unwrap_or("legacy")
        .to_string();
    validate_version_id(&assets_index_name)?;
    let version_type = doc
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("release")
        .to_string();
    let cp_sep = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", auth.player_name.clone());
    vars.insert("arch", arch_bits(arch).into());
    vars.insert("version_name", version_id.to_string());
    vars.insert("game_directory", game_dir.to_string_lossy().to_string());
    vars.insert("assets_root", assets_dir.to_string_lossy().to_string());
    vars.insert("game_assets", assets_dir.to_string_lossy().to_string());
    vars.insert("assets_index_name", assets_index_name);
    vars.insert("auth_uuid", auth.uuid_arg.clone());
    vars.insert("auth_access_token", auth.access_token.clone());
    vars.insert("auth_session", auth.auth_session.clone());
    vars.insert("user_type", auth.user_type.clone());
    vars.insert("version_type", version_type);
    vars.insert("user_properties", "{}".to_string());
    vars.insert("clientid", auth.client_id.clone());
    vars.insert("auth_xuid", auth.xuid.clone());
    vars.insert(
        "natives_directory",
        natives_dir.to_string_lossy().to_string(),
    );
    vars.insert("launcher_name", "CraftShelf".to_string());
    vars.insert(
        "launcher_version",
        crate::core::app_config::APP_VERSION.to_string(),
    );
    vars.insert("classpath", classpath_str.to_string());
    vars.insert(
        "library_directory",
        libraries_dir.to_string_lossy().to_string(),
    );
    vars.insert("classpath_separator", cp_sep.to_string());
    vars.insert("resolution_width", window_width.to_string());
    vars.insert("resolution_height", window_height.to_string());

    let _ = ver_dir;
    let has_custom_res = window_width > 0 && window_height > 0;

    let mut args: Vec<String> = vec![
        format!("-Xms{min_memory_mb}M"),
        format!("-Xmx{max_memory_mb}M"),
        "-XX:+UseG1GC".to_string(),
        "-XX:-UseAdaptiveSizePolicy".to_string(),
        "-XX:-OmitStackTraceInFastThrow".to_string(),
        "-Dfile.encoding=UTF-8".to_string(),
        "-Dstdout.encoding=UTF-8".to_string(),
        "-Dstderr.encoding=UTF-8".to_string(),
    ];

    args.extend(split_arguments(extra_jvm_args)?);

    // JVM arguments from version.json (or standard fallback for legacy pre-1.13 versions)
    if let Some(jvm_items) = doc
        .get("arguments")
        .and_then(|a| a.get("jvm"))
        .and_then(|v| v.as_array())
    {
        let expanded =
            repair_orphaned_jpms_args(expand_arg_items(jvm_items, &vars, has_custom_res, arch));
        let has_cp = expanded.iter().any(|a| a == "-cp" || a == "-classpath");
        let has_lib_path = expanded
            .iter()
            .any(|a| a.starts_with("-Djava.library.path="));
        if !has_lib_path {
            args.push(format!(
                "-Djava.library.path={}",
                natives_dir.to_string_lossy()
            ));
        }
        args.extend(expanded);
        if !has_cp {
            args.push("-cp".to_string());
            args.push(classpath_str.to_string());
        }
    } else {
        args.push(format!(
            "-Djava.library.path={}",
            natives_dir.to_string_lossy()
        ));
        args.push("-Dminecraft.launcher.brand=CraftShelf".to_string());
        args.push(format!(
            "-Dminecraft.launcher.version={}",
            crate::core::app_config::APP_VERSION
        ));
        args.push("-cp".to_string());
        args.push(classpath_str.to_string());
    }

    args.extend_from_slice(&auth.agent_args);
    args.push(main_class.clone());

    // Game arguments
    if let Some(game_items) = doc
        .get("arguments")
        .and_then(|a| a.get("game"))
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        args.extend(expand_arg_items(game_items, &vars, has_custom_res, arch));
    } else if let Some(mc_args) = doc.get("minecraftArguments").and_then(|v| v.as_str()) {
        for tok in split_arguments(mc_args)? {
            args.push(substitute_vars(&tok, &vars));
        }
        if has_custom_res {
            args.push("--width".to_string());
            args.push(window_width.to_string());
            args.push("--height".to_string());
            args.push(window_height.to_string());
        }
    }

    Ok((main_class, args))
}

fn arch_bits(arch: &str) -> &'static str {
    if env_detector::normalize_arch(arch) == "x86" {
        "32"
    } else {
        "64"
    }
}

fn split_arguments(raw: &str) -> AppResult<Vec<String>> {
    let mut chars = raw.chars().peekable();
    let mut quote = None;
    let mut started = false;
    let mut token = String::new();
    let mut out = Vec::new();
    while let Some(c) = chars.next() {
        if quote.is_none() && c.is_whitespace() {
            if started {
                out.push(std::mem::take(&mut token));
                started = false;
            }
            continue;
        }
        started = true;
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c == '\\'
            && quote != Some('\'')
            && chars
                .peek()
                .is_some_and(|&n| n == '"' || (quote.is_none() && (n == '\'' || n.is_whitespace())))
        {
            if let Some(n) = chars.next() {
                token.push(n);
            }
        } else {
            token.push(c);
        }
    }
    if quote.is_some() {
        return Err(AppError::InvalidInput("启动参数的引号未闭合".into()));
    }
    if started {
        out.push(token);
    }
    Ok(out)
}

fn quote_java_argfile_token(arg: &str) -> String {
    let escaped = arg
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn write_classpath_jar(path: &Path, entries: &[PathBuf]) -> AppResult<()> {
    let mut urls = Vec::new();
    for path in entries {
        let url = reqwest::Url::from_file_path(std::path::absolute(path)?)
            .map_err(|_| AppError::InvalidInput(format!("无效的类路径：{}", path.display())))?;
        urls.push(url.to_string());
    }
    let mut jar = zip::ZipWriter::new(File::create_new(path)?);
    jar.start_file(
        "META-INF/MANIFEST.MF",
        zip::write::SimpleFileOptions::default(),
    )?;
    jar.write_all(b"Manifest-Version: 1.0\r\n")?;
    let header = format!("Class-Path: {}", urls.join(" "));
    for (idx, chunk) in header.as_bytes().chunks(69).enumerate() {
        if idx > 0 {
            jar.write_all(b" ")?;
        }
        jar.write_all(chunk)?;
        jar.write_all(b"\r\n")?;
    }
    jar.write_all(b"\r\n")?;
    jar.finish()?;
    Ok(())
}

pub(crate) fn validate_metadata_paths(root: &Path, doc: &Value) -> AppResult<()> {
    if !doc.is_object() {
        return Err(AppError::InvalidInput("无效版本配置".into()));
    }
    for field in [
        doc.get("jar"),
        doc.get("inheritsFrom"),
        doc["assetIndex"].get("id"),
    ]
    .into_iter()
    .flatten()
    {
        validate_version_id(field.as_str().unwrap_or(""))?;
    }
    let libs = safe_join_under(root, "libraries")?;
    for lib in doc["libraries"].as_array().into_iter().flatten() {
        let downloads = &lib["downloads"];
        for item in downloads.get("artifact").into_iter().chain(
            downloads["classifiers"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.values()),
        ) {
            if let Some(path) = item.get("path") {
                safe_join_under(&libs, path.as_str().unwrap_or(""))?;
            }
        }
    }
    Ok(())
}

async fn resolve_versions(
    ctx: &DownloadContext,
    client: &Client,
    root: &Path,
    id: &str,
    child: Value,
    mirror: &str,
) -> AppResult<Vec<Value>> {
    let mut seen = HashSet::from([id.to_lowercase()]);
    let mut docs = vec![child];
    while let Some(parent) = docs
        .last()
        .and_then(|doc| doc["inheritsFrom"].as_str())
        .map(str::to_owned)
    {
        if !seen.insert(parent.to_lowercase()) {
            return Err(AppError::InvalidInput(format!(
                "检测到版本循环继承：{parent}"
            )));
        }
        if docs.len() > 5 {
            return Err(AppError::InvalidInput("版本继承超过 5 层".into()));
        }
        let path = safe_join_under(&version_dir(root, &parent)?, &format!("{parent}.json"))?;
        let mut doc: Value = if path.is_file() {
            serde_json::from_slice(&fs::read(path)?)?
        } else {
            ctx.checkpoint().await?;
            let entry = installer::fetch_mc_versions(client, mirror, Some((ctx, root)))
                .await?
                .into_iter()
                .find(|v| v.id == parent)
                .ok_or_else(|| AppError::NotFound(format!("缺少父版本配置：{parent}")))?;
            installer::fetch_json_cancellable(
                client,
                &urls_for(&entry.url, mirror),
                Some((ctx, root)),
            )
            .await?
        };
        if !doc.is_object() {
            return Err(AppError::InvalidInput(format!("无效父版本：{parent}")));
        }
        doc["id"] = json!(parent);
        docs.push(doc);
    }
    for doc in &docs {
        validate_metadata_paths(root, doc)?;
    }
    docs.reverse();
    Ok(docs)
}

async fn download_resources(
    ctx: &DownloadContext,
    client: &Client,
    pending: Vec<(PathBuf, Vec<String>, Value)>,
    label: &str,
    emit_prog: &(impl Fn(usize, usize, String) + Sync),
) -> AppResult<()> {
    let total = pending.len();
    if total == 0 {
        return Ok(());
    }
    let report = |done| {
        emit_prog(
            done,
            total,
            format!("正在补全{label} ({done} / {total})..."),
        )
    };
    report(0);
    // Keep polling the entire batch on pause so every scheduled transfer
    // can return its permit before waiting for resume.
    let mut work = stream::iter(pending.into_iter().map(|(path, urls, meta)| async move {
        download(ctx, client, &urls, &path, &meta, "", "", &|_| {}, None).await
    }))
    .buffer_unordered(crate::core::download_scheduler::MAX_CONCURRENCY);
    let mut last = Instant::now();
    let mut failed = 0;
    let mut preview = Vec::new();
    let mut done = 0;
    while let Some(result) = work.next().await {
        if ctx.cancel.load(Ordering::Acquire) {
            return Err(AppError::Cancelled("资源补全已取消".into()));
        }
        if let Err(err) = result {
            failed += 1;
            if preview.len() < 3 {
                preview.push(err.to_string());
            }
        }
        done += 1;
        if done == total || last.elapsed() >= Duration::from_millis(200) {
            report(done);
            last = Instant::now();
        }
    }
    ctx.checkpoint().await?;
    if failed > 0 {
        return Err(AppError::Other(format!(
            "{failed} 个{label}补全失败：{}",
            preview.join("；")
        )));
    }
    Ok(())
}

pub(crate) async fn prepare_resources(
    ctx: &DownloadContext,
    client: &Client,
    root: &Path,
    doc: &Value,
    mirror: &str,
    arch: &str,
    emit_prog: impl Fn(usize, usize, String) + Sync,
) -> AppResult<(Vec<PathBuf>, Vec<PathBuf>)> {
    ctx.checkpoint().await?;
    let libs_dir = safe_join_under(root, "libraries")?;
    let mut classpath_entries: Vec<PathBuf> = Vec::new();
    let mut seen_cp: HashSet<String> = HashSet::new();
    let mut missing_downloads = Vec::new();
    let mut native_jars_to_extract = Vec::new();
    let mut seen_natives = HashSet::new();
    let os = current_os_name();
    for lib in doc["libraries"].as_array().into_iter().flatten() {
        if !rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch) {
            continue;
        }
        let name = lib["name"].as_str().unwrap_or("");
        let artifact = &lib["downloads"]["artifact"];
        if let Some(cls) = name.split(':').nth(3).filter(|s| s.starts_with("natives-")) {
            let required = if cls.ends_with("-arm64") || cls.ends_with("-aarch64") {
                Some("arm64")
            } else if cls.ends_with("-x86") {
                Some("x86")
            } else if matches!(cls, "natives-windows" | "natives-macos" | "natives-linux")
                && name.starts_with("org.lwjgl:")
            {
                Some("x64")
            } else {
                None
            };
            if required.is_some_and(|a| a != arch) {
                continue;
            }
        }
        if lib.get("natives").is_none() || !artifact.is_null() {
            let coord = maven_name_to_rel_path(name);
            let rel = artifact["path"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| coord.as_ref().map(|m| m.0.clone()))
                .ok_or_else(|| AppError::InvalidInput(format!("无效的依赖坐标：{name}")))?;
            let path = safe_join_under(&libs_dir, &rel)?;
            let key = coord.map(|m| m.1).unwrap_or_else(|| rel.clone());
            if seen_cp.insert(key) {
                if !verified_cached(&path, artifact)? {
                    missing_downloads.push((
                        path.clone(),
                        candidate_library_urls(lib, &rel, mirror),
                        artifact.clone(),
                    ));
                }
                if name.contains(&format!("natives-{os}"))
                    || (os == "osx" && name.contains("natives-macos"))
                {
                    native_jars_to_extract.push(path.clone());
                }
                classpath_entries.push(path);
            }
        }
        if let Some(raw) = lib["natives"][os].as_str() {
            let cls = raw.replace("${arch}", arch_bits(arch));
            let meta = &lib["downloads"]["classifiers"][&cls];
            let coord = maven_name_to_rel_path(&format!("{name}:{cls}"));
            let rel = meta["path"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| coord.as_ref().map(|m| m.0.clone()))
                .ok_or_else(|| AppError::InvalidInput(format!("无效的原生库：{name} {cls}")))?;
            let dest = safe_join_under(&libs_dir, &rel)?;
            if seen_natives.insert(coord.map(|m| m.1).unwrap_or_else(|| rel.clone())) {
                if !verified_cached(&dest, meta)? {
                    let urls = if let Some(url) = meta["url"].as_str().filter(|s| !s.is_empty()) {
                        urls_for(url, mirror)
                    } else {
                        let mut classifier = lib.clone();
                        if let Some(obj) = classifier.as_object_mut() {
                            obj.remove("downloads");
                        }
                        candidate_library_urls(&classifier, &rel, mirror)
                    };
                    missing_downloads.push((dest.clone(), urls, meta.clone()));
                }
                native_jars_to_extract.push(dest);
            }
        }
    }

    if !missing_downloads.is_empty() {
        emit_prog(
            0,
            missing_downloads.len(),
            "正在探测最佳运行库镜像源...".to_string(),
        );
        let policy = ctx.scheduler.policy();
        let _ = super::mirror_router::probe_group(
            super::mirror_router::MirrorGroup::Maven,
            &policy,
            mirror,
        )
        .await;
        for (_, urls, _) in &mut missing_downloads {
            let taken = std::mem::take(urls);
            *urls = super::mirror_router::rank_urls(taken, mirror);
        }
    }
    download_resources(ctx, client, missing_downloads, "运行库", &emit_prog).await?;
    ctx.checkpoint().await?;
    if let Some(index) = doc.get("assetIndex") {
        let id = index["id"].as_str().unwrap_or("legacy");
        validate_version_id(id)?;
        let path = safe_join_under(root, &format!("assets/indexes/{id}.json"))?;
        ensure_download(ctx, client, mirror, &path, index).await?;
        let data: Value = serde_json::from_slice(&fs::read(path)?)?;
        let objects = data["objects"]
            .as_object()
            .ok_or_else(|| AppError::Other("资源索引无效".into()))?;
        let mut unique_objects: Vec<(&str, &Value)> = Vec::with_capacity(objects.len());
        let mut hashes = HashSet::with_capacity(objects.len());
        let base = safe_join_under(root, "assets/objects")?;
        for obj in objects.values() {
            let hash = obj["hash"]
                .as_str()
                .filter(|s| installer::valid_hash(s))
                .ok_or_else(|| AppError::InvalidInput("资源索引包含非法 SHA-1".into()))?;
            if hashes.insert(hash) {
                unique_objects.push((hash, obj));
            }
        }
        let mut pending: Vec<(PathBuf, Vec<String>, Value)> = unique_objects
            .into_par_iter()
            .filter_map(|(hash, obj)| {
                let prefix = &hash[..2];
                let rel = format!("{prefix}/{hash}");
                let dest = match safe_join_under(&base, &rel) {
                    Ok(d) => d,
                    Err(e) => return Some(Err(e)),
                };
                match verified_cached(&dest, obj) {
                    Ok(true) => None,
                    Ok(false) => {
                        let urls = installer::ordered_urls(
                            format!("https://resources.download.minecraft.net/{rel}"),
                            format!("{BMCLAPI_BASE}/assets/{rel}"),
                            mirror,
                        );
                        Some(Ok((dest, urls, obj.clone())))
                    }
                    Err(e) => Some(Err(e)),
                }
            })
            .collect::<AppResult<Vec<_>>>()?;
        if !pending.is_empty() {
            let policy = ctx.scheduler.policy();
            let _ = super::mirror_router::probe_group(
                super::mirror_router::MirrorGroup::Minecraft,
                &policy,
                mirror,
            )
            .await;
            for (_, urls, _) in &mut pending {
                let taken = std::mem::take(urls);
                *urls = super::mirror_router::rank_urls(taken, mirror);
            }
        }
        download_resources(ctx, client, pending, "游戏资源文件", &emit_prog).await?;
    }

    ctx.checkpoint().await?;
    Ok((classpath_entries, native_jars_to_extract))
}

pub(crate) async fn launch_game(
    app: AppHandle,
    db: &Database,
    storage: &crate::core::storage::CasStorage,
    registry: Arc<RunningGameRegistry>,
    req: LaunchGameRequest,
    ctx: &DownloadContext,
    task: &Arc<TaskHandle>,
) -> AppResult<RunningGameInfo> {
    if req.root_path.trim().is_empty() {
        return Err(AppError::InvalidInput("游戏根目录不能为空".into()));
    }
    let root = std::path::absolute(req.root_path.trim())?;
    let ver_id = req.version_id.trim().to_string();
    let ver_dir = version_dir(&root, &ver_id)?;
    let json_path = safe_join_under(&ver_dir, &format!("{ver_id}.json"))?;
    if !json_path.is_file() {
        return Err(AppError::NotFound(format!(
            "未找到版本配置文件：{}",
            json_path.display()
        )));
    }

    let emit_prog = |current: usize, total: usize, label: String| {
        task.set_progress(current, total, label, None, None, None);
    };

    emit_prog(1, 5, format!("正在准备启动 {ver_id}..."));

    // 1. Resolve version isolation
    let isolated_mods = ver_dir.join("mods");
    let is_isolated = isolated_mods.is_dir()
        || ver_dir.join("saves").is_dir()
        || ver_dir.join("PCL").join("Setup.ini").is_file();
    let game_dir = if is_isolated {
        ver_dir.clone()
    } else {
        root.clone()
    };
    // 2. Load & merge version JSON (resolving inheritsFrom if needed)
    let raw_child = fs::read_to_string(&json_path)?;
    let child_doc: Value = serde_json::from_str(&raw_child)?;
    let mirror = db
        .get_setting("download_mirror")?
        .unwrap_or_else(|| "bmclapi".to_string());
    ctx.checkpoint().await?;
    let client = ctx
        .scheduler
        .build_client(crate::core::app_config::HTTP_USER_AGENT_LAUNCHER)?;

    let docs = resolve_versions(ctx, &client, &root, &ver_id, child_doc, &mirror).await?;
    ctx.checkpoint().await?;

    // 3. Pick best compatible Java, resolve active account & launch profile settings
    let saved_profile = load_launch_profile(db);
    let _ = db.ensure_default_offline_account();
    let resolved_account = if let Some(aid) = req
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(
            db.get_account_record(aid)?
                .ok_or_else(|| AppError::NotFound(format!("所选账号不存在: {aid}")))?,
        )
    } else {
        db.get_active_account()?
    };

    let (auth_ctx, active_account_id) = match resolved_account {
        Some(acc) if acc.account_type == "yggdrasil" => {
            emit_prog(1, 5, "正在检查 authlib-injector…".into());
            let installed = ensure_injector(ctx, db, storage).await?;
            emit_prog(1, 5, "正在验证外置登录凭证…".into());
            let updated = ensure_yggdrasil_session(db, storage, &acc.id).await?;
            let auth = LaunchAuthContext::yggdrasil(&updated, Path::new(&installed.jar_path))?;
            (auth, Some(updated.id))
        }
        Some(acc) if acc.account_type == "microsoft" => {
            emit_prog(
                1,
                5,
                format!("正在验证/刷新微软正版凭证 ({})...", acc.username),
            );
            let (_updated_rec, session) =
                ms_auth::ensure_valid_mc_session(db, storage, &acc.id, false).await?;
            let client_id = ms_auth::resolve_client_id(db).unwrap_or_else(|_| "0".to_string());
            (
                LaunchAuthContext::microsoft(
                    session.username,
                    session.uuid_hex,
                    session.access_token,
                    session.xuid,
                    client_id,
                ),
                Some(acc.id),
            )
        }
        Some(acc) => {
            let effective_name = req
                .player_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&acc.username)
                .to_string();
            let uuid = offline_player_uuid(&effective_name);
            (
                LaunchAuthContext::offline(effective_name, uuid),
                Some(acc.id),
            )
        }
        None => {
            let effective_name = req
                .player_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&saved_profile.player_name)
                .to_string();
            let uuid = offline_player_uuid(&effective_name);
            (LaunchAuthContext::offline(effective_name, uuid), None)
        }
    };
    ctx.checkpoint().await?;
    let player_name = auth_ctx.player_name.clone();
    let max_memory_mb = req
        .max_memory_mb
        .unwrap_or(saved_profile.max_memory_mb)
        .clamp(512, 65536);
    let min_memory_mb = saved_profile.min_memory_mb.clamp(256, max_memory_mb);
    let window_width = req.window_width.unwrap_or(saved_profile.window_width);
    let window_height = req.window_height.unwrap_or(saved_profile.window_height);
    let extra_jvm_args = req
        .extra_jvm_args
        .unwrap_or_else(|| saved_profile.extra_jvm_args.clone());

    let base = docs
        .first()
        .ok_or_else(|| AppError::Other("缺少版本配置".into()))?;
    let mc_ver = version_scanner::infer_mc_version(base, &ver_id);
    let explicit_java = req
        .java_path
        .as_deref()
        .filter(|p| !p.trim().is_empty())
        .or(saved_profile.java_path.as_deref());
    let requirement = docs
        .iter()
        .rev()
        .find(|d| d["javaVersion"]["majorVersion"].is_u64())
        .unwrap_or(base);
    let java = pick_best_java(db, storage.data_dir(), &mc_ver, explicit_java, requirement)?;
    let java_exe = java.path;
    let arch = &java.arch;
    if arch_bits(arch) == "32" && max_memory_mb > 1536 {
        return Err(AppError::InvalidInput(
            "32 位 Java 请将内存上限设为 1536 MB 或更低，或选择 64 位 Java".into(),
        ));
    }
    let mut doc = base.clone();
    for child in docs.iter().skip(1) {
        doc = merge_for_arch(&doc, child, arch);
    }
    if let Some(libs) = doc.get_mut("libraries").and_then(Value::as_array_mut) {
        libs.retain(|lib| rules_for_arch(lib["rules"].as_array().map(Vec::as_slice), false, arch));
    }

    // 4. Auto-complete Forge/NeoForge installer processors if patched jars are not generated yet
    if let Some((lk, lv, detected_mc)) = detect_missing_forge_processor(&doc, &root)? {
        let effective_mc = if detected_mc.is_empty() {
            mc_ver.clone()
        } else {
            detected_mc
        };
        emit_prog(
            20,
            100,
            format!("首次初始化 {lk} {lv} (适配 MC {effective_mc}) 补丁库..."),
        );
        let app_patch = task.clone();
        run_forge_installer_headless(
            ctx,
            &java_exe,
            &root,
            &lk,
            &lv,
            &effective_mc,
            &mirror,
            Some(&ver_id),
            None,
            move |pct, label, detail| {
                let mapped = 20 + (pct.saturating_mul(35) / 100).min(35);
                app_patch.emit_progress_event(
                    ProgressEvent::new("launch-game", mapped, 100, label).with_detail(detail),
                );
            },
        )
        .await?;
        if detect_missing_forge_processor(&doc, &root)?.is_some() {
            return Err(AppError::Other(format!("{lk} 安装器未生成所需客户端补丁")));
        }
    }

    // Use the most specific explicit jar, falling back to the parent on inherited versions.
    let jar_id = doc["jar"].as_str().unwrap_or(&ver_id);
    let client_jar = safe_join_under(&version_dir(&root, jar_id)?, &format!("{jar_id}.jar"))?;
    ensure_download(
        ctx,
        &client,
        &mirror,
        &client_jar,
        &doc["downloads"]["client"],
    )
    .await?;

    let (mut classpath_entries, native_jars_to_extract) =
        prepare_resources(ctx, &client, &root, &doc, &mirror, arch, emit_prog).await?;
    let native_base = safe_join_under(&ver_dir, &format!("natives/{arch}"))?;
    fs::create_dir_all(&native_base)?;
    let native_stage = StagingDir::create(&native_base)?;
    let natives_dir = native_stage.0.clone();
    for njar in native_jars_to_extract {
        ctx.checkpoint().await?;
        extract_natives_jar(&njar, &natives_dir)?;
    }

    // 8. Assemble Classpath + Arguments
    let main_class_preview = doc.get("mainClass").and_then(|v| v.as_str()).unwrap_or("");
    let is_bootstrap_launcher = main_class_preview.contains("bootstraplauncher");
    if client_jar.is_file() && !is_bootstrap_launcher {
        classpath_entries.push(client_jar.clone());
    }
    let cp_sep = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };
    if let Some(missing) = classpath_entries.iter().find(|p| !p.is_file()) {
        return Err(AppError::NotFound(format!(
            "运行库文件缺失：{}",
            missing.display()
        )));
    }
    let classpath_str = classpath_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(cp_sep);

    let (main_class, mut args) = build_for_arch(
        &doc,
        &root,
        &ver_dir,
        &ver_id,
        &game_dir,
        &natives_dir,
        &classpath_str,
        &auth_ctx,
        max_memory_mb,
        min_memory_mb,
        window_width,
        window_height,
        &extra_jvm_args,
        arch,
    )?;

    emit_prog(5, 5, format!("正在拉起 Minecraft {ver_id}..."));

    let instance_id = Uuid::new_v4().to_string();
    let mut cmd = Command::new(&java_exe);
    cmd.current_dir(&game_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Always clean up stale launch argfiles from previous abnormal exits on every launch.
    let args_dir = std::env::temp_dir().join("craftshelf-launch");
    let active_ids: HashSet<String> = registry.list().into_iter().map(|g| g.instance_id).collect();
    cleanup_stale_launch_argfiles(&args_dir, &active_ids, STALE_ARGFILE_MAX_AGE);

    let mut classpath_jar_file: Option<TempFile> = None;
    let mut argfile_guard: Option<LaunchArgFile> = None;
    let total: usize = args.iter().map(|a| a.encode_utf16().count() + 3).sum();
    if cfg!(windows) && total > 20_000 {
        if java.major_version >= 9 {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&args_dir)?;
            }
            #[cfg(not(unix))]
            {
                fs::create_dir_all(&args_dir)?;
            }
            let argfile_path =
                safe_join_under(&args_dir, &format!(".craftshelf-{instance_id}.args"))?;
            let content = args
                .iter()
                .map(|s| quote_java_argfile_token(s))
                .collect::<Vec<_>>()
                .join("\n");
            let temp = create_launch_argfile(&argfile_path, content.as_bytes())?;
            cmd.arg(format!("@{}", temp.path.display()));
            argfile_guard = Some(temp);
        } else {
            let temp = TempFile(safe_join_under(
                &ver_dir,
                &format!(".craftshelf-{instance_id}.jar"),
            )?);
            write_classpath_jar(&temp.0, &classpath_entries)?;
            for i in 1..args.len() {
                if matches!(args[i - 1].as_str(), "-cp" | "-classpath") && args[i] == classpath_str
                {
                    args[i] = temp.0.to_string_lossy().into_owned();
                }
            }
            cmd.args(&args);
            classpath_jar_file = Some(temp);
        }
    } else {
        cmd.args(&args);
    }

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    ctx.begin_commit().await?;
    // Apply the preset only after all launch inputs and downloads are ready.
    let mods_dir = safe_join_under(&game_dir, "mods")?;
    fs::create_dir_all(&mods_dir)?;
    if let Some(pid) = req.sync_preset_id.as_deref() {
        let cfg = db.get_config(&storage.data_dir().to_string_lossy())?;
        crate::core::sync_engine::apply_preset(db, storage, pid, &mods_dir, &cfg.disabled_mode)?;
        db.set_setting("game_mods_dir", Some(&mods_dir.to_string_lossy()))?;
        db.set_setting("active_preset_id", Some(pid))?;
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Other(format!("拉起 Java 进程失败 ({java_exe}): {e}")))?;

    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    if let Some(ref aid) = active_account_id {
        let _ = db.touch_account_last_used(aid);
    }

    let info = RunningGameInfo {
        instance_id: instance_id.clone(),
        version_id: ver_id.clone(),
        root_path: root.to_string_lossy().to_string(),
        pid,
        player_name: player_name.clone(),
        account_type: auth_ctx.account_type.clone(),
        java_path: java_exe.clone(),
        game_dir: game_dir.to_string_lossy().to_string(),
        started_at: Utc::now().to_rfc3339(),
    };

    let child_arc = Arc::new(Mutex::new(child));
    registry.insert(info.clone(), child_arc.clone());

    let account_mode_label = match auth_ctx.account_type.as_str() {
        "microsoft" => "微软正版",
        "yggdrasil" => "外置登录",
        _ => "离线模式",
    };
    let _ = app.emit(
        "game-log",
        GameLogEvent {
            instance_id: instance_id.clone(),
            version_id: ver_id.clone(),
            stream: "system".to_string(),
            line: format!(
                "[CraftShelf] 启动 {ver_id} (PID {pid}) · 玩家: {player_name} ({account_mode_label}) · 内存: {max_memory_mb}MB · 主类: {main_class} · 目录: {}",
                game_dir.display()
            ),
        },
    );

    // Clean up Java 9+ @argfile on process exit, with a generous fallback delay so OpenJDK
    // finishes parsing @argfile even if startup prints JDK_JAVA_OPTIONS / stderr lines early.
    let argfile_notify_tx = if let Some(guard) = argfile_guard.take() {
        let (tx, rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _ = rx.recv_timeout(LAUNCH_ARGFILE_FALLBACK_CLEANUP_DELAY);
            drop(guard);
        });
        Some(tx)
    } else {
        None
    };

    let log_token = if auth_ctx.account_type == "offline" {
        String::new()
    } else {
        auth_ctx.access_token
    };
    // Stream stdout
    if let Some(out) = stdout {
        let token = log_token.clone();
        let app_c = app.clone();
        let iid = instance_id.clone();
        let vid = ver_id.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(out);
            for bytes in reader.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&bytes);
                let _ = app_c.emit(
                    "game-log",
                    GameLogEvent {
                        instance_id: iid.clone(),
                        version_id: vid.clone(),
                        stream: "stdout".to_string(),
                        line: redact_game_line(line.trim_end_matches('\r'), &token),
                    },
                );
            }
        });
    }

    // Stream stderr
    if let Some(err) = stderr {
        let token = log_token;
        let app_c = app.clone();
        let iid = instance_id.clone();
        let vid = ver_id.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(err);
            for bytes in reader.split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&bytes);
                let _ = app_c.emit(
                    "game-log",
                    GameLogEvent {
                        instance_id: iid.clone(),
                        version_id: vid.clone(),
                        stream: "stderr".to_string(),
                        line: redact_game_line(line.trim_end_matches('\r'), &token),
                    },
                );
            }
        });
    }

    // Monitor process exit
    {
        let app_c = app.clone();
        let reg_c = registry.clone();
        let iid = instance_id.clone();
        let vid = ver_id.clone();
        std::thread::spawn(move || {
            let result = loop {
                std::thread::sleep(Duration::from_millis(500));
                let status = child_arc
                    .lock()
                    .map_err(|_| "游戏进程锁异常".to_string())
                    .and_then(|mut c| c.try_wait().map_err(|e| e.to_string()));
                match status {
                    Ok(None) => continue,
                    Ok(Some(st)) => break Ok(st.code()),
                    Err(e) => break Err(e),
                }
            };
            let user_stopped = reg_c.remove_and_check_stopped(&iid);
            if let Some(tx) = argfile_notify_tx {
                let _ = tx.send(());
            }
            drop(classpath_jar_file);
            drop(native_stage);
            let (exit_code, crashed, msg) = classify_game_exit(&vid, &result, user_stopped);
            let _ = app_c.emit(
                "game-exit",
                GameExitEvent {
                    instance_id: iid,
                    version_id: vid,
                    exit_code,
                    crashed,
                    message: msg,
                },
            );
        });
    }

    Ok(info)
}

#[cfg(test)]
mod launcher_regressions {
    use super::*;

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
        std::io::Read::read_to_string(
            &mut archive.by_name("META-INF/MANIFEST.MF")?,
            &mut manifest,
        )?;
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

        let (_, crashed_after_stop, _) =
            classify_game_exit("1.21.1", &Ok(status.code()), user_stopped);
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
}
