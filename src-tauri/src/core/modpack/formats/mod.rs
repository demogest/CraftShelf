pub mod craftshelf;
pub mod curseforge;
pub mod generic_zip;
pub mod hmcl;
pub mod mcbbs;
pub mod mrpack;
pub mod multimc;

use crate::core::fs_safety;
use crate::core::mod_parser::parse_mod_from_bytes;
use crate::core::modpack::archive::{
    is_disabled_jar_name, is_mod_jar_name, read_entry_capped, strip_prefix, ZipEntryMeta,
};
use crate::core::modpack::{
    clean_loader_version, normalize_loader_kind, BundledModEntry, OverrideLayer,
};
use crate::models::ModLoader;
use std::collections::HashMap;
use std::io::{Read, Seek};
use zip::ZipArchive;

/// Parse a CurseForge-style loader identifier such as `"forge-47.3.0"`, `"fabric-0.15.11"`,
/// `"neoforge-21.1.72"`, or `"quilt-0.25.0"` into `(loader_kind, loader_version)`.
pub fn parse_prefixed_loader_id(raw: &str, mc_version: Option<&str>) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    for (prefix, kind) in [
        ("neoforge-", "neoforge"),
        ("fabric-", "fabric"),
        ("quilt-", "quilt"),
        ("forge-", "forge"),
    ] {
        if lower.starts_with(prefix) {
            let ver = clean_loader_version(kind, &trimmed[prefix.len()..], mc_version);
            return Some((kind.to_string(), ver));
        }
    }
    normalize_loader_kind(trimmed).map(|k| (k, String::new()))
}

/// Validate that a manifest override directory name (e.g. `"overrides"`) is safe and relative.
pub fn sanitize_override_dir_name(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim().trim_matches('/');
    if trimmed.is_empty() {
        return "overrides".to_string();
    }
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || fs_safety::sanitize_single_filename(seg).is_err() {
            return "overrides".to_string();
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        "overrides".to_string()
    } else {
        parts.join("/")
    }
}

/// Collect bundled mods (`mods/*.jar` / `mods/*.jar.disabled`) and non-mod override file stats
/// across ordered `OverrideLayer`s (later layers override earlier layers on identical paths).
pub fn collect_bundled_and_override_stats(
    entries: &[ZipEntryMeta],
    layers: &[OverrideLayer],
) -> (Vec<BundledModEntry>, usize, u64) {
    let mut bundled_by_path: HashMap<String, BundledModEntry> = HashMap::new();
    let mut non_mod_overrides: HashMap<String, u64> = HashMap::new();

    for (layer_idx, layer) in layers.iter().enumerate() {
        for e in entries {
            let rel_in_layer = if layer.archive_prefix.is_empty() {
                e.normalized.as_str()
            } else {
                let Some(rest) = e.normalized.strip_prefix(&layer.archive_prefix) else {
                    continue;
                };
                rest
            };
            if rel_in_layer.is_empty() {
                continue;
            }
            let target_rel = if layer.target_subdir.is_empty() {
                rel_in_layer.to_string()
            } else {
                format!(
                    "{}/{}",
                    layer.target_subdir.trim_end_matches('/'),
                    rel_in_layer
                )
            };

            // Check if this file belongs directly under `mods/` and is a mod JAR
            if let Some(mod_file) = target_rel
                .strip_prefix("mods/")
                .or_else(|| target_rel.strip_prefix("Mods/"))
            {
                if !mod_file.contains('/')
                    && is_mod_jar_name(mod_file)
                    && fs_safety::sanitize_single_filename(mod_file).is_ok()
                {
                    let key = format!("mods/{}", mod_file.to_ascii_lowercase());
                    let enabled = !is_disabled_jar_name(mod_file);
                    bundled_by_path.insert(
                        key,
                        BundledModEntry {
                            zip_entry_name: e.raw_name.clone(),
                            file_name: mod_file.to_string(),
                            target_rel_path: format!("mods/{mod_file}"),
                            enabled,
                            file_size: e.size,
                            display_name: None,
                            version: None,
                            expected_sha256: None,
                            layer_priority: layer_idx,
                        },
                    );
                    continue;
                }
            }

            non_mod_overrides.insert(target_rel.to_ascii_lowercase(), e.size);
        }
    }

    let mut bundled: Vec<BundledModEntry> = bundled_by_path.into_values().collect();
    bundled.sort_by(|a, b| {
        a.file_name
            .to_ascii_lowercase()
            .cmp(&b.file_name.to_ascii_lowercase())
    });

    let override_count = non_mod_overrides.len();
    let override_bytes = non_mod_overrides
        .values()
        .copied()
        .fold(0u64, |acc, s| acc.saturating_add(s));
    (bundled, override_count, override_bytes)
}

/// Sample up to `max_samples` bundled mod JARs inside `archive` to infer the dominant
/// `(mc_version, loader)` when a pack manifest omits them (e.g. legacy HMCL or generic ZIP).
pub fn infer_env_from_bundled_jars<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entries: &[ZipEntryMeta],
    bundled: &[BundledModEntry],
    max_samples: usize,
) -> (Option<String>, Option<String>) {
    let mut index_by_raw: HashMap<&str, usize> = HashMap::with_capacity(entries.len());
    for e in entries {
        index_by_raw.insert(e.raw_name.as_str(), e.index);
    }

    let mut loader_votes: HashMap<&'static str, usize> = HashMap::new();
    let mut mc_votes: HashMap<String, usize> = HashMap::new();
    const MAX_SAMPLE_JAR_BYTES: u64 = 16 * 1024 * 1024; // 16 MiB cap per sample jar

    let mut sampled = 0usize;
    for item in bundled {
        if sampled >= max_samples {
            break;
        }
        if item.file_size == 0 || item.file_size > MAX_SAMPLE_JAR_BYTES {
            continue;
        }
        let Some(&idx) = index_by_raw.get(item.zip_entry_name.as_str()) else {
            continue;
        };
        let Ok(bytes) = read_entry_capped(archive, idx, MAX_SAMPLE_JAR_BYTES, &item.file_name)
        else {
            continue;
        };
        sampled += 1;
        let parsed = parse_mod_from_bytes(&bytes, String::new(), &item.file_name);
        match parsed.info.loader {
            ModLoader::Fabric => *loader_votes.entry("fabric").or_insert(0) += 1,
            ModLoader::Neoforge => *loader_votes.entry("neoforge").or_insert(0) += 1,
            ModLoader::Forge | ModLoader::ForgeLegacy => {
                *loader_votes.entry("forge").or_insert(0) += 1
            }
            ModLoader::Quilt => *loader_votes.entry("quilt").or_insert(0) += 1,
            ModLoader::Unknown => {}
        }
        if let Some(raw_mc) = parsed.info.mc_version.as_deref() {
            if let Some(exact) = extract_exact_mc_version(raw_mc) {
                *mc_votes.entry(exact).or_insert(0) += 1;
            }
        }
        if let Some(from_name) = extract_exact_mc_version(&item.file_name) {
            *mc_votes.entry(from_name).or_insert(0) += 1;
        }
    }

    let best_loader = loader_votes
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(k, _)| k.to_string());
    let best_mc = mc_votes
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(v, _)| v);
    (best_mc, best_loader)
}

/// Extract a Minecraft version token like `1.21.4`, `1.20.1`, `1.12.2`, `1.21` from text.
pub fn extract_exact_mc_version(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'1'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'.'
            && bytes[i + 2].is_ascii_digit()
        {
            if i > 0 && bytes[i - 1].is_ascii_digit() {
                i += 1;
                continue;
            }
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let minor_str = &text[start + 2..i];
            let minor: u32 = minor_str.parse().unwrap_or(999);
            if minor <= 30 {
                if i + 1 < bytes.len() && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit() {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                return Some(text[start..i].to_string());
            }
        }
        i += 1;
    }
    None
}

/// Helper to check whether any entry starts with `<root_prefix><subdir>/`.
pub fn has_subdir(entries: &[ZipEntryMeta], root_prefix: &str, subdir: &str) -> bool {
    let needle = format!("{}/", subdir.trim_matches('/'));
    entries
        .iter()
        .any(|e| strip_prefix(&e.normalized, root_prefix).starts_with(&needle))
}
