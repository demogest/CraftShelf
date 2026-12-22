use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha512};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex, MutexGuard, RwLock, RwLockWriteGuard,
};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct CasStorage {
    root: PathBuf,
    sync_lock: Arc<Mutex<()>>,
    pub(crate) cas_lock: Arc<RwLock<()>>,
    restart_required: Arc<AtomicBool>,
    pending_installs: Arc<AtomicUsize>,
}

// Bundled mods can be temporarily unreferenced until the last download finishes.
// Keep GC away from those entries without holding either lock over the network.
pub(crate) struct PendingInstall(Arc<AtomicUsize>);
impl Drop for PendingInstall {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl CasStorage {
    pub(crate) fn reserve_install(&self) -> AppResult<PendingInstall> {
        let _guard = self.begin_write()?;
        self.pending_installs.fetch_add(1, Ordering::AcqRel);
        Ok(PendingInstall(self.pending_installs.clone()))
    }

    pub(crate) fn begin_maintenance(
        &self,
    ) -> AppResult<(MutexGuard<'_, ()>, RwLockWriteGuard<'_, ()>)> {
        let guard = self.begin_write()?;
        if self.pending_installs.load(Ordering::Acquire) > 0 {
            return Err(AppError::Other(
                "正在安装整合包或 Java，请在完成后再删除、清理或迁移".into(),
            ));
        }
        Ok(guard)
    }

    pub fn new(data_dir: impl AsRef<Path>) -> AppResult<Self> {
        let root = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(root.join("vault").join("blobs"))?;
        fs::create_dir_all(root.join("vault").join("icons"))?;
        fs::create_dir_all(root.join("vault").join("avatars"))?;
        fs::create_dir_all(root.join(crate::core::java_config::DEFAULT_RUNTIMES_SUBDIR))?;
        Ok(Self {
            root,
            sync_lock: Default::default(),
            cas_lock: Default::default(),
            restart_required: Default::default(),
            pending_installs: Default::default(),
        })
    }

    /// Serialize local commits, always sync -> CAS. Never hold across network awaits.
    pub(crate) fn begin_write(&self) -> AppResult<(MutexGuard<'_, ()>, RwLockWriteGuard<'_, ()>)> {
        let sync = self
            .sync_lock
            .lock()
            .map_err(|_| AppError::Other("同步锁异常".into()))?;
        let cas = self
            .cas_lock
            .write()
            .map_err(|_| AppError::Other("仓库锁异常".into()))?;
        self.ensure_writable()?;
        Ok((sync, cas))
    }

    pub(crate) fn mark_migrated(&self) {
        self.restart_required.store(true, Ordering::Release);
    }

    pub(crate) fn ensure_writable(&self) -> AppResult<()> {
        if self.restart_required.load(Ordering::Acquire) {
            return Err(AppError::Other(
                "数据已迁移，请重启 CraftShelf 后再写入".into(),
            ));
        }
        Ok(())
    }

    pub fn data_dir(&self) -> &Path {
        &self.root
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("craftshelf.db")
    }

    /// All readers (including share imports and dependency reuse) validate existing blobs.
    pub fn blob_path(&self, hash: &str) -> AppResult<PathBuf> {
        let path = self.raw_blob_path(hash)?;
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(path),
            Err(e) => return Err(e.into()),
            Ok(meta) if !meta.is_file() => {
                return Err(AppError::Other(format!("CAS 文件类型异常: {hash}")))
            }
            Ok(_) => {}
        }
        let (actual, _) = Self::hash_file(&path)?;
        if actual != hash {
            self.ensure_writable()?;
            let dir = self.root.join("vault/corrupted");
            let dest = dir.join(format!("{hash}.{}.jar", Uuid::new_v4()));
            fs::create_dir_all(&dir)
                .and_then(|_| fs::rename(&path, &dest))
                .map_err(|e| {
                    AppError::Other(format!(
                        "CAS SHA-256 不匹配 ({hash} != {actual})，隔离失败: {e}"
                    ))
                })?;
            return Err(AppError::Other(format!(
                "CAS SHA-256 不匹配 ({hash} != {actual})，已隔离至 {}",
                dest.display()
            )));
        }
        Ok(path)
    }

    pub fn verify_blob(&self, hash: &str) -> AppResult<PathBuf> {
        let path = self.blob_path(hash)?;
        if !path.is_file() {
            return Err(AppError::NotFound(format!("中央仓库缺失模组文件: {hash}")));
        }
        Ok(path)
    }

    fn raw_blob_path(&self, hash: &str) -> AppResult<PathBuf> {
        Self::validate_hash(hash)?;
        let prefix = &hash[..2];
        Ok(self
            .root
            .join("vault")
            .join("blobs")
            .join(prefix)
            .join(format!("{hash}.jar")))
    }

    pub fn icon_path(&self, hash: &str) -> AppResult<PathBuf> {
        Self::validate_hash(hash)?;
        Ok(self
            .root
            .join("vault")
            .join("icons")
            .join(format!("{hash}.png")))
    }

    pub fn validate_hash(hash: &str) -> AppResult<()> {
        if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(AppError::InvalidInput(format!("非法 SHA-256 哈希: {hash}")));
        }
        Ok(())
    }

    pub fn hash_file(path: &Path) -> AppResult<(String, u64)> {
        let mut file = File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 65536];
        let mut total: u64 = 0;
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            total = total.saturating_add(n as u64);
        }
        Ok((hex::encode(hasher.finalize()), total))
    }

    pub fn hash_bytes(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hex::encode(hasher.finalize())
    }

    pub fn sha512_file(path: &Path) -> AppResult<String> {
        let mut file = File::open(path)?;
        let mut hasher = Sha512::new();
        let mut buf = [0u8; 65536];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        Ok(hex::encode(hasher.finalize()))
    }

    /// Single-pass streaming copy + SHA-256 into CAS from any `Read` source.
    /// Enforces `max_bytes` and optional `expected_hash` before committing to the final blob path.
    /// Returns `(hash, file_size, newly_stored)`.
    pub fn store_blob_from_reader<R: Read>(
        &self,
        reader: &mut R,
        max_bytes: u64,
        expected_hash: Option<&str>,
    ) -> AppResult<(String, u64, bool)> {
        self.ensure_writable()?;
        if let Some(exp) = expected_hash {
            Self::validate_hash(exp)?;
        }

        let blobs_root = self.root.join("vault").join("blobs");
        fs::create_dir_all(&blobs_root)?;
        let tmp = blobs_root.join(format!("incoming.{}.tmp", Uuid::new_v4()));

        let write_result: AppResult<(String, u64)> = (|| {
            let mut out = File::create(&tmp)?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 65536];
            let mut total: u64 = 0;
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total = total.saturating_add(n as u64);
                if total > max_bytes {
                    return Err(AppError::InvalidInput(format!(
                        "文件内容超出允许的最大体积限制 ({max_bytes} 字节)"
                    )));
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])?;
            }
            out.flush()?;
            Ok((hex::encode(hasher.finalize()), total))
        })();

        let (hash, size) = match write_result {
            Ok(pair) => pair,
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };

        if let Some(exp) = expected_hash {
            if hash != exp {
                let _ = fs::remove_file(&tmp);
                return Err(AppError::InvalidInput(format!(
                    "模组文件 SHA-256 校验不匹配: 期望 {exp}，实际 {hash}"
                )));
            }
        }

        let dest = self.raw_blob_path(&hash)?;
        if dest.is_file() {
            let _ = fs::remove_file(&tmp);
            self.verify_blob(&hash)?;
            return Ok((hash, size, false));
        }
        if let Some(parent) = dest.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                let _ = fs::remove_file(&tmp);
                return Err(e.into());
            }
        }
        if let Err(e) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            if dest.is_file() {
                self.verify_blob(&hash)?;
                return Ok((hash, size, false));
            }
            return Err(e.into());
        }
        Ok((hash, size, true))
    }

    /// Store a file into CAS by SHA-256 hash using single-pass streaming.
    /// Returns `(hash, file_size, newly_stored)`.
    pub fn store_blob_from_file(&self, src: &Path) -> AppResult<(String, u64, bool)> {
        let mut file = File::open(src)?;
        self.store_blob_from_reader(&mut file, u64::MAX, None)
    }

    /// Store raw bytes into CAS using a unique temp file. Returns `(hash, newly_stored)`.
    pub fn store_blob_from_bytes(&self, bytes: &[u8]) -> AppResult<(String, bool)> {
        let (hash, _, newly) = self.store_blob_from_reader(&mut &bytes[..], u64::MAX, None)?;
        Ok((hash, newly))
    }

    pub fn store_icon(&self, hash: &str, bytes: &[u8]) -> AppResult<()> {
        self.ensure_writable()?;
        let dest = self.icon_path(hash)?;
        if dest.is_file() {
            return Ok(());
        }
        let parent = dest
            .parent()
            .ok_or_else(|| AppError::Other("无法确定图标缓存目录".into()))?;
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!("{hash}.{}.tmp", Uuid::new_v4()));
        if let Err(e) = fs::write(&tmp, bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        if let Err(e) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            if dest.is_file() {
                return Ok(());
            }
            return Err(e.into());
        }
        Ok(())
    }

    pub fn read_icon(&self, hash: &str) -> AppResult<Option<Vec<u8>>> {
        let path = self.icon_path(hash)?;
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(fs::read(path)?))
    }

    pub fn validate_uuid_hex(uuid_hex: &str) -> AppResult<String> {
        let clean: String = uuid_hex
            .chars()
            .filter(|c| *c != '-')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if clean.len() != 32
            || !clean
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(AppError::InvalidInput(format!(
                "非法 UUID 标识: {uuid_hex}"
            )));
        }
        Ok(clean)
    }

    pub fn avatar_path(&self, uuid_hex: &str) -> AppResult<PathBuf> {
        let clean = Self::validate_uuid_hex(uuid_hex)?;
        Ok(self
            .root
            .join("vault")
            .join("avatars")
            .join(format!("{clean}.png")))
    }

    pub fn store_avatar(&self, uuid_hex: &str, bytes: &[u8]) -> AppResult<()> {
        self.ensure_writable()?;
        let dest = self.avatar_path(uuid_hex)?;
        let parent = dest
            .parent()
            .ok_or_else(|| AppError::Other("无法确定头像缓存目录".into()))?;
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!("avatar.{}.tmp", Uuid::new_v4()));
        if let Err(e) = fs::write(&tmp, bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        if dest.symlink_metadata().is_ok() {
            let _ = fs::remove_file(&dest);
        }
        if let Err(e) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn read_avatar(&self, uuid_hex: &str) -> AppResult<Option<Vec<u8>>> {
        let path = self.avatar_path(uuid_hex)?;
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(fs::read(path)?))
    }

    pub fn remove_avatar(&self, uuid_hex: &str) {
        if self.ensure_writable().is_err() {
            return;
        }
        if let Ok(path) = self.avatar_path(uuid_hex) {
            let _ = fs::remove_file(path);
        }
    }

    pub fn remove_blob_and_icon(&self, hash: &str) -> AppResult<u64> {
        let mut freed = 0u64;
        self.ensure_writable()?;
        let blob = self.raw_blob_path(hash)?;
        if let Ok(meta) = fs::symlink_metadata(&blob) {
            let len = meta.len();
            if fs::remove_file(&blob).is_ok() {
                freed = freed.saturating_add(len);
            }
        }
        let icon = self.icon_path(hash)?;
        if let Ok(meta) = fs::symlink_metadata(&icon) {
            let len = meta.len();
            if fs::remove_file(&icon).is_ok() {
                freed = freed.saturating_add(len);
            }
        }
        Ok(freed)
    }

    /// Link or copy a stored blob to a destination path (prefers NTFS hardlink for zero extra space,
    /// falling back to atomic temp copy + rename across volumes).
    pub fn materialize_blob(&self, hash: &str, dest: &Path) -> AppResult<()> {
        self.ensure_writable()?;
        let blob = self.verify_blob(hash)?;
        let parent = dest
            .parent()
            .ok_or_else(|| AppError::InvalidInput(format!("无效的目标路径: {}", dest.display())))?;
        fs::create_dir_all(parent)?;

        if let Ok(meta) = fs::symlink_metadata(dest) {
            if meta.is_dir() {
                return Err(AppError::InvalidInput(format!(
                    "目标路径是目录，无法覆盖写入模组: {}",
                    dest.display()
                )));
            }
        }

        let dest_name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("mod.jar");
        let tmp = parent.join(format!(".{dest_name}.{}.tmp", Uuid::new_v4()));

        if fs::hard_link(&blob, &tmp).is_err() {
            if let Err(e) = fs::copy(&blob, &tmp) {
                let _ = fs::remove_file(&tmp);
                return Err(e.into());
            }
        }

        if fs::symlink_metadata(dest).is_ok() {
            if let Err(e) = fs::remove_file(dest) {
                let _ = fs::remove_file(&tmp);
                return Err(e.into());
            }
        }

        if let Err(e) = fs::rename(&tmp, dest) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }
}

/// Directory containing the currently running CraftShelf executable.
pub fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

fn strip_verbatim_prefix(p: PathBuf) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(s) = p.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{rest}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    p
}

/// Normalize a path for reliable equality / ancestor-descendant comparison even if the leaf does not exist yet.
pub(crate) fn normalize_path_for_compare(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };

    // Lexical clean-up of `.` and `..` BEFORE walking up, so `file_name()` never encounters `..`
    let mut abs_clean = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                abs_clean.pop();
            }
            other => abs_clean.push(other.as_os_str()),
        }
    }

    // Walk up until we find an existing ancestor to canonicalize (resolves symlinks & casing)
    let mut existing = abs_clean.as_path();
    let mut tail_parts: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            tail_parts.push(name.to_os_string());
        } else {
            break;
        }
        match existing.parent() {
            Some(p) if p != existing => existing = p,
            _ => break,
        }
    }

    let base = fs::canonicalize(existing)
        .map(strip_verbatim_prefix)
        .unwrap_or_else(|_| strip_verbatim_prefix(existing.to_path_buf()));

    let mut combined = base;
    for part in tail_parts.into_iter().rev() {
        combined.push(part);
    }

    #[cfg(target_os = "windows")]
    {
        PathBuf::from(combined.to_string_lossy().to_lowercase())
    }
    #[cfg(not(target_os = "windows"))]
    {
        combined
    }
}

/// Stable key for directory bindings, including paths whose leaf does not exist yet.
pub fn normalize_dir_key(path: &Path) -> String {
    let normalized = normalize_path_for_compare(path);
    let key = normalized.to_string_lossy();
    #[cfg(windows)]
    let key = key.replace('\\', "/");
    if normalized.parent().is_none() {
        key.to_string()
    } else {
        key.trim_end_matches('/').to_owned()
    }
}

/// Check whether two paths refer to the same directory/file (case-insensitive on Windows).
pub fn paths_equal(a: &Path, b: &Path) -> bool {
    normalize_dir_key(a) == normalize_dir_key(b)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataDirSource {
    ExePointer,
    AppDataPointer,
    PortableAuto,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDataDir {
    pub path: PathBuf,
    pub source: DataDirSource,
    pub pointer_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirRecoveryState {
    pub needs_recovery: bool,
    pub configured_dir: String,
    pub default_dir: String,
    pub active_dir: String,
    pub source: String,
    pub error_message: String,
    pub pointer_file: Option<String>,
}

pub fn resolve_effective_data_dir(default_app_data: &Path) -> PathBuf {
    resolve_data_dir_detailed(default_app_data).path
}

/// Resolve the configured directory even if its volume is currently offline.
/// 1. Explicit pointer next to exe (`craftshelf_data_dir.txt`, resolving relative paths against `exe_dir`)
/// 2. User-configured override pointer in default AppData (`data_dir.txt`)
/// 3. Implicit portable folder next to exe (`CraftShelfData/craftshelf.db`)
/// 4. Default AppData fallback
pub fn resolve_data_dir_detailed(default_app_data: &Path) -> ResolvedDataDir {
    resolve_with_exe_dir(default_app_data, current_exe_dir().as_deref())
}

fn resolve_with_exe_dir(default_app_data: &Path, exe_dir: Option<&Path>) -> ResolvedDataDir {
    let base = exe_dir.unwrap_or(default_app_data);
    for (source, pointer) in [
        (
            DataDirSource::ExePointer,
            exe_dir.map(|dir| dir.join("craftshelf_data_dir.txt")),
        ),
        (
            DataDirSource::AppDataPointer,
            Some(default_app_data.join("data_dir.txt")),
        ),
    ] {
        let Some(pointer) = pointer else { continue };
        let Ok(raw) = fs::read_to_string(&pointer) else {
            continue;
        };
        let value = raw.trim();
        if value.is_empty() {
            continue;
        }
        let path = if source == DataDirSource::ExePointer && value.eq_ignore_ascii_case("PORTABLE")
        {
            base.join("CraftShelfData")
        } else {
            base.join(value)
        };
        return ResolvedDataDir {
            path,
            source,
            pointer_file: Some(pointer),
        };
    }
    if let Some(dir) = exe_dir {
        let path = dir.join("CraftShelfData");
        if path.join("craftshelf.db").is_file() {
            return ResolvedDataDir {
                path,
                source: DataDirSource::PortableAuto,
                pointer_file: None,
            };
        }
    }
    ResolvedDataDir {
        path: default_app_data.to_owned(),
        source: DataDirSource::Default,
        pointer_file: None,
    }
}

/// Only create the leaf. Recreating a missing parent could silently put a
/// fresh database on the local drive in place of a disconnected mount.
pub fn validate_existing_or_creatable_custom_data_dir(path: &Path) -> AppResult<()> {
    let check = || -> std::io::Result<()> {
        if !path.try_exists()? {
            fs::create_dir(path)?;
        }
        fs::read_dir(path)?;
        // A readable directory on a read-only volume cannot host SQLite.
        let probe = path.join(format!(".craftshelf-write-{}.tmp", Uuid::new_v4()));
        drop(File::create_new(&probe)?);
        fs::remove_file(probe)
    };
    check().map_err(|e| {
        AppError::DataDirUnavailable(format!("数据目录不可用 {}：{e}", path.display()))
    })
}

fn replace_pointer(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn update_custom_data_dir_pointer(
    default_app_data: &Path,
    new_dir: &Path,
    source: DataDirSource,
) -> AppResult<()> {
    update_pointer(
        default_app_data,
        current_exe_dir().as_deref(),
        new_dir,
        source,
    )
}

fn update_pointer(
    default_app_data: &Path,
    exe_dir: Option<&Path>,
    new_dir: &Path,
    source: DataDirSource,
) -> AppResult<()> {
    let value = new_dir
        .to_str()
        .filter(|s| !s.is_empty() && s.trim() == *s && !s.chars().any(char::is_control))
        .ok_or_else(|| AppError::InvalidInput("无效的数据目录路径".into()))?;
    // Only an explicit executable pointer takes precedence over AppData.
    let pointer = if source == DataDirSource::ExePointer {
        exe_dir
            .ok_or_else(|| AppError::DataDirUnavailable("无法确定程序目录".into()))?
            .join("craftshelf_data_dir.txt")
    } else {
        fs::create_dir_all(default_app_data)?;
        default_app_data.join("data_dir.txt")
    };
    replace_pointer(&pointer, value.as_bytes())?;
    Ok(())
}

pub fn clear_custom_data_dir_pointers(default_app_data: &Path) -> AppResult<()> {
    let exe_dir =
        current_exe_dir().ok_or_else(|| AppError::DataDirUnavailable("无法确定程序目录".into()))?;
    clear_pointers(default_app_data, &exe_dir)
}

fn clear_pointers(default_app_data: &Path, exe_dir: &Path) -> AppResult<()> {
    // Remove the higher-priority pointer last so a failure cannot activate
    // a stale AppData override.
    for path in [
        default_app_data.join("data_dir.txt"),
        exe_dir.join("craftshelf_data_dir.txt"),
    ] {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(AppError::DataDirUnavailable(format!(
                    "无法移除数据目录指针 {}：{e}",
                    path.display()
                )))
            }
        }
    }
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> AppResult<usize> {
    let mut copied = 0usize;
    if !src.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(dst)?;
    for entry_res in walkdir::WalkDir::new(src).follow_links(false) {
        let entry = entry_res.map_err(|e| AppError::Other(format!("遍历数据目录失败: {e}")))?;
        let rel = entry
            .path()
            .strip_prefix(src)
            .map_err(|e| AppError::Other(format!("计算相对路径失败: {e}")))?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let target = dst.join(rel);
        let ftype = entry.file_type();
        if ftype.is_dir() {
            fs::create_dir_all(&target)?;
        } else if ftype.is_file() {
            if let Some(p) = target.parent() {
                fs::create_dir_all(p)?;
            }
            let src_len = entry
                .metadata()
                .map_err(|e| AppError::Other(format!("读取源文件元数据失败: {e}")))?
                .len();
            let skip =
                target.is_file() && fs::metadata(&target).map(|m| m.len()).ok() == Some(src_len);
            if !skip {
                let tmp = target.with_extension(format!("{}.tmp", Uuid::new_v4()));
                if let Err(e) = fs::copy(entry.path(), &tmp) {
                    let _ = fs::remove_file(&tmp);
                    return Err(e.into());
                }
                if target.symlink_metadata().is_ok() {
                    if let Err(e) = fs::remove_file(&target) {
                        let _ = fs::remove_file(&tmp);
                        return Err(e.into());
                    }
                }
                if let Err(e) = fs::rename(&tmp, &target) {
                    let _ = fs::remove_file(&tmp);
                    return Err(e.into());
                }
                copied += 1;
            }
        }
    }
    Ok(copied)
}

/// Migrate `vault/` and `craftshelf.db` from `current_dir` into `target_dir` and persist pointer files.
/// When `db` is provided, uses an atomic lock-held SQLite snapshot (`backup_to_file`).
pub fn migrate_data_directory_with_db(
    db: Option<&crate::db::Database>,
    current_dir: &Path,
    default_app_data: &Path,
    target_dir: &Path,
    is_portable: bool,
) -> AppResult<usize> {
    let norm_current = normalize_path_for_compare(current_dir);
    let norm_target = normalize_path_for_compare(target_dir);

    if norm_current == norm_target
        || norm_target.starts_with(&norm_current)
        || norm_current.starts_with(&norm_target)
    {
        return Err(AppError::InvalidInput(
            "目标目录不能与当前数据目录相同或互为父子目录".into(),
        ));
    }

    fs::create_dir_all(target_dir)?;

    let target_db = target_dir.join("craftshelf.db");
    let rt = crate::core::java_config::DEFAULT_RUNTIMES_SUBDIR;
    for path in [&target_db, &target_dir.join("vault"), &target_dir.join(rt)] {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() && path == &target_db && meta.len() == 0 => {}
            Ok(meta)
                if meta.is_dir() && path != &target_db && fs::read_dir(path)?.next().is_none() => {}
            Ok(_) => {
                return Err(AppError::InvalidInput(format!(
                    "目标已存在数据，拒绝覆盖: {}",
                    path.display()
                )))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    // Validate a private copy before publishing any data or redirecting the app.
    let stage = target_dir.join(format!(".migration-{}", Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| -> AppResult<usize> {
        let snapshot = stage.join("craftshelf.db");
        if let Some(database) = db {
            database.backup_to_file(&snapshot)?;
        } else {
            let src = current_dir.join("craftshelf.db");
            let conn = rusqlite::Connection::open_with_flags(
                src,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            conn.execute("VACUUM INTO ?1", [snapshot.to_string_lossy().as_ref()])?;
        }
        let mut copied = 1 + copy_dir_all(&current_dir.join("vault"), &stage.join("vault"))?;
        let old_runtimes = current_dir.join(rt);
        copied += copy_dir_all(&old_runtimes, &stage.join(rt))?;
        let cas = CasStorage::new(&stage)?;
        {
            let conn = rusqlite::Connection::open(&snapshot)?;
            let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            if check != "ok" {
                return Err(AppError::Other(format!("迁移数据库校验失败: {check}")));
            }
            conn.prepare("SELECT hash FROM mods")?;
        }
        let migrated_db = crate::db::Database::open(&snapshot)?;
        let mut referenced: std::collections::HashSet<_> = migrated_db
            .get_all_mods()?
            .into_iter()
            .map(|info| info.hash)
            .collect();
        for entry in walkdir::WalkDir::new(stage.join("vault/blobs")) {
            let entry = entry.map_err(|e| AppError::Other(e.to_string()))?;
            let path = entry.path();
            if entry.file_type().is_file() && path.extension().is_some_and(|x| x == "jar") {
                let hash = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                referenced.remove(hash);
                if cas.verify_blob(hash)? != path {
                    return Err(AppError::Other(format!(
                        "迁移 Blob 路径错误: {}",
                        path.display()
                    )));
                }
            }
        }
        if let Some(hash) = referenced.iter().next() {
            return Err(AppError::NotFound(format!(
                "迁移数据库引用的 Blob 缺失: {hash}"
            )));
        }
        if let Some(def_java) =
            migrated_db.get_setting(crate::core::java_config::SETTING_DEFAULT_JAVA_PATH)?
        {
            if let Ok(rel) = normalize_path_for_compare(Path::new(&def_java))
                .strip_prefix(normalize_path_for_compare(&old_runtimes))
            {
                let rebased = target_dir.join(rt).join(rel);
                migrated_db.set_setting(
                    crate::core::java_config::SETTING_DEFAULT_JAVA_PATH,
                    Some(&rebased.to_string_lossy()),
                )?;
            }
        }
        migrated_db.checkpoint_wal()?;
        drop(migrated_db);
        for sidecar in [
            "craftshelf.db-wal",
            "craftshelf.db-shm",
            "craftshelf.db-journal",
        ] {
            let path = target_dir.join(sidecar);
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
        for name in ["vault", rt] {
            let dest = target_dir.join(name);
            if dest.try_exists()? {
                fs::remove_dir(&dest)?;
            }
            fs::rename(stage.join(name), dest)?;
        }
        if target_db.try_exists()? {
            if target_db.metadata()?.len() != 0 {
                return Err(AppError::Other("目标数据库已变化".into()));
            }
            fs::remove_file(&target_db)?;
        }
        fs::rename(snapshot, &target_db)?;
        Ok(copied)
    })();
    let _ = fs::remove_dir_all(&stage);
    let copied = result?;

    let exe_dir = current_exe_dir()
        .ok_or_else(|| AppError::Other("无法确定数据指针所在的程序目录".into()))?;
    persist_migration_pointers(default_app_data, &exe_dir, target_dir, is_portable)?;
    Ok(copied)
}

fn persist_migration_pointers(
    default_app_data: &Path,
    exe_dir: &Path,
    target_dir: &Path,
    is_portable: bool,
) -> AppResult<()> {
    fs::create_dir_all(default_app_data)?;
    let app_ptr = default_app_data.join("data_dir.txt");
    let exe_ptr = exe_dir.join("craftshelf_data_dir.txt");
    let previous = match fs::read(&app_ptr) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(AppError::Other(format!(
                "读取数据目录指针 {} 失败: {e}",
                app_ptr.display()
            )))
        }
    };
    replace_pointer(&app_ptr, target_dir.to_string_lossy().as_bytes()).map_err(|e| {
        AppError::Other(format!("写入数据目录指针 {} 失败: {e}", app_ptr.display()))
    })?;

    // The executable pointer wins on restart. If it cannot be changed, restore
    // the lower-priority pointer too, since the caller will unfreeze the old DB.
    let result = if is_portable {
        replace_pointer(&exe_ptr, b"PORTABLE")
    } else {
        match fs::remove_file(&exe_ptr) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    };
    if let Err(e) = result {
        let action = if is_portable { "写入" } else { "移除" };
        let mut message = format!(
            "迁移失败，无法{action}数据目录指针 {}: {e}",
            exe_ptr.display()
        );
        let restore = match previous {
            Some(bytes) => replace_pointer(&app_ptr, &bytes),
            None => fs::remove_file(&app_ptr),
        };
        if let Err(err) = restore {
            message.push_str(&format!("；还原 {} 失败: {err}", app_ptr.display()));
        }
        return Err(AppError::Other(message));
    }
    Ok(())
}

/// Migrate `vault/` and `craftshelf.db` from `current_dir` into `target_dir` and persist pointer files.
pub fn migrate_data_directory(
    current_dir: &Path,
    default_app_data: &Path,
    target_dir: &Path,
    is_portable: bool,
) -> AppResult<usize> {
    migrate_data_directory_with_db(None, current_dir, default_app_data, target_dir, is_portable)
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn directory_keys_match_path_comparison_and_preserve_roots() {
        #[cfg(windows)]
        {
            let a = Path::new(r"\\?\C:\CraftShelf\PackA\MoDs\");
            let b = Path::new("c:/craftshelf/packa/mods/");
            assert_eq!(normalize_dir_key(a), "c:/craftshelf/packa/mods");
            assert_eq!(normalize_dir_key(a), normalize_dir_key(b));
            assert!(paths_equal(a, b));
            assert_eq!(normalize_dir_key(Path::new(r"C:\")), "c:/");
        }
        #[cfg(not(windows))]
        {
            assert_eq!(normalize_dir_key(Path::new("/")), "/");
            assert!(paths_equal(
                Path::new("/PackA/mods/"),
                Path::new("/PackA/mods")
            ));
            assert!(!paths_equal(
                Path::new("/PackA/mods"),
                Path::new("/packa/mods")
            ));
        }
    }

    #[test]
    fn detailed_resolution_preserves_precedence_and_relative_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("app");
        let exe = tmp.path().join("bin");
        let portable = exe.join("CraftShelfData");
        let exe_ptr = exe.join("craftshelf_data_dir.txt");
        let app_ptr = app.join("data_dir.txt");
        let resolve = || resolve_with_exe_dir(&app, Some(&exe));
        let default = resolve();
        assert_eq!(default.source, DataDirSource::Default);
        assert_eq!(default.path, app);
        assert!(default.pointer_file.is_none());
        fs::create_dir_all(&portable).unwrap();
        fs::write(portable.join("craftshelf.db"), "").unwrap();
        assert_eq!(resolve().source, DataDirSource::PortableAuto);
        assert_eq!(resolve().path, portable);
        assert!(resolve().pointer_file.is_none());

        update_custom_data_dir_pointer(&app, Path::new("custom"), DataDirSource::AppDataPointer)
            .unwrap();
        assert_eq!(
            resolve(),
            ResolvedDataDir {
                path: exe.join("custom"),
                source: DataDirSource::AppDataPointer,
                pointer_file: Some(app_ptr),
            }
        );
        assert_eq!(resolve_with_exe_dir(&app, None).path, app.join("custom"));
        fs::write(&exe_ptr, " portable\n").unwrap();
        assert_eq!(resolve().path, portable);
        assert_eq!(resolve().source, DataDirSource::ExePointer);
        fs::write(&exe_ptr, "other").unwrap();
        assert_eq!(resolve().path, exe.join("other"));
        assert_eq!(resolve().pointer_file, Some(exe_ptr.clone()));
        fs::write(exe_ptr, " \n").unwrap();
        assert_eq!(resolve().source, DataDirSource::AppDataPointer);
    }

    #[test]
    fn explicit_pointer_is_retained_when_custom_parent_is_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("app");
        let offline = tmp.path().join("missing-volume/data");
        update_custom_data_dir_pointer(&app, &offline, DataDirSource::AppDataPointer).unwrap();
        let configured = resolve_with_exe_dir(&app, None);
        assert_eq!(configured.path, offline);
        assert_eq!(configured.source, DataDirSource::AppDataPointer);
        let error = validate_existing_or_creatable_custom_data_dir(&configured.path).unwrap_err();
        assert!(matches!(error, AppError::DataDirUnavailable(_)));
        assert_eq!(error.to_dto().code, "DATA_DIR_UNAVAILABLE");
        assert!(!offline.parent().unwrap().exists());
        assert_eq!(resolve_with_exe_dir(&app, None), configured);
        assert_eq!(
            resolve_effective_data_dir(&app),
            resolve_data_dir_detailed(&app).path
        );
    }

    #[test]
    fn validation_creates_only_the_leaf_and_checks_existing_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("new");
        validate_existing_or_creatable_custom_data_dir(&path).unwrap();
        validate_existing_or_creatable_custom_data_dir(&path).unwrap();
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        let file = path.join("file");
        fs::write(&file, "keep").unwrap();
        for invalid in [file.clone(), file.join("data"), PathBuf::new()] {
            assert!(matches!(
                validate_existing_or_creatable_custom_data_dir(&invalid),
                Err(AppError::DataDirUnavailable(_))
            ));
        }
        assert_eq!(fs::read_to_string(file).unwrap(), "keep");
    }

    #[test]
    fn update_and_clear_only_the_requested_pointers() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("bin");
        let app = tmp.path().join("app");
        let db = app.join("craftshelf.db");
        let app_ptr = app.join("data_dir.txt");
        let exe_ptr = exe.join("craftshelf_data_dir.txt");
        fs::create_dir(&exe).unwrap();
        update_custom_data_dir_pointer(&app, Path::new("first"), DataDirSource::Default).unwrap();
        fs::write(&db, "keep").unwrap();
        for value in ["old", "new"] {
            update_pointer(
                &app,
                Some(&exe),
                Path::new(value),
                DataDirSource::ExePointer,
            )
            .unwrap();
            assert_eq!(fs::read_to_string(&exe_ptr).unwrap(), value);
            assert_eq!(fs::read_to_string(&app_ptr).unwrap(), "first");
        }
        assert_eq!(fs::read_dir(&exe).unwrap().count(), 1);
        assert!(
            update_pointer(&app, Some(&exe), Path::new(""), DataDirSource::ExePointer).is_err()
        );
        assert_eq!(fs::read_to_string(&exe_ptr).unwrap(), "new");
        // Inject a temporary executable directory to avoid touching a live installation.
        clear_pointers(&app, &exe).unwrap();
        clear_pointers(&app, &exe).unwrap();
        assert!(!app_ptr.exists() && !exe_ptr.exists());
        assert_eq!(
            resolve_with_exe_dir(&app, Some(&exe)).source,
            DataDirSource::Default
        );
        assert_eq!(fs::read_to_string(db).unwrap(), "keep");
    }

    #[test]
    fn failed_pointer_replacement_leaves_no_temporary_files() {
        let tmp = tempfile::tempdir().unwrap();
        let ptr = tmp.path().join("data_dir.txt");
        fs::create_dir(&ptr).unwrap();
        assert!(update_custom_data_dir_pointer(
            tmp.path(),
            Path::new("new"),
            DataDirSource::AppDataPointer
        )
        .is_err());
        assert!(ptr.is_dir());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }
}

#[cfg(test)]
mod reliability_tests {
    use super::*;
    #[test]
    fn corrupt_blob_cannot_be_reused_or_deployed() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let (hash, _) = cas.store_blob_from_bytes(b"good").unwrap();
        let blob = cas.blob_path(&hash).unwrap();
        fs::write(&blob, b"evil").unwrap();
        let dest = tmp.path().join("out.jar");
        assert!(cas.materialize_blob(&hash, &dest).is_err());
        assert!(!dest.exists() && !blob.exists());
        let quarantine = tmp.path().join("vault/corrupted");
        let file = fs::read_dir(quarantine)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(fs::read(file).unwrap(), b"evil");
        fs::write(&blob, b"evil").unwrap();
        assert!(cas.store_blob_from_bytes(b"good").is_err());
        assert!(cas.store_blob_from_bytes(b"good").unwrap().1);
        fs::write(&blob, b"evil").unwrap();
        assert!(cas
            .store_blob_from_reader(&mut &b"good"[..], 4, None)
            .is_err());
    }
    #[test]
    fn migration_protects_existing_db_and_rejects_bad_blob() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        let cas = CasStorage::new(&src).unwrap();
        let db = crate::db::Database::open(&cas.db_path()).unwrap();
        fs::create_dir(&dst).unwrap();
        let target = dst.join("craftshelf.db");
        fs::write(&target, b"existing").unwrap();
        let migrate = || migrate_data_directory_with_db(Some(&db), &src, &src, &dst, false);
        assert!(migrate().is_err());
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        fs::remove_file(target).unwrap();
        let (hash, _) = cas.store_blob_from_bytes(b"ok").unwrap();
        fs::write(cas.blob_path(&hash).unwrap(), b"no").unwrap();
        assert!(migrate().is_err());
        assert!(!src.join("data_dir.txt").exists());
    }

    #[test]
    fn cloned_storage_serializes_commits_and_rejects_stale_writers() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let other = cas.clone();
        let pending = cas.reserve_install().unwrap();
        assert!(other.begin_maintenance().is_err());
        assert!(other.begin_write().is_ok());
        drop(pending);
        let guard = cas.begin_maintenance().unwrap();
        assert!(other.cas_lock.try_read().is_err());
        cas.mark_migrated();
        drop(guard);
        assert!(other.begin_write().is_err());
        assert!(other.store_blob_from_bytes(b"late").is_err());
    }

    #[test]
    fn migration_pointer_failures_preserve_previous_app_pointer() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("data_dir.txt");
        let exe = tmp.path().join("craftshelf_data_dir.txt");
        fs::create_dir(&exe).unwrap();
        let target = tmp.path().join("new");
        for portable in [false, true] {
            fs::write(&app, "old").unwrap();
            let error =
                persist_migration_pointers(tmp.path(), tmp.path(), &target, portable).unwrap_err();
            assert!(error.to_string().contains("craftshelf_data_dir.txt"));
            assert_eq!(fs::read_to_string(&app).unwrap(), "old");
        }
        fs::remove_dir(&exe).unwrap();
        for portable in [false, true, false] {
            persist_migration_pointers(tmp.path(), tmp.path(), &target, portable).unwrap();
            assert_eq!(exe.exists(), portable);
            if portable {
                assert_eq!(fs::read_to_string(&exe).unwrap(), "PORTABLE");
            }
            assert_eq!(fs::read_to_string(&app).unwrap(), target.to_string_lossy());
        }
    }
}
