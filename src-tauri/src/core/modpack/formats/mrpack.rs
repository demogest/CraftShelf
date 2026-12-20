use crate::core::fs_safety;
use crate::core::modpack::archive::{
    read_entry_text_capped, ZipEntryMeta, MAX_PACK_MANIFEST_BYTES,
};
use crate::core::modpack::formats::{collect_bundled_and_override_stats, has_subdir};
use crate::core::modpack::{clean_loader_version, OverrideLayer, ParsedModpack, RemotePackFile};
use crate::error::{AppError, AppResult};
use crate::models::ModpackFormat;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek};
use zip::ZipArchive;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackIndex {
    #[allow(dead_code)]
    format_version: Option<u32>,
    #[allow(dead_code)]
    game: Option<String>,
    version_id: Option<String>,
    name: Option<String>,
    summary: Option<String>,
    #[serde(default)]
    files: Vec<MrpackFile>,
    #[serde(default)]
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackFile {
    path: String,
    #[serde(default)]
    hashes: HashMap<String, String>,
    #[serde(default)]
    env: Option<MrpackEnv>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(default)]
    file_size: u64,
}

#[derive(Debug, Deserialize)]
struct MrpackEnv {
    client: Option<String>,
    #[allow(dead_code)]
    server: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MrpackExportFile {
    pub path: String,
    pub hashes: BTreeMap<String, String>,
    pub env: BTreeMap<String, String>,
    pub downloads: Vec<String>,
    pub file_size: u64,
}

pub fn parse<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    entries: &[ZipEntryMeta],
    root_prefix: &str,
    index_entry: usize,
    fallback_name: &str,
) -> AppResult<ParsedModpack> {
    let raw = read_entry_text_capped(
        archive,
        index_entry,
        MAX_PACK_MANIFEST_BYTES,
        "modrinth.index.json",
    )?;
    let doc: MrpackIndex = serde_json::from_str(&raw)
        .map_err(|e| AppError::InvalidInput(format!("modrinth.index.json 格式无效: {e}")))?;

    let mc_version = doc
        .dependencies
        .get("minecraft")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let (loader, loader_version) = extract_mrpack_loader(&doc.dependencies, mc_version.as_deref());

    let mut override_layers = Vec::new();
    if has_subdir(entries, root_prefix, "overrides") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}overrides/"),
            target_subdir: String::new(),
        });
    }
    if has_subdir(entries, root_prefix, "client-overrides") {
        override_layers.push(OverrideLayer {
            archive_prefix: format!("{root_prefix}client-overrides/"),
            target_subdir: String::new(),
        });
    }

    let (bundled_mods, override_file_count, override_total_bytes) =
        collect_bundled_and_override_stats(entries, &override_layers);

    let mut remote_files = Vec::new();
    let mut warnings = Vec::new();
    let mut skipped_server_only = 0usize;

    for f in doc.files {
        if let Some(env) = &f.env {
            if env
                .client
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("unsupported"))
            {
                skipped_server_only += 1;
                continue;
            }
        }
        let norm_path = f
            .path
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();
        // Validate path safety upfront
        fs_safety::safe_join(std::path::Path::new("."), &norm_path).map_err(|_| {
            AppError::InvalidInput(format!(
                "modrinth.index.json 包含不安全的文件路径: {}",
                f.path
            ))
        })?;
        let display = norm_path
            .rsplit('/')
            .next()
            .unwrap_or(&norm_path)
            .to_string();
        remote_files.push(RemotePackFile::DirectUrl {
            target_rel_path: norm_path,
            downloads: f.downloads,
            sha512: f.hashes.get("sha512").cloned(),
            sha1: f.hashes.get("sha1").cloned(),
            file_size: f.file_size,
            display_name: Some(display),
        });
    }

    if skipped_server_only > 0 {
        warnings.push(format!(
            "已自动跳过 {skipped_server_only} 个仅限服务端（client: unsupported）的模组。"
        ));
    }

    let name = doc
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());

    let needs_mc_confirm = mc_version.is_none();

    Ok(ParsedModpack {
        format: ModpackFormat::Mrpack,
        archive_root_prefix: root_prefix.to_string(),
        name,
        pack_version: doc.version_id.unwrap_or_else(|| "1.0.0".to_string()),
        author: String::new(),
        description: doc.summary.unwrap_or_default(),
        mc_version,
        loader,
        loader_version,
        optifine_version: None,
        accent_color: Some("#1BD96A".to_string()),
        min_memory_mb: None,
        override_layers,
        bundled_mods,
        remote_files,
        override_file_count,
        override_total_bytes,
        needs_mc_confirm,
        warnings,
    })
}

fn extract_mrpack_loader(
    deps: &HashMap<String, String>,
    mc_version: Option<&str>,
) -> (Option<String>, Option<String>) {
    for (dep_key, kind) in [
        ("fabric-loader", "fabric"),
        ("quilt-loader", "quilt"),
        ("neoforge", "neoforge"),
        ("forge", "forge"),
    ] {
        if let Some(ver) = deps.get(dep_key) {
            let cleaned = clean_loader_version(kind, ver, mc_version);
            return (
                Some(kind.to_string()),
                if cleaned.is_empty() {
                    None
                } else {
                    Some(cleaned)
                },
            );
        }
    }
    (None, None)
}

/// Build `modrinth.index.json` JSON string for exporting `.mrpack`.
pub fn build_index_json(
    name: &str,
    pack_version: &str,
    description: &str,
    mc_version: &str,
    loader: &str,
    loader_version: Option<&str>,
    remote_files: &[MrpackExportFile],
) -> AppResult<String> {
    let mut deps = BTreeMap::new();
    if !mc_version.trim().is_empty() {
        deps.insert("minecraft".to_string(), mc_version.trim().to_string());
    }
    let loader_key = match loader.trim().to_ascii_lowercase().as_str() {
        "fabric" => Some("fabric-loader"),
        "quilt" => Some("quilt-loader"),
        "neoforge" => Some("neoforge"),
        "forge" | "forge-legacy" => Some("forge"),
        _ => None,
    };
    if let Some(k) = loader_key {
        let ver = loader_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("latest");
        if ver != "latest" {
            deps.insert(k.to_string(), ver.to_string());
        }
    }

    let doc = json!({
        "formatVersion": 1,
        "game": "minecraft",
        "versionId": if pack_version.trim().is_empty() { "1.0.0" } else { pack_version.trim() },
        "name": name.trim(),
        "summary": description.trim(),
        "files": remote_files,
        "dependencies": deps,
    });
    Ok(serde_json::to_string_pretty(&doc)?)
}
