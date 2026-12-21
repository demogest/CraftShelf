use crate::error::{AppError, AppResult};
use crate::models::RunningGameInfo;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(target_os = "windows")]
pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) const LAUNCH_ARGFILE_FALLBACK_CLEANUP_DELAY: Duration = Duration::from_secs(120);
pub(super) const STALE_ARGFILE_MAX_AGE: Duration = Duration::from_secs(60);

/// Return true only when `path` exists as a regular file (never a symlink or Windows reparse point).
pub(super) fn is_regular_non_symlink(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let ft = meta.file_type();
    if ft.is_symlink() || !ft.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return false;
        }
    }
    true
}

/// Remove a file only if `symlink_metadata()` confirms it is a regular non-symlink file.
/// Never reopens or overwrites unknown files by path.
pub(super) fn remove_regular_file(path: &Path) -> bool {
    if !is_regular_non_symlink(path) {
        return false;
    }
    fs::remove_file(path).is_ok()
}

pub(super) struct LaunchArgFile {
    pub(super) path: PathBuf,
    handle: Option<File>,
}

impl LaunchArgFile {
    fn wipe_and_remove(&mut self) {
        if let Some(mut file) = self.handle.take() {
            let can_wipe = file
                .metadata()
                .map(|m| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        m.nlink() == 1
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = m;
                        true
                    }
                })
                .unwrap_or(false);
            if can_wipe {
                if let Ok(len) = file.metadata().map(|m| m.len()) {
                    if len > 0 && file.seek(SeekFrom::Start(0)).is_ok() {
                        let zeros = [0u8; 8192];
                        let mut remaining = len.min(4 * 1024 * 1024);
                        while remaining > 0 {
                            let chunk = remaining.min(zeros.len() as u64) as usize;
                            if file.write_all(&zeros[..chunk]).is_err() {
                                break;
                            }
                            remaining -= chunk as u64;
                        }
                        let _ = file.flush();
                        let _ = file.sync_all();
                    }
                }
            }
            drop(file);
        }
        remove_regular_file(&self.path);
    }
}

impl Drop for LaunchArgFile {
    fn drop(&mut self) {
        self.wipe_and_remove();
    }
}

pub(super) fn create_launch_argfile(path: &Path, content: &[u8]) -> AppResult<LaunchArgFile> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    // Arm the RAII guard immediately after create_new succeeds so partial writes are wiped & unlinked on error.
    let mut guard = LaunchArgFile {
        path: path.to_path_buf(),
        handle: Some(file),
    };
    if let Some(ref mut f) = guard.handle {
        f.write_all(content)?;
        f.flush()?;
    }
    Ok(guard)
}

pub(super) fn cleanup_stale_launch_argfiles(
    args_dir: &Path,
    active_instance_ids: &HashSet<String>,
    max_age: Duration,
) -> usize {
    let Ok(dir_meta) = fs::symlink_metadata(args_dir) else {
        return 0;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return 0;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (dir_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return 0;
        }
    }
    let cutoff = std::time::SystemTime::now().checked_sub(max_age);
    let mut removed = 0usize;
    let Ok(entries) = fs::read_dir(args_dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(instance_id) = fname
            .strip_prefix(".craftshelf-")
            .and_then(|rest| rest.strip_suffix(".args"))
        else {
            continue;
        };
        if active_instance_ids.contains(instance_id) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                continue;
            }
        }
        let is_stale = cutoff
            .and_then(|c| meta.modified().ok().map(|m| m <= c))
            .unwrap_or(true);
        if is_stale && remove_regular_file(&path) {
            removed += 1;
        }
    }
    removed
}

pub(super) fn classify_game_exit(
    version_id: &str,
    result: &Result<Option<i32>, String>,
    user_stopped: bool,
) -> (Option<i32>, bool, String) {
    let exit_code = result.as_ref().ok().copied().flatten();
    if user_stopped {
        return (exit_code, false, format!("游戏 {version_id} 已手动停止"));
    }
    let crashed = exit_code != Some(0);
    let msg = match result {
        Ok(Some(0)) => format!("游戏 {version_id} 已正常退出"),
        Ok(Some(code)) => format!("游戏 {version_id} 异常退出（退出码 {code}），请查看日志"),
        Ok(None) => format!("游戏 {version_id} 已被强制终止"),
        Err(e) => format!("无法获取游戏 {version_id} 进程状态：{e}"),
    };
    (exit_code, crashed, msg)
}

pub struct RunningGameEntry {
    pub info: RunningGameInfo,
    pub child: Arc<Mutex<Child>>,
    pub user_stopped: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct RunningGameRegistry {
    entries: Mutex<HashMap<String, RunningGameEntry>>,
}

impl RunningGameRegistry {
    pub fn list(&self) -> Vec<RunningGameInfo> {
        self.entries
            .lock()
            .map(|m| m.values().map(|e| e.info.clone()).collect())
            .unwrap_or_default()
    }

    pub fn insert(&self, info: RunningGameInfo, child: Arc<Mutex<Child>>) {
        if let Ok(mut m) = self.entries.lock() {
            m.insert(
                info.instance_id.clone(),
                RunningGameEntry {
                    info,
                    child,
                    user_stopped: Arc::new(AtomicBool::new(false)),
                },
            );
        }
    }

    pub fn remove(&self, instance_id: &str) {
        let _ = self.remove_and_check_stopped(instance_id);
    }

    pub fn remove_and_check_stopped(&self, instance_id: &str) -> bool {
        self.entries
            .lock()
            .ok()
            .and_then(|mut m| m.remove(instance_id))
            .is_some_and(|e| e.user_stopped.load(Ordering::SeqCst))
    }

    pub fn is_user_stopped(&self, instance_id: &str) -> bool {
        self.entries
            .lock()
            .ok()
            .and_then(|m| {
                m.get(instance_id)
                    .map(|e| e.user_stopped.load(Ordering::SeqCst))
            })
            .unwrap_or(false)
    }

    pub fn stop(&self, instance_id: &str) -> AppResult<()> {
        let (child, user_stopped) = self
            .entries
            .lock()
            .map_err(|_| AppError::Other("进程注册表锁异常".into()))?
            .get(instance_id)
            .map(|e| (e.child.clone(), e.user_stopped.clone()))
            .ok_or_else(|| AppError::NotFound("该游戏实例未在运行或已退出".into()))?;
        let mut proc = child
            .lock()
            .map_err(|_| AppError::Other("游戏进程锁异常".into()))?;
        if proc.try_wait()?.is_some() {
            return Err(AppError::NotFound("该游戏实例已退出".into()));
        }
        proc.kill()?;
        // Only record user stop intent after confirming the process was still alive and kill() succeeded.
        user_stopped.store(true, Ordering::SeqCst);
        Ok(())
    }
}
