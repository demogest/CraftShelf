use crate::core::java_config::{
    resolve_installable_java_major, DEFAULT_RUNTIMES_SUBDIR, MANAGED_JAVA_MARKER,
    MANAGED_JAVA_SOURCE, SETTING_DEFAULT_JAVA_PATH,
};
use crate::db::Database;
use crate::error::AppResult;
use crate::models::{JavaCompatCheck, JavaRuntime, ManagedJavaRecord, SystemEnvSummary};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(target_os = "windows")]
#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[cfg(target_os = "windows")]
extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
}

pub fn get_system_env_summary() -> SystemEnvSummary {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let os_arch = std::env::consts::ARCH.to_string();

    let (total_mb, avail_mb) = query_memory_mb();
    let (rec_min, rec_max) = if total_mb >= 30_000 {
        (4096, 8192)
    } else if total_mb >= 15_000 {
        (2048, 6144)
    } else if total_mb >= 7_500 {
        (2048, 4096)
    } else {
        (1024, 2048)
    };

    SystemEnvSummary {
        total_memory_mb: total_mb,
        available_memory_mb: avail_mb,
        recommended_min_mb: rec_min,
        recommended_max_mb: rec_max,
        cpu_cores,
        os_arch,
    }
}

#[cfg(target_os = "windows")]
fn query_memory_mb() -> (u64, u64) {
    let mut mem = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut mem) };
    if ok != 0 {
        (
            mem.ull_total_phys / (1024 * 1024),
            mem.ull_avail_phys / (1024 * 1024),
        )
    } else {
        (0, 0)
    }
}

#[cfg(not(target_os = "windows"))]
fn query_memory_mb() -> (u64, u64) {
    (0, 0)
}

pub fn parse_major_version(ver: &str) -> u32 {
    let clean = ver.trim().trim_matches('"');
    let parts: Vec<&str> = clean
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return 0;
    }
    let first: u32 = parts[0].parse().unwrap_or(0);
    if first == 1 && parts.len() >= 2 {
        parts[1].parse().unwrap_or(first)
    } else {
        first
    }
}

pub fn parse_java_release_file(content: &str) -> Option<(u32, String, String, String)> {
    let mut map: HashMap<String, String> = HashMap::new();
    for line in content.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().trim_matches('"').to_string());
        }
    }
    let full_version = map.get("JAVA_VERSION")?.clone();
    let major = parse_major_version(&full_version);
    if major == 0 {
        return None;
    }
    let vendor = map
        .get("IMPLEMENTOR")
        .cloned()
        .unwrap_or_else(|| "Unknown".to_string());
    let arch = map
        .get("OS_ARCH")
        .cloned()
        .unwrap_or_else(|| std::env::consts::ARCH.to_string());
    Some((major, full_version, vendor, normalize_arch(&arch)))
}

pub(crate) fn normalize_arch(raw: &str) -> String {
    let lower = raw.to_lowercase();
    if lower.contains("aarch64") || lower.contains("arm64") {
        "arm64".to_string()
    } else if lower.contains("64") || lower.contains("amd64") || lower.contains("x86_64") {
        "x64".to_string()
    } else if lower.contains("86") || lower.contains("32") {
        "x86".to_string()
    } else {
        raw.to_string()
    }
}

const JAVA_BIN: &str = if cfg!(windows) { "java.exe" } else { "java" };

fn java_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if cfg!(windows) {
        name.eq_ignore_ascii_case("java.exe") || name.eq_ignore_ascii_case("javaw.exe")
    } else {
        name == "java"
    }
}

pub(crate) fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    raw.strip_prefix(r"\\?\")
        .filter(|s| s.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(&raw)
        .to_owned()
}

fn bundled(path: &Path) -> bool {
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    normalized.contains("/.minecraft/runtime/")
        || normalized.starts_with(".minecraft/runtime/")
        || normalized.contains("/library/application support/minecraft/runtime/")
}

fn is_metadata_only_path(path: &Path) -> bool {
    if bundled(path) {
        return true;
    }
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    normalized.contains("/.sdkman/")
        || normalized.starts_with(".sdkman/")
        || normalized.contains("/modrinthapp/meta/java_versions/")
        || normalized.contains("/library/java/javavirtualmachines/")
        || normalized.contains("/appdata/local/programs/eclipse adoptium/")
}

fn has_trusted_symlink_ownership(raw_path: &Path, resolved: &Path) -> bool {
    let Ok(sym_meta) = fs::symlink_metadata(raw_path) else {
        return false;
    };
    if !sym_meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(target_meta) = fs::metadata(resolved) else {
            return false;
        };
        let link_uid = sym_meta.uid();
        let target_uid = target_meta.uid();
        target_uid == 0 || target_uid == link_uid
    }
    #[cfg(not(unix))]
    {
        let _ = resolved;
        true
    }
}

pub(crate) fn probe_java_executable(java_exe: &Path, source: &str) -> Option<JavaRuntime> {
    if !java_name(java_exe) || !java_exe.is_file() {
        return None;
    }
    let resolved = fs::canonicalize(java_exe).ok()?;
    if !java_name(&resolved) || !has_trusted_symlink_ownership(java_exe, &resolved) {
        return None;
    }
    let metadata_only = is_metadata_only_path(java_exe)
        || is_metadata_only_path(&resolved)
        || matches!(
            source,
            ".minecraft 内置"
                | "手动添加"
                | "PCL2 发现"
                | "官方启动器内置"
                | "SDKMAN"
                | "Modrinth 内置"
                | "用户 JVM"
                | "用户目录"
                | MANAGED_JAVA_SOURCE
        );
    let display = display_path(&resolved);
    let java_exe = Path::new(&display);
    let bin_dir = java_exe.parent()?;
    let home_dir = bin_dir.parent();
    let is_jdk = bin_dir.join("javac.exe").is_file() || bin_dir.join("javac").is_file();

    // Fast path: read `<JAVA_HOME>/release` without spawning a subprocess
    if let Some(home) = home_dir {
        let release_path = home.join("release");
        if let Ok(meta) = fs::metadata(&release_path) {
            if meta.is_file() && meta.len() <= 64 * 1024 {
                if let Ok(content) = fs::read_to_string(&release_path) {
                    if let Some((major, full, vendor, arch)) = parse_java_release_file(&content) {
                        return Some(JavaRuntime {
                            path: java_exe.to_string_lossy().to_string(),
                            major_version: major,
                            full_version: full,
                            vendor,
                            arch,
                            is_jdk,
                            source: source.to_string(),
                            valid: true,
                            managed_id: None,
                            install_dir: Some(display_path(home)),
                        });
                    }
                }
            }
        }
    }

    if metadata_only {
        return None;
    }
    // Fallback: invoke `java -version`
    let mut cmd = Command::new(java_exe);
    cmd.args(["-XshowSettings:properties", "-version"]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().ok()?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let mut full_version = String::new();
    let mut vendor = "Java Runtime".to_string();
    let mut arch = "x64".to_string();

    for line in text.lines() {
        if full_version.is_empty() && line.contains("version") {
            if let Some(start) = line.find('"') {
                if let Some(end) = line[start + 1..].find('"') {
                    full_version = line[start + 1..start + 1 + end].to_string();
                }
            }
        }
        let lower = line.to_lowercase();
        if lower.contains("temurin") || lower.contains("adoptium") {
            vendor = "Eclipse Adoptium".to_string();
        } else if lower.contains("zulu") {
            vendor = "Azul Zulu".to_string();
        } else if lower.contains("microsoft") {
            vendor = "Microsoft".to_string();
        } else if lower.contains("corretto") {
            vendor = "Amazon Corretto".to_string();
        } else if lower.contains("liberica") {
            vendor = "BellSoft Liberica".to_string();
        } else if lower.contains("graalvm") {
            vendor = "GraalVM".to_string();
        } else if lower.contains("hotspot") && vendor == "Java Runtime" {
            vendor = "Oracle / OpenJDK".to_string();
        }

        if lower.contains("aarch64") || lower.contains("arm64") {
            arch = "arm64".to_string();
        } else if lower.contains("64-bit") {
            arch = "x64".to_string();
        } else if lower.contains("32-bit") || lower.contains("client vm") {
            arch = "x86".to_string();
        }
    }

    if let Some(a) = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("os.arch = "))
    {
        arch = normalize_arch(a.trim());
    }
    let major = parse_major_version(&full_version);
    if major == 0 || !output.status.success() {
        return None;
    }

    Some(JavaRuntime {
        path: java_exe.to_string_lossy().to_string(),
        major_version: major,
        full_version,
        vendor,
        arch,
        is_jdk,
        source: source.to_string(),
        valid: true,
        managed_id: None,
        install_dir: home_dir.map(display_path),
    })
}

pub fn resolve_managed_path(data_dir: &Path, stored: &str) -> PathBuf {
    let p = PathBuf::from(stored.trim());
    if p.is_relative() {
        data_dir.join(p)
    } else {
        p
    }
}

pub fn to_stored_managed_path(data_dir: &Path, abs_path: &Path) -> String {
    let base = fs::canonicalize(data_dir)
        .map(|p| PathBuf::from(display_path(&p)))
        .unwrap_or_else(|_| PathBuf::from(display_path(data_dir)));
    let target = fs::canonicalize(abs_path)
        .map(|p| PathBuf::from(display_path(&p)))
        .unwrap_or_else(|_| PathBuf::from(display_path(abs_path)));

    if let Ok(rel) = target.strip_prefix(&base) {
        return rel.to_string_lossy().replace('\\', "/");
    }

    #[cfg(target_os = "windows")]
    {
        let base_s = base.to_string_lossy().replace('\\', "/");
        let target_s = target.to_string_lossy().replace('\\', "/");
        let base_trimmed = base_s.trim_end_matches('/');
        let base_prefix = format!("{}/", base_trimmed.to_ascii_lowercase());
        if target_s.to_ascii_lowercase().starts_with(&base_prefix) {
            return target_s[base_trimmed.len() + 1..].to_string();
        }
    }

    display_path(&target)
}

/// Store `default_java_path` relative to `data_dir` when it lives under `<data_dir>/runtimes`,
/// keeping portable copies isolated across drives.
pub fn store_default_java_path(
    db: &Database,
    data_dir: &Path,
    path: Option<&str>,
) -> AppResult<()> {
    let stored = path.map(str::trim).filter(|s| !s.is_empty()).map(|p| {
        let candidate = to_stored_managed_path(data_dir, Path::new(p));
        let prefix = format!("{DEFAULT_RUNTIMES_SUBDIR}/");
        if candidate.starts_with(&prefix) {
            candidate
        } else {
            p.to_string()
        }
    });
    db.set_setting(SETTING_DEFAULT_JAVA_PATH, stored.as_deref())
}

/// Read `default_java_path` from SQLite and resolve any relative portable path against `data_dir`.
pub fn resolve_default_java_path(db: &Database, data_dir: &Path) -> AppResult<Option<String>> {
    let Some(raw) = db.get_setting(SETTING_DEFAULT_JAVA_PATH)? else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let resolved = resolve_managed_path(data_dir, trimmed);
    Ok(Some(display_path(&resolved)))
}

fn read_marker_managed_id(marker_path: &Path) -> Option<String> {
    let raw = fs::read_to_string(marker_path).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&raw).ok()?;
    doc.get("managedId")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn detect_java_runtimes(custom_paths: &[String]) -> Vec<JavaRuntime> {
    detect_java_runtimes_with_managed(custom_paths, &[], Path::new(""))
}

pub fn detect_java_runtimes_with_managed(
    custom_paths: &[String],
    managed: &[ManagedJavaRecord],
    data_dir: &Path,
) -> Vec<JavaRuntime> {
    let mut candidates: Vec<(PathBuf, String, Option<String>)> = Vec::new();

    // 0a. Managed Java records from SQLite (relative paths resolve against current data_dir)
    for rec in managed {
        let exe_path = resolve_managed_path(data_dir, &rec.java_exe_path);
        candidates.push((
            exe_path,
            MANAGED_JAVA_SOURCE.to_string(),
            Some(rec.id.clone()),
        ));
    }

    // 0b. Portable marker fallback scan under <data_dir>/runtimes/*
    if !data_dir.as_os_str().is_empty() {
        let runtimes_root = data_dir.join(DEFAULT_RUNTIMES_SUBDIR);
        if let Ok(entries) = fs::read_dir(&runtimes_root) {
            for entry in entries.filter_map(|e| e.ok()) {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                let marker = dir.join(MANAGED_JAVA_MARKER);
                if marker.is_file() {
                    let exe = dir.join("bin").join(JAVA_BIN);
                    if exe.is_file() {
                        let marker_id = read_marker_managed_id(&marker);
                        candidates.push((exe, MANAGED_JAVA_SOURCE.to_string(), marker_id));
                    }
                }
            }
        }
    }

    for cp in custom_paths {
        candidates.push((PathBuf::from(cp), "手动添加".to_string(), None));
    }

    let mut plain_candidates: Vec<(PathBuf, String)> = Vec::new();

    // 1. JAVA_HOME
    if let Ok(jh) = std::env::var("JAVA_HOME") {
        plain_candidates.push((
            PathBuf::from(&jh).join("bin").join(JAVA_BIN),
            "JAVA_HOME".to_string(),
        ));
    }

    // 2. PATH
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let exe = dir.join(JAVA_BIN);
            if exe.is_file() {
                plain_candidates.push((exe, "系统 PATH".to_string()));
            }
        }
    }

    // 3. Platform-specific JVM & bundled launcher runtime roots
    let home_dir = dirs::home_dir();
    let data_dir = dirs::data_dir();
    let data_local_dir = dirs::data_local_dir();
    for (root, label, depth) in java_scan_roots_for_platform(
        std::env::consts::OS,
        home_dir.as_deref(),
        data_dir.as_deref(),
        data_local_dir.as_deref(),
    ) {
        scan_java_root(&root, label, depth, &mut plain_candidates);
    }

    // Homebrew OpenJDK formulas on macOS (filter package names to avoid scanning all of opt/)
    #[cfg(target_os = "macos")]
    for opt_root in ["/opt/homebrew/opt", "/usr/local/opt"] {
        for java_root in collect_homebrew_java_dirs(Path::new(opt_root)) {
            scan_java_root(&java_root, "Homebrew OpenJDK", 3, &mut plain_candidates);
        }
    }

    // 4. Windows Registry (JavaSoft, Adoptium, Azul, PCL2)
    #[cfg(target_os = "windows")]
    collect_registry_javas(&mut plain_candidates);

    for (p, src) in plain_candidates {
        candidates.push((p, src, None));
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut runtimes = Vec::new();

    for (path, source, managed_id) in candidates {
        if !java_name(&path) || !path.is_absolute() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(&path) else {
            continue;
        };
        #[cfg(target_os = "linux")]
        let key = display_path(&canonical);
        #[cfg(not(target_os = "linux"))]
        let key = display_path(&canonical).to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        if let Some(mut rt) = probe_java_executable(&path, &source) {
            rt.managed_id = managed_id;
            seen.insert(key);
            runtimes.push(rt);
        }
    }

    runtimes.sort_by(|a, b| {
        b.major_version
            .cmp(&a.major_version)
            .then_with(|| b.managed_id.is_some().cmp(&a.managed_id.is_some()))
            .then_with(|| b.is_jdk.cmp(&a.is_jdk))
            .then_with(|| a.path.cmp(&b.path))
    });
    runtimes
}

pub(crate) fn java_scan_roots_for_platform(
    os: &str,
    home: Option<&Path>,
    data_dir: Option<&Path>,
    data_local_dir: Option<&Path>,
) -> Vec<(PathBuf, &'static str, usize)> {
    let mut roots = Vec::new();
    match os {
        "windows" => {
            for (root, label) in [
                (r"C:\Program Files\Java", "系统目录"),
                (r"C:\Program Files\Eclipse Adoptium", "Adoptium"),
                (r"C:\Program Files\Zulu", "Azul Zulu"),
                (r"C:\Program Files\Microsoft", "Microsoft"),
                (r"C:\Program Files\BellSoft", "BellSoft"),
                (r"C:\Program Files\Amazon Corretto", "Corretto"),
                (r"C:\Program Files\Semeru", "IBM Semeru"),
                (r"C:\Program Files (x86)\Java", "系统目录 (x86)"),
            ] {
                roots.push((PathBuf::from(root), label, 2));
            }
            if let Some(local) = data_local_dir {
                roots.push((
                    local
                        .join("Packages")
                        .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                        .join("LocalCache")
                        .join("Local")
                        .join("runtime"),
                    "官方启动器内置",
                    4,
                ));
                roots.push((
                    local.join("Programs").join("Eclipse Adoptium"),
                    "用户目录",
                    2,
                ));
            }
            if let Some(roaming) = data_dir {
                roots.push((
                    roaming.join(".minecraft").join("runtime"),
                    ".minecraft 内置",
                    4,
                ));
            }
        }
        "macos" => {
            roots.push((
                PathBuf::from("/Library/Java/JavaVirtualMachines"),
                "系统 JVM",
                4,
            ));
            if let Some(home) = home {
                roots.push((
                    home.join("Library")
                        .join("Java")
                        .join("JavaVirtualMachines"),
                    "用户 JVM",
                    4,
                ));
                // macOS official launcher runtime nesting reaches depth 8:
                // runtime/<comp>/mac-os-arm64/<comp>/jre.bundle/Contents/Home/bin/java
                roots.push((
                    home.join("Library")
                        .join("Application Support")
                        .join("minecraft")
                        .join("runtime"),
                    ".minecraft 内置",
                    7,
                ));
                roots.push((
                    home.join("Library")
                        .join("Application Support")
                        .join("ModrinthApp")
                        .join("meta")
                        .join("java_versions"),
                    "Modrinth 内置",
                    4,
                ));
                roots.push((
                    home.join(".sdkman").join("candidates").join("java"),
                    "SDKMAN",
                    3,
                ));
            }
            if let Some(data) = data_dir {
                roots.push((
                    data.join(".minecraft").join("runtime"),
                    ".minecraft 内置",
                    4,
                ));
            }
        }
        "linux" => {
            roots.push((PathBuf::from("/usr/lib/jvm"), "系统 JVM", 3));
            roots.push((PathBuf::from("/usr/lib64/jvm"), "系统 JVM", 3));
            if let Some(home) = home {
                roots.push((
                    home.join(".sdkman").join("candidates").join("java"),
                    "SDKMAN",
                    3,
                ));
                roots.push((
                    home.join(".minecraft").join("runtime"),
                    ".minecraft 内置",
                    4,
                ));
                roots.push((
                    home.join(".local")
                        .join("share")
                        .join("ModrinthApp")
                        .join("meta")
                        .join("java_versions"),
                    "Modrinth 内置",
                    4,
                ));
                roots.push((
                    home.join(".config")
                        .join("ModrinthApp")
                        .join("meta")
                        .join("java_versions"),
                    "Modrinth 内置",
                    4,
                ));
            }
            if let Some(data) = data_dir {
                roots.push((
                    data.join(".minecraft").join("runtime"),
                    ".minecraft 内置",
                    4,
                ));
            }
        }
        _ => {}
    }
    roots
}

#[cfg(any(target_os = "macos", test))]
fn is_homebrew_java_formula(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "java"
        || lower.starts_with("java@")
        || lower == "openjdk"
        || lower.starts_with("openjdk@")
        || lower.starts_with("temurin")
        || lower.starts_with("zulu")
        || lower.starts_with("corretto")
        || lower.starts_with("liberica")
}

#[cfg(any(target_os = "macos", test))]
fn collect_homebrew_java_dirs(opt_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(opt_dir) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if is_homebrew_java_formula(&name) {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    dirs.sort();
    dirs
}

fn scan_java_root(root: &Path, label: &str, max_depth: usize, out: &mut Vec<(PathBuf, String)>) {
    if !root.is_dir() {
        return;
    }
    for entry in walkdir::WalkDir::new(root)
        .max_depth(max_depth + 2)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let ft = entry.file_type();
        let is_symlink = ft.is_symlink();
        // `follow_links(false)` yields `is_file() == false` for symlinked `java` binaries
        // common in Homebrew and Linux /usr/lib/jvm layouts.
        if ft.is_file() || (is_symlink && entry.path().is_file()) {
            if let Some(name) = entry.file_name().to_str() {
                let matched = if cfg!(windows) {
                    name.eq_ignore_ascii_case(JAVA_BIN)
                } else {
                    name == JAVA_BIN
                };
                if matched {
                    if is_symlink {
                        let Ok(resolved) = fs::canonicalize(entry.path()) else {
                            continue;
                        };
                        if !java_name(&resolved)
                            || !has_trusted_symlink_ownership(entry.path(), &resolved)
                        {
                            continue;
                        }
                    }
                    out.push((entry.into_path(), label.to_string()));
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn collect_registry_javas(out: &mut Vec<(PathBuf, String)>) {
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };
    use winreg::RegKey;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let reg_paths = [
        ("SOFTWARE\\JavaSoft\\JDK", "注册表 JavaSoft"),
        (
            "SOFTWARE\\JavaSoft\\Java Development Kit",
            "注册表 JavaSoft",
        ),
        (
            "SOFTWARE\\JavaSoft\\Java Runtime Environment",
            "注册表 JavaSoft",
        ),
        ("SOFTWARE\\Eclipse Adoptium\\JDK", "注册表 Adoptium"),
        ("SOFTWARE\\Eclipse Adoptium\\JRE", "注册表 Adoptium"),
        ("SOFTWARE\\Azul Systems\\Zulu", "注册表 Azul"),
        ("SOFTWARE\\BellSoft\\Liberica", "注册表 BellSoft"),
    ];

    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        for (subkey_path, label) in reg_paths {
            if let Ok(root) = hklm.open_subkey_with_flags(subkey_path, KEY_READ | view) {
                for name in root.enum_keys().filter_map(|k| k.ok()) {
                    if let Ok(sub) = root.open_subkey_with_flags(&name, KEY_READ | view) {
                        if let Ok(java_home) = sub.get_value::<String, _>("JavaHome") {
                            out.push((
                                PathBuf::from(java_home).join("bin").join(JAVA_BIN),
                                label.to_string(),
                            ));
                        } else if let Ok(msi) =
                            sub.open_subkey_with_flags("hotspot\\MSI", KEY_READ | view)
                        {
                            if let Ok(path) = msi.get_value::<String, _>("Path") {
                                out.push((
                                    PathBuf::from(path).join("bin").join(JAVA_BIN),
                                    label.to_string(),
                                ));
                            }
                        }
                    }
                }
            }
        }

        // PCL2 discovered Javas in HKCU\Software\PCL\LaunchArgumentJavaAll
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(pcl) = hkcu.open_subkey_with_flags("Software\\PCL", KEY_READ | view) {
            if let Ok(raw) = pcl.get_value::<String, _>("LaunchArgumentJavaAll") {
                for p in parse_pcl2_java_list(&raw) {
                    out.push((p, "PCL2 发现".to_string()));
                }
            }
        }
    }
}

pub fn parse_pcl2_java_list(raw: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    // PCL2 stores either JSON array or delimiter-separated paths
    if let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(raw) {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_java_candidate(s, &mut out);
            } else if let Some(p) = item
                .get("Path")
                .or_else(|| item.get("path"))
                .and_then(|v| v.as_str())
            {
                push_java_candidate(p, &mut out);
            }
        }
        return out;
    }
    for token in raw.split(['|', ';', '\n', '\r']) {
        let trimmed = token.trim();
        if trimmed.contains(":\\") {
            let candidate = trimmed.split('>').last().unwrap_or(trimmed).trim();
            push_java_candidate(candidate, &mut out);
        }
    }
    out
}

fn push_java_candidate(raw_path: &str, out: &mut Vec<PathBuf>) {
    let pb = PathBuf::from(raw_path.trim().trim_matches('"'));
    if pb.is_file() {
        let lower = pb
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if lower == "javaw.exe" {
            let sibling = pb.with_file_name("java.exe");
            out.push(if sibling.is_file() { sibling } else { pb });
        } else {
            out.push(pb);
        }
    } else if pb.is_dir() {
        let bin_java = pb.join("bin").join(JAVA_BIN);
        if bin_java.is_file() {
            out.push(bin_java);
        } else if pb.join(JAVA_BIN).is_file() {
            out.push(pb.join(JAVA_BIN));
        }
    }
}

/// Parse MC version string like "1.21.4", "1.20.1", "1.12.2", "24w14a" -> (required_java, recommended_java)
pub fn required_java_for_mc(mc_version: &str) -> (u32, u32) {
    let v = mc_version.trim().to_lowercase();
    // Snapshots (e.g. 24w14a, 25w02a)
    if v.len() >= 5
        && v.chars().take(2).all(|c| c.is_ascii_digit())
        && v.chars().nth(2) == Some('w')
    {
        let year: u32 = v[..2].parse().unwrap_or(24);
        return if year >= 24 {
            (21, 21)
        } else if year >= 21 {
            (17, 17)
        } else {
            (8, 8)
        };
    }

    let nums: Vec<u32> = v
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();

    if nums.len() >= 2 && nums[0] == 1 {
        let minor = nums[1];
        let patch = nums.get(2).copied().unwrap_or(0);
        if minor >= 21 || (minor == 20 && patch >= 5) {
            (21, 21)
        } else if minor >= 18 {
            (17, 17)
        } else if minor == 17 {
            (16, 17)
        } else {
            (8, 8)
        }
    } else if !nums.is_empty() && nums[0] >= 26 {
        // Future MC year-based versioning
        (21, 21)
    } else {
        (17, 21)
    }
}

pub fn check_java_compat(
    mc_version: &str,
    runtimes: &[JavaRuntime],
    default_java: Option<&str>,
) -> JavaCompatCheck {
    check_java_requirement(mc_version, runtimes, default_java, None)
}

pub(crate) fn check_java_requirement(
    mc_version: &str,
    runtimes: &[JavaRuntime],
    default_java: Option<&str>,
    major: Option<u32>,
) -> JavaCompatCheck {
    let (req, rec) = major
        .filter(|m| *m > 0)
        .map(|m| (m, resolve_installable_java_major(m)))
        .unwrap_or_else(|| required_java_for_mc(mc_version));

    let is_compatible = |rt: &JavaRuntime| -> bool {
        if !rt.valid
            || bundled(Path::new(&rt.path))
            || matches!(rt.source.as_str(), ".minecraft 内置" | "官方启动器内置")
        {
            return false;
        }
        if rec == 8 {
            // MC 1.16.5 and earlier strongly prefer Java 8 (Forge 1.12.2 crashes on Java 17+)
            rt.major_version == 8
        } else {
            rt.major_version >= req
        }
    };

    // First check user's default Java if configured
    if let Some(def_path) = default_java {
        if let Some(rt) = runtimes
            .iter()
            .find(|r| r.path.eq_ignore_ascii_case(def_path))
        {
            if is_compatible(rt) {
                return JavaCompatCheck {
                    required_major: req,
                    recommended_major: rec,
                    status: "ok".to_string(),
                    matched_java_path: Some(rt.path.clone()),
                    matched_java_version: Some(format!("Java {}", rt.major_version)),
                    message: format!("默认 Java {} 兼容 MC {}", rt.major_version, mc_version),
                };
            }
        }
    }

    // Prefer exact match with recommended major
    if let Some(rt) = runtimes
        .iter()
        .find(|r| r.major_version == rec && is_compatible(r))
    {
        return JavaCompatCheck {
            required_major: req,
            recommended_major: rec,
            status: "ok".to_string(),
            matched_java_path: Some(rt.path.clone()),
            matched_java_version: Some(format!("Java {}", rt.major_version)),
            message: format!("已检测到推荐的 Java {} ({})", rt.major_version, rt.vendor),
        };
    }

    // Next accept any compatible major
    if let Some(rt) = runtimes.iter().find(|r| is_compatible(r)) {
        return JavaCompatCheck {
            required_major: req,
            recommended_major: rec,
            status: "ok".to_string(),
            matched_java_path: Some(rt.path.clone()),
            matched_java_version: Some(format!("Java {}", rt.major_version)),
            message: format!(
                "可使用本机 Java {} 运行（推荐 Java {}）",
                rt.major_version, rec
            ),
        };
    }

    // If MC <= 1.16.5 and only newer Java exists, show warning
    if rec == 8 && !runtimes.is_empty() {
        return JavaCompatCheck {
            required_major: req,
            recommended_major: rec,
            status: "warning".to_string(),
            matched_java_path: None,
            matched_java_version: None,
            message: format!(
                "MC {} 建议使用 Java 8（旧版 Forge 在新版 Java 下可能崩溃）",
                mc_version
            ),
        };
    }

    JavaCompatCheck {
        required_major: req,
        recommended_major: rec,
        status: "missing".to_string(),
        matched_java_path: None,
        matched_java_version: None,
        message: format!(
            "缺少兼容环境：MC {} 需要 Java {} 及以上版本",
            mc_version, req
        ),
    }
}

#[cfg(test)]
mod detection_regressions {
    use super::*;

    #[test]
    fn probe_requires_java_name_and_preserves_unc() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin)?;
        fs::write(
            tmp.path().join("release"),
            "JAVA_VERSION=\"1.8.0_412\"\nOS_ARCH=\"x86\"",
        )?;
        fs::write(bin.join("other.exe"), b"dummy")?;
        assert!(probe_java_executable(&bin.join("other.exe"), "手动添加").is_none());
        fs::write(bin.join(JAVA_BIN), b"dummy")?;
        let java = probe_java_executable(&bin.join(JAVA_BIN), "手动添加").unwrap();
        assert_eq!(java.major_version, 8);
        assert_eq!(java.arch, "x86");
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share\java")),
            r"\\server\share\java"
        );
        Ok(())
    }

    #[test]
    fn managed_relative_path_resolves_per_data_dir_and_discovers_marker() -> std::io::Result<()> {
        use crate::core::java_config::{MANAGED_JAVA_MARKER, MANAGED_JAVA_SOURCE};

        let old_dir = tempfile::tempdir()?;
        let new_dir = tempfile::tempdir()?;
        for root in [old_dir.path(), new_dir.path()] {
            let rt_dir = root.join("runtimes").join("temurin-21-jre-x64");
            fs::create_dir_all(rt_dir.join("bin"))?;
            fs::write(
                rt_dir.join("release"),
                "JAVA_VERSION=\"21.0.6\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\nOS_ARCH=\"amd64\"",
            )?;
            fs::write(rt_dir.join("bin").join(JAVA_BIN), b"dummy")?;
            fs::write(rt_dir.join(MANAGED_JAVA_MARKER), r#"{"managedId":"mj-21"}"#)?;
        }

        let stored_rel = to_stored_managed_path(
            old_dir.path(),
            &old_dir.path().join("runtimes").join("temurin-21-jre-x64"),
        );
        assert_eq!(stored_rel, "runtimes/temurin-21-jre-x64");

        let rec = crate::models::ManagedJavaRecord {
            id: "mj-21".into(),
            major_version: 21,
            full_version: "21.0.6".into(),
            image_type: "jre".into(),
            arch: "x64".into(),
            vendor: "Eclipse Adoptium".into(),
            install_dir: stored_rel,
            java_exe_path: format!("runtimes/temurin-21-jre-x64/bin/{JAVA_BIN}"),
            installed_at: "2026-12-19T00:00:00Z".into(),
        };
        let detected = detect_java_runtimes_with_managed(&[], &[rec], new_dir.path());
        let managed = detected
            .iter()
            .find(|r| r.source == MANAGED_JAVA_SOURCE)
            .expect("should detect managed java under new_dir");
        assert_eq!(managed.managed_id.as_deref(), Some("mj-21"));
        let new_canon = PathBuf::from(display_path(&fs::canonicalize(new_dir.path())?));
        assert!(Path::new(&managed.path).starts_with(&new_canon));
        assert!(!managed
            .path
            .to_lowercase()
            .contains(&old_dir.path().to_string_lossy().to_lowercase()));

        let fallback = detect_java_runtimes_with_managed(&[], &[], new_dir.path());
        assert!(fallback.iter().any(|r| {
            r.source == MANAGED_JAVA_SOURCE && r.managed_id.as_deref() == Some("mj-21")
        }));
        Ok(())
    }

    #[test]
    fn cross_platform_java_scan_roots_cover_macos_linux_and_windows() {
        let home = Path::new("/Users/player");
        let data = Path::new("/Users/player/Library/Application Support");

        let mac_roots = java_scan_roots_for_platform("macos", Some(home), Some(data), None);
        let mac_paths: Vec<String> = mac_roots
            .iter()
            .map(|(p, _, _)| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(mac_paths
            .iter()
            .any(|p| p == "/Library/Java/JavaVirtualMachines"));
        assert!(mac_paths
            .iter()
            .any(|p| p == "/Users/player/Library/Java/JavaVirtualMachines"));
        assert!(mac_paths
            .iter()
            .any(|p| p == "/Users/player/Library/Application Support/minecraft/runtime"));
        let mac_mc_runtime = mac_roots
            .iter()
            .find(|(p, _, _)| {
                p.to_string_lossy().replace('\\', "/")
                    == "/Users/player/Library/Application Support/minecraft/runtime"
            })
            .expect("macOS official launcher runtime root missing");
        assert!(
            mac_mc_runtime.2 + 2 >= 8,
            "macOS jre.bundle/Contents/Home/bin/java requires walk depth >= 8"
        );

        let lhome = Path::new("/home/player");
        let ldata = Path::new("/home/player/.local/share");
        let linux_roots = java_scan_roots_for_platform("linux", Some(lhome), Some(ldata), None);
        let linux_paths: Vec<String> = linux_roots
            .iter()
            .map(|(p, _, _)| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(linux_paths.iter().any(|p| p == "/usr/lib/jvm"));
        assert!(linux_paths.iter().any(|p| p == "/usr/lib64/jvm"));
        assert!(linux_paths
            .iter()
            .any(|p| p == "/home/player/.sdkman/candidates/java"));
        assert!(linux_paths
            .iter()
            .any(|p| p == "/home/player/.minecraft/runtime"));

        let win_data = Path::new(r"C:\Users\player\AppData\Roaming");
        let win_local = Path::new(r"C:\Users\player\AppData\Local");
        let win_roots =
            java_scan_roots_for_platform("windows", None, Some(win_data), Some(win_local));
        assert!(win_roots
            .iter()
            .any(|(p, _, _)| p == Path::new(r"C:\Program Files\Eclipse Adoptium")));
        assert!(win_roots
            .iter()
            .any(|(_, label, _)| *label == "官方启动器内置"));

        assert!(is_homebrew_java_formula("openjdk"));
        assert!(is_homebrew_java_formula("openjdk@21"));
        assert!(is_homebrew_java_formula("temurin@17"));
        assert!(!is_homebrew_java_formula("openssl@3"));
        assert!(!is_homebrew_java_formula("node"));
        let hb_tmp = tempfile::tempdir().unwrap();
        fs::create_dir(hb_tmp.path().join("openjdk@21")).unwrap();
        fs::create_dir(hb_tmp.path().join("openssl@3")).unwrap();
        fs::create_dir(hb_tmp.path().join("temurin@17")).unwrap();
        let hb_dirs = collect_homebrew_java_dirs(hb_tmp.path());
        assert_eq!(
            hb_dirs
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            vec!["openjdk@21".to_string(), "temurin@17".to_string()]
        );
        assert!(bundled(Path::new(
            "/Users/player/Library/Application Support/minecraft/runtime/java-runtime-delta/bin/java"
        )));
    }

    #[test]
    fn third_party_user_java_dirs_require_release_file_and_never_exec_unknown_binary(
    ) -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let sdkman_bin = tmp
            .path()
            .join(".sdkman")
            .join("candidates")
            .join("java")
            .join("fake")
            .join("bin");
        fs::create_dir_all(&sdkman_bin)?;
        let marker = tmp.path().join("executed.marker");
        let fake_java = sdkman_bin.join(JAVA_BIN);
        #[cfg(windows)]
        fs::write(&fake_java, b"not a valid java binary")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(
                &fake_java,
                format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
            )?;
            let mut perms = fs::metadata(&fake_java)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&fake_java, perms)?;
        }

        // Without a valid `release` file, SDKMAN/Modrinth/user-writable roots must return None without executing.
        assert!(probe_java_executable(&fake_java, "SDKMAN").is_none());
        assert!(probe_java_executable(&fake_java, "Modrinth 内置").is_none());
        assert!(probe_java_executable(&fake_java, "系统 PATH").is_none());
        assert!(!marker.exists(), "unknown binary must never be executed");

        // A non-SDKMAN path labeled as a third-party source also refuses execution without `release`.
        let plain_bin = tmp.path().join("other").join("bin");
        fs::create_dir_all(&plain_bin)?;
        let plain_java = plain_bin.join(JAVA_BIN);
        fs::write(&plain_java, b"not a valid java binary")?;
        assert!(probe_java_executable(&plain_java, "Modrinth 内置").is_none());
        assert!(probe_java_executable(&plain_java, "用户 JVM").is_none());
        // Oversized `release` file is ignored rather than read into memory.
        fs::write(
            plain_bin.parent().unwrap().join("release"),
            format!("JAVA_VERSION=\"21.0.5\"\n#{}", "x".repeat(70 * 1024)),
        )?;
        assert!(probe_java_executable(&plain_java, "Modrinth 内置").is_none());

        // SDKMAN and Modrinth paths are metadata-only for probing, yet NOT excluded as `.minecraft` bundled runtimes.
        assert!(is_metadata_only_path(&fake_java));
        assert!(!bundled(&fake_java));
        assert!(is_metadata_only_path(Path::new(
            "/home/player/.local/share/ModrinthApp/meta/java_versions/zulu21/bin/java"
        )));
        assert!(!bundled(Path::new(
            "/home/player/.local/share/ModrinthApp/meta/java_versions/zulu21/bin/java"
        )));

        // Adding a valid `release` file lets probing succeed without spawning a subprocess.
        fs::write(
            sdkman_bin.parent().unwrap().join("release"),
            "JAVA_VERSION=\"21.0.5\"\nIMPLEMENTOR=\"Eclipse Adoptium\"\nOS_ARCH=\"amd64\"",
        )?;
        let probed = probe_java_executable(&fake_java, "SDKMAN")
            .expect("should parse release file without executing binary");
        assert_eq!(probed.major_version, 21);
        assert!(
            !marker.exists(),
            "binary must not be executed when release exists"
        );
        Ok(())
    }
}
