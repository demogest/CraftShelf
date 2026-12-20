use super::{
    DownloadError, DownloadPolicy, FailedDownloadQueue, MAX_CONCURRENCY, MIN_CONCURRENCY,
    RATE_LIMIT_CANCEL_POLL_MS,
};
use futures_util::future::{BoxFuture, FutureExt, WeakShared};
use reqwest::Client;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::LazyLock;
use std::sync::{Arc, Mutex, RwLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

// Fractional Token-Bucket Rate Limiter
// ---------------------------------------------------------------------------

struct RateLimiterState {
    rate_bps: Option<f64>,
    capacity: f64,
    tokens: f64,
    last_refill: Instant,
}

/// Thread-safe fractional token-bucket rate limiter shared across concurrent downloads.
pub struct RateLimiter {
    state: Mutex<RateLimiterState>,
    policy_epoch: AtomicU64,
    refund_epoch: AtomicU64,
}

impl RateLimiter {
    /// Creates a rate limiter capped at `limit_kbps` (`None` or `Some(0)` disables limiting).
    pub fn new(limit_kbps: Option<u64>) -> Self {
        let (rate_bps, capacity) = Self::compute_params(limit_kbps);
        Self {
            state: Mutex::new(RateLimiterState {
                rate_bps,
                capacity,
                tokens: capacity,
                last_refill: Instant::now(),
            }),
            policy_epoch: AtomicU64::new(0),
            refund_epoch: AtomicU64::new(0),
        }
    }

    fn compute_params(limit_kbps: Option<u64>) -> (Option<f64>, f64) {
        match limit_kbps.filter(|&k| k > 0) {
            Some(kbps) => {
                let bps = (kbps.saturating_mul(1024)) as f64;
                // Allow a 1-second burst (minimum 16 KiB) so small downloads start cleanly.
                let burst = bps.max(16.0 * 1024.0);
                (Some(bps), burst)
            }
            None => (None, 0.0),
        }
    }

    /// Updates the rate limit dynamically and wakes any waiters sleeping under an older limit.
    pub fn set_limit_kbps(&self, limit_kbps: Option<u64>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (rate_bps, capacity) = Self::compute_params(limit_kbps);
        state.rate_bps = rate_bps;
        state.capacity = capacity;
        state.tokens = if rate_bps.is_some() {
            state.tokens.min(capacity).max(-capacity)
        } else {
            0.0
        };
        state.last_refill = Instant::now();
        self.policy_epoch.fetch_add(1, Ordering::Release);
    }

    /// Returns the active limit in bytes/sec (`None` if unlimited).
    pub fn limit_bps(&self) -> Option<u64> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.rate_bps.map(|r| r as u64)
    }

    /// Synchronously reserves `bytes` from the token bucket and returns how long
    /// the caller must wait before sending/writing them.
    pub fn reserve(&self, bytes: usize) -> Duration {
        self.reserve_internal(bytes, Instant::now()).0
    }

    #[cfg(test)]
    pub(super) fn reserve_at(&self, bytes: usize, now: Instant) -> Duration {
        self.reserve_internal(bytes, now).0
    }

    fn reserve_internal(&self, bytes: usize, now: Instant) -> (Duration, f64) {
        if bytes == 0 {
            return (Duration::ZERO, 0.0);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rate) = state.rate_bps else {
            return (Duration::ZERO, 0.0);
        };

        let elapsed = now
            .saturating_duration_since(state.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
            state.last_refill = now;
        }

        let reserved = bytes as f64;
        state.tokens -= reserved;
        let wait = if state.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64((-state.tokens) / rate)
        };
        (wait, reserved)
    }

    pub(super) fn refund(&self, bytes: f64) {
        if bytes <= 0.0 {
            return;
        }
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rate) = state.rate_bps else {
                return;
            };
            let now = Instant::now();
            let elapsed = now
                .saturating_duration_since(state.last_refill)
                .as_secs_f64();
            if elapsed > 0.0 {
                state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
                state.last_refill = now;
            }
            state.tokens = (state.tokens + bytes).min(state.capacity);
        }
        // Wake other waiters so they recalculate their shorter wait promptly.
        self.refund_epoch.fetch_add(1, Ordering::Release);
    }

    fn current_debt_wait(&self) -> Duration {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rate) = state.rate_bps else {
            return Duration::ZERO;
        };
        let now = Instant::now();
        let elapsed = now
            .saturating_duration_since(state.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            state.tokens = (state.tokens + elapsed * rate).min(state.capacity);
            state.last_refill = now;
        }
        if state.tokens >= 0.0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64((-state.tokens) / rate)
        }
    }

    /// Asynchronously waits for `bytes` of budget, slicing sleeps so cancellation
    /// and dynamic limit changes stay responsive without blocking async executor worker threads.
    ///
    /// Unconsumed reserved budget is automatically refunded if cancelled or dropped while waiting.
    pub async fn acquire(
        &self,
        bytes: usize,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), DownloadError> {
        if bytes == 0 {
            return Ok(());
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(DownloadError::cancelled("下载已取消"));
        }
        let mut observed_policy_epoch = self.policy_epoch.load(Ordering::Acquire);
        let mut observed_refund_epoch = self.refund_epoch.load(Ordering::Acquire);
        let (wait, reserved) = self.reserve_internal(bytes, Instant::now());
        if wait.is_zero() {
            return Ok(());
        }

        let mut refund_guard = RateReservationGuard {
            limiter: self,
            bytes: reserved,
            active: true,
        };
        let mut deadline = Instant::now() + wait;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(DownloadError::cancelled("下载已取消"));
            }
            let current_policy_epoch = self.policy_epoch.load(Ordering::Acquire);
            let current_refund_epoch = self.refund_epoch.load(Ordering::Acquire);
            if current_policy_epoch != observed_policy_epoch {
                observed_policy_epoch = current_policy_epoch;
                observed_refund_epoch = current_refund_epoch;
                let updated_wait = self.current_debt_wait();
                if updated_wait.is_zero() {
                    refund_guard.active = false;
                    return Ok(());
                }
                deadline = Instant::now() + updated_wait;
            } else if current_refund_epoch != observed_refund_epoch {
                // A sibling cancellation refund may shorten this waiter's deadline,
                // but must never push it behind newer waiters' debt.
                observed_refund_epoch = current_refund_epoch;
                let updated_wait = self.current_debt_wait();
                if updated_wait.is_zero() {
                    refund_guard.active = false;
                    return Ok(());
                }
                deadline = deadline.min(Instant::now() + updated_wait);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                refund_guard.active = false;
                return Ok(());
            }
            let slice = remaining.min(Duration::from_millis(RATE_LIMIT_CANCEL_POLL_MS));
            sleep_async(slice).await;
        }
    }
}

struct RateReservationGuard<'a> {
    limiter: &'a RateLimiter,
    bytes: f64,
    active: bool,
}

impl Drop for RateReservationGuard<'_> {
    fn drop(&mut self) {
        if self.active && self.bytes > 0.0 {
            self.limiter.refund(self.bytes);
        }
    }
}

pub(super) async fn sleep_async(duration: Duration) {
    if duration.is_zero() {
        return;
    }
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(duration)).await;
}

pub(super) async fn sleep_cancellable(
    duration: Duration,
    cancel: &AtomicBool,
) -> Result<(), DownloadError> {
    let deadline = Instant::now() + duration;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::cancelled("下载已取消"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        sleep_async(remaining.min(Duration::from_millis(RATE_LIMIT_CANCEL_POLL_MS))).await;
    }
}

// ---------------------------------------------------------------------------
// Zero-Dependency FIFO Async Semaphore (supports live concurrency resizing)
// ---------------------------------------------------------------------------

pub(super) struct SemaphoreState {
    in_use: usize,
    pub(super) max_permits: usize,
    next_id: u64,
    waiters: VecDeque<(u64, Waker)>,
}

pub(super) struct AsyncSemaphore {
    pub(super) state: Arc<Mutex<SemaphoreState>>,
}

impl AsyncSemaphore {
    fn new(max_permits: usize) -> Self {
        Self {
            state: Arc::new(Mutex::new(SemaphoreState {
                in_use: 0,
                max_permits: max_permits.clamp(MIN_CONCURRENCY, MAX_CONCURRENCY),
                next_id: 1,
                waiters: VecDeque::new(),
            })),
        }
    }

    fn set_max_permits(&self, new_max: usize) {
        let clamped = new_max.clamp(MIN_CONCURRENCY, MAX_CONCURRENCY);
        let waker = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.max_permits = clamped;
            if state.in_use < state.max_permits {
                state.waiters.front().map(|(_, w)| w.clone())
            } else {
                None
            }
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn acquire(&self) -> AcquireFuture {
        AcquireFuture {
            state: Arc::clone(&self.state),
            waiter_id: None,
        }
    }
}

struct AcquireFuture {
    pub(super) state: Arc<Mutex<SemaphoreState>>,
    waiter_id: Option<u64>,
}

impl Future for AcquireFuture {
    type Output = SemaphorePermit;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let (result, next_waker) = {
            let mut state = this.state.lock().unwrap_or_else(|e| e.into_inner());
            let can_acquire = state.in_use < state.max_permits;

            match this.waiter_id {
                None => {
                    if can_acquire && state.waiters.is_empty() {
                        state.in_use += 1;
                        this.waiter_id = None;
                        (
                            Poll::Ready(SemaphorePermit {
                                state: Arc::clone(&this.state),
                            }),
                            None,
                        )
                    } else {
                        let id = state.next_id;
                        state.next_id = state.next_id.saturating_add(1);
                        state.waiters.push_back((id, cx.waker().clone()));
                        this.waiter_id = Some(id);
                        (Poll::Pending, None)
                    }
                }
                Some(id) => {
                    let is_front = state.waiters.front().is_some_and(|(fid, _)| *fid == id);
                    if can_acquire && is_front {
                        state.waiters.pop_front();
                        state.in_use += 1;
                        this.waiter_id = None;
                        let wake_next = if state.in_use < state.max_permits {
                            state.waiters.front().map(|(_, w)| w.clone())
                        } else {
                            None
                        };
                        (
                            Poll::Ready(SemaphorePermit {
                                state: Arc::clone(&this.state),
                            }),
                            wake_next,
                        )
                    } else {
                        if let Some((_, waker)) =
                            state.waiters.iter_mut().find(|(wid, _)| *wid == id)
                        {
                            waker.clone_from(cx.waker());
                        } else {
                            state.waiters.push_back((id, cx.waker().clone()));
                        }
                        (Poll::Pending, None)
                    }
                }
            }
        };

        if let Some(w) = next_waker {
            w.wake();
        }
        result
    }
}

impl Drop for AcquireFuture {
    fn drop(&mut self) {
        let Some(id) = self.waiter_id.take() else {
            return;
        };
        let wake_next = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = state.waiters.iter().position(|(wid, _)| *wid == id) {
                state.waiters.remove(pos);
                if pos == 0 && state.in_use < state.max_permits {
                    state.waiters.front().map(|(_, w)| w.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(w) = wake_next {
            w.wake();
        }
    }
}

struct SemaphorePermit {
    pub(super) state: Arc<Mutex<SemaphoreState>>,
}

impl Drop for SemaphorePermit {
    fn drop(&mut self) {
        let wake_next = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.in_use = state.in_use.saturating_sub(1);
            if state.in_use < state.max_permits {
                state.waiters.front().map(|(_, w)| w.clone())
            } else {
                None
            }
        };
        if let Some(w) = wake_next {
            w.wake();
        }
    }
}

/// Active concurrency permit held for the duration of a scheduled download task.
pub struct SchedulerPermit {
    _permit: SemaphorePermit,
    active_count: Arc<AtomicUsize>,
}

impl Drop for SchedulerPermit {
    fn drop(&mut self) {
        self.active_count.fetch_sub(1, Ordering::AcqRel);
    }
}

type DestinationLockMap = Mutex<HashMap<PathBuf, TargetLockEntry>>;
// Shared even by independent schedulers and the standalone transfer helpers.
static TARGETS: LazyLock<DestinationLockMap> = LazyLock::new(|| Mutex::new(HashMap::new()));

struct TargetLockEntry {
    semaphore: Arc<AsyncSemaphore>,
    users: usize,
}

struct TargetLockReservation {
    key: PathBuf,
    semaphore: Arc<AsyncSemaphore>,
}

impl Drop for TargetLockReservation {
    fn drop(&mut self) {
        let mut map = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = map.get_mut(&self.key) {
            entry.users = entry.users.saturating_sub(1);
            if entry.users == 0 {
                map.remove(&self.key);
            }
        }
    }
}

/// Exclusive per-destination-path async guard ensuring only one task reads/writes
/// a target's `.part` and `.part.meta` files at a time.
pub struct TargetLockGuard {
    // `_permit` must drop before `_reservation` so the semaphore is released while tracked.
    _permit: SemaphorePermit,
    _reservation: TargetLockReservation,
}

pub(super) fn normalize_target_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };

    // Walk up to the deepest existing ancestor so symlinks/junctions/verbatim prefixes resolve.
    let mut existing = absolute.as_path();
    let mut suffix = Vec::new();
    while !existing.exists() {
        if let Some(component) = existing.components().next_back() {
            // file_name() loses ".." when a parent is still missing.
            suffix.push(component.as_os_str().to_os_string());
        }
        let Some(parent) = existing.parent() else {
            break;
        };
        if parent == existing {
            break;
        }
        existing = parent;
    }

    let base = fs::canonicalize(existing).unwrap_or_else(|_| existing.to_path_buf());
    let mut resolved = PathBuf::new();
    for comp in base
        .components()
        .chain(suffix.iter().rev().flat_map(|s| Path::new(s).components()))
    {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other.as_os_str()),
        }
    }

    #[cfg(windows)]
    {
        PathBuf::from(resolved.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        resolved
    }
}

// ---------------------------------------------------------------------------
// Unified Download Scheduler
// ---------------------------------------------------------------------------

/// Global download scheduler enforcing concurrency limits, per-target file exclusivity,
/// bandwidth throttling, proxy configuration, retries, and failed-task queueing.
pub struct DownloadScheduler {
    policy: RwLock<DownloadPolicy>,
    pub(super) semaphore: AsyncSemaphore,
    pub(super) rate_limiter: Arc<RateLimiter>,
    pub(super) failed_queue: Arc<Mutex<FailedDownloadQueue>>,
    pub(super) resume_store: Option<super::ResumeStore>,
    active_downloads: Arc<AtomicUsize>,
    peak_active_downloads: Arc<AtomicUsize>,
    pub(super) allow_http_loopback: bool,
}

impl DownloadScheduler {
    pub fn new(policy: DownloadPolicy) -> Self {
        let normalized = policy.normalized();
        let rate_limiter = Arc::new(RateLimiter::new(normalized.speed_limit_kbps));
        let semaphore = AsyncSemaphore::new(normalized.max_concurrency);
        Self {
            policy: RwLock::new(normalized),
            semaphore,
            rate_limiter,
            failed_queue: Arc::new(Mutex::new(FailedDownloadQueue::new())),
            resume_store: super::ResumeStore::global(),
            active_downloads: Arc::new(AtomicUsize::new(0)),
            peak_active_downloads: Arc::new(AtomicUsize::new(0)),
            allow_http_loopback: false,
        }
    }

    /// Explicitly opts into allowing `http://` loopback URLs (intended for local tests).
    pub fn with_allow_http_loopback(mut self, allow: bool) -> Self {
        self.allow_http_loopback = allow;
        self
    }

    pub fn with_resume_store(mut self, store: super::ResumeStore) -> Self {
        self.resume_store = Some(store);
        self
    }

    pub fn policy(&self) -> DownloadPolicy {
        self.policy
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Validates and atomically applies an updated policy at runtime.
    ///
    /// Holds the policy write lock across semaphore, rate-limiter, and published-policy
    /// updates so concurrent callers cannot interleave into mismatched states.
    pub fn update_policy(&self, policy: DownloadPolicy) -> Result<(), DownloadError> {
        policy.validate()?;
        let normalized = policy.normalized();
        let mut policy_guard = self.policy.write().unwrap_or_else(|e| e.into_inner());
        self.semaphore.set_max_permits(normalized.max_concurrency);
        self.rate_limiter
            .set_limit_kbps(normalized.speed_limit_kbps);
        *policy_guard = normalized;
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn waiting_count(&self) -> usize {
        self.semaphore.state.lock().unwrap().waiters.len()
    }

    pub fn active_count(&self) -> usize {
        self.active_downloads.load(Ordering::Acquire)
    }

    pub fn peak_active_count(&self) -> usize {
        self.peak_active_downloads.load(Ordering::Acquire)
    }

    pub fn rate_limiter(&self) -> Arc<RateLimiter> {
        Arc::clone(&self.rate_limiter)
    }

    pub fn failed_queue(&self) -> Arc<Mutex<FailedDownloadQueue>> {
        Arc::clone(&self.failed_queue)
    }

    pub fn build_client(&self, user_agent: &str) -> Result<Client, DownloadError> {
        self.policy()
            .build_client_with_options(user_agent, self.allow_http_loopback)
    }

    /// Acquires an exclusive lock for the normalized destination path.
    pub async fn acquire_target_lock(&self, dest_path: &Path) -> TargetLockGuard {
        lock_destination(dest_path).await
    }

    /// Acquires one global concurrency slot, updating active/peak counters atomically.
    pub async fn acquire_permit(&self) -> SchedulerPermit {
        self.acquire_permit_cancellable(&AtomicBool::new(false))
            .await
            .expect("uncancelled")
    }

    pub async fn acquire_permit_cancellable(
        &self,
        cancel: &AtomicBool,
    ) -> Result<SchedulerPermit, DownloadError> {
        self.acquire_running(Control {
            cancel,
            pause: None,
        })
        .await
    }

    pub(super) async fn acquire_running(
        &self,
        control: Control<'_>,
    ) -> Result<SchedulerPermit, DownloadError> {
        // Dropping AcquireFuture on cancellation or pause removes the FIFO entry.
        let permit = loop {
            control.wait_running().await?;
            if let Some(permit) = control.until_pause(self.semaphore.acquire()).await? {
                break permit;
            }
        };
        let current = self.active_downloads.fetch_add(1, Ordering::AcqRel) + 1;
        let mut peak = self.peak_active_downloads.load(Ordering::Acquire);
        while current > peak {
            match self.peak_active_downloads.compare_exchange_weak(
                peak,
                current,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => peak = actual,
            }
        }
        Ok(SchedulerPermit {
            _permit: permit,
            active_count: Arc::clone(&self.active_downloads),
        })
    }
}

pub(super) async fn lock_destination(dest_path: &Path) -> TargetLockGuard {
    let key = normalize_target_path(dest_path);
    let semaphore = {
        let mut map = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(key.clone()).or_insert_with(|| TargetLockEntry {
            semaphore: Arc::new(AsyncSemaphore::new(1)),
            users: 0,
        });
        entry.users += 1;
        Arc::clone(&entry.semaphore)
    };
    let reservation = TargetLockReservation { key, semaphore };
    let permit = reservation.semaphore.acquire().await;
    TargetLockGuard {
        _permit: permit,
        _reservation: reservation,
    }
}

pub(super) fn with_inactive_target<T>(dest: &Path, action: impl FnOnce() -> T) -> Option<T> {
    let key = normalize_target_path(dest);
    let map = TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    (!map.contains_key(&key)).then(action)
}

// Atomic flags have no wake registration. Share one timer across all queued
// and active tasks, avoiding one blocking-pool thread per waiter.
async fn control_tick() {
    static TIMER: Mutex<Option<WeakShared<BoxFuture<'static, ()>>>> = Mutex::new(None);
    let tick = {
        let mut slot = TIMER.lock().unwrap_or_else(|e| e.into_inner());
        match slot
            .as_ref()
            .and_then(WeakShared::upgrade)
            .filter(|t| t.peek().is_none())
        {
            Some(tick) => tick,
            None => {
                let tick = sleep_async(Duration::from_millis(15)).boxed().shared();
                *slot = tick.downgrade();
                tick
            }
        }
    };
    tick.await;
}

#[derive(Clone, Copy)]
pub(super) struct Control<'a> {
    pub(super) cancel: &'a AtomicBool,
    pub(super) pause: Option<&'a AtomicBool>,
}

impl Control<'_> {
    pub(super) fn paused(self) -> bool {
        self.pause.is_some_and(|p| p.load(Ordering::Acquire))
    }
    pub(super) fn check(self) -> Result<(), DownloadError> {
        if self.cancel.load(Ordering::Acquire) {
            Err(DownloadError::cancelled("下载已取消"))
        } else {
            Ok(())
        }
    }
    pub(super) async fn wait_running(self) -> Result<(), DownloadError> {
        while self.paused() {
            self.check()?;
            control_tick().await;
        }
        self.check()
    }
    pub(super) async fn until_pause<F: Future>(
        self,
        work: F,
    ) -> Result<Option<F::Output>, DownloadError> {
        let mut work = std::pin::pin!(work);
        let mut tick = std::pin::pin!(control_tick());
        std::future::poll_fn(|cx| {
            self.check()?;
            if self.paused() {
                return Poll::Ready(Ok(None));
            }
            if let Poll::Ready(output) = work.as_mut().poll(cx) {
                return Poll::Ready(Ok(Some(output)));
            }
            // Only arm the shared timer for pending work. Immediate permit
            // grants should not allocate a sleeping worker.
            if tick.as_mut().poll(cx).is_ready() {
                tick.set(control_tick());
                cx.waker().wake_by_ref();
            }
            Poll::Pending
        })
        .await
    }

    pub(super) async fn lock(self, path: &Path) -> Result<TargetLockGuard, DownloadError> {
        loop {
            self.wait_running().await?;
            if let Some(guard) = self.until_pause(lock_destination(path)).await? {
                return Ok(guard);
            }
        }
    }
}
