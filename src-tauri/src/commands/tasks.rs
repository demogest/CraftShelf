use crate::core::app_config::HTTP_USER_AGENT;
use crate::core::download_scheduler::{DownloadRequest, DownloadScheduler, ExpectedHash};
use crate::core::fs_safety::safe_join;
use crate::core::task_manager::{TaskItemFailure, TaskManager, TaskSnapshot};
use crate::error::{AppError, AppResult};
use crate::AppState;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tauri::State;

#[tauri::command]
pub fn list_tasks(state: State<'_, AppState>) -> AppResult<Vec<TaskSnapshot>> {
    Ok(state.task_manager.list_tasks())
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, task_id: String) -> AppResult<TaskSnapshot> {
    state.task_manager.cancel_task(&task_id)
}

#[tauri::command]
pub fn pause_task(state: State<'_, AppState>, task_id: String) -> AppResult<TaskSnapshot> {
    state.task_manager.pause_task(&task_id)
}

#[tauri::command]
pub fn resume_task(state: State<'_, AppState>, task_id: String) -> AppResult<TaskSnapshot> {
    state.task_manager.resume_task(&task_id)
}

fn persist(manager: &TaskManager, data: &Path) -> AppResult<()> {
    manager.save_resumable_state(&data.join("tasks_state.json"))
}

#[tauri::command]
pub fn dismiss_task(state: State<'_, AppState>, task_id: String) -> AppResult<bool> {
    let removed = state.task_manager.dismiss_task(&task_id)?;
    if removed {
        persist(&state.task_manager, state.storage.data_dir())?;
    }
    Ok(removed)
}

#[tauri::command]
pub fn clear_completed_tasks(state: State<'_, AppState>) -> AppResult<usize> {
    let count = state.task_manager.clear_completed();
    if count > 0 {
        persist(&state.task_manager, state.storage.data_dir())?;
    }
    Ok(count)
}

#[tauri::command]
pub async fn retry_task_failed_item(
    state: State<'_, AppState>,
    task_id: String,
    item_id: String,
) -> AppResult<TaskSnapshot> {
    let _reservation = state.storage.reserve_install()?;
    let data = state.storage.data_dir();
    let mut roots: Vec<_> = state
        .db
        .list_saved_game_roots()?
        .into_iter()
        .map(|r| PathBuf::from(r.path))
        .collect();
    if let Some(dir) = state.db.get_setting("game_mods_dir")? {
        roots.push(dir.into());
    }
    roots.extend(state.db.list_bound_mods_dirs()?);
    retry_item(
        &state.task_manager,
        &state.download_scheduler,
        data,
        &roots,
        &task_id,
        &item_id,
    )
    .await
}

fn failed_item(manager: &TaskManager, task_id: &str, item_id: &str) -> AppResult<TaskItemFailure> {
    manager
        .get_task(task_id)
        .ok_or_else(|| AppError::NotFound("任务不存在".into()))?
        .failed_items
        .into_iter()
        .find(|item| item.id == item_id)
        .ok_or_else(|| AppError::NotFound("未找到该失败项，可能已重试或清除".into()))
}

fn retry_destination(raw: Option<&str>, data: &Path, game_roots: &[PathBuf]) -> AppResult<PathBuf> {
    let invalid =
        || AppError::InvalidInput("失败项缺少安全的下载目标路径，请重新执行原任务".into());
    let path = Path::new(raw.ok_or_else(invalid)?);
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(invalid());
    }
    // Never allow a persisted task to replace the database, pointers or task state.
    let root = if let Ok(rel) = path.strip_prefix(data) {
        if !["downloads", "runtimes", "cache"]
            .iter()
            .any(|dir| rel.starts_with(dir) && rel != Path::new(dir))
        {
            return Err(invalid());
        }
        data
    } else {
        game_roots
            .iter()
            .find(|root| path.starts_with(root) && root.is_dir())
            .ok_or_else(invalid)?
            .as_path()
    };
    let rel = path
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .ok_or_else(invalid)?;
    let dest = safe_join(root, rel)?;
    if dest.is_dir() || dest.is_symlink() {
        return Err(invalid());
    }
    Ok(dest)
}

fn hashes(item: &TaskItemFailure) -> Vec<ExpectedHash> {
    [
        item.expected_sha512.clone().map(ExpectedHash::Sha512),
        item.expected_sha256.clone().map(ExpectedHash::Sha256),
        item.expected_sha1.clone().map(ExpectedHash::Sha1),
        item.expected_md5.clone().map(ExpectedHash::Md5),
    ]
    .into_iter()
    .flatten()
    .collect()
}

async fn retry_item(
    manager: &TaskManager,
    scheduler: &DownloadScheduler,
    data: &Path,
    roots: &[PathBuf],
    task_id: &str,
    item_id: &str,
) -> AppResult<TaskSnapshot> {
    let item = failed_item(manager, task_id, item_id)?;
    let url = item
        .url
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| {
            AppError::InvalidInput("失败项缺少安全的下载 URL，请重新执行原任务".into())
        })?;
    let dest = retry_destination(item.dest_path.as_deref(), data, roots)?;
    let checks = hashes(&item);
    if checks.is_empty() && item.expected_size.is_none() {
        return Err(AppError::InvalidInput(
            "失败项缺少文件大小或摘要，无法校验，请重新执行原任务".into(),
        ));
    }
    let _lock = scheduler.acquire_target_lock(&dest).await;
    if failed_item(manager, task_id, item_id)? != item {
        return Err(AppError::Conflict("失败项已变更，请刷新后重试".into()));
    }

    // The scheduler verifies one digest. Keep the old destination intact until
    // every additional digest from the original task has also been checked.
    let id = format!("retry-{}", uuid::Uuid::new_v4());
    let staged = dest.with_file_name(format!(".{id}"));
    let request = DownloadRequest {
        id: id.clone(),
        label: item.label.clone(),
        url: url.into(),
        dest_path: staged.clone(),
        expected_hash: checks.first().cloned(),
        expected_size: item.expected_size,
        verify_zip: [&dest, Path::new(&item.label)].iter().any(|p| {
            p.extension().and_then(|s| s.to_str()).is_some_and(|ext| {
                ["jar", "zip", "mrpack"]
                    .iter()
                    .any(|e| ext.eq_ignore_ascii_case(e))
            })
        }),
        ..Default::default()
    };
    let client = scheduler.build_client(HTTP_USER_AGENT)?;
    let result = scheduler
        .download(&client, request, &AtomicBool::new(false))
        .await;
    // This ephemeral staging path must never become a general retry target.
    scheduler
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    let result = (|| -> AppResult<()> {
        let out = result?;
        for hash in checks {
            if !hash.matches_all(&out.sha1, &out.md5, &out.sha256, &out.sha512) {
                return Err(AppError::InvalidInput(format!(
                    "重试文件 {} 校验失败",
                    hash.label()
                )));
            }
        }
        if failed_item(manager, task_id, item_id)? != item {
            return Err(AppError::Conflict("失败项已变更，请刷新后重试".into()));
        }
        retry_destination(item.dest_path.as_deref(), data, roots)?;
        std::fs::rename(&staged, &dest)?;
        Ok(())
    })();
    if let Err(err) = result {
        for suffix in ["", ".part", ".part.meta"] {
            let _ = std::fs::remove_file(dest.with_file_name(format!(".{id}{suffix}")));
        }
        return Err(err);
    }
    scheduler
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(item_id);
    manager.remove_failed_item(task_id, item_id)?;
    if let Err(err) = persist(manager, data) {
        // Keep the same retry available in memory if the disk snapshot is stale.
        manager.record_failed_item(task_id, item)?;
        return Err(err);
    }
    manager
        .get_task(task_id)
        .ok_or_else(|| AppError::NotFound("任务已移除".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::download_scheduler::{DownloadPolicy, ProxyMode};
    use crate::core::task_manager::{TaskSpec, TaskStatus};
    use sha2::{Digest, Sha256, Sha512};
    use std::io::{Read, Write};

    #[test]
    fn rejects_missing_unmanaged_and_traversing_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert!(retry_destination(None, dir.path(), &[]).is_err());
        for path in [
            "downloads/file",
            "tasks_state.json",
            "downloads/../craftshelf.db",
        ] {
            let dest = if path == "downloads/file" {
                PathBuf::from(path)
            } else {
                dir.path().join(path)
            };
            assert!(retry_destination(dest.to_str(), dir.path(), &[]).is_err());
        }
    }

    #[test]
    fn persisted_retry_checks_all_digests_before_replacement_and_removes_only_selected_item() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("downloads/item");
        std::fs::create_dir(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"old").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0; 4096];
                assert!(stream.read(&mut buffer).unwrap() > 0);
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nnew",
                    )
                    .unwrap();
            }
        });
        let scheduler = DownloadScheduler::new(DownloadPolicy {
            proxy_mode: ProxyMode::Direct,
            max_retries: 0,
            ..Default::default()
        })
        .with_allow_http_loopback(true);
        let first = TaskManager::new();
        let task = first
            .start_task(
                None,
                TaskSpec {
                    kind: "download".into(),
                    title: "test".into(),
                    label: "test".into(),
                    total: 2,
                    exclusive_key: None,
                    cancellable: false,
                    pausable: false,
                    initial_status: TaskStatus::Running,
                },
            )
            .unwrap();
        let mut item = TaskItemFailure {
            id: "one".into(),
            label: "file".into(),
            url: Some(url),
            dest_path: Some(dest.display().to_string()),
            expected_size: Some(3),
            expected_sha512: Some(hex::encode(Sha512::digest(b"new"))),
            expected_sha256: Some("00".repeat(32)),
            expected_sha1: None,
            expected_md5: None,
            retryable: true,
            attempts: 1,
            error_code: "TIMEOUT".into(),
            error_message: "timeout".into(),
        };
        task.record_failed_item(item.clone());
        task.record_failed_item(TaskItemFailure {
            id: "two".into(),
            url: None,
            ..item.clone()
        });
        task.finish_failed("TIMEOUT", "timeout");
        persist(&first, dir.path()).unwrap();
        let restore = || {
            let manager = TaskManager::new();
            assert_eq!(
                manager
                    .load_resumable_state(&dir.path().join("tasks_state.json"), 86400)
                    .unwrap(),
                1
            );
            manager
        };
        let manager = restore();
        let retry = |id| {
            tauri::async_runtime::block_on(retry_item(
                &manager,
                &scheduler,
                dir.path(),
                &[],
                task.task_id(),
                id,
            ))
        };
        assert!(retry("two").unwrap_err().to_string().contains("URL"));
        assert!(retry("one").unwrap_err().to_string().contains("SHA-256"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        assert_eq!(manager.list_failed_items(None).len(), 2);
        item.expected_sha256 = Some(hex::encode(Sha256::digest(b"new")));
        manager.record_failed_item(task.task_id(), item).unwrap();
        let updated = retry("one").unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert_eq!(updated.failed_items.len(), 1);
        assert_eq!(restore().list_failed_items(None)[0].1.id, "two");
    }
}
