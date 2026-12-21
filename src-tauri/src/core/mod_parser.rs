use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{ModDependency, ModInfo, ModLoader};
use chrono::Utc;
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

/// Bump whenever metadata/JiJ/icon parsing improves so existing cached mods in SQLite auto-refresh once on startup.
pub const MOD_PARSER_VERSION: &str = "7";

#[derive(Debug, Clone)]
pub struct ParsedMod {
    pub info: ModInfo,
    pub icon_bytes: Option<Vec<u8>>,
}

pub fn parse_mod_from_file(path: &Path, hash: String, file_size: u64) -> ParsedMod {
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{}.jar", hash.chars().take(8).collect::<String>()));
    let clean_name = file_name
        .strip_suffix(".disabled")
        .unwrap_or(&file_name)
        .to_string();

    match File::open(path).ok().and_then(|f| ZipArchive::new(f).ok()) {
        Some(mut archive) => parse_from_archive(
            &mut archive,
            hash,
            file_size,
            clean_name,
            &mut ArchiveBudget::default(),
            0,
        ),
        None => fallback_parsed_mod(hash, file_size, clean_name, None),
    }
}

pub fn parse_mod_from_bytes(bytes: &[u8], hash: String, file_name: &str) -> ParsedMod {
    let clean_name = file_name
        .strip_suffix(".disabled")
        .unwrap_or(file_name)
        .to_string();
    let file_size = bytes.len() as u64;
    let cursor = Cursor::new(bytes);
    match ZipArchive::new(cursor).ok() {
        Some(mut archive) => parse_from_archive(
            &mut archive,
            hash,
            file_size,
            clean_name,
            &mut ArchiveBudget::default(),
            0,
        ),
        None => fallback_parsed_mod(hash, file_size, clean_name, None),
    }
}

const MAX_METADATA_BYTES: u64 = 4 * 1024 * 1024;
const MAX_NESTED_JAR_BYTES: u64 = 24 * 1024 * 1024;

#[derive(Default)]
struct ArchiveBudget {
    nested_bytes: u64,
    jars: usize,
    scanned: usize,
}

fn read_entry<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
    consumed: Option<&mut u64>,
) -> Option<Vec<u8>> {
    let entry = archive
        .by_name(name.trim().trim_start_matches('/').trim_start_matches("./"))
        .ok()?;
    let mut bytes = Vec::new();
    let result = entry.take(limit + 1).read_to_end(&mut bytes);
    // Charge even failed reads (including CRC failures and oversized entries).
    if let Some(consumed) = consumed {
        *consumed += bytes.len() as u64;
    }
    result.ok()?;
    (!bytes.is_empty() && bytes.len() as u64 <= limit).then_some(bytes)
}

fn provide(id: &str, version: &str) -> ModDependency {
    ModDependency {
        mod_id: id.trim().to_owned(),
        version_range: version.to_owned(),
        mandatory: false,
        kind: "provides".into(),
        loader: None,
    }
}

const DESCRIPTORS: &[&str] = &[
    "fabric.mod.json",
    "quilt.mod.json",
    "META-INF/neoforge.mods.toml",
    "META-INF/mods.toml",
    "mcmod.info",
];

fn collect_embedded_provides<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    doc: Option<&JsonValue>,
    include_jarjar: bool,
    budget: &mut ArchiveBudget,
    depth: u8,
) -> Vec<ModDependency> {
    const MAX_NESTED_JARS: usize = 128;
    let mut provided = Vec::new();
    if let Some(arr) = doc.and_then(|d| d["provides"].as_array()) {
        for item in arr {
            if let Some(id) = item
                .as_str()
                .or_else(|| item["id"].as_str())
                .filter(|id| !id.trim().is_empty())
            {
                provided.push(provide(id, item["version"].as_str().unwrap_or("*")));
            }
        }
    }
    if depth >= 2 || budget.jars >= MAX_NESTED_JARS {
        return provided;
    }

    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    let mut enqueue = |path: &str, artifact: Option<&str>| {
        let name = path.trim().trim_start_matches('/').trim_start_matches("./");
        if paths.len() < MAX_NESTED_JARS
            && name.to_ascii_lowercase().ends_with(".jar")
            && seen.insert(name.to_owned())
        {
            paths.push((name.to_owned(), artifact.map(str::to_owned)));
        }
    };
    if let Some(jars) = doc.and_then(|d| d["jars"].as_array()) {
        for jar in jars.iter().take(MAX_NESTED_JARS) {
            if let Some(path) = jar.as_str().or_else(|| jar["file"].as_str()) {
                enqueue(path, None);
            }
        }
    }
    if include_jarjar {
        if let Some(meta) = read_zip_text(archive, "META-INF/jarjar/metadata.json")
            .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
        {
            if let Some(jars) = meta["jars"].as_array() {
                for jar in jars.iter().take(MAX_NESTED_JARS) {
                    if let Some(path) = jar["path"].as_str() {
                        enqueue(path, jar["identifier"]["artifact"].as_str());
                    }
                }
            }
        }
        for name_res in archive.file_names().take(4096 - budget.scanned) {
            budget.scanned += 1;
            let Ok(name) = name_res else {
                continue;
            };
            if name.to_ascii_lowercase().starts_with("meta-inf/jarjar/") {
                enqueue(name.as_ref(), None);
            }
        }
    }
    for (name, artifact) in paths {
        let remaining = (48 * 1024 * 1024u64).saturating_sub(budget.nested_bytes);
        if budget.jars >= MAX_NESTED_JARS || remaining == 0 {
            break;
        }
        budget.jars += 1;
        let Some(bytes) = read_entry(
            archive,
            &name,
            remaining.min(MAX_NESTED_JAR_BYTES),
            Some(&mut budget.nested_bytes),
        ) else {
            continue;
        };
        let Ok(mut inner) = ZipArchive::new(Cursor::new(&bytes)) else {
            continue;
        };
        if inner.is_empty() {
            continue;
        }
        let has_descriptor = DESCRIPTORS
            .iter()
            .any(|path| inner.index_for_name(path).is_some());
        if !has_descriptor {
            if let Some(id) = artifact.filter(|id| !id.trim().is_empty()) {
                provided.push(provide(&id, "*"));
            }
            continue;
        }
        let nested = parse_from_archive(
            &mut inner,
            String::new(),
            bytes.len() as u64,
            name,
            budget,
            depth + 1,
        )
        .info;
        if nested.loader != ModLoader::Unknown && !nested.mod_id.is_empty() {
            provided.push(provide(&nested.mod_id, &nested.version));
            provided.extend(
                nested
                    .dependencies
                    .into_iter()
                    .filter(|d| d.kind == "provides"),
            );
        }
    }
    provided.sort_by(|a, b| {
        a.mod_id
            .cmp(&b.mod_id)
            .then_with(|| a.version_range.cmp(&b.version_range))
            .then_with(|| a.loader.cmp(&b.loader))
    });
    provided.dedup();
    provided
}

fn refresh_metadata(db: &Database, storage: &CasStorage, existing: ModInfo) -> AppResult<()> {
    let blob = storage.blob_path(&existing.hash)?;
    let file = File::open(blob)?;
    let size = file.metadata()?.len();
    let mut archive = ZipArchive::new(file)?;
    let mut parsed = parse_from_archive(
        &mut archive,
        existing.hash.clone(),
        size,
        existing.default_file_name,
        &mut ArchiveBudget::default(),
        0,
    );
    if parsed.info.loader == ModLoader::Unknown {
        if existing.loader != ModLoader::Unknown
            || DESCRIPTORS
                .iter()
                .any(|n| archive.index_for_name(n).is_some())
        {
            return Err(AppError::Other(format!("无法重新解析 {}", existing.hash)));
        }
        return Ok(());
    }
    if let Some(bytes) = parsed.icon_bytes {
        storage.store_icon(&existing.hash, &bytes)?;
    }
    parsed.info.imported_at = existing.imported_at;
    parsed.info.has_icon |= existing.has_icon;
    db.upsert_mod(&parsed.info)
}

pub fn upgrade_cached_mods_metadata(db: &Database, storage: &CasStorage) -> bool {
    let Ok(current) = db.get_setting("mod_parser_version") else {
        return false;
    };
    if current.as_deref() == Some(MOD_PARSER_VERSION) {
        return false;
    }
    let Ok(mods) = db.get_all_mods() else {
        return false;
    };
    let mut failed = false;
    let mut updated = false;
    for info in mods {
        if let Err(err) = refresh_metadata(db, storage, info) {
            failed = true;
            eprintln!("刷新模组元数据失败：{err}");
        } else {
            updated = true;
        }
    }
    if !failed {
        if let Err(err) = db.set_setting("mod_parser_version", Some(MOD_PARSER_VERSION)) {
            eprintln!("保存解析器版本失败：{err}");
        }
    }
    updated
}

fn filename_loader_hint(file_name: &str) -> Option<ModLoader> {
    let lower = file_name.to_ascii_lowercase();
    if lower.contains("neoforge") {
        Some(ModLoader::Neoforge)
    } else if lower.contains("fabric") {
        Some(ModLoader::Fabric)
    } else if lower.contains("quilt") {
        Some(ModLoader::Quilt)
    } else if lower.contains("forge") {
        Some(ModLoader::Forge)
    } else {
        None
    }
}

fn loader_priority(loader: &ModLoader) -> u8 {
    match loader {
        ModLoader::Neoforge => 0,
        ModLoader::Forge => 1,
        ModLoader::Fabric => 2,
        ModLoader::Quilt => 3,
        ModLoader::ForgeLegacy => 4,
        ModLoader::Unknown => 5,
    }
}

fn merge_multiloader_candidates(mut candidates: Vec<ParsedMod>, file_name: &str) -> ParsedMod {
    let hinted = filename_loader_hint(file_name);
    let primary_idx = hinted
        .as_ref()
        .and_then(|hint| candidates.iter().position(|c| &c.info.loader == hint))
        .unwrap_or_else(|| {
            candidates
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| {
                    let is_wrapper = c.info.mod_id.to_ascii_lowercase().ends_with("_multiloader");
                    (is_wrapper, loader_priority(&c.info.loader))
                })
                .map(|(i, _)| i)
                .unwrap_or(0)
        });

    let mut primary = candidates.swap_remove(primary_idx);
    let primary_loader_str = primary.info.loader.as_str().to_string();
    let mut supported_loaders = vec![primary.info.loader.clone()];

    for dep in &mut primary.info.dependencies {
        if dep.loader.is_none() {
            dep.loader = Some(primary_loader_str.clone());
        }
    }

    for other in candidates {
        let other_loader = other.info.loader.clone();
        let other_loader_str = other_loader.as_str().to_string();
        if other_loader != ModLoader::Unknown && !supported_loaders.contains(&other_loader) {
            supported_loaders.push(other_loader);
        }
        if primary.icon_bytes.is_none() && other.icon_bytes.is_some() {
            primary.icon_bytes = other.icon_bytes;
            primary.info.has_icon = true;
        }
        if primary.info.mc_version.is_none() && other.info.mc_version.is_some() {
            primary.info.mc_version = other.info.mc_version;
        }
        if !other.info.mod_id.is_empty()
            && !other.info.mod_id.eq_ignore_ascii_case(&primary.info.mod_id)
        {
            primary.info.dependencies.push(ModDependency {
                mod_id: other.info.mod_id,
                version_range: other.info.version,
                mandatory: false,
                kind: "provides".into(),
                loader: Some(other_loader_str.clone()),
            });
        }
        for mut dep in other.info.dependencies {
            if dep.loader.is_none() {
                dep.loader = Some(other_loader_str.clone());
            }
            primary.info.dependencies.push(dep);
        }
    }

    let mut seen_deps = HashSet::new();
    primary.info.dependencies.retain(|d| {
        seen_deps.insert((
            d.kind.clone(),
            d.mod_id.to_ascii_lowercase(),
            d.version_range.clone(),
            d.mandatory,
            d.loader.clone(),
        ))
    });
    primary.info.supported_loaders = supported_loaders;
    primary
}

fn parse_from_archive<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    hash: String,
    file_size: u64,
    file_name: String,
    budget: &mut ArchiveBudget,
    depth: u8,
) -> ParsedMod {
    let manifest = read_manifest(archive);
    let mut candidates: Vec<ParsedMod> = Vec::new();
    let mut has_root_forge_toml = false;

    for (path, quilt) in [("fabric.mod.json", false), ("quilt.mod.json", true)] {
        let Some(doc) = read_zip_text(archive, path)
            .and_then(|raw| serde_json::from_str::<JsonValue>(&raw).ok())
        else {
            continue;
        };
        let parsed = if quilt {
            parse_quilt(&doc, archive, &hash, file_size, &file_name)
        } else {
            parse_fabric(&doc, archive, &hash, file_size, &file_name)
        };
        if let Some(mut parsed) = parsed {
            let loader = if quilt {
                doc.get("quilt_loader")
            } else {
                Some(&doc)
            };
            parsed.info.dependencies.extend(collect_embedded_provides(
                archive, loader, false, budget, depth,
            ));
            candidates.push(parsed);
        }
    }

    if let Some(raw) = read_zip_text(archive, "META-INF/neoforge.mods.toml") {
        if let Some(mut parsed) = parse_forge_toml(
            &raw,
            ModLoader::Neoforge,
            &manifest,
            archive,
            &hash,
            file_size,
            &file_name,
        ) {
            has_root_forge_toml = true;
            parsed.info.dependencies.extend(collect_embedded_provides(
                archive, None, true, budget, depth,
            ));
            candidates.push(parsed);
        }
    }

    if let Some(raw) = read_zip_text(archive, "META-INF/mods.toml") {
        if let Some(mut parsed) = parse_forge_toml(
            &raw,
            ModLoader::Forge,
            &manifest,
            archive,
            &hash,
            file_size,
            &file_name,
        ) {
            has_root_forge_toml = true;
            if !candidates
                .iter()
                .any(|c| c.info.loader == parsed.info.loader)
            {
                parsed.info.dependencies.extend(collect_embedded_provides(
                    archive, None, true, budget, depth,
                ));
                candidates.push(parsed);
            }
        }
    }

    // Modern NeoForge/Forge GAMELIBRARY / standalone distribution jars (and multiloader jars like
    // CustomWindowTitle) often wrap the real NeoForge/Forge mod inside META-INF/jarjar/metadata.json.
    if !has_root_forge_toml && depth < 2 {
        if let Some(mut parsed) =
            parse_primary_jarjar_mod(archive, &hash, file_size, &file_name, budget, depth)
        {
            if !candidates
                .iter()
                .any(|c| c.info.loader == parsed.info.loader)
            {
                if parsed.icon_bytes.is_none() {
                    if let Some(raw) = read_zip_text(archive, "mcmod.info") {
                        if let Some(legacy) = parse_legacy_mcmod(
                            &raw, &manifest, archive, &hash, file_size, &file_name,
                        ) {
                            if legacy.icon_bytes.is_some() {
                                parsed.icon_bytes = legacy.icon_bytes;
                                parsed.info.has_icon = true;
                            }
                        }
                    }
                }
                if parsed.icon_bytes.is_none() {
                    if let Some(bytes) = resolve_mod_icon_bytes(archive, &parsed.info.mod_id, &[]) {
                        parsed.icon_bytes = Some(bytes);
                        parsed.info.has_icon = true;
                    }
                }
                let primary_id = parsed.info.mod_id.to_ascii_lowercase();
                let extra_provides: Vec<ModDependency> =
                    collect_embedded_provides(archive, None, true, budget, depth)
                        .into_iter()
                        .filter(|d| !d.mod_id.eq_ignore_ascii_case(&primary_id))
                        .collect();
                parsed.info.dependencies.extend(extra_provides);
                candidates.push(parsed);
            }
        }
    }

    if candidates.len() == 1 {
        return candidates.into_iter().next().unwrap();
    }
    if candidates.len() > 1 {
        return merge_multiloader_candidates(candidates, &file_name);
    }

    if let Some(raw) = read_zip_text(archive, "mcmod.info") {
        if let Some(parsed) =
            parse_legacy_mcmod(&raw, &manifest, archive, &hash, file_size, &file_name)
        {
            return parsed;
        }
    }

    fallback_parsed_mod(hash, file_size, file_name, Some(&manifest))
}

const MODERN_DESCRIPTORS: &[&str] = &[
    "fabric.mod.json",
    "quilt.mod.json",
    "META-INF/neoforge.mods.toml",
    "META-INF/mods.toml",
];

fn parse_primary_jarjar_mod<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    hash: &str,
    file_size: u64,
    file_name: &str,
    budget: &mut ArchiveBudget,
    depth: u8,
) -> Option<ParsedMod> {
    let meta = read_zip_text(archive, "META-INF/jarjar/metadata.json")
        .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())?;
    let jars = meta["jars"].as_array()?;
    for jar in jars.iter().take(16) {
        let Some(path) = jar["path"].as_str() else {
            continue;
        };
        let remaining = (48 * 1024 * 1024u64).saturating_sub(budget.nested_bytes);
        if budget.jars >= 64 || remaining == 0 {
            break;
        }
        budget.jars += 1;
        let Some(bytes) = read_entry(
            archive,
            path,
            remaining.min(MAX_NESTED_JAR_BYTES),
            Some(&mut budget.nested_bytes),
        ) else {
            continue;
        };
        let Ok(mut inner) = ZipArchive::new(Cursor::new(&bytes)) else {
            continue;
        };
        if !MODERN_DESCRIPTORS
            .iter()
            .any(|desc| inner.index_for_name(desc).is_some())
        {
            continue;
        }
        let mut parsed = parse_from_archive(
            &mut inner,
            hash.to_string(),
            file_size,
            file_name.to_string(),
            budget,
            depth + 1,
        );
        if parsed.info.loader != ModLoader::Unknown && !parsed.info.mod_id.is_empty() {
            parsed.info.hash = hash.to_string();
            parsed.info.file_size = file_size;
            parsed.info.default_file_name = file_name.to_string();
            return Some(parsed);
        }
    }
    None
}

fn read_zip_text<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_name: &str,
) -> Option<String> {
    let buf = read_zip_bytes(archive, entry_name)?;
    let s = String::from_utf8_lossy(&buf);
    Some(s.trim_start_matches('\u{feff}').to_string())
}

fn read_zip_bytes<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_name: &str,
) -> Option<Vec<u8>> {
    read_entry(archive, entry_name, MAX_METADATA_BYTES, None)
}

/// Detect supported raster image MIME type from file magic bytes.
pub fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        Some("image/gif")
    } else {
        None
    }
}

fn normalize_zip_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    let mut s = replaced.as_str();
    loop {
        if let Some(rest) = s.strip_prefix('/') {
            s = rest;
        } else if let Some(rest) = s.strip_prefix("./") {
            s = rest;
        } else {
            break;
        }
    }
    s.to_string()
}

fn read_valid_image<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    entry_name: &str,
) -> Option<Vec<u8>> {
    let bytes = read_zip_bytes(archive, entry_name)?;
    detect_image_mime(&bytes).map(|_| bytes)
}

fn collect_json_icon_paths(val: Option<&JsonValue>) -> Vec<String> {
    match val {
        Some(JsonValue::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![trimmed.to_string()]
            }
        }
        Some(JsonValue::Object(map)) => {
            let mut entries: Vec<(u32, String)> = map
                .iter()
                .filter_map(|(k, v)| {
                    let p = v.as_str()?.trim();
                    if p.is_empty() {
                        return None;
                    }
                    Some((k.parse::<u32>().unwrap_or(0), p.to_string()))
                })
                .collect();
            entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            entries.into_iter().map(|(_, p)| p).collect()
        }
        _ => Vec::new(),
    }
}

/// Resolve mod icon bytes from declared manifest paths and standard JAR fallbacks
/// (e.g. `assets/<modId>/icon.png`, `icon.png`, `logo.png`), with case-insensitive matching.
fn resolve_mod_icon_bytes<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    mod_id: &str,
    declared_paths: &[String],
) -> Option<Vec<u8>> {
    let mod_id_trim = mod_id.trim();
    let mod_id_lower = mod_id_trim.to_ascii_lowercase();

    let mut candidates: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |p: String| {
        let norm = normalize_zip_path(&p);
        if !norm.is_empty() && seen.insert(norm.clone()) {
            candidates.push(norm);
        }
    };

    for raw in declared_paths {
        let norm = normalize_zip_path(raw);
        if norm.is_empty() {
            continue;
        }
        push(norm.clone());
        if !norm.contains('/') {
            if !mod_id_lower.is_empty() {
                push(format!("assets/{mod_id_lower}/{norm}"));
                if mod_id_trim != mod_id_lower {
                    push(format!("assets/{mod_id_trim}/{norm}"));
                }
            }
            push(format!("META-INF/{norm}"));
        } else if !norm.to_ascii_lowercase().starts_with("assets/") && !mod_id_lower.is_empty() {
            push(format!("assets/{mod_id_lower}/{norm}"));
        }
    }

    if !mod_id_lower.is_empty() {
        push(format!("assets/{mod_id_lower}/icon.png"));
        push(format!("assets/{mod_id_lower}/logo.png"));
        push(format!("assets/{mod_id_lower}/{mod_id_lower}.png"));
        if mod_id_lower.contains('-') {
            let under = mod_id_lower.replace('-', "_");
            push(format!("assets/{under}/icon.png"));
            push(format!("assets/{under}/logo.png"));
        }
        if mod_id_lower.contains('_') {
            let dash = mod_id_lower.replace('_', "-");
            push(format!("assets/{dash}/icon.png"));
            push(format!("assets/{dash}/logo.png"));
        }
    }

    push("icon.png".to_string());
    push("logo.png".to_string());
    if !mod_id_lower.is_empty() {
        push(format!("{mod_id_lower}.png"));
        push(format!("{mod_id_lower}-icon.png"));
        push(format!("{mod_id_lower}_icon.png"));
    }
    push("pack.png".to_string());

    // Fast path: direct O(1) zip index lookups
    for cand in &candidates {
        if let Some(bytes) = read_valid_image(archive, cand) {
            return Some(bytes);
        }
    }

    // Fallback: case-insensitive scan limited to candidate set
    let wanted: HashSet<String> = candidates.iter().map(|c| c.to_ascii_lowercase()).collect();
    let mut ci_matches: HashMap<String, String> = HashMap::new();
    for name_res in archive.file_names().take(4096) {
        let Ok(name) = name_res else {
            continue;
        };
        let norm = normalize_zip_path(name.as_ref());
        let lower = norm.to_ascii_lowercase();
        if wanted.contains(&lower) {
            ci_matches.entry(lower).or_insert_with(|| name.to_string());
        }
    }
    for cand in &candidates {
        if let Some(actual) = ci_matches.get(&cand.to_ascii_lowercase()) {
            if let Some(bytes) = read_valid_image(archive, actual) {
                return Some(bytes);
            }
        }
    }

    None
}

fn read_manifest<R: Read + std::io::Seek>(archive: &mut ZipArchive<R>) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    let Some(raw) = read_zip_text(archive, "META-INF/MANIFEST.MF") else {
        return map;
    };
    let mut current_key: Option<String> = None;
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if let Some(rest) = line.strip_prefix(' ') {
            if let Some(k) = &current_key {
                if let Some(v) = map.get_mut(k) {
                    v.push_str(rest);
                }
            }
        } else if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            map.insert(key.clone(), val);
            current_key = Some(key);
        } else {
            current_key = None;
        }
    }
    map
}

fn clean_mc_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
            continue;
        }
        out.push(c);
    }
    out.trim().to_string()
}

fn json_version_range(value: &JsonValue) -> String {
    let range = match value {
        JsonValue::String(s) => s.clone(),
        JsonValue::Array(values) => values
            .iter()
            .filter_map(JsonValue::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" || "),
        _ => String::new(),
    };
    if range.trim().is_empty() {
        "*".into()
    } else {
        range
    }
}

fn parse_fabric<R: Read + std::io::Seek>(
    v: &JsonValue,
    archive: &mut ZipArchive<R>,
    hash: &str,
    file_size: u64,
    file_name: &str,
) -> Option<ParsedMod> {
    let mod_id = v.get("id")?.as_str()?.trim().to_string();
    if mod_id.is_empty() {
        return None;
    }
    let name = v
        .get("name")
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| mod_id.clone());
    let version = v
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let description = v
        .get("description")
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .unwrap_or_default();

    let mut authors = Vec::new();
    if let Some(arr) = v.get("authors").and_then(|x| x.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                if !s.trim().is_empty() {
                    authors.push(s.trim().to_string());
                }
            } else if let Some(s) = item.get("name").and_then(|n| n.as_str()) {
                if !s.trim().is_empty() {
                    authors.push(s.trim().to_string());
                }
            }
        }
    }

    let license = match v.get("license") {
        Some(JsonValue::String(s)) => Some(s.trim().to_string()),
        Some(JsonValue::Array(arr)) => {
            let list: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .collect();
            if list.is_empty() {
                None
            } else {
                Some(list.join(", "))
            }
        }
        _ => None,
    };

    let homepage = v
        .get("contact")
        .and_then(|c| c.get("homepage"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let sources = v
        .get("contact")
        .and_then(|c| c.get("sources"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut mc_version = None;
    let mut dependencies = Vec::new();
    for kind in ["depends", "breaks", "conflicts"] {
        let Some(deps) = v.get(kind).and_then(JsonValue::as_object) else {
            continue;
        };
        for (dep_id, range_val) in deps {
            let range = json_version_range(range_val);
            if kind == "depends" && dep_id == "minecraft" {
                mc_version = Some(range.clone());
            }
            dependencies.push(ModDependency {
                mod_id: dep_id.clone(),
                version_range: range,
                mandatory: kind != "conflicts",
                kind: kind.into(),
                loader: None,
            });
        }
    }

    let declared_icons = collect_json_icon_paths(v.get("icon"));
    let icon_bytes = resolve_mod_icon_bytes(archive, &mod_id, &declared_icons);

    Some(ParsedMod {
        info: ModInfo {
            hash: hash.to_string(),
            mod_id,
            name,
            version,
            description,
            authors,
            loader: ModLoader::Fabric,
            supported_loaders: Vec::new(),
            mc_version,
            license,
            homepage,
            sources,
            file_size,
            default_file_name: file_name.to_string(),
            has_icon: icon_bytes.is_some(),
            dependencies,
            imported_at: Utc::now().to_rfc3339(),
            preset_count: 0,
            preset_names: Vec::new(),
        },
        icon_bytes,
    })
}

fn parse_quilt<R: Read + std::io::Seek>(
    v: &JsonValue,
    archive: &mut ZipArchive<R>,
    hash: &str,
    file_size: u64,
    file_name: &str,
) -> Option<ParsedMod> {
    let ql = v.get("quilt_loader")?;
    let mod_id = ql.get("id")?.as_str()?.trim().to_string();
    if mod_id.is_empty() {
        return None;
    }
    let version = ql
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let meta = ql.get("metadata");

    let name = meta
        .and_then(|m| m.get("name"))
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| mod_id.clone());
    let description = meta
        .and_then(|m| m.get("description"))
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .unwrap_or_default();

    let mut authors = Vec::new();
    if let Some(obj) = meta
        .and_then(|m| m.get("contributors"))
        .and_then(|x| x.as_object())
    {
        for (author, _) in obj {
            authors.push(author.clone());
        }
    }

    let license = meta
        .and_then(|m| m.get("license"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let homepage = meta
        .and_then(|m| m.get("contact"))
        .and_then(|c| c.get("homepage"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let sources = meta
        .and_then(|m| m.get("contact"))
        .and_then(|c| c.get("sources"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());

    let mut mc_version = None;
    let mut dependencies = Vec::new();
    for kind in ["depends", "breaks"] {
        let Some(arr) = ql.get(kind).and_then(JsonValue::as_array) else {
            continue;
        };
        for dep in arr {
            let Some(id) = dep.as_str().or_else(|| dep["id"].as_str()) else {
                continue;
            };
            let range = json_version_range(&dep["versions"]);
            if kind == "depends" && id == "minecraft" && dep.is_object() {
                mc_version = Some(range.clone());
            }
            // The flat dependency model cannot evaluate Quilt's unless requirement.
            // Warn about conditional breaks instead of blocking a valid combination.
            let conditional = kind == "breaks"
                && match &dep["unless"] {
                    JsonValue::String(s) => !s.trim().is_empty(),
                    JsonValue::Array(a) => !a.is_empty(),
                    JsonValue::Object(o) => !o.is_empty(),
                    _ => false,
                };
            let mandatory = !conditional && !dep["optional"].as_bool().unwrap_or(false);
            dependencies.push(ModDependency {
                mod_id: id.to_string(),
                version_range: range,
                mandatory,
                kind: if kind == "breaks" && !mandatory {
                    "conflicts"
                } else {
                    kind
                }
                .into(),
                loader: None,
            });
        }
    }

    let declared_icons = collect_json_icon_paths(meta.and_then(|m| m.get("icon")));
    let icon_bytes = resolve_mod_icon_bytes(archive, &mod_id, &declared_icons);

    Some(ParsedMod {
        info: ModInfo {
            hash: hash.to_string(),
            mod_id,
            name,
            version,
            description,
            authors,
            loader: ModLoader::Quilt,
            supported_loaders: Vec::new(),
            mc_version,
            license,
            homepage,
            sources,
            file_size,
            default_file_name: file_name.to_string(),
            has_icon: icon_bytes.is_some(),
            dependencies,
            imported_at: Utc::now().to_rfc3339(),
            preset_count: 0,
            preset_names: Vec::new(),
        },
        icon_bytes,
    })
}

fn resolve_toml_version(entry: &toml::Value, manifest: &HashMap<String, String>) -> String {
    let raw_version = entry
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .trim();
    if raw_version.contains("${file.jarVersion}") {
        manifest
            .get("implementation-version")
            .cloned()
            .unwrap_or_else(|| "unknown".to_string())
    } else {
        raw_version.to_string()
    }
}

fn parse_forge_toml<R: Read + std::io::Seek>(
    raw: &str,
    loader: ModLoader,
    manifest: &HashMap<String, String>,
    archive: &mut ZipArchive<R>,
    hash: &str,
    file_size: u64,
    file_name: &str,
) -> Option<ParsedMod> {
    let doc: toml::Value = toml::from_str(raw).ok()?;
    let mods = doc.get("mods")?.as_array()?;
    let first = mods.first()?;

    let mod_id = first.get("modId")?.as_str()?.trim().to_string();
    if mod_id.is_empty() {
        return None;
    }
    let name = first
        .get("displayName")
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| mod_id.clone());

    let version = resolve_toml_version(first, manifest);

    let description = first
        .get("description")
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .unwrap_or_default();

    let authors = first
        .get("authors")
        .and_then(|x| x.as_str())
        .map(|s| {
            s.split(',')
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let license = doc
        .get("license")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let homepage = first
        .get("displayURL")
        .or_else(|| doc.get("issueTrackerURL"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let sources = doc
        .get("issueTrackerURL")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut mc_version = None;
    let mut dependencies = Vec::new();

    // Record secondary [[mods]] entries and explicit `provides` aliases (used by e.g. Forgified Fabric API)
    for (idx, entry) in mods.iter().enumerate() {
        let entry_version = resolve_toml_version(entry, manifest);
        if idx > 0 {
            if let Some(extra_id) = entry.get("modId").and_then(|x| x.as_str()) {
                let trimmed = extra_id.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(&mod_id) {
                    dependencies.push(provide(trimmed, &entry_version));
                }
            }
        }
        match entry.get("provides") {
            Some(toml::Value::Array(arr)) => {
                for item in arr {
                    if let Some(pid) = item.as_str() {
                        let trimmed = pid.trim();
                        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(&mod_id) {
                            dependencies.push(provide(trimmed, &entry_version));
                        }
                    }
                }
            }
            Some(toml::Value::String(pid)) => {
                let trimmed = pid.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(&mod_id) {
                    dependencies.push(provide(trimmed, &entry_version));
                }
            }
            _ => {}
        }
    }

    if let Some(deps_table) = doc.get("dependencies").and_then(|x| x.as_table()) {
        let ids: HashSet<_> = mods
            .iter()
            .filter_map(|m| m.get("modId")?.as_str())
            .map(|id| id.trim().to_ascii_lowercase())
            .collect();
        for (owner, list) in deps_table {
            if !ids.contains(&owner.to_ascii_lowercase()) {
                continue;
            }
            let Some(dep_list) = list.as_array() else {
                continue;
            };
            for dep in dep_list {
                let Some(dep_id) = dep.get("modId").and_then(|x| x.as_str()) else {
                    continue;
                };
                let range = dep
                    .get("versionRange")
                    .and_then(|x| x.as_str())
                    .unwrap_or("*")
                    .to_string();
                let dep_type = dep
                    .get("type")
                    .and_then(toml::Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase());
                let (kind, mandatory) = match dep_type.as_deref() {
                    Some("incompatible") => ("incompatible", true),
                    Some("discouraged") => ("discouraged", false),
                    Some("required") => ("depends", true),
                    Some("optional") => ("depends", false),
                    _ => (
                        "depends",
                        dep.get("mandatory")
                            .and_then(toml::Value::as_bool)
                            .unwrap_or(dep_type.is_none()),
                    ),
                };
                if kind == "depends" && dep_id == "minecraft" {
                    mc_version = Some(range.clone());
                }
                dependencies.push(ModDependency {
                    mod_id: dep_id.to_string(),
                    version_range: range,
                    mandatory,
                    kind: kind.into(),
                    loader: None,
                });
            }
        }
    }

    let requires = |id: &str| {
        dependencies
            .iter()
            .any(|d| d.kind == "depends" && d.mandatory && d.mod_id.eq_ignore_ascii_case(id))
    };
    let loader = if loader == ModLoader::Forge
        && (doc
            .get("modLoader")
            .and_then(|v| v.as_str())
            .is_some_and(|l| {
                l.eq_ignore_ascii_case("neoforge") || l.eq_ignore_ascii_case("neofml")
            })
            || (requires("neoforge") && !requires("forge")))
    {
        ModLoader::Neoforge
    } else {
        loader
    };
    let declared_icons: Vec<String> = [
        first.get("iconFile"),
        first.get("logoFile"),
        doc.get("iconFile"),
        doc.get("logoFile"),
    ]
    .into_iter()
    .flatten()
    .filter_map(|x| x.as_str())
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .collect();
    let icon_bytes = resolve_mod_icon_bytes(archive, &mod_id, &declared_icons);

    Some(ParsedMod {
        info: ModInfo {
            hash: hash.to_string(),
            mod_id,
            name,
            version,
            description,
            authors,
            loader,
            supported_loaders: Vec::new(),
            mc_version,
            license,
            homepage,
            sources,
            file_size,
            default_file_name: file_name.to_string(),
            has_icon: icon_bytes.is_some(),
            dependencies,
            imported_at: Utc::now().to_rfc3339(),
            preset_count: 0,
            preset_names: Vec::new(),
        },
        icon_bytes,
    })
}

fn is_modern_mc_version(mc_ver: &str) -> bool {
    let parts: Vec<&str> = mc_ver.trim().split('.').collect();
    if parts.len() >= 2 && parts[0] == "1" {
        if let Ok(minor) = parts[1].parse::<u32>() {
            return minor >= 13;
        }
    }
    false
}

fn parse_legacy_mcmod<R: Read + std::io::Seek>(
    raw: &str,
    manifest: &HashMap<String, String>,
    archive: &mut ZipArchive<R>,
    hash: &str,
    file_size: u64,
    file_name: &str,
) -> Option<ParsedMod> {
    let v: JsonValue = serde_json::from_str(raw).ok()?;
    let first = match &v {
        JsonValue::Array(arr) => arr.first()?,
        JsonValue::Object(map) => map.get("modList")?.as_array()?.first()?,
        _ => return None,
    };

    let mod_id = first.get("modid")?.as_str()?.trim().to_string();
    if mod_id.is_empty() {
        return None;
    }
    let name = first
        .get("name")
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| mod_id.clone());
    let version = first
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let description = first
        .get("description")
        .and_then(|x| x.as_str())
        .map(clean_mc_text)
        .unwrap_or_default();
    let mc_version = first
        .get("mcversion")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let authors = first
        .get("authorList")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let homepage = first
        .get("url")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let dependencies = first
        .get("dependencies")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(|dep| ModDependency {
                    mod_id: dep.trim().to_string(),
                    version_range: "*".to_string(),
                    mandatory: true,
                    kind: "depends".to_string(),
                    loader: None,
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let declared_icons: Vec<String> = first
        .get("logoFile")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| vec![s.to_string()])
        .unwrap_or_default();
    let icon_bytes = resolve_mod_icon_bytes(archive, &mod_id, &declared_icons);

    let has_modern_fml = manifest.contains_key("fmlmodtype")
        || mc_version.as_deref().is_some_and(is_modern_mc_version);
    let loader = if has_modern_fml {
        let hint = format!(
            "{} {}",
            manifest
                .get("automatic-module-name")
                .map(String::as_str)
                .unwrap_or(""),
            file_name
        )
        .to_ascii_lowercase();
        if hint.contains("neoforge") {
            ModLoader::Neoforge
        } else {
            ModLoader::Forge
        }
    } else {
        ModLoader::ForgeLegacy
    };

    Some(ParsedMod {
        info: ModInfo {
            hash: hash.to_string(),
            mod_id,
            name,
            version,
            description,
            authors,
            loader,
            supported_loaders: Vec::new(),
            mc_version,
            license: None,
            homepage,
            sources: None,
            file_size,
            default_file_name: file_name.to_string(),
            has_icon: icon_bytes.is_some(),
            dependencies,
            imported_at: Utc::now().to_rfc3339(),
            preset_count: 0,
            preset_names: Vec::new(),
        },
        icon_bytes,
    })
}

fn fallback_parsed_mod(
    hash: String,
    file_size: u64,
    file_name: String,
    manifest: Option<&HashMap<String, String>>,
) -> ParsedMod {
    let stem = file_name.strip_suffix(".jar").unwrap_or(&file_name);
    let manifest_title = manifest
        .and_then(|m| {
            m.get("implementation-title")
                .or_else(|| m.get("specification-title"))
        })
        .cloned();
    let manifest_ver = manifest
        .and_then(|m| {
            m.get("implementation-version")
                .or_else(|| m.get("specification-version"))
        })
        .cloned();

    let name = manifest_title.unwrap_or_else(|| stem.to_string());
    let mod_id = stem
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>();

    ParsedMod {
        info: ModInfo {
            hash,
            mod_id,
            name,
            version: manifest_ver.unwrap_or_else(|| "unknown".to_string()),
            description: "未能从压缩包中读取标准模组清单，按文件名自动识别。".to_string(),
            authors: Vec::new(),
            loader: ModLoader::Unknown,
            supported_loaders: Vec::new(),
            mc_version: None,
            license: None,
            homepage: None,
            sources: None,
            file_size,
            default_file_name: file_name,
            has_icon: false,
            dependencies: Vec::new(),
            imported_at: Utc::now().to_rfc3339(),
            preset_count: 0,
            preset_names: Vec::new(),
        },
        icon_bytes: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn parse_jar(files: &[(&str, &str)]) -> ModInfo {
        let mut jar = ZipWriter::new(Cursor::new(Vec::new()));
        for &(path, body) in files {
            jar.start_file(path, SimpleFileOptions::default()).unwrap();
            jar.write_all(body.as_bytes()).unwrap();
        }
        let bytes = jar.finish().unwrap().into_inner();
        parse_mod_from_bytes(&bytes, "hash".into(), "example.jar").info
    }

    fn check(
        info: &ModInfo,
        id: &str,
        kind: &str,
        range: &str,
        mandatory: bool,
        loader: Option<&str>,
    ) {
        let expected = ModDependency {
            mod_id: id.into(),
            version_range: range.into(),
            mandatory,
            kind: kind.into(),
            loader: loader.map(str::to_owned),
        };
        assert!(
            info.dependencies.contains(&expected),
            "missing {expected:?} in {:?}",
            info.dependencies
        );
    }

    const FABRIC: &str = r#"{
        "id":"example", "version":"1.0",
        "depends":{"minecraft":"1.21"},
        "breaks":{"old":"<2", "other":["1","3"], "minecraft":"<1.20"},
        "conflicts":{"slow":"*", "legacy":["<1",">2"], "empty":[]}
    }"#;

    #[test]
    fn fabric_parses_hard_and_soft_ranges() {
        let info = parse_jar(&[("fabric.mod.json", FABRIC)]);
        assert_eq!(info.mc_version.as_deref(), Some("1.21"));
        check(&info, "old", "breaks", "<2", true, None);
        check(&info, "other", "breaks", "1 || 3", true, None);
        check(&info, "slow", "conflicts", "*", false, None);
        check(&info, "legacy", "conflicts", "<1 || >2", false, None);
        check(&info, "empty", "conflicts", "*", false, None);
    }

    #[test]
    fn quilt_conditional_and_optional_breaks_only_warn() {
        let info = parse_jar(&[(
            "quilt.mod.json",
            r#"{"quilt_loader":{
            "id":"example","version":"1.0",
            "breaks":["old", {"id":"other","versions":["1","3"],"unless":[]},
                {"id":"slow","versions":"<2","optional":true},
                {"id":"conditional","unless":{"id":"patch"}},
                {"id":"patched","unless":["patch"]}]
        }}"#,
        )]);
        check(&info, "old", "breaks", "*", true, None);
        check(&info, "other", "breaks", "1 || 3", true, None);
        check(&info, "slow", "conflicts", "<2", false, None);
        check(&info, "conditional", "conflicts", "*", false, None);
        check(&info, "patched", "conflicts", "*", false, None);
    }

    const TOML: &str = r#"
        [[mods]]
        modId = "example"
        version = "1.0"
        [[dependencies.example]]
        modId = "minecraft"
        type = "required"
        mandatory = false
        versionRange = "[1.21,)"
        [[dependencies.example]]
        modId = "minecraft"
        type = "InCompatible"
        mandatory = false
        versionRange = "[1.22]"
        [[dependencies.example]]
        modId = "slow"
        type = "DISCOURAGED"
        mandatory = true
        [[dependencies.example]]
        modId = "extra"
        type = "optional"
        mandatory = true
        [[dependencies.example]]
        modId = "classic"
        mandatory = false
    "#;

    #[test]
    fn forge_types_take_precedence_without_replacing_minecraft_requirement() {
        for path in ["META-INF/mods.toml", "META-INF/neoforge.mods.toml"] {
            let info = parse_jar(&[(path, TOML)]);
            assert_eq!(info.mc_version.as_deref(), Some("[1.21,)"));
            assert_eq!(info.dependencies.len(), 5);
            check(&info, "minecraft", "depends", "[1.21,)", true, None);
            check(&info, "minecraft", "incompatible", "[1.22]", true, None);
            check(&info, "slow", "discouraged", "*", false, None);
            check(&info, "extra", "depends", "*", false, None);
            check(&info, "classic", "depends", "*", false, None);
        }
    }

    #[test]
    fn multiloader_jar_scopes_all_conflicts_to_their_manifest() {
        let info = parse_jar(&[
            ("fabric.mod.json", FABRIC),
            ("META-INF/neoforge.mods.toml", TOML),
        ]);
        check(&info, "old", "breaks", "<2", true, Some("fabric"));
        check(&info, "slow", "conflicts", "*", false, Some("fabric"));
        check(
            &info,
            "minecraft",
            "incompatible",
            "[1.22]",
            true,
            Some("neoforge"),
        );
        check(&info, "slow", "discouraged", "*", false, Some("neoforge"));
    }
}
