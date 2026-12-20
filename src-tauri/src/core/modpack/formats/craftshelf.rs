use crate::core::fs_safety;
use crate::core::modpack::archive::{strip_prefix, ZipEntryMeta};
use crate::core::modpack::{normalize_loader_kind, BundledModEntry, ParsedModpack};
use crate::core::storage::CasStorage;
use crate::error::{AppError, AppResult};
use crate::models::{ModpackFormat, ShareManifest};
use std::collections::HashMap;

pub fn parse(
    manifest_raw: &str,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
) -> AppResult<ParsedModpack> {
    let manifest: ShareManifest = serde_json::from_str(manifest_raw).map_err(|e| {
        AppError::InvalidInput(format!("CraftShelf manifest.json 解析失败: {e}"))
    })?;

    let mut entry_by_rel: HashMap<String, &ZipEntryMeta> = HashMap::with_capacity(entries.len());
    for e in entries {
        let rel = strip_prefix(&e.normalized, root_prefix);
        entry_by_rel.insert(rel.to_ascii_lowercase(), e);
    }

    let mut bundled_mods = Vec::with_capacity(manifest.mods.len());
    for m in &manifest.mods {
        let safe_name = fs_safety::sanitize_single_filename(&m.file_name)?;
        CasStorage::validate_hash(&m.hash)?;
        let expected_rel = format!("mods/{}", safe_name.to_ascii_lowercase());
        let zip_entry_name = entry_by_rel
            .get(&expected_rel)
            .map(|e| e.raw_name.clone())
            .unwrap_or_else(|| format!("{root_prefix}mods/{safe_name}"));

        bundled_mods.push(BundledModEntry {
            zip_entry_name,
            file_name: safe_name.clone(),
            target_rel_path: format!("mods/{safe_name}"),
            enabled: m.enabled,
            file_size: m.file_size,
            display_name: Some(m.name.clone()),
            version: Some(m.version.clone()),
            expected_sha256: Some(m.hash.clone()),
            layer_priority: 0,
        });
    }

    let mc_version = Some(manifest.mc_version.trim().to_string()).filter(|s| !s.is_empty());
    let loader = normalize_loader_kind(&manifest.loader);
    let needs_mc_confirm = mc_version.is_none();

    Ok(ParsedModpack {
        format: ModpackFormat::Craftshelf,
        archive_root_prefix: root_prefix.to_string(),
        name: manifest.name,
        pack_version: "1.0.0".to_string(),
        author: String::new(),
        description: manifest.description,
        mc_version,
        loader,
        loader_version: None,
        optifine_version: None,
        accent_color: Some(manifest.accent_color),
        min_memory_mb: None,
        override_layers: Vec::new(),
        bundled_mods,
        remote_files: Vec::new(),
        override_file_count: 0,
        override_total_bytes: 0,
        needs_mc_confirm,
        warnings: Vec::new(),
    })
}
