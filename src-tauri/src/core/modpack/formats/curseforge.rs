use crate::core::modpack::archive::ZipEntryMeta;
use crate::core::modpack::formats::{
    collect_bundled_and_override_stats, has_subdir, parse_prefixed_loader_id,
    sanitize_override_dir_name,
};
use crate::core::modpack::{OverrideLayer, ParsedModpack, RemotePackFile};
use crate::error::AppResult;
use crate::models::ModpackFormat;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurseForgeExportFile {
    #[serde(rename = "projectID")]
    pub project_id: u64,
    #[serde(rename = "fileID")]
    pub file_id: u64,
    pub required: bool,
}

pub fn parse(
    doc: &Value,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
    fallback_name: &str,
) -> AppResult<ParsedModpack> {
    let mc_obj = doc.get("minecraft");
    let mc_version = mc_obj
        .and_then(|m| m.get("version"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut loader: Option<String> = None;
    let mut loader_version: Option<String> = None;
    if let Some(loaders) = mc_obj
        .and_then(|m| m.get("modLoaders"))
        .and_then(|v| v.as_array())
    {
        // Prefer primary == true, else first entry
        let chosen = loaders
            .iter()
            .find(|l| l.get("primary").and_then(|p| p.as_bool()) == Some(true))
            .or_else(|| loaders.first());
        if let Some(id_str) = chosen.and_then(|l| l.get("id")).and_then(|v| v.as_str()) {
            if let Some((k, v)) = parse_prefixed_loader_id(id_str, mc_version.as_deref()) {
                loader = Some(k);
                if !v.is_empty() {
                    loader_version = Some(v);
                }
            }
        }
    }

    let overrides_dir = doc
        .get("overrides")
        .and_then(|v| v.as_str())
        .map(sanitize_override_dir_name)
        .unwrap_or_else(|| "overrides".to_string());

    let mut override_layers = Vec::new();
    if has_subdir(entries, root_prefix, &overrides_dir) {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}{overrides_dir}/"),
            target_subdir: String::new(),
        });
    }

    let (bundled_mods, override_file_count, override_total_bytes) =
        collect_bundled_and_override_stats(entries, &override_layers);

    let mut remote_files = Vec::new();
    if let Some(files) = doc.get("files").and_then(|v| v.as_array()) {
        for f in files {
            let pid = f.get("projectID").and_then(|v| v.as_u64());
            let fid = f.get("fileID").and_then(|v| v.as_u64());
            let required = f.get("required").and_then(|v| v.as_bool()).unwrap_or(true);
            if let (Some(project_id), Some(file_id)) = (pid, fid) {
                remote_files.push(RemotePackFile::CurseForge {
                    project_id,
                    file_id,
                    required,
                });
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
    let min_memory_mb = mc_obj
        .and_then(|m| m.get("recommendedRam"))
        .and_then(|v| v.as_u64())
        .map(|v| v as u32);

    let needs_mc_confirm = mc_version.is_none();

    Ok(ParsedModpack {
        format: ModpackFormat::Curseforge,
        archive_root_prefix: root_prefix.to_string(),
        name,
        pack_version,
        author,
        description: String::new(),
        mc_version,
        loader,
        loader_version,
        optifine_version: None,
        accent_color: Some("#F16436".to_string()),
        min_memory_mb,
        override_layers,
        bundled_mods,
        remote_files,
        override_file_count,
        override_total_bytes,
        needs_mc_confirm,
        warnings: Vec::new(),
    })
}

/// Build CurseForge `manifest.json` JSON string for export.
pub fn build_manifest_json(
    name: &str,
    pack_version: &str,
    author: &str,
    mc_version: &str,
    loader: &str,
    loader_version: Option<&str>,
    files: &[CurseForgeExportFile],
) -> AppResult<String> {
    let mut mod_loaders = Vec::new();
    let norm_loader = match loader.trim().to_ascii_lowercase().as_str() {
        "forge" | "forge-legacy" => Some("forge"),
        "neoforge" => Some("neoforge"),
        "fabric" => Some("fabric"),
        "quilt" => Some("quilt"),
        _ => None,
    };
    if let Some(kind) = norm_loader {
        let ver = loader_version.map(str::trim).filter(|s| !s.is_empty());
        let id = match ver {
            Some(v) => format!("{kind}-{v}"),
            None => kind.to_string(),
        };
        mod_loaders.push(json!({ "id": id, "primary": true }));
    }

    let doc = json!({
        "minecraft": {
            "version": mc_version.trim(),
            "modLoaders": mod_loaders,
        },
        "manifestType": "minecraftModpack",
        "manifestVersion": 1,
        "name": name.trim(),
        "version": if pack_version.trim().is_empty() { "1.0.0" } else { pack_version.trim() },
        "author": author.trim(),
        "files": files,
        "overrides": "overrides",
    });
    Ok(serde_json::to_string_pretty(&doc)?)
}
