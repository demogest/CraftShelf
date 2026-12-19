use crate::error::{AppError, AppResult};
use sha2::{Digest, Sha256, Sha512};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct CasStorage {
    root: PathBuf,
}

impl CasStorage {
    pub fn new(data_dir: impl AsRef<Path>) -> AppResult<Self> {
        let root = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(root.join("vault").join("blobs"))?;
        fs::create_dir_all(root.join("vault").join("icons"))?;
        fs::create_dir_all(root.join("vault").join("avatars"))?;
        fs::create_dir_all(root.join(crate::core::java_config::DEFAULT_RUNTIMES_SUBDIR))?;
        Ok(Self { root })
    }

    pub fn data_dir(&self) -> &Path {
        &self.root
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("craftshelf.db")
    }

    pub fn blob_path(&self, hash: &str) -> AppResult<PathBuf> {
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
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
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

        let dest = self.blob_path(&hash)?;
        if dest.is_file() {
            let _ = fs::remove_file(&tmp);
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
        let hash = Self::hash_bytes(bytes);
        let dest = self.blob_path(&hash)?;
        if dest.is_file() {
            return Ok((hash, false));
        }
        let parent = dest
            .parent()
            .ok_or_else(|| AppError::Other("无法确定 CAS 存储目录".into()))?;
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!("{hash}.{}.tmp", Uuid::new_v4()));
        if let Err(e) = fs::write(&tmp, bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        if let Err(e) = fs::rename(&tmp, &dest) {
            let _ = fs::remove_file(&tmp);
            if dest.is_file() {
                return Ok((hash, false));
            }
            return Err(e.into());
        }
        Ok((hash, true))
    }

    pub fn store_icon(&self, hash: &str, bytes: &[u8]) -> AppResult<()> {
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
            return Err(AppError::InvalidInput(format!("非法 UUID 标识: {uuid_hex}")));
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
        if let Ok(path) = self.avatar_path(uuid_hex) {
            let _ = fs::remove_file(path);
        }
    }

    pub fn remove_blob_and_icon(&self, hash: &str) -> AppResult<u64> {
        let mut freed = 0u64;
        let blob = self.blob_path(hash)?;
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
        let blob = self.blob_path(hash)?;
        if !blob.is_file() {
            return Err(AppError::NotFound(format!("中央仓库缺失模组文件: {hash}")));
        }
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
fn normalize_path_for_compare(path: &Path) -> PathBuf {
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

/// Check whether two paths refer to the same directory/file (case-insensitive on Windows).
pub fn paths_equal(a: &Path, b: &Path) -> bool {
    normalize_path_for_compare(a) == normalize_path_for_compare(b)
}

/// Resolve the active CraftShelf data directory with support for:
/// 1. Explicit pointer next to exe (`craftshelf_data_dir.txt`, resolving relative paths against `exe_dir`)
/// 2. User-configured override pointer in default AppData (`data_dir.txt`)
/// 3. Implicit portable folder next to exe (`CraftShelfData/craftshelf.db`)
/// 4. Default AppData fallback
pub fn resolve_effective_data_dir(default_app_data: &Path) -> PathBuf {
    let exe_dir = current_exe_dir();
    if let Some(ref ed) = exe_dir {
        let exe_ptr = ed.join("craftshelf_data_dir.txt");
        if let Ok(raw) = fs::read_to_string(&exe_ptr) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                if trimmed.eq_ignore_ascii_case("PORTABLE") {
                    return ed.join("CraftShelfData");
                }
                let p = PathBuf::from(trimmed);
                return if p.is_relative() { ed.join(p) } else { p };
            }
        }
    }

    let app_ptr = default_app_data.join("data_dir.txt");
    if let Ok(raw) = fs::read_to_string(&app_ptr) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_relative() {
                if let Some(ref ed) = exe_dir {
                    return ed.join(p);
                }
                return default_app_data.join(p);
            }
            return p;
        }
    }

    if let Some(ref ed) = exe_dir {
        let portable_dir = ed.join("CraftShelfData");
        if portable_dir.join("craftshelf.db").is_file() {
            return portable_dir;
        }
    }

    default_app_data.to_path_buf()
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
            let skip = target.is_file()
                && fs::metadata(&target).map(|m| m.len()).ok() == Some(src_len);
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

    // Verify write permission on target_dir
    let probe = target_dir.join(format!(".craftshelf_write_test.{}", Uuid::new_v4()));
    fs::write(&probe, b"ok")
        .map_err(|e| AppError::Other(format!("目标目录不可写 ({}): {e}", target_dir.display())))?;
    let _ = fs::remove_file(&probe);

    let mut copied = 0usize;
    let target_db = target_dir.join("craftshelf.db");

    // Always clean stale WAL/SHM sidecar files in target before placing backed-up DB
    for sidecar in ["craftshelf.db-wal", "craftshelf.db-shm"] {
        let _ = fs::remove_file(target_dir.join(sidecar));
    }

    if let Some(database) = db {
        database.backup_to_file(&target_db)?;
        copied += 1;
    } else {
        let src_db = current_dir.join("craftshelf.db");
        if src_db.is_file() {
            let tmp_db = target_dir.join(format!("craftshelf.db.{}.tmp", Uuid::new_v4()));
            if let Err(e) = fs::copy(&src_db, &tmp_db) {
                let _ = fs::remove_file(&tmp_db);
                return Err(e.into());
            }
            if target_db.symlink_metadata().is_ok() {
                if let Err(e) = fs::remove_file(&target_db) {
                    let _ = fs::remove_file(&tmp_db);
                    return Err(e.into());
                }
            }
            if let Err(e) = fs::rename(&tmp_db, &target_db) {
                let _ = fs::remove_file(&tmp_db);
                return Err(e.into());
            }
            copied += 1;
        }
    }

    // Copy vault (blobs + icons) and managed Java runtimes
    copied += copy_dir_all(&current_dir.join("vault"), &target_dir.join("vault"))?;
    let old_runtimes = current_dir.join(crate::core::java_config::DEFAULT_RUNTIMES_SUBDIR);
    let new_runtimes = target_dir.join(crate::core::java_config::DEFAULT_RUNTIMES_SUBDIR);
    copied += copy_dir_all(&old_runtimes, &new_runtimes)?;

    // Rebase default_java_path in migrated DB if it pointed inside old <data_dir>/runtimes
    if target_db.is_file() {
        if let Ok(migrated_db) = crate::db::Database::open(&target_db) {
            if let Ok(Some(def_java)) = migrated_db.get_setting(crate::core::java_config::SETTING_DEFAULT_JAVA_PATH) {
                let norm_old_rt = normalize_path_for_compare(&old_runtimes);
                let norm_def = normalize_path_for_compare(Path::new(&def_java));
                if let Ok(rel) = norm_def.strip_prefix(&norm_old_rt) {
                    let rebased = new_runtimes.join(rel);
                    let _ = migrated_db.set_setting(
                        crate::core::java_config::SETTING_DEFAULT_JAVA_PATH,
                        Some(&rebased.to_string_lossy()),
                    );
                }
            }
        }
    }

    // Persist pointer in default AppData
    fs::create_dir_all(default_app_data)?;
    let target_str = target_dir.to_string_lossy().to_string();
    fs::write(default_app_data.join("data_dir.txt"), &target_str)?;

    // Persist or clear pointer next to executable
    if let Some(exe_dir) = current_exe_dir() {
        let exe_ptr = exe_dir.join("craftshelf_data_dir.txt");
        if is_portable {
            let _ = fs::write(&exe_ptr, "PORTABLE");
        } else {
            // Remove stale portable pointer so non-portable migration takes effect cleanly
            let _ = fs::remove_file(&exe_ptr);
        }
    }

    Ok(copied)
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
