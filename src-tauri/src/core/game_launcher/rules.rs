use crate::core::version_scanner::validate_version_id;
use crate::core::{env_detector, version_installer as installer};
use serde_json::{json, Value};
use std::collections::HashSet;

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

pub(super) fn rules_for_arch(
    rules: Option<&[Value]>,
    has_custom_resolution: bool,
    arch: &str,
) -> bool {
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

pub(super) fn merge_for_arch(parent: &Value, child: &Value, arch: &str) -> Value {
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

pub(super) fn arch_bits(arch: &str) -> &'static str {
    if env_detector::normalize_arch(arch) == "x86" {
        "32"
    } else {
        "64"
    }
}
