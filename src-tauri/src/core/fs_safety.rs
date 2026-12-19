use crate::error::{AppError, AppResult};
use std::path::{Component, Path, PathBuf};

/// Reserved Windows device names (case-insensitive) that cannot be used as file stems.
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
}

/// Validate that `name` is a single safe filename component (no path separators, traversal,
/// drive prefixes, control chars, trailing dots/spaces, or Windows reserved device names).
pub fn sanitize_single_filename(name: &str) -> AppResult<String> {
    if name.is_empty() || name.trim().is_empty() {
        return Err(AppError::InvalidInput("文件名不能为空".into()));
    }
    if name == "." || name == ".." {
        return Err(AppError::InvalidInput(format!("非法文件名: {name}")));
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(AppError::InvalidInput(format!(
            "文件名不能以空格或点号结尾: {name}"
        )));
    }
    for ch in name.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
            )
        {
            return Err(AppError::InvalidInput(format!(
                "文件名包含非法字符: {name}"
            )));
        }
    }

    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(os)), None) if os.to_str() == Some(name) => {}
        _ => {
            return Err(AppError::InvalidInput(format!(
                "文件名必须是单一安全路径段: {name}"
            )));
        }
    }

    if is_windows_reserved_name(name) {
        return Err(AppError::InvalidInput(format!(
            "文件名命中系统保留设备名: {name}"
        )));
    }

    Ok(name.to_string())
}

/// Safely join a relative path `rel` onto `base`, rejecting any root, drive prefix, parent
/// traversal (`..`), unsafe filename segments, or symlink escapes outside `base`.
pub fn safe_join(base: &Path, rel: &str) -> AppResult<PathBuf> {
    if rel.is_empty() || rel.chars().any(|c| c.is_control() || c == '\0') {
        return Err(AppError::InvalidInput(format!("非法相对路径: {rel}")));
    }

    let mut segments: Vec<String> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(os) => {
                let s = os
                    .to_str()
                    .ok_or_else(|| AppError::InvalidInput("路径包含无效 UTF-8 字符".into()))?;
                let clean = sanitize_single_filename(s)?;
                segments.push(clean);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::InvalidInput(format!(
                    "检测到路径穿越或绝对路径，已拒绝: {rel}"
                )));
            }
        }
    }

    if segments.is_empty() {
        return Err(AppError::InvalidInput(format!(
            "相对路径不包含有效文件名: {rel}"
        )));
    }

    let mut joined = base.to_path_buf();
    for seg in &segments {
        joined.push(seg);
    }

    if !joined.starts_with(base) {
        return Err(AppError::InvalidInput(format!(
            "目标路径越界: {}",
            joined.display()
        )));
    }

    // If `base` exists on disk, verify via canonicalization that neither `joined` nor any
    // existing intermediate ancestor resolves outside `base` (guards against symlink escapes).
    if let Ok(canon_base) = std::fs::canonicalize(base) {
        let mut cursor = joined.as_path();
        loop {
            if cursor.exists() {
                let canon_cursor = std::fs::canonicalize(cursor).map_err(|e| {
                    AppError::InvalidInput(format!("无法校验目标路径安全性: {e}"))
                })?;
                if !canon_cursor.starts_with(&canon_base) {
                    return Err(AppError::InvalidInput(format!(
                        "检测到符号链接越界，已拒绝: {rel}"
                    )));
                }
                break;
            }
            match cursor.parent() {
                Some(p) if p != cursor => cursor = p,
                _ => break,
            }
        }
    }

    Ok(joined)
}
