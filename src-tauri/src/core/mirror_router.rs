//! Mirror probes are advisory. Always keep the caller's fallback URLs.

use crate::core::app_config::HTTP_USER_AGENT;
use crate::core::download_scheduler::{DownloadPolicy, ProxyMode};
use crate::core::version_installer::with_download_proxy;
use futures_util::{lock::Mutex as AsyncMutex, stream, StreamExt};
use reqwest::{header::RANGE, Client, StatusCode, Url};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const PROBE_TTL: Duration = Duration::from_secs(300);
const HOST_COOLDOWN: Duration = Duration::from_secs(180);
const FAST_TIMEOUT: Duration = Duration::from_millis(3500);
const GROUP_TIMEOUT: Duration = Duration::from_secs(5);
const PREFERENCE_BONUS_MS: i128 = 80;
const SOFT_PENALTY_MS: i128 = 300;
const MAX_PROBES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MirrorGroup {
    JavaAdoptium,
    Minecraft,
    Maven,
}

#[derive(Debug, Clone)]
pub struct MirrorEndpoint {
    pub id: &'static str,
    pub label: &'static str,
    pub host: &'static str,
    pub base_url: &'static str,
    pub probe_url: &'static str,
    pub domestic: bool,
}

#[derive(Debug, Clone)]
pub struct MirrorProbeResult {
    pub id: String,
    pub label: String,
    pub host: String,
    pub base_url: String,
    pub domestic: bool,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub status_code: Option<u16>,
}

// Build both URLs from the same case-sensitive base path at compile time.
macro_rules! endpoint {
    ($id:literal, $label:literal, $host:literal, $base:literal, $probe:literal, $domestic:literal $(,)?) => {
        MirrorEndpoint {
            id: $id,
            label: $label,
            host: $host,
            base_url: concat!("https://", $host, $base),
            probe_url: concat!("https://", $host, $base, $probe),
            domestic: $domestic,
        }
    };
}

const JAVA: &[MirrorEndpoint] = &[
    endpoint!(
        "huawei",
        "华为云镜像",
        "mirrors.huaweicloud.com",
        "/Adoptium",
        "/21/jre/x64/windows/",
        true
    ),
    endpoint!(
        "tuna",
        "清华 TUNA 镜像",
        "mirrors.tuna.tsinghua.edu.cn",
        "/Adoptium",
        "/21/jre/x64/windows/",
        true
    ),
    endpoint!(
        "nju",
        "南京大学镜像",
        "mirrors.nju.edu.cn",
        "/adoptium",
        "/21/jre/x64/windows/",
        true
    ),
    endpoint!(
        "sdu",
        "山东大学镜像",
        "mirrors.sdu.edu.cn",
        "/Adoptium",
        "/21/jre/x64/windows/",
        true
    ),
    endpoint!(
        "lzu",
        "兰州大学镜像",
        "mirror.lzu.edu.cn",
        "/Adoptium",
        "/21/jre/x64/windows/",
        true
    ),
    endpoint!(
        "ustc",
        "中科大 USTC 镜像",
        "mirrors.ustc.edu.cn",
        "/adoptium/releases",
        "/temurin21-binaries/LatestRelease/",
        true
    ),
    endpoint!(
        "adoptium_api",
        "Adoptium 官方 API",
        "api.adoptium.net",
        "/v3",
        "/info/available_releases",
        false
    ),
    endpoint!(
        "github",
        "GitHub 官方",
        "github.com",
        "",
        "/adoptium",
        false
    ),
];

const MINECRAFT: &[MirrorEndpoint] = &[
    endpoint!(
        "bmclapi",
        "BMCLAPI 国内镜像",
        "bmclapi2.bangbang93.com",
        "",
        "/mc/game/version_manifest_v2.json",
        true
    ),
    endpoint!(
        "mojang",
        "Mojang 官方源",
        "piston-meta.mojang.com",
        "",
        "/mc/game/version_manifest_v2.json",
        false
    ),
];

const MAVEN: &[MirrorEndpoint] = &[
    endpoint!(
        "bmclapi_maven",
        "BMCLAPI Maven",
        "bmclapi2.bangbang93.com",
        "/maven",
        "/org/ow2/asm/asm/9.7/asm-9.7.jar",
        true
    ),
    endpoint!(
        "aliyun_maven",
        "阿里云 Maven",
        "maven.aliyun.com",
        "/repository/public",
        "/org/ow2/asm/asm/9.7/asm-9.7.jar",
        true
    ),
    endpoint!(
        "tencent_maven",
        "腾讯云 Maven",
        "mirrors.cloud.tencent.com",
        "/nexus/repository/maven-public",
        "/org/ow2/asm/asm/9.7/asm-9.7.jar",
        true
    ),
    endpoint!(
        "huawei_maven",
        "华为云 Maven",
        "repo.huaweicloud.com",
        "/repository/maven",
        "/org/ow2/asm/asm/9.7/asm-9.7.jar",
        true
    ),
    endpoint!(
        "maven_central",
        "Maven Central 官方",
        "repo1.maven.org",
        "/maven2",
        "/org/ow2/asm/asm/9.7/asm-9.7.jar",
        false
    ),
];

pub fn endpoints_for_group(group: MirrorGroup) -> &'static [MirrorEndpoint] {
    match group {
        MirrorGroup::JavaAdoptium => JAVA,
        MirrorGroup::Minecraft => MINECRAFT,
        MirrorGroup::Maven => MAVEN,
    }
}

fn proxy_signature(policy: &DownloadPolicy) -> u64 {
    // Avoid retaining proxy credentials in the cache.
    static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let custom = match policy.proxy_mode {
        ProxyMode::Custom => policy.custom_proxy_url.as_deref().map(str::trim),
        _ => None,
    };
    HASHER.hash_one((std::mem::discriminant(&policy.proxy_mode), custom))
}

struct Snapshot {
    taken: Instant,
    results: Vec<MirrorProbeResult>,
}

type GroupSlot = Arc<AsyncMutex<Option<Snapshot>>>;

#[derive(Default)]
struct Cache {
    groups: HashMap<(MirrorGroup, u64), GroupSlot>,
    hosts: HashMap<String, HostHealth>,
    last_sweep: Option<Instant>,
}

fn cache() -> MutexGuard<'static, Cache> {
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
    CACHE.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
pub fn clear_cache_for_tests() {
    *cache() = Cache::default();
}

fn group_slot(group: MirrorGroup, policy: &DownloadPolicy) -> GroupSlot {
    let key = (group, proxy_signature(policy));
    let mut state = cache();
    state.groups.retain(|_, slot| {
        Arc::strong_count(slot) > 1
            || slot.try_lock().is_none_or(|snapshot| {
                snapshot
                    .as_ref()
                    .is_some_and(|s| s.taken.elapsed() < PROBE_TTL)
            })
    });
    state.groups.entry(key).or_default().clone()
}

#[derive(Clone, Copy, Default)]
struct HostHealth {
    // Synchronous callers have no proxy argument, so use the latest observation.
    sample: Option<(Instant, bool, Option<u64>)>,
    last_download: Option<(Instant, u64)>,
    failure: Option<(Instant, u32)>,
}

impl HostHealth {
    fn failures(self, now: Instant) -> u32 {
        self.failure
            .filter(|(at, _)| now.duration_since(*at) < HOST_COOLDOWN)
            .map_or(0, |(_, count)| count)
    }

    fn sample(self, now: Instant) -> Option<(bool, Option<u64>)> {
        self.sample
            .filter(|(at, ..)| now.duration_since(*at) < PROBE_TTL)
            .map(|(_, reachable, latency)| (reachable, latency))
    }

    fn observe(&mut self, now: Instant, reachable: bool, latency: Option<u64>) {
        if reachable {
            self.failure = None;
        } else {
            self.fail(now);
        }
        self.sample = Some((now, reachable, latency));
    }

    fn fail(&mut self, now: Instant) {
        self.failure = Some((now, self.failures(now).saturating_add(1)));
    }

    fn rank(
        self,
        now: Instant,
        sample: Option<(bool, Option<u64>)>,
        domestic: Option<bool>,
        pref: &str,
    ) -> (u8, i128) {
        let failures = self.failures(now);
        if failures >= 2 || matches!(sample, Some((false, _))) || (sample.is_none() && failures > 0)
        {
            return (2, failures.into());
        }
        let Some((_, latency)) = sample else {
            return (1, 0);
        };
        let preferred = matches!(
            (pref, domestic),
            ("bmclapi", Some(true)) | ("official", Some(false))
        );
        let mut score = i128::from(latency.unwrap_or(u64::MAX));
        if preferred {
            score -= PREFERENCE_BONUS_MS;
        }
        if failures == 1 {
            score += SOFT_PENALTY_MS;
        }
        (0, score)
    }
}

fn host_key(value: &str) -> Option<String> {
    let value = value.trim();
    let url = if value.contains("://") {
        Url::parse(value)
    } else {
        Url::parse(&format!("https://{value}"))
    }
    .ok()?;
    Some(url.host_str()?.trim_end_matches('.').to_ascii_lowercase())
}

fn update_host(value: &str, update: impl FnOnce(&mut HostHealth, Instant)) {
    if let Some(host) = host_key(value) {
        let mut state = cache();
        let now = Instant::now();
        if state
            .last_sweep
            .is_none_or(|at| now.duration_since(at) >= PROBE_TTL)
        {
            state
                .hosts
                .retain(|_, h| h.sample(now).is_some() || h.failures(now) > 0);
            state.last_sweep = Some(now);
        }
        update(state.hosts.entry(host).or_default(), now);
    }
}

pub fn record_host_success(url_or_host: &str, latency_ms: Option<u64>) {
    update_host(url_or_host, |health, now| {
        if let Some(ms) = latency_ms {
            health.last_download = Some((now, ms));
        }
        let previous = health
            .sample(now)
            .and_then(|(ok, ms)| if ok { ms } else { None });
        health.observe(now, true, latency_ms.or(previous));
    });
}

pub fn record_host_failure(url_or_host: &str) {
    update_host(url_or_host, HostHealth::fail);
}

pub fn is_host_demoted(url_or_host: &str) -> bool {
    host_key(url_or_host).is_some_and(|host| {
        cache()
            .hosts
            .get(&host)
            .is_some_and(|health| health.failures(Instant::now()) >= 2)
    })
}

fn rank_urls_with_hosts(
    urls: Vec<String>,
    mirror_pref: &str,
    hosts: &HashMap<String, HostHealth>,
    now: Instant,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut entries: Vec<_> = urls
        .iter()
        .filter(|url| seen.insert(url.as_str()))
        .map(|url| {
            let host = host_key(url).unwrap_or_default();
            let health = hosts.get(&host).copied().unwrap_or_default();
            (host, url, health)
        })
        .collect();
    entries.sort_by_cached_key(|(host, _, health)| {
        let domestic = JAVA
            .iter()
            .chain(MINECRAFT)
            .chain(MAVEN)
            .find(|ep| ep.host == host.as_str())
            .map(|ep| ep.domestic);
        health.rank(now, health.sample(now), domestic, mirror_pref)
    });
    entries.into_iter().map(|(_, url, _)| url.clone()).collect()
}

/// Stable ranking. Unknown hosts have no preference bias, including third-party CDNs.
pub fn rank_urls(urls: Vec<String>, mirror_pref: &str) -> Vec<String> {
    let state = cache();
    rank_urls_with_hosts(urls, mirror_pref, &state.hosts, Instant::now())
}

#[derive(Default)]
struct Probe {
    status: Option<StatusCode>,
    latency_ms: Option<u64>,
}

impl Probe {
    fn reachable(&self) -> bool {
        self.status
            .is_some_and(|s| s.is_success() || s.is_redirection())
    }

    fn result(&self, endpoint: &MirrorEndpoint) -> MirrorProbeResult {
        MirrorProbeResult {
            id: endpoint.id.into(),
            label: endpoint.label.into(),
            host: endpoint.host.into(),
            base_url: endpoint.base_url.into(),
            domestic: endpoint.domestic,
            reachable: self.reachable(),
            latency_ms: self.latency_ms,
            status_code: self.status.map(|s| s.as_u16()),
        }
    }
}

async fn probe(client: &Client, url: &str, timeout: Duration) -> Probe {
    let start = Instant::now();
    // Only inspect headers, even when a server ignores the requested byte range.
    let mut status = client
        .head(url)
        .timeout(timeout)
        .send()
        .await
        .ok()
        .map(|r| r.status());
    if matches!(
        status,
        Some(StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED)
    ) {
        status = client
            .get(url)
            .header(RANGE, "bytes=0-0")
            .timeout(timeout)
            .send()
            .await
            .ok()
            .map(|r| r.status());
    }
    Probe {
        status,
        latency_ms: status.map(|_| start.elapsed().as_millis() as u64),
    }
}

/// Keep registry order for ties and cache the unranked measurements.
async fn probe_endpoints_with_client(
    client: &Client,
    endpoints: &[MirrorEndpoint],
) -> Vec<MirrorProbeResult> {
    stream::iter(endpoints.iter().cloned())
        .map(|ep| async move { probe(client, ep.probe_url, GROUP_TIMEOUT).await.result(&ep) })
        .buffered(MAX_PROBES)
        .collect()
        .await
}

fn rank_results(snapshot: &Snapshot, pref: &str) -> Vec<MirrorProbeResult> {
    let mut results = snapshot.results.clone();
    let state = cache();
    let now = Instant::now();
    results.sort_by_cached_key(|result| {
        let health = state.hosts.get(&result.host).copied().unwrap_or_default();
        // Only a newer actual download can supersede this proxy's measured latency.
        // A different group's probe cannot establish that this endpoint exists.
        let latency = health
            .last_download
            .filter(|(at, _)| *at >= snapshot.taken)
            .map(|(_, ms)| ms)
            .or(result.latency_ms);
        health.rank(
            now,
            Some((result.reachable, latency)),
            Some(result.domestic),
            pref,
        )
    });
    results
}

async fn probe_cached(
    slot: GroupSlot,
    endpoints: &[MirrorEndpoint],
    pref: &str,
    build_client: impl FnOnce() -> Option<Client>,
) -> Vec<MirrorProbeResult> {
    // Only serialize refreshes of this key. Cancellation releases the async lock.
    let mut cached = slot.lock().await;
    if let Some(snapshot) = cached.as_ref().filter(|s| s.taken.elapsed() < PROBE_TTL) {
        return rank_results(snapshot, pref);
    }
    let Some(client) = build_client() else {
        // A local configuration error says nothing about the remote hosts.
        return endpoints
            .iter()
            .map(|ep| Probe::default().result(ep))
            .collect();
    };
    let results = probe_endpoints_with_client(&client, endpoints).await;
    let taken = Instant::now();
    {
        let mut state = cache();
        for result in &results {
            state.hosts.entry(result.host.clone()).or_default().observe(
                taken,
                result.reachable,
                result.latency_ms,
            );
        }
    }
    rank_results(cached.insert(Snapshot { taken, results }), pref)
}

pub async fn probe_group(
    group: MirrorGroup,
    policy: &DownloadPolicy,
    mirror_pref: &str,
) -> Vec<MirrorProbeResult> {
    probe_cached(
        group_slot(group, policy),
        endpoints_for_group(group),
        mirror_pref,
        || {
            let builder = Client::builder()
                .user_agent(HTTP_USER_AGENT)
                .connect_timeout(FAST_TIMEOUT)
                .timeout(GROUP_TIMEOUT)
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none());
            with_download_proxy(builder, policy).ok()?.build().ok()
        },
    )
    .await
}

/// A missing file does not imply a down host. Keep exact URL probes local to this call.
pub async fn probe_urls_fastest(
    client: &Client,
    urls: &[String],
) -> Vec<(String, bool, Option<u64>)> {
    let mut results: Vec<_> = stream::iter(urls.iter().cloned())
        .map(|url| async move {
            let result = probe(client, &url, FAST_TIMEOUT).await;
            (url, result.reachable(), result.latency_ms)
        })
        .buffered(MAX_PROBES)
        .collect()
        .await;
    results.sort_by_key(|(_, reachable, latency)| (!reachable, latency.unwrap_or(u64::MAX)));
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;
    use tauri::async_runtime::block_on;

    fn client() -> Client {
        Client::builder().no_proxy().build().unwrap()
    }

    fn server(status: u16, delay_ms: u64) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let fallback = matches!(status, 405 | 501);
            for get in [false, true] {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(GROUP_TIMEOUT)).unwrap();
                let lines: Vec<_> = BufReader::new(&socket)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                    .collect();
                let code = if get {
                    assert!(lines[0].starts_with("GET /file "));
                    assert!(lines
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case("range: bytes=0-0")));
                    206
                } else {
                    assert!(lines[0].starts_with("HEAD /file "));
                    status
                };
                thread::sleep(Duration::from_millis(delay_ms));
                let body = if get { "x" } else { "" };
                write!(
                    socket,
                    "HTTP/1.1 {code} Test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                if !fallback {
                    break;
                }
            }
        });
        (url, handle)
    }

    fn endpoint(id: &'static str, url: String) -> MirrorEndpoint {
        let url = Box::leak(url.into_boxed_str());
        MirrorEndpoint {
            id,
            label: id,
            host: id,
            base_url: url,
            probe_url: url,
            domestic: false,
        }
    }

    #[test]
    fn group_ranks_by_reachability_then_latency_and_shares_refresh() {
        let (slow, a) = server(200, 200);
        let (missing, b) = server(404, 0);
        let (fast, c) = server(200, 0);
        let endpoints = [
            endpoint("slow.test", slow),
            endpoint("missing.test", missing),
            endpoint("fast.test", fast),
        ];
        let slot = GroupSlot::default();
        let (results, cached) = block_on(futures_util::future::join(
            probe_cached(slot.clone(), &endpoints, "", || Some(client())),
            probe_cached(slot.clone(), &endpoints, "", || panic!("duplicate refresh")),
        ));
        for handle in [a, b, c] {
            handle.join().unwrap();
        }
        for rows in [results, cached] {
            assert_eq!(rows[0].id, "fast.test");
            assert_eq!(rows[1].id, "slow.test");
            assert!(rows[0].reachable && rows[1].reachable);
            assert!(!rows[2].reachable);
            assert_eq!(rows[2].status_code, Some(404));
        }
        let urls = [
            "https://missing.test",
            "https://slow.test",
            "https://fast.test",
        ];
        assert_eq!(
            rank_urls(urls.map(String::from).to_vec(), ""),
            [urls[2], urls[1], urls[0]]
        );
        record_host_failure("fast.test");
        record_host_failure("fast.test");
        let reranked = block_on(probe_cached(slot.clone(), &endpoints, "", || {
            panic!("cache miss")
        }));
        assert_eq!(reranked[0].id, "slow.test");
        record_host_success("fast.test", Some(1500));
        let updated = block_on(probe_cached(slot, &endpoints, "", || panic!("cache miss")));
        assert_eq!(updated[0].id, "slow.test");
        assert_eq!(
            updated[1].latency_ms,
            reranked
                .iter()
                .find(|r| r.id == "fast.test")
                .unwrap()
                .latency_ms
        );
    }

    #[test]
    fn redirects_are_reachable_and_server_or_transport_errors_are_not() {
        let (redirect, a) = server(302, 0);
        let (error, b) = server(503, 0);
        let rows = block_on(probe_endpoints_with_client(
            &client(),
            &[
                endpoint("redirect.test", redirect),
                endpoint("error.test", error),
                endpoint("invalid.test", "http://[invalid".into()),
            ],
        ));
        a.join().unwrap();
        b.join().unwrap();
        assert!(rows[0].reachable);
        assert!(!rows[1].reachable && !rows[2].reachable);
        assert_eq!(rows[1].status_code, Some(503));
        assert_eq!((rows[2].status_code, rows[2].latency_ms), (None, None));
    }

    #[test]
    fn rejected_head_retries_one_byte_get() {
        for code in [405, 501] {
            let (url, handle) = server(code, 0);
            let rows = block_on(probe_endpoints_with_client(
                &client(),
                &[endpoint("range.test", url)],
            ));
            assert!(rows[0].reachable);
            assert_eq!(rows[0].status_code, Some(206));
            handle.join().unwrap();
        }
    }

    #[test]
    fn passive_failures_recover_and_preserve_all_distinct_fallbacks() {
        let a = "https://a.test/path";
        let b = "https://b.test/path";
        let unknown = "https://unknown.test/path";
        let rank = || rank_urls([unknown, a, b, a].map(String::from).to_vec(), "");
        assert_eq!(rank(), [unknown, a, b]);
        record_host_success(a, Some(10));
        record_host_success(b, Some(20));
        assert_eq!(rank(), [a, b, unknown]);
        record_host_failure("A.TEST");
        assert!(!is_host_demoted(a));
        assert_eq!(rank(), [b, a, unknown]);
        record_host_failure(a);
        assert!(is_host_demoted("a.test"));
        assert_eq!(rank(), [b, unknown, a]);
        record_host_success(a, Some(20));
        assert!(!is_host_demoted(a));
        assert_eq!(rank(), [a, b, unknown]);
    }

    #[test]
    fn preference_breaks_close_races_but_never_rescues_an_unreachable_host() {
        let domestic = MINECRAFT[0].base_url;
        let official = MINECRAFT[1].base_url;
        let domestic_host = host_key(domestic).unwrap();
        let official_host = host_key(official).unwrap();
        let now = Instant::now();
        let mut hosts: HashMap<String, HostHealth> = HashMap::new();
        let rank = |hosts: &HashMap<String, HostHealth>, pref| {
            rank_urls_with_hosts(vec![official.into(), domestic.into()], pref, hosts, now)
        };
        hosts
            .entry(domestic_host.clone())
            .or_default()
            .observe(now, true, Some(60));
        hosts
            .entry(official_host)
            .or_default()
            .observe(now, true, Some(20));
        assert_eq!(rank(&hosts, "bmclapi"), [domestic, official]);
        assert_eq!(rank(&hosts, "official"), [official, domestic]);
        hosts
            .entry(domestic_host.clone())
            .or_default()
            .observe(now, true, Some(101));
        assert_eq!(rank(&hosts, "bmclapi"), [official, domestic]);
        hosts
            .entry(domestic_host)
            .or_default()
            .observe(now, false, Some(1));
        assert_eq!(rank(&hosts, "bmclapi"), [official, domestic]);
    }

    #[test]
    fn fastest_exact_url_beats_404_and_slow_success() {
        let (slow, a) = server(200, 200);
        let (missing, b) = server(404, 0);
        let (fast, c) = server(200, 0);
        let urls = [missing, slow, fast];
        let results = block_on(probe_urls_fastest(&client(), &urls));
        for handle in [a, b, c] {
            handle.join().unwrap();
        }
        assert_eq!(results[0].0, urls[2]);
        assert_eq!(results[1].0, urls[1]);
        assert_eq!(results[2].0, urls[0]);
        assert!(results[0].1 && results[1].1 && !results[2].1);
        assert!(results[0].2 < results[1].2);
    }

    #[test]
    fn proxy_scoped_cache_reorders_raw_results_without_network() {
        let policy = DownloadPolicy {
            proxy_mode: ProxyMode::Custom,
            custom_proxy_url: Some("http://127.0.0.1:3128".into()),
            ..Default::default()
        };
        let group = MirrorGroup::JavaAdoptium;
        let slot = group_slot(group, &policy);
        let other = DownloadPolicy {
            custom_proxy_url: Some("http://127.0.0.1:3129".into()),
            ..policy.clone()
        };
        assert!(!Arc::ptr_eq(&slot, &group_slot(group, &other)));
        let ok = Probe {
            status: Some(StatusCode::OK),
            latency_ms: Some(35),
        };
        *block_on(slot.lock()) = Some(Snapshot {
            taken: Instant::now(),
            results: vec![ok.result(&JAVA[0]), ok.result(&JAVA[7])],
        });
        for (pref, first) in [("official", "github"), ("bmclapi", "huawei")] {
            let rows = block_on(probe_group(group, &policy, pref));
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].id, first);
        }
        block_on(slot.lock()).as_mut().unwrap().taken -= PROBE_TTL;
        let expired = block_on(probe_cached(slot, &[], "", || None));
        assert!(expired.is_empty());
    }

    #[test]
    fn cooldown_expires_before_probe_and_lower_failure_count_wins() {
        let now = Instant::now();
        let mut health = HostHealth::default();
        health.observe(now, true, Some(50));
        health.fail(now);
        health.fail(now);
        let rank = |h: HostHealth, at| h.rank(at, h.sample(at), None, "");
        let two = rank(health, now);
        assert_eq!(two.0, 2);
        health.fail(now);
        assert!(two < rank(health, now));
        assert_eq!(rank(health, now + HOST_COOLDOWN), (0, 50));
        assert_eq!(rank(health, now + PROBE_TTL).0, 1);
    }
}
