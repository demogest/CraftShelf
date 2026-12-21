use super::patches::patch_mut;
use super::transfers::check_cancelled;
use super::{merge_loader_profile_into_version, TempFile};
use crate::core::game_launcher::maven_name_to_rel_path;
use crate::core::version_scanner::{safe_join_under, validate_version_id};
use crate::error::{AppError, AppResult};
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use uuid::Uuid;
use zip::ZipArchive;

pub(super) const MAX_INSTALLER_ZIP_ENTRIES: usize = 4_096;
pub(super) const MAX_INSTALLER_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_INSTALLER_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
pub(super) const MAX_INSTALLER_JSON_BYTES: u64 = 16 * 1024 * 1024;

fn validate_installer_zip_entry(raw_name: &str) -> AppResult<()> {
    if raw_name.is_empty() || raw_name.chars().any(|c| c.is_control() || c == '\0') {
        return Err(AppError::InvalidInput(format!(
            "安装包包含非法条目名: {raw_name}"
        )));
    }
    if raw_name.contains('\\') || raw_name.starts_with('/') {
        return Err(AppError::InvalidInput(format!(
            "安装包包含不安全的绝对路径条目: {raw_name}"
        )));
    }
    for comp in Path::new(raw_name).components() {
        match comp {
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err(AppError::InvalidInput(format!(
                    "安装包检测到路径穿越条目: {raw_name}"
                )));
            }
            std::path::Component::CurDir | std::path::Component::Normal(_) => {}
        }
    }
    Ok(())
}

fn is_valid_java_class_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    name.split('.').all(|segment| {
        let mut bytes = segment.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || matches!(first, b'_' | b'$')) {
            return false;
        }
        bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
    })
}

fn read_zip_json_bounded(
    zip: &mut ZipArchive<File>,
    name: &str,
    max_bytes: u64,
    not_found_msg: Option<&str>,
) -> AppResult<Value> {
    let file = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => {
            if let Some(msg) = not_found_msg {
                return Err(AppError::InvalidInput(msg.into()));
            }
            return Err(zip::result::ZipError::FileNotFound.into());
        }
        Err(e) => return Err(e.into()),
    };
    if file.size() > max_bytes {
        return Err(AppError::InvalidInput(format!(
            "加载器安装包元数据文件 {name} 大小超出安全上限"
        )));
    }
    let mut buf = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(AppError::InvalidInput(format!(
            "加载器安装包元数据文件 {name} 解压体积超出安全上限"
        )));
    }
    serde_json::from_slice(&buf).map_err(Into::into)
}

fn installer_metadata_from_zip(zip: &mut ZipArchive<File>) -> AppResult<(Value, Value)> {
    let ip = read_zip_json_bounded(
        zip,
        "install_profile.json",
        MAX_INSTALLER_JSON_BYTES,
        Some("加载器安装包缺少必需的 install_profile.json"),
    )?;
    if !ip.is_object() {
        return Err(AppError::InvalidInput(
            "无效的 install_profile.json 结构".into(),
        ));
    }
    let version: Value = if let Some(legacy) = ip.get("versionInfo") {
        legacy.clone()
    } else {
        let file = ip["json"]
            .as_str()
            .unwrap_or("version.json")
            .trim_start_matches('/');
        validate_installer_zip_entry(file)?;
        read_zip_json_bounded(zip, file, MAX_INSTALLER_JSON_BYTES, None)?
    };
    if !version.is_object() {
        return Err(AppError::InvalidInput("无效的加载器安装包版本清单".into()));
    }
    if let Some(mc) = version.get("mainClass") {
        if !mc.as_str().is_some_and(is_valid_java_class_name) {
            return Err(AppError::InvalidInput("加载器安装包 mainClass 无效".into()));
        }
    }
    Ok((ip, version))
}

/// Strictly validate a downloaded Forge / NeoForge installer archive:
/// - Verifies ZIP magic header, entry count, per-entry and total uncompressed size limits,
///   and rejects path-traversal entries.
/// - Requires `install_profile.json`, version manifest (`versionInfo` or `version.json`),
///   valid `mainClass`, non-empty `libraries`, and installer-specific metadata (`processors`
///   or legacy `versionInfo` with a non-empty existing `install.filePath`).
pub(crate) fn validate_downloaded_installer(path: &Path) -> AppResult<(Value, Value)> {
    let mut magic = [0u8; 4];
    let magic_ok = File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == *b"PK\x03\x04";
    if !magic_ok {
        return Err(AppError::InvalidInput(
            "加载器安装包不是有效的 ZIP/JAR 文件".into(),
        ));
    }

    let mut zip = ZipArchive::new(File::open(path)?)?;
    if zip.is_empty() {
        return Err(AppError::InvalidInput("加载器安装包为空归档".into()));
    }
    if zip.len() > MAX_INSTALLER_ZIP_ENTRIES {
        return Err(AppError::InvalidInput(format!(
            "加载器安装包条目数量超出安全上限 ({MAX_INSTALLER_ZIP_ENTRIES})"
        )));
    }
    let mut file_entry_names = std::collections::HashSet::with_capacity(zip.len());
    let mut total_uncompressed: u64 = 0;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let name = entry.name()?;
        validate_installer_zip_entry(name.as_ref())?;
        let entry_size = entry.size();
        if entry_size > MAX_INSTALLER_ENTRY_BYTES {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包条目 {name} 解压大小超出安全上限"
            )));
        }
        total_uncompressed = total_uncompressed
            .checked_add(entry_size)
            .ok_or_else(|| AppError::InvalidInput("加载器安装包总解压大小溢出".into()))?;
        if total_uncompressed > MAX_INSTALLER_TOTAL_BYTES {
            return Err(AppError::InvalidInput(
                "加载器安装包总解压大小超出安全上限".into(),
            ));
        }
        if !entry.is_dir() && !name.ends_with('/') {
            file_entry_names.insert(name.to_string());
        }
    }

    let (ip, version) = installer_metadata_from_zip(&mut zip)?;
    if !version
        .get("mainClass")
        .and_then(Value::as_str)
        .is_some_and(is_valid_java_class_name)
    {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少有效的 mainClass 启动入口".into(),
        ));
    }
    if !version
        .get("libraries")
        .and_then(Value::as_array)
        .is_some_and(|libs| !libs.is_empty())
    {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少有效的 libraries 清单".into(),
        ));
    }

    let is_modern = ip.get("processors").is_some_and(Value::is_array);
    let is_legacy = ip.get("versionInfo").is_some_and(Value::is_object);
    if !is_modern && !is_legacy {
        return Err(AppError::InvalidInput(
            "加载器安装包缺少 processors 或 legacy versionInfo 结构".into(),
        ));
    }
    if is_legacy {
        let coord = ip
            .get("install")
            .and_then(|v| v.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if maven_name_to_rel_path(coord).is_none() {
            return Err(AppError::InvalidInput(
                "legacy 加载器安装包缺少合法的 install.path".into(),
            ));
        }
        let file_path = ip
            .get("install")
            .and_then(|v| v.get("filePath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::InvalidInput("legacy 加载器安装包缺少非空的 install.filePath".into())
            })?;
        validate_installer_zip_entry(file_path)?;
        if file_path.ends_with('/') || !file_entry_names.contains(file_path) {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包缺少 install.filePath 指向的文件: {file_path}"
            )));
        }
    } else if let Some(file_path) = ip
        .get("install")
        .and_then(|v| v.get("filePath"))
        .and_then(Value::as_str)
    {
        let file_path = file_path.trim();
        if file_path.is_empty() {
            return Err(AppError::InvalidInput(
                "加载器安装包 install.filePath 不能为空".into(),
            ));
        }
        validate_installer_zip_entry(file_path)?;
        if file_path.ends_with('/') || !file_entry_names.contains(file_path) {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包缺少 install.filePath 指向的文件: {file_path}"
            )));
        }
    }

    Ok((ip, version))
}

/// Validate that a parsed Forge/NeoForge installer matches the expected loader kind,
/// Minecraft version, and (when specified) exact loader version.
pub(crate) fn validate_installer_matches_target(
    ip: &Value,
    profile: &Value,
    expected_kind: &str,
    expected_mc: &str,
    expected_version: Option<&str>,
) -> AppResult<String> {
    if !matches!(expected_kind, "forge" | "neoforge") {
        return Err(AppError::InvalidInput(format!(
            "不支持的加载器类型: {expected_kind}"
        )));
    }
    let coords = [ip["install"]["path"].as_str(), ip["path"].as_str()];
    let mut declared_mcs: Vec<&str> = [
        ip["minecraft"].as_str(),
        ip["install"]["minecraft"].as_str(),
        profile["inheritsFrom"].as_str(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect();
    if expected_kind == "forge" {
        for coord in coords.into_iter().flatten() {
            if let Some(ver_part) = coord.strip_prefix("net.minecraftforge:forge:") {
                let ver_core = ver_part.split([':', '@']).next().unwrap_or("");
                if let Some((mc_part, _)) = ver_core.split_once('-') {
                    let mc_part = mc_part.trim();
                    if !mc_part.is_empty() {
                        declared_mcs.push(mc_part);
                    }
                }
            }
        }
    }
    if declared_mcs.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "安装包未声明目标 Minecraft 版本，无法校验是否匹配 {expected_mc}"
        )));
    }
    if declared_mcs.iter().any(|&v| v != expected_mc) {
        return Err(AppError::InvalidInput(format!(
            "安装包目标 Minecraft 版本与请求版本 ({expected_mc}) 不匹配"
        )));
    }

    let ids = [
        profile["id"].as_str(),
        ip["version"].as_str(),
        ip["install"]["version"].as_str(),
    ];
    let mut lib_names = profile["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["name"].as_str());
    let cross_loader = if expected_kind == "forge" {
        coords
            .into_iter()
            .flatten()
            .any(|c| c.starts_with("net.neoforged:"))
            || lib_names.any(|n| n.starts_with("net.neoforged:neoforge:"))
            || ids
                .into_iter()
                .flatten()
                .any(|id| id.to_ascii_lowercase().contains("neoforge"))
    } else {
        coords
            .into_iter()
            .flatten()
            .any(|c| c.starts_with("net.minecraftforge:"))
            || lib_names.any(|n| n.starts_with("net.minecraftforge:forge:"))
            || ids.into_iter().flatten().any(|id| {
                let lower = id.to_ascii_lowercase();
                lower.contains("forge") && !lower.contains("neoforge")
            })
    };
    if cross_loader {
        return Err(AppError::InvalidInput(format!(
            "安装包加载器类型与请求的 {expected_kind} 不匹配"
        )));
    }

    let resolved = loader_version(ip, profile, expected_kind, expected_mc)?;
    if let Some(req_ver) = expected_version.map(str::trim).filter(|s| !s.is_empty()) {
        if resolved != req_ver {
            return Err(AppError::InvalidInput(format!(
                "安装包解析出的 {expected_kind} 版本 ({resolved}) 与请求版本 ({req_ver}) 不匹配"
            )));
        }
    }
    Ok(resolved)
}

pub(crate) fn loader_version(
    ip: &Value,
    profile: &Value,
    kind: &str,
    mc: &str,
) -> AppResult<String> {
    let coord = if kind == "forge" {
        "net.minecraftforge:forge:"
    } else {
        "net.neoforged:neoforge:"
    };
    let prefix = format!("{mc}-");
    let from_coord = [ip["install"]["path"].as_str(), ip["path"].as_str()]
        .into_iter()
        .flatten()
        .chain(
            profile["libraries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["name"].as_str()),
        )
        .find_map(|s| s.strip_prefix(coord))
        .and_then(|s| s.split([':', '@']).next());
    let flag = if kind == "forge" {
        "--fml.forgeVersion"
    } else {
        "--fml.neoForgeVersion"
    };
    let from_args = profile["arguments"]["game"].as_array().and_then(|a| {
        a.windows(2)
            .find_map(|w| if w[0] == flag { w[1].as_str() } else { None })
    });
    let from_id = [
        profile["id"].as_str(),
        ip["version"].as_str(),
        ip["install"]["version"].as_str(),
    ]
    .into_iter()
    .flatten()
    .find_map(|id| {
        let id = id.strip_prefix(&prefix).unwrap_or(id);
        id.strip_prefix(kind)
            .map(|s| s.trim_start_matches('-'))
            .or_else(|| id.starts_with(|c: char| c.is_ascii_digit()).then_some(id))
    });
    let raw = from_coord.or(from_args).or(from_id).unwrap_or("");
    let v = raw.strip_prefix(&prefix).unwrap_or(raw);
    if v == mc
        || !v.starts_with(|c: char| c.is_ascii_digit())
        || !v
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        return Err(AppError::InvalidInput(format!(
            "无法识别 {kind} 安装包的真实版本号"
        )));
    }
    validate_version_id(v)?;
    Ok(v.to_owned())
}

pub(crate) fn processor_outputs(ip: &Value) -> AppResult<Vec<String>> {
    let mut outputs = vec![];
    let mut add = |token: &str| -> AppResult<()> {
        let value = if let Some(key) = token.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            ip["data"][key]["client"].as_str().unwrap_or("")
        } else {
            token
        };
        if let Some(coord) = value.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let (rel, _) = maven_name_to_rel_path(coord)
                .ok_or_else(|| AppError::InvalidInput(format!("非法补丁坐标：{coord}")))?;
            if rel.ends_with(".jar") && !outputs.contains(&rel) {
                outputs.push(rel);
            }
        }
        Ok(())
    };
    for key in ["{PATCHED}", "{MC_SRG}", "{MC_EXTRA}", "{MC_SLIM}"] {
        add(key)?;
    }
    for proc in ip["processors"].as_array().into_iter().flatten() {
        if proc["sides"]
            .as_array()
            .is_some_and(|a| !a.iter().any(|s| s == "client"))
        {
            continue;
        }
        if let Some(map) = proc["outputs"].as_object() {
            for key in map.keys() {
                add(key)?;
            }
        }
    }
    Ok(outputs)
}

pub(crate) fn bundled_artifacts(
    zip: &ZipArchive<File>,
    libs: &Path,
    ip: &Value,
) -> AppResult<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    if let Some(raw_file) = ip["install"]["filePath"].as_str() {
        let file = raw_file.trim();
        if file.is_empty() || file.ends_with('/') {
            return Err(AppError::InvalidInput(
                "加载器安装包 install.filePath 无效".into(),
            ));
        }
        let coord = ip["install"]["path"].as_str().unwrap_or("");
        let (rel, _) = maven_name_to_rel_path(coord)
            .ok_or_else(|| AppError::InvalidInput("缺少合法的 Forge install.path".into()))?;
        files.push((file.to_string(), safe_join_under(libs, &rel)?));
    }
    for name_res in zip.file_names() {
        let name = name_res?;
        if let Some(rel) = name
            .strip_prefix("maven/")
            .filter(|r| !r.is_empty() && !r.ends_with('/'))
        {
            files.push((name.to_string(), safe_join_under(libs, rel)?));
        }
    }

    Ok(files)
}

pub(super) fn extract_forge_installer_into_version_with_expected(
    path: &Path,
    root: &Path,
    doc: &mut Value,
    mc: &str,
    kind: &str,
    expected_version: Option<&str>,
    cancel: Option<&AtomicBool>,
) -> AppResult<String> {
    check_cancelled(cancel)?;
    let (ip, profile) = validate_downloaded_installer(path)?;
    let version = validate_installer_matches_target(&ip, &profile, kind, mc, expected_version)?;
    crate::core::game_launcher::validate_metadata_paths(root, &profile)?;
    crate::core::game_launcher::validate_metadata_paths(root, &ip)?;
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let libs = safe_join_under(root, "libraries")?;
    let files = bundled_artifacts(&zip, &libs, &ip)?;
    let outputs = processor_outputs(&ip)?;
    for rel in &outputs {
        safe_join_under(&libs, rel)?;
    }
    let mut total_extracted: u64 = 0;
    for (entry, dest) in files {
        check_cancelled(cancel)?;
        let source = zip.by_name(&entry)?;
        if let Some(p) = dest.parent() {
            fs::create_dir_all(p)?;
        }
        let tmp = TempFile(dest.with_file_name(format!("{}.dl.tmp", Uuid::new_v4())));
        let copied = std::io::copy(
            &mut source.take(MAX_INSTALLER_ENTRY_BYTES + 1),
            &mut File::create_new(&tmp.0)?,
        )?;
        if copied > MAX_INSTALLER_ENTRY_BYTES {
            return Err(AppError::InvalidInput(format!(
                "加载器安装包条目 {entry} 实际解压大小超出安全上限"
            )));
        }
        total_extracted = total_extracted
            .checked_add(copied)
            .ok_or_else(|| AppError::InvalidInput("加载器安装包解压总大小溢出".into()))?;
        if total_extracted > MAX_INSTALLER_TOTAL_BYTES {
            return Err(AppError::InvalidInput(
                "加载器安装包实际解压总大小超出安全上限".into(),
            ));
        }
        check_cancelled(cancel)?;
        fs::rename(&tmp.0, &dest)?;
    }
    merge_loader_profile_into_version(doc, mc, kind, &version, &profile);
    if let Some(p) = patch_mut(doc, kind) {
        p["processorOutputs"] = json!(outputs);
        p["hasPatchedOutput"] = json!(ip["data"]["PATCHED"]["client"]
            .as_str()
            .is_some_and(|s| s.starts_with('[') && s.ends_with(']')));
        p["processors"] = json!(ip["processors"].as_array().is_some_and(|a| !a.is_empty()));
    }
    Ok(version)
}

#[cfg(test)]
pub(super) fn extract_forge_installer_into_version(
    path: &Path,
    root: &Path,
    doc: &mut Value,
    mc: &str,
    kind: &str,
) -> AppResult<String> {
    extract_forge_installer_into_version_with_expected(path, root, doc, mc, kind, None, None)
}
