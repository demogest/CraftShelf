use crate::core::modpack::archive::{
    build_rel_index_map, detect_single_root_prefix, index_zip_entries, read_entry_text_capped,
    MAX_PACK_MANIFEST_BYTES,
};
use crate::core::modpack::{formats, ParsedModpack};
use crate::error::{AppError, AppResult};
use std::fs::File;
use std::path::Path;
use zip::ZipArchive;

/// Detect and parse any supported Minecraft modpack archive into a unified `ParsedModpack`.
pub fn detect_and_parse_modpack(pack_path: &Path) -> AppResult<ParsedModpack> {
    if !pack_path.is_file() {
        return Err(AppError::NotFound(format!(
            "整合包文件不存在: {}",
            pack_path.display()
        )));
    }
    let file = File::open(pack_path)?;
    let mut archive = ZipArchive::new(file).map_err(|e| {
        AppError::InvalidInput(format!("无法将文件作为 ZIP/MRPACK 压缩包打开: {e}"))
    })?;

    let entries = index_zip_entries(&mut archive)?;
    if entries.is_empty() {
        return Err(AppError::InvalidInput("该压缩包为空，未包含任何文件。".into()));
    }

    let root_prefix = detect_single_root_prefix(&entries);
    let rel_map = build_rel_index_map(&entries, &root_prefix);
    let fallback_name = pack_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(strip_pack_extensions)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "导入整合包".to_string());

    // 1. Modrinth (.mrpack): modrinth.index.json
    if let Some(&idx) = rel_map.get("modrinth.index.json") {
        return formats::mrpack::parse(
            &mut archive,
            &entries,
            &root_prefix,
            idx,
            &fallback_name,
        );
    }

    // 2. MCBBS (HMCL / PCL2): mcbbs.packmeta (MUST be checked before manifest.json)
    if let Some(&idx) = rel_map.get("mcbbs.packmeta") {
        return formats::mcbbs::parse(
            &mut archive,
            &entries,
            &root_prefix,
            idx,
            &fallback_name,
        );
    }

    // 3. manifest.json: CraftShelf vs CurseForge
    if let Some(&idx) = rel_map.get("manifest.json") {
        let raw = read_entry_text_capped(
            &mut archive,
            idx,
            MAX_PACK_MANIFEST_BYTES,
            "manifest.json",
        )?;
        let doc: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
            AppError::InvalidInput(format!("manifest.json 解析失败: {e}"))
        })?;

        let is_craftshelf = doc
            .get("appName")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("CraftShelf"))
            || (doc.get("schemaVersion").is_some() && doc.get("mods").is_some());

        if is_craftshelf {
            return formats::craftshelf::parse(&raw, &entries, &root_prefix);
        }

        let is_curseforge = doc
            .get("manifestType")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("minecraftModpack"))
            || (doc.get("minecraft").is_some() && doc.get("files").is_some());

        if is_curseforge {
            return formats::curseforge::parse(
                &doc,
                &entries,
                &root_prefix,
                &fallback_name,
            );
        }
    }

    // 4. MultiMC / PrismLauncher: instance.cfg or mmc-pack.json
    if rel_map.contains_key("mmc-pack.json") || rel_map.contains_key("instance.cfg") {
        return formats::multimc::parse(
            &mut archive,
            &entries,
            &root_prefix,
            rel_map.get("instance.cfg").copied(),
            rel_map.get("mmc-pack.json").copied(),
            &fallback_name,
        );
    }

    // 5. Legacy HMCL: modpack.json
    if let Some(&idx) = rel_map.get("modpack.json") {
        return formats::hmcl::parse(
            &mut archive,
            &entries,
            &root_prefix,
            idx,
            &rel_map,
            &fallback_name,
        );
    }

    // 6. Fallback: Generic ZIP containing mods/*.jar or .minecraft/ or overrides/
    if let Some(parsed) =
        formats::generic_zip::try_parse(&mut archive, &entries, &root_prefix, &fallback_name)?
    {
        return Ok(parsed);
    }

    Err(AppError::InvalidInput(
        "未能识别该压缩包的整合包格式。支持 Modrinth (.mrpack)、CurseForge、MCBBS (HMCL/PCL2)、MultiMC/PrismLauncher、HMCL 旧版、CraftShelf (.mcpreset.zip) 以及包含 mods/*.jar 的通用整合包。"
            .into(),
    ))
}

fn strip_pack_extensions(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    for ext in [".mcpreset.zip", ".mrpack", ".zip"] {
        if lower.ends_with(ext) && file_name.len() > ext.len() {
            return file_name[..file_name.len() - ext.len()].trim().to_string();
        }
    }
    file_name.trim().to_string()
}
