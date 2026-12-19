use crate::core::env_detector::check_java_requirement;
use crate::error::{AppError, AppResult};
use crate::models::{InstalledVersion, JavaRuntime, VersionAddon};
use chrono::{DateTime, Utc};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn count_mods(dir: &Path) -> usize {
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

fn count_entries(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries.filter_map(|e| e.ok()).count()
}

fn dir_size_shallow_plus(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .max_depth(3)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

fn extract_mc_version_from_text(text: &str) -> Option<String> {
    // Look for pattern like 1.21.4, 1.20.1, 1.12.2, 1.21
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'1'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'.'
            && bytes[i + 2].is_ascii_digit()
        {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            return Some(text[start..i].to_string());
        }
        i += 1;
    }
    None
}

fn parse_optifine_jar_version(file_name: &str) -> Option<String> {
    let lower = file_name.to_lowercase();
    if !lower.contains("optifine") || !(lower.ends_with(".jar") || lower.ends_with(".jar.disabled"))
    {
        return None;
    }
    let stem = file_name
        .strip_suffix(".disabled")
        .unwrap_or(file_name)
        .strip_suffix(".jar")
        .unwrap_or(file_name);
    if let Some(pos) = stem.to_ascii_uppercase().find("HD_U_") {
        return Some(stem[pos..].to_string());
    }
    Some(stem.to_string())
}

fn upsert_addon(map: &mut HashMap<String, VersionAddon>, addon: VersionAddon) {
    let key = format!("{}:{}", addon.kind, addon.install_mode);
    map.entry(key).or_insert(addon);
}

fn collect_addons_from_json(doc: &Value, addons: &mut HashMap<String, VersionAddon>) {
    // 1. HMCL / PCL2 standard `patches` array
    if let Some(patches) = doc.get("patches").and_then(|p| p.as_array()) {
        for patch in patches {
            let pid = patch
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let ver = patch
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("installed")
                .to_string();
            match pid.as_str() {
                "forge" | "neoforge" | "fabric" | "quilt" | "optifine" | "liteloader" => {
                    upsert_addon(
                        addons,
                        VersionAddon {
                            kind: pid,
                            version: ver,
                            install_mode: if patch["fileName"].is_string() {
                                "mod_jar"
                            } else {
                                "version_json"
                            }
                            .into(),
                            file_name: patch["fileName"].as_str().map(str::to_owned),
                        },
                    );
                }
                _ => {}
            }
        }
    }

    // 2. Maven coordinates in `libraries`
    if let Some(libs) = doc.get("libraries").and_then(|l| l.as_array()) {
        for lib in libs {
            let Some(name) = lib.get("name").and_then(|n| n.as_str()) else {
                continue;
            };
            let parts: Vec<&str> = name.split(':').collect();
            if parts.len() < 3 {
                continue;
            }
            let (group, artifact, version) = (parts[0], parts[1], parts[2]);

            if group == "net.fabricmc" && artifact == "fabric-loader" {
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "fabric".to_string(),
                        version: version.to_string(),
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            } else if group == "org.quiltmc" && artifact == "quilt-loader" {
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "quilt".to_string(),
                        version: version.to_string(),
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            } else if group == "net.neoforged" && artifact == "neoforge" {
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "neoforge".to_string(),
                        version: version.to_string(),
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            } else if group == "net.minecraftforge"
                && (artifact == "forge" || artifact == "fmlloader")
            {
                let clean_ver = version
                    .split_once('-')
                    .map(|(_, r)| r)
                    .unwrap_or(version)
                    .to_string();
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "forge".to_string(),
                        version: clean_ver,
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            } else if group.eq_ignore_ascii_case("optifine")
                && artifact.eq_ignore_ascii_case("OptiFine")
            {
                let clean_ver = version
                    .split_once('_')
                    .map(|(_, r)| r)
                    .unwrap_or(version)
                    .to_string();
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "optifine".to_string(),
                        version: clean_ver,
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            } else if group == "com.mumfrey" && artifact == "liteloader" {
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "liteloader".to_string(),
                        version: version.to_string(),
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            }
        }
    }

    // 3. Game arguments (--fml.forgeVersion / --fml.neoForgeVersion / OptiFineTweaker)
    let mut arg_strings: Vec<String> = Vec::new();
    if let Some(mc_args) = doc.get("minecraftArguments").and_then(|v| v.as_str()) {
        arg_strings.extend(mc_args.split_whitespace().map(|s| s.to_string()));
    }
    if let Some(game_args) = doc
        .get("arguments")
        .and_then(|a| a.get("game"))
        .and_then(|g| g.as_array())
    {
        for item in game_args {
            if let Some(s) = item.as_str() {
                arg_strings.push(s.to_string());
            }
        }
    }

    for i in 0..arg_strings.len() {
        let a = &arg_strings[i];
        if a == "--fml.forgeVersion" {
            if let Some(v) = arg_strings.get(i + 1) {
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "forge".to_string(),
                        version: v.clone(),
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            }
        } else if a == "--fml.neoForgeVersion" {
            if let Some(v) = arg_strings.get(i + 1) {
                upsert_addon(
                    addons,
                    VersionAddon {
                        kind: "neoforge".to_string(),
                        version: v.clone(),
                        install_mode: "version_json".to_string(),
                        file_name: None,
                    },
                );
            }
        } else if a.contains("OptiFineTweaker") {
            upsert_addon(
                addons,
                VersionAddon {
                    kind: "optifine".to_string(),
                    version: "installed".to_string(),
                    install_mode: "version_json".to_string(),
                    file_name: None,
                },
            );
        } else if a.contains("LiteLoaderTweaker") {
            upsert_addon(
                addons,
                VersionAddon {
                    kind: "liteloader".to_string(),
                    version: "installed".to_string(),
                    install_mode: "version_json".to_string(),
                    file_name: None,
                },
            );
        }
    }
}

pub(crate) fn infer_mc_version(doc: &Value, folder_name: &str) -> String {
    // 1. patches[id == "game"].version
    if let Some(patches) = doc.get("patches").and_then(|p| p.as_array()) {
        for p in patches {
            if p.get("id").and_then(|v| v.as_str()) == Some("game") {
                if let Some(ver) = p.get("version").and_then(|v| v.as_str()) {
                    if !ver.trim().is_empty() {
                        return ver.trim().to_string();
                    }
                }
            }
        }
    }

    // 2. arguments.game --fml.mcVersion
    if let Some(game_args) = doc
        .get("arguments")
        .and_then(|a| a.get("game"))
        .and_then(|g| g.as_array())
    {
        for w in game_args.windows(2) {
            if w[0].as_str() == Some("--fml.mcVersion") {
                if let Some(v) = w[1].as_str() {
                    return v.to_string();
                }
            }
        }
    }

    // 3. clientVersion / inheritsFrom
    if let Some(cv) = doc.get("clientVersion").and_then(|v| v.as_str()) {
        if !cv.trim().is_empty() {
            return cv.trim().to_string();
        }
    }
    if let Some(inh) = doc.get("inheritsFrom").and_then(|v| v.as_str()) {
        if let Some(mc) = extract_mc_version_from_text(inh) {
            return mc;
        }
        return inh.to_string();
    }

    // 4. id or folder_name regex
    if let Some(id_str) = doc.get("id").and_then(|v| v.as_str()) {
        if let Some(mc) = extract_mc_version_from_text(id_str) {
            return mc;
        }
    }
    if let Some(mc) = extract_mc_version_from_text(folder_name) {
        return mc;
    }

    // 5. Fallback to assetIndex.id or folder_name
    doc.get("assetIndex")
        .and_then(|a| a.get("id"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| folder_name.to_string())
}

// Local scanning does not download missing parents. Launch resolves them online.
fn load_local_chain(root: &Path, id: &str, mut doc: Value) -> AppResult<Vec<Value>> {
    let mut seen = std::collections::HashSet::from([id.to_lowercase()]);
    let mut chain = Vec::new();
    while let Some(parent) = doc["inheritsFrom"].as_str() {
        if chain.len() >= 5 || !seen.insert(parent.to_lowercase()) {
            return Err(AppError::InvalidInput(format!(
                "版本 {id} 继承过深或存在循环"
            )));
        }
        let json = safe_join_under(&version_dir(root, parent)?, &format!("{parent}.json"))?;
        if !json.is_file() {
            break;
        }
        chain.push(doc);
        doc = serde_json::from_slice(&fs::read(json)?)?;
    }
    chain.push(doc);
    Ok(chain)
}

pub fn scan_installed_versions(
    root_path: &Path,
    runtimes: &[JavaRuntime],
    default_java: Option<&str>,
) -> AppResult<Vec<InstalledVersion>> {
    let versions_dir = safe_join_under(root_path, "versions")?;
    if !versions_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut dirs_to_scan: Vec<(String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(&versions_dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            let id = entry.file_name().to_string_lossy().to_string();
            if version_dir(root_path, &id)
                .and_then(|dir| safe_join_under(&dir, &format!("{id}.json")))
                .is_ok_and(|file| file.is_file())
            {
                dirs_to_scan.push((id, p));
            }
        }
    }

    let mut versions: Vec<InstalledVersion> = dirs_to_scan
        .into_par_iter()
        .filter_map(|(id, ver_dir)| {
            let json_path = safe_join_under(&ver_dir, &format!("{id}.json")).ok()?;
            let raw = fs::read_to_string(&json_path).ok()?;
            let chain = load_local_chain(root_path, &id, serde_json::from_str(&raw).ok()?).ok()?;
            let base = chain.last()?;
            let mc_version = infer_mc_version(base, base["id"].as_str().unwrap_or(&id));
            let version_type = chain
                .iter()
                .find_map(|doc| doc["type"].as_str())
                .unwrap_or("release")
                .to_owned();
            let main_class = chain
                .iter()
                .find_map(|doc| doc["mainClass"].as_str())
                .map(str::to_owned);
            let mut addon_map = HashMap::new();
            for doc in &chain {
                collect_addons_from_json(doc, &mut addon_map);
            }
            let main = main_class.as_deref().unwrap_or_default();
            for (prefix, kind) in [("net.fabricmc.", "fabric"), ("org.quiltmc.", "quilt")] {
                if main.starts_with(prefix) {
                    upsert_addon(
                        &mut addon_map,
                        VersionAddon {
                            kind: kind.into(),
                            version: "installed".into(),
                            install_mode: "version_json".into(),
                            file_name: None,
                        },
                    );
                }
            }

            // Check version isolation: <ver_dir>/mods exists OR <ver_dir>/saves exists OR PCL Setup.ini exists
            let isolated_mods = ver_dir.join("mods");
            let is_isolated = isolated_mods.is_dir()
                || ver_dir.join("saves").is_dir()
                || ver_dir.join("PCL").join("Setup.ini").is_file();
            let effective_base = if is_isolated {
                ver_dir.clone()
            } else {
                root_path.to_path_buf()
            };
            let mods_dir = safe_join_under(&effective_base, "mods").ok()?;

            // Also scan mods_dir for OptiFine*.jar installed as a mod
            if let Ok(entries) = fs::read_dir(&mods_dir) {
                for entry in entries.flatten() {
                    if entry.path().is_file() {
                        let fname = entry.file_name().to_string_lossy().to_string();
                        if let Some(of_ver) = parse_optifine_jar_version(&fname) {
                            upsert_addon(
                                &mut addon_map,
                                VersionAddon {
                                    kind: "optifine".to_string(),
                                    version: of_ver,
                                    install_mode: "mod_jar".to_string(),
                                    file_name: Some(fname),
                                },
                            );
                        }
                    }
                }
            }

            let mut addons: Vec<VersionAddon> = addon_map.into_values().collect();
            addons.sort_by(|a, b| a.kind.cmp(&b.kind));

            let mod_count = count_mods(&mods_dir);
            let shader_count = count_entries(&effective_base.join("shaderpacks"));
            let resourcepack_count = count_entries(&effective_base.join("resourcepacks"));
            let save_count = count_entries(&effective_base.join("saves"));
            let total_size = dir_size_shallow_plus(&ver_dir);

            let last_modified = fs::metadata(&json_path)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|st| DateTime::<Utc>::from(st).to_rfc3339());

            let major = chain
                .iter()
                .find_map(|doc| doc["javaVersion"]["majorVersion"].as_u64())
                .and_then(|v| u32::try_from(v).ok());
            let java_compat = check_java_requirement(&mc_version, runtimes, default_java, major);

            Some(InstalledVersion {
                id,
                root_path: root_path.to_string_lossy().to_string(),
                version_dir: ver_dir.to_string_lossy().to_string(),
                mods_dir: mods_dir.to_string_lossy().to_string(),
                is_isolated,
                mc_version,
                version_type,
                main_class,
                addons,
                mod_count,
                shader_count,
                resourcepack_count,
                save_count,
                total_size,
                last_modified,
                java_compat,
            })
        })
        .collect();

    versions.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    Ok(versions)
}

pub(crate) fn validate_version_id(id: &str) -> AppResult<()> {
    let stem = id
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if id.is_empty()
        || id.trim() != id
        || id.ends_with('.')
        || device
        || id.chars().any(char::is_control)
        || id.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
    {
        return Err(AppError::InvalidInput(format!("非法路径名称：{id}")));
    }
    Ok(())
}

fn reject_link(path: &Path) -> AppResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    if meta.file_type().is_symlink() || reparse {
        return Err(AppError::InvalidInput(format!(
            "拒绝访问符号链接或目录联接：{}",
            path.display()
        )));
    }
    Ok(())
}

/// Validate each existing component, including dangling links, before creating any missing suffix.
pub(crate) fn safe_join_under(base: &Path, rel: &str) -> AppResult<PathBuf> {
    use std::path::Component;
    if base.as_os_str().is_empty()
        || rel.is_empty()
        || rel.contains('\\')
        || Path::new(rel)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(AppError::InvalidInput(format!("非法相对路径：{rel}")));
    }
    reject_link(base)?;
    let mut path = base.to_path_buf();
    for part in rel.split('/') {
        validate_version_id(part)?;
        path.push(part);
        reject_link(&path)?;
    }
    if !path.starts_with(base) || path == base {
        return Err(AppError::InvalidInput(format!("路径越界：{rel}")));
    }
    Ok(path)
}

pub(crate) fn version_dir(root: &Path, id: &str) -> AppResult<PathBuf> {
    validate_version_id(id)?;
    safe_join_under(root, &format!("versions/{id}"))
}

pub fn rename_version(root_path: &Path, old_id: &str, new_id: &str) -> AppResult<()> {
    let old = version_dir(root_path, old_id)?;
    let new = version_dir(root_path, new_id)?;
    if old == new {
        return Ok(());
    }
    let src = safe_join_under(&old, &format!("{old_id}.json"))?;
    let dst = safe_join_under(&old, &format!("{new_id}.json"))?;
    let jar = safe_join_under(&old, &format!("{old_id}.jar"))?;
    let new_jar = safe_join_under(&old, &format!("{new_id}.jar"))?;
    if new.exists() || dst.exists() || new_jar.exists() {
        return Err(AppError::InvalidInput(format!(
            "目标版本或文件已存在：{new_id}"
        )));
    }
    let mut doc: Value = serde_json::from_slice(&fs::read(&src)?)?;
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| AppError::InvalidInput("无效的版本 JSON".into()))?;
    obj.insert("id".into(), Value::from(new_id));
    if obj.get("jar").and_then(Value::as_str) == Some(old_id) {
        obj.insert("jar".into(), Value::from(new_id));
    }
    super::version_installer::backup_version_json(&src)?;
    super::version_installer::write_version_json(&dst, &doc)?;
    let mut moved_jar = false;
    let mut moved_dir = false;
    let result = (|| -> std::io::Result<()> {
        if jar.is_file() {
            fs::rename(&jar, &new_jar)?;
            moved_jar = true;
        }
        fs::rename(&old, &new)?;
        moved_dir = true;
        fs::remove_file(new.join(format!("{old_id}.json")))
    })();
    if let Err(e) = result {
        let rollback = (|| -> std::io::Result<()> {
            if moved_dir {
                fs::rename(&new, &old)?;
            }
            if moved_jar {
                fs::rename(&new_jar, &jar)?;
            }
            fs::remove_file(dst)
        })();
        if let Err(err) = rollback {
            return Err(AppError::Other(format!("重命名失败：{e}，回滚失败：{err}")));
        }
        return Err(e.into());
    }
    Ok(())
}

pub fn delete_version(root_path: &Path, version_id: &str) -> AppResult<()> {
    let target = version_dir(root_path, version_id)?;
    if !target.is_dir()
        || fs::canonicalize(&target)?.parent()
            != Some(fs::canonicalize(root_path.join("versions"))?.as_path())
    {
        return Err(AppError::InvalidInput(
            "拒绝删除非 versions 直接子目录".into(),
        ));
    }
    fs::remove_dir_all(target)?;
    Ok(())
}

#[cfg(test)]
mod path_regressions {
    use super::*;

    #[test]
    fn path_components_and_inheritance() -> AppResult<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        for bad in [
            "..",
            "../a",
            "a/../b",
            "C:/a",
            r"\\server\share",
            r"..\a",
            "/root",
            "file:ads",
            "CON.jar",
            "name.",
        ] {
            assert!(safe_join_under(base, bad).is_err(), "{bad}");
        }
        let v = version_dir(base, "b")?;
        fs::create_dir_all(&v)?;
        fs::write(v.join("b.json"), br#"{"inheritsFrom":"a"}"#)?;
        assert!(load_local_chain(base, "a", serde_json::json!({"inheritsFrom":"b"})).is_err());
        Ok(())
    }
}
