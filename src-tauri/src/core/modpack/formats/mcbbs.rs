use crate::core::modpack::archive::{
    read_entry_text_capped, ZipEntryMeta, MAX_PACK_MANIFEST_BYTES,
};
use crate::core::modpack::formats::{collect_bundled_and_override_stats, has_subdir};
use crate::core::modpack::{
    clean_loader_version, OverrideLayer, ParsedModpack, RemotePackFile,
};
use crate::error::{AppError, AppResult};
use crate::models::ModpackFormat;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Seek};
use zip::ZipArchive;

#[derive(Debug, Serialize)]
pub struct McbbsAddonFile {
    #[serde(rename = "type")]
    pub file_type: String,
    pub force: bool,
    pub path: String,
    pub hash: String,
}

pub fn parse<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
    meta_entry: usize,
    fallback_name: &str,
) -> AppResult<ParsedModpack> {
    let raw = read_entry_text_capped(
        archive,
        meta_entry,
        MAX_PACK_MANIFEST_BYTES,
        "mcbbs.packmeta",
    )?;
    let doc: Value = serde_json::from_str(&raw).map_err(|e| {
        AppError::InvalidInput(format!("mcbbs.packmeta 格式无效: {e}"))
    })?;

    let mut mc_version: Option<String> = None;
    let mut loader: Option<String> = None;
    let mut loader_version: Option<String> = None;
    let mut optifine_version: Option<String> = None;

    if let Some(addons) = doc.get("addons").and_then(|v| v.as_array()) {
        // Pass 1: find MC version first so Forge/NeoForge version prefix cleaning has it
        for addon in addons {
            let id = addon
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let ver = addon
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if id == "game" && !ver.is_empty() {
                mc_version = Some(ver.to_string());
            }
        }
        // Pass 2: loaders & OptiFine
        for addon in addons {
            let id = addon
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let ver = addon
                .get("version")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match id.as_str() {
                "forge" | "neoforge" | "fabric" | "quilt" => {
                    let cleaned = clean_loader_version(&id, ver, mc_version.as_deref());
                    loader = Some(id);
                    loader_version = if cleaned.is_empty() {
                        None
                    } else {
                        Some(cleaned)
                    };
                }
                "optifine" if !ver.is_empty() => {
                    optifine_version = Some(ver.to_string());
                }
                _ => {}
            }
        }
    }

    let mut override_layers = Vec::new();
    if has_subdir(entries, root_prefix, "overrides") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}overrides/"),
            target_subdir: String::new(),
        });
    }

    let (bundled_mods, override_file_count, override_total_bytes) =
        collect_bundled_and_override_stats(entries, &override_layers);

    let mut remote_files = Vec::new();
    if let Some(files) = doc.get("files").and_then(|v| v.as_array()) {
        for f in files {
            let ftype = f
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("addon")
                .trim()
                .to_ascii_lowercase();
            if ftype == "curse" {
                let pid = f.get("projectID").and_then(|v| v.as_u64());
                let fid = f.get("fileID").and_then(|v| v.as_u64());
                let force = f.get("force").and_then(|v| v.as_bool()).unwrap_or(true);
                if let (Some(project_id), Some(file_id)) = (pid, fid) {
                    remote_files.push(RemotePackFile::CurseForge {
                        project_id,
                        file_id,
                        required: force,
                    });
                }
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
    let min_memory_mb = doc
        .get("launchInfo")
        .and_then(|l| l.get("minMemory"))
        .and_then(|v| v.as_u64())
        .filter(|&v| v > 0)
        .map(|v| v as u32);

    let needs_mc_confirm = mc_version.is_none();

    Ok(ParsedModpack {
        format: ModpackFormat::Mcbbs,
        archive_root_prefix: root_prefix.to_string(),
        name,
        pack_version,
        author,
        description,
        mc_version,
        loader,
        loader_version,
        optifine_version,
        accent_color: Some("#3B82F6".to_string()),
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

/// Build `mcbbs.packmeta` (v2) JSON compatible with HMCL and PCL2.
pub fn build_packmeta_json(
    name: &str,
    pack_version: &str,
    author: &str,
    description: &str,
    mc_version: &str,
    loader: &str,
    loader_version: Option<&str>,
    optifine_version: Option<&str>,
    files: &[McbbsAddonFile],
) -> AppResult<String> {
    let mut addons = Vec::new();
    if !mc_version.trim().is_empty() {
        addons.push(json!({ "id": "game", "version": mc_version.trim() }));
    }
    let norm_loader = match loader.trim().to_ascii_lowercase().as_str() {
        "forge" | "forge-legacy" => Some("forge"),
        "neoforge" => Some("neoforge"),
        "fabric" => Some("fabric"),
        "quilt" => Some("quilt"),
        _ => None,
    };
    if let Some(kind) = norm_loader {
        let ver = loader_version.map(str::trim).unwrap_or("");
        if !ver.is_empty() {
            addons.push(json!({ "id": kind, "version": ver }));
        }
    }
    if let Some(of_ver) = optifine_version.map(str::trim).filter(|s| !s.is_empty()) {
        addons.push(json!({ "id": "optifine", "version": of_ver }));
    }

    let doc = json!({
        "manifestType": "minecraftModpack",
        "manifestVersion": 2,
        "name": name.trim(),
        "version": if pack_version.trim().is_empty() { "1.0.0" } else { pack_version.trim() },
        "author": author.trim(),
        "description": description.trim(),
        "fileApi": "",
        "url": "",
        "forceUpdate": false,
        "origin": [],
        "addons": addons,
        "libraries": [],
        "files": files,
        "settings": {
            "install_mods": true,
            "install_resourcepack": true
        },
        "launchInfo": {
            "minMemory": 0,
            "supportJava": [],
            "launchArgument": [],
            "javaArgument": []
        }
    });
    Ok(serde_json::to_string_pretty(&doc)?)
}
