use super::TempFile;
use crate::core::version_scanner::safe_join_under;
use crate::error::{AppError, AppResult};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use uuid::Uuid;

// ============================================================
// Pure JSON Patching Helpers (used by installer & unit tests)
// ============================================================

pub fn backup_version_json(json_path: &Path) -> AppResult<()> {
    create_version_backup(json_path).map(|_| ())
}

pub(super) fn create_version_backup(json_path: &Path) -> AppResult<Option<PathBuf>> {
    if !json_path.is_file() {
        return Ok(None);
    }
    let parent = json_path
        .parent()
        .ok_or_else(|| AppError::InvalidInput("缺少版本目录".into()))?;
    let stem = json_path.file_stem().unwrap_or_default().to_string_lossy();
    let original = safe_join_under(parent, &format!("{stem}.orig.json"))?;
    let dest = if original.exists() {
        safe_join_under(
            parent,
            &format!(
                "{stem}.{}.{}.json.bak",
                chrono::Utc::now().format("%Y%m%d-%H%M%S"),
                Uuid::new_v4()
            ),
        )?
    } else {
        original
    };
    let mut out = File::create_new(&dest)?;
    std::io::copy(&mut File::open(json_path)?, &mut out)?;
    out.sync_all()?;
    Ok(Some(dest))
}

pub(super) fn prepare_version_json(path: &Path, doc: &Value) -> AppResult<TempFile> {
    let tmp = TempFile(path.with_file_name(format!("{}.json.tmp", Uuid::new_v4())));
    let mut file = File::create_new(&tmp.0)?;
    serde_json::to_writer_pretty(&mut file, doc)?;
    file.sync_all()?;
    drop(file);
    Ok(tmp)
}

pub(crate) fn write_version_json(path: &Path, doc: &Value) -> AppResult<()> {
    let tmp = prepare_version_json(path, doc)?;
    fs::rename(&tmp.0, path)?;
    Ok(())
}

pub(super) fn ensure_patches_array(doc: &mut Value, mc_version: &str) {
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    if !obj.get("patches").is_some_and(Value::is_array) {
        obj.insert("patches".into(), json!([]));
    }
    let entry = obj
        .entry("patches".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(arr) = entry.as_array_mut() {
        if !arr
            .iter()
            .any(|p| p.get("id").and_then(|v| v.as_str()) == Some("game"))
        {
            arr.insert(
                0,
                json!({
                    "id": "game",
                    "version": mc_version
                }),
            );
        }
    }
}

pub(super) fn upsert_patch_entry(doc: &mut Value, mc_version: &str, id: &str, version: &str) {
    ensure_patches_array(doc, mc_version);
    if let Some(arr) = doc.get_mut("patches").and_then(|v| v.as_array_mut()) {
        if let Some(existing) = arr
            .iter_mut()
            .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id))
        {
            if let Some(m) = existing.as_object_mut() {
                m.insert("version".to_string(), Value::String(version.to_string()));
            }
        } else {
            arr.push(json!({
                "id": id,
                "version": version
            }));
        }
    }
}

pub(crate) fn has_loader(base_doc: &Value, patch_id: &str) -> bool {
    base_doc["patches"]
        .as_array()
        .is_some_and(|a| a.iter().any(|p| p["id"] == patch_id))
        || base_doc["libraries"].as_array().is_some_and(|a| {
            a.iter()
                .any(|l| family_library(l["name"].as_str().unwrap_or(""), patch_id))
        })
        || (matches!(patch_id, "forge" | "neoforge")
            && base_doc["arguments"]["game"].as_array().is_some_and(|a| {
                a.iter().any(|arg| {
                    arg.as_str()
                        .is_some_and(|s| s.starts_with("--fml.") || s == "--launchTarget")
                })
            }))
}

pub fn merge_loader_profile_into_version(
    base_doc: &mut Value,
    mc_version: &str,
    patch_id: &str,
    patch_version: &str,
    profile_doc: &Value,
) {
    if !base_doc.is_object() {
        return;
    }
    if has_loader(base_doc, patch_id) {
        remove_addon_from_version_doc(base_doc, patch_id);
    }
    let mut owned = json!({});
    if let Some(main) = profile_doc["mainClass"].as_str() {
        base_doc["mainClass"] = json!(main);
    }
    if let Some(new_libs) = profile_doc["libraries"].as_array() {
        if !base_doc["libraries"].is_array() {
            base_doc["libraries"] = json!([])
        }
        if let Some(libs) = base_doc["libraries"].as_array_mut() {
            // Put overrides before vanilla entries, retaining rule-specific variants.
            let mut added = vec![];
            let mut merged = Vec::new();
            for lib in new_libs {
                if let Some(pos) = libs.iter().position(|old| old == lib) {
                    libs.remove(pos);
                } else {
                    added.push(lib["name"].clone());
                }
                merged.push(lib.clone());
            }
            merged.append(libs);
            *libs = merged;
            owned["libraries"] = Value::Array(added);
        }
    }
    for section in ["game", "jvm"] {
        if let Some(block) = profile_doc["arguments"][section]
            .as_array()
            .filter(|b| !b.is_empty())
        {
            if !base_doc["arguments"].is_object() {
                base_doc["arguments"] = json!({})
            }
            if !base_doc["arguments"][section].is_array() {
                base_doc["arguments"][section] = json!([])
            }
            if let Some(target) = base_doc["arguments"][section].as_array_mut() {
                target.extend_from_slice(block);
                owned[section] = json!(block);
            }
        }
    }
    if let Some(args) = profile_doc["minecraftArguments"].as_str() {
        owned["legacy"] = base_doc["minecraftArguments"].clone();
        owned["replacement"] = json!(args);
        base_doc["minecraftArguments"] = json!(args);
    }
    upsert_patch_entry(base_doc, mc_version, patch_id, patch_version);
    if let Some(patch) = patch_mut(base_doc, patch_id) {
        patch["craftShelf"] = owned;
    }
}

pub(super) fn patch_mut<'a>(doc: &'a mut Value, kind: &str) -> Option<&'a mut Value> {
    doc.get_mut("patches")?
        .as_array_mut()?
        .iter_mut()
        .find(|p| p["id"] == kind)
}

pub fn patch_version_doc_optifine(base_doc: &mut Value, mc_version: &str, of_version: &str) {
    let coord = format!("optifine:OptiFine:{mc_version}_{of_version}");
    if let Some(obj) = base_doc.as_object_mut() {
        // Ensure libraries contains OptiFine coordinate
        let libs = obj
            .entry("libraries".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = libs.as_array_mut() {
            arr.retain(|l| {
                !l.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.to_lowercase().starts_with("optifine:optifine:"))
                    .unwrap_or(false)
            });
            arr.push(json!({ "name": coord }));
            let has_lw = arr.iter().any(|l| {
                l.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| n.starts_with("net.minecraft:launchwrapper:"))
                    .unwrap_or(false)
            });
            if !has_lw {
                arr.push(json!({ "name": "net.minecraft:launchwrapper:1.12" }));
            }
        }

        // Add --tweakClass optifine.OptiFineTweaker
        if obj
            .get("arguments")
            .and_then(|a| a["game"].as_array())
            .is_some_and(|g| !g.is_empty())
            || !obj.contains_key("minecraftArguments")
        {
            if !obj.get("arguments").is_some_and(Value::is_object) {
                obj.insert("arguments".into(), json!({}));
            }
            if let Some(a) = obj.get_mut("arguments") {
                if !a["game"].is_array() {
                    a["game"] = json!([]);
                }
            }
            if let Some(game) = obj
                .get_mut("arguments")
                .and_then(|a| a.get_mut("game"))
                .and_then(|g| g.as_array_mut())
            {
                let has_tweak = game
                    .iter()
                    .any(|v| v.as_str() == Some("optifine.OptiFineTweaker"));
                if !has_tweak {
                    game.push(Value::String("--tweakClass".to_string()));
                    game.push(Value::String("optifine.OptiFineTweaker".to_string()));
                }
            }
        } else if let Some(mc_args) = obj.get("minecraftArguments").and_then(|v| v.as_str()) {
            if !mc_args.contains("optifine.OptiFineTweaker") {
                obj.insert(
                    "minecraftArguments".to_string(),
                    Value::String(format!("{mc_args} --tweakClass optifine.OptiFineTweaker")),
                );
            }
        }

        // Only override mainClass if vanilla
        let current_mc = obj.get("mainClass").and_then(|v| v.as_str()).unwrap_or("");
        if current_mc.is_empty() || current_mc == "net.minecraft.client.main.Main" {
            obj.insert(
                "mainClass".to_string(),
                Value::String("net.minecraft.launchwrapper.Launch".to_string()),
            );
        }
    }

    upsert_patch_entry(base_doc, mc_version, "optifine", of_version);
}

fn family_library(name: &str, kind: &str) -> bool {
    match kind {
        "fabric" => name.starts_with("net.fabricmc:"),
        "quilt" => name.starts_with("org.quiltmc:"),
        "forge" | "neoforge" => {
            name.starts_with(if kind == "forge" {
                "net.minecraftforge:"
            } else {
                "net.neoforged"
            }) || name.starts_with("cpw.mods:")
                || name.starts_with("net.minecraft:client:")
        }
        "optifine" => name.to_ascii_lowercase().starts_with("optifine:"),
        "liteloader" => name.starts_with("com.mumfrey:liteloader:"),
        _ => false,
    }
}

fn needs_launchwrapper(doc: &Value) -> bool {
    doc["patches"].as_array().is_some_and(|a| {
        a.iter().any(|p| {
            matches!(
                p["id"].as_str(),
                Some("forge" | "neoforge" | "liteloader" | "optifine")
            ) && p["fileName"].is_null()
        })
    }) || doc["libraries"].as_array().is_some_and(|a| {
        a.iter().any(|l| {
            ["forge", "neoforge", "liteloader", "optifine"]
                .iter()
                .any(|k| family_library(l["name"].as_str().unwrap_or(""), k))
        })
    }) || doc["minecraftArguments"]
        .as_str()
        .is_some_and(|s| s.contains("--tweakClass"))
        || doc["arguments"]["game"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "--tweakClass"))
}

// Compatibility for profiles installed before CraftShelf recorded full blocks.
fn strip_loader_args(args: &mut Vec<Value>, kind: &str) {
    let forge = matches!(kind, "forge" | "neoforge");
    let mut i = 0;
    while i < args.len() {
        let key = args[i].as_str().unwrap_or("");
        let next = args.get(i + 1).and_then(Value::as_str).unwrap_or("");
        let tweak = key == "--tweakClass"
            && match kind {
                "optifine" => next == "optifine.OptiFineTweaker",
                "liteloader" => next.ends_with("LiteLoaderTweaker"),
                "forge" | "neoforge" => next.ends_with("FMLTweaker"),
                _ => false,
            };
        let pair = forge
            && (key.starts_with("--fml.")
                || key == "--launchTarget"
                || (matches!(
                    key,
                    "-p" | "--module-path"
                        | "--add-opens"
                        | "--add-exports"
                        | "--add-modules"
                        | "--add-reads"
                ) && (next.contains("${library_directory}")
                    || next.contains("cpw.mods")
                    || next.contains("forge")
                    || next.contains("securejarhandler")
                    || next == "ALL-MODULE-PATH"
                    || next.ends_with("=ALL-UNNAMED"))));
        let single = forge
            && [
                "--launchTarget=",
                "-DignoreList=",
                "-DmergeModules=",
                "-DlibraryDirectory=",
                "-DlegacyClassPath=",
                "-Dfml.",
                "-Dforge.",
                "-Dneoforge.",
                "-Djava.net.preferIPv6Addresses=",
            ]
            .iter()
            .any(|prefix| key.starts_with(prefix));
        let orphan = forge
            && !key.starts_with('-')
            && key.contains('/')
            && (key.ends_with("=cpw.mods.securejarhandler")
                || key.ends_with("=cpw.mods.bootstraplauncher")
                || key.ends_with("=net.minecraftforge.securemodules"));
        if tweak || pair || single || orphan {
            let count = if tweak
                || (pair && !key.contains('=') && !next.is_empty() && !next.starts_with('-'))
            {
                2
            } else {
                1
            };
            args.drain(i..i + count);
        } else {
            i += 1
        }
    }
}

pub fn remove_addon_from_version_doc(doc: &mut Value, addon_kind: &str) -> bool {
    let kind = addon_kind.trim().to_ascii_lowercase();
    let kind = kind.as_str();
    if !matches!(
        kind,
        "optifine" | "forge" | "neoforge" | "fabric" | "quilt" | "liteloader"
    ) {
        return false;
    }
    let before = doc.clone();
    let patch = before["patches"].as_array().and_then(|a| {
        a.iter().find(|p| {
            p["id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(kind))
        })
    });
    let owned = patch.map(|p| &p["craftShelf"]).unwrap_or(&Value::Null);
    if let Some(a) = doc.get_mut("patches").and_then(Value::as_array_mut) {
        a.retain(|p| {
            !p["id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(kind))
        });
    }
    if let Some(libs) = doc.get_mut("libraries").and_then(Value::as_array_mut) {
        libs.retain(|l| {
            !family_library(l["name"].as_str().unwrap_or(""), kind)
                && !owned["libraries"]
                    .as_array()
                    .is_some_and(|a| l["name"].is_string() && a.contains(&l["name"]))
        });
    }
    for section in ["jvm", "game"] {
        if let Some(args) = doc
            .get_mut("arguments")
            .and_then(|a| a.get_mut(section))
            .and_then(Value::as_array_mut)
        {
            if let Some(block) = owned[section].as_array().filter(|b| !b.is_empty()) {
                if let Some(pos) = args
                    .windows(block.len())
                    .rposition(|w| w == block.as_slice())
                {
                    args.drain(pos..pos + block.len());
                }
            }
            if section == "game" || owned.is_null() {
                strip_loader_args(args, kind);
            }
        }
    }
    if owned["replacement"].is_string() && doc["minecraftArguments"] == owned["replacement"] {
        if owned["legacy"].is_null() {
            if let Some(m) = doc.as_object_mut() {
                m.remove("minecraftArguments");
            }
        } else {
            doc["minecraftArguments"] = owned["legacy"].clone();
        }
    }
    if let Some(raw) = doc["minecraftArguments"].as_str() {
        let mut args: Vec<_> = raw.split_whitespace().map(Value::from).collect();
        let len = args.len();
        strip_loader_args(&mut args, kind);
        if args.len() != len {
            doc["minecraftArguments"] = json!(args
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "));
        }
    }
    let main = doc["mainClass"].as_str().unwrap_or("");
    let reset = match kind {
        "fabric" => main.contains("fabricmc"),
        "quilt" => main.contains("quiltmc"),
        "forge" | "neoforge"
            if main.contains("modlauncher")
                || main.contains("bootstraplauncher")
                || main.contains("forge.") =>
        {
            true
        }
        "forge" | "neoforge" | "optifine" | "liteloader" => {
            main == "net.minecraft.launchwrapper.Launch" && !needs_launchwrapper(doc)
        }
        _ => false,
    };
    if reset {
        doc["mainClass"] = json!("net.minecraft.client.main.Main");
    }
    before != *doc
}
