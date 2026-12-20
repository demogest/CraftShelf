use crate::core::modpack::archive::{
    read_entry_text_capped, ZipEntryMeta, MAX_PACK_MANIFEST_BYTES,
};
use crate::core::modpack::formats::{
    collect_bundled_and_override_stats, has_subdir, infer_env_from_bundled_jars,
};
use crate::core::modpack::{clean_loader_version, OverrideLayer, ParsedModpack};
use crate::error::AppResult;
use crate::models::ModpackFormat;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Seek};
use zip::ZipArchive;

/// Parse a MultiMC / PrismLauncher `instance.cfg` INI text into key-value pairs.
pub fn parse_instance_cfg(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_string();
            let val = v
                .trim()
                .replace("\\n", "\n")
                .replace("\\t", "\t");
            map.insert(key, val);
        }
    }
    map
}

pub fn parse<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
    instance_cfg_idx: Option<usize>,
    mmc_pack_idx: Option<usize>,
    fallback_name: &str,
) -> AppResult<ParsedModpack> {
    let cfg = match instance_cfg_idx {
        Some(idx) => {
            let raw =
                read_entry_text_capped(archive, idx, MAX_PACK_MANIFEST_BYTES, "instance.cfg")?;
            parse_instance_cfg(&raw)
        }
        None => HashMap::new(),
    };

    let mut mc_version: Option<String> = None;
    let mut loader: Option<String> = None;
    let mut loader_version: Option<String> = None;

    if let Some(idx) = mmc_pack_idx {
        let raw =
            read_entry_text_capped(archive, idx, MAX_PACK_MANIFEST_BYTES, "mmc-pack.json")?;
        if let Ok(doc) = serde_json::from_str::<Value>(&raw) {
            if let Some(comps) = doc.get("components").and_then(|v| v.as_array()) {
                for comp in comps {
                    let uid = comp
                        .get("uid")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let ver = comp
                        .get("version")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if uid == "net.minecraft" && !ver.is_empty() {
                        mc_version = Some(ver.to_string());
                    }
                }
                for comp in comps {
                    let uid = comp
                        .get("uid")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let ver = comp
                        .get("version")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    let mapped = match uid {
                        "net.fabricmc.fabric-loader" => Some("fabric"),
                        "org.quiltmc.quilt-loader" => Some("quilt"),
                        "net.neoforged" => Some("neoforge"),
                        "net.minecraftforge" => Some("forge"),
                        _ => None,
                    };
                    if let Some(kind) = mapped {
                        let cleaned = clean_loader_version(kind, ver, mc_version.as_deref());
                        loader = Some(kind.to_string());
                        loader_version = if cleaned.is_empty() {
                            None
                        } else {
                            Some(cleaned)
                        };
                    }
                }
            }
        }
    }

    // Legacy MultiMC instance.cfg fallback for IntendedVersion
    if mc_version.is_none() {
        mc_version = cfg
            .get("IntendedVersion")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }

    // MultiMC / Prism stores game dir under `.minecraft/` or `minecraft/`
    let mut override_layers = Vec::new();
    if has_subdir(entries, root_prefix, ".minecraft") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}.minecraft/"),
            target_subdir: String::new(),
        });
    } else if has_subdir(entries, root_prefix, "minecraft") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}minecraft/"),
            target_subdir: String::new(),
        });
    }

    let (bundled_mods, override_file_count, override_total_bytes) =
        collect_bundled_and_override_stats(entries, &override_layers);

    if mc_version.is_none() || loader.is_none() {
        let (inferred_mc, inferred_loader) =
            infer_env_from_bundled_jars(archive, entries, &bundled_mods, 10);
        if mc_version.is_none() {
            mc_version = inferred_mc;
        }
        if loader.is_none() {
            loader = inferred_loader;
        }
    }

    let name = cfg
        .get("name")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    let description = cfg.get("notes").cloned().unwrap_or_default();
    let min_memory_mb = cfg
        .get("MaxMemAlloc")
        .or_else(|| cfg.get("MinMemAlloc"))
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v >= 512);

    let needs_mc_confirm = mc_version.is_none();

    Ok(ParsedModpack {
        format: ModpackFormat::Multimc,
        archive_root_prefix: root_prefix.to_string(),
        name,
        pack_version: "1.0.0".to_string(),
        author: String::new(),
        description,
        mc_version,
        loader,
        loader_version,
        optifine_version: None,
        accent_color: Some("#8B5CF6".to_string()),
        min_memory_mb,
        override_layers,
        bundled_mods,
        remote_files: Vec::new(),
        override_file_count,
        override_total_bytes,
        needs_mc_confirm,
        warnings: Vec::new(),
    })
}

/// Build `instance.cfg` content for MultiMC / PrismLauncher export.
pub fn build_instance_cfg(name: &str, description: &str) -> String {
    let escaped_notes = description
        .replace('\r', "")
        .replace('\n', "\\n");
    let mut out = String::new();
    out.push_str("InstanceType=OneSix\n");
    out.push_str(&format!("name={}\n", name.trim()));
    if !escaped_notes.is_empty() {
        out.push_str(&format!("notes={escaped_notes}\n"));
    }
    out
}

/// Build `mmc-pack.json` content for MultiMC / PrismLauncher export.
pub fn build_mmc_pack_json(
    mc_version: &str,
    loader: &str,
    loader_version: Option<&str>,
) -> AppResult<String> {
    let mut components = Vec::new();
    if !mc_version.trim().is_empty() {
        components.push(json!({
            "important": true,
            "uid": "net.minecraft",
            "version": mc_version.trim()
        }));
    }
    let loader_uid = match loader.trim().to_ascii_lowercase().as_str() {
        "fabric" => Some("net.fabricmc.fabric-loader"),
        "quilt" => Some("org.quiltmc.quilt-loader"),
        "neoforge" => Some("net.neoforged"),
        "forge" | "forge-legacy" => Some("net.minecraftforge"),
        _ => None,
    };
    if let Some(uid) = loader_uid {
        let ver = loader_version.map(str::trim).unwrap_or("");
        if !ver.is_empty() {
            components.push(json!({
                "uid": uid,
                "version": ver
            }));
        }
    }
    let doc = json!({
        "formatVersion": 1,
        "components": components,
    });
    Ok(serde_json::to_string_pretty(&doc)?)
}
