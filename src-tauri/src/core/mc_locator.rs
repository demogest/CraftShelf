use crate::models::{DetectedMcDir, GameRoot};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

fn normalized_path(path: &Path) -> String {
    let raw = super::env_detector::display_path(path);
    let trimmed = raw.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() || (trimmed.len() == 2 && trimmed.ends_with(':') && raw.len() > 2) {
        return raw.chars().take(trimmed.len() + 1).collect();
    }
    trimmed.to_owned()
}

fn count_jars(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            if !e.path().is_file() {
                return false;
            }
            let lower = e.file_name().to_string_lossy().to_lowercase();
            lower.ends_with(".jar") || lower.ends_with(".jar.disabled")
        })
        .count()
}

pub fn count_versions_in_root(root: &Path) -> usize {
    let versions_dir = root.join("versions");
    let Ok(entries) = fs::read_dir(&versions_dir) else {
        return 0;
    };
    entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            let p = e.path();
            if !p.is_dir() {
                return false;
            }
            let name = e.file_name().to_string_lossy().to_string();
            p.join(format!("{name}.json")).is_file()
        })
        .count()
}

/// Parse PCL2 registry `LaunchFolders` format: `Name>Path|Name2>Path2`
pub fn parse_pcl2_launch_folders(raw: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for entry in raw.split('|') {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (name, path_str) = if let Some((n, p)) = trimmed.split_once('>') {
            (n.trim().to_string(), p.trim())
        } else {
            ("PCL2 游戏目录".to_string(), trimmed)
        };
        if !path_str.is_empty() {
            let clean = normalized_path(Path::new(path_str));
            out.push((
                if name.is_empty() {
                    "PCL2 游戏目录".to_string()
                } else {
                    format!("PCL2 · {name}")
                },
                PathBuf::from(clean),
            ));
        }
    }
    out
}

/// Parse HMCL `%APPDATA%\.hmcl\hmcl.json` configurations.*.gameDir
pub fn parse_hmcl_config(raw: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return out;
    };
    if let Some(configs) = val.get("configurations").and_then(|c| c.as_object()) {
        for (name, cfg) in configs {
            if let Some(dir) = cfg.get("gameDir").and_then(|d| d.as_str()) {
                let trimmed = dir.trim();
                if !trimmed.is_empty() {
                    out.push((format!("HMCL · {name}"), PathBuf::from(trimmed)));
                }
            }
        }
    }
    out
}

#[derive(Debug, Default)]
pub(crate) struct LauncherScanSpecs {
    pub hmcl_configs: Vec<PathBuf>,
    pub official_roots: Vec<(String, PathBuf)>,
    pub prism_instance_roots: Vec<(&'static str, &'static str, PathBuf)>,
    pub modrinth_profile_roots: Vec<PathBuf>,
}

pub(crate) fn launcher_scan_specs_for_platform(
    os: &str,
    home: Option<&Path>,
    data_dir: Option<&Path>,
) -> LauncherScanSpecs {
    let mut specs = LauncherScanSpecs::default();
    match os {
        "windows" => {
            if let Some(roaming) = data_dir {
                specs
                    .hmcl_configs
                    .push(roaming.join(".hmcl").join("hmcl.json"));
                specs
                    .official_roots
                    .push(("官方默认 .minecraft".to_string(), roaming.join(".minecraft")));
                specs.prism_instance_roots.push((
                    "PrismLauncher",
                    "prism",
                    roaming.join("PrismLauncher").join("instances"),
                ));
                specs.prism_instance_roots.push((
                    "MultiMC",
                    "prism",
                    roaming.join("MultiMC").join("instances"),
                ));
                specs
                    .modrinth_profile_roots
                    .push(roaming.join("ModrinthApp").join("profiles"));
            }
        }
        "macos" => {
            if let Some(home) = home {
                let app_support = home.join("Library").join("Application Support");
                specs
                    .hmcl_configs
                    .push(home.join(".hmcl").join("hmcl.json"));
                specs
                    .hmcl_configs
                    .push(app_support.join("hmcl").join("hmcl.json"));
                specs.official_roots.push((
                    "官方默认 minecraft".to_string(),
                    app_support.join("minecraft"),
                ));
                specs
                    .official_roots
                    .push(("官方默认 .minecraft".to_string(), home.join(".minecraft")));
                specs.prism_instance_roots.push((
                    "PrismLauncher",
                    "prism",
                    app_support.join("PrismLauncher").join("instances"),
                ));
                specs.prism_instance_roots.push((
                    "MultiMC",
                    "prism",
                    app_support.join("MultiMC").join("instances"),
                ));
                specs
                    .modrinth_profile_roots
                    .push(app_support.join("ModrinthApp").join("profiles"));
            }
            if let Some(data) = data_dir {
                specs
                    .modrinth_profile_roots
                    .push(data.join("ModrinthApp").join("profiles"));
            }
        }
        "linux" => {
            if let Some(home) = home {
                let local_share = home.join(".local").join("share");
                specs
                    .hmcl_configs
                    .push(home.join(".hmcl").join("hmcl.json"));
                specs
                    .official_roots
                    .push(("官方默认 .minecraft".to_string(), home.join(".minecraft")));
                specs.prism_instance_roots.push((
                    "PrismLauncher",
                    "prism",
                    local_share.join("PrismLauncher").join("instances"),
                ));
                specs.prism_instance_roots.push((
                    "MultiMC",
                    "prism",
                    local_share.join("multimc").join("instances"),
                ));
                specs.prism_instance_roots.push((
                    "MultiMC",
                    "prism",
                    local_share.join("MultiMC").join("instances"),
                ));
                specs.modrinth_profile_roots.push(
                    home.join(".config").join("ModrinthApp").join("profiles"),
                );
                specs
                    .modrinth_profile_roots
                    .push(local_share.join("ModrinthApp").join("profiles"));
            }
            if let Some(data) = data_dir {
                specs.prism_instance_roots.push((
                    "PrismLauncher",
                    "prism",
                    data.join("PrismLauncher").join("instances"),
                ));
                specs.prism_instance_roots.push((
                    "MultiMC",
                    "prism",
                    data.join("multimc").join("instances"),
                ));
                specs
                    .modrinth_profile_roots
                    .push(data.join("ModrinthApp").join("profiles"));
            }
        }
        _ => {
            if let Some(data) = data_dir {
                specs
                    .official_roots
                    .push(("官方默认 .minecraft".to_string(), data.join(".minecraft")));
            }
        }
    }
    specs
}

pub fn detect_game_roots() -> Vec<GameRoot> {
    let mut results = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut try_add = |name: String, path: PathBuf, launcher_type: &str| {
        if !path.is_dir() {
            return;
        }
        let normalized = normalized_path(&path);
        #[cfg(target_os = "linux")]
        let key = normalized.clone();
        #[cfg(not(target_os = "linux"))]
        let key = normalized.to_lowercase();
        if seen.insert(key) {
            let version_count = count_versions_in_root(&path);
            results.push(GameRoot {
                id: Uuid::new_v4().to_string(),
                name,
                path: normalized,
                launcher_type: launcher_type.to_string(),
                version_count,
                auto_detected: true,
            });
        }
    };

    // 1. PCL2 via Windows Registry HKCU\Software\PCL\LaunchFolders
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            if let Ok(pcl) = hkcu.open_subkey_with_flags("Software\\PCL", KEY_READ | view) {
                if let Ok(raw) = pcl.get_value::<String, _>("LaunchFolders") {
                    for (label, path) in parse_pcl2_launch_folders(&raw) {
                        try_add(label, path, "pcl2");
                    }
                }
            }
        }
    }

    let home = dirs::home_dir();
    let data_dir = dirs::data_dir();
    let specs = launcher_scan_specs_for_platform(
        std::env::consts::OS,
        home.as_deref(),
        data_dir.as_deref(),
    );

    // 2. HMCL configs
    for hmcl_json in specs.hmcl_configs {
        if let Ok(raw) = fs::read_to_string(&hmcl_json) {
            for (label, path) in parse_hmcl_config(&raw) {
                try_add(label, path, "hmcl");
            }
        }
    }

    // 3. Official Minecraft roots
    for (label, dot_mc) in specs.official_roots {
        try_add(label, dot_mc, "official");
    }

    // 4. PrismLauncher / MultiMC
    for (launcher, ltype, instances) in specs.prism_instance_roots {
        if let Ok(entries) = fs::read_dir(&instances) {
            for entry in entries.flatten() {
                let ipath = entry.path();
                if ipath.is_dir() {
                    for sub in [".minecraft", "minecraft"] {
                        let mc_dir = ipath.join(sub);
                        if mc_dir.is_dir() {
                            let iname = entry.file_name().to_string_lossy().to_string();
                            try_add(format!("{launcher} · {iname}"), mc_dir, ltype);
                        }
                    }
                }
            }
        }
    }

    // 5. Modrinth App profiles
    for modrinth in specs.modrinth_profile_roots {
        if let Ok(entries) = fs::read_dir(&modrinth) {
            for entry in entries.flatten() {
                let pdir = entry.path();
                if pdir.is_dir() && pdir.join("mods").is_dir() {
                    let pname = entry.file_name().to_string_lossy().to_string();
                    try_add(format!("Modrinth · {pname}"), pdir, "modrinth");
                }
            }
        }
    }

    results
}

pub fn detect_minecraft_dirs() -> Vec<DetectedMcDir> {
    let mut results = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut try_add = |label: String, path: PathBuf| {
        if !path.is_dir() {
            return;
        }
        #[cfg(target_os = "linux")]
        let key = normalized_path(&path);
        #[cfg(not(target_os = "linux"))]
        let key = path.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            results.push(DetectedMcDir {
                label,
                path: normalized_path(&path),
                jar_count: count_jars(&path),
            });
        }
    };

    for root in detect_game_roots() {
        let root_pb = PathBuf::from(&root.path);
        try_add(format!("{} · mods", root.name), root_pb.join("mods"));

        let versions_dir = root_pb.join("versions");
        if let Ok(entries) = fs::read_dir(&versions_dir) {
            for entry in entries.flatten() {
                let vpath = entry.path();
                if vpath.is_dir() {
                    let mods_dir = vpath.join("mods");
                    if mods_dir.is_dir() {
                        let vname = entry.file_name().to_string_lossy().to_string();
                        try_add(format!("{} · 版本隔离 {}", root.name, vname), mods_dir);
                    }
                }
            }
        }
    }

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_scan_specs_cover_macos_linux_and_windows() {
        let mac_home = Path::new("/Users/steve");
        let mac_specs = launcher_scan_specs_for_platform("macos", Some(mac_home), None);
        let mac_official: Vec<String> = mac_specs
            .official_roots
            .iter()
            .map(|(_, p)| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(mac_official
            .iter()
            .any(|p| p == "/Users/steve/Library/Application Support/minecraft"));
        assert!(mac_specs.prism_instance_roots.iter().any(|(_, _, p)| {
            p.to_string_lossy().replace('\\', "/")
                == "/Users/steve/Library/Application Support/PrismLauncher/instances"
        }));
        assert!(mac_specs.modrinth_profile_roots.iter().any(|p| {
            p.to_string_lossy().replace('\\', "/")
                == "/Users/steve/Library/Application Support/ModrinthApp/profiles"
        }));

        let linux_home = Path::new("/home/alex");
        let linux_specs = launcher_scan_specs_for_platform("linux", Some(linux_home), None);
        assert!(linux_specs.official_roots.iter().any(|(_, p)| {
            p.to_string_lossy().replace('\\', "/") == "/home/alex/.minecraft"
        }));
        assert!(linux_specs.prism_instance_roots.iter().any(|(_, _, p)| {
            p.to_string_lossy().replace('\\', "/")
                == "/home/alex/.local/share/PrismLauncher/instances"
        }));
        assert!(linux_specs.prism_instance_roots.iter().any(|(_, _, p)| {
            p.to_string_lossy().replace('\\', "/") == "/home/alex/.local/share/multimc/instances"
        }));
        assert!(linux_specs.modrinth_profile_roots.iter().any(|p| {
            p.to_string_lossy().replace('\\', "/") == "/home/alex/.config/ModrinthApp/profiles"
        }));

        let win_data = Path::new(r"C:\Users\alex\AppData\Roaming");
        let win_specs = launcher_scan_specs_for_platform("windows", None, Some(win_data));
        assert!(win_specs
            .official_roots
            .iter()
            .any(|(_, p)| p == Path::new(r"C:\Users\alex\AppData\Roaming\.minecraft")));
        assert!(win_specs
            .hmcl_configs
            .iter()
            .any(|p| p == Path::new(r"C:\Users\alex\AppData\Roaming\.hmcl\hmcl.json")));
    }

    #[test]
    fn parses_pcl2_and_hmcl_launcher_entries() {
        let pcl = parse_pcl2_launch_folders(r"生存服>D:\MC\Survival|D:\MC\Default");
        assert_eq!(pcl.len(), 2);
        assert_eq!(pcl[0].0, "PCL2 · 生存服");
        assert_eq!(pcl[0].1, PathBuf::from(r"D:\MC\Survival"));

        let hmcl = parse_hmcl_config(
            r#"{"configurations":{"Default":{"gameDir":"/home/alex/.minecraft"}}}"#,
        );
        assert_eq!(
            hmcl,
            vec![(
                "HMCL · Default".to_string(),
                PathBuf::from("/home/alex/.minecraft")
            )]
        );
    }
}
