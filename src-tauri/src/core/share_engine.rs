use crate::core::fs_safety;
use crate::core::mod_parser::parse_mod_from_file;
use crate::core::storage::CasStorage;
use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::models::{
    CreatePresetInput, ExportResult, ImportPreview, ImportResult, ProgressEvent, ShareManifest,
    ShareManifestMod,
};
use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Instant;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB
const MAX_MOD_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB per mod
const MAX_TOTAL_UNCOMPRESSED_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB total
const MAX_ARCHIVE_ENTRIES: usize = 2000;

fn strip_suffix_ignore_ascii_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() >= suffix.len() {
        let split_at = s.len() - suffix.len();
        if s.is_char_boundary(split_at) && s[split_at..].eq_ignore_ascii_case(suffix) {
            return Some(&s[..split_at]);
        }
    }
    None
}

fn split_jar_stem_and_ext(name: &str) -> (&str, &str) {
    if let Some(stem) = strip_suffix_ignore_ascii_case(name, ".jar.disabled") {
        (stem, &name[stem.len()..])
    } else if let Some(stem) = strip_suffix_ignore_ascii_case(name, ".jar") {
        (stem, &name[stem.len()..])
    } else {
        (name, "")
    }
}

fn read_manifest_capped(archive: &mut ZipArchive<File>) -> AppResult<ShareManifest> {
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(AppError::InvalidInput(format!(
            "分享包条目数量过多 ({} > {})，已拒绝解析",
            archive.len(),
            MAX_ARCHIVE_ENTRIES
        )));
    }

    let manifest_file = archive.by_name("manifest.json").map_err(|_| {
        AppError::InvalidInput(
            "该压缩包缺少 manifest.json，不是有效的 CraftShelf 预设分享包。".into(),
        )
    })?;

    let mut raw = Vec::new();
    manifest_file
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(AppError::InvalidInput(
            "manifest.json 超出安全大小限制 (4 MiB)".into(),
        ));
    }

    let manifest: ShareManifest = serde_json::from_slice(&raw)?;
    if manifest.mods.len() > MAX_ARCHIVE_ENTRIES {
        return Err(AppError::InvalidInput(format!(
            "清单包含过多模组 ({} > {})，已拒绝导入",
            manifest.mods.len(),
            MAX_ARCHIVE_ENTRIES
        )));
    }

    for m in &manifest.mods {
        fs_safety::sanitize_single_filename(&m.file_name)?;
        CasStorage::validate_hash(&m.hash)?;
    }

    Ok(manifest)
}

pub fn export_preset_zip<F>(
    db: &Database,
    storage: &CasStorage,
    preset_id: &str,
    output_path: &Path,
    include_disabled: bool,
    on_progress: F,
) -> AppResult<ExportResult>
where
    F: Fn(ProgressEvent),
{
    let start = Instant::now();
    let summary = db.get_preset_summary(preset_id)?;
    let all_mods = db.get_preset_mods(preset_id)?;
    let mods_to_pack: Vec<_> = all_mods
        .into_iter()
        .filter(|m| include_disabled || m.enabled)
        .collect();

    // Validate all filenames, disambiguate duplicate names, and verify all blobs exist upfront
    let mut used_lower: HashSet<String> = HashSet::new();
    let mut export_entries: Vec<(String, std::path::PathBuf, &crate::models::PresetModItem)> =
        Vec::with_capacity(mods_to_pack.len());
    let mut manifest_mods = Vec::with_capacity(mods_to_pack.len());

    for item in &mods_to_pack {
        let clean_name = fs_safety::sanitize_single_filename(&item.file_name)?;
        let blob = storage.blob_path(&item.mod_hash)?;
        if !blob.is_file() {
            return Err(AppError::NotFound(format!(
                "仓库中缺失模组文件，无法导出: {}",
                clean_name
            )));
        }

        let mut unique_name = clean_name.clone();
        if used_lower.contains(&unique_name.to_lowercase()) {
            let short = item.mod_hash.get(..6).unwrap_or(&item.mod_hash);
            let (stem, ext) = split_jar_stem_and_ext(&clean_name);
            let mut candidate = format!("{stem}-{short}{ext}");
            let mut n = 2usize;
            while used_lower.contains(&candidate.to_lowercase()) {
                candidate = format!("{stem}-{short}-{n}{ext}");
                n += 1;
            }
            unique_name = fs_safety::sanitize_single_filename(&candidate)?;
        }
        used_lower.insert(unique_name.to_lowercase());

        manifest_mods.push(ShareManifestMod {
            hash: item.mod_hash.clone(),
            file_name: unique_name.clone(),
            enabled: item.enabled,
            mod_id: item.mod_info.mod_id.clone(),
            name: item.mod_info.name.clone(),
            version: item.mod_info.version.clone(),
            loader: item.mod_info.loader.clone(),
            file_size: item.mod_info.file_size,
        });
        export_entries.push((unique_name, blob, item));
    }

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let manifest = ShareManifest {
        schema_version: 1,
        app_name: "CraftShelf".to_string(),
        exported_at: Utc::now().to_rfc3339(),
        name: summary.name.clone(),
        description: summary.description.clone(),
        mc_version: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        accent_color: summary.accent_color.clone(),
        include_disabled,
        mods: manifest_mods,
    };

    let tmp_name = format!(
        ".{}.{}.tmp",
        output_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("preset.mcpreset.zip"),
        Uuid::new_v4()
    );
    let tmp_path = output_path
        .parent()
        .map(|p| p.join(&tmp_name))
        .unwrap_or_else(|| std::path::PathBuf::from(&tmp_name));

    let total = export_entries.len();

    // Scope ZipWriter so the file handle is always closed & dropped BEFORE cleanup/rename on Windows
    let write_res: AppResult<()> = (|| {
        let file = File::create(&tmp_path)?;
        let mut zip = ZipWriter::new(file);

        let text_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        // 1. Write manifest.json
        zip.start_file("manifest.json", text_opts)?;
        let manifest_json = serde_json::to_string_pretty(&manifest)?;
        zip.write_all(manifest_json.as_bytes())?;

        // 2. Write human-readable README.txt
        zip.start_file("README.txt", text_opts)?;
        let readme = build_readme_text(&manifest);
        zip.write_all(readme.as_bytes())?;

        // 3. Stream all .jar files using Stored (no redundant re-compression of already compressed jars)
        let jar_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (idx, (entry_name, blob, item)) in export_entries.iter().enumerate() {
            let zip_entry_name = format!("mods/{entry_name}");
            zip.start_file(&zip_entry_name, jar_opts)?;
            let mut src = File::open(blob)?;
            std::io::copy(&mut src, &mut zip)?;

            on_progress(ProgressEvent {
                task: "export-preset".to_string(),
                current: idx + 1,
                total,
                label: item.mod_info.name.clone(),
            });
        }

        let finished_file = zip.finish()?;
        drop(finished_file);
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    // Safely replace output_path without destructive pre-deletion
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

    let total_bytes = fs::metadata(output_path).map(|m| m.len()).unwrap_or(0);

    Ok(ExportResult {
        output_path: output_path.to_string_lossy().to_string(),
        mod_count: total,
        total_bytes,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

pub fn preview_import_zip(db: &Database, zip_path: &Path) -> AppResult<ImportPreview> {
    if !zip_path.exists() {
        return Err(AppError::NotFound(format!(
            "文件不存在: {}",
            zip_path.display()
        )));
    }
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let manifest = read_manifest_capped(&mut archive)?;

    let mut already_in_library = 0usize;
    let mut new_to_library = 0usize;
    let mut total_size = 0u64;
    let mut enabled_mods = 0usize;

    for m in &manifest.mods {
        total_size = total_size.saturating_add(m.file_size);
        if m.enabled {
            enabled_mods += 1;
        }
        if db.mod_exists(&m.hash)? {
            already_in_library += 1;
        } else {
            new_to_library += 1;
        }
    }

    Ok(ImportPreview {
        zip_path: zip_path.to_string_lossy().to_string(),
        name: manifest.name,
        description: manifest.description,
        mc_version: manifest.mc_version,
        loader: manifest.loader,
        accent_color: manifest.accent_color,
        exported_at: manifest.exported_at,
        total_mods: manifest.mods.len(),
        enabled_mods,
        new_to_library,
        already_in_library,
        total_size,
        mods: manifest.mods,
    })
}

pub fn confirm_import_zip<F>(
    db: &Database,
    storage: &CasStorage,
    zip_path: &Path,
    custom_name: Option<String>,
    on_progress: F,
) -> AppResult<ImportResult>
where
    F: Fn(ProgressEvent),
{
    let start = Instant::now();
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    let manifest = read_manifest_capped(&mut archive)?;

    // Build lookup by entry name inside mods/
    let mut entry_index_by_name: HashMap<String, usize> = HashMap::new();
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            if let Ok(name) = entry.name() {
                entry_index_by_name.insert(name.into_owned(), i);
            }
        }
    }

    let preset_name = custom_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| manifest.name.clone());

    let preset = db.create_preset(&CreatePresetInput {
        name: preset_name,
        description: manifest.description.clone(),
        mc_version: manifest.mc_version.clone(),
        loader: manifest.loader.clone(),
        accent_color: manifest.accent_color.clone(),
    })?;

    let import_res: AppResult<(usize, usize)> = (|| {
        let mut imported_new = 0usize;
        let mut reused_existing = 0usize;
        let mut total_uncompressed: u64 = 0;
        let total = manifest.mods.len();

        for (idx, item) in manifest.mods.iter().enumerate() {
            let safe_file_name = fs_safety::sanitize_single_filename(&item.file_name)?;
            CasStorage::validate_hash(&item.hash)?;
            let zip_key = format!("mods/{safe_file_name}");

            let final_hash =
                if db.mod_exists(&item.hash)? && storage.blob_path(&item.hash)?.is_file() {
                    reused_existing += 1;
                    item.hash.clone()
                } else if let Some(&entry_idx) = entry_index_by_name.get(&zip_key) {
                    let remaining_budget =
                        MAX_TOTAL_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
                    let entry_limit = MAX_MOD_BYTES.min(remaining_budget);

                    let mut entry = archive.by_index(entry_idx)?;
                    let (actual_hash, actual_size, newly_stored) =
                        storage.store_blob_from_reader(&mut entry, entry_limit, Some(&item.hash))?;
                    total_uncompressed = total_uncompressed.saturating_add(actual_size);

                    let existed_in_db = db.mod_exists(&actual_hash)?;
                    if !existed_in_db {
                        let blob_path = storage.blob_path(&actual_hash)?;
                        let mut parsed =
                            parse_mod_from_file(&blob_path, actual_hash.clone(), actual_size);
                        parsed.info.default_file_name = safe_file_name.clone();
                        if let Some(icon) = &parsed.icon_bytes {
                            let _ = storage.store_icon(&actual_hash, icon);
                        }
                        db.upsert_mod(&parsed.info)?;
                    }
                    if newly_stored || !existed_in_db {
                        imported_new += 1;
                    } else {
                        reused_existing += 1;
                    }
                    actual_hash
                } else {
                    return Err(AppError::NotFound(format!(
                        "分享包缺少模组文件且本地库中不存在: {safe_file_name}"
                    )));
                };

            db.add_mod_to_preset(&preset.id, &final_hash, &safe_file_name, item.enabled)?;

            on_progress(ProgressEvent {
                task: "import-preset".to_string(),
                current: idx + 1,
                total,
                label: item.name.clone(),
            });
        }

        Ok((imported_new, reused_existing))
    })();

    let (imported_new, reused_existing) = match import_res {
        Ok(counts) => counts,
        Err(e) => {
            // Rollback newly created preset on any import failure
            let _ = db.delete_preset(&preset.id);
            return Err(e);
        }
    };

    let updated_preset = db.get_preset_summary(&preset.id)?;
    Ok(ImportResult {
        preset: updated_preset,
        imported_new,
        reused_existing,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn escape_markdown_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\r' | '\n' => out.push(' '),
            '\\' | '|' | '[' | ']' | '`' | '<' | '>' | '*' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn escape_markdown_code(input: &str) -> String {
    input
        .replace(['\r', '\n'], " ")
        .replace('|', "\\|")
        .replace('`', "'")
}

fn sanitize_http_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(
        trimmed
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('<', "%3C")
            .replace('>', "%3E"),
    )
}

pub fn export_preset_text(db: &Database, preset_id: &str, format: &str) -> AppResult<String> {
    let summary = db.get_preset_summary(preset_id)?;
    let mods = db.get_preset_mods(preset_id)?;

    if format.eq_ignore_ascii_case("markdown") || format.eq_ignore_ascii_case("md") {
        let mut out = String::new();
        out.push_str(&format!(
            "# {} — Minecraft 模组清单\n\n",
            escape_markdown_text(&summary.name)
        ));
        if !summary.description.is_empty() {
            out.push_str(&format!(
                "> {}\n\n",
                escape_markdown_text(&summary.description)
            ));
        }
        out.push_str(&format!(
            "- **游戏版本**: {}\n- **加载器**: {}\n- **模组数量**: {} 启用 / {} 总计\n\n",
            if summary.mc_version.is_empty() {
                "未指定".to_string()
            } else {
                escape_markdown_text(&summary.mc_version)
            },
            escape_markdown_text(&summary.loader),
            summary.enabled_mods,
            summary.total_mods
        ));
        out.push_str("| 状态 | 模组名称 | 版本 | 加载器 | 文件名 |\n");
        out.push_str("| :---: | :--- | :--- | :---: | :--- |\n");
        for m in &mods {
            let status = if m.enabled { "✅ 启用" } else { "⏸️ 禁用" };
            let safe_name = escape_markdown_text(&m.mod_info.name);
            let title = m
                .mod_info
                .homepage
                .as_deref()
                .and_then(sanitize_http_url)
                .map(|url| format!("[{safe_name}]({url})"))
                .unwrap_or(safe_name);
            out.push_str(&format!(
                "| {} | {} | `{}` | {} | `{}` |\n",
                status,
                title,
                escape_markdown_code(&m.mod_info.version),
                escape_markdown_text(m.mod_info.loader.as_str()),
                escape_markdown_code(&m.file_name)
            ));
        }
        Ok(out)
    } else {
        let mut out = String::new();
        out.push_str(&format!("预设名称: {}\n", summary.name));
        if !summary.description.is_empty() {
            out.push_str(&format!("预设简介: {}\n", summary.description));
        }
        out.push_str(&format!(
            "游戏版本: {} | 加载器: {} | 共 {} 个模组 ({} 个启用)\n",
            if summary.mc_version.is_empty() {
                "未指定"
            } else {
                &summary.mc_version
            },
            summary.loader,
            summary.total_mods,
            summary.enabled_mods
        ));
        out.push_str("========================================\n");
        for (i, m) in mods.iter().enumerate() {
            let flag = if m.enabled { "[启用]" } else { "[禁用]" };
            out.push_str(&format!(
                "{:>3}. {} {} v{} [{}] ({})\n",
                i + 1,
                flag,
                m.mod_info.name,
                m.mod_info.version,
                m.mod_info.loader.as_str(),
                m.file_name
            ));
        }
        Ok(out)
    }
}

fn build_readme_text(manifest: &ShareManifest) -> String {
    let mut s = String::new();
    s.push_str("==================================================\n");
    s.push_str(&format!("  CraftShelf 预设分享包 — {}\n", manifest.name));
    s.push_str("==================================================\n\n");
    if !manifest.description.is_empty() {
        s.push_str(&format!("简介: {}\n", manifest.description));
    }
    s.push_str(&format!(
        "Minecraft 版本: {}\n",
        if manifest.mc_version.is_empty() {
            "未指定"
        } else {
            &manifest.mc_version
        }
    ));
    s.push_str(&format!("模组加载器: {}\n", manifest.loader));
    s.push_str(&format!("导出时间: {}\n", manifest.exported_at));
    s.push_str(&format!("包含模组数: {}\n\n", manifest.mods.len()));
    s.push_str("【使用方式】\n");
    s.push_str("1. 使用 CraftShelf：直接将本 .mcpreset.zip 压缩包拖入窗口即可一键导入并切换。\n");
    s.push_str("2. 手动安装：解压本压缩包，将 mods/ 文件夹内的全部 .jar 复制到你的 .minecraft/mods 目录即可。\n\n");
    s.push_str("【模组清单】\n");
    for (i, m) in manifest.mods.iter().enumerate() {
        let status = if m.enabled { "启用" } else { "禁用" };
        s.push_str(&format!(
            "{:>3}. [{}] {} v{} ({}) - {}\n",
            i + 1,
            status,
            m.name,
            m.version,
            m.loader.as_str(),
            m.file_name
        ));
    }
    s
}
