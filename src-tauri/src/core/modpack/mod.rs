pub mod archive;
pub mod detect;
pub mod exporter;
pub mod formats;
pub mod hash;
pub mod installer;
pub mod remote;
pub mod upgrade;

#[cfg(test)]
mod tests;

use crate::models::ModpackFormat;

/// Layer of override files inside a modpack archive.
/// Later layers have higher priority (e.g. `client-overrides/` overrides `overrides/`).
#[derive(Debug, Clone)]
pub struct OverrideLayer {
    /// Archive prefix (already includes single-root prefix if any, always ends with '/' or is empty).
    pub archive_prefix: String,
    /// Relative destination directory inside `<version_dir>` (usually `""`, or `"mods"` for flat jar packs).
    pub target_subdir: String,
}

/// A mod JAR directly bundled inside the modpack archive.
#[derive(Debug, Clone)]
pub struct BundledModEntry {
    /// Full entry name inside the ZIP archive.
    pub zip_entry_name: String,
    /// Target file name inside `mods/` (e.g. `sodium-0.6.0.jar` or `foo.jar.disabled`).
    pub file_name: String,
    /// Relative path under `<version_dir>` (e.g. `mods/sodium-0.6.0.jar`).
    pub target_rel_path: String,
    /// Whether the mod is enabled.
    pub enabled: bool,
    /// Uncompressed file size reported by the ZIP or manifest.
    pub file_size: u64,
    /// Optional human-readable mod name (from manifest if available).
    pub display_name: Option<String>,
    /// Optional version string (from manifest if available).
    pub version: Option<String>,
    /// Optional expected SHA-256 hash (present in CraftShelf `.mcpreset.zip`).
    pub expected_sha256: Option<String>,
    /// Layer priority (higher wins on duplicate `target_rel_path`).
    pub layer_priority: usize,
}

/// Remote file declared by an online modpack manifest (Modrinth / CurseForge / MCBBS).
#[derive(Debug, Clone)]
pub enum RemotePackFile {
    /// Direct URL download entry (Modrinth `.mrpack` `files[]`).
    DirectUrl {
        /// Target relative path under `<version_dir>` (e.g. `mods/foo.jar` or `resourcepacks/bar.zip`).
        target_rel_path: String,
        /// Candidate HTTPS download URLs.
        downloads: Vec<String>,
        /// Expected SHA-512 hash (lowercase hex).
        sha512: Option<String>,
        /// Expected SHA-1 hash (lowercase hex).
        sha1: Option<String>,
        /// Expected file size in bytes.
        file_size: u64,
        /// Optional display name.
        display_name: Option<String>,
    },
    /// CurseForge project/file pair (CurseForge `manifest.json` or MCBBS `type == "curse"`).
    CurseForge {
        project_id: u64,
        file_id: u64,
        required: bool,
    },
}

/// Unified Intermediate Representation produced by format parsers.
#[derive(Debug, Clone)]
pub struct ParsedModpack {
    pub format: ModpackFormat,
    pub archive_root_prefix: String,
    pub name: String,
    pub pack_version: String,
    pub author: String,
    pub description: String,
    pub mc_version: Option<String>,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub optifine_version: Option<String>,
    pub accent_color: Option<String>,
    pub min_memory_mb: Option<u32>,
    pub override_layers: Vec<OverrideLayer>,
    pub bundled_mods: Vec<BundledModEntry>,
    pub remote_files: Vec<RemotePackFile>,
    pub override_file_count: usize,
    pub override_total_bytes: u64,
    pub needs_mc_confirm: bool,
    pub warnings: Vec<String>,
}

/// Normalized mod loader kind helper.
pub fn normalize_loader_kind(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower == "none"
        || lower == "vanilla"
        || lower == "unknown"
        || lower == "mixed"
    {
        return None;
    }
    if lower.contains("neoforge") {
        Some("neoforge".to_string())
    } else if lower.contains("fabric") {
        Some("fabric".to_string())
    } else if lower.contains("quilt") {
        Some("quilt".to_string())
    } else if lower.contains("forge") {
        Some("forge".to_string())
    } else {
        None
    }
}

/// Clean a Forge/NeoForge loader version string by stripping leading `<mc_version>-` if present.
pub fn clean_loader_version(kind: &str, raw_ver: &str, mc_version: Option<&str>) -> String {
    let trimmed = raw_ver.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if matches!(kind, "forge" | "neoforge") {
        if let Some(mc) = mc_version.map(str::trim).filter(|s| !s.is_empty()) {
            let prefix = format!("{mc}-");
            if let Some(rest) = trimmed.strip_prefix(&prefix) {
                return rest.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

/// Sanitize an arbitrary modpack display name into a valid Windows/CraftShelf version directory ID.
pub fn sanitize_version_name(raw: &str, fallback: &str) -> String {
    let mut cleaned: String = raw
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    while cleaned.ends_with('.') || cleaned.ends_with(' ') {
        cleaned.pop();
    }
    while cleaned.starts_with(' ') {
        cleaned.remove(0);
    }
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        cleaned = fallback.to_string();
    }
    if crate::core::fs_safety::sanitize_single_filename(&cleaned).is_err() {
        cleaned = format!("Pack_{cleaned}");
        if crate::core::fs_safety::sanitize_single_filename(&cleaned).is_err() {
            cleaned = fallback.to_string();
        }
    }
    cleaned
}
