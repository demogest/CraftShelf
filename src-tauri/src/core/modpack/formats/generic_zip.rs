use crate::core::modpack::archive::{is_mod_jar_name, strip_prefix, ZipEntryMeta};
use crate::core::modpack::formats::{
    collect_bundled_and_override_stats, extract_exact_mc_version, has_subdir,
    infer_env_from_bundled_jars,
};
use crate::core::modpack::{OverrideLayer, ParsedModpack};
use crate::error::AppResult;
use crate::models::ModpackFormat;
use std::io::{Read, Seek};
use zip::ZipArchive;

/// Fallback parser for generic ZIP archives that have no launcher manifest
/// (e.g. a friend zipped `.minecraft/`, `overrides/`, `mods/` + `config/`, or flat `*.jar`).
pub fn try_parse<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
    fallback_name: &str,
) -> AppResult<Option<ParsedModpack>> {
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
    } else if has_subdir(entries, root_prefix, "overrides") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}overrides/"),
            target_subdir: String::new(),
        });
    } else if has_subdir(entries, root_prefix, "mods") {
        override_layers.push(OverrideLayer {
            archive_prefix: root_prefix.to_string(),
            target_subdir: String::new(),
        });
    } else {
        // Flat jar bundle directly at root (or under stripped single top folder)
        let has_flat_jars = entries.iter().any(|e| {
            let rel = strip_prefix(&e.normalized, root_prefix);
            !rel.contains('/') && is_mod_jar_name(rel)
        });
        if has_flat_jars {
            override_layers.push(OverrideLayer {
                archive_prefix: root_prefix.to_string(),
                target_subdir: "mods".to_string(),
            });
        }
    }

    if override_layers.is_empty() {
        return Ok(None);
    }

    let (bundled_mods, override_file_count, override_total_bytes) =
        collect_bundled_and_override_stats(entries, &override_layers);

    if bundled_mods.is_empty() && override_file_count == 0 {
        return Ok(None);
    }

    let (mut mc_version, loader) =
        infer_env_from_bundled_jars(archive, entries, &bundled_mods, 12);
    if mc_version.is_none() {
        mc_version = extract_exact_mc_version(fallback_name);
    }

    let mut warnings = vec![
        "该压缩包不包含启动器清单文件，已按通用整合包解析并尝试从内置模组推断游戏版本与加载器，请在开始安装前核对。".to_string(),
    ];
    if bundled_mods.is_empty() {
        warnings.push("未在压缩包内检测到 .jar 模组文件，仅包含覆盖配置/资源文件。".to_string());
    }

    Ok(Some(ParsedModpack {
        format: ModpackFormat::GenericZip,
        archive_root_prefix: root_prefix.to_string(),
        name: fallback_name.to_string(),
        pack_version: "1.0.0".to_string(),
        author: String::new(),
        description: String::new(),
        mc_version,
        loader,
        loader_version: None,
        optifine_version: None,
        accent_color: Some("#10B981".to_string()),
        min_memory_mb: None,
        override_layers,
        bundled_mods,
        remote_files: Vec::new(),
        override_file_count,
        override_total_bytes,
        needs_mc_confirm: true,
        warnings,
    }))
}
