use super::validate_url;
use crate::error::{AppError, AppResult};
use crate::models::{InstallMarketItemRequest, WorldSaveInfo};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn validate_filename(name: &str) -> AppResult<()> {
    validate_archive_name(name, &["jar", "zip"])
}

pub(crate) fn validate_modpack_filename(name: &str) -> AppResult<()> {
    validate_archive_name(name, &["mrpack", "zip"])
}

fn validate_archive_name(name: &str, extensions: &[&str]) -> AppResult<()> {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    if device
        || stem.is_empty()
        || name.trim() != name
        || name.ends_with('.')
        || name.contains("..")
        // Leave room for the temporary suffix used when materializing a CAS blob.
        || name.encode_utf16().count() > 210
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || !name.rsplit_once('.').is_some_and(|(_, ext)| {
            extensions.iter().any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
    {
        return Err(AppError::InvalidInput(format!("不安全的文件名 {name}")));
    }
    Ok(())
}

pub(crate) fn valid_dir(raw: Option<&str>) -> AppResult<PathBuf> {
    let dir = Path::new(raw.unwrap_or_default());
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || !dir.is_dir()
        || dir.is_symlink()
    {
        return Err(AppError::InvalidInput(format!(
            "目标目录无效：{}",
            dir.display()
        )));
    }
    Ok(dir.canonicalize()?)
}

pub(crate) fn validate_target(
    kind: &str,
    preset: Option<&str>,
    mods: Option<&str>,
) -> AppResult<()> {
    match kind {
        "preset" if preset.is_some_and(|p| !p.trim().is_empty()) => (),
        "library" => (),
        "version" => {
            valid_dir(mods)?;
        }
        _ => return Err(AppError::InvalidInput("缺少有效安装目标".into())),
    }
    Ok(())
}

pub(super) struct TaskDir {
    pub(super) path: PathBuf,
    keep: bool,
}
impl TaskDir {
    pub(super) fn create(parent: PathBuf) -> AppResult<Self> {
        fs::create_dir_all(&parent)?;
        let dir = parent.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir)?;
        Ok(Self {
            path: dir,
            keep: false,
        })
    }

    pub(super) fn keep(mut self) {
        self.keep = true;
    }
}
impl Drop for TaskDir {
    fn drop(&mut self) {
        if self.keep {
            return;
        }
        if let Err(err) = fs::remove_dir_all(&self.path) {
            eprintln!("清理下载临时目录失败：{err}");
        }
    }
}

pub(crate) fn validate_install(req: &InstallMarketItemRequest) -> AppResult<()> {
    validate_url(&req.download_url)?;
    validate_filename(&req.file_name)?;
    match req.project_type.as_str() {
        "mod" => validate_target(
            &req.target_kind,
            req.target_preset_id.as_deref(),
            req.target_mods_dir.as_deref(),
        ),
        "datapack" => {
            let base = valid_dir(req.target_version_dir.as_deref())?;
            datapack_dir(&base, req).map(|_| ())
        }
        "shader" | "resourcepack" => valid_dir(req.target_version_dir.as_deref()).map(|_| ()),
        _ => Err(AppError::InvalidInput("未知项目类型".into())),
    }
}

pub(super) fn real_directory(path: &Path) -> AppResult<bool> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions are reparse points but aren't always reported as symlinks.
        if meta.file_attributes() & 0x400 != 0 {
            return Ok(false);
        }
    }
    Ok(meta.is_dir())
}

fn save_path(saves: &Path, name: &str) -> AppResult<PathBuf> {
    crate::core::fs_safety::sanitize_single_filename(name)?;
    let path = saves.join(name);
    if name.contains("..") || !real_directory(&path)? || !path.canonicalize()?.starts_with(saves) {
        return Err(AppError::InvalidInput("存档目录无效或不安全".into()));
    }
    Ok(path)
}

pub fn list_version_saves(version_dir: &Path) -> AppResult<Vec<WorldSaveInfo>> {
    let base = valid_dir(version_dir.to_str())?;
    let saves = base.join("saves");
    if !real_directory(&saves)? {
        return Ok(Vec::new());
    }
    let mut worlds = Vec::new();
    for entry in fs::read_dir(&saves)? {
        let entry = entry?;
        let Ok(folder_name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(path) = save_path(&saves, &folder_name) else {
            continue;
        };
        worlds.push(WorldSaveInfo {
            folder_name,
            path: path.to_string_lossy().into_owned(),
            has_level_dat: path
                .join("level.dat")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file()),
        });
    }
    worlds.sort_by(|a, b| {
        b.has_level_dat
            .cmp(&a.has_level_dat)
            .then_with(|| a.folder_name.cmp(&b.folder_name))
    });
    Ok(worlds)
}

fn datapack_dir(base: &Path, req: &InstallMarketItemRequest) -> AppResult<PathBuf> {
    validate_archive_name(&req.file_name, &["zip"])?;
    let parent = if let Some(name) = &req.target_save_name {
        let saves = base.join("saves");
        if !real_directory(&saves)? {
            return Err(AppError::InvalidInput("存档根目录无效".into()));
        }
        save_path(&saves, name)?
    } else {
        base.to_owned()
    };
    let dest = parent.join("datapacks");
    if dest.symlink_metadata().is_ok() && !real_directory(&dest)? {
        return Err(AppError::InvalidInput("数据包目录无效".into()));
    }
    Ok(dest)
}

pub(super) fn install_resource(req: &InstallMarketItemRequest, path: &Path) -> AppResult<PathBuf> {
    let base = valid_dir(req.target_version_dir.as_deref())?;
    let dir = match req.project_type.as_str() {
        "datapack" => datapack_dir(&base, req)?,
        "shader" => base.join("shaderpacks"),
        "resourcepack" => base.join("resourcepacks"),
        _ => return Err(AppError::InvalidInput("未知资源类型".into())),
    };
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    if !dir.starts_with(&base) {
        return Err(AppError::InvalidInput("目标目录超出版本目录".into()));
    }
    let dest = dir.join(&req.file_name);
    if dest.is_symlink() {
        return Err(AppError::InvalidInput("目标文件为符号链接".into()));
    }
    // Stage on the destination volume. Replacing a hard link must never
    // truncate the file it already points to.
    let stage = TaskDir::create(dir)?;
    let staged = stage.path.join(&req.file_name);
    fs::copy(path, &staged)?;
    fs::rename(staged, &dest)?;
    Ok(dest)
}
