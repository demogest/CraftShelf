//! Process-wide task registry. Keep one handle alive for the lifetime of the
//! worker (share it via Arc for parallel downloads). Only the manager changes
//! control flags; legacy workers may read them without taking the registry lock.

use crate::error::{AppError, AppResult};
use crate::models::ProgressEvent;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{async_runtime, AppHandle, Emitter, Url};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Queued,
    Running,
    Verifying,
    Committing,
    Paused,
    Completed,
    Cancelled,
    Failed,
}

impl TaskStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Verifying => "verifying",
            Self::Committing => "committing",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    fn allows(self, next: Self) -> bool {
        use TaskStatus::*;
        match self {
            Completed | Cancelled | Failed => false,
            Committing => matches!(next, Committing | Completed | Failed),
            Paused => next.is_terminal() || matches!(next, Running | Paused),
            Queued | Running | Verifying => next != Queued || self == Queued,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskSpec {
    pub kind: String,
    pub title: String,
    pub label: String,
    pub total: usize,
    pub exclusive_key: Option<String>,
    pub cancellable: bool,
    pub pausable: bool,
    pub initial_status: TaskStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskItemFailure {
    pub id: String,
    pub label: String,
    #[serde(default, with = "redacted_url")]
    pub url: Option<String>,
    pub dest_path: Option<String>,
    pub expected_size: Option<u64>,
    pub expected_sha256: Option<String>,
    pub expected_sha512: Option<String>,
    pub expected_sha1: Option<String>,
    pub expected_md5: Option<String>,
    pub error_code: String,
    pub error_message: String,
    pub retryable: bool,
    pub attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskSnapshot {
    pub task_id: String,
    pub kind: String,
    pub title: String,
    pub status: TaskStatus,
    pub current: usize,
    pub total: usize,
    pub label: String,
    pub stage: Option<String>,
    pub detail: Option<String>,
    pub speed_bps: Option<u64>,
    pub cancellable: bool,
    pub pausable: bool,
    pub exclusive_key: Option<String>,
    pub failed_items: Vec<TaskItemFailure>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

impl TaskSnapshot {
    fn progress_event(&self) -> ProgressEvent {
        ProgressEvent {
            task_id: Some(self.task_id.clone()),
            task: self.kind.clone(),
            status: Some(self.status.as_str().into()),
            cancellable: Some(self.cancellable),
            current: self.current,
            total: self.total,
            label: self.label.clone(),
            stage: self.stage.clone(),
            detail: self.detail.clone(),
        }
    }
}

#[derive(Clone, Default)]
struct Signals {
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
}

struct Entry {
    snapshot: TaskSnapshot,
    app: Option<AppHandle>,
    signals: Signals,
    waiters: Vec<async_runtime::Sender<()>>,
}

impl Entry {
    fn transition(&mut self, status: TaskStatus) -> AppResult<()> {
        use TaskStatus::*;
        let task = &mut self.snapshot;
        if !task.status.allows(status) || (status == Paused && !task.pausable) {
            return Err(AppError::InvalidInput("当前任务状态不允许此操作".into()));
        }
        if task.status != Committing
            && self.signals.cancel.load(Ordering::Acquire)
            && !matches!(status, Cancelled | Failed)
        {
            return Err(AppError::Cancelled("任务已取消".into()));
        }
        self.signals
            .pause
            .store(status == Paused, Ordering::Release);
        if status == Cancelled {
            self.signals.cancel.store(true, Ordering::Release);
            task.error_code = Some("CANCELLED".into());
        }
        if status == Committing || status.is_terminal() {
            task.cancellable = false;
            task.pausable = false;
        }
        if status.is_terminal() || status == Paused {
            task.speed_bps = None;
        }
        task.status = status;
        Ok(())
    }

    fn fail(&mut self, code: String, message: String) -> AppResult<()> {
        self.transition(TaskStatus::Failed)?;
        self.snapshot.label = message.clone();
        self.snapshot.error_code = Some(code);
        self.snapshot.error_message = Some(message);
        Ok(())
    }
}

#[derive(Default)]
struct TaskRegistryInner {
    tasks: HashMap<String, Entry>,
    // Queue under the state lock, dispatch outside it. A listener may call
    // back into the manager, or a worker may finish during a cancel event.
    events: VecDeque<(AppHandle, String, Option<Box<TaskSnapshot>>)>,
    emitting: bool,
}

impl TaskRegistryInner {
    fn holder(&self, key: &str) -> Option<&TaskSnapshot> {
        self.tasks
            .values()
            .map(|e| &e.snapshot)
            .find(|s| !s.status.is_terminal() && s.exclusive_key.as_deref() == Some(key))
    }

    fn updated(&mut self, task_id: &str) {
        let entry = &self.tasks[task_id];
        if let Some(app) = &entry.app {
            self.events.push_back((
                app.clone(),
                task_id.into(),
                Some(Box::new(entry.snapshot.clone())),
            ));
        }
    }

    fn remove(&mut self, task_id: &str) {
        if let Some(app) = self.tasks.remove(task_id).and_then(|e| e.app) {
            self.events.push_back((app, task_id.into(), None));
        }
    }
}

#[derive(Clone, Default)]
pub struct TaskManager {
    inner: Arc<Mutex<TaskRegistryInner>>,
    // Serialize checkpoint writes and TTL cleanup without blocking live updates.
    persistence: Arc<Mutex<()>>,
}

#[must_use = "dropping the handle ends the task"]
pub struct TaskHandle {
    manager: TaskManager,
    id: String,
    signals: Signals,
}

impl std::fmt::Debug for TaskHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskHandle")
            .field("task_id", &self.id)
            .finish_non_exhaustive()
    }
}

impl TaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, TaskRegistryInner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn emit_pending(&self) {
        let mut inner = self.lock();
        if inner.emitting {
            return;
        }
        inner.emitting = true;
        while let Some((app, id, update)) = inner.events.pop_front() {
            drop(inner);
            if let Some(snapshot) = update {
                let _ = app.emit("task-updated", &*snapshot);
                let _ = app.emit("task-progress", snapshot.progress_event());
            } else {
                let _ = app.emit("task-removed", id);
            }
            inner = self.lock();
        }
        inner.emitting = false;
    }

    pub fn start_task(&self, app: Option<AppHandle>, spec: TaskSpec) -> AppResult<TaskHandle> {
        if spec.initial_status.is_terminal()
            || (spec.initial_status == TaskStatus::Paused && !spec.pausable)
            || spec.kind.trim().is_empty()
        {
            return Err(AppError::InvalidInput("无效的任务类型或初始状态".into()));
        }
        let mut inner = self.lock();
        if let Some(key) = &spec.exclusive_key {
            if inner.holder(key).is_some() {
                return Err(AppError::Conflict("同一目标已有任务在执行".into()));
            }
        }
        let id = Uuid::new_v4().to_string();
        let timestamp = now();
        let signals = Signals::default();
        let mut entry = Entry {
            snapshot: TaskSnapshot {
                task_id: id.clone(),
                kind: spec.kind,
                title: spec.title,
                status: TaskStatus::Queued,
                current: 0,
                total: spec.total,
                label: spec.label,
                stage: None,
                detail: None,
                speed_bps: None,
                cancellable: spec.cancellable,
                pausable: spec.pausable,
                exclusive_key: spec.exclusive_key,
                failed_items: Vec::new(),
                error_code: None,
                error_message: None,
                created_at: timestamp.clone(),
                updated_at: timestamp,
                finished_at: None,
            },
            app,
            signals: signals.clone(),
            waiters: Vec::new(),
        };
        entry.transition(spec.initial_status)?;
        inner.tasks.insert(id.clone(), entry);
        inner.updated(&id);
        drop(inner);
        self.emit_pending();
        Ok(TaskHandle {
            manager: self.clone(),
            id,
            signals,
        })
    }

    pub fn list_tasks(&self) -> Vec<TaskSnapshot> {
        let mut tasks: Vec<_> = self
            .lock()
            .tasks
            .values()
            .map(|e| e.snapshot.clone())
            .collect();
        tasks.sort_by(|a, b| {
            a.status
                .is_terminal()
                .cmp(&b.status.is_terminal())
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        tasks
    }

    pub fn get_task(&self, task_id: &str) -> Option<TaskSnapshot> {
        self.lock().tasks.get(task_id).map(|e| e.snapshot.clone())
    }

    fn update(
        &self,
        task_id: &str,
        change: impl FnOnce(&mut Entry) -> AppResult<()>,
    ) -> AppResult<TaskSnapshot> {
        let mut inner = self.lock();
        let entry = inner
            .tasks
            .get_mut(task_id)
            .ok_or_else(|| AppError::NotFound("任务不存在".into()))?;
        change(entry)?;
        let task = &mut entry.snapshot;
        task.updated_at = now();
        if task.status.is_terminal() && task.finished_at.is_none() {
            task.finished_at = Some(task.updated_at.clone());
        }
        let snapshot = task.clone();
        let waiters = if task.status != TaskStatus::Paused {
            std::mem::take(&mut entry.waiters)
        } else {
            Vec::new()
        };
        inner.updated(task_id);
        drop(inner);
        drop(waiters); // Closing every channel wakes all workers, even before their first poll.
        self.emit_pending();
        Ok(snapshot)
    }

    pub fn cancel_task(&self, task_id: &str) -> AppResult<TaskSnapshot> {
        self.update(task_id, |entry| {
            let task = &mut entry.snapshot;
            if task.status == TaskStatus::Committing {
                return Err(AppError::InvalidInput("提交阶段无法取消任务".into()));
            }
            if !task.cancellable {
                return Err(AppError::InvalidInput("当前任务不可取消".into()));
            }
            entry.signals.cancel.store(true, Ordering::Release);
            if matches!(task.status, TaskStatus::Queued | TaskStatus::Paused) {
                task.label = "已取消".into();
                entry.transition(TaskStatus::Cancelled)?;
            } else {
                // Retain exclusivity until the running worker acknowledges cancellation.
                task.cancellable = false;
                task.pausable = false;
            }
            Ok(())
        })
    }

    pub fn cancel_by_exclusive_key(&self, exclusive_key: &str) -> AppResult<bool> {
        let id = self.lock().holder(exclusive_key).map(|s| s.task_id.clone());
        match id {
            Some(id) => self.cancel_task(&id).map(|_| true),
            None => Ok(false),
        }
    }

    pub fn pause_task(&self, task_id: &str) -> AppResult<TaskSnapshot> {
        self.update(task_id, |entry| {
            if entry.snapshot.status == TaskStatus::Committing {
                return Err(AppError::InvalidInput("提交阶段无法暂停任务".into()));
            }
            entry.transition(TaskStatus::Paused)
        })
    }

    pub fn resume_task(&self, task_id: &str) -> AppResult<TaskSnapshot> {
        self.update(task_id, |entry| {
            if entry.snapshot.status != TaskStatus::Paused {
                return Err(AppError::InvalidInput("任务未暂停".into()));
            }
            entry.transition(TaskStatus::Running)
        })
    }

    pub fn dismiss_task(&self, task_id: &str) -> AppResult<bool> {
        let mut inner = self.lock();
        let Some(entry) = inner.tasks.get(task_id) else {
            return Ok(false);
        };
        if !entry.snapshot.status.is_terminal() {
            return Err(AppError::InvalidInput("无法移除进行中的任务".into()));
        }
        inner.remove(task_id);
        drop(inner);
        self.emit_pending();
        Ok(true)
    }

    pub fn clear_completed(&self) -> usize {
        let mut inner = self.lock();
        let ids: Vec<_> = inner
            .tasks
            .values()
            .filter(|e| e.snapshot.status.is_terminal())
            .map(|e| e.snapshot.task_id.clone())
            .collect();
        for id in &ids {
            inner.remove(id);
        }
        drop(inner);
        self.emit_pending();
        ids.len()
    }

    pub fn record_failed_item(&self, task_id: &str, mut item: TaskItemFailure) -> AppResult<()> {
        item.sanitize();
        self.update(task_id, |entry| {
            let items = &mut entry.snapshot.failed_items;
            if let Some(existing) = items.iter_mut().find(|f| f.id == item.id) {
                *existing = item;
            } else {
                items.push(item);
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn remove_failed_item(
        &self,
        task_id: &str,
        item_id: &str,
    ) -> AppResult<Option<TaskItemFailure>> {
        let mut removed = None;
        self.update(task_id, |entry| {
            let items = &mut entry.snapshot.failed_items;
            removed = items
                .iter()
                .position(|f| f.id == item_id)
                .map(|idx| items.remove(idx));
            Ok(())
        })?;
        Ok(removed)
    }

    pub fn list_failed_items(&self, task_id: Option<&str>) -> Vec<(String, TaskItemFailure)> {
        let inner = self.lock();
        let mut items = Vec::new();
        for (id, entry) in &inner.tasks {
            if task_id.is_none_or(|filter| filter == id) {
                items.extend(
                    entry
                        .snapshot
                        .failed_items
                        .iter()
                        .map(|f| (id.clone(), f.clone())),
                );
            }
        }
        items
    }
}

impl TaskHandle {
    pub fn task_id(&self) -> &str {
        &self.id
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.signals.cancel.clone()
    }

    pub fn pause_flag(&self) -> Arc<AtomicBool> {
        self.signals.pause.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.signals.cancel.load(Ordering::Acquire)
    }

    pub fn is_paused(&self) -> bool {
        self.signals.pause.load(Ordering::Acquire)
    }

    pub async fn wait_if_paused(&self) -> AppResult<()> {
        loop {
            // Check and subscribe in one critical section to avoid missed wakeups.
            let mut rx = {
                let mut inner = self.manager.lock();
                if self.is_cancelled() {
                    return Err(AppError::Cancelled("任务已取消".into()));
                }
                if !self.is_paused() {
                    return Ok(());
                }
                let entry = inner
                    .tasks
                    .get_mut(&self.id)
                    .ok_or_else(|| AppError::NotFound("任务不存在".into()))?;
                let (tx, rx) = async_runtime::channel(1);
                entry.waiters.retain(|w| !w.is_closed());
                entry.waiters.push(tx);
                rx
            };
            let _ = rx.recv().await;
        }
    }

    /// Use this checked form before irreversible work. A concurrent pause or
    /// cancellation that wins the registry lock prevents entry into commit.
    pub fn try_set_status(&self, status: TaskStatus, label: Option<String>) -> AppResult<()> {
        self.manager.update(&self.id, |entry| {
            entry.transition(status)?;
            if let Some(label) = label {
                entry.snapshot.label = label;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn set_status(&self, status: TaskStatus, label: Option<String>) {
        let _ = self.try_set_status(status, label);
    }

    pub fn set_progress(
        &self,
        current: usize,
        total: usize,
        label: impl Into<String>,
        stage: Option<String>,
        detail: Option<String>,
        speed_bps: Option<u64>,
    ) {
        let label = label.into();
        let _ = self.manager.update(&self.id, |entry| {
            let task = &mut entry.snapshot;
            if task.status.is_terminal() || self.is_cancelled() {
                return Err(AppError::InvalidInput("任务已结束".into()));
            }
            task.current = current;
            task.total = total;
            task.label = label;
            task.stage = stage;
            task.detail = detail;
            if task.status != TaskStatus::Paused {
                task.speed_bps = speed_bps;
            }
            Ok(())
        });
    }

    pub fn emit_progress_event(&self, evt: ProgressEvent) {
        // Never let a legacy callback change identity or undo a pause/commit.
        self.set_progress(
            evt.current,
            evt.total,
            evt.label,
            evt.stage,
            evt.detail,
            None,
        );
    }

    pub fn record_failed_item(&self, item: TaskItemFailure) {
        let _ = self.manager.record_failed_item(&self.id, item);
    }

    pub fn finish_ok(&self, label: impl Into<String>) {
        if let Err(AppError::Cancelled(_)) =
            self.try_set_status(TaskStatus::Completed, Some(label.into()))
        {
            self.finish_cancelled("已取消");
        }
    }

    pub fn finish_result<T>(&self, result: &AppResult<T>, ok_label: impl Into<String>) {
        match result {
            Ok(_) => self.finish_ok(ok_label),
            Err(err) => {
                let dto = err.to_dto();
                if dto.code == "CANCELLED" {
                    self.finish_cancelled(dto.message);
                } else {
                    self.finish_failed(dto.code, dto.message);
                }
            }
        }
    }

    pub fn finish_cancelled(&self, label: impl Into<String>) {
        self.set_status(TaskStatus::Cancelled, Some(label.into()));
    }

    pub fn finish_failed(&self, error_code: impl Into<String>, error_message: impl Into<String>) {
        let code = error_code.into();
        let message = error_message.into();
        let _ = self
            .manager
            .update(&self.id, |entry| entry.fail(code, message));
    }
}

impl Drop for TaskHandle {
    fn drop(&mut self) {
        // Decide under the same lock as cancel_task. A completed task rejects
        // the transition before any of its fields can be overwritten.
        let _ = self.manager.update(&self.id, |entry| {
            if self.is_cancelled() && entry.snapshot.status != TaskStatus::Committing {
                entry.transition(TaskStatus::Cancelled)?;
                entry.snapshot.label = "已取消".into();
                Ok(())
            } else {
                entry.fail("TASK_INTERRUPTED".into(), "任务意外中断".into())
            }
        });
    }
}

// Reject the entire URL when stripping credentials or a signature could turn
// it into a different request. Even unknown query parameters are private.
fn sanitize_persisted_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || raw.contains(['\\', '@'])
        || !safe_metadata(url.path())
    {
        return None;
    }
    Some(url.into())
}

// Protect direct IPC/JSON uses as well as items admitted to the registry.
mod redacted_url {
    use super::sanitize_persisted_url;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(
        url: &Option<String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        url.as_deref()
            .and_then(sanitize_persisted_url)
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<String>, D::Error> {
        let url = Option::<String>::deserialize(deserializer)?;
        Ok(url.as_deref().and_then(sanitize_persisted_url))
    }
}

fn safe_metadata(value: &str) -> bool {
    let Ok(decoded) = percent_encoding::percent_decode_str(value).decode_utf8() else {
        return false;
    };
    let lower = decoded.to_ascii_lowercase();
    !lower.contains(['?', '#', '=', '@', '&', '%'])
        && !lower.contains("://")
        && !lower.chars().any(char::is_control)
        && ![
            "token",
            "secret",
            "password",
            "passwd",
            "bearer",
            "basic ",
            "authorization",
            "credential",
            "signature",
            "api_key",
            "apikey",
            "api-key",
            "cookie",
            "session",
            "/auth/",
            "/jwt/",
            "/sign/",
            "/hmac/",
            "/key/",
            "/sig/",
            "/eyj",
        ]
        .iter()
        .any(|key| lower.contains(key))
}

impl TaskItemFailure {
    fn sanitize(&mut self) {
        self.url = self.url.as_deref().and_then(sanitize_persisted_url);
        if !safe_metadata(&self.error_message) {
            self.error_message = "下载失败".into();
        }
        if !safe_metadata(&self.label) {
            self.label = "下载项".into();
        }
    }

    fn prepare_for_disk(&mut self) -> bool {
        self.sanitize();
        // Free-form diagnostics can contain arbitrary server responses.
        self.error_message.clear();
        if !safe_metadata(&self.error_code) {
            self.error_code = "DOWNLOAD_FAILED".into();
        }
        if !safe_metadata(&self.id) || self.dest_path.as_deref().is_some_and(|s| !safe_metadata(s))
        {
            return false;
        }
        // Never weaken a retry's integrity checks by silently deleting a digest.
        [
            &self.expected_sha256,
            &self.expected_sha512,
            &self.expected_sha1,
            &self.expected_md5,
        ]
        .into_iter()
        .flatten()
        .all(|s| s.bytes().all(|byte| byte.is_ascii_hexdigit()))
    }
}

/// Only retry metadata crosses the restart boundary. No runtime handles,
/// exclusive keys, login data, free-form task labels or diagnostic details.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResumeRecord {
    task_id: String,
    kind: String,
    status: TaskStatus,
    error_code: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    current: usize,
    total: usize,
    failed_items: Vec<TaskItemFailure>,
}

impl ResumeRecord {
    fn sanitize(&mut self) -> bool {
        self.failed_items
            .retain_mut(TaskItemFailure::prepare_for_disk);
        self.error_code = self.error_code.take().filter(|code| {
            safe_metadata(code)
                && code
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        });
        self.kind != "ms-login"
            && safe_metadata(&self.kind)
            && Uuid::parse_str(&self.task_id)
                .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == self.task_id)
    }

    fn from_task(task: TaskSnapshot) -> Option<Self> {
        if task.status.is_terminal()
            && task.failed_items.is_empty()
            && task.error_code.as_deref() != Some("TASK_INTERRUPTED")
        {
            return None;
        }
        let mut record = Self {
            task_id: task.task_id,
            kind: task.kind,
            status: task.status,
            error_code: task.error_code,
            created_at: task.created_at.parse().ok()?,
            updated_at: task.updated_at.parse().ok()?,
            current: task.current,
            total: task.total,
            failed_items: task.failed_items,
        };
        record.sanitize().then_some(record)
    }

    fn into_entry(self) -> Entry {
        // A previous process has no living worker. Never leave a phantom
        // active task or replay a commit. Retry via a newly started task.
        let updated_at = self.updated_at.to_rfc3339_opts(SecondsFormat::Nanos, true);
        let (status, label, error_code) = match self.status {
            TaskStatus::Completed => (TaskStatus::Completed, "已完成", None),
            TaskStatus::Cancelled => (TaskStatus::Cancelled, "已取消", Some("CANCELLED".into())),
            TaskStatus::Failed if self.error_code.as_deref() != Some("TASK_INTERRUPTED") => {
                (TaskStatus::Failed, "任务失败", self.error_code)
            }
            _ => (
                TaskStatus::Failed,
                "上次任务已中断",
                Some("TASK_INTERRUPTED".into()),
            ),
        };
        Entry {
            app: None,
            signals: Signals::default(),
            waiters: Vec::new(),
            snapshot: TaskSnapshot {
                task_id: self.task_id,
                title: self.kind.clone(),
                kind: self.kind,
                status,
                current: self.current,
                total: self.total,
                label: label.into(),
                stage: None,
                detail: None,
                speed_bps: None,
                cancellable: false,
                pausable: false,
                exclusive_key: None,
                failed_items: self.failed_items,
                error_code,
                error_message: (status == TaskStatus::Failed).then(|| label.into()),
                created_at: self.created_at.to_rfc3339_opts(SecondsFormat::Nanos, true),
                updated_at: updated_at.clone(),
                finished_at: Some(updated_at),
            },
        }
    }
}

fn write_records(path: &Path, records: &[ResumeRecord]) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> AppResult<()> {
        file.write_all(&serde_json::to_vec(records)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

impl TaskManager {
    pub fn save_resumable_state(&self, path: &Path) -> AppResult<()> {
        let _guard = self.persistence.lock().unwrap_or_else(|e| e.into_inner());
        let records: Vec<_> = self
            .list_tasks()
            .into_iter()
            .filter_map(ResumeRecord::from_task)
            .collect();
        write_records(path, &records)
    }

    pub fn load_resumable_state(&self, path: &Path, max_age_secs: i64) -> AppResult<usize> {
        let _guard = self.persistence.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };
        let mut records: Vec<ResumeRecord> = serde_json::from_slice(&bytes)?;
        let now = Utc::now();
        records.retain_mut(|r| {
            r.created_at <= r.updated_at
                && r.updated_at <= now
                && (now - r.updated_at).num_seconds() < max_age_secs
                && r.sanitize()
        });
        if serde_json::to_vec(&records)? != bytes {
            write_records(path, &records)?;
        }
        let mut inner = self.lock();
        let before = inner.tasks.len();
        for record in records {
            inner
                .tasks
                .entry(record.task_id.clone())
                .or_insert_with(|| record.into_entry());
        }
        Ok(inner.tasks.len() - before)
    }
}

#[cfg(test)]
mod tests {
    use super::TaskStatus::*;
    use super::*;
    use futures_util::task::{waker, ArcWake};
    use std::future::Future;
    use std::sync::atomic::AtomicUsize;
    use std::task::{Context, Poll};
    use tempfile::tempdir;

    fn spec(status: TaskStatus) -> TaskSpec {
        TaskSpec {
            kind: "market-install".into(),
            title: "安装".into(),
            label: "准备".into(),
            total: 5,
            exclusive_key: None,
            cancellable: true,
            pausable: true,
            initial_status: status,
        }
    }

    fn exclusive(status: TaskStatus) -> TaskSpec {
        TaskSpec {
            exclusive_key: Some("instance:a".into()),
            ..spec(status)
        }
    }

    fn item(id: &str) -> TaskItemFailure {
        TaskItemFailure {
            id: id.into(),
            label: "mod.jar".into(),
            url: Some("https://example.org/mod.jar".into()),
            dest_path: Some("mods/mod.jar".into()),
            expected_size: Some(1024),
            expected_sha256: Some("aa".repeat(32)),
            expected_sha512: Some("bb".repeat(64)),
            expected_sha1: Some("cc".repeat(20)),
            expected_md5: Some("dd".repeat(16)),
            error_code: "NETWORK_TIMEOUT".into(),
            error_message: "超时".into(),
            retryable: true,
            attempts: 1,
        }
    }

    #[test]
    fn transition_matrix_and_wire_names() {
        let states = [
            Queued, Running, Verifying, Committing, Paused, Completed, Cancelled, Failed,
        ];
        let names = [
            "queued",
            "running",
            "verifying",
            "committing",
            "paused",
            "completed",
            "cancelled",
            "failed",
        ];
        for (i, from) in states.into_iter().enumerate() {
            assert_eq!(serde_json::to_value(from).unwrap(), names[i]);
            assert_eq!(from.as_str(), names[i]);
            assert_eq!(from.is_terminal(), i >= 5);
            let m = TaskManager::new();
            if from.is_terminal() {
                assert!(m.start_task(None, spec(from)).is_err());
            }
            for to in states {
                let h = m.start_task(None, spec(Queued)).unwrap();
                h.try_set_status(from, None).unwrap();
                let allowed = match from {
                    Queued => true,
                    Running | Verifying => to != Queued,
                    Committing => matches!(to, Committing | Completed | Failed),
                    Paused => matches!(to, Paused | Running | Completed | Failed | Cancelled),
                    Completed | Failed | Cancelled => false,
                };
                assert_eq!(
                    h.try_set_status(to, None).is_ok(),
                    allowed,
                    "{from:?} -> {to:?}"
                );
                let task = m.get_task(h.task_id()).unwrap();
                assert_eq!(task.status, if allowed { to } else { from });
                assert_eq!(task.finished_at.is_some(), task.status.is_terminal());
                assert_eq!(h.is_paused(), task.status == Paused);
                assert_eq!(h.is_cancelled(), task.status == Cancelled);
            }
        }
    }

    #[test]
    fn lifecycle_and_legacy_bridge_keep_authoritative_fields() {
        let m = TaskManager::new();
        let h = m.start_task(None, spec(Queued)).unwrap();
        let id = h.task_id();
        assert_eq!(Uuid::parse_str(id).unwrap().get_version_num(), 4);
        let first = m.get_task(id).unwrap();
        assert_eq!(first.progress_event().status.as_deref(), Some("queued"));
        assert_eq!(first.progress_event().cancellable, Some(true));
        h.set_status(Running, None);
        h.set_progress(2, 3, "下载", None, None, Some(4096));
        assert_eq!(m.get_task(id).unwrap().speed_bps, Some(4096));
        h.set_status(Verifying, Some("校验".into()));
        assert_eq!(m.get_task(id).unwrap().label, "校验");
        h.set_status(Committing, None);
        h.emit_progress_event(
            ProgressEvent::new("wrong", 3, 3, "已写入")
                .with_task_id("wrong")
                .with_cancellable(true)
                .with_status("running")
                .with_stage("write")
                .with_detail(Some("mod.jar".into())),
        );
        let task = m.get_task(id).unwrap();
        let event = task.progress_event();
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            serde_json::json!({
                "taskId": id, "task": "market-install", "cancellable": false,
                "status": "committing", "current": 3, "total": 3, "label": "已写入",
                "stage": "write", "detail": "mod.jar"
            })
        );
        h.finish_result(&Ok(()), "完成");
        let done = m.get_task(id).unwrap();
        assert_eq!(done.status, Completed);
        assert_eq!(done.label, "完成");
        assert!(!done.cancellable && !done.pausable);
        assert!(done.created_at.parse::<DateTime<Utc>>().is_ok());
        assert_eq!(done.finished_at.as_deref(), Some(done.updated_at.as_str()));
        h.finish_failed("LATE", "late");
        h.set_progress(0, 0, "", None, None, None);
        assert!(m.cancel_task(id).is_err());
        assert!(m.pause_task(id).is_err());
        assert!(m.resume_task(id).is_err());
        assert_eq!(m.get_task(id).unwrap(), done);
    }

    #[test]
    fn commit_is_irreversible_and_rejects_both_controls() {
        let m = TaskManager::new();
        for initial in [Running, Committing] {
            let h = m.start_task(None, exclusive(initial)).unwrap();
            let id = h.task_id();
            h.set_status(Committing, None);
            let task = m.get_task(id).unwrap();
            assert!(!task.cancellable && !task.pausable);
            assert!(m.cancel_task(id).unwrap_err().to_string().contains("提交"));
            assert!(m.cancel_by_exclusive_key("instance:a").is_err());
            assert!(m.pause_task(id).unwrap_err().to_string().contains("提交"));
            assert!(m.resume_task(id).is_err());
            h.set_status(Running, None);
            h.finish_cancelled("late");
            assert_eq!(m.get_task(id).unwrap(), task);
            assert!(!h.is_cancelled() && !h.is_paused());
            h.finish_failed("WRITE", "无法写入");
            assert_eq!(m.get_task(id).unwrap().status, Failed);
        }
    }

    #[test]
    fn unsupported_controls_and_missing_ids() {
        let m = TaskManager::new();
        let locked = TaskSpec {
            cancellable: false,
            pausable: false,
            ..spec(Running)
        };
        assert!(m
            .start_task(
                None,
                TaskSpec {
                    initial_status: Paused,
                    ..locked.clone()
                }
            )
            .is_err());
        let h = m.start_task(None, locked).unwrap();
        assert!(m.cancel_task(h.task_id()).is_err());
        assert!(m.pause_task(h.task_id()).is_err());
        assert!(m.resume_task(h.task_id()).is_err());
        assert!(matches!(
            m.cancel_task("missing"),
            Err(AppError::NotFound(_))
        ));
        assert!(!m.cancel_by_exclusive_key("missing").unwrap());
        assert!(!m.dismiss_task("missing").unwrap());
        assert!(m.record_failed_item("missing", item("a")).is_err());
        assert!(m.remove_failed_item("missing", "a").is_err());
    }

    #[derive(Default)]
    struct WakeCount(AtomicUsize);

    impl ArcWake for WakeCount {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            arc_self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn pause_resume_and_cancel_notify_every_subscriber() {
        for initial in [Queued, Running, Verifying, Paused] {
            let m = TaskManager::new();
            let h = m.start_task(None, spec(initial)).unwrap();
            let id = h.task_id();
            let pause = h.pause_flag();
            let cancel = h.cancel_flag();
            let count = Arc::new(WakeCount::default());
            let waker = waker(count.clone());
            let mut cx = Context::from_waker(&waker);
            assert_eq!(m.pause_task(id).unwrap().status, Paused);
            assert!(pause.load(Ordering::Acquire));
            assert!(h.try_set_status(Committing, None).is_err());
            let mut a = Box::pin(h.wait_if_paused());
            let mut b = Box::pin(h.wait_if_paused());
            assert!(a.as_mut().poll(&mut cx).is_pending());
            assert!(b.as_mut().poll(&mut cx).is_pending());
            assert_eq!(m.resume_task(id).unwrap().status, Running);
            assert_eq!(count.0.load(Ordering::Relaxed), 2);
            assert!(!pause.load(Ordering::Acquire));
            assert!(matches!(a.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
            // Paused again before b gets scheduled. It must re-subscribe.
            m.pause_task(id).unwrap();
            assert!(b.as_mut().poll(&mut cx).is_pending());
            assert_eq!(m.cancel_task(id).unwrap().status, Cancelled);
            assert_eq!(count.0.load(Ordering::Relaxed), 3);
            assert!(cancel.load(Ordering::Acquire) && !pause.load(Ordering::Acquire));
            assert!(matches!(
                b.as_mut().poll(&mut cx),
                Poll::Ready(Err(AppError::Cancelled(_)))
            ));
        }
    }

    #[test]
    fn cancellation_prevents_commit_and_drop_releases_key() {
        let m = TaskManager::new();
        for state in [Queued, Running, Verifying, Paused] {
            let h = m.start_task(None, exclusive(state)).unwrap();
            let id = h.task_id().to_owned();
            assert!(matches!(
                m.start_task(None, exclusive(state)),
                Err(AppError::Conflict(_))
            ));
            assert!(m.cancel_by_exclusive_key("instance:a").unwrap());
            assert!(h.is_cancelled());
            assert!(h.try_set_status(Committing, None).is_err());
            if matches!(state, Running | Verifying) {
                assert_eq!(m.get_task(&id).unwrap().status, state);
                assert!(m.start_task(None, exclusive(state)).is_err());
            } else {
                assert_eq!(m.get_task(&id).unwrap().status, Cancelled);
            }
            drop(h);
            assert_eq!(m.get_task(&id).unwrap().status, Cancelled);
        }
        let h = m.start_task(None, exclusive(Running)).unwrap();
        let id = h.task_id().to_owned();
        drop(h);
        let task = m.get_task(&id).unwrap();
        assert_eq!(task.status, Failed);
        assert_eq!(task.error_message.as_deref(), Some("任务意外中断"));
        let next = m.start_task(None, exclusive(Running)).unwrap();
        m.cancel_task(next.task_id()).unwrap();
        next.finish_ok("late");
        assert_eq!(m.get_task(next.task_id()).unwrap().status, Cancelled);
    }

    #[test]
    fn cancel_and_commit_can_never_both_win() {
        for _ in 0..16 {
            let m = TaskManager::new();
            let h = m.start_task(None, exclusive(Verifying)).unwrap();
            let id = h.task_id().to_owned();
            let gate = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                let cancel = scope.spawn(|| {
                    gate.wait();
                    m.cancel_task(&id).is_ok()
                });
                gate.wait();
                let committing = h.try_set_status(Committing, None).is_ok();
                assert_ne!(committing, cancel.join().unwrap());
                assert_eq!(h.is_cancelled(), !committing);
                assert!(m.start_task(None, exclusive(Running)).is_err());
            });
            let cancelled = h.is_cancelled();
            drop(h);
            assert_eq!(
                m.get_task(&id).unwrap().status,
                if cancelled { Cancelled } else { Failed }
            );
            assert!(!m.cancel_by_exclusive_key("instance:a").unwrap());
        }
    }

    #[test]
    fn late_legacy_flag_cannot_strand_a_dropped_commit() {
        let m = TaskManager::new();
        let h = m.start_task(None, exclusive(Committing)).unwrap();
        let id = h.task_id().to_owned();
        h.cancel_flag().store(true, Ordering::Release);
        drop(h);
        let task = m.get_task(&id).unwrap();
        assert_eq!(task.status, Failed);
        assert_eq!(task.error_code.as_deref(), Some("TASK_INTERRUPTED"));
        assert!(!m.cancel_by_exclusive_key("instance:a").unwrap());
    }

    #[test]
    fn concurrent_starts_have_one_owner_and_isolated_controls() {
        let m = TaskManager::new();
        let barrier = Arc::new(std::sync::Barrier::new(6));
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let m = m.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    m.start_task(None, exclusive(Running)).ok()
                })
            })
            .collect();
        let winners: Vec<_> = threads
            .into_iter()
            .filter_map(|t| t.join().unwrap())
            .collect();
        assert_eq!(winners.len(), 1);
        let other = m.start_task(None, spec(Running)).unwrap();
        m.cancel_task(winners[0].task_id()).unwrap();
        assert!(!other.is_cancelled());
        assert_eq!(m.list_tasks().len(), 2);
    }

    #[test]
    fn history_is_ordered_and_only_terminal_tasks_can_be_removed() {
        let m = TaskManager::new();
        let a = m.start_task(None, spec(Running)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = m.start_task(None, spec(Running)).unwrap();
        let c = m.start_task(None, spec(Running)).unwrap();
        c.finish_result::<()>(&Err(AppError::NotFound("file".into())), "");
        assert_eq!(
            m.get_task(c.task_id()).unwrap().error_code.as_deref(),
            Some("NOT_FOUND")
        );
        let tasks = m.list_tasks();
        assert_eq!(tasks[0].task_id, b.task_id());
        assert_eq!(tasks[1].task_id, a.task_id());
        assert_eq!(tasks[2].task_id, c.task_id());
        assert!(m.dismiss_task(a.task_id()).is_err());
        assert!(m.dismiss_task(c.task_id()).unwrap());
        assert!(m.get_task(c.task_id()).is_none());
        b.finish_result::<()>(&Err(AppError::Cancelled("stop".into())), "");
        assert_eq!(m.get_task(b.task_id()).unwrap().status, Cancelled);
        assert_eq!(m.clear_completed(), 1);
        a.finish_ok("done");
        drop(c);
        assert_eq!(m.clear_completed(), 1);
        assert!(m.list_tasks().is_empty());
    }

    #[test]
    fn failures_are_upserted_and_removed_per_task() {
        let m = TaskManager::new();
        let a = m.start_task(None, spec(Running)).unwrap();
        let b = m.start_task(None, spec(Running)).unwrap();
        a.record_failed_item(item("mod"));
        b.record_failed_item(item("mod"));
        let mut retry = item("mod");
        retry.attempts = 2;
        m.record_failed_item(a.task_id(), retry.clone()).unwrap();
        a.finish_failed("PARTIAL", "失败");
        assert_eq!(m.list_failed_items(None).len(), 2);
        assert_eq!(
            m.list_failed_items(Some(a.task_id())),
            [(a.task_id().into(), retry.clone())]
        );
        assert_eq!(
            m.remove_failed_item(a.task_id(), "mod").unwrap(),
            Some(retry)
        );
        assert_eq!(m.remove_failed_item(a.task_id(), "mod").unwrap(), None);
        assert_eq!(
            m.list_failed_items(None),
            [(b.task_id().into(), item("mod"))]
        );
    }

    #[test]
    fn failure_url_is_redacted_on_both_sides_of_the_wire() {
        let mut f = item("mod");
        let clean = serde_json::to_value(&f).unwrap();
        assert_eq!(clean["url"], "https://example.org/mod.jar");
        assert_eq!(clean["expectedSize"], 1024);
        assert_eq!(serde_json::from_value::<TaskItemFailure>(clean).unwrap(), f);
        f.url = Some("https://example.org/mod.jar?access_token=sensitive".into());
        let mut wire = serde_json::to_value(&f).unwrap();
        assert!(wire["url"].is_null());
        wire["url"] = "https://user:password@example.org/mod.jar".into();
        assert!(serde_json::from_value::<TaskItemFailure>(wire)
            .unwrap()
            .url
            .is_none());
    }

    #[test]
    fn sensitive_urls_are_refused_before_listing_and_persistence() {
        let m = TaskManager::new();
        let h = m
            .start_task(
                None,
                TaskSpec {
                    title: "sensitive".into(),
                    exclusive_key: Some("sensitive".into()),
                    ..spec(Running)
                },
            )
            .unwrap();
        h.set_progress(
            1,
            5,
            "sensitive",
            Some("sensitive".into()),
            Some("sensitive".into()),
            None,
        );
        for (i, url) in [
            "https://user:sensitive@example.org/a",
            "https://example.org/a?X-Amz-Signature=sensitive",
            "https://example.org/a?unknown=sensitive",
            "https://example.org/a#sensitive",
            "https://example.org/a%3Ftoken%3Dsensitive",
            "https://example.org/%2574oken/sensitive",
            "https://example.org/token/sensitive",
            "https://example.org/%62earer/sensitive",
            "https://example.org/jwt/sensitive",
            "file:///sensitive",
            "malformed sensitive",
        ]
        .into_iter()
        .enumerate()
        {
            let mut f = item(&i.to_string());
            f.url = Some(url.into());
            f.label = "Bearer sensitive".into();
            f.error_message = format!("download {url}?token=sensitive");
            h.record_failed_item(f);
        }
        let failures = m.list_failed_items(None);
        assert_eq!(failures.len(), 11);
        assert!(failures
            .iter()
            .all(|(_, f)| f.url.is_none() && !f.error_message.contains("sensitive")));
        let dir = tempdir().unwrap();
        let path = dir.path().join("resume.json");
        m.save_resumable_state(&path).unwrap();
        assert!(!fs::read_to_string(&path).unwrap().contains("sensitive"));
    }

    #[test]
    fn restart_is_idempotent_preserves_retry_inputs_and_cleans_expired_records() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested/resume.json");
        let m = TaskManager::new();
        assert_eq!(m.load_resumable_state(&path, 60).unwrap(), 0);
        let live = m.start_task(None, exclusive(Running)).unwrap();
        live.set_progress(3, 5, "x", None, None, None);
        let failed = m.start_task(None, spec(Running)).unwrap();
        let mut f = item("mod");
        f.error_message = "sensitive".into();
        failed.record_failed_item(f.clone());
        failed.finish_failed("IO_ERROR", "sensitive");
        let done = m.start_task(None, spec(Running)).unwrap();
        done.finish_ok("done");
        let _login = m
            .start_task(
                None,
                TaskSpec {
                    kind: "ms-login".into(),
                    ..spec(Running)
                },
            )
            .unwrap();
        m.save_resumable_state(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("sensitive"));
        let mut records: Vec<ResumeRecord> = serde_json::from_str(&raw).unwrap();
        assert_eq!(records.len(), 2);
        let old = records
            .iter_mut()
            .find(|r| r.task_id == live.task_id())
            .unwrap();
        old.created_at -= chrono::Duration::hours(1);
        old.updated_at -= chrono::Duration::hours(1);
        write_records(&path, &records).unwrap();

        let restored = TaskManager::new();
        assert_eq!(restored.load_resumable_state(&path, 7200).unwrap(), 2);
        assert_eq!(restored.load_resumable_state(&path, 7200).unwrap(), 0);
        let task = restored.get_task(live.task_id()).unwrap();
        assert_eq!((task.status, task.current, task.total), (Failed, 3, 5));
        assert!(task.exclusive_key.is_none());
        assert_eq!(task.error_code.as_deref(), Some("TASK_INTERRUPTED"));
        assert_eq!(
            restored
                .get_task(failed.task_id())
                .unwrap()
                .error_code
                .as_deref(),
            Some("IO_ERROR")
        );
        restored.save_resumable_state(&path).unwrap();
        let second = TaskManager::new();
        assert_eq!(second.load_resumable_state(&path, 7200).unwrap(), 2);
        assert_eq!(second.get_task(live.task_id()).unwrap(), task);
        let _next = restored.start_task(None, exclusive(Running)).unwrap();
        f.error_message.clear();
        assert_eq!(
            restored.list_failed_items(None),
            [(failed.task_id().into(), f)]
        );
        let fresh = TaskManager::new();
        assert_eq!(fresh.load_resumable_state(&path, 60).unwrap(), 1);
        assert!(!fs::read_to_string(&path).unwrap().contains(live.task_id()));
        assert_eq!(
            TaskManager::new().load_resumable_state(&path, 0).unwrap(),
            0
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "[]");
    }

    #[test]
    fn untrusted_resume_data_is_sanitized_again_on_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("resume.json");
        let m = TaskManager::new();
        let h = m.start_task(None, spec(Running)).unwrap();
        h.record_failed_item(item("mod"));
        m.save_resumable_state(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            raw.replace(
                "https://example.org/mod.jar",
                "https://example.org/mod.jar?token=sensitive",
            ),
        )
        .unwrap();
        let restored = TaskManager::new();
        assert_eq!(restored.load_resumable_state(&path, 60).unwrap(), 1);
        assert_eq!(restored.list_failed_items(None)[0].1.url, None);
        assert!(!fs::read_to_string(&path).unwrap().contains("sensitive"));
        fs::write(&path, "{broken").unwrap();
        assert!(restored.load_resumable_state(&path, 60).is_err());
        assert_eq!(restored.list_tasks().len(), 1);
    }
}
