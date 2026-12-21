//! Managed paths are relative to a verified instance or independent backup vault.
use crate::core::fs_safety::{safe_join, sanitize_single_filename};
use crate::core::storage::{normalize_path_for_compare, CasStorage};
use crate::db::Database;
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
const VAULT_SETTING: &str = "world_backup_vault_dir";
const WORLD_BACKUP: &str = "world_save_backup";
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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldVaultConfig {
    pub vault_dir: String,
    pub is_custom: bool,
    pub backup_count: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultWorldBackup {
    pub file_name: String,
    pub world_name: String,
    pub source_version_id: Option<String>,
    pub backup_kind: String,
    pub size: u64,
    pub created_at: String,
    pub notes: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreserveSavesReport {
    pub vault_dir: String,
    pub worlds_backed_up: usize,
    pub existing_backups_copied: usize,
    pub saved_files: Vec<String>,
}

// The archive name and size always come from disk, never from the sidecar.
#[derive(Serialize, Deserialize)]
struct WorldBackupMeta {
    world_name: String,
    source_version_id: Option<String>,
    backup_kind: String,
    created_at: DateTime<Utc>,
    notes: Option<String>,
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
                if matches!(parent.to_str(), Some("/var") | Some("/tmp") | Some("/etc")) {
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
        atomic_write(&target, false, |file| write_world_zip(&world, file))?;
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
        self.restore_from(&world, &src, ensure_stopped)
    }

    fn restore_from(
        &self,
        world: &Path,
        src: &Path,
        ensure_stopped: impl Fn() -> AppResult<()>,
    ) -> AppResult<()> {
        let saves = checked(&self.game_dir, "saves")?;
        fs::create_dir_all(&saves)?;
        let stage = saves.join(format!(".restore-{}", Uuid::new_v4()));
        fs::create_dir(&stage)?;
        let result = (|| {
            read_world_zip(File::open(src)?, Some(&stage))?;
            if inspect(world)?.is_some() {
                walk(world, |_, _| Ok(()))?;
                if world.join("level.dat").is_file() && !stage.join("level.dat").is_file() {
                    return Err(invalid("备份缺少 level.dat，拒绝覆盖当前存档"));
                }
            }
            ensure_stopped()?;
            replace_world(world, &stage)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(stage);
        }
        result
    }
}

fn write_world_zip(world: &Path, file: &mut File) -> AppResult<()> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    // Never delete after producing an archive that exceeds our restore limits.
    let mut remaining = MAX_WORLD_BYTES;
    let mut count = 0;
    walk(world, |path, meta| {
        count += 1;
        if count > MAX_WORLD_ENTRIES || (meta.is_file() && meta.len() > remaining) {
            return Err(invalid("存档超出可还原的大小或条目数限制"));
        }
        let rel = relative(world, path)?;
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
}

fn backup_owner(name: &str) -> Option<&str> {
    let (world, stamp) = name.strip_suffix(".zip")?.rsplit_once('-')?;
    (!stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit())).then_some(world)
}

// Without a stage, verify paths, lengths and CRCs without writing a second copy.
fn read_world_zip(file: impl Read + io::Seek, stage: Option<&Path>) -> AppResult<()> {
    let mut zip = ZipArchive::new(file)?;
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
        let mut out = if let Some(stage) = stage {
            let dest = checked(stage, rel)?;
            if entry.is_dir() {
                fs::create_dir_all(dest)?;
                continue;
            }
            fs::create_dir_all(dest.parent().ok_or_else(|| invalid("无效备份路径"))?)?;
            Some(File::create_new(dest)?)
        } else {
            for segment in rel.split(['/', '\\']) {
                sanitize_single_filename(segment)?;
            }
            None
        };
        let size = entry.size();
        let mut input = entry.by_ref().take(size + 1);
        let written = match &mut out {
            Some(file) => io::copy(&mut input, file)?,
            None => io::copy(&mut input, &mut io::sink())?,
        };
        if written != size {
            return Err(invalid("备份条目长度不匹配"));
        }
        remaining -= written;
    }
    Ok(())
}

fn validate_vault_path(dir: &Path) -> AppResult<()> {
    if !dir.is_absolute() || dir.parent().is_none() {
        return Err(invalid("存档备份库必须是绝对目录路径，且不能是磁盘根目录"));
    }
    for part in dir.components() {
        match part {
            Component::ParentDir => return Err(invalid("存档备份库路径不能包含 ..")),
            Component::Normal(s) => {
                sanitize_single_filename(s.to_str().ok_or_else(|| invalid("无效备份库路径"))?)?;
            }
            #[cfg(windows)]
            Component::Prefix(prefix)
                if matches!(
                    prefix.kind(),
                    std::path::Prefix::DeviceNS(_) | std::path::Prefix::Verbatim(_)
                ) =>
            {
                return Err(invalid("不能使用设备路径作为存档备份库"));
            }
            _ => {}
        }
    }
    // Check parents first, even when the chosen directory doesn't exist yet.
    for parent in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if inspect(parent)?.is_some_and(|m| !m.is_dir()) {
            return Err(invalid("存档备份库路径不是目录"));
        }
    }
    Ok(())
}

fn ensure_external(vault: &Path, protected: &Path) -> AppResult<()> {
    if normalize_path_for_compare(vault).starts_with(normalize_path_for_compare(protected)) {
        return Err(invalid("存档备份库不能位于游戏版本或存档目录内"));
    }
    Ok(())
}

fn vault_location(
    db: &Database,
    storage: &CasStorage,
    custom: Option<&str>,
) -> AppResult<(PathBuf, bool)> {
    let custom = custom.filter(|s| !s.trim().is_empty());
    let dir = custom
        .map(PathBuf::from)
        .unwrap_or_else(|| storage.data_dir().join("world_backups"));
    validate_vault_path(&dir)?;
    for root in db.list_saved_game_roots()? {
        let root = Path::new(&root.path);
        ensure_external(&dir, &root.join("versions"))?;
        ensure_external(&dir, &root.join("saves"))?;
    }
    Ok((dir, custom.is_some()))
}

pub fn resolve_world_backup_vault_dir(
    db: &Database,
    storage: &CasStorage,
) -> AppResult<(PathBuf, bool)> {
    vault_location(db, storage, db.get_setting(VAULT_SETTING)?.as_deref())
}

fn vault_config(dir: &Path, is_custom: bool) -> AppResult<WorldVaultConfig> {
    let backups = list_vault_world_backups(dir)?;
    Ok(WorldVaultConfig {
        vault_dir: dir.display().to_string(),
        is_custom,
        backup_count: backups.len(),
        total_bytes: backups.iter().map(|b| b.size).sum(),
    })
}

pub fn get_world_backup_vault_config(
    db: &Database,
    storage: &CasStorage,
) -> AppResult<WorldVaultConfig> {
    let (dir, custom) = resolve_world_backup_vault_dir(db, storage)?;
    vault_config(&dir, custom)
}

pub fn set_world_backup_vault_dir(
    db: &Database,
    storage: &CasStorage,
    custom_dir: Option<String>,
) -> AppResult<WorldVaultConfig> {
    let (dir, custom) = vault_location(db, storage, custom_dir.as_deref())?;
    fs::create_dir_all(&dir)?;
    let config = vault_config(&dir, custom)?;
    db.set_setting(VAULT_SETTING, custom.then_some(config.vault_dir.as_str()))?;
    Ok(config)
}

fn sidecar(archive: &Path) -> PathBuf {
    let mut path = archive.as_os_str().to_owned();
    path.push(".meta.json");
    path.into()
}

fn vault_archive(vault: &Path, name: &str) -> AppResult<PathBuf> {
    validate_vault_path(vault)?;
    sanitize_single_filename(name)?;
    let archive = checked(vault, name)?;
    if !matches_ext(&archive, &["zip"]) || !required(&archive)?.is_file() {
        return Err(invalid("存档备份必须是 ZIP 文件"));
    }
    Ok(archive)
}

fn inferred_world(name: &str) -> &str {
    backup_owner(name).unwrap_or_else(|| name.rsplit_once('.').map_or(name, |(stem, _)| stem))
}

impl WorldBackupMeta {
    fn into_backup(self, file: FileInfo) -> VaultWorldBackup {
        VaultWorldBackup {
            file_name: file.file_name,
            world_name: self.world_name,
            source_version_id: self.source_version_id,
            backup_kind: self.backup_kind,
            size: file.size,
            created_at: self
                .created_at
                .to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
            notes: self.notes,
        }
    }
}

fn vault_entry(archive: PathBuf, allow_other_kind: bool) -> AppResult<Option<VaultWorldBackup>> {
    let path = sidecar(&archive);
    let file = file_info(archive)?;
    let meta = if let Some(info) = inspect(&path)? {
        if !info.is_file() || info.len() > CONFIG_LIMIT {
            return Err(invalid("存档备份元数据文件无效"));
        }
        let meta: WorldBackupMeta = serde_json::from_reader(File::open(path)?.take(CONFIG_LIMIT))?;
        if meta.backup_kind != WORLD_BACKUP {
            if allow_other_kind {
                return Ok(None);
            }
            return Err(invalid("不是世界存档备份"));
        }
        meta
    } else {
        WorldBackupMeta {
            world_name: inferred_world(&file.file_name).to_owned(),
            source_version_id: None,
            backup_kind: WORLD_BACKUP.into(),
            created_at: file.modified_at,
            notes: None,
        }
    };
    Ok(Some(meta.into_backup(file)))
}

pub fn list_vault_world_backups(vault_dir: &Path) -> AppResult<Vec<VaultWorldBackup>> {
    validate_vault_path(vault_dir)?;
    let mut backups = Vec::new();
    if inspect(vault_dir)?.is_some() {
        for entry in fs::read_dir(vault_dir)? {
            let path = entry?.path();
            if matches_ext(&path, &["zip"]) && required(&path)?.is_file() {
                if let Some(backup) = vault_entry(path, true)? {
                    backups.push(backup);
                }
            }
        }
    }
    backups.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    Ok(backups)
}

fn store_archive(
    vault: &Path,
    preferred: &str,
    meta: WorldBackupMeta,
    write: impl FnOnce(&mut File) -> AppResult<()>,
) -> AppResult<VaultWorldBackup> {
    fs::create_dir_all(vault)?;
    let mut dest = checked(vault, preferred)?;
    if inspect(&dest)?.is_some() || inspect(&sidecar(&dest))?.is_some() {
        dest = vault.join(format!("{}.zip", Uuid::new_v4()));
    }
    let path = sidecar(&dest);
    let bytes = serde_json::to_vec(&meta)?;
    if bytes.len() as u64 > CONFIG_LIMIT {
        return Err(invalid("存档备份元数据超过 2 MiB"));
    }
    // Publish the ZIP last. No unverified archive can appear in a listing.
    atomic_write(&path, false, |file| Ok(file.write_all(&bytes)?))?;
    let result = atomic_write(&dest, false, |file| {
        write(file)?;
        io::Seek::rewind(file)?;
        read_world_zip(file, None)
    });
    if let Err(error) = result {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(meta.into_backup(file_info(dest)?))
}

pub fn backup_world_to_vault(
    instance: &Instance,
    vault_dir: &Path,
    world_folder: &str,
    source_version_id: Option<&str>,
    notes: Option<&str>,
) -> AppResult<VaultWorldBackup> {
    validate_vault_path(vault_dir)?;
    ensure_external(vault_dir, &instance.root.join("versions"))?;
    ensure_external(vault_dir, &instance.game_dir.join("saves"))?;
    let world = instance.world(world_folder)?;
    required(&world)?;
    let now = Utc::now();
    let stamp = now
        .timestamp_nanos_opt()
        .ok_or_else(|| invalid("时间超出范围"))?;
    let meta = WorldBackupMeta {
        world_name: world_folder.into(),
        source_version_id: source_version_id.map(str::to_owned),
        backup_kind: WORLD_BACKUP.into(),
        created_at: now,
        notes: notes.map(str::to_owned),
    };
    store_archive(
        vault_dir,
        &format!("{world_folder}-{stamp}.zip"),
        meta,
        |file| write_world_zip(&world, file),
    )
}

pub fn restore_vault_world_backup(
    instance: &Instance,
    vault_dir: &Path,
    backup_file_name: &str,
    target_world_name: Option<&str>,
) -> AppResult<World> {
    restore_vault_world_backup_guarded(
        instance,
        vault_dir,
        backup_file_name,
        target_world_name,
        || Ok(()),
    )
}

pub(crate) fn restore_vault_world_backup_guarded(
    instance: &Instance,
    vault_dir: &Path,
    backup_file_name: &str,
    target_world_name: Option<&str>,
    ensure_stopped: impl Fn() -> AppResult<()>,
) -> AppResult<World> {
    ensure_stopped()?;
    let archive = vault_archive(vault_dir, backup_file_name)?;
    let backup = vault_entry(archive.clone(), false)?.ok_or_else(|| invalid("不是世界存档备份"))?;
    let name = target_world_name.unwrap_or(&backup.world_name);
    let world = instance.world(name)?;
    ensure_external(vault_dir, &world)?;
    let backup_count = instance.list_backups(name)?.items.len();
    instance.restore_from(&world, &archive, ensure_stopped)?;
    let (size, modified_at) = stats(&world)?;
    Ok(World {
        save_name: name.to_owned(),
        has_level_dat: world.join("level.dat").is_file(),
        size,
        modified_at,
        backup_count,
    })
}

pub fn delete_vault_world_backup(vault_dir: &Path, backup_file_name: &str) -> AppResult<()> {
    let archive = vault_archive(vault_dir, backup_file_name)?;
    let path = sidecar(&archive);
    let metadata = inspect(&path)?;
    if metadata.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(invalid("存档备份元数据不是文件"));
    }
    fs::remove_file(archive)?;
    if metadata.is_some() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn preserve_version_saves_to_vault(
    instance_dir: &Path,
    version_id: &str,
    vault_dir: &Path,
) -> AppResult<PreserveSavesReport> {
    validate_vault_path(vault_dir)?;
    ensure_external(vault_dir, instance_dir)?;
    let instance = Instance::open(instance_dir)?;
    let mut report = PreserveSavesReport {
        vault_dir: vault_dir.display().to_string(),
        worlds_backed_up: 0,
        existing_backups_copied: 0,
        saved_files: Vec::new(),
    };
    // Shared root saves survive version deletion. Only enumerate the directory being removed.
    for path in children(&checked(&instance.version_dir, "saves")?)? {
        if required(&path)?.is_dir() {
            let backup = backup_world_to_vault(
                &instance,
                vault_dir,
                &name_of(&path)?,
                Some(version_id),
                None,
            )?;
            report.saved_files.push(backup.file_name);
            report.worlds_backed_up += 1;
        }
    }
    for path in children(&checked(&instance.version_dir, BACKUPS)?)? {
        if matches_ext(&path, &["zip"]) && required(&path)?.is_file() {
            let file = file_info(path)?;
            let meta = WorldBackupMeta {
                world_name: inferred_world(&file.file_name).into(),
                source_version_id: Some(version_id.into()),
                backup_kind: WORLD_BACKUP.into(),
                created_at: file.modified_at,
                notes: None,
            };
            let backup = store_archive(vault_dir, &file.file_name, meta, |out| {
                if io::copy(&mut File::open(&file.path)?, out)? != file.size {
                    return Err(invalid("复制过程中备份发生变化"));
                }
                Ok(())
            })?;
            report.saved_files.push(backup.file_name);
            report.existing_backups_copied += 1;
        }
    }
    Ok(report)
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
    fn vault_survives_version_deletion_and_restores_every_file() -> AppResult<()> {
        let root = tempdir()?;
        let vault = root.path().join("vault");
        let old = root.path().join("versions/Old");
        let world = old.join("saves/世界-1");
        fs::create_dir_all(world.join("region/empty"))?;
        fs::create_dir_all(world.join("playerdata"))?;
        let files = [
            ("level.dat", b"level".as_slice()),
            ("region/r.0.0.mca", &[0, 255, 42]),
            ("playerdata/user.dat", b""),
        ];
        for (name, data) in files {
            fs::write(world.join(name), data)?;
        }
        let backup = backup_world_to_vault(
            &Instance::open(&old)?,
            &vault,
            "世界-1",
            Some("Old"),
            Some("before update"),
        )?;
        let listed = list_vault_world_backups(&vault)?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].file_name, backup.file_name);
        assert_eq!(listed[0].world_name, "世界-1");
        assert_eq!(listed[0].source_version_id.as_deref(), Some("Old"));
        assert_eq!(listed[0].notes.as_deref(), Some("before update"));
        assert_eq!(listed[0].backup_kind, "world_save_backup");
        assert_eq!(listed[0].created_at, backup.created_at);
        let archive = vault.join(&backup.file_name);
        assert_eq!(listed[0].size, fs::metadata(&archive)?.len());
        assert!(sidecar(&archive).is_file());
        fs::remove_dir_all(old)?;

        let new = root.path().join("versions/New");
        fs::create_dir_all(new.join("saves"))?;
        let instance = Instance::open(&new)?;
        let restored = restore_vault_world_backup(&instance, &vault, &backup.file_name, None)?;
        assert!(restored.has_level_dat);
        assert_eq!(restored.size, 8);
        assert_eq!(restored.save_name, "世界-1");
        let destination = new.join("saves/世界-1");
        for (name, data) in files {
            assert_eq!(fs::read(destination.join(name))?, data);
        }
        assert!(destination.join("region/empty").is_dir());
        fs::write(destination.join("level.dat"), b"changed")?;
        let checks = std::cell::Cell::new(0);
        let result =
            restore_vault_world_backup_guarded(&instance, &vault, &backup.file_name, None, || {
                checks.set(checks.get() + 1);
                if checks.get() > 1 {
                    return Err(invalid("running"));
                }
                Ok(())
            });
        assert!(result.is_err());
        assert_eq!(checks.get(), 2);
        assert_eq!(fs::read(destination.join("level.dat"))?, b"changed");
        restore_vault_world_backup(&instance, &vault, &backup.file_name, None)?;
        assert_eq!(fs::read(destination.join("level.dat"))?, b"level");
        delete_vault_world_backup(&vault, &backup.file_name)?;
        assert!(!archive.exists() && !sidecar(&archive).exists());

        // Non-world sidecar archives in a shared custom vault directory are skipped during listing
        // but still rejected if directly targeted for restore.
        let other_zip = vault.join("preset-export.zip");
        fs::write(&other_zip, b"not-a-world")?;
        fs::write(
            sidecar(&other_zip),
            serde_json::to_vec(&WorldBackupMeta {
                world_name: "Other".into(),
                source_version_id: None,
                backup_kind: "preset_snapshot".into(),
                created_at: Utc::now(),
                notes: None,
            })?,
        )?;
        assert!(list_vault_world_backups(&vault)?.is_empty());
        assert!(restore_vault_world_backup(&instance, &vault, "preset-export.zip", None).is_err());
        Ok(())
    }

    #[test]
    fn preserve_all_worlds_and_legacy_archives_without_overwriting() -> AppResult<()> {
        let root = tempdir()?;
        let dir = root.path().join("versions/V");
        let vault = root.path().join("vault");
        fs::create_dir(&vault)?;
        for name in ["A", "B"] {
            let world = dir.join("saves").join(name);
            fs::create_dir_all(&world)?;
            fs::write(world.join("level.dat"), name)?;
        }
        let game = Instance::open(&dir)?;
        let old = game.backup("A")?;
        let other = game.backup("B")?;
        let collision = vault.join(&old.file_name);
        fs::copy(&other.path, &collision)?;
        fs::write(dir.join("saves/A/level.dat"), "updated")?;
        let report = preserve_version_saves_to_vault(&dir, "V", &vault)?;
        assert_eq!(report.worlds_backed_up, 2);
        assert_eq!(report.existing_backups_copied, 2);
        assert_eq!(report.saved_files.len(), 4);
        assert!(!report.saved_files.contains(&old.file_name));
        assert_eq!(fs::read(&collision)?, fs::read(other.path)?);
        let listed = list_vault_world_backups(&vault)?;
        assert_eq!(listed.len(), 5);
        assert!(listed
            .windows(2)
            .all(|pair| pair[0].created_at >= pair[1].created_at));
        let fallback = listed
            .iter()
            .find(|b| b.file_name == old.file_name)
            .unwrap();
        assert_eq!(fallback.world_name, "A");
        assert!(fallback.source_version_id.is_none());
        let original = fs::read(old.path)?;
        let copy = listed
            .iter()
            .find(|b| fs::read(vault.join(&b.file_name)).unwrap() == original)
            .unwrap();
        assert_eq!(copy.source_version_id.as_deref(), Some("V"));
        assert_eq!(copy.world_name, "A");
        restore_vault_world_backup(&game, &vault, &copy.file_name, Some("Copy"))?;
        assert_eq!(fs::read(dir.join("saves/Copy/level.dat"))?, b"A");
        assert_eq!(fs::read(dir.join("saves/A/level.dat"))?, b"updated");
        Ok(())
    }

    #[test]
    fn vault_config_revalidates_saved_paths_and_counts_archives() -> AppResult<()> {
        let root = tempdir()?;
        let storage = CasStorage::new(root.path().join("data"))?;
        let db = Database::open(&storage.db_path())?;
        let default = storage.data_dir().join("world_backups");
        assert_eq!(
            resolve_world_backup_vault_dir(&db, &storage)?,
            (default.clone(), false)
        );
        db.upsert_game_root("root", root.path().to_str().unwrap(), "custom", false)?;
        let version = root.path().join("versions/V");
        fs::create_dir_all(version.join("saves/W"))?;
        let custom = root.path().join("custom");
        let set =
            |p: &Path| set_world_backup_vault_dir(&db, &storage, Some(p.display().to_string()));
        assert!(set(&custom)?.is_custom);
        for bad in [
            PathBuf::from("relative"),
            custom.join("../other"),
            version.join("vault"),
            root.path().join("versions/Other"),
        ] {
            assert!(set(&bad).is_err());
        }
        assert_eq!(
            resolve_world_backup_vault_dir(&db, &storage)?,
            (custom.clone(), true)
        );
        let backup = backup_world_to_vault(&Instance::open(&version)?, &custom, "W", None, None)?;
        let config = get_world_backup_vault_config(&db, &storage)?;
        assert_eq!(config.backup_count, 1);
        assert_eq!(config.total_bytes, backup.size);
        db.set_setting(VAULT_SETTING, version.to_str())?;
        assert!(resolve_world_backup_vault_dir(&db, &storage).is_err());
        let reset = set_world_backup_vault_dir(&db, &storage, None)?;
        assert!(!reset.is_custom);
        assert_eq!(Path::new(&reset.vault_dir), default);
        assert!(custom.join(backup.file_name).exists());
        Ok(())
    }

    #[test]
    fn vault_rejects_unsafe_names_and_nested_destinations() -> AppResult<()> {
        let root = tempdir()?;
        let version = root.path().join("versions/V");
        let vault = root.path().join("vault");
        fs::create_dir(&vault)?;
        fs::create_dir_all(version.join("saves/W"))?;
        let instance = Instance::open(&version)?;
        let outside = root.path().join("outside.zip");
        fs::write(&outside, b"keep")?;
        for name in [
            "../outside.zip",
            r"..\outside.zip",
            "a/b.zip",
            "file.txt",
            outside.to_str().unwrap(),
        ] {
            assert!(delete_vault_world_backup(&vault, name).is_err());
            assert!(restore_vault_world_backup(&instance, &vault, name, None).is_err());
        }
        assert_eq!(fs::read(outside)?, b"keep");
        for nested in [
            version.clone(),
            version.join("vault"),
            version.join("saves/W/vault"),
        ] {
            assert!(preserve_version_saves_to_vault(&version, "V", &nested).is_err());
            assert!(backup_world_to_vault(&instance, &nested, "W", None, None).is_err());
        }
        let backup = backup_world_to_vault(&instance, &vault, "W", None, None)?;
        assert!(restore_vault_world_backup(
            &instance,
            &vault,
            &backup.file_name,
            Some("../escape")
        )
        .is_err());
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
        let vault = root.path().join("vault");
        assert!(backup_world_to_vault(&game, &vault, "W", None, None).is_err());
        assert!(list_vault_world_backups(&root.path().join("config/nested")).is_err());
        link(outside.path(), vault.join("linked.zip"))?;
        assert!(delete_vault_world_backup(&vault, "linked.zip").is_err());
        assert!(restore_vault_world_backup(&game, &vault, "linked.zip", None).is_err());
        let archive = vault.join("regular.zip");
        fs::write(&archive, "keep")?;
        link(outside.path(), sidecar(&archive))?;
        assert!(delete_vault_world_backup(&vault, "regular.zip").is_err());
        assert!(archive.exists());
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
