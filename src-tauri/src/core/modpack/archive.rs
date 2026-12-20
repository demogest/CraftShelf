use crate::core::fs_safety;
use crate::error::{AppError, AppResult};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zip::{ZipArchive, ZipWriter};

pub const MAX_PACK_ENTRIES: usize = 30_000;
pub const MAX_PACK_MANIFEST_BYTES: u64 = 8 * 1024 * 1024; // 8 MiB
pub const MAX_PACK_SINGLE_FILE_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB
pub const MAX_PACK_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024; // 8 GiB

const KNOWN_MANIFEST_FILES: &[&str] = &[
    "modrinth.index.json",
    "mcbbs.packmeta",
    "manifest.json",
    "instance.cfg",
    "mmc-pack.json",
    "modpack.json",
];

#[derive(Debug, Clone)]
pub struct ZipEntryMeta {
    pub index: usize,
    pub raw_name: String,
    pub normalized: String,
    pub size: u64,
}

/// Normalize a ZIP entry path to forward slashes, skipping directories and macOS junk.
pub fn normalize_zip_entry_path(raw: &str) -> Option<String> {
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim_start_matches("./");
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return None;
    }
    let first = trimmed.split('/').next().unwrap_or("");
    if first.eq_ignore_ascii_case("__MACOSX") {
        return None;
    }
    let last = trimmed.rsplit('/').next().unwrap_or("");
    if last.eq_ignore_ascii_case(".DS_Store") || last.eq_ignore_ascii_case("Thumbs.db") {
        return None;
    }
    Some(trimmed.to_string())
}

/// Scan all file entries in a ZIP archive while enforcing entry count limits.
pub fn index_zip_entries<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> AppResult<Vec<ZipEntryMeta>> {
    if archive.len() > MAX_PACK_ENTRIES {
        return Err(AppError::InvalidInput(format!(
            "整合包条目数量过多 ({} > {})，已拒绝解析",
            archive.len(),
            MAX_PACK_ENTRIES
        )));
    }
    let mut entries = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let Ok(raw) = entry.name() else {
            continue;
        };
        let raw_owned = raw.into_owned();
        if let Some(norm) = normalize_zip_entry_path(&raw_owned) {
            entries.push(ZipEntryMeta {
                index: i,
                raw_name: raw_owned,
                normalized: norm,
                size: entry.size(),
            });
        }
    }
    Ok(entries)
}

/// Detect whether the entire archive is wrapped inside a single top-level directory
/// (e.g. `MyPack/modrinth.index.json`, `MyPack/instance.cfg`, `MyPack/mods/...`).
/// Returns the prefix ending in `'/'` if stripping applies, or `""` otherwise.
pub fn detect_single_root_prefix(entries: &[ZipEntryMeta]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    // If any known manifest file is already at archive root, never strip a prefix.
    for e in entries {
        if !e.normalized.contains('/')
            && KNOWN_MANIFEST_FILES
                .iter()
                .any(|m| e.normalized.eq_ignore_ascii_case(m))
        {
            return String::new();
        }
    }
    // Also don't strip if root already directly contains standard modpack root folders.
    let mut top_dirs: HashSet<&str> = HashSet::new();
    for e in entries {
        let Some((head, _rest)) = e.normalized.split_once('/') else {
            // There is a loose file at root (not a wrapper folder)
            return String::new();
        };
        top_dirs.insert(head);
        if top_dirs.len() > 1 {
            return String::new();
        }
    }
    if let Some(&only_dir) = top_dirs.iter().next() {
        let lower = only_dir.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "mods"
                | "overrides"
                | "client-overrides"
                | "server-overrides"
                | ".minecraft"
                | "minecraft"
                | "config"
                | "shaderpacks"
                | "resourcepacks"
        ) {
            return String::new();
        }
        return format!("{only_dir}/");
    }
    String::new()
}

/// Strip `prefix` from a normalized entry path if it matches.
pub fn strip_prefix<'a>(path: &'a str, prefix: &str) -> &'a str {
    if prefix.is_empty() {
        path
    } else {
        path.strip_prefix(prefix).unwrap_or(path)
    }
}

/// Build a case-insensitive lookup map from relative path (after stripping root prefix) to entry index.
pub fn build_rel_index_map(entries: &[ZipEntryMeta], root_prefix: &str) -> HashMap<String, usize> {
    let mut map = HashMap::with_capacity(entries.len());
    for e in entries {
        let rel = strip_prefix(&e.normalized, root_prefix);
        map.entry(rel.to_ascii_lowercase()).or_insert(e.index);
    }
    map
}

/// Read an archive entry into memory with a strict byte cap.
pub fn read_entry_capped<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    max_bytes: u64,
    label: &str,
) -> AppResult<Vec<u8>> {
    let entry = archive.by_index(index)?;
    let mut raw = Vec::new();
    entry.take(max_bytes + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > max_bytes {
        return Err(AppError::InvalidInput(format!(
            "{label} 超出安全大小限制 ({max_bytes} 字节)"
        )));
    }
    Ok(raw)
}

/// Read a UTF-8 (stripping optional UTF-8 BOM) text entry with a strict byte cap.
pub fn read_entry_text_capped<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    max_bytes: u64,
    label: &str,
) -> AppResult<String> {
    let raw = read_entry_capped(archive, index, max_bytes, label)?;
    let text = String::from_utf8_lossy(&raw);
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

/// Safely extract a single ZIP entry to `base_dir / rel_path`, enforcing byte caps and Zip-Slip checks.
pub fn extract_entry_to_file_capped<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    base_dir: &Path,
    rel_path: &str,
    max_single_bytes: u64,
    total_extracted: &mut u64,
    max_total_bytes: u64,
) -> AppResult<(PathBuf, u64)> {
    let dest = fs_safety::safe_join(base_dir, rel_path)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    // Reject overwriting a directory with a file
    if let Ok(meta) = fs::symlink_metadata(&dest) {
        if meta.is_dir() {
            return Err(AppError::InvalidInput(format!(
                "目标路径已是目录，无法覆盖写入: {rel_path}"
            )));
        }
    }

    let remaining = max_total_bytes.saturating_sub(*total_extracted);
    let limit = max_single_bytes.min(remaining);

    let tmp_name = format!(
        ".{}.{}.tmp",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("extract"),
        Uuid::new_v4()
    );
    let tmp_path = dest
        .parent()
        .map(|p| p.join(&tmp_name))
        .unwrap_or_else(|| PathBuf::from(&tmp_name));

    let write_res: AppResult<u64> = (|| {
        let mut entry = archive.by_index(index)?;
        let mut out = File::create(&tmp_path)?;
        let mut buf = [0u8; 65536];
        let mut written: u64 = 0;
        loop {
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            written = written.saturating_add(n as u64);
            if written > limit {
                return Err(AppError::InvalidInput(format!(
                    "解压文件超出安全体积限制: {rel_path}"
                )));
            }
            out.write_all(&buf[..n])?;
        }
        out.flush()?;
        Ok(written)
    })();

    let written = match write_res {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }
    };

    if dest.symlink_metadata().is_ok() {
        let _ = fs::remove_file(&dest);
    }
    if let Err(e) = fs::rename(&tmp_path, &dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    *total_extracted = total_extracted.saturating_add(written);
    Ok((dest, written))
}

/// Atomically write a ZIP archive to `output_path` using a sibling temp file + backup swap.
pub fn atomic_write_zip<F>(output_path: &Path, write_fn: F) -> AppResult<u64>
where
    F: FnOnce(&mut ZipWriter<File>) -> AppResult<()>,
{
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.{}.tmp",
        output_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("modpack.zip"),
        Uuid::new_v4()
    );
    let tmp_path = output_path
        .parent()
        .map(|p| p.join(&tmp_name))
        .unwrap_or_else(|| PathBuf::from(&tmp_name));

    let write_res: AppResult<()> = (|| {
        let file = File::create(&tmp_path)?;
        let mut zip = ZipWriter::new(file);
        write_fn(&mut zip)?;
        let finished = zip.finish()?;
        drop(finished);
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    if output_path.symlink_metadata().is_ok() {
        let backup_path = tmp_path.with_extension("old");
        let _ = fs::remove_file(&backup_path);
        if fs::rename(output_path, &backup_path).is_ok() {
            match fs::rename(&tmp_path, output_path) {
                Ok(()) => {
                    let _ = fs::remove_file(&backup_path);
                }
                Err(e) => {
                    let _ = fs::rename(&backup_path, output_path);
                    let _ = fs::remove_file(&tmp_path);
                    return Err(e.into());
                }
            }
        } else if let Err(e) = fs::rename(&tmp_path, output_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
    } else if let Err(e) = fs::rename(&tmp_path, output_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    Ok(fs::metadata(output_path).map(|m| m.len()).unwrap_or(0))
}

/// Check if a filename is a managed mod JAR (`.jar` or `.jar.disabled`).
pub fn is_mod_jar_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jar") || lower.ends_with(".jar.disabled")
}

/// Check whether a mod JAR filename represents a disabled mod.
pub fn is_disabled_jar_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".jar.disabled")
}
