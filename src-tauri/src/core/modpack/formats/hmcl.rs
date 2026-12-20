use crate::core::modpack::archive::{
    read_entry_text_capped, ZipEntryMeta, MAX_PACK_MANIFEST_BYTES,
};
use crate::core::modpack::formats::{
    collect_bundled_and_override_stats, has_subdir, infer_env_from_bundled_jars,
};
use crate::core::modpack::{clean_loader_version, OverrideLayer, ParsedModpack};
use crate::error::{AppError, AppResult};
use crate::models::ModpackFormat;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek};
use zip::ZipArchive;

pub fn parse<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
    modpack_json_idx: usize,
    rel_map: &HashMap<String, usize>,
    fallback_name: &str,
) -> AppResult<ParsedModpack> {
    let raw = read_entry_text_capped(
        archive,
        modpack_json_idx,
        MAX_PACK_MANIFEST_BYTES,
        "modpack.json",
    )?;
    let doc: Value = serde_json::from_str(&raw)
        .map_err(|e| AppError::InvalidInput(format!("HMCL modpack.json 格式无效: {e}")))?;

    let mut mc_version = doc
        .get("gameVersion")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut loader: Option<String> = None;
    let mut loader_version: Option<String> = None;
    let mut optifine_version: Option<String> = None;

    // Some legacy HMCL packs include `minecraft/pack.json` containing patches[]
    if let Some(&pack_json_idx) = rel_map.get("minecraft/pack.json") {
        if let Ok(pack_raw) =
            read_entry_text_capped(archive, pack_json_idx, MAX_PACK_MANIFEST_BYTES, "pack.json")
        {
            if let Ok(pack_doc) = serde_json::from_str::<Value>(&pack_raw) {
                if let Some(patches) = pack_doc.get("patches").and_then(|v| v.as_array()) {
                    for p in patches {
                        let pid = p
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let ver = p
                            .get("version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if pid == "game" && mc_version.is_none() && !ver.is_empty() {
                            mc_version = Some(ver.to_string());
                        } else if matches!(pid.as_str(), "forge" | "neoforge" | "fabric" | "quilt")
                        {
                            let cleaned = clean_loader_version(&pid, ver, mc_version.as_deref());
                            loader = Some(pid);
                            loader_version = if cleaned.is_empty() {
                                None
                            } else {
                                Some(cleaned)
                            };
                        } else if pid == "optifine" && !ver.is_empty() {
                            optifine_version = Some(ver.to_string());
                        }
                    }
                }
            }
        }
    }

    let mut override_layers = Vec::new();
    if has_subdir(entries, root_prefix, "minecraft") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}minecraft/"),
            target_subdir: String::new(),
        });
    } else if has_subdir(entries, root_prefix, "overrides") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}overrides/"),
            target_subdir: String::new(),
        });
    }

    let (bundled_mods, override_file_count, override_total_bytes) =
        collect_bundled_and_override_stats(entries, &override_layers);

    let mut warnings = Vec::new();
    if mc_version.is_none() || loader.is_none() {
        let (inferred_mc, inferred_loader) =
            infer_env_from_bundled_jars(archive, entries, &bundled_mods, 12);
        if mc_version.is_none() {
            mc_version = inferred_mc;
        }
        if loader.is_none() {
            loader = inferred_loader;
            if loader.is_some() {
                warnings
                    .push("HMCL 旧版清单未声明加载器，已从内置模组自动推断，请安装前确认。".into());
            }
        }
    }

    let name = doc
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    let pack_version = doc
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("1.0.0")
        .trim()
        .to_string();
    let author = doc
        .get("author")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let description = doc
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let needs_mc_confirm = mc_version.is_none() || (loader.is_none() && !bundled_mods.is_empty());

    Ok(ParsedModpack {
        format: ModpackFormat::Hmcl,
        archive_root_prefix: root_prefix.to_string(),
        name,
        pack_version,
        author,
        description,
        mc_version,
        loader,
        loader_version,
        optifine_version,
        accent_color: Some("#0EA5E9".to_string()),
        min_memory_mb: None,
        override_layers,
        bundled_mods,
        remote_files: Vec::new(),
        override_file_count,
        override_total_bytes,
        needs_mc_confirm,
        warnings,
    })
}
