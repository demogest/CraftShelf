use super::{
    app_config,
    download_scheduler::backoff_delay,
    marketplace, mod_parser,
    modpack::remote::{self, DownloadJob, DownloadVerifySpec},
    snapshots,
};
use crate::models::{PresetModItem, PresetSummary};
use futures_util::{
    future::{BoxFuture, FutureExt, WeakShared},
    stream::{self, StreamExt},
};
use rayon::prelude::*;
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    task::Poll,
    time::{Duration, Instant},
};

use super::{
    modpack::hash::{compute_file_hashes, FileHashes},
    storage::CasStorage,
};
use crate::{
    db::Database,
    error::{AppError, AppResult},
};
use serde::{Deserialize, Serialize};

fn cached_hashes(db: &Database, cas: &CasStorage, hash: &str, size: u64) -> AppResult<FileHashes> {
    if let Some(h) = db.get_mod_hashes(hash)?.filter(|h| h.size == size) {
        return Ok(h);
    }
    let h = compute_file_hashes(&cas.verify_blob(hash)?)?;
    if h.sha256 != hash || h.size != size {
        return Err(AppError::Other("仓库文件与索引不一致".into()));
    }
    db.upsert_mod_hashes(&h)?;
    Ok(h)
}

#[derive(Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Release,
    Beta,
    Alpha,
}
impl Channel {
    fn allows(self, kind: &str) -> bool {
        match kind {
            "release" => true,
            "beta" => self != Self::Release,
            "alpha" => self == Self::Alpha,
            _ => false,
        }
    }
}

fn newer(old: &str, new: &str, old_date: &str, new_date: &str) -> bool {
    let date = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok();
    let published = date(old_date).zip(date(new_date)).map(|(a, b)| b > a);
    if published == Some(false) {
        return false;
    }
    let clean = |v: &str| semver::Version::parse(v.trim().trim_start_matches('v')).ok();
    if let (Some(a), Some(b)) = (clean(old), clean(new)) {
        return b.cmp_precedence(&a).is_gt();
    }
    if old.trim().eq_ignore_ascii_case(new.trim()) {
        return false;
    }
    let natural = |v: &str| {
        let numbers = |s: &str| {
            s.split(|c: char| !c.is_ascii_digit())
                .filter_map(|n| n.parse::<u64>().ok())
                .collect::<Vec<_>>()
        };
        let lower = v.to_ascii_lowercase();
        for (rank, stage) in ["alpha", "beta", "rc"].iter().enumerate() {
            if let Some((base, suffix)) = lower.rsplit_once(*stage) {
                let base = numbers(base);
                if !base.is_empty() && !suffix.starts_with(char::is_alphabetic) {
                    return (base, rank, numbers(suffix));
                }
            }
        }
        (numbers(v), 3, Vec::new())
    };
    let (a, b) = (natural(old), natural(new));
    if !a.0.is_empty() && !b.0.is_empty() && a != b {
        return b > a;
    }
    published == Some(true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    mod_hash: String,
    mod_name: String,
    current_version: String,
    latest_version: String,
    source: &'static str,
    project_id: String,
    version_id: String,
    latest_file_name: String,
    file_size: u64,
    channel: Channel,
    changelog_preview: Option<String>,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    spec: DownloadVerifySpec,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PresetUpdateCheckResult {
    updates: Vec<Update>,
    skipped_mods: Vec<String>,
    warnings: Vec<String>,
    failed_mod_hashes: Vec<String>,
    checked_count: usize,
    modrinth_checked: usize,
    curseforge_checked: usize,
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.iter().any(|existing| existing == &item) {
        list.push(item);
    }
}

// Missing match -> fallback, matched with no update -> done, API error -> warn and fallback.
#[cfg(test)]
type Batch = AppResult<Vec<Option<AppResult<Option<Update>>>>>;
#[cfg(test)]
fn route_batch<T: Copy>(
    platform: &str,
    items: &[T],
    result: Batch,
    report: &mut PresetUpdateCheckResult,
    misses: &mut Vec<T>,
) {
    let matches = match result {
        Err(e) => {
            report
                .warnings
                .push(format!("{platform} 查询失败（{} 项）：{e}", items.len()));
            misses.extend_from_slice(items);
            return;
        }
        Ok(rows) => rows,
    };
    for (item, row) in items.iter().zip(matches) {
        match row {
            Some(Ok(update)) => {
                report.checked_count += 1;
                report.updates.extend(update);
            }
            Some(Err(e)) => {
                report
                    .warnings
                    .push(format!("{platform} 查询失败（1 项）：{e}"));
                misses.push(*item);
            }
            None => misses.push(*item),
        }
    }
}

const MR: &str = "https://api.modrinth.com/v2";
const CF: &str = "https://api.curseforge.com/v1";
const API_MAX_CONCURRENCY: usize = 6;
const RETRY_BASE_MS: u64 = 350;
const RETRY_MAX_MS: u64 = 5_000;
const CANCEL_POLL_MS: u64 = 50;

struct Local<'a> {
    item: &'a PresetModItem,
    hashes: FileHashes,
    loader: &'a str,
}
struct Lookup<'a> {
    db: &'a Database,
    storage: &'a CasStorage,
    client: Client,
    mc: &'a str,
    channel: Channel,
    mr_base: &'a str,
    cf_base: &'a str,
    retry_base: Duration,
    retry_max: Duration,
}

fn required<'a>(doc: &'a Value, key: &str) -> AppResult<&'a str> {
    doc[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Other(format!("平台缺少 {key}")))
}

async fn sleep_async(duration: Duration) {
    if duration.is_zero() {
        return;
    }
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(duration)).await;
}

async fn cancel_tick() {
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
                let tick = sleep_async(Duration::from_millis(CANCEL_POLL_MS))
                    .boxed()
                    .shared();
                *slot = tick.downgrade();
                tick
            }
        }
    };
    tick.await;
}

async fn run_cancellable<T>(job: &DownloadJob, work: impl Future<Output = T>) -> AppResult<T> {
    let mut work = std::pin::pin!(work);
    let mut tick = std::pin::pin!(cancel_tick());
    std::future::poll_fn(|cx| {
        if job.task.is_cancelled() {
            return Poll::Ready(Err(AppError::Cancelled("任务已取消".into())));
        }
        if let Poll::Ready(out) = work.as_mut().poll(cx) {
            return Poll::Ready(Ok(out));
        }
        if tick.as_mut().poll(cx).is_ready() {
            tick.set(cancel_tick());
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}

async fn sleep_cancellable(job: &DownloadJob, duration: Duration) -> AppResult<()> {
    let deadline = Instant::now() + duration;
    loop {
        job.task.wait_if_paused().await?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        sleep_async(remaining.min(Duration::from_millis(CANCEL_POLL_MS))).await;
    }
}

fn friendly_network_error(service: &str, err: &reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::Other(format!("{service} 请求超时，请检查网络或代理设置"))
    } else if err.is_connect() {
        AppError::Other(format!("{service} 连接失败，请检查网络或代理设置"))
    } else if err.is_decode() {
        AppError::Other(format!("{service} 响应解析失败"))
    } else {
        AppError::Other(format!("{service} 网络请求中断，请检查网络或代理设置"))
    }
}

fn parse_retry_after(resp: &reqwest::Response) -> Option<Duration> {
    let raw = resp.headers().get("Retry-After")?.to_str().ok()?.trim();
    let secs = raw.parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.clamp(1, 15)))
}

enum FetchFailure {
    Cancelled(AppError),
    Retryable {
        error: AppError,
        retry_after: Option<Duration>,
    },
    Fatal(AppError),
}

async fn fetch_json_once(
    job: &DownloadJob,
    service: &str,
    req: RequestBuilder,
) -> Result<Value, FetchFailure> {
    let _permit = job.permit().await.map_err(|e| match e {
        AppError::Cancelled(_) => FetchFailure::Cancelled(e),
        other => FetchFailure::Fatal(other),
    })?;
    let resp = match run_cancellable(job, req.send()).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            if job.task.is_cancelled() {
                return Err(FetchFailure::Cancelled(AppError::Cancelled(
                    "任务已取消".into(),
                )));
            }
            let retryable = e.is_timeout() || e.is_connect() || e.is_request() || e.is_body();
            let err = friendly_network_error(service, &e);
            return Err(if retryable {
                FetchFailure::Retryable {
                    error: err,
                    retry_after: None,
                }
            } else {
                FetchFailure::Fatal(err)
            });
        }
        Err(cancel) => return Err(FetchFailure::Cancelled(cancel)),
    };
    let status = resp.status().as_u16();
    if status == 200 {
        return match run_cancellable(job, resp.json::<Value>()).await {
            Ok(Ok(doc)) => Ok(doc),
            Ok(Err(e)) => {
                let retryable = e.is_timeout() || e.is_body();
                let err = friendly_network_error(service, &e);
                Err(if retryable {
                    FetchFailure::Retryable {
                        error: err,
                        retry_after: None,
                    }
                } else {
                    FetchFailure::Fatal(err)
                })
            }
            Err(cancel) => Err(FetchFailure::Cancelled(cancel)),
        };
    }
    let retry_after = (status == 429).then(|| parse_retry_after(&resp)).flatten();
    let err = match run_cancellable(job, marketplace::checked_response(resp, service)).await {
        Ok(Ok(_)) => AppError::Other(format!("{service} HTTP {status}")),
        Ok(Err(e)) => e,
        Err(cancel) => return Err(FetchFailure::Cancelled(cancel)),
    };
    if matches!(status, 408 | 429 | 500 | 502 | 503 | 504) {
        Err(FetchFailure::Retryable {
            error: err,
            retry_after,
        })
    } else {
        Err(FetchFailure::Fatal(err))
    }
}

fn api_concurrency(job: &DownloadJob) -> usize {
    job.scheduler
        .policy()
        .max_concurrency
        .clamp(1, API_MAX_CONCURRENCY)
}

fn contains(list: &Value, want: &str) -> bool {
    list.as_array().is_some_and(|arr| {
        arr.iter()
            .any(|s| s.as_str().is_some_and(|v| v.eq_ignore_ascii_case(want)))
    })
}
fn mr_compatible(doc: &Value, loader: &str, mc: &str, channel: Channel) -> bool {
    contains(&doc["loaders"], loader)
        && (mc.is_empty() || contains(&doc["game_versions"], mc))
        && doc["version_type"]
            .as_str()
            .is_some_and(|v| channel.allows(v))
}
fn validate_update(update: Update) -> AppResult<Option<Update>> {
    marketplace::validate_filename(&update.latest_file_name)?;
    let url = remote::validate_modpack_download_url(&update.url)?;
    let source_ok = match update.source {
        "modrinth" => {
            url.host_str() == Some("cdn.modrinth.com")
                && update.spec.sha512.as_ref().is_some_and(|v| v.len() == 128)
        }
        "curseforge" => {
            url.host_str().is_some_and(|v| v.ends_with(".forgecdn.net"))
                && update.spec.sha1.as_ref().is_some_and(|v| v.len() == 40)
        }
        _ => false,
    };
    if !source_ok
        || update.file_size == 0
        || !update
            .latest_file_name
            .to_ascii_lowercase()
            .ends_with(".jar")
    {
        return Err(AppError::Other("更新文件来源、大小或校验值无效".into()));
    }
    Ok(Some(update))
}

fn cf_release_kind(release_type: Option<u64>) -> Option<&'static str> {
    match release_type {
        Some(1) => Some("release"),
        Some(2) => Some("beta"),
        Some(3) => Some("alpha"),
        _ => None,
    }
}

fn cf_index_best_file_id(
    indexes: &[Value],
    mc: &str,
    cf_loader: u32,
    channel: Channel,
) -> Option<u64> {
    if mc.is_empty() {
        return None;
    }
    indexes
        .iter()
        .filter(|entry| {
            entry["gameVersion"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case(mc))
                && entry["modLoader"].as_u64() == Some(cf_loader as u64)
                && cf_release_kind(entry["releaseType"].as_u64())
                    .is_some_and(|kind| channel.allows(kind))
        })
        .filter_map(|entry| entry["fileId"].as_u64())
        .max()
}

fn cf_page_older_than_installed(files: &[Value], old_date: &str) -> bool {
    let Ok(installed) = chrono::DateTime::parse_from_rfc3339(old_date) else {
        return false;
    };
    !files.is_empty()
        && files.iter().all(|f| {
            f["fileDate"]
                .as_str()
                .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                .is_some_and(|dt| dt < installed)
        })
}

fn cf_build_update(
    l: &Local<'_>,
    pid: u64,
    fid: u64,
    old: &Value,
    file: &Value,
    channel: Channel,
) -> AppResult<Option<Update>> {
    let current = required(old, "displayName")?;
    let next = required(file, "displayName")?;
    if file["id"] == fid
        || !newer(
            current,
            next,
            required(old, "fileDate")?,
            required(file, "fileDate")?,
        )
    {
        return Ok(None);
    }
    let id = file["id"]
        .as_u64()
        .ok_or_else(|| AppError::Other("缺少文件 ID".into()))?;
    let name = required(file, "fileName")?;
    let size = file["fileLength"].as_u64();
    validate_update(Update {
        mod_hash: l.item.mod_hash.clone(),
        mod_name: l.item.mod_info.name.clone(),
        current_version: current.into(),
        latest_version: next.into(),
        source: "curseforge",
        project_id: pid.to_string(),
        version_id: id.to_string(),
        latest_file_name: name.into(),
        file_size: size.unwrap_or_default(),
        channel,
        changelog_preview: None,
        url: file["downloadUrl"]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| marketplace::curseforge_cdn_fallback(id, name)),
        spec: DownloadVerifySpec {
            sha512: None,
            sha1: cf_hash(file, 1),
            md5: cf_hash(file, 2),
            expected_size: size,
            require_zip_magic: true,
        },
    })
}

enum MrItemOutcome {
    Matched(Option<Update>),
    Errored(AppError),
    Missed,
}

impl Lookup<'_> {
    fn remember(&self, local: &Local<'_>, source: &str, pid: &str, version: &str) {
        // GC can remove the original mod while the platform request is in flight.
        let hash = &local.item.mod_hash;
        if let Err(e) = self
            .storage
            .begin_write()
            .and_then(|_guard| self.db.upsert_mod_source(hash, source, pid, version))
        {
            eprintln!("记录模组来源失败 ({source}/{pid}, {hash})：{e}");
        }
    }

    async fn fetch_json<F, R>(
        &self,
        job: &DownloadJob,
        service: &str,
        mut build: F,
        mut on_retry: R,
    ) -> AppResult<Value>
    where
        F: FnMut() -> RequestBuilder,
        R: FnMut(u32, u32),
    {
        let max_retries = job.scheduler.policy().max_retries.min(5);
        for round in 0..=max_retries {
            match fetch_json_once(job, service, build()).await {
                Ok(doc) => return Ok(doc),
                Err(FetchFailure::Cancelled(e)) | Err(FetchFailure::Fatal(e)) => return Err(e),
                Err(FetchFailure::Retryable { error, retry_after }) => {
                    if round == max_retries {
                        return Err(error);
                    }
                    on_retry(round + 1, max_retries);
                    let delay = retry_after
                        .unwrap_or_else(|| backoff_delay(round, self.retry_base, self.retry_max));
                    sleep_cancellable(job, delay).await?;
                }
            }
        }
        unreachable!("loop returns on final round")
    }

    async fn mr_batch<'a>(
        &self,
        job: &DownloadJob,
        batch: &[&'a Local<'a>],
        on_retry: impl Fn(u32, u32) + Copy,
    ) -> AppResult<Vec<MrItemOutcome>> {
        let loader = batch[0].loader;
        let hashes: Vec<_> = batch.iter().map(|l| &l.hashes.sha512).collect();
        let versions: Vec<_> = (!self.mc.is_empty())
            .then_some(self.mc)
            .into_iter()
            .collect();
        let update_body = json!({
            "hashes": hashes,
            "algorithm": "sha512",
            "loaders": [loader],
            "game_versions": versions
        });
        let latest = self
            .fetch_json(
                job,
                "Modrinth",
                || {
                    self.client
                        .post(format!("{}/version_files/update", self.mr_base))
                        .json(&update_body)
                },
                on_retry,
            )
            .await?;
        if !latest.is_object() {
            return Err(AppError::Other("Modrinth 返回无效更新列表".into()));
        }
        if latest.as_object().is_some_and(|m| m.is_empty()) {
            return Ok(batch.iter().map(|_| MrItemOutcome::Missed).collect());
        }
        // Use the exact installed release for provenance, time and version comparison.
        let installed_body = json!({"hashes": hashes, "algorithm": "sha512"});
        let installed = self
            .fetch_json(
                job,
                "Modrinth",
                || {
                    self.client
                        .post(format!("{}/version_files", self.mr_base))
                        .json(&installed_body)
                },
                on_retry,
            )
            .await?;
        if !installed.is_object() {
            return Err(AppError::Other("Modrinth 返回无效版本列表".into()));
        }

        // Prefetch full version lists concurrently for projects whose batch result was a preview.
        let mut preview_pids: Vec<String> = Vec::new();
        for l in batch {
            let sha = &l.hashes.sha512;
            if let Some(doc) = latest.get(sha) {
                if !mr_compatible(doc, l.loader, self.mc, self.channel) {
                    if let Some(pid) = installed[sha]["project_id"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                    {
                        if !preview_pids.iter().any(|existing| existing == pid) {
                            preview_pids.push(pid.to_owned());
                        }
                    }
                }
            }
        }
        let mut prefetched_versions: HashMap<String, AppResult<Value>> = HashMap::new();
        if !preview_pids.is_empty() {
            let concurrency = api_concurrency(job);
            let fetched: Vec<(String, AppResult<Value>)> = stream::iter(preview_pids)
                .map(|pid| async move {
                    let res = self
                        .fetch_json(
                            job,
                            "Modrinth",
                            || {
                                self.client
                                    .get(format!("{}/project/{pid}/version", self.mr_base))
                            },
                            on_retry,
                        )
                        .await;
                    (pid, res)
                })
                .buffer_unordered(concurrency)
                .collect()
                .await;
            for (pid, res) in fetched {
                if let Err(AppError::Cancelled(msg)) = res {
                    return Err(AppError::Cancelled(msg));
                }
                prefetched_versions.insert(pid, res);
            }
        }

        let mut rows = Vec::with_capacity(batch.len());
        for l in batch {
            let sha = &l.hashes.sha512;
            rows.push(match latest.get(sha) {
                Some(doc) => {
                    match self.mr_resolve_update(l, &installed[sha], doc, &prefetched_versions) {
                        Ok(update) => MrItemOutcome::Matched(update),
                        Err(e) => MrItemOutcome::Errored(e),
                    }
                }
                None => MrItemOutcome::Missed,
            });
        }
        Ok(rows)
    }

    fn mr_resolve_update(
        &self,
        l: &Local<'_>,
        old: &Value,
        latest: &Value,
        prefetched: &HashMap<String, AppResult<Value>>,
    ) -> AppResult<Option<Update>> {
        let pid = required(old, "project_id")?;
        if !pid.bytes().all(|b| b.is_ascii_alphanumeric())
            || latest["project_id"] != pid
            || !old["files"].as_array().is_some_and(|files| {
                files
                    .iter()
                    .any(|f| f["hashes"]["sha512"] == l.hashes.sha512)
            })
        {
            return Err(AppError::Other("Modrinth 项目或文件不匹配".into()));
        }
        self.remember(l, "modrinth", pid, required(old, "id")?);
        let doc = if mr_compatible(latest, l.loader, self.mc, self.channel) {
            latest
        } else {
            let versions = match prefetched.get(pid) {
                Some(Ok(v)) => v,
                Some(Err(e)) => return Err(AppError::Other(e.to_string())),
                None => return Err(AppError::Other("缺少项目版本列表".into())),
            };
            let Some(v) = versions
                .as_array()
                .ok_or_else(|| AppError::Other("无效项目版本列表".into()))?
                .iter()
                .filter(|v| {
                    v["project_id"] == pid && mr_compatible(v, l.loader, self.mc, self.channel)
                })
                .max_by_key(|v| v["date_published"].as_str())
            else {
                return Ok(None);
            };
            v
        };
        let current = required(old, "version_number")?;
        let next = required(doc, "version_number")?;
        if old["id"] == doc["id"]
            || !newer(
                current,
                next,
                required(old, "date_published")?,
                required(doc, "date_published")?,
            )
        {
            return Ok(None);
        }
        let file = doc["files"]
            .as_array()
            .and_then(|files| {
                files
                    .iter()
                    .find(|f| f["primary"] == true)
                    .or_else(|| files.first())
            })
            .ok_or_else(|| AppError::Other("更新缺少主文件".into()))?;
        let sha = required(&file["hashes"], "sha512")?;
        if sha.eq_ignore_ascii_case(&l.hashes.sha512) {
            return Ok(None);
        }
        let size = file["size"].as_u64();
        validate_update(Update {
            mod_hash: l.item.mod_hash.clone(),
            mod_name: l.item.mod_info.name.clone(),
            current_version: current.into(),
            latest_version: next.into(),
            source: "modrinth",
            project_id: pid.into(),
            version_id: required(doc, "id")?.into(),
            latest_file_name: required(file, "filename")?.into(),
            file_size: size.unwrap_or_default(),
            channel: self.channel,
            changelog_preview: doc["changelog"]
                .as_str()
                .map(|s| s.chars().take(180).collect()),
            url: required(file, "url")?.into(),
            spec: DownloadVerifySpec {
                sha512: Some(sha.into()),
                sha1: file["hashes"]["sha1"].as_str().map(str::to_owned),
                md5: None,
                expected_size: size,
                require_zip_magic: true,
            },
        })
    }

    #[cfg(test)]
    async fn mr_update(
        &self,
        l: &Local<'_>,
        old: &Value,
        latest: &Value,
    ) -> AppResult<Option<Update>> {
        self.mr_resolve_update(l, old, latest, &HashMap::new())
    }

    async fn cf_update_fallback(
        &self,
        job: &DownloadJob,
        l: &Local<'_>,
        key: &str,
        pid: u64,
        fid: u64,
        old: &Value,
        on_retry: impl Fn(u32, u32) + Copy,
    ) -> AppResult<Option<Update>> {
        let loader = marketplace::curseforge_loader_type(l.loader)
            .ok_or_else(|| AppError::Other("不支持的加载器".into()))?;
        let old_date = old["fileDate"].as_str().unwrap_or_default();
        let mut index = 0u32;
        let file = loop {
            let page = self
                .fetch_json(
                    job,
                    "CurseForge",
                    || {
                        let mut req = self
                            .client
                            .get(format!("{}/mods/{pid}/files", self.cf_base))
                            .header("x-api-key", key)
                            .query(&[
                                ("modLoaderType", loader),
                                ("pageSize", 50),
                                ("index", index),
                            ]);
                        if !self.mc.is_empty() {
                            req = req.query(&[("gameVersion", self.mc)]);
                        }
                        req
                    },
                    on_retry,
                )
                .await?;
            let files = page["data"]
                .as_array()
                .ok_or_else(|| AppError::Other("CurseForge 返回无效文件列表".into()))?;
            if let Some(f) = files
                .iter()
                .filter(|f| f["modId"] == pid && cf_compatible(f, l.loader, self.mc, self.channel))
                .max_by_key(|f| f["fileDate"].as_str())
            {
                break f.clone();
            }
            if cf_page_older_than_installed(files, old_date) {
                return Ok(None);
            }
            index += files.len() as u32;
            if files.is_empty()
                || index >= 10000
                || index as u64
                    >= page["pagination"]["totalCount"]
                        .as_u64()
                        .unwrap_or_default()
            {
                return Ok(None);
            }
        };
        cf_build_update(l, pid, fid, old, &file, self.channel)
    }
}

fn cf_hash(f: &Value, algo: u64) -> Option<String> {
    f["hashes"].as_array()?.iter().find(|v| v["algo"] == algo)?["value"]
        .as_str()
        .map(str::to_owned)
}
fn cf_matches(f: &Value, h: &FileHashes) -> bool {
    f["fileFingerprint"] == h.curseforge_murmur2
        && f["fileLength"] == h.size
        && cf_hash(f, 1).is_some_and(|v| v.eq_ignore_ascii_case(&h.sha1))
}
fn cf_compatible(f: &Value, loader: &str, mc: &str, channel: Channel) -> bool {
    let Some(kind) = cf_release_kind(f["releaseType"].as_u64()) else {
        return false;
    };
    f["isAvailable"] != false
        && channel.allows(kind)
        && contains(&f["gameVersions"], loader)
        && (mc.is_empty() || contains(&f["gameVersions"], mc))
}

fn loader_for<'a>(p: &'a PresetSummary, item: &'a PresetModItem) -> AppResult<&'a str> {
    let loader = match p.loader.as_str() {
        "forge-legacy" => "forge",
        "forge" | "fabric" | "quilt" | "neoforge" => &p.loader,
        _ => match item.mod_info.loader.as_str() {
            "forge-legacy" => "forge",
            v => v,
        },
    };
    if marketplace::curseforge_loader_type(loader).is_none() {
        return Err(AppError::Other("无法确定加载器".into()));
    }
    Ok(loader)
}

pub(crate) async fn check_preset_updates_v2(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    pid: &str,
    channel: Channel,
    only_mod_hashes: Option<&[String]>,
) -> AppResult<PresetUpdateCheckResult> {
    let preset = db.get_preset_summary(pid)?;
    let mut mods = db.get_preset_mods(pid)?;
    if let Some(filter) = only_mod_hashes.filter(|f| !f.is_empty()) {
        let wanted: HashSet<&str> = filter.iter().map(String::as_str).collect();
        mods.retain(|m| wanted.contains(m.mod_hash.as_str()));
    }
    if mods.is_empty() {
        return Ok(PresetUpdateCheckResult::default());
    }
    let result = check(job, db, storage, &preset, &mods, channel).await?;
    job.task.wait_if_paused().await?;
    Ok(result)
}

async fn check(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    p: &PresetSummary,
    mods: &[PresetModItem],
    channel: Channel,
) -> AppResult<PresetUpdateCheckResult> {
    let lookup = Lookup {
        db,
        storage,
        client: remote::scoped_client(&job.scheduler, reqwest::redirect::Policy::none(), true)?,
        mc: p.mc_version.trim(),
        channel,
        mr_base: MR,
        cf_base: CF,
        retry_base: Duration::from_millis(RETRY_BASE_MS),
        retry_max: Duration::from_millis(RETRY_MAX_MS),
    };
    check_with_lookup(job, db, storage, &lookup, p, mods, None).await
}

struct CfMatched<'a> {
    local: &'a Local<'a>,
    pid: u64,
    fid: u64,
    old_file: Value,
    had_mr_error: bool,
}

async fn check_with_lookup(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    lookup: &Lookup<'_>,
    p: &PresetSummary,
    mods: &[PresetModItem],
    cf_key_override: Option<Option<String>>,
) -> AppResult<PresetUpdateCheckResult> {
    job.task.wait_if_paused().await?;
    let mut report = PresetUpdateCheckResult::default();
    if mods.is_empty() {
        return Ok(report);
    }

    job.task.set_progress(
        0,
        mods.len(),
        "正在计算本地文件指纹",
        Some("hash".into()),
        Some(format!("共 {} 个模组，读取/计算哈希中…", mods.len())),
        None,
    );
    let hashed: Vec<AppResult<Local<'_>>> = {
        let _guard = storage.begin_write()?;
        mods.par_iter()
            .map(|item| {
                Ok(Local {
                    item,
                    loader: loader_for(p, item)?,
                    hashes: cached_hashes(db, storage, &item.mod_hash, item.mod_info.file_size)?,
                })
            })
            .collect()
    };
    let mut groups: BTreeMap<&str, Vec<&Local<'_>>> = BTreeMap::new();
    let mut total_local = 0usize;
    for (item, row) in mods.iter().zip(&hashed) {
        match row {
            Ok(local) => {
                total_local += 1;
                groups.entry(local.loader).or_default().push(local);
            }
            Err(e) => report
                .skipped_mods
                .push(format!("{} · {e}", item.file_name)),
        }
    }
    if total_local == 0 {
        return Ok(report);
    }

    // 1. Modrinth concurrent batch lookup
    let concurrency = api_concurrency(job);
    let mr_batches: Vec<&[&Local<'_>]> = groups
        .values()
        .flat_map(|group| group.chunks(100))
        .collect();
    let mr_done = AtomicUsize::new(0);
    let mr_matched_atomic = AtomicUsize::new(0);
    job.task.set_progress(
        0,
        total_local,
        "正在检查 Modrinth 更新",
        Some("modrinth".into()),
        Some(format!("0/{total_local} · 并发批量查询中")),
        None,
    );
    let mr_batches_ref = &mr_batches;
    let mr_results: Vec<(usize, AppResult<Vec<MrItemOutcome>>)> = stream::iter(0..mr_batches.len())
        .map(|idx| {
            let mr_done = &mr_done;
            let mr_matched_atomic = &mr_matched_atomic;
            async move {
                let batch = mr_batches_ref[idx];
                let res = lookup
                    .mr_batch(job, batch, |attempt, max| {
                        let done = mr_done.load(Ordering::Relaxed);
                        job.task.set_progress(
                            done,
                            total_local,
                            "正在检查 Modrinth 更新",
                            Some("modrinth".into()),
                            Some(format!(
                                "已检查 {done}/{total_local} · 网络波动，正在第 {attempt}/{max} 次重试…"
                            )),
                            None,
                        );
                    })
                    .await;
                let matched = res
                    .as_ref()
                    .map(|rows| {
                        rows.iter()
                            .filter(|r| matches!(r, MrItemOutcome::Matched(_)))
                            .count()
                    })
                    .unwrap_or(0);
                let done = mr_done.fetch_add(batch.len(), Ordering::AcqRel) + batch.len();
                let total_matched = mr_matched_atomic.fetch_add(matched, Ordering::AcqRel) + matched;
                job.task.set_progress(
                    done,
                    total_local,
                    "正在检查 Modrinth 更新",
                    Some("modrinth".into()),
                    Some(format!("已检查 {done}/{total_local} · 命中 {total_matched} 项")),
                    None,
                );
                (idx, res)
            }
        })
        .buffer_unordered(concurrency)
        .collect()
        .await;

    let mut mr_ordered: Vec<Option<AppResult<Vec<MrItemOutcome>>>> =
        (0..mr_batches.len()).map(|_| None).collect();
    for (idx, res) in mr_results {
        if let Err(AppError::Cancelled(msg)) = res {
            return Err(AppError::Cancelled(msg));
        }
        mr_ordered[idx] = Some(res);
    }

    let mut fallback: Vec<(&Local<'_>, bool)> = Vec::new();
    for (batch, res) in mr_batches.iter().zip(mr_ordered) {
        report.modrinth_checked += batch.len();
        match res.expect("every batch produces a result") {
            Err(e) => {
                push_unique(
                    &mut report.warnings,
                    format!("Modrinth 查询失败（{} 项）：{e}", batch.len()),
                );
                for &item in *batch {
                    fallback.push((item, true));
                }
            }
            Ok(rows) => {
                for (&item, outcome) in batch.iter().zip(rows) {
                    match outcome {
                        MrItemOutcome::Matched(update) => {
                            report.checked_count += 1;
                            report.updates.extend(update);
                        }
                        MrItemOutcome::Errored(e) => {
                            push_unique(
                                &mut report.warnings,
                                format!("Modrinth 查询失败（1 项）：{e}"),
                            );
                            fallback.push((item, true));
                        }
                        MrItemOutcome::Missed => fallback.push((item, false)),
                    }
                }
            }
        }
    }

    if fallback.is_empty() {
        return Ok(report);
    }

    // 2. CurseForge concurrent batch lookup (fingerprints -> batch mods -> batch files -> concurrent fallback)
    let key = match cf_key_override {
        Some(key) => key,
        None => match app_config::get_curseforge_api_key(db) {
            Ok(key) => key,
            Err(e) => {
                push_unique(
                    &mut report.warnings,
                    format!("CurseForge 配置读取失败（{} 项）：{e}", fallback.len()),
                );
                None
            }
        },
    }
    .map(|k| marketplace::sanitize_curseforge_key(&k))
    .filter(|k| !k.is_empty());

    let Some(key) = key else {
        for (l, had_mr_error) in fallback {
            if had_mr_error {
                push_unique(&mut report.failed_mod_hashes, l.item.mod_hash.clone());
                report.skipped_mods.push(format!(
                    "{} · Modrinth 查询失败，且未配置 CurseForge API Key",
                    l.item.file_name
                ));
            } else {
                report.skipped_mods.push(format!(
                    "{} · Modrinth 未命中，未配置 CurseForge API Key",
                    l.item.file_name
                ));
            }
        }
        return Ok(report);
    };

    let cf_total = fallback.len();
    report.curseforge_checked = cf_total;
    let fp_batches: Vec<&[(&Local<'_>, bool)]> = fallback.chunks(100).collect();
    let fp_done = AtomicUsize::new(0);
    let fp_matched_atomic = AtomicUsize::new(0);
    job.task.set_progress(
        0,
        cf_total,
        "正在匹配 CurseForge 指纹",
        Some("curseforge-fingerprint".into()),
        Some(format!("0/{cf_total} · 批量匹配文件指纹")),
        None,
    );

    let fp_batches_ref = &fp_batches;
    let fp_results: Vec<(usize, AppResult<Value>)> = stream::iter(0..fp_batches.len())
        .map(|idx| {
            let key = key.as_str();
            let fp_done = &fp_done;
            let fp_matched_atomic = &fp_matched_atomic;
            async move {
                let batch = fp_batches_ref[idx];
                let fps: Vec<_> = batch
                    .iter()
                    .map(|(l, _)| l.hashes.curseforge_murmur2)
                    .collect();
                let body = json!({ "fingerprints": fps });
                let res = lookup
                    .fetch_json(
                        job,
                        "CurseForge",
                        || {
                            lookup
                                .client
                                .post(format!("{}/fingerprints/432", lookup.cf_base))
                                .header("x-api-key", key)
                                .json(&body)
                        },
                        |attempt, max| {
                            let done = fp_done.load(Ordering::Relaxed);
                            job.task.set_progress(
                                done,
                                cf_total,
                                "正在匹配 CurseForge 指纹",
                                Some("curseforge-fingerprint".into()),
                                Some(format!(
                                    "已匹配 {done}/{cf_total} · 网络波动，正在第 {attempt}/{max} 次重试…"
                                )),
                                None,
                            );
                        },
                    )
                    .await;
                let matched_in_chunk = res
                    .as_ref()
                    .ok()
                    .and_then(|d| d["data"]["exactMatches"].as_array())
                    .map(Vec::len)
                    .unwrap_or(0);
                let done = fp_done.fetch_add(batch.len(), Ordering::AcqRel) + batch.len();
                let total_matched = fp_matched_atomic
                    .fetch_add(matched_in_chunk, Ordering::AcqRel)
                    + matched_in_chunk;
                job.task.set_progress(
                    done,
                    cf_total,
                    "正在匹配 CurseForge 指纹",
                    Some("curseforge-fingerprint".into()),
                    Some(format!("已匹配 {done}/{cf_total} · 命中 {total_matched} 项")),
                    None,
                );
                (idx, res)
            }
        })
        .buffer_unordered(concurrency)
        .collect()
        .await;

    let mut fp_ordered: Vec<Option<AppResult<Value>>> =
        (0..fp_batches.len()).map(|_| None).collect();
    for (idx, res) in fp_results {
        if let Err(AppError::Cancelled(msg)) = res {
            return Err(AppError::Cancelled(msg));
        }
        fp_ordered[idx] = Some(res);
    }

    let mut matched_items: Vec<CfMatched<'_>> = Vec::new();
    let mut known_files: HashMap<u64, Value> = HashMap::new();
    for (batch, res) in fp_batches.iter().zip(fp_ordered) {
        let data = match res.expect("every fingerprint batch produces a result") {
            Ok(doc) => doc,
            Err(e) => {
                push_unique(
                    &mut report.warnings,
                    format!("CurseForge 指纹查询失败（{} 项）：{e}", batch.len()),
                );
                for &(l, _) in *batch {
                    push_unique(&mut report.failed_mod_hashes, l.item.mod_hash.clone());
                    report
                        .skipped_mods
                        .push(format!("{} · CurseForge 查询失败", l.item.file_name));
                }
                continue;
            }
        };
        let Some(exact) = data["data"]["exactMatches"].as_array() else {
            push_unique(
                &mut report.warnings,
                format!("CurseForge 查询失败（{} 项）：无效指纹列表", batch.len()),
            );
            for &(l, _) in *batch {
                push_unique(&mut report.failed_mod_hashes, l.item.mod_hash.clone());
                report
                    .skipped_mods
                    .push(format!("{} · CurseForge 返回异常", l.item.file_name));
            }
            continue;
        };
        for m in exact {
            if let Some(latest_files) = m["latestFiles"].as_array() {
                for f in latest_files {
                    if let Some(id) = f["id"].as_u64() {
                        known_files.entry(id).or_insert_with(|| f.clone());
                    }
                }
            }
        }
        for &(l, had_mr_error) in *batch {
            // Murmur2 is a lookup hint only. Require an exact platform checksum and length.
            let matched = exact
                .iter()
                .map(|m| &m["file"])
                .find(|f| cf_matches(f, &l.hashes));
            match matched {
                Some(file) => {
                    let Some(pid) = file["modId"].as_u64() else {
                        push_unique(&mut report.failed_mod_hashes, l.item.mod_hash.clone());
                        report
                            .skipped_mods
                            .push(format!("{} · CurseForge 缺少项目 ID", l.item.file_name));
                        continue;
                    };
                    let Some(fid) = file["id"].as_u64() else {
                        push_unique(&mut report.failed_mod_hashes, l.item.mod_hash.clone());
                        report
                            .skipped_mods
                            .push(format!("{} · CurseForge 缺少文件 ID", l.item.file_name));
                        continue;
                    };
                    lookup.remember(l, "curseforge", &pid.to_string(), &fid.to_string());
                    matched_items.push(CfMatched {
                        local: l,
                        pid,
                        fid,
                        old_file: file.clone(),
                        had_mr_error,
                    });
                }
                None => {
                    if had_mr_error {
                        push_unique(&mut report.failed_mod_hashes, l.item.mod_hash.clone());
                        report.skipped_mods.push(format!(
                            "{} · Modrinth 查询失败，且 CurseForge 未命中",
                            l.item.file_name
                        ));
                    } else {
                        report
                            .skipped_mods
                            .push(format!("{} · 未能匹配平台文件", l.item.file_name));
                    }
                }
            }
        }
    }

    if matched_items.is_empty() {
        return Ok(report);
    }

    let matched_total = matched_items.len();

    // 2b. Batch project metadata via POST /v1/mods to resolve most updates in O(N/50) requests.
    let mut mod_indexes: HashMap<u64, Vec<Value>> = HashMap::new();
    if !lookup.mc.is_empty() {
        let mut unique_pids: Vec<u64> = matched_items.iter().map(|m| m.pid).collect();
        unique_pids.sort_unstable();
        unique_pids.dedup();
        let pid_chunks: Vec<Vec<u64>> = unique_pids.chunks(50).map(|c| c.to_vec()).collect();
        let idx_done = AtomicUsize::new(0);
        let pid_total = unique_pids.len();
        job.task.set_progress(
            0,
            matched_total,
            "正在检查 CurseForge 更新",
            Some("curseforge-index".into()),
            Some(format!("已匹配 {matched_total} 项 · 批量拉取版本索引…")),
            None,
        );
        let mod_docs: Vec<AppResult<Value>> = stream::iter(pid_chunks)
            .map(|chunk| {
                let key = key.as_str();
                let idx_done = &idx_done;
                async move {
                    let count = chunk.len();
                    let body = json!({ "modIds": chunk });
                    let res = lookup
                        .fetch_json(
                            job,
                            "CurseForge",
                            || {
                                lookup
                                    .client
                                    .post(format!("{}/mods", lookup.cf_base))
                                    .header("x-api-key", key)
                                    .json(&body)
                            },
                            |attempt, max| {
                                let done = idx_done.load(Ordering::Relaxed);
                                job.task.set_progress(
                                    0,
                                    matched_total,
                                    "正在检查 CurseForge 更新",
                                    Some("curseforge-index".into()),
                                    Some(format!(
                                        "拉取项目索引 {done}/{pid_total} · 网络波动，正在第 {attempt}/{max} 次重试…"
                                    )),
                                    None,
                                );
                            },
                        )
                        .await;
                    let done = idx_done.fetch_add(count, Ordering::AcqRel) + count;
                    job.task.set_progress(
                        0,
                        matched_total,
                        "正在检查 CurseForge 更新",
                        Some("curseforge-index".into()),
                        Some(format!("已拉取项目索引 {done}/{pid_total}")),
                        None,
                    );
                    res
                }
            })
            .buffer_unordered(concurrency)
            .collect()
            .await;

        for res in mod_docs {
            match res {
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Ok(doc) => {
                    if let Some(mods_arr) = doc["data"].as_array() {
                        for m in mods_arr {
                            if let Some(mid) = m["id"].as_u64() {
                                if let Some(files) = m["latestFiles"].as_array() {
                                    for f in files {
                                        if let Some(id) = f["id"].as_u64() {
                                            known_files.entry(id).or_insert_with(|| f.clone());
                                        }
                                    }
                                }
                                if let Some(indexes) = m["latestFilesIndexes"].as_array() {
                                    mod_indexes.insert(mid, indexes.clone());
                                }
                            }
                        }
                    }
                }
                Err(_) => {
                    // Best-effort fast path; any missing mods fall through to per-mod fallback.
                }
            }
        }
    }

    // Classify matched mods using latestFilesIndexes.
    let mut resolved_count = 0usize;
    let mut candidates: Vec<(CfMatched<'_>, u64)> = Vec::new();
    let mut fallback_items: Vec<CfMatched<'_>> = Vec::new();
    for item in matched_items {
        let fast_best = marketplace::curseforge_loader_type(item.local.loader).and_then(|loader| {
            mod_indexes.get(&item.pid).and_then(|indexes| {
                cf_index_best_file_id(indexes, lookup.mc, loader, lookup.channel)
            })
        });
        match fast_best {
            Some(best_fid) if best_fid == item.fid => {
                report.checked_count += 1;
                resolved_count += 1;
            }
            Some(best_fid) => candidates.push((item, best_fid)),
            None => fallback_items.push(item),
        }
    }

    // 2c. Batch-fetch missing candidate File metadata via POST /v1/mods/files.
    let mut missing_file_ids: Vec<u64> = candidates
        .iter()
        .map(|(_, fid)| *fid)
        .filter(|fid| !known_files.contains_key(fid))
        .collect();
    missing_file_ids.sort_unstable();
    missing_file_ids.dedup();
    if !missing_file_ids.is_empty() {
        let fid_chunks: Vec<Vec<u64>> = missing_file_ids.chunks(50).map(|c| c.to_vec()).collect();
        job.task.set_progress(
            resolved_count,
            matched_total,
            "正在检查 CurseForge 更新",
            Some("curseforge-files".into()),
            Some(format!(
                "已快速确认 {resolved_count}/{matched_total} · 批量获取 {} 个候选版本详情…",
                missing_file_ids.len()
            )),
            None,
        );
        let file_docs: Vec<AppResult<Value>> = stream::iter(fid_chunks)
            .map(|chunk| {
                let key = key.as_str();
                async move {
                    let body = json!({ "fileIds": chunk });
                    lookup
                        .fetch_json(
                            job,
                            "CurseForge",
                            || {
                                lookup
                                    .client
                                    .post(format!("{}/mods/files", lookup.cf_base))
                                    .header("x-api-key", key)
                                    .json(&body)
                            },
                            |_, _| {},
                        )
                        .await
                }
            })
            .buffer_unordered(concurrency)
            .collect()
            .await;

        for res in file_docs {
            match res {
                Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
                Ok(doc) => {
                    if let Some(files) = doc["data"].as_array() {
                        for f in files {
                            if let Some(id) = f["id"].as_u64() {
                                known_files.insert(id, f.clone());
                            }
                        }
                    }
                }
                Err(_) => {
                    // Any unresolved candidate drops cleanly to per-mod fallback below.
                }
            }
        }
    }

    for (item, best_fid) in candidates {
        let resolved = known_files.get(&best_fid).filter(|file| {
            file["modId"] == item.pid
                && cf_compatible(file, item.local.loader, lookup.mc, lookup.channel)
        });
        match resolved {
            Some(file) => match cf_build_update(
                item.local,
                item.pid,
                item.fid,
                &item.old_file,
                file,
                lookup.channel,
            ) {
                Ok(update) => {
                    report.checked_count += 1;
                    report.updates.extend(update);
                    resolved_count += 1;
                }
                Err(_) => fallback_items.push(item),
            },
            None => fallback_items.push(item),
        }
    }

    // 2d. Concurrent per-mod fallback only for items not covered by latestFilesIndexes.
    if fallback_items.is_empty() {
        job.task.set_progress(
            matched_total,
            matched_total,
            "正在检查 CurseForge 更新",
            Some("curseforge".into()),
            Some(format!(
                "已完成 {matched_total}/{matched_total} · 发现 {} 个更新",
                report.updates.len()
            )),
            None,
        );
        return Ok(report);
    }

    let cf_done = AtomicUsize::new(resolved_count);
    let cf_updates_found = AtomicUsize::new(report.updates.len());
    job.task.set_progress(
        resolved_count,
        matched_total,
        "正在检查 CurseForge 更新",
        Some("curseforge".into()),
        Some(format!(
            "已检查 {resolved_count}/{matched_total} · 正在并发查询剩余 {} 项",
            fallback_items.len()
        )),
        None,
    );

    let fallback_ref = &fallback_items;
    let fallback_results: Vec<(usize, AppResult<Option<Update>>)> =
        stream::iter(0..fallback_items.len())
            .map(|idx| {
                let key = key.as_str();
                let cf_done = &cf_done;
                let cf_updates_found = &cf_updates_found;
                async move {
                    let item = &fallback_ref[idx];
                    let res = lookup
                        .cf_update_fallback(
                            job,
                            item.local,
                            key,
                            item.pid,
                            item.fid,
                            &item.old_file,
                            |attempt, max| {
                                let done = cf_done.load(Ordering::Relaxed);
                                job.task.set_progress(
                                    done,
                                    matched_total,
                                    "正在检查 CurseForge 更新",
                                    Some("curseforge".into()),
                                    Some(format!(
                                        "已检查 {done}/{matched_total} · 网络波动，正在第 {attempt}/{max} 次重试…"
                                    )),
                                    None,
                                );
                            },
                        )
                        .await;
                    let done = cf_done.fetch_add(1, Ordering::AcqRel) + 1;
                    let found = if matches!(&res, Ok(Some(_))) {
                        cf_updates_found.fetch_add(1, Ordering::AcqRel) + 1
                    } else {
                        cf_updates_found.load(Ordering::Relaxed)
                    };
                    job.task.set_progress(
                        done,
                        matched_total,
                        "正在检查 CurseForge 更新",
                        Some("curseforge".into()),
                        Some(format!("已检查 {done}/{matched_total} · 发现 {found} 个更新")),
                        None,
                    );
                    (idx, res)
                }
            })
            .buffer_unordered(concurrency)
            .collect()
            .await;

    let mut cf_err_count = 0usize;
    let mut cf_last_err: Option<String> = None;
    for (idx, res) in fallback_results {
        let item = &fallback_items[idx];
        match res {
            Err(AppError::Cancelled(msg)) => return Err(AppError::Cancelled(msg)),
            Ok(update) => {
                report.checked_count += 1;
                report.updates.extend(update);
            }
            Err(e) => {
                cf_err_count += 1;
                cf_last_err = Some(e.to_string());
                push_unique(
                    &mut report.failed_mod_hashes,
                    item.local.item.mod_hash.clone(),
                );
                let suffix = if item.had_mr_error {
                    "Modrinth 与 CurseForge 均查询失败"
                } else {
                    "CurseForge 版本查询失败"
                };
                report
                    .skipped_mods
                    .push(format!("{} · {suffix}", item.local.item.file_name));
            }
        }
    }
    if cf_err_count > 0 {
        let reason = cf_last_err.unwrap_or_else(|| "网络请求失败".into());
        push_unique(
            &mut report.warnings,
            format!("CurseForge 查询失败（{cf_err_count} 项）：{reason}"),
        );
    }

    Ok(report)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    mod_hash: String,
    source: String,
    project_id: String,
    version_id: String,
    channel: Channel,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdatesResult {
    updated_count: usize,
    failed_items: Vec<String>,
    snapshot_id: Option<String>,
    synced_to_game: bool,
    sync_error: Option<String>,
}

struct Staged(PathBuf);
impl Drop for Staged {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn swap(db: &Database, pid: &str, old: &str, info: &crate::models::ModInfo) -> AppResult<()> {
    db.with_conn(|c| {
        let tx = c.transaction()?;
        let changed = tx.execute(
            "UPDATE preset_mods SET mod_hash=?1,file_name=?2 WHERE preset_id=?3 AND mod_hash=?4
             AND NOT EXISTS (SELECT 1 FROM preset_mods WHERE preset_id=?3 AND mod_hash<>?4
                             AND file_name=?2 COLLATE NOCASE)",
            rusqlite::params![info.hash, info.default_file_name, pid, old],
        )?;
        if changed != 1 {
            return Err(AppError::Other("原模组已移除或目标文件名冲突".into()));
        }
        tx.execute(
            "UPDATE presets SET updated_at=?1 WHERE id=?2",
            rusqlite::params![chrono::Utc::now().to_rfc3339(), pid],
        )?;
        tx.commit()?;
        Ok(())
    })
}

fn install(
    db: &Database,
    cas: &CasStorage,
    p: &PresetSummary,
    old: &PresetModItem,
    update: &Update,
    path: &Path,
    h: &FileHashes,
) -> AppResult<()> {
    cas.verify_blob(&old.mod_hash)?;
    if old.mod_hash == h.sha256 {
        return Err(AppError::Other("新旧文件完全相同".into()));
    }
    zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let parsed = mod_parser::parse_mod_from_file(path, h.sha256.clone(), h.size);
    let mut info = parsed.info;
    let loader = loader_for(p, old)?;
    if !(info.supports_loader(loader)
        || (loader == "quilt" && info.supports_loader("fabric"))
        || (loader == "forge" && info.supports_loader("forge-legacy")))
    {
        return Err(AppError::Other("新文件缺少兼容的模组元数据".into()));
    }
    if !old.mod_info.all_loaders().is_empty() && info.mod_id != old.mod_info.mod_id {
        return Err(AppError::Other("模组 ID 与原文件不一致".into()));
    }
    if let (Ok(a), Ok(b)) = (
        semver::Version::parse(old.mod_info.version.trim_start_matches('v')),
        semver::Version::parse(info.version.trim_start_matches('v')),
    ) {
        if b.cmp_precedence(&a).is_lt() {
            return Err(AppError::Other("拒绝安装较旧的模组版本".into()));
        }
    }
    let (hash, size, _) = cas.store_blob_from_file(path)?;
    if hash != h.sha256 || size != h.size {
        return Err(AppError::Other("下载文件已变化".into()));
    }
    info.default_file_name = update.latest_file_name.clone();
    if let Some(icon) = parsed.icon_bytes {
        cas.store_icon(&info.hash, &icon)?;
    }
    db.upsert_mod(&info)?;
    db.upsert_mod_hashes(h)?;
    db.upsert_mod_source(
        &info.hash,
        update.source,
        &update.project_id,
        &update.version_id,
    )?;
    swap(db, &p.id, &old.mod_hash, &info)
}

pub(crate) async fn apply_preset_updates_v2(
    job: &DownloadJob,
    db: &Database,
    storage: &CasStorage,
    pid: &str,
    items: &[Selection],
    create_snapshot_first: bool,
    game_mods_dir: Option<&Path>,
    disabled_mode: &str,
) -> AppResult<ApplyUpdatesResult> {
    let mut result = ApplyUpdatesResult::default();
    let Some(first) = items.first() else {
        return Ok(result);
    };
    if items.iter().any(|i| i.channel != first.channel) {
        return Err(AppError::InvalidInput("请选择同一发布通道".into()));
    }
    let _pending = storage.reserve_install()?;
    let p = db.get_preset_summary(pid)?;
    let mut mods = db.get_preset_mods(pid)?;
    mods.retain(|m| items.iter().any(|i| i.mod_hash == m.mod_hash));
    // Re-resolve only selected hashes. No URL, size or digest from IPC is trusted.
    let checked = check(job, db, storage, &p, &mods, first.channel).await?;
    let client = remote::build_modpack_download_client(&job.scheduler)?;
    let mut staged = vec![];
    let mut seen = std::collections::HashSet::new();
    for (idx, item) in items.iter().enumerate() {
        job.task.wait_if_paused().await?;
        job.task.set_progress(
            idx,
            items.len(),
            "正在下载模组更新",
            Some("download".into()),
            None,
            None,
        );
        if !seen.insert(&item.mod_hash) {
            continue;
        }
        let Some(old) = mods.iter().find(|m| m.mod_hash == item.mod_hash) else {
            let msg = format!("{} · 已从预设移除", item.mod_hash);
            job.failure(&msg);
            result.failed_items.push(msg);
            continue;
        };
        let Some(update) = checked.updates.iter().find(|u| {
            u.mod_hash == item.mod_hash
                && u.source == item.source
                && u.project_id == item.project_id
                && u.version_id == item.version_id
        }) else {
            job.failure(&old.file_name);
            result.failed_items.push(format!(
                "{} · {}，请重新检查",
                old.file_name,
                checked
                    .warnings
                    .first()
                    .map(String::as_str)
                    .unwrap_or("平台或版本已变化")
            ));
            continue;
        };
        let file = Staged(
            storage
                .data_dir()
                .join(format!("{}.update.jar", uuid::Uuid::new_v4())),
        );
        match remote::download_remote_file_verified(
            job,
            &client,
            std::slice::from_ref(&update.url),
            &file.0,
            &update.latest_file_name,
            &update.spec,
        )
        .await
        {
            Ok(h) => staged.push((old, update, file, h)),
            Err(e) => result.failed_items.push(format!("{} · {e}", old.file_name)),
        }
    }
    job.task.wait_if_paused().await?;
    if staged.is_empty() {
        return Ok(result);
    }
    job.commit().await?;
    // No storage locks across network awaits. Snapshot the precise state we will modify.
    let _guard = storage.begin_write()?;
    let current = db.get_preset_summary(pid)?;
    if (current.mc_version, current.loader) != (p.mc_version.clone(), p.loader.clone()) {
        return Err(AppError::Other("预设版本或加载器已变化，请重新检查".into()));
    }
    if create_snapshot_first {
        result.snapshot_id = Some(snapshots::create_preset_snapshot(
            db,
            pid,
            "升级前自动快照",
            "before_update",
        )?);
    }
    for (old, update, file, h) in staged {
        job.task.set_progress(
            result.updated_count + result.failed_items.len() + 1,
            items.len(),
            format!("正在安装 {}", update.latest_file_name),
            Some("commit".into()),
            None,
            None,
        );
        match install(db, storage, &p, old, update, &file.0, &h) {
            Ok(()) => result.updated_count += 1,
            Err(e) => {
                job.failure(&old.file_name);
                result.failed_items.push(format!("{} · {e}", old.file_name));
            }
        }
    }
    if result.updated_count > 0 {
        match snapshots::sync_if_active(db, storage, pid, game_mods_dir, disabled_mode) {
            Ok(synced) => result.synced_to_game = synced,
            Err(e) => {
                job.failure("同步游戏目录失败");
                result.sync_error = Some(e.to_string());
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_preset(db: &Database, loader: &str) -> PresetSummary {
        db.create_preset(&crate::models::CreatePresetInput {
            name: "test".into(),
            description: String::new(),
            mc_version: "1.21".into(),
            loader: loader.into(),
            accent_color: String::new(),
        })
        .unwrap()
    }

    #[test]
    fn empty_staging_preserves_failures_without_creating_a_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, "fabric");
        // A non-empty selection whose only mod disappeared before revalidation.
        let stale = Selection {
            mod_hash: CasStorage::hash_bytes(b"removed"),
            source: "modrinth".into(),
            project_id: "example".into(),
            version_id: "new".into(),
            channel: Channel::Release,
        };
        let job = DownloadJob::test(tmp.path());
        let result = tauri::async_runtime::block_on(apply_preset_updates_v2(
            &job,
            &db,
            &cas,
            &p.id,
            &[stale],
            true,
            None,
            "omit",
        ))
        .unwrap();
        assert_eq!(result.failed_items.len(), 1);
        assert_eq!(result.updated_count, 0);
        assert!(result.snapshot_id.is_none());
        assert!(snapshots::list_preset_snapshots(&db, &p.id)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn verified_release_installs_and_rolls_back_without_trusting_another_project() {
        fabric_jar_round_trip("fabric");
    }

    #[test]
    fn quilt_preset_accepts_an_update_with_only_fabric_metadata() {
        fabric_jar_round_trip("quilt");
    }

    fn fabric_jar_round_trip(loader: &str) {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, loader);
        let jar = |version: &str| {
            let path = tmp.path().join(format!("example-{version}.jar"));
            let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            writer
                .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer
                .write_all(
                    json!({"schemaVersion":1,"id":"example","version":version,"name":"Example"})
                        .to_string()
                        .as_bytes(),
                )
                .unwrap();
            writer.finish().unwrap();
            path
        };
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[jar("1.0.0")], Some(&p.id), |_| {})
            .unwrap();
        let old = db.get_preset_mods(&p.id).unwrap().remove(0);
        let local = Local {
            item: &old,
            loader,
            hashes: cached_hashes(&db, &cas, &old.mod_hash, old.mod_info.file_size).unwrap(),
        };
        let path = jar("2.0.0");
        let hashes = compute_file_hashes(&path).unwrap();
        let installed = json!({"id":"old","project_id":"example","version_number":"1.0.0","date_published":"2025-01-01T00:00:00Z",
            "files":[{"hashes":{"sha512":local.hashes.sha512}}]});
        let mut latest = json!({"id":"new","project_id":"other","version_number":"2.0.0","date_published":"2026-01-01T00:00:00Z",
            "loaders":[loader],"game_versions":["1.21"],"version_type":"release",
            "files":[{"filename":"example-2.0.0.jar","size":hashes.size,"hashes":{"sha512":hashes.sha512},"url":"https://cdn.modrinth.com/example.jar"}]});
        let lookup = Lookup {
            db: &db,
            storage: &cas,
            client: Client::new(),
            mc: "1.21",
            channel: Channel::Release,
            mr_base: MR,
            cf_base: CF,
            retry_base: Duration::from_millis(10),
            retry_max: Duration::from_millis(50),
        };
        let resolve =
            |v: &Value| tauri::async_runtime::block_on(lookup.mr_update(&local, &installed, v));
        assert!(resolve(&latest).is_err());
        latest["project_id"] = json!("example");
        let update = resolve(&latest).unwrap().unwrap();
        let id = snapshots::create_preset_snapshot(&db, &p.id, "before", "before_update").unwrap();
        install(&db, &cas, &p, &old, &update, &path, &hashes).unwrap();
        assert_eq!(
            db.get_preset_mods(&p.id).unwrap()[0].mod_info.version,
            "2.0.0"
        );
        assert_eq!(db.get_mod_hashes(&hashes.sha256).unwrap(), Some(hashes));
        snapshots::restore_preset_snapshot(&db, &cas, &p.id, &id, None, "omit").unwrap();
        assert_eq!(db.get_preset_mods(&p.id).unwrap()[0].mod_hash, old.mod_hash);

        // A late lookup after GC must not turn a provenance FK failure into a platform error.
        db.delete_preset(&p.id).unwrap();
        assert!(db
            .delete_orphan_mods_atomic()
            .unwrap()
            .contains(&old.mod_hash));
        assert!(resolve(&latest).unwrap().is_some());
    }

    #[test]
    fn cache_survives_reopen_and_does_not_reread_blobs() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let path = tmp.path().join("a.jar");
        std::fs::write(&path, b"test").unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[path], None, |_| {}).unwrap();
        let hash = CasStorage::hash_bytes(b"test");
        let h = cached_hashes(&db, &cas, &hash, 4).unwrap();
        assert_eq!(h.md5, "098f6bcd4621d373cade4e832627b4f6");
        assert_eq!(h.sha512.len(), 128);
        let mut file = json!({"fileFingerprint": h.curseforge_murmur2, "fileLength":4,
            "hashes":[{"algo":1,"value":h.sha1}]});
        assert!(cf_matches(&file, &h));
        file["hashes"][0]["value"] = json!("colliding-fingerprint");
        assert!(!cf_matches(&file, &h));
        assert_eq!(
            h.curseforge_murmur2,
            crate::core::modpack::hash::curseforge_murmur2_bytes(b"test")
        );
        drop(db);
        let db = Database::open(&cas.db_path()).unwrap();
        assert_eq!(db.get_mod_hashes(&hash).unwrap(), Some(h.clone()));
        db.with_conn(|c| {
            c.execute("UPDATE mod_hashes SET computed_at='cached'", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(cached_hashes(&db, &cas, &hash, 4).unwrap(), h);
        assert_eq!(
            db.with_conn(|c| Ok(c
                .query_row("SELECT computed_at FROM mod_hashes", [], |r| r
                    .get::<_, String>(0))?))
                .unwrap(),
            "cached"
        );
    }
    #[test]
    fn swap_keeps_disabled_state_and_rejects_stale_selection() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let pid = db
            .create_preset(&crate::models::CreatePresetInput {
                name: "preset".into(),
                description: String::new(),
                mc_version: "1.21".into(),
                loader: "fabric".into(),
                accent_color: String::new(),
            })
            .unwrap()
            .id;
        let path = tmp.path().join("a.jar.disabled");
        std::fs::write(&path, b"test").unwrap();
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[path], Some(&pid), |_| {}).unwrap();
        let old = db.get_preset_mods(&pid).unwrap().remove(0);
        let mut info = old.mod_info.clone();
        info.hash = cas.store_blob_from_bytes(b"new").unwrap().0;
        info.supported_loaders = vec![
            crate::models::ModLoader::Fabric,
            crate::models::ModLoader::Quilt,
        ];
        db.upsert_mod(&info).unwrap();
        swap(&db, &pid, &old.mod_hash, &info).unwrap();
        assert!(swap(&db, &pid, &old.mod_hash, &info).is_err());
        let item = db.get_preset_mods(&pid).unwrap().remove(0);
        assert!(!item.enabled);
        assert_eq!(item.mod_info.supported_loaders, info.supported_loaders);
        db.upsert_mod_source(&info.hash, "curseforge", "123", "456")
            .unwrap();
        db.upsert_mod_source(&info.hash, "modrinth", "pid", "vid")
            .unwrap();
        assert_eq!(
            db.with_conn(|c| Ok(c.query_row(
                "SELECT file_id FROM mod_sources WHERE source='curseforge'",
                [],
                |r| r.get::<_, String>(0)
            )?))
            .unwrap(),
            "456"
        );
    }
    #[test]
    fn platform_filters_reject_mismatched_loaders_and_previews() {
        let mr = json!({"loaders":["fabric"],"game_versions":["1.21"],"version_type":"beta"});
        let cf = json!({"gameVersions":["Fabric","1.21"],"releaseType":2});
        assert!(mr_compatible(&mr, "fabric", "1.21", Channel::Beta));
        assert!(!mr_compatible(&mr, "fabric", "1.21", Channel::Release));
        assert!(!cf_compatible(&cf, "forge", "1.21", Channel::Alpha));
        assert!(!cf_compatible(&cf, "fabric", "1.20", Channel::Alpha));
        assert!(cf_compatible(&cf, "fabric", "1.21", Channel::Beta));
    }
    #[test]
    fn channels_are_inclusive() {
        assert!(!Channel::Release.allows("beta"));
        assert!(Channel::Beta.allows("release"));
        assert!(Channel::Beta.allows("beta"));
        assert!(!Channel::Beta.allows("alpha"));
        assert!(Channel::Alpha.allows("alpha"));
        assert!(!Channel::Alpha.allows("unknown"));
    }
    #[test]
    fn platform_failure_falls_back_without_discarding_success() {
        let mut report = PresetUpdateCheckResult::default();
        let mut fallback = vec![];
        route_batch(
            "Modrinth",
            &[1, 2],
            Err(AppError::Other("offline".into())),
            &mut report,
            &mut fallback,
        );
        assert_eq!(fallback, [1, 2]);
        route_batch(
            "CurseForge",
            &fallback,
            Ok(vec![Some(Ok(None)), None]),
            &mut report,
            &mut vec![],
        );
        assert_eq!(report.checked_count, 1);
        assert!(report.warnings[0].contains("offline"));
        assert!(report.warnings[0].contains('2'));
        route_batch(
            "CurseForge",
            &[2],
            Err(AppError::Other("timeout".into())),
            &mut report,
            &mut vec![],
        );
        assert_eq!(report.checked_count, 1);
        assert_eq!(report.warnings.len(), 2);
    }
    #[test]
    fn reject_downgrades_even_when_republished() {
        assert!(!newer(
            "Example 1.2.0",
            "Example 1.2.0-beta2",
            "2026-01-01T00:00:00Z",
            "2026-02-01T00:00:00Z"
        ));
        assert!(newer(
            "Example 1.2.0-rc2",
            "Example 1.2.0",
            "2026-01-01T00:00:00Z",
            "2026-02-01T00:00:00Z"
        ));
        assert!(!newer(
            "1.10.0",
            "1.9.9",
            "2026-01-01T00:00:00Z",
            "2026-02-01T00:00:00Z"
        ));
        assert!(!newer("1.2.0", "1.2.0-beta.2", "", ""));
        assert!(newer("fabric-build9", "fabric-build10", "", ""));
        assert!(!newer(
            "1.0.0",
            "2.0.0",
            "2026-01-01T00:00:00Z",
            "2025-01-01T00:00:00Z"
        ));
    }

    fn spawn_mock_http(
        handler: impl Fn(&str, &str, &str) -> (u16, Vec<(&'static str, &'static str)>, String)
            + Send
            + Sync
            + 'static,
    ) -> String {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let handler = Arc::clone(&handler);
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let header_end = loop {
                        let Ok(n) = stream.read(&mut chunk) else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let content_len = head
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + content_len {
                        let Ok(n) = stream.read(&mut chunk) else {
                            break;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let first = head.lines().next().unwrap_or("");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let body = String::from_utf8_lossy(
                        &buf[header_end..buf.len().min(header_end + content_len)],
                    )
                    .to_string();
                    let (status, headers, resp_body) = handler(method, path, &body);
                    let reason = match status {
                        200 => "OK",
                        403 => "Forbidden",
                        429 => "Too Many Requests",
                        503 => "Service Unavailable",
                        _ => "Error",
                    };
                    let mut resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                        resp_body.len()
                    );
                    for (k, v) in headers {
                        resp.push_str(&format!("{k}: {v}\r\n"));
                    }
                    resp.push_str("\r\n");
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.write_all(resp_body.as_bytes());
                    let _ = stream.flush();
                });
            }
        });
        format!("http://{addr}")
    }

    fn make_test_jar(dir: &Path, mod_id: &str, version: &str) -> PathBuf {
        use std::io::Write;
        let path = dir.join(format!("{mod_id}-{version}.jar"));
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        writer
            .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(
                json!({"schemaVersion":1,"id":mod_id,"version":version,"name":mod_id})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap();
        writer.finish().unwrap();
        path
    }

    #[test]
    fn modrinth_transient_503_retries_and_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, "fabric");
        let jar = make_test_jar(tmp.path(), "alpha", "1.0.0");
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[jar], Some(&p.id), |_| {}).unwrap();
        let mods = db.get_preset_mods(&p.id).unwrap();
        let h = cached_hashes(&db, &cas, &mods[0].mod_hash, mods[0].mod_info.file_size).unwrap();
        let sha = h.sha512.clone();
        let new_sha = "b".repeat(128);
        let attempts = std::sync::Arc::new(AtomicUsize::new(0));
        let attempts_ref = std::sync::Arc::clone(&attempts);

        let base = spawn_mock_http(move |_method, path, _body| {
            if path == "/mr/version_files/update" {
                let n = attempts_ref.fetch_add(1, Ordering::AcqRel);
                if n == 0 {
                    return (503, vec![], json!({"error": "busy"}).to_string());
                }
                return (
                    200,
                    vec![],
                    json!({
                        sha.clone(): {
                            "id": "v2",
                            "project_id": "projalpha",
                            "version_number": "2.0.0",
                            "date_published": "2026-02-01T00:00:00Z",
                            "loaders": ["fabric"],
                            "game_versions": ["1.21"],
                            "version_type": "release",
                            "files": [{
                                "primary": true,
                                "filename": "alpha-2.0.0.jar",
                                "size": 1234,
                                "hashes": {"sha512": new_sha.clone()},
                                "url": "https://cdn.modrinth.com/data/projalpha/alpha-2.0.0.jar"
                            }]
                        }
                    })
                    .to_string(),
                );
            }
            if path == "/mr/version_files" {
                return (
                    200,
                    vec![],
                    json!({
                        sha.clone(): {
                            "id": "v1",
                            "project_id": "projalpha",
                            "version_number": "1.0.0",
                            "date_published": "2026-01-01T00:00:00Z",
                            "files": [{"hashes": {"sha512": sha.clone()}}]
                        }
                    })
                    .to_string(),
                );
            }
            (404, vec![], "{}".into())
        });

        let job = DownloadJob::test_with_loopback(tmp.path());
        let lookup = Lookup {
            db: &db,
            storage: &cas,
            client: Client::new(),
            mc: "1.21",
            channel: Channel::Release,
            mr_base: &format!("{base}/mr"),
            cf_base: &format!("{base}/cf"),
            retry_base: Duration::from_millis(5),
            retry_max: Duration::from_millis(20),
        };
        let res = tauri::async_runtime::block_on(check_with_lookup(
            &job,
            &db,
            &cas,
            &lookup,
            &p,
            &mods,
            Some(None),
        ))
        .unwrap();
        assert_eq!(attempts.load(Ordering::Acquire), 2);
        assert!(res.warnings.is_empty());
        assert!(res.failed_mod_hashes.is_empty());
        assert_eq!(res.updates.len(), 1);
        assert_eq!(res.updates[0].latest_version, "2.0.0");
    }

    #[test]
    fn curseforge_uses_batch_fast_path_and_falls_back_only_when_needed() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, "fabric");
        let jar_a = make_test_jar(tmp.path(), "uptodate", "1.0.0");
        let jar_b = make_test_jar(tmp.path(), "fastupdate", "1.0.0");
        let jar_c = make_test_jar(tmp.path(), "betaonly", "1.0.0");
        crate::core::sync_engine::import_jar_paths(
            &db,
            &cas,
            &[jar_a, jar_b, jar_c],
            Some(&p.id),
            |_| {},
        )
        .unwrap();
        let mods = db.get_preset_mods(&p.id).unwrap();
        let hashes: Vec<_> = mods
            .iter()
            .map(|m| {
                (
                    m.mod_info.mod_id.clone(),
                    cached_hashes(&db, &cas, &m.mod_hash, m.mod_info.file_size).unwrap(),
                )
            })
            .collect();
        let h_a = hashes
            .iter()
            .find(|(id, _)| id == "uptodate")
            .unwrap()
            .1
            .clone();
        let h_b = hashes
            .iter()
            .find(|(id, _)| id == "fastupdate")
            .unwrap()
            .1
            .clone();
        let h_c = hashes
            .iter()
            .find(|(id, _)| id == "betaonly")
            .unwrap()
            .1
            .clone();

        let per_mod_calls = std::sync::Arc::new(AtomicUsize::new(0));
        let per_mod_ref = std::sync::Arc::clone(&per_mod_calls);
        let new_sha1_b = "1".repeat(40);
        let new_sha1_c = "2".repeat(40);

        let base = spawn_mock_http(move |_method, path, _body| {
            if path == "/mr/version_files/update" {
                return (200, vec![], "{}".into());
            }
            if path == "/cf/fingerprints/432" {
                return (
                    200,
                    vec![],
                    json!({
                        "data": {
                            "exactMatches": [
                                {
                                    "id": 100,
                                    "file": {
                                        "id": 1001,
                                        "modId": 100,
                                        "displayName": "1.0.0",
                                        "fileName": "uptodate-1.0.0.jar",
                                        "fileDate": "2026-01-01T00:00:00Z",
                                        "fileLength": h_a.size,
                                        "fileFingerprint": h_a.curseforge_murmur2,
                                        "hashes": [{"algo": 1, "value": h_a.sha1.clone()}]
                                    },
                                    "latestFiles": []
                                },
                                {
                                    "id": 200,
                                    "file": {
                                        "id": 2001,
                                        "modId": 200,
                                        "displayName": "1.0.0",
                                        "fileName": "fastupdate-1.0.0.jar",
                                        "fileDate": "2026-01-01T00:00:00Z",
                                        "fileLength": h_b.size,
                                        "fileFingerprint": h_b.curseforge_murmur2,
                                        "hashes": [{"algo": 1, "value": h_b.sha1.clone()}]
                                    },
                                    "latestFiles": []
                                },
                                {
                                    "id": 300,
                                    "file": {
                                        "id": 3001,
                                        "modId": 300,
                                        "displayName": "1.0.0",
                                        "fileName": "betaonly-1.0.0.jar",
                                        "fileDate": "2026-01-01T00:00:00Z",
                                        "fileLength": h_c.size,
                                        "fileFingerprint": h_c.curseforge_murmur2,
                                        "hashes": [{"algo": 1, "value": h_c.sha1.clone()}]
                                    },
                                    "latestFiles": []
                                }
                            ]
                        }
                    })
                    .to_string(),
                );
            }
            if path == "/cf/mods" {
                return (
                    200,
                    vec![],
                    json!({
                        "data": [
                            {
                                "id": 100,
                                "latestFiles": [],
                                "latestFilesIndexes": [
                                    {"gameVersion": "1.21", "fileId": 1001, "releaseType": 1, "modLoader": 4}
                                ]
                            },
                            {
                                "id": 200,
                                "latestFiles": [],
                                "latestFilesIndexes": [
                                    {"gameVersion": "1.21", "fileId": 2002, "releaseType": 1, "modLoader": 4}
                                ]
                            },
                            {
                                "id": 300,
                                "latestFiles": [],
                                "latestFilesIndexes": [
                                    // Latest index is beta -> Release channel must fall back to /mods/300/files
                                    {"gameVersion": "1.21", "fileId": 3005, "releaseType": 2, "modLoader": 4}
                                ]
                            }
                        ]
                    })
                    .to_string(),
                );
            }
            if path == "/cf/mods/files" {
                return (
                    200,
                    vec![],
                    json!({
                        "data": [{
                            "id": 2002,
                            "modId": 200,
                            "isAvailable": true,
                            "releaseType": 1,
                            "displayName": "1.2.0",
                            "fileName": "fastupdate-1.2.0.jar",
                            "fileDate": "2026-02-01T00:00:00Z",
                            "fileLength": 2048,
                            "downloadUrl": "https://edge.forgecdn.net/files/2002/fastupdate-1.2.0.jar",
                            "gameVersions": ["Fabric", "1.21"],
                            "hashes": [{"algo": 1, "value": new_sha1_b.clone()}]
                        }]
                    })
                    .to_string(),
                );
            }
            if path.starts_with("/cf/mods/300/files") {
                per_mod_ref.fetch_add(1, Ordering::AcqRel);
                return (
                    200,
                    vec![],
                    json!({
                        "data": [{
                            "id": 3002,
                            "modId": 300,
                            "isAvailable": true,
                            "releaseType": 1,
                            "displayName": "1.1.0",
                            "fileName": "betaonly-1.1.0.jar",
                            "fileDate": "2026-02-01T00:00:00Z",
                            "fileLength": 3072,
                            "downloadUrl": "https://edge.forgecdn.net/files/3002/betaonly-1.1.0.jar",
                            "gameVersions": ["Fabric", "1.21"],
                            "hashes": [{"algo": 1, "value": new_sha1_c.clone()}]
                        }],
                        "pagination": {"totalCount": 1}
                    })
                    .to_string(),
                );
            }
            (404, vec![], "{}".into())
        });

        let job = DownloadJob::test_with_loopback(tmp.path());
        let lookup = Lookup {
            db: &db,
            storage: &cas,
            client: Client::new(),
            mc: "1.21",
            channel: Channel::Release,
            mr_base: &format!("{base}/mr"),
            cf_base: &format!("{base}/cf"),
            retry_base: Duration::from_millis(5),
            retry_max: Duration::from_millis(20),
        };
        let res = tauri::async_runtime::block_on(check_with_lookup(
            &job,
            &db,
            &cas,
            &lookup,
            &p,
            &mods,
            Some(Some(
                "$2a$10$testkeytestkeytestkeytestkeytestkeytestkeytestkey".into(),
            )),
        ))
        .unwrap();

        // Only mod 300 needed per-mod fallback; mods 100 and 200 resolved via batch fast-path!
        assert_eq!(per_mod_calls.load(Ordering::Acquire), 1);
        assert_eq!(res.checked_count, 3);
        assert!(res.warnings.is_empty());
        assert!(res.failed_mod_hashes.is_empty());
        assert_eq!(res.updates.len(), 2);
        let versions: HashSet<_> = res
            .updates
            .iter()
            .map(|u| (u.project_id.as_str(), u.latest_version.as_str()))
            .collect();
        assert!(versions.contains(&("200", "1.2.0")));
        assert!(versions.contains(&("300", "1.1.0")));
    }

    #[test]
    fn exhausted_failures_record_failed_mod_hashes_for_targeted_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let cas = CasStorage::new(tmp.path()).unwrap();
        let db = Database::open(&cas.db_path()).unwrap();
        let p = test_preset(&db, "fabric");
        let jar = make_test_jar(tmp.path(), "flaky", "1.0.0");
        crate::core::sync_engine::import_jar_paths(&db, &cas, &[jar], Some(&p.id), |_| {}).unwrap();
        let mods = db.get_preset_mods(&p.id).unwrap();

        let base = spawn_mock_http(|_method, _path, _body| {
            (503, vec![], json!({"error": "down"}).to_string())
        });

        let job = DownloadJob::test_with_loopback(tmp.path());
        let mut policy = job.scheduler.policy();
        policy.max_retries = 1;
        job.scheduler.update_policy(policy).unwrap();

        let lookup = Lookup {
            db: &db,
            storage: &cas,
            client: Client::new(),
            mc: "1.21",
            channel: Channel::Release,
            mr_base: &format!("{base}/mr"),
            cf_base: &format!("{base}/cf"),
            retry_base: Duration::from_millis(5),
            retry_max: Duration::from_millis(10),
        };
        let res = tauri::async_runtime::block_on(check_with_lookup(
            &job,
            &db,
            &cas,
            &lookup,
            &p,
            &mods,
            Some(None),
        ))
        .unwrap();
        assert_eq!(res.warnings.len(), 1);
        assert_eq!(res.failed_mod_hashes, vec![mods[0].mod_hash.clone()]);
        assert_eq!(res.skipped_mods.len(), 1);
    }

    #[test]
    fn cf_pagination_stops_when_page_is_older_than_installed() {
        let page = vec![
            json!({"fileDate": "2025-01-01T00:00:00Z"}),
            json!({"fileDate": "2024-06-01T00:00:00Z"}),
        ];
        assert!(cf_page_older_than_installed(&page, "2025-02-01T00:00:00Z"));
        assert!(!cf_page_older_than_installed(&page, "2024-12-01T00:00:00Z"));
        assert!(!cf_page_older_than_installed(&[], "2025-02-01T00:00:00Z"));
    }
}
