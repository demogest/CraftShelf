//! All managed paths are relative to a verified game or version directory.
//! Only the source of an explicit file import may be external.
use crate::core::fs_safety::{safe_join, sanitize_single_filename};
use crate::error::{AppError, AppResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const CONFIG_LIMIT: u64 = 2 * 1024 * 1024;
const CONFIG_EXT: &[&str] = &[
    "toml",
    "json",
    "json5",
    "cfg",
    "properties",
    "txt",
    "yml",
    "yaml",
];
const IMAGES: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif"];
const DISABLED: &str = ".disabled";
const BACKUPS: &str = "craftshelf_backups/saves";
const MAX_WORLD_BYTES: u64 = 256 * 1024 * 1024 * 1024;
const MAX_WORLD_ENTRIES: usize = 1_000_000;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[serde(alias = "shaderpack")]
    Shaderpacks,
    #[serde(alias = "resourcepack")]
    Resourcepacks,
    #[serde(alias = "datapack")]
    Datapacks,
    #[serde(alias = "screenshot")]
    Screenshots,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing<T> {
    pub game_dir: PathBuf,
    pub is_isolated: bool,
    pub warning: Option<String>,
    pub items: Vec<T>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub file_name: String,
    pub enabled: bool,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub file_name: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigEntry {
    pub rel_path: String,
    pub is_dir: bool,
    pub children: Vec<ConfigEntry>,
    pub size: u64,
    pub modified_at: DateTime<Utc>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct World {
    pub save_name: String,
    pub has_level_dat: bool,
    pub size: u64,
    pub modified_at: DateTime<Utc>,
    pub backup_count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedWorld {
    pub save_name: String,
    pub deleted: bool,
    pub backup: Option<FileInfo>,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::InvalidInput(message.into())
}

fn name_of(path: &Path) -> AppResult<String> {
    sanitize_single_filename(
        path.file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("无效文件名"))?,
    )
}

fn matches_ext(path: &Path, allowed: &[&str]) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| allowed.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

// Do not treat a dangling link as an available destination. Windows junctions
// and other reparse points must also be rejected before descending.
fn inspect(path: &Path) -> AppResult<Option<Metadata>> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(invalid(format!("拒绝访问重解析点: {}", path.display())));
        }
    }
    if !m.is_file() && !m.is_dir() {
        return Err(invalid(format!(
            "拒绝访问链接或特殊文件: {}",
            path.display()
        )));
    }
    Ok(Some(m))
}

fn required(path: &Path) -> AppResult<Metadata> {
    inspect(path)?.ok_or_else(|| AppError::NotFound(path.display().to_string()))
}

fn vacant(path: &Path) -> AppResult<()> {
    if inspect(path)?.is_some() {
        return Err(invalid(format!("同名文件或目录已存在: {}", path.display())));
    }
    Ok(())
}

fn checked(base: &Path, rel: &str) -> AppResult<PathBuf> {
    let mut cursor = base.to_owned();
    for segment in rel.split(['/', '\\']) {
        cursor.push(sanitize_single_filename(segment)?);
        inspect(&cursor)?;
    }
    safe_join(base, &rel.replace('\\', "/"))
}

fn children(dir: &Path) -> AppResult<Vec<PathBuf>> {
    if inspect(dir)?.is_none() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        name_of(&path)?;
        required(&path)?;
        paths.push(path);
    }
    paths.sort();
    Ok(paths)
}

// Inspect every child before opening a directory, including for size scans
// and destructive operations. Propagate read errors instead of losing data.
fn walk(dir: &Path, mut visit: impl FnMut(&Path, &Metadata) -> AppResult<()>) -> AppResult<()> {
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for child in children(&dir)? {
            let meta = required(&child)?;
            visit(&child, &meta)?;
            if meta.is_dir() {
                dirs.push(child)
            }
        }
    }
    Ok(())
}

fn stats(path: &Path) -> AppResult<(u64, DateTime<Utc>)> {
    let meta = required(path)?;
    let mut modified = meta.modified()?;
    if meta.is_file() {
        return Ok((meta.len(), modified.into()));
    }
    let mut size = 0;
    walk(path, |_, m| {
        if m.is_file() {
            size += m.len()
        }
        modified = modified.max(m.modified()?);
        Ok(())
    })?;
    Ok((size, modified.into()))
}

fn file_info(path: PathBuf) -> AppResult<FileInfo> {
    let meta = required(&path)?;
    Ok(FileInfo {
        file_name: name_of(&path)?,
        path,
        size: meta.len(),
        modified_at: meta.modified()?.into(),
    })
}

fn relative(dir: &Path, path: &Path) -> AppResult<String> {
    path.strip_prefix(dir)
        .ok()
        .and_then(|p| p.to_str())
        .map(|p| p.replace('\\', "/"))
        .ok_or_else(|| invalid("无效相对路径"))
}

// The temporary file is always on the same volume as the destination.
fn atomic_write(
    dest: &Path,
    replace: bool,
    write: impl FnOnce(&mut File) -> AppResult<()>,
) -> AppResult<()> {
    if !replace {
        vacant(dest)?;
    }
    let temp = dest.with_file_name(format!(".craftshelf-{}.tmp", Uuid::new_v4()));
    let mut file = File::create_new(&temp)?;
    let result = (|| {
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        if !replace {
            vacant(dest)?;
        }
        fs::rename(&temp, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub struct Instance {
    pub game_dir: PathBuf,
    version_dir: PathBuf,
    pub root: PathBuf,
}

impl Instance {
    pub fn open(path: &Path) -> AppResult<Self> {
        if !path.is_absolute()
            || path.components().any(|c| matches!(c, Component::ParentDir))
            || !required(path)?.is_dir()
        {
            return Err(invalid("游戏目录必须是有效的绝对路径"));
        }
        let version_dir = path.canonicalize()?;
        let parent = version_dir
            .parent()
            .ok_or_else(|| invalid("不能使用磁盘根目录"))?;
        let is_version = parent
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("versions"));
        let root = if is_version {
            required(path.parent().ok_or_else(|| invalid("无效版本路径"))?)?;
            parent
                .parent()
                .ok_or_else(|| invalid("缺少游戏根目录"))?
                .to_owned()
        } else {
            version_dir.clone()
        };
        // Keep this in sync with version_scanner and game_launcher.
        let isolated = is_version
            && (checked(&version_dir, "mods")?.is_dir()
                || checked(&version_dir, "saves")?.is_dir()
                || checked(&version_dir, "PCL/Setup.ini")?.is_file());
        let game_dir = if isolated {
            version_dir.clone()
        } else {
            root.clone()
        };
        Ok(Self {
            game_dir,
            version_dir,
            root,
        })
    }

    fn listing<T>(&self, items: Vec<T>) -> Listing<T> {
        let is_isolated = self.game_dir != self.root;
        Listing {
            game_dir: self.game_dir.clone(),
            is_isolated,
            warning: (!is_isolated)
                .then(|| "当前游戏目录由多个版本共享，修改会影响所有使用该目录的版本。".into()),
            items,
        }
    }

    fn world(&self, name: &str) -> AppResult<PathBuf> {
        sanitize_single_filename(name)?;
        let path = checked(&self.game_dir, &format!("saves/{name}"))?;
        if inspect(&path)?.is_some_and(|m| !m.is_dir()) {
            return Err(invalid("存档必须是目录"));
        }
        Ok(path)
    }

    fn asset_dir(&self, kind: Kind, save: Option<&str>) -> AppResult<PathBuf> {
        if let Some(name) = save {
            if kind != Kind::Datapacks {
                return Err(invalid("只有数据包可指定存档"));
            }
            let path = self.world(name)?;
            required(&path)?;
            return checked(&path, "datapacks");
        }
        checked(
            &self.game_dir,
            match kind {
                Kind::Shaderpacks => "shaderpacks",
                Kind::Resourcepacks => "resourcepacks",
                Kind::Datapacks => "datapacks",
                Kind::Screenshots => "screenshots",
            },
        )
    }

    pub fn list_assets(&self, kind: Kind, save: Option<&str>) -> AppResult<Listing<Asset>> {
        let mut items = Vec::new();
        for path in children(&self.asset_dir(kind, save)?)? {
            let is_dir = required(&path)?.is_dir();
            if kind == Kind::Screenshots && (is_dir || !matches_ext(&path, IMAGES)) {
                continue;
            }
            let file_name = name_of(&path)?;
            let (size, modified_at) = stats(&path)?;
            items.push(Asset {
                enabled: !file_name.ends_with(DISABLED),
                file_name,
                is_dir,
                size,
                modified_at,
            });
        }
        Ok(self.listing(items))
    }

    pub fn toggle(
        &self,
        kind: Kind,
        name: &str,
        enabled: bool,
        save: Option<&str>,
    ) -> AppResult<String> {
        if kind == Kind::Screenshots {
            return Err(invalid("截图不支持开关"));
        }
        sanitize_single_filename(name)?;
        let dir = self.asset_dir(kind, save)?;
        let src = checked(&dir, name)?;
        required(&src)?;
        let target = match (enabled, name.strip_suffix(DISABLED)) {
            (true, Some(base)) => sanitize_single_filename(base)?,
            (false, None) => format!("{name}{DISABLED}"),
            _ => return Ok(name.into()),
        };
        let dest = checked(&dir, &target)?;
        vacant(&dest)?;
        fs::rename(src, dest)?;
        Ok(target)
    }

    pub fn delete_asset(&self, kind: Kind, name: &str, save: Option<&str>) -> AppResult<()> {
        sanitize_single_filename(name)?;
        let path = checked(&self.asset_dir(kind, save)?, name)?;
        let dir = required(&path)?.is_dir();
        if kind == Kind::Screenshots && (dir || !matches_ext(&path, IMAGES)) {
            return Err(invalid("只能删除截图文件"));
        }
        if dir {
            walk(&path, |_, _| Ok(()))?;
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn import(
        &self,
        kind: Kind,
        sources: &[PathBuf],
        save: Option<&str>,
    ) -> AppResult<Vec<String>> {
        if kind == Kind::Screenshots {
            return Err(invalid("不支持导入截图"));
        }
        let dir = self.asset_dir(kind, save)?;
        let mut names = Vec::new();
        for src in sources {
            if !src.is_absolute()
                || src.components().any(|c| matches!(c, Component::ParentDir))
                || !required(src)?.is_file()
            {
                return Err(invalid("导入源必须是本地文件绝对路径"));
            }
            let name = name_of(src)?;
            for parent in src.ancestors().skip(1) {
                #[cfg(target_os = "macos")]
                if matches!(
                    parent.to_str(),
                    Some("/var") | Some("/tmp") | Some("/etc")
                ) {
                    continue;
                }
                required(parent)?;
            }
            let dest = checked(&dir, &name)?;
            fs::create_dir_all(&dir)?;
            atomic_write(&dest, false, |out| {
                io::copy(&mut File::open(src)?, out)?;
                Ok(())
            })?;
            names.push(name);
        }
        Ok(names)
    }

    pub fn screenshots(&self) -> AppResult<Listing<FileInfo>> {
        let mut items = Vec::new();
        for path in children(&self.asset_dir(Kind::Screenshots, None)?)? {
            if matches_ext(&path, IMAGES) && required(&path)?.is_file() {
                items.push(file_info(path)?)
            }
        }
        items.sort_by_key(|f| std::cmp::Reverse(f.modified_at));
        Ok(self.listing(items))
    }

    pub fn configs(&self) -> AppResult<Listing<ConfigEntry>> {
        fn tree(base: &Path, dir: &Path, depth: usize) -> AppResult<Vec<ConfigEntry>> {
            if depth > 64 {
                return Err(invalid("配置目录层级过深"));
            }
            let mut items = Vec::new();
            for path in children(dir)? {
                let meta = required(&path)?;
                let (children, size) = if meta.is_dir() {
                    let nested = tree(base, &path, depth + 1)?;
                    if nested.is_empty() {
                        continue;
                    }
                    let size = nested.iter().map(|entry| entry.size).sum();
                    (nested, size)
                } else if matches_ext(&path, CONFIG_EXT) {
                    (Vec::new(), meta.len())
                } else {
                    continue;
                };
                items.push(ConfigEntry {
                    rel_path: relative(base, &path)?,
                    is_dir: meta.is_dir(),
                    children,
                    size,
                    modified_at: meta.modified()?.into(),
                });
            }
            Ok(items)
        }
        let dir = checked(&self.game_dir, "config")?;
        Ok(self.listing(tree(&dir, &dir, 0)?))
    }

    fn config(&self, rel: &str) -> AppResult<PathBuf> {
        let path = checked(&checked(&self.game_dir, "config")?, rel)?;
        if !matches_ext(&path, CONFIG_EXT) {
            return Err(invalid("不支持的配置文件扩展名"));
        }
        Ok(path)
    }

    pub fn read_config(&self, rel: &str) -> AppResult<String> {
        let path = self.config(rel)?;
        let meta = required(&path)?;
        if !meta.is_file() || meta.len() > CONFIG_LIMIT {
            return Err(invalid("配置必须是 2 MiB 以内的文本文件"));
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(CONFIG_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > CONFIG_LIMIT {
            return Err(invalid("配置文件超过 2 MiB"));
        }
        String::from_utf8(bytes).map_err(|_| invalid("配置文件不是 UTF-8 文本"))
    }

    pub fn save_config(&self, rel: &str, content: &str) -> AppResult<()> {
        if content.len() as u64 > CONFIG_LIMIT {
            return Err(invalid("配置文件超过 2 MiB"));
        }
        let path = self.config(rel)?;
        let original = self.read_config(rel)?;
        let backup = checked(&self.game_dir, &format!("config/{rel}.bak"))?;
        atomic_write(&backup, true, |file| {
            Ok(file.write_all(original.as_bytes())?)
        })?;
        atomic_write(&path, true, |file| Ok(file.write_all(content.as_bytes())?))
    }

    fn backups(&self) -> AppResult<Vec<(String, FileInfo)>> {
        let mut backups = Vec::new();
        for path in children(&checked(&self.version_dir, BACKUPS)?)? {
            let name = name_of(&path)?;
            if let Some(world) = backup_owner(&name) {
                if required(&path)?.is_file() {
                    backups.push((world.to_owned(), file_info(path)?));
                }
            }
        }
        Ok(backups)
    }

    pub fn list_backups(&self, name: &str) -> AppResult<Listing<FileInfo>> {
        sanitize_single_filename(name)?;
        let mut files: Vec<_> = self
            .backups()?
            .into_iter()
            .filter_map(|(owner, file)| (owner == name).then_some(file))
            .collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.modified_at));
        Ok(self.listing(files))
    }

    pub fn worlds(&self) -> AppResult<Listing<World>> {
        let mut counts = HashMap::new();
        for (name, _) in self.backups()? {
            *counts.entry(name).or_insert(0) += 1;
        }
        let mut items = Vec::new();
        for path in children(&checked(&self.game_dir, "saves")?)? {
            if !required(&path)?.is_dir() {
                continue;
            }
            let save_name = name_of(&path)?;
            let (size, modified_at) = stats(&path)?;
            items.push(World {
                backup_count: counts.remove(&save_name).unwrap_or(0),
                has_level_dat: checked(&path, "level.dat")?.is_file(),
                save_name,
                size,
                modified_at,
            });
        }
        Ok(self.listing(items))
    }

    pub fn backup(&self, name: &str) -> AppResult<FileInfo> {
        let world = self.world(name)?;
        required(&world)?;
        let dir = checked(&self.version_dir, BACKUPS)?;
        fs::create_dir_all(&dir)?;
        let target = checked(
            &dir,
            &format!(
                "{name}-{}.zip",
                Utc::now()
                    .timestamp_nanos_opt()
                    .ok_or_else(|| invalid("时间超出范围"))?
            ),
        )?;
        atomic_write(&target, false, |file| {
            let mut zip = ZipWriter::new(file);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            // Never delete after producing an archive that exceeds our restore limits.
            let mut remaining = MAX_WORLD_BYTES;
            let mut count = 0;
            walk(&world, |path, meta| {
                count += 1;
                if count > MAX_WORLD_ENTRIES || (meta.is_file() && meta.len() > remaining) {
                    return Err(invalid("存档超出可还原的大小或条目数限制"));
                }
                let rel = relative(&world, path)?;
                if meta.is_dir() {
                    zip.add_directory(format!("{rel}/"), options)?;
                } else {
                    remaining -= meta.len();
                    zip.start_file(rel, options.large_file(meta.len() >= u32::MAX as u64))?;
                    if io::copy(&mut File::open(path)?, &mut zip)? != meta.len() {
                        return Err(invalid("备份过程中存档发生变化"));
                    }
                }
                Ok(())
            })?;
            zip.finish()?;
            Ok(())
        })?;
        file_info(target)
    }

    pub fn delete_world(
        &self,
        name: &str,
        backup_first: bool,
        ensure_stopped: impl Fn() -> AppResult<()>,
    ) -> AppResult<DeletedWorld> {
        ensure_stopped()?;
        let world = self.world(name)?;
        required(&world)?;
        let backup = if backup_first {
            Some(self.backup(name)?)
        } else {
            None
        };
        walk(&world, |_, _| Ok(()))?;
        ensure_stopped()?;
        fs::remove_dir_all(&world)?;
        Ok(DeletedWorld {
            save_name: name.into(),
            deleted: true,
            backup,
        })
    }

    pub fn restore(
        &self,
        name: &str,
        backup: &str,
        ensure_stopped: impl Fn() -> AppResult<()>,
    ) -> AppResult<()> {
        ensure_stopped()?;
        let world = self.world(name)?;
        sanitize_single_filename(backup)?;
        if backup_owner(backup) != Some(name) {
            return Err(invalid("备份文件与存档不匹配"));
        }
        let src = checked(&self.version_dir, &format!("{BACKUPS}/{backup}"))?;
        if !required(&src)?.is_file() {
            return Err(invalid("备份不是文件"));
        }
        let saves = checked(&self.game_dir, "saves")?;
        fs::create_dir_all(&saves)?;
        let stage = saves.join(format!(".restore-{}", Uuid::new_v4()));
        fs::create_dir(&stage)?;
        let result = (|| {
            extract(&src, &stage)?;
            if inspect(&world)?.is_some() {
                walk(&world, |_, _| Ok(()))?;
                if world.join("level.dat").is_file() && !stage.join("level.dat").is_file() {
                    return Err(invalid("备份缺少 level.dat，拒绝覆盖当前存档"));
                }
            }
            ensure_stopped()?;
            replace_world(&world, &stage)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(stage);
        }
        result
    }
}

fn backup_owner(name: &str) -> Option<&str> {
    let (world, stamp) = name.strip_suffix(".zip")?.rsplit_once('-')?;
    (!stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit())).then_some(world)
}

fn extract(src: &Path, stage: &Path) -> AppResult<()> {
    let mut zip = ZipArchive::new(File::open(src)?)?;
    // Bound both declared and actual decompressed sizes. Never restore links,
    // permissions, absolute paths or parent components from an archive.
    let mut remaining = MAX_WORLD_BYTES;
    if zip.len() > MAX_WORLD_ENTRIES {
        return Err(invalid("备份条目过多"));
    }
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.is_symlink() || entry.enclosed_name().is_none() || entry.size() > remaining {
            return Err(invalid("备份包含非法条目或解压大小超过 256 GiB"));
        }
        let name = entry.name()?;
        let rel = name.strip_suffix('/').unwrap_or(&name);
        let dest = checked(stage, rel)?;
        if entry.is_dir() {
            fs::create_dir_all(dest)?;
        } else {
            fs::create_dir_all(dest.parent().ok_or_else(|| invalid("无效备份路径"))?)?;
            let mut out = File::create_new(&dest)?;
            let size = entry.size();
            let written = io::copy(&mut entry.by_ref().take(size + 1), &mut out)?;
            if written != size {
                return Err(invalid("备份条目长度不匹配"));
            }
            remaining -= written;
        }
    }
    Ok(())
}

// Stage and previous are siblings of the world so each rename stays on one volume.
fn replace_world(world: &Path, stage: &Path) -> AppResult<()> {
    if inspect(world)?.is_none() {
        return Ok(fs::rename(stage, world)?);
    }
    let previous = world.with_file_name(format!(".previous-{}", Uuid::new_v4()));
    vacant(&previous)?;
    fs::rename(world, &previous)?;
    if let Err(err) = fs::rename(stage, world) {
        fs::rename(&previous, world).map_err(|rollback| {
            AppError::Other(format!(
                "还原失败: {err}，回滚失败: {rollback}，原存档保留在 {}",
                previous.display()
            ))
        })?;
        return Err(AppError::Other(format!("还原失败，已回滚: {err}")));
    }
    fs::remove_dir_all(&previous).map_err(|err| {
        AppError::Other(format!(
            "已还原，但未能清理旧存档 {}: {err}",
            previous.display()
        ))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn rejects_traversal_and_unsafe_names() {
        let root = tempdir().unwrap();
        let instance = Instance::open(root.path()).unwrap();
        for name in ["..", "../outside", "a/b", r"a\b", "NUL", "D:ads", "a."] {
            assert!(instance
                .delete_asset(Kind::Shaderpacks, name, None)
                .is_err());
            assert!(instance.list_backups(name).is_err());
            assert!(instance.list_assets(Kind::Datapacks, Some(name)).is_err());
        }
        assert!(Instance::open(&root.path().join("..")).is_err());
    }

    #[test]
    fn rechecks_before_commit_when_game_starts_during_io() -> AppResult<()> {
        let root = tempdir()?;
        let game = Instance::open(root.path())?;
        let world = root.path().join("saves/W");
        fs::create_dir_all(&world)?;
        fs::write(world.join("level.dat"), "backup")?;
        let backup = game.backup("W")?;
        fs::write(world.join("level.dat"), "current")?;
        let checked = std::cell::Cell::new(false);
        let guard = || {
            if checked.replace(true) {
                Err(invalid("running"))
            } else {
                Ok(())
            }
        };
        assert!(game.restore("W", &backup.file_name, guard).is_err());
        checked.set(false);
        assert!(game.delete_world("W", true, guard).is_err());
        assert_eq!(fs::read(world.join("level.dat"))?, b"current");
        assert_eq!(fs::read_dir(world.parent().unwrap())?.count(), 1);
        Ok(())
    }

    #[test]
    fn packs_toggle_and_conflicts_preserve_both_files() -> AppResult<()> {
        let root = tempdir()?;
        let game = Instance::open(root.path())?;
        let packs = root.path().join("shaderpacks");
        fs::create_dir_all(packs.join("folder/sub"))?;
        fs::write(packs.join("folder/sub/data"), b"1234")?;
        fs::write(packs.join("a.zip"), b"zip")?;
        let kind = Kind::Shaderpacks;
        game.toggle(kind, "a.zip", false, None)?;
        let items = game.list_assets(kind, None)?.items;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].file_name, "a.zip.disabled");
        assert!(!items[0].enabled && !items[0].is_dir);
        assert!(items[1].is_dir && items[1].enabled);
        assert_eq!(items[1].size, 4);
        fs::write(packs.join("a.zip"), "new")?;
        assert!(game.toggle(kind, "a.zip.disabled", true, None).is_err());
        assert_eq!(fs::read(packs.join("a.zip"))?, b"new");
        game.delete_asset(kind, "a.zip", None)?;
        game.toggle(kind, "a.zip.disabled", true, None)?;
        assert_eq!(fs::read(packs.join("a.zip"))?, b"zip");
        game.delete_asset(kind, "folder", None)?;
        assert!(!packs.join("folder").exists());
        Ok(())
    }

    #[test]
    fn imports_are_scoped_to_the_selected_world() -> AppResult<()> {
        let root = tempdir()?;
        let game = Instance::open(root.path())?;
        fs::create_dir_all(root.path().join("saves/W"))?;
        let src = root.path().join("source.zip");
        fs::write(&src, b"content")?;
        let paths = [src];
        let kind = Kind::Datapacks;
        game.import(kind, &paths, Some("W"))?;
        assert!(game.import(kind, &paths, Some("W")).is_err());
        assert!(game.import(kind, &paths, Some("missing")).is_err());
        assert!(game.list_assets(kind, None)?.items.is_empty());
        assert_eq!(game.list_assets(kind, Some("W"))?.items[0].size, 7);
        game.import(Kind::Resourcepacks, &paths, None)?;
        assert!(root.path().join("resourcepacks/source.zip").is_file());
        Ok(())
    }

    #[test]
    fn shared_and_isolated_versions_use_launcher_paths() -> AppResult<()> {
        let root = tempdir()?;
        let version = root.path().join("versions/V");
        fs::create_dir_all(&version)?;
        fs::create_dir(root.path().join("screenshots"))?;
        fs::write(root.path().join("screenshots/test.PNG"), "abc")?;
        fs::write(root.path().join("screenshots/ignore.txt"), "abc")?;
        let game = Instance::open(&version)?;
        let shots = game.screenshots()?;
        assert!(!shots.is_isolated && shots.warning.is_some());
        assert_eq!(shots.items.len(), 1);
        assert!(shots.items[0].path.is_absolute());
        assert_eq!(shots.items[0].size, 3);
        assert!(game
            .delete_asset(Kind::Screenshots, "ignore.txt", None)
            .is_err());
        game.delete_asset(Kind::Screenshots, "test.PNG", None)?;
        assert!(game.screenshots()?.items.is_empty());
        fs::create_dir(version.join("mods"))?;
        let isolated = Instance::open(&version)?.screenshots()?;
        assert!(isolated.is_isolated && isolated.warning.is_none());
        Ok(())
    }

    #[test]
    fn config_limits_paths_and_rotates_backup() -> AppResult<()> {
        let root = tempdir()?;
        let game = Instance::open(root.path())?;
        let config = root.path().join("config");
        fs::create_dir_all(config.join("nested"))?;
        let rel = "nested/mod.toml";
        fs::write(config.join(rel), "old")?;
        fs::write(config.join("skip.exe"), "binary")?;
        game.save_config(rel, "中文")?;
        assert_eq!(
            fs::read_to_string(config.join("nested/mod.toml.bak"))?,
            "old"
        );
        assert_eq!(game.read_config(rel)?, "中文");
        game.save_config(rel, "second")?;
        assert_eq!(
            fs::read_to_string(config.join("nested/mod.toml.bak"))?,
            "中文"
        );
        let files = game.configs()?.items;
        assert_eq!(files.len(), 1);
        let tree = serde_json::to_value(files)?;
        assert_eq!(tree[0]["relPath"], "nested");
        assert_eq!(tree[0]["children"][0]["relPath"], rel);
        assert_eq!(tree[0]["children"].as_array().unwrap().len(), 1);
        for bad in [
            "../other.txt",
            "nested/../other.txt",
            "skip.exe",
            "nested/mod.toml.bak",
            r"..\a.txt",
        ] {
            assert!(game.read_config(bad).is_err());
            assert!(game.save_config(bad, "test").is_err());
        }
        fs::write(config.join(rel), [0xff])?;
        assert!(game.read_config(rel).is_err());
        let big = "x".repeat(2 * 1024 * 1024 + 1);
        fs::write(config.join(rel), &big)?;
        assert!(game.read_config(rel).is_err());
        assert!(game.save_config("new.json", &big).is_err());
        Ok(())
    }

    #[test]
    fn world_round_trip_backup_counts_and_safe_delete() -> AppResult<()> {
        let root = tempdir()?;
        let version = root.path().join("versions/V");
        fs::create_dir_all(&version)?;
        let game = Instance::open(&version)?;
        let world = root.path().join("saves/W-1");
        fs::create_dir_all(world.join("region/empty"))?;
        fs::write(world.join("level.dat"), "old")?;
        fs::write(world.join("region/test.mca"), "123")?;
        let backup = game.backup("W-1")?;
        assert!(version
            .join("craftshelf_backups/saves")
            .join(&backup.file_name)
            .is_file());
        assert!(game.list_backups("W")?.items.is_empty());
        let saves = game.worlds()?.items;
        assert_eq!(saves[0].size, 6);
        assert!(saves[0].has_level_dat);
        assert_eq!(saves[0].backup_count, 1);
        fs::write(world.join("level.dat"), "new")?;
        fs::write(world.join("extra"), "extra")?;
        assert!(game.restore("W", &backup.file_name, || Ok(())).is_err());
        game.restore("W-1", &backup.file_name, || Ok(()))?;
        assert_eq!(fs::read(world.join("level.dat"))?, b"old");
        assert!(world.join("region/empty").is_dir());
        assert!(!world.join("extra").exists());
        let result = game.delete_world("W-1", true, || Ok(()))?;
        assert!(result.backup.is_some() && !world.exists());
        assert_eq!(game.list_backups("W-1")?.items.len(), 2);
        game.restore("W-1", &backup.file_name, || Ok(()))?;
        assert_eq!(fs::read(world.join("region/test.mca"))?, b"123");
        Ok(())
    }

    #[test]
    fn invalid_zip_and_failed_swap_leave_current_save_intact() -> AppResult<()> {
        let root = tempdir()?;
        let game = Instance::open(root.path())?;
        let world = root.path().join("saves/W");
        fs::create_dir_all(&world)?;
        fs::write(world.join("level.dat"), "current")?;
        let backup = game.backup("W")?;
        for name in ["../escape", r"..\escape", "/absolute", "C:/drive"] {
            let mut zip = ZipWriter::new(File::create(&backup.path)?);
            zip.start_file("level.dat", SimpleFileOptions::default())?;
            zip.write_all(b"new")?;
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(b"evil")?;
            zip.finish()?;
            assert!(game.restore("W", &backup.file_name, || Ok(())).is_err());
            assert!(!world.parent().unwrap().join("escape").exists());
        }
        let mut zip = ZipWriter::new(File::create(&backup.path)?);
        zip.add_symlink("level.dat", "../outside", SimpleFileOptions::default())?;
        zip.finish()?;
        assert!(game.restore("W", &backup.file_name, || Ok(())).is_err());
        assert!(replace_world(&world, &root.path().join("missing")).is_err());
        assert_eq!(fs::read(world.join("level.dat"))?, b"current");
        assert_eq!(fs::read_dir(world.parent().unwrap())?.count(), 1);
        Ok(())
    }

    #[test]
    fn links_in_managed_trees_are_rejected() -> AppResult<()> {
        let root = tempdir()?;
        let outside = tempdir()?;
        let game = Instance::open(root.path())?;
        let world = root.path().join("saves/W");
        fs::create_dir_all(&world)?;
        fs::write(outside.path().join("file.txt"), "original")?;
        #[cfg(unix)]
        use std::os::unix::fs::symlink as link;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir as link;
        #[cfg(windows)]
        if let Err(e) = link(outside.path(), root.path().join("config")) {
            if e.raw_os_error() == Some(1314) {
                return Ok(());
            }
            return Err(e.into());
        }
        #[cfg(unix)]
        link(outside.path(), root.path().join("config"))?;
        link(outside.path(), world.join("link"))?;
        let linked_source = world.join("link/file.txt");
        assert!(game
            .import(Kind::Resourcepacks, &[linked_source], None)
            .is_err());
        assert!(game.read_config("file.txt").is_err());
        assert!(game.save_config("file.txt", "changed").is_err());
        assert!(game.backup("W").is_err());
        assert!(game.list_backups("W")?.items.is_empty());
        assert!(game.delete_world("W", false, || Ok(())).is_err());
        assert_eq!(fs::read(outside.path().join("file.txt"))?, b"original");
        Ok(())
    }
}
