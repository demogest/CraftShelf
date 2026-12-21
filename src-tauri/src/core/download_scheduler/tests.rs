use super::*;
use futures_util::stream;
use reqwest::Url;
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::io::{BufRead, BufReader};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{atomic::AtomicUsize, Arc, Mutex};
use std::task::Context;
use std::thread;
use std::time::Instant;
use tempfile::tempdir;

#[derive(Clone)]
struct RecordedRequest {
    target: String,
    headers: HashMap<String, String>,
}

fn spawn_http_server<F>(
    max_requests: usize,
    handler: F,
) -> (
    String,
    Arc<Mutex<Vec<RecordedRequest>>>,
    thread::JoinHandle<()>,
)
where
    F: Fn(
            usize,
            &HashMap<String, String>,
        ) -> (u16, &'static str, Vec<(&'static str, String)>, Vec<u8>)
        + Send
        + Sync
        + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
    let addr = listener.local_addr().expect("local addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);
    let handler = Arc::new(handler);

    let handle = thread::spawn(move || {
        for idx in 0..max_requests {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
            let mut headers = HashMap::new();
            let mut line = String::new();
            // Request line
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let target = line.split_whitespace().nth(1).unwrap().to_owned();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                }
            }
            recorded_clone
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(RecordedRequest {
                    target,
                    headers: headers.clone(),
                });

            let (status, reason, resp_headers, body) = handler(idx, &headers);
            // A longer explicit length fault-injects an interrupted response.
            let mut head = format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\n");
            if !resp_headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("Content-Length"))
            {
                head.push_str(&format!("Content-Length: {}\r\n", body.len()));
            }
            for (k, v) in resp_headers {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            head.push_str("\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });

    (format!("http://{addr}/asset.bin"), recorded, handle)
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn sha512_hex(data: &[u8]) -> String {
    hex::encode(Sha512::digest(data))
}

#[test]
fn policy_defaults_normalization_and_validation() {
    let default = DownloadPolicy::default();
    assert_eq!(default.max_concurrency, 6);
    assert_eq!(default.speed_limit_kbps, None);
    assert_eq!(default.proxy_mode, ProxyMode::System);
    assert!(default.enable_resume);
    assert_eq!(default.max_retries, 3);
    assert!(default.validate().is_ok());

    let normalized = DownloadPolicy {
        max_concurrency: 99,
        speed_limit_kbps: Some(0),
        proxy_mode: ProxyMode::Direct,
        custom_proxy_url: Some("   ".to_owned()),
        enable_resume: false,
        max_retries: 2,
    }
    .normalized();
    assert_eq!(normalized.max_concurrency, 16);
    assert_eq!(normalized.speed_limit_kbps, None);
    assert_eq!(normalized.custom_proxy_url, None);
    assert_eq!(normalized.effective_speed_limit_bps(), None);

    let zero = DownloadPolicy {
        max_concurrency: 0,
        ..Default::default()
    };
    assert!(zero.validate().is_err());
    assert_eq!(zero.normalized().max_concurrency, 1);

    let capped = DownloadPolicy {
        speed_limit_kbps: Some(512),
        ..Default::default()
    };
    assert_eq!(capped.effective_speed_limit_bps(), Some(512 * 1024));
}

#[test]
fn custom_proxy_url_validation() {
    assert!(validate_proxy_url("http://127.0.0.1:7890").is_ok());
    assert!(validate_proxy_url("https://proxy.example.com:8443").is_ok());
    assert!(validate_proxy_url("http://user:pass@proxy.local:8080").is_ok());

    assert_eq!(
        validate_proxy_url("").unwrap_err().kind,
        DownloadErrorKind::ProxyError
    );
    assert_eq!(
        validate_proxy_url("   ").unwrap_err().kind,
        DownloadErrorKind::ProxyError
    );
    assert_eq!(
        validate_proxy_url("socks5://127.0.0.1:1080")
            .unwrap_err()
            .kind,
        DownloadErrorKind::ProxyError
    );
    assert_eq!(
        validate_proxy_url("ftp://proxy.local:21").unwrap_err().kind,
        DownloadErrorKind::ProxyError
    );
    assert_eq!(
        validate_proxy_url("http://127.0.0.1:7890?bad=1")
            .unwrap_err()
            .kind,
        DownloadErrorKind::ProxyError
    );
    assert_eq!(
        validate_proxy_url("http://127.0.0.1:7890#frag")
            .unwrap_err()
            .kind,
        DownloadErrorKind::ProxyError
    );
    assert_eq!(
        validate_proxy_url("http://127.0.0.1:7890\r\nEvil: 1")
            .unwrap_err()
            .kind,
        DownloadErrorKind::ProxyError
    );

    let bad_policy = DownloadPolicy {
        proxy_mode: ProxyMode::Custom,
        custom_proxy_url: Some("socks5://127.0.0.1:1080".to_owned()),
        ..Default::default()
    };
    assert_eq!(
        bad_policy.validate().unwrap_err().kind,
        DownloadErrorKind::ProxyError
    );
}

#[test]
fn env_proxy_selects_by_scheme_and_honors_bypasses() {
    let vars = HashMap::from([
        ("HTTPS_PROXY", "https://secure.proxy:8443"),
        ("HTTP_PROXY", "http://plain.proxy:8080"),
        ("ALL_PROXY", "http://fallback.proxy:3128"),
        ("NO_PROXY", ".corp.test, exact.test:443, 10.0.0.0/8"),
    ]);
    let env = EnvProxy::from_lookup(|key| vars.get(key).copied().map(String::from));
    let resolve = |scheme, host, port| {
        resolve_env_proxy_for_url(scheme, host, port, &env).map(|url| url.to_string())
    };
    assert_eq!(
        resolve("https", "notcorp.test", 443).as_deref(),
        Some("https://secure.proxy:8443/")
    );
    assert_eq!(
        resolve("http", "exact.test", 80).as_deref(),
        Some("http://plain.proxy:8080/")
    );
    for host in [
        "corp.test",
        "cdn.corp.test",
        "exact.test",
        "10.1.2.3",
        "localhost",
        "dev.localhost",
        "127.0.0.2",
        "[::1]",
    ] {
        assert_eq!(resolve("https", host, 443), None, "{host}");
    }
}

#[test]
fn env_proxy_handles_lowercase_fallback_and_unsupported_schemes() {
    let mut vars = HashMap::from([
        ("https_proxy", "http://secure.proxy:8443"),
        ("all_proxy", "http://fallback.proxy:3128"),
        ("no_proxy", "internal.test"),
    ]);
    let env = EnvProxy::from_lookup(|key| vars.get(key).copied().map(String::from));
    let resolve = |scheme, host, env: &EnvProxy| {
        resolve_env_proxy_for_url(scheme, host, 443, env).map(|url| url.to_string())
    };
    assert_eq!(
        resolve("https", "cdn.test", &env).as_deref(),
        Some("http://secure.proxy:8443/")
    );
    assert_eq!(
        resolve("http", "cdn.test", &env).as_deref(),
        Some("http://fallback.proxy:3128/")
    );
    assert_eq!(resolve("https", "internal.test", &env), None);
    vars.insert("no_proxy", "*");
    let bypass = EnvProxy::from_lookup(|key| vars.get(key).copied().map(String::from));
    assert_eq!(resolve("https", "cdn.test", &bypass), None);
    let socks = EnvProxy::from_lookup(|_| Some("socks5://localhost:1080".into()));
    assert_eq!(resolve("https", "cdn.test", &socks), None);
}

#[test]
fn error_classification_and_retryability() {
    assert!(DownloadErrorKind::NetworkTimeout.is_retryable());
    assert!(DownloadErrorKind::Http5xx.is_retryable());
    assert!(DownloadErrorKind::HashMismatch.is_retryable());
    assert!(!DownloadErrorKind::Http4xx.is_retryable());
    assert!(!DownloadErrorKind::DiskIo.is_retryable());
    assert!(!DownloadErrorKind::Cancelled.is_retryable());
    assert!(!DownloadErrorKind::ProxyError.is_retryable());

    assert!(!DownloadError::from_http_status(404, "not found").is_retryable());
    assert!(!DownloadError::from_http_status(403, "forbidden").is_retryable());
    assert!(DownloadError::from_http_status(408, "timeout").is_retryable());
    assert!(DownloadError::from_http_status(429, "rate limited").is_retryable());
    assert!(DownloadError::from_http_status(502, "bad gateway").is_retryable());
    assert_eq!(
        DownloadError::from_http_status(503, "unavailable").kind,
        DownloadErrorKind::Http5xx
    );

    assert_eq!(
        backoff_delay(0, Duration::from_millis(200), Duration::from_secs(1)),
        Duration::from_millis(200)
    );
    assert_eq!(
        backoff_delay(2, Duration::from_millis(200), Duration::from_secs(1)),
        Duration::from_millis(800)
    );
    assert_eq!(
        backoff_delay(10, Duration::from_millis(200), Duration::from_secs(1)),
        Duration::from_secs(1)
    );
}

#[test]
fn parse_content_range_validation() {
    assert_eq!(
        parse_content_range("bytes 10-99/100"),
        Some((10, 99, Some(100)))
    );
    assert_eq!(parse_content_range("bytes 0-0/*"), Some((0, 0, None)));
    assert_eq!(parse_content_range("bytes 50-10/100"), None);
    assert_eq!(parse_content_range("bytes 10-100/100"), None);
    assert_eq!(parse_content_range("items 0-10/20"), None);
    assert_eq!(parse_content_range("malformed"), None);
}

#[test]
fn scheduler_enforces_concurrency_cap_and_handles_drop() {
    let scheduler = Arc::new(DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 3,
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }));

    tauri::async_runtime::block_on(async {
        let futs = (0..12).map(|_| {
            let sched = Arc::clone(&scheduler);
            async move {
                let _permit = sched.acquire_permit().await;
                sleep_async(Duration::from_millis(30)).await;
            }
        });
        stream::iter(futs)
            .buffer_unordered(12)
            .collect::<Vec<_>>()
            .await;
    });

    assert_eq!(scheduler.active_count(), 0);
    assert!(
        scheduler.peak_active_count() <= 3,
        "peak active {} exceeded cap 3",
        scheduler.peak_active_count()
    );
    assert!(scheduler.peak_active_count() >= 2);

    // Verify dropped waiting future doesn't block subsequent acquirers.
    let tiny = DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 1,
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    });
    tauri::async_runtime::block_on(async {
        let held = tiny.acquire_permit().await;
        let mut waiter = Box::pin(tiny.acquire_permit());
        let waker = futures_util::task::noop_waker();
        let mut cx = Context::from_waker(&waker);
        assert!(waiter.as_mut().poll(&mut cx).is_pending());
        drop(waiter);
        drop(held);
        let next = tiny.acquire_permit().await;
        assert_eq!(tiny.active_count(), 1);
        drop(next);
        assert_eq!(tiny.active_count(), 0);
    });
}

#[test]
fn token_bucket_rate_limiter_math_and_async_throttling() {
    let unlimited = RateLimiter::new(None);
    assert_eq!(unlimited.reserve(1_000_000), Duration::ZERO);

    let limiter = RateLimiter::new(Some(64)); // 64 KiB/s -> capacity 64 KiB
    let t0 = Instant::now();
    // Full burst succeeds immediately.
    assert_eq!(limiter.reserve_at(64 * 1024, t0), Duration::ZERO);
    // Next 32 KiB requires 0.5 seconds.
    let wait = limiter.reserve_at(32 * 1024, t0);
    assert!(
        wait >= Duration::from_millis(480) && wait <= Duration::from_millis(520),
        "unexpected wait: {wait:?}"
    );
    // After 1 second refill, budget is replenished.
    assert_eq!(
        limiter.reserve_at(16 * 1024, t0 + Duration::from_secs(1)),
        Duration::ZERO
    );

    // Async acquire respects cancellation immediately.
    let cancel = AtomicBool::new(true);
    let res = tauri::async_runtime::block_on(limiter.acquire(1024, Some(&cancel)));
    assert_eq!(res.unwrap_err().kind, DownloadErrorKind::Cancelled);

    // Live limit update to unlimited clears waiting.
    limiter.set_limit_kbps(Some(0));
    assert_eq!(limiter.limit_bps(), None);
    assert_eq!(limiter.reserve(10_000_000), Duration::ZERO);

    // Wall-clock pacing check with tight burst.
    let paced = RateLimiter::new(Some(100)); // 100 KiB/s, burst 100 KiB
    let _ = paced.reserve(100 * 1024); // drain burst
    let start = Instant::now();
    tauri::async_runtime::block_on(paced.acquire(15 * 1024, None)).expect("paced acquire");
    assert!(
        start.elapsed() >= Duration::from_millis(100),
        "elapsed {:?} was too fast for 15 KiB @ 100 KiB/s",
        start.elapsed()
    );
}

#[test]
fn download_with_resume_supports_206_partial_content() {
    let payload: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
    let expected_sha256 = sha256_hex(&payload);
    let expected_sha512 = sha512_hex(&payload);
    let split = 1500usize;
    let payload_srv = payload.clone();

    let (url, recorded, handle) = spawn_http_server(1, move |_idx, headers| {
        let range = headers.get("range").cloned().unwrap_or_default();
        let offset: usize = range
            .strip_prefix("bytes=")
            .and_then(|r| r.strip_suffix('-'))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let slice = payload_srv[offset..].to_vec();
        let end = payload_srv.len() - 1;
        (
            206,
            "Partial Content",
            vec![
                (
                    "Content-Range",
                    format!("bytes {offset}-{end}/{}", payload_srv.len()),
                ),
                ("ETag", "\"etag-v1\"".to_owned()),
            ],
            slice,
        )
    });

    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("mod.jar");
    fs::write(part_path_for(&dest), &payload[..split]).expect("seed partial");
    write_part_meta(
        &meta_path_for(&dest),
        &PartMeta {
            url: url.clone(),
            etag: Some("\"etag-v1\"".to_owned()),
            last_modified: None,
            total_size: Some(payload.len() as u64),
        },
    );

    let policy = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    };
    let client = policy
        .build_client_with_options("CraftShelf-Test", true)
        .expect("client");
    let cancel = AtomicBool::new(false);
    let req = DownloadRequest {
        id: "mod-resume".to_owned(),
        url,
        dest_path: dest.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha512(expected_sha512.clone())),
        label: "测试模组".to_owned(),
        ..Default::default()
    };

    let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req, true, None, &cancel, None, true,
    ))
    .expect("resume download");
    handle.join().expect("server thread");

    let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        reqs[0].headers.get("range").map(String::as_str),
        Some("bytes=1500-")
    );
    assert_eq!(
        reqs[0].headers.get("if-range").map(String::as_str),
        Some("\"etag-v1\"")
    );

    assert_eq!(outcome.resumed_from, split as u64);
    assert!(!outcome.fell_back_to_full);
    assert_eq!(outcome.bytes_written, payload.len() as u64);
    assert_eq!(outcome.sha256, expected_sha256);
    assert_eq!(outcome.sha512, expected_sha512);
    assert_eq!(fs::read(&dest).expect("read dest"), payload);
    assert!(!part_path_for(&dest).exists());
    assert!(!meta_path_for(&dest).exists());
}

#[test]
fn download_with_resume_falls_back_on_200_ok() {
    let payload = b"full-replacement-body-after-etag-change".to_vec();
    let payload_srv = payload.clone();
    let (url, _recorded, handle) = spawn_http_server(1, move |_idx, _headers| {
        (
            200,
            "OK",
            vec![("ETag", "\"etag-v2\"".to_owned())],
            payload_srv.clone(),
        )
    });

    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("fallback.jar");
    fs::write(part_path_for(&dest), b"stale-prefix").expect("seed stale part");
    write_part_meta(
        &meta_path_for(&dest),
        &PartMeta {
            url: url.clone(),
            etag: Some("\"etag-v1\"".to_owned()),
            last_modified: None,
            total_size: Some(payload.len() as u64),
        },
    );

    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);
    let req = DownloadRequest {
        id: "mod-fallback".to_owned(),
        url,
        dest_path: dest.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "回退测试".to_owned(),
        ..Default::default()
    };

    let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req, true, None, &cancel, None, true,
    ))
    .expect("fallback download");
    handle.join().expect("server thread");

    assert_eq!(outcome.resumed_from, 0);
    assert!(outcome.fell_back_to_full);
    assert_eq!(fs::read(&dest).expect("read dest"), payload);
}

#[test]
fn download_with_resume_rejects_bad_206_content_range() {
    let (url, _recorded, handle) = spawn_http_server(1, move |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![("Content-Range", "bytes 0-9/100".to_owned())],
            b"0123456789".to_vec(),
        )
    });

    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("bad-range.jar");
    fs::write(part_path_for(&dest), b"abcdef").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest),
        &PartMeta {
            url: url.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(100),
        },
    );

    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);
    let req = DownloadRequest {
        id: "bad-range".to_owned(),
        url,
        dest_path: dest.clone(),
        expected_size: Some(100),
        expected_hash: None,
        label: "错误偏移".to_owned(),
        ..Default::default()
    };

    let err = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    handle.join().expect("server thread");

    assert_eq!(err.kind, DownloadErrorKind::HashMismatch);
    assert!(!dest.exists());
    assert!(!part_path_for(&dest).exists());
}

#[test]
fn download_with_resume_handles_416_stale_part_by_restarting_full() {
    let payload = b"fresh-after-416".to_vec();
    let payload_srv = payload.clone();
    let (url, recorded, handle) = spawn_http_server(2, move |idx, _headers| {
        if idx == 0 {
            (416, "Range Not Satisfiable", vec![], Vec::new())
        } else {
            (200, "OK", vec![], payload_srv.clone())
        }
    });

    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("recovered.jar");
    // Seed a partial smaller than expected_size with valid meta so Range is sent and triggers 416.
    fs::write(part_path_for(&dest), b"stale-part").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest),
        &PartMeta {
            url: url.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(payload.len() as u64),
        },
    );

    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);
    let req = DownloadRequest {
        id: "recover-416".to_owned(),
        url,
        dest_path: dest.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "416恢复".to_owned(),
        ..Default::default()
    };

    let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req, true, None, &cancel, None, true,
    ))
    .expect("416 recovery");
    handle.join().expect("server thread");

    let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[0].headers.get("range").map(String::as_str),
        Some("bytes=10-")
    );
    assert!(!reqs[1].headers.contains_key("range"));

    assert_eq!(outcome.resumed_from, 0);
    assert_eq!(fs::read(&dest).expect("read dest"), payload);
}

#[test]
fn download_with_resume_verifies_hash_and_size_strictly() {
    let payload = b"corrupt-payload".to_vec();
    let payload_srv = payload.clone();
    let (url, _recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
        (200, "OK", vec![], payload_srv.clone())
    });

    let dir = tempdir().expect("tempdir");
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);

    let dest_hash = dir.path().join("bad-hash.jar");
    let req_hash = DownloadRequest {
        id: "bad-hash".to_owned(),
        url: url.clone(),
        dest_path: dest_hash.clone(),
        expected_size: None,
        expected_hash: Some(ExpectedHash::Sha256("00".repeat(32))),
        label: "哈希错误".to_owned(),
        ..Default::default()
    };
    let err_hash = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req_hash, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    assert_eq!(err_hash.kind, DownloadErrorKind::HashMismatch);
    assert!(!dest_hash.exists());
    assert!(!part_path_for(&dest_hash).exists());

    let dest_size = dir.path().join("bad-size.jar");
    let req_size = DownloadRequest {
        id: "bad-size".to_owned(),
        url,
        dest_path: dest_size.clone(),
        expected_size: Some(999),
        expected_hash: None,
        label: "大小错误".to_owned(),
        ..Default::default()
    };
    let err_size = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req_size, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    handle.join().expect("server thread");
    assert_eq!(err_size.kind, DownloadErrorKind::HashMismatch);
    assert!(!dest_size.exists());
    assert!(!part_path_for(&dest_size).exists());
}

#[test]
fn failed_queue_dedup_selective_retry_and_scheduler_retry() {
    let payload = b"retry-ok".to_vec();
    let payload_srv = payload.clone();
    let (url, _recorded, handle) = spawn_http_server(1, move |_idx, _headers| {
        (200, "OK", vec![], payload_srv.clone())
    });

    let dir = tempdir().expect("tempdir");
    let sched = DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 2,
        proxy_mode: ProxyMode::Direct,
        max_retries: 0,
        ..Default::default()
    })
    .with_allow_http_loopback(true);
    let client = sched.build_client("CraftShelf-Test").expect("client");

    let retry_req = DownloadRequest {
        id: "r1".to_owned(),
        url,
        dest_path: dir.path().join("r1.jar"),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "可重试任务".to_owned(),
        ..Default::default()
    };
    let fatal_req = DownloadRequest {
        id: "f1".to_owned(),
        url: "https://example.invalid/missing.jar".to_owned(),
        dest_path: dir.path().join("f1.jar"),
        expected_size: None,
        expected_hash: None,
        label: "不可重试任务".to_owned(),
        ..Default::default()
    };

    {
        let fq = sched.failed_queue();
        let mut guard = fq.lock().unwrap_or_else(|e| e.into_inner());
        guard.record_failure(&retry_req, &DownloadError::network_timeout("t1"), 1);
        guard.record_failure(&retry_req, &DownloadError::from_http_status(503, "t2"), 2);
        guard.record_failure(
            &fatal_req,
            &DownloadError::from_http_status(404, "missing"),
            1,
        );
        assert_eq!(guard.len(), 2);
    }

    let cancel = AtomicBool::new(false);
    let results =
        tauri::async_runtime::block_on(sched.retry_failed_downloads(&client, false, &cancel));
    handle.join().expect("server thread");

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "r1");
    assert!(results[0].1.is_ok());

    let remaining = sched
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .list();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "f1");
}

#[test]
fn download_with_resume_preserves_part_on_cancel() {
    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("cancel.jar");
    let part = part_path_for(&dest);
    fs::write(&part, b"keep-me").expect("seed part");

    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client("CraftShelf-Test")
    .expect("client");
    let cancel = AtomicBool::new(true);
    let req = DownloadRequest {
        id: "cancel-test".to_owned(),
        url: "http://127.0.0.1:9/unused".to_owned(),
        dest_path: dest,
        expected_size: None,
        expected_hash: None,
        label: "取消测试".to_owned(),
        ..Default::default()
    };

    let err = tauri::async_runtime::block_on(download_with_resume(
        &client, &req, true, None, &cancel, None,
    ))
    .unwrap_err();
    assert_eq!(err.kind, DownloadErrorKind::Cancelled);
    assert!(part.exists());
}

#[test]
fn download_with_resume_cleans_stale_part_on_url_change_and_oversize() {
    let payload = b"clean-fresh-body".to_vec();
    let payload_srv = payload.clone();
    let (url, recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
        (200, "OK", vec![], payload_srv.clone())
    });

    let dir = tempdir().expect("tempdir");
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);

    // Case 1: `.part.meta` points to a different URL -> discard stale partial and do not send Range.
    let dest_url = dir.path().join("url-changed.jar");
    fs::write(part_path_for(&dest_url), b"old-url-bytes").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest_url),
        &PartMeta {
            url: "http://example.invalid/other.jar".to_owned(),
            etag: Some("\"old-etag\"".to_owned()),
            last_modified: None,
            total_size: Some(payload.len() as u64),
        },
    );
    let req_url = DownloadRequest {
        id: "url-change".to_owned(),
        url: url.clone(),
        dest_path: dest_url.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "URL变更测试".to_owned(),
        ..Default::default()
    };
    let outcome = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req_url, true, None, &cancel, None, true,
    ))
    .expect("fresh download after url change");
    assert_eq!(outcome.resumed_from, 0);
    assert!(!outcome.fell_back_to_full);
    assert_eq!(fs::read(&dest_url).expect("read dest"), payload);

    // Case 2: `.part` is larger than expected_size -> discard immediately without sending Range.
    let dest_over = dir.path().join("oversized.jar");
    fs::write(part_path_for(&dest_over), vec![b'x'; payload.len() + 64])
        .expect("seed oversize part");
    write_part_meta(
        &meta_path_for(&dest_over),
        &PartMeta {
            url: url.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(payload.len() as u64),
        },
    );
    let req_over = DownloadRequest {
        id: "oversize".to_owned(),
        url,
        dest_path: dest_over.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "超长缓存测试".to_owned(),
        ..Default::default()
    };
    let outcome_over = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req_over, true, None, &cancel, None, true,
    ))
    .expect("fresh download after oversize part");
    handle.join().expect("server thread");

    assert_eq!(outcome_over.resumed_from, 0);
    assert_eq!(fs::read(&dest_over).expect("read dest"), payload);

    let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(reqs.len(), 2);
    for req in reqs.iter() {
        assert!(!req.headers.contains_key("range"));
        assert_eq!(
            req.headers.get("accept-encoding").map(String::as_str),
            Some("identity")
        );
    }
}

#[test]
fn scheduler_retries_transient_503_and_records_exhaustion() {
    let payload = b"recovered-after-503".to_vec();
    let payload_srv = payload.clone();
    // Requests 0: 503, 1: 200 (success); 2..=3: 503 (exhaustion with max_retries=1)
    let (url, recorded, handle) = spawn_http_server(4, move |idx, _headers| {
        if idx == 0 || idx >= 2 {
            (503, "Service Unavailable", vec![], Vec::new())
        } else {
            (200, "OK", vec![], payload_srv.clone())
        }
    });

    let dir = tempdir().expect("tempdir");
    let sched = DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 2,
        proxy_mode: ProxyMode::Direct,
        max_retries: 1,
        ..Default::default()
    })
    .with_allow_http_loopback(true);
    let client = sched.build_client("CraftShelf-Test").expect("client");
    let cancel = AtomicBool::new(false);

    let ok_req = DownloadRequest {
        id: "retry-ok".to_owned(),
        url: url.clone(),
        dest_path: dir.path().join("retry-ok.jar"),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "瞬时故障恢复".to_owned(),
        ..Default::default()
    };
    let outcome =
        tauri::async_runtime::block_on(sched.download_task(&client, ok_req, &cancel, None))
            .expect("should recover on second attempt");
    assert_eq!(outcome.bytes_written, payload.len() as u64);
    assert!(sched
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());

    let fail_req = DownloadRequest {
        id: "retry-fail".to_owned(),
        url,
        dest_path: dir.path().join("retry-fail.jar"),
        expected_size: None,
        expected_hash: None,
        label: "重试耗尽".to_owned(),
        ..Default::default()
    };
    let err = tauri::async_runtime::block_on(sched.download_task(&client, fail_req, &cancel, None))
        .unwrap_err();
    handle.join().expect("server thread");

    assert_eq!(err.kind, DownloadErrorKind::Http5xx);
    assert_eq!(recorded.lock().unwrap_or_else(|e| e.into_inner()).len(), 4);
    let failed = sched
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .list();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].id, "retry-fail");
    assert_eq!(failed[0].attempts, 2);
    assert!(failed[0].retryable);
}

#[test]
fn scheduler_update_policy_raises_concurrency_for_queued_waiters() {
    let sched = DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 1,
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    });
    tauri::async_runtime::block_on(async {
        let p1 = sched.acquire_permit().await;
        let mut w2 = Box::pin(sched.acquire_permit());
        let mut w3 = Box::pin(sched.acquire_permit());
        let waker = futures_util::task::noop_waker();
        let mut cx = Context::from_waker(&waker);
        assert!(w2.as_mut().poll(&mut cx).is_pending());
        assert!(w3.as_mut().poll(&mut cx).is_pending());

        sched
            .update_policy(DownloadPolicy {
                max_concurrency: 3,
                proxy_mode: ProxyMode::Direct,
                ..Default::default()
            })
            .expect("update policy");

        let p2 = w2.await;
        let p3 = w3.await;
        assert_eq!(sched.active_count(), 3);
        drop((p1, p2, p3));
        assert_eq!(sched.active_count(), 0);
    });
}

#[test]
fn rate_limiter_disabling_interrupts_active_sleep() {
    let limiter = Arc::new(RateLimiter::new(Some(16))); // 16 KiB/s, burst 16 KiB
    let _ = limiter.reserve(16 * 1024); // drain burst
    let limiter_bg = Arc::clone(&limiter);
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        limiter_bg.set_limit_kbps(None);
    });

    let start = Instant::now();
    // Without disabling, 32 KiB @ 16 KiB/s would wait ~2 seconds.
    tauri::async_runtime::block_on(limiter.acquire(32 * 1024, None)).expect("acquire");
    trigger.join().expect("trigger thread");
    assert!(
        start.elapsed() < Duration::from_millis(700),
        "expected dynamic unlimited override to exit sleep early, took {:?}",
        start.elapsed()
    );
}

#[test]
fn sleep_cancellable_exits_promptly() {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        cancel_bg.store(true, Ordering::Relaxed);
    });
    let start = Instant::now();
    let err = tauri::async_runtime::block_on(sleep_cancellable(Duration::from_secs(5), &cancel))
        .unwrap_err();
    trigger.join().expect("trigger thread");
    assert_eq!(err.kind, DownloadErrorKind::Cancelled);
    assert!(start.elapsed() < Duration::from_millis(700));
}

#[test]
fn parse_content_range_rejects_non_strict_digits() {
    assert_eq!(parse_content_range("bytes +0-9/10"), None);
    assert_eq!(parse_content_range("bytes 0-+9/10"), None);
    assert_eq!(parse_content_range("bytes 0-9/+10"), None);
    assert_eq!(parse_content_range("bytes -1-9/10"), None);
    assert_eq!(parse_content_range("bytes 0-9/"), None);
}

#[test]
fn scheduler_serializes_concurrent_downloads_to_same_target() {
    let payload = b"serialized-target-payload".to_vec();
    let payload_srv = payload.clone();
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let in_flight_srv = Arc::clone(&in_flight);
    let max_in_flight_srv = Arc::clone(&max_in_flight);

    let (url, _recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
        let cur = in_flight_srv.fetch_add(1, Ordering::AcqRel) + 1;
        let mut prev = max_in_flight_srv.load(Ordering::Acquire);
        while cur > prev {
            match max_in_flight_srv.compare_exchange_weak(
                prev,
                cur,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => prev = actual,
            }
        }
        thread::sleep(Duration::from_millis(80));
        in_flight_srv.fetch_sub(1, Ordering::AcqRel);
        (200, "OK", vec![], payload_srv.clone())
    });

    let dir = tempdir().expect("tempdir");
    let dest_a = dir.path().join("shared.jar");
    let dest_b = dir.path().join("nested").join("..").join("shared.jar");
    fs::write(&dest_a, b"existing-old-content").expect("seed existing dest");

    let sched = Arc::new(
        DownloadScheduler::new(DownloadPolicy {
            max_concurrency: 4,
            proxy_mode: ProxyMode::Direct,
            max_retries: 0,
            ..Default::default()
        })
        .with_allow_http_loopback(true),
    );
    let client = Arc::new(sched.build_client("CraftShelf-Test").expect("client"));
    let cancel = Arc::new(AtomicBool::new(false));
    let expected_hash = ExpectedHash::Sha256(sha256_hex(&payload));

    let req_a = DownloadRequest {
        id: "dup-a".to_owned(),
        url: url.clone(),
        dest_path: dest_a.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(expected_hash.clone()),
        label: "重复A".to_owned(),
        ..Default::default()
    };
    let req_b = DownloadRequest {
        id: "dup-b".to_owned(),
        url,
        dest_path: dest_b,
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(expected_hash),
        label: "重复B".to_owned(),
        ..Default::default()
    };

    let results =
        tauri::async_runtime::block_on(async {
            let s1 = Arc::clone(&sched);
            let s2 = Arc::clone(&sched);
            let c1 = Arc::clone(&client);
            let c2 = Arc::clone(&client);
            let k1 = Arc::clone(&cancel);
            let k2 = Arc::clone(&cancel);
            let f1 = tauri::async_runtime::spawn(async move {
                s1.download_task(&c1, req_a, &k1, None).await
            });
            let f2 = tauri::async_runtime::spawn(async move {
                s2.download_task(&c2, req_b, &k2, None).await
            });
            (f1.await.expect("join a"), f2.await.expect("join b"))
        });
    handle.join().expect("server thread");

    assert!(results.0.is_ok());
    assert!(results.1.is_ok());
    assert_eq!(max_in_flight.load(Ordering::Acquire), 1);
    assert_eq!(fs::read(&dest_a).expect("read final"), payload);
    assert!(!part_path_for(&dest_a).exists());
    assert!(!meta_path_for(&dest_a).exists());
    assert!(with_inactive_target(&dest_a, || ()).is_some());
}

#[test]
fn finalize_part_file_preserves_existing_dest_when_part_missing() {
    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("existing.jar");
    let missing_part = part_path_for(&dest);
    let meta = meta_path_for(&dest);
    fs::write(&dest, b"keep-old-file").expect("seed dest");

    let err = finalize_part_file(&missing_part, &meta, &dest).unwrap_err();
    assert_eq!(err.kind, DownloadErrorKind::DiskIo);
    assert_eq!(fs::read(&dest).expect("old dest intact"), b"keep-old-file");
}

#[test]
fn download_with_resume_discards_part_when_meta_missing_or_corrupt() {
    let payload = b"fresh-payload-after-bad-meta".to_vec();
    let payload_srv = payload.clone();
    let (url, recorded, handle) = spawn_http_server(2, move |_idx, _headers| {
        (200, "OK", vec![], payload_srv.clone())
    });

    let dir = tempdir().expect("tempdir");
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);

    // Case 1: `.part` exists with no `.part.meta`.
    let dest_missing = dir.path().join("missing-meta.jar");
    fs::write(part_path_for(&dest_missing), b"untracked-bytes").expect("seed part");
    let req_missing = DownloadRequest {
        id: "missing-meta".to_owned(),
        url: url.clone(),
        dest_path: dest_missing.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "缺失元数据".to_owned(),
        ..Default::default()
    };
    let out1 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &req_missing,
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .expect("download missing meta");
    assert_eq!(out1.resumed_from, 0);
    assert!(!out1.fell_back_to_full);
    assert_eq!(fs::read(&dest_missing).expect("read"), payload);

    // Case 2: `.part` exists with corrupt JSON in `.part.meta`.
    let dest_corrupt = dir.path().join("corrupt-meta.jar");
    fs::write(part_path_for(&dest_corrupt), b"corrupt-bytes").expect("seed part");
    fs::write(meta_path_for(&dest_corrupt), b"{not-valid-json").expect("seed bad meta");
    let req_corrupt = DownloadRequest {
        id: "corrupt-meta".to_owned(),
        url,
        dest_path: dest_corrupt.clone(),
        expected_size: Some(payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "损坏元数据".to_owned(),
        ..Default::default()
    };
    let out2 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &req_corrupt,
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .expect("download corrupt meta");
    handle.join().expect("server thread");

    assert_eq!(out2.resumed_from, 0);
    assert!(!out2.fell_back_to_full);
    assert_eq!(fs::read(&dest_corrupt).expect("read"), payload);

    let reqs = recorded.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| !r.headers.contains_key("range")));
}

#[test]
fn download_with_resume_416_requires_expected_hash_to_commit() {
    let good_payload = b"verified-416-complete".to_vec();
    let good_srv = good_payload.clone();
    // 0: 416 (no hash -> must restart), 1: 200 (fresh),
    // 2: 416 (matching hash -> commits immediately),
    // 3: 416 (mismatched hash -> must restart), 4: 200 (fresh)
    let (url, recorded, handle) = spawn_http_server(5, move |idx, _headers| {
        if idx == 0 || idx == 2 || idx == 3 {
            (416, "Range Not Satisfiable", vec![], Vec::new())
        } else {
            (200, "OK", vec![], good_srv.clone())
        }
    });

    let dir = tempdir().expect("tempdir");
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);

    let seed_part = |dest: &Path, data: &[u8]| {
        fs::write(part_path_for(dest), data).expect("seed part");
        write_part_meta(
            &meta_path_for(dest),
            &PartMeta {
                url: url.clone(),
                etag: None,
                last_modified: None,
                total_size: Some(good_payload.len() as u64),
            },
        );
    };

    // Case A: no expected_hash -> must NOT commit `.part` on 416; must re-download full.
    let dest_no_hash = dir.path().join("416-no-hash.jar");
    seed_part(&dest_no_hash, &vec![b'X'; good_payload.len()]);
    let req_no_hash = DownloadRequest {
        id: "416-no-hash".to_owned(),
        url: url.clone(),
        dest_path: dest_no_hash.clone(),
        expected_size: Some(good_payload.len() as u64),
        expected_hash: None,
        label: "416无哈希".to_owned(),
        ..Default::default()
    };
    let out_a = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &req_no_hash,
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .expect("416 without hash restarts");
    assert_eq!(out_a.resumed_from, 0);
    assert_eq!(fs::read(&dest_no_hash).expect("read"), good_payload);

    // Case B: exact size + matching expected_hash -> commits immediately on 416.
    let dest_ok_hash = dir.path().join("416-ok-hash.jar");
    seed_part(&dest_ok_hash, &good_payload);
    let req_ok_hash = DownloadRequest {
        id: "416-ok-hash".to_owned(),
        url: url.clone(),
        dest_path: dest_ok_hash.clone(),
        expected_size: Some(good_payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&good_payload))),
        label: "416匹配哈希".to_owned(),
        ..Default::default()
    };
    let out_b = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &req_ok_hash,
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .expect("416 with valid hash commits");
    assert_eq!(out_b.resumed_from, good_payload.len() as u64);
    assert_eq!(fs::read(&dest_ok_hash).expect("read"), good_payload);

    // Case C: exact size + mismatched expected_hash -> must discard and restart.
    let dest_bad_hash = dir.path().join("416-bad-hash.jar");
    seed_part(&dest_bad_hash, &vec![b'Z'; good_payload.len()]);
    let req_bad_hash = DownloadRequest {
        id: "416-bad-hash".to_owned(),
        url,
        dest_path: dest_bad_hash.clone(),
        expected_size: Some(good_payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&good_payload))),
        label: "416错误哈希".to_owned(),
        ..Default::default()
    };
    let out_c = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &req_bad_hash,
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .expect("416 with bad hash restarts");
    handle.join().expect("server thread");
    assert_eq!(out_c.resumed_from, 0);
    assert_eq!(fs::read(&dest_bad_hash).expect("read"), good_payload);
    assert_eq!(recorded.lock().unwrap_or_else(|e| e.into_inner()).len(), 5);
}

#[test]
fn download_with_resume_rejects_unsolicited_206_incomplete_range_gzip_and_weak_etag() {
    let dir = tempdir().expect("tempdir");
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);

    // Case 1: unsolicited 206 when no Range header was sent.
    let (url_unsol, _rec1, h1) = spawn_http_server(1, |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![("Content-Range", "bytes 0-4/10".to_owned())],
            b"01234".to_vec(),
        )
    });
    let dest1 = dir.path().join("unsolicited-206.jar");
    let req1 = DownloadRequest {
        id: "unsol-206".to_owned(),
        url: url_unsol,
        dest_path: dest1.clone(),
        expected_size: Some(10),
        expected_hash: None,
        label: "未请求206".to_owned(),
        ..Default::default()
    };
    let err1 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req1, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    h1.join().expect("h1");
    assert_eq!(err1.kind, DownloadErrorKind::HashMismatch);
    assert!(!dest1.exists());
    assert!(!part_path_for(&dest1).exists());

    // Case 2: 206 range does not cover total (bytes 5-9/20).
    let (url_inc, _rec2, h2) = spawn_http_server(1, |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![("Content-Range", "bytes 5-9/20".to_owned())],
            b"56789".to_vec(),
        )
    });
    let dest2 = dir.path().join("incomplete-206.jar");
    fs::write(part_path_for(&dest2), b"01234").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest2),
        &PartMeta {
            url: url_inc.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(20),
        },
    );
    let req2 = DownloadRequest {
        id: "inc-206".to_owned(),
        url: url_inc,
        dest_path: dest2.clone(),
        expected_size: Some(20),
        expected_hash: None,
        label: "不完整206".to_owned(),
        ..Default::default()
    };
    let err2 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req2, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    h2.join().expect("h2");
    assert_eq!(err2.kind, DownloadErrorKind::HashMismatch);
    assert!(!part_path_for(&dest2).exists());

    // Case 3: server sends Content-Encoding: gzip -> `.gzip(false)` keeps header intact so we reject it.
    let (url_gz, _rec3, h3) = spawn_http_server(1, |_idx, _headers| {
        // Minimal valid gzip bytes of "abc"
        let gz = vec![
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x4b, 0x4c, 0x4a, 0x06,
            0x00, 0xc2, 0x41, 0x24, 0x35, 0x03, 0x00, 0x00, 0x00,
        ];
        (
            206,
            "Partial Content",
            vec![
                (
                    "Content-Range",
                    format!("bytes 5-{}/{}", 5 + gz.len() - 1, 5 + gz.len()),
                ),
                ("Content-Encoding", "gzip".to_owned()),
            ],
            gz,
        )
    });
    let dest3 = dir.path().join("gzip-206.jar");
    fs::write(part_path_for(&dest3), b"01234").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest3),
        &PartMeta {
            url: url_gz.clone(),
            etag: None,
            last_modified: None,
            total_size: None,
        },
    );
    let req3 = DownloadRequest {
        id: "gz-206".to_owned(),
        url: url_gz,
        dest_path: dest3.clone(),
        expected_size: None,
        expected_hash: None,
        label: "gzip206".to_owned(),
        ..Default::default()
    };
    let err3 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req3, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    h3.join().expect("h3");
    assert_eq!(err3.kind, DownloadErrorKind::HashMismatch);
    assert!(!part_path_for(&dest3).exists());

    // Case 4: weak ETag (`W/"..."`) must be ignored in both If-Range and outcome.
    let payload = b"0123456789".to_vec();
    let payload_srv = payload.clone();
    let (url_weak, rec4, h4) = spawn_http_server(1, move |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![
                ("Content-Range", "bytes 5-9/10".to_owned()),
                ("ETag", "W/\"weak-etag\"".to_owned()),
            ],
            payload_srv[5..].to_vec(),
        )
    });
    let dest4 = dir.path().join("weak-etag.jar");
    fs::write(part_path_for(&dest4), &payload[..5]).expect("seed part");
    write_part_meta(
        &meta_path_for(&dest4),
        &PartMeta {
            url: url_weak.clone(),
            etag: Some("W/\"weak-etag\"".to_owned()),
            last_modified: None,
            total_size: Some(10),
        },
    );
    let req4 = DownloadRequest {
        id: "weak-etag".to_owned(),
        url: url_weak,
        dest_path: dest4.clone(),
        expected_size: Some(10),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
        label: "弱ETag".to_owned(),
        ..Default::default()
    };
    let out4 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req4, true, None, &cancel, None, true,
    ))
    .expect("resume ignoring weak etag");
    h4.join().expect("h4");
    assert_eq!(out4.etag, None);
    assert!(!rec4.lock().unwrap_or_else(|e| e.into_inner())[0]
        .headers
        .contains_key("if-range"));
}

#[test]
fn url_validation_redirects_and_redaction() {
    let http_remote = Url::parse("http://example.com/mod.jar").expect("url");
    let http_loopback = Url::parse("http://127.0.0.1:8080/mod.jar").expect("url");
    let https_creds = Url::parse("https://alice:s3cr3t@example.com/mod.jar").expect("url");
    let loopback_creds = Url::parse("http://alice:s3cr3t@127.0.0.1:8080/mod.jar").expect("url");
    let https_ok = Url::parse("https://cdn.example.com/mod.jar").expect("url");

    assert!(validate_download_url(&https_ok, false).is_ok());
    assert!(validate_download_url(&http_remote, false).is_err());
    assert!(validate_download_url(&http_remote, true).is_err());
    assert!(validate_download_url(&http_loopback, false).is_err());
    assert!(validate_download_url(&http_loopback, true).is_ok());
    assert!(validate_download_url(&https_creds, false).is_err());
    assert!(validate_download_url(&https_creds, true).is_err());
    assert!(validate_download_url(&loopback_creds, true).is_err());

    // Redirect policy blocks non-loopback HTTP downgrade and embedded credentials.
    assert!(validate_redirect_url(&http_remote, std::slice::from_ref(&https_ok), false).is_err());
    assert!(validate_redirect_url(&http_remote, std::slice::from_ref(&https_ok), true).is_err());
    assert!(validate_redirect_url(&http_loopback, std::slice::from_ref(&https_ok), false).is_err());
    assert!(
        validate_redirect_url(&loopback_creds, std::slice::from_ref(&http_loopback), true).is_err()
    );

    // Live redirect hop rejection on local server.
    let (redir_url, _rec, h) = spawn_http_server(1, |_idx, _headers| {
        (
            302,
            "Found",
            vec![(
                "Location",
                "http://example.com/downgrade.jar?token=leak123".to_owned(),
            )],
            Vec::new(),
        )
    });
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let dir = tempdir().expect("tempdir");
    let req = DownloadRequest {
        id: "redir-block".to_owned(),
        url: redir_url,
        dest_path: dir.path().join("redir.jar"),
        expected_size: None,
        expected_hash: None,
        label: "重定向拦截".to_owned(),
        ..Default::default()
    };
    let err = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &req,
        true,
        None,
        &AtomicBool::new(false),
        None,
        true,
    ))
    .unwrap_err();
    h.join().expect("server");
    assert!(
        !err.message.contains("leak123"),
        "secret leaked: {}",
        err.message
    );
    assert_eq!(err.kind, DownloadErrorKind::Http4xx);
    assert!(!err.retryable);

    // Redaction in FailedDownloadRecord while retry still uses original URL.
    let secret_payload = b"signed-url-ok".to_vec();
    let secret_srv = secret_payload.clone();
    let (base_url, _rec2, h2) = spawn_http_server(1, move |_idx, _headers| {
        (200, "OK", vec![], secret_srv.clone())
    });
    let signed_url = format!("{base_url}?access_token=tok999&v=1&X-Amz-Signature=sig888");
    let sched = DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 1,
        proxy_mode: ProxyMode::Direct,
        max_retries: 0,
        ..Default::default()
    })
    .with_allow_http_loopback(true);
    let secret_req = DownloadRequest {
        id: "signed-1".to_owned(),
        url: signed_url.clone(),
        dest_path: dir.path().join("signed.jar"),
        expected_size: Some(secret_payload.len() as u64),
        expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&secret_payload))),
        label: "签名URL".to_owned(),
        ..Default::default()
    };
    let raw_err = DownloadError::network_timeout(format!(
        "error sending request for url ({}): timeout",
        "https://alice:pw123@cdn.example.com/a.jar?token=tok777&X-Amz-Signature=sig666"
    ));
    sched
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record_failure(&secret_req, &raw_err, 1);

    let records = sched
        .failed_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .list();
    assert_eq!(records.len(), 1);
    assert!(!records[0].url.contains("tok999"));
    assert!(!records[0].url.contains("sig888"));
    assert!(records[0].url.contains("<redacted>"));
    assert!(records[0].url.contains("v=1"));
    assert!(!records[0].error_message.contains("alice"));
    assert!(!records[0].error_message.contains("pw123"));
    assert!(!records[0].error_message.contains("tok777"));
    assert!(!records[0].error_message.contains("sig666"));

    let retries = tauri::async_runtime::block_on(sched.retry_failed_downloads(
        &client,
        false,
        &AtomicBool::new(false),
    ));
    h2.join().expect("server 2");
    assert_eq!(retries.len(), 1);
    assert!(retries[0].1.is_ok());
}

#[test]
fn rate_limiter_refunds_budget_on_cancel() {
    let limiter = Arc::new(RateLimiter::new(Some(10))); // 10 KiB/s, burst 16 KiB
    let _ = limiter.reserve(16 * 1024); // drain burst completely

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        cancel_bg.store(true, Ordering::Relaxed);
    });

    let err =
        tauri::async_runtime::block_on(limiter.acquire(32 * 1024, Some(&cancel))).unwrap_err();
    trigger.join().expect("trigger");
    assert_eq!(err.kind, DownloadErrorKind::Cancelled);

    // If the 32 KiB reservation were NOT refunded, this 1 KiB acquire would wait ~3.3s.
    let start = Instant::now();
    tauri::async_runtime::block_on(limiter.acquire(1024, None)).expect("subsequent acquire");
    assert!(
        start.elapsed() < Duration::from_millis(600),
        "expected refunded budget to avoid long stall, took {:?}",
        start.elapsed()
    );
}

#[test]
fn scheduler_update_policy_keeps_state_consistent_under_concurrency() {
    let sched = Arc::new(DownloadScheduler::new(DownloadPolicy {
        max_concurrency: 2,
        speed_limit_kbps: Some(64),
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }));

    let mut handles = Vec::new();
    for i in 0..8 {
        let s = Arc::clone(&sched);
        handles.push(thread::spawn(move || {
            for step in 0..50 {
                let (conc, kbps) = if (i + step) % 2 == 0 {
                    (2, Some(64))
                } else {
                    (5, Some(256))
                };
                s.update_policy(DownloadPolicy {
                    max_concurrency: conc,
                    speed_limit_kbps: kbps,
                    proxy_mode: ProxyMode::Direct,
                    ..Default::default()
                })
                .expect("update policy");
            }
        }));
    }
    for h in handles {
        h.join().expect("updater thread");
    }

    let policy = sched.policy();
    let sem_max = sched
        .semaphore
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .max_permits;
    assert_eq!(policy.max_concurrency, sem_max);
    assert_eq!(
        policy.effective_speed_limit_bps(),
        sched.rate_limiter().limit_bps()
    );
}

#[test]
fn duplicate_encoding_range_headers_weak_etag_downgrade_and_star_total() {
    let dir = tempdir().expect("tempdir");
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let cancel = AtomicBool::new(false);

    // Case 1: duplicate Content-Encoding headers (identity + gzip) must be rejected.
    let (url_dup_ce, _r1, h1) = spawn_http_server(1, |_idx, _headers| {
        (
            200,
            "OK",
            vec![
                ("Content-Encoding", "identity".to_owned()),
                ("Content-Encoding", "gzip".to_owned()),
            ],
            b"0123456789".to_vec(),
        )
    });
    let dest1 = dir.path().join("dup-ce.jar");
    let req1 = DownloadRequest {
        id: "dup-ce".to_owned(),
        url: url_dup_ce,
        dest_path: dest1.clone(),
        expected_size: Some(10),
        expected_hash: None,
        label: "重复CE".to_owned(),
        ..Default::default()
    };
    let err1 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req1, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    h1.join().expect("h1");
    assert_eq!(err1.kind, DownloadErrorKind::HashMismatch);
    assert!(!dest1.exists());

    // Case 2: duplicate Content-Range headers on 206 must be rejected.
    let (url_dup_cr, _r2, h2) = spawn_http_server(1, |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![
                ("Content-Range", "bytes 5-9/10".to_owned()),
                ("Content-Range", "bytes 0-4/10".to_owned()),
            ],
            b"56789".to_vec(),
        )
    });
    let dest2 = dir.path().join("dup-cr.jar");
    fs::write(part_path_for(&dest2), b"01234").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest2),
        &PartMeta {
            url: url_dup_cr.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(10),
        },
    );
    let req2 = DownloadRequest {
        id: "dup-cr".to_owned(),
        url: url_dup_cr,
        dest_path: dest2.clone(),
        expected_size: Some(10),
        expected_hash: None,
        label: "重复CR".to_owned(),
        ..Default::default()
    };
    let err2 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req2, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    h2.join().expect("h2");
    assert_eq!(err2.kind, DownloadErrorKind::HashMismatch);
    assert!(!part_path_for(&dest2).exists());

    // Case 3: strong saved ETag downgraded to weak ETag on 206 must be rejected.
    let (url_down, _r3, h3) = spawn_http_server(1, |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![
                ("Content-Range", "bytes 5-9/10".to_owned()),
                ("ETag", "W/\"v1\"".to_owned()),
            ],
            b"56789".to_vec(),
        )
    });
    let dest3 = dir.path().join("etag-downgrade.jar");
    fs::write(part_path_for(&dest3), b"01234").expect("seed part");
    write_part_meta(
        &meta_path_for(&dest3),
        &PartMeta {
            url: url_down.clone(),
            etag: Some("\"v1\"".to_owned()),
            last_modified: None,
            total_size: Some(10),
        },
    );
    let req3 = DownloadRequest {
        id: "etag-downgrade".to_owned(),
        url: url_down,
        dest_path: dest3.clone(),
        expected_size: Some(10),
        expected_hash: None,
        label: "ETag降级".to_owned(),
        ..Default::default()
    };
    let err3 = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client, &req3, true, None, &cancel, None, true,
    ))
    .unwrap_err();
    h3.join().expect("h3");
    assert_eq!(err3.kind, DownloadErrorKind::HashMismatch);
    assert!(!part_path_for(&dest3).exists());

    // Case 4: `Content-Range: bytes 5-9/*` without expected_size is rejected,
    // while matching expected_size succeeds.
    let (url_star, _r4, h4) = spawn_http_server(2, |_idx, _headers| {
        (
            206,
            "Partial Content",
            vec![("Content-Range", "bytes 5-9/*".to_owned())],
            b"56789".to_vec(),
        )
    });
    let dest4a = dir.path().join("star-no-exp.jar");
    fs::write(part_path_for(&dest4a), b"01234").expect("seed");
    write_part_meta(
        &meta_path_for(&dest4a),
        &PartMeta {
            url: url_star.clone(),
            etag: None,
            last_modified: None,
            total_size: None,
        },
    );
    let err4a = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &DownloadRequest {
            id: "star-no-exp".to_owned(),
            url: url_star.clone(),
            dest_path: dest4a.clone(),
            expected_size: None,
            expected_hash: None,
            label: "星号无预期大小".to_owned(),
            ..Default::default()
        },
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .unwrap_err();
    assert_eq!(err4a.kind, DownloadErrorKind::HashMismatch);
    assert!(!part_path_for(&dest4a).exists());

    let dest4b = dir.path().join("star-with-exp.jar");
    fs::write(part_path_for(&dest4b), b"01234").expect("seed");
    write_part_meta(
        &meta_path_for(&dest4b),
        &PartMeta {
            url: url_star.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(10),
        },
    );
    let out4b = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &DownloadRequest {
            id: "star-with-exp".to_owned(),
            url: url_star,
            dest_path: dest4b.clone(),
            expected_size: Some(10),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(b"0123456789"))),
            label: "星号有预期大小".to_owned(),
            ..Default::default()
        },
        true,
        None,
        &cancel,
        None,
        true,
    ))
    .expect("star range with expected_size");
    h4.join().expect("h4");
    assert_eq!(out4b.bytes_written, 10);
    assert_eq!(fs::read(&dest4b).expect("read"), b"0123456789");
}

#[test]
fn rate_limiter_refunds_on_drop_and_avoids_sibling_debt_inflation() {
    // Case 1: dropping an in-flight `acquire` future refunds reserved bytes immediately.
    let limiter = RateLimiter::new(Some(10)); // 10 KiB/s, burst 16 KiB
    let _ = limiter.reserve(16 * 1024); // drain burst
    tauri::async_runtime::block_on(async {
        let mut fut = Box::pin(limiter.acquire(32 * 1024, None));
        let waker = futures_util::task::noop_waker();
        let mut cx = Context::from_waker(&waker);
        assert!(fut.as_mut().poll(&mut cx).is_pending());
        drop(fut);
        // Without refund on drop, 1 KiB would wait ~3.3s.
        let start = Instant::now();
        limiter.acquire(1024, None).await.expect("after drop");
        assert!(
            start.elapsed() < Duration::from_millis(600),
            "expected drop refund to avoid stall, took {:?}",
            start.elapsed()
        );
    });

    // Case 2: a sibling refund must not lengthen an earlier waiter's deadline.
    let fair = Arc::new(RateLimiter::new(Some(10))); // 10 KiB/s, burst 16 KiB
    let _ = fair.reserve(16 * 1024);
    let fair_a = Arc::clone(&fair);
    let fair_c = Arc::clone(&fair);
    let wait_a = tauri::async_runtime::block_on(async {
        // Task A wants 3 KiB (~300ms wait).
        let a = tauri::async_runtime::spawn(async move {
            let start = Instant::now();
            fair_a.acquire(3 * 1024, None).await.expect("a");
            start.elapsed()
        });
        sleep_async(Duration::from_millis(30)).await;
        // Task B grabs 80 KiB debt (~8s).
        let _ = fair.reserve(80 * 1024);
        // Task C cancels and refunds 1 KiB, bumping refund_epoch.
        fair_c.refund(1024.0);
        a.await.expect("join a")
    });
    assert!(
        wait_a < Duration::from_millis(1200),
        "sibling refund inflated task A wait to {wait_a:?}"
    );
}

#[test]
fn redact_url_handles_malformed_fragments_and_cloud_keys_and_non_resume_cleanup() {
    let malformed = "https://alice:pw999@cdn.example.com/[bad?OSSAccessKeyId=AK123&sign=SIG456&v=1#access_token=TOK789";
    let redacted = redact_url(malformed);
    for secret in ["alice", "pw999", "AK123", "SIG456", "TOK789"] {
        assert!(!redacted.contains(secret), "leaked {secret} in {redacted}");
    }
    assert!(redacted.contains("v=1"));

    // Redirect loop error is non-retryable Http4xx.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loop");
    let addr = listener.local_addr().expect("addr");
    let loop_url = format!("http://{addr}/loop");
    let loop_url_srv = loop_url.clone();
    let stop_loop = Arc::new(AtomicBool::new(false));
    let stop_loop_srv = Arc::clone(&stop_loop);
    listener.set_nonblocking(true).expect("nonblocking");
    let loop_thread = thread::spawn(move || {
        for _ in 0..=MAX_REDIRECTS {
            loop {
                if stop_loop_srv.load(Ordering::Relaxed) {
                    return;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let resp = format!(
                                "HTTP/1.1 302 Found\r\nLocation: {loop_url_srv}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        let _ = stream.write_all(resp.as_bytes());
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => return,
                }
            }
        }
    });
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let dir = tempdir().expect("tempdir");
    let err = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &DownloadRequest {
            id: "redir-loop".to_owned(),
            url: loop_url,
            dest_path: dir.path().join("loop.jar"),
            expected_size: None,
            expected_hash: None,
            label: "重定向循环".to_owned(),
            ..Default::default()
        },
        true,
        None,
        &AtomicBool::new(false),
        None,
        true,
    ))
    .unwrap_err();
    stop_loop.store(true, Ordering::Relaxed);
    loop_thread.join().expect("loop thread");
    assert_eq!(err.kind, DownloadErrorKind::Http4xx);
    assert!(!err.retryable);

    // When enable_resume=false, mid-stream truncation cleans up `.part`.
    let trunc_listener = TcpListener::bind("127.0.0.1:0").expect("bind trunc");
    let trunc_addr = trunc_listener.local_addr().expect("addr");
    let trunc_thread = thread::spawn(move || {
        if let Ok((mut stream, _)) = trunc_listener.accept() {
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nshort",
            );
            let _ = stream.flush();
        }
    });
    let trunc_dest = dir.path().join("trunc-no-resume.jar");
    let trunc_err = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &DownloadRequest {
            id: "trunc".to_owned(),
            url: format!("http://{trunc_addr}/trunc.jar"),
            dest_path: trunc_dest.clone(),
            expected_size: Some(100),
            expected_hash: None,
            label: "截断清理".to_owned(),
            ..Default::default()
        },
        false,
        None,
        &AtomicBool::new(false),
        None,
        true,
    ))
    .unwrap_err();
    trunc_thread.join().expect("trunc thread");
    assert_eq!(trunc_err.kind, DownloadErrorKind::NetworkTimeout);
    assert!(!part_path_for(&trunc_dest).exists());
    assert!(!meta_path_for(&trunc_dest).exists());
}

#[test]
fn download_416_verified_commit_reports_progress() {
    let payload = b"already-complete-416".to_vec();
    let (url, _rec, h) = spawn_http_server(1, |_idx, _headers| {
        (416, "Range Not Satisfiable", vec![], Vec::new())
    });
    let dir = tempdir().expect("tempdir");
    let dest = dir.path().join("complete-416.jar");
    fs::write(part_path_for(&dest), &payload).expect("seed");
    write_part_meta(
        &meta_path_for(&dest),
        &PartMeta {
            url: url.clone(),
            etag: None,
            last_modified: None,
            total_size: Some(payload.len() as u64),
        },
    );
    let client = DownloadPolicy {
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    }
    .build_client_with_options("CraftShelf-Test", true)
    .expect("client");
    let reported = Arc::new(Mutex::new(Vec::<(u64, Option<u64>)>::new()));
    let reported_cb = Arc::clone(&reported);
    let cb = move |done: u64, total: Option<u64>| {
        reported_cb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((done, total));
    };
    let out = tauri::async_runtime::block_on(download_with_resume_with_options(
        &client,
        &DownloadRequest {
            id: "416-progress".to_owned(),
            url,
            dest_path: dest.clone(),
            expected_size: Some(payload.len() as u64),
            expected_hash: Some(ExpectedHash::Sha256(sha256_hex(&payload))),
            label: "416进度".to_owned(),
            ..Default::default()
        },
        true,
        None,
        &AtomicBool::new(false),
        Some(&cb),
        true,
    ))
    .expect("416 commit");
    h.join().expect("h");
    assert_eq!(out.bytes_written, payload.len() as u64);
    assert_eq!(
        *reported.lock().unwrap_or_else(|e| e.into_inner()),
        vec![(payload.len() as u64, Some(payload.len() as u64))]
    );
}

#[test]
fn sha1_rfc3174_streaming_vectors() {
    // RFC 3174 section 7, including the one-million-byte and repeated-block tests.
    for (message, repeats, expected) in [
        ("abc", 1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            1,
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
        ),
        ("a", 1_000_000, "34aa973cd4c4daa4f61eeb2bdbad27316534016f"),
        (
            "0123456701234567012345670123456701234567012345670123456701234567",
            10,
            "dea356a2cddd90c7a7ecedc5ebb563934f460452",
        ),
    ] {
        let mut hasher = Sha1Hasher::new();
        for _ in 0..repeats {
            hasher.update(message.as_bytes());
        }
        assert_eq!(hex::encode(hasher.finalize()), expected);
    }
}

#[test]
fn md5_rfc1321_streaming_vectors() {
    // Appendix A.5. Exercise splits on both sides of the block boundary.
    for (message, expected) in [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("a", "0cc175b9c0f1b6a831c399e269772661"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        (
            "abcdefghijklmnopqrstuvwxyz",
            "c3fcd3d76192e4007dfb496cca67e13b",
        ),
        (
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
            "d174ab98d277d9f5a5611c2c9f419d9f",
        ),
        (
            "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
            "57edf4a22be3c955ac49da2e2107b67a",
        ),
    ] {
        for split in 0..=message.len() {
            let mut hasher = Md5Hasher::default();
            hasher.update(&message.as_bytes()[..split]);
            hasher.update(&message.as_bytes()[split..]);
            assert_eq!(hex::encode(hasher.finalize()), expected);
        }
    }
}

fn local_scheduler(slots: usize, retries: u32) -> DownloadScheduler {
    DownloadScheduler::new(DownloadPolicy {
        max_concurrency: slots,
        max_retries: retries,
        proxy_mode: ProxyMode::Direct,
        ..Default::default()
    })
    .with_allow_http_loopback(true)
}

fn local_request(dir: &Path, id: &str, url: &str) -> DownloadRequest {
    DownloadRequest {
        id: id.into(),
        label: id.into(),
        url: url.into(),
        dest_path: dir.join(id),
        ..Default::default()
    }
}

#[test]
fn settings_round_trip_atomically_and_legacy_request_defaults() {
    let dir = tempdir().unwrap();
    let db = crate::db::Database::open(&dir.path().join("settings.db")).unwrap();
    assert_eq!(load_download_policy(&db), DownloadPolicy::default());
    let mut policy = DownloadPolicy {
        max_concurrency: 2,
        speed_limit_kbps: Some(57),
        max_retries: 0,
        enable_resume: false,
        proxy_mode: ProxyMode::Custom,
        custom_proxy_url: Some(" http://localhost:8080 ".into()),
    };
    assert_eq!(
        save_download_policy(&db, &policy).unwrap(),
        policy.normalized()
    );
    let saved = load_download_policy(&db);
    assert_eq!(saved, policy.normalized());
    policy.max_concurrency = 0;
    policy.max_retries = 99;
    assert!(save_download_policy(&db, &policy).is_err());
    assert_eq!(load_download_policy(&db), saved);
    let req:DownloadRequest=serde_json::from_str(r#"{"id":"test","url":"https://example.org/","destPath":"x","label":"a","expectedHash":{"algorithm":"sha256","value":"XX"}}"#).unwrap();
    assert!(!req.verify_zip && req.headers.is_empty() && req.mirror_urls.is_empty());
    assert!(req.expected_hash.unwrap().matches("xx", ""));
}

async fn eventually(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(3), "fixture timeout");
        sleep_async(Duration::from_millis(5)).await;
    }
}

#[test]
fn blocked_http_slot_and_destination_waiters_cancel_without_leaks() {
    let dir = tempdir().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let rx = Mutex::new(rx);
    let (url, seen, server) = spawn_http_server(1, move |_, _| {
        rx.lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        (200, "OK", vec![], b"done".to_vec())
    });
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    let run = AtomicBool::new(false);
    let stop = AtomicBool::new(false);
    let first = local_request(dir.path(), "active", &url);
    let mut duplicate = first.clone();
    duplicate.id = "duplicate".into();
    let waiting = local_request(dir.path(), "queued", &url);
    tauri::async_runtime::block_on(async {
        let active = sched.download(&client, first, &run);
        let check = async {
            eventually(|| !seen.lock().unwrap().is_empty()).await;
            let cancel = async {
                eventually(|| sched.waiting_count() == 1).await;
                stop.store(true, Ordering::Release);
                Instant::now()
            };
            let (a, b, start) = futures_util::future::join3(
                sched.download(&client, waiting, &stop),
                sched.download(&client, duplicate, &stop),
                cancel,
            )
            .await;
            assert!(start.elapsed() < Duration::from_millis(300));
            for result in [a, b] {
                assert_eq!(result.unwrap_err().kind, DownloadErrorKind::Cancelled);
            }
            assert_eq!(sched.waiting_count(), 0);
            assert_eq!(sched.active_count(), 1);
            tx.send(()).unwrap();
        };
        let (done, _) = futures_util::future::join(active, check).await;
        done.unwrap();
        assert_eq!(sched.active_count(), 0);
        drop(sched.acquire_permit().await);
    });
    server.join().unwrap();
}

#[test]
fn batch_backoff_yields_its_only_permit() {
    let dir = tempdir().unwrap();
    let (url, _, server) = spawn_http_server(3, |idx, _| match idx {
        0 => (503, "Unavailable", vec![], vec![]),
        1 => (200, "OK", vec![], b"second".to_vec()),
        _ => (200, "OK", vec![], b"first".to_vec()),
    });
    let sched = local_scheduler(1, 1);
    let client = sched.build_client("test").unwrap();
    let requests = ["first", "second"].map(|id| local_request(dir.path(), id, &url));
    let results = tauri::async_runtime::block_on(sched.download_batch(
        &client,
        requests.into(),
        &AtomicBool::new(false),
    ));
    assert_eq!(results[0].0, "second");
    assert_eq!(results[1].0, "first");
    for (id, res) in results {
        assert_eq!(fs::read(res.unwrap().dest_path).unwrap(), id.as_bytes());
    }
    server.join().unwrap();
}

#[test]
fn pause_holds_target_but_releases_slot_and_resumes() {
    let dir = tempdir().unwrap();
    let (url, _, server) = spawn_http_server(2, |_, _| (200, "OK", vec![], b"content".to_vec()));
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    let pause = AtomicBool::new(false);
    let cancel = AtomicBool::new(false);
    let first = local_request(dir.path(), "first", &url);
    let dest = first.dest_path.clone();
    let progress = |done, _| {
        if done > 0 {
            pause.store(true, Ordering::Release)
        }
    };
    tauri::async_runtime::block_on(async {
        let work =
            sched.download_with_pause(&client, first, &cancel, Some(&pause), Some(&progress));
        let other = async {
            eventually(|| pause.load(Ordering::Acquire) && sched.active_count() == 0).await;
            assert!(!dest.exists());
            assert!(with_inactive_target(&dest, || ()).is_none());
            assert_eq!(
                cleanup_expired_resume_artifacts(dir.path(), Duration::ZERO),
                0
            );
            let second = local_request(dir.path(), "second", &url);
            assert_eq!(
                sched
                    .download_bytes(&client, second, &cancel)
                    .await
                    .unwrap(),
                b"content"
            );
            pause.store(false, Ordering::Release);
        };
        let (result, _) = futures_util::future::join(work, other).await;
        assert_eq!(fs::read(result.unwrap().dest_path).unwrap(), b"content");
    });
    server.join().unwrap();
}

// Independent sockets allow the handlers to overlap, so serialization is
// measured at the HTTP boundary, not imposed by a single server accept loop.
fn concurrent_fixture(
    dir: &Path,
    same_dest: bool,
) -> (
    Vec<DownloadRequest>,
    Vec<thread::JoinHandle<()>>,
    Arc<AtomicUsize>,
) {
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut requests = vec![];
    let mut servers = vec![];
    for id in 0..4 {
        let current = active.clone();
        let high = peak.clone();
        let (url, _, server) = spawn_http_server(1, move |_, _| {
            high.fetch_max(current.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(60));
            current.fetch_sub(1, Ordering::SeqCst);
            (200, "OK", vec![], vec![id; 16 * 1024])
        });
        let mut req = local_request(dir, &id.to_string(), &url);
        req.expected_hash = Some(ExpectedHash::Sha256(sha256_hex(&vec![id; 16 * 1024])));
        if same_dest {
            req.dest_path = dir.join("shared");
        }
        requests.push(req);
        servers.push(server);
    }
    (requests, servers, peak)
}

#[test]
fn concurrent_http_downloads_share_cap_and_steady_state_bandwidth() {
    let dir = tempdir().unwrap();
    let (requests, servers, peak) = concurrent_fixture(dir.path(), false);
    let sched = local_scheduler(2, 0);
    sched
        .update_policy(DownloadPolicy {
            speed_limit_kbps: Some(64),
            ..sched.policy()
        })
        .unwrap();
    let client = sched.build_client("test").unwrap();
    // Empty initial bucket. The combined 64 KiB require one second at 64 KiB/s.
    sched.rate_limiter().reserve(64 * 1024);
    let start = Instant::now();
    let results = tauri::async_runtime::block_on(sched.download_batch(
        &client,
        requests,
        &AtomicBool::new(false),
    ));
    let elapsed = start.elapsed();
    assert!(results.iter().all(|(_, result)| result.is_ok()));
    assert!(
        elapsed >= Duration::from_millis(900) && elapsed < Duration::from_secs(4),
        "{elapsed:?}"
    );
    assert_eq!(peak.load(Ordering::Acquire), 2);
    assert_eq!(sched.peak_active_count(), 2);
    for server in servers {
        server.join().unwrap();
    }
}

#[test]
fn identical_destinations_are_exclusive_with_parallel_http_handlers() {
    let dir = tempdir().unwrap();
    let (requests, servers, peak) = concurrent_fixture(dir.path(), true);
    let sched = local_scheduler(4, 0);
    let client = sched.build_client("test").unwrap();
    let results = tauri::async_runtime::block_on(sched.download_batch(
        &client,
        requests,
        &AtomicBool::new(false),
    ));
    for (id, res) in results {
        assert_eq!(
            res.unwrap().sha256,
            sha256_hex(&vec![id.parse().unwrap(); 16 * 1024])
        );
    }
    assert_eq!(peak.load(Ordering::Acquire), 1);
    let dest = dir.path().join("shared");
    let body = fs::read(&dest).unwrap();
    assert_eq!(body, vec![body[0]; 16 * 1024]);
    assert!(!part_path_for(&dest).exists() && !meta_path_for(&dest).exists());
    for server in servers {
        server.join().unwrap();
    }
}

#[test]
fn disconnect_and_restart_resumes_with_exact_four_digests() {
    let dir = tempdir().unwrap();
    let store = ResumeStore::new(dir.path());
    let (url, seen, server) = spawn_http_server(2, |idx, _| {
        let etag = ("ETag", "\"v1\"".to_owned());
        if idx == 0 {
            (
                200,
                "OK",
                vec![etag, ("Content-Length", "3".into())],
                b"a".to_vec(),
            )
        } else {
            (
                206,
                "Partial Content",
                vec![etag, ("Content-Range", "bytes 1-2/3".into())],
                b"bc".to_vec(),
            )
        }
    });
    let mut request = local_request(dir.path(), "interrupted", &url);
    request.expected_size = Some(3);
    request.expected_hash = Some(ExpectedHash::Sha1(
        "A9993E364706816ABA3E25717850C26C9CD0D89D".into(),
    ));
    let cancel = AtomicBool::new(false);
    {
        let sched = local_scheduler(1, 0).with_resume_store(store.clone());
        let client = sched.build_client("test").unwrap();
        let err = tauri::async_runtime::block_on(sched.download(&client, request.clone(), &cancel))
            .unwrap_err();
        assert_eq!(err.kind, DownloadErrorKind::NetworkTimeout);
    }
    let restored = ResumeStore::new(dir.path()).list();
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].url, url);
    assert_eq!(fs::read(part_path_for(&request.dest_path)).unwrap(), b"a");
    let sched = local_scheduler(1, 0).with_resume_store(store.clone());
    let client = sched.build_client("test").unwrap();
    let outcome =
        tauri::async_runtime::block_on(sched.download(&client, request, &cancel)).unwrap();
    assert_eq!(outcome.resumed_from, 1);
    assert_eq!(outcome.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(outcome.md5, "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(outcome.sha256, sha256_hex(b"abc"));
    assert_eq!(outcome.sha512, sha512_hex(b"abc"));
    assert_eq!(fs::read(outcome.dest_path).unwrap(), b"abc");
    server.join().unwrap();
    let log = seen.lock().unwrap();
    assert_eq!(log[1].headers["range"], "bytes=1-");
    assert_eq!(log[1].headers["if-range"], "\"v1\"");
    assert!(!dir.path().join("download-resume.json").exists());
}

#[test]
fn weak_or_changed_etag_never_combines_different_versions() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    for weak in [true, false] {
        let (url, seen, server) = spawn_http_server(if weak { 1 } else { 2 }, move |idx, _| {
            let tag = ("ETag", "\"new\"".into());
            if !weak && idx == 0 {
                (
                    206,
                    "Partial Content",
                    vec![tag, ("Content-Range", "bytes 2-3/4".into())],
                    b"CD".to_vec(),
                )
            } else {
                (200, "OK", vec![tag], b"ABCD".to_vec())
            }
        });
        let req = local_request(dir.path(), "replace", &url);
        fs::write(part_path_for(&req.dest_path), b"xx").unwrap();
        write_part_meta(
            &meta_path_for(&req.dest_path),
            &PartMeta {
                url,
                etag: Some(if weak { "W/\"old\"" } else { "\"old\"" }.into()),
                last_modified: None,
                total_size: Some(4),
            },
        );
        let result =
            tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
                .unwrap();
        assert!(result.fell_back_to_full);
        assert_eq!(result.resumed_from, 0);
        assert_eq!(fs::read(result.dest_path).unwrap(), b"ABCD");
        server.join().unwrap();
        let log = seen.lock().unwrap();
        if !weak {
            assert_eq!(log[0].headers["if-range"], "\"old\"");
        }
        let last = &log.last().unwrap().headers;
        assert!(!last.contains_key("if-range") && !last.contains_key("range"));
    }
}

#[test]
fn invalid_hash_size_zip_and_416_never_replace_the_destination() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    let cancel = AtomicBool::new(false);
    let (url, _, server) = spawn_http_server(9, |idx, _| match idx {
        6 => (416, "Range Not Satisfiable", vec![], vec![]),
        8 => (
            200,
            "OK",
            vec![],
            [b"PK\x05\x06".as_slice(), &[0; 18]].concat(),
        ),
        _ => (200, "OK", vec![], b"abc".to_vec()),
    });
    let dest = dir.path().join("target");
    fs::write(&dest, b"original").unwrap();
    for (idx, hash) in [
        Some(ExpectedHash::Sha1("00".repeat(20))),
        Some(ExpectedHash::Md5("00".repeat(16))),
        Some(ExpectedHash::Sha256("00".repeat(32))),
        Some(ExpectedHash::Sha512("00".repeat(64))),
        None,
        None,
        Some(ExpectedHash::Md5("900150983cd24fb0d6963f7d28e17f72".into())),
    ]
    .into_iter()
    .enumerate()
    {
        let mut req = local_request(dir.path(), "target", &url);
        req.expected_hash = hash;
        req.expected_size = Some(if idx == 4 { 4 } else { 3 });
        req.verify_zip = idx >= 5;
        if idx == 6 {
            fs::write(part_path_for(&dest), b"abc").unwrap();
            write_part_meta(
                &meta_path_for(&dest),
                &PartMeta {
                    url: url.clone(),
                    etag: None,
                    last_modified: None,
                    total_size: Some(3),
                },
            );
        }
        let error =
            tauri::async_runtime::block_on(sched.download(&client, req, &cancel)).unwrap_err();
        assert_eq!(error.kind, DownloadErrorKind::HashMismatch);
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        assert!(!part_path_for(&dest).exists() && !meta_path_for(&dest).exists());
    }
    let mut valid = local_request(dir.path(), "target", &url);
    valid.verify_zip = true;
    let outcome = tauri::async_runtime::block_on(sched.download(&client, valid, &cancel)).unwrap();
    assert_eq!(outcome.bytes_written, 22);
    server.join().unwrap();
}

#[test]
fn batch_partial_failure_only_retries_selected_request_and_keeps_headers_private() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(2, 0);
    let client = sched.build_client("test").unwrap();
    let (ok, _, good) = spawn_http_server(1, |_, _| (200, "OK", vec![], b"ok".to_vec()));
    let (bad, seen, flaky) = spawn_http_server(3, |idx, _| {
        if idx == 2 {
            (200, "OK", vec![], b"abc".to_vec())
        } else {
            (503, "Unavailable", vec![], vec![])
        }
    });
    let mut retry = local_request(dir.path(), "retry", &bad);
    retry
        .headers
        .push(("x-api-key".into(), "private-value".into()));
    retry.expected_hash = Some(ExpectedHash::Md5("900150983cd24fb0d6963f7d28e17f72".into()));
    let cancel = AtomicBool::new(false);
    let requests = vec![
        local_request(dir.path(), "ok", &ok),
        retry,
        local_request(dir.path(), "leave", &bad),
    ];
    let results = tauri::async_runtime::block_on(sched.download_batch(&client, requests, &cancel));
    assert_eq!(results.iter().filter(|(_, r)| r.is_err()).count(), 2);
    let queue = sched.failed_queue();
    assert_eq!(queue.lock().unwrap().len(), 2);
    assert!(!format!("{:?}", queue.lock().unwrap()).contains("private-value"));
    tauri::async_runtime::block_on(sched.retry_failed_download(&client, "retry", &cancel)).unwrap();
    assert_eq!(fs::read(dir.path().join("retry")).unwrap(), b"abc");
    let remaining = queue.lock().unwrap().list();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "leave");
    good.join().unwrap();
    flaky.join().unwrap();
    assert_eq!(
        seen.lock().unwrap()[2].headers["x-api-key"],
        "private-value"
    );
}

#[test]
fn sensitive_resume_metadata_never_reaches_disk_and_expired_artifacts_are_pruned() {
    let dir = tempdir().unwrap();
    let store = ResumeStore::new(dir.path());
    let sched = local_scheduler(1, 0).with_resume_store(store.clone());
    let client = sched.build_client("test").unwrap();
    let (url, seen, server) = spawn_http_server(3, |_, _| {
        (
            200,
            "OK",
            vec![("Content-Length", "100".into()), ("ETag", "\"v1\"".into())],
            b"short".to_vec(),
        )
    });
    let cancel = AtomicBool::new(false);
    let manifest = dir.path().join("download-resume.json");
    for sensitive in [
        "https://user:pass@example.org/mod",
        "https://example.org/mod?%74oken=value",
        "https://example.org/mod?x-api-key=value",
        "https://example.org/mod?X-Amz-Signature=value",
        "https://example.org/mod?sig=value",
        "https://example.org/mod?password=value",
        "https://example.org/mod?secret=value",
        "https://example.org/mod?Auth=value",
        "https://example.org/mod?next=https%3A%2F%2Fuser%3Avalue%40example.org",
        "https://example.org/mod?next=https%3A%2F%2Fsite.org%3Ftoken%3Dvalue",
    ] {
        assert!(is_sensitive_url(sensitive));
        let request = local_request(dir.path(), "forbidden", sensitive);
        let meta = meta_path_for(&request.dest_path);
        write_part_meta(
            &meta,
            &PartMeta {
                url: request.url.clone(),
                etag: None,
                last_modified: None,
                total_size: None,
            },
        );
        store.track(&request);
        assert!(!meta.exists() && !manifest.exists());
    }
    let signed = local_request(dir.path(), "signed", &format!("{url}?token=private-value"));
    let mut auth = local_request(dir.path(), "auth", &url);
    auth.headers
        .push(("x-api-key".into(), "private-value".into()));
    assert!(!format!("{auth:?}").contains("private-value"));
    assert!(!serde_json::to_string(&auth)
        .unwrap()
        .contains("private-value"));
    for request in [signed, auth] {
        let dest = request.dest_path.clone();
        let check = |_, _| {
            assert!(!meta_path_for(&dest).exists());
            assert!(!manifest.exists());
        };
        let err = tauri::async_runtime::block_on(sched.download_task(
            &client,
            request,
            &cancel,
            Some(&check),
        ))
        .unwrap_err();
        assert_eq!(err.kind, DownloadErrorKind::NetworkTimeout);
        assert!(!err.message.contains("private-value"));
        assert!(!dest.exists() && !part_path_for(&dest).exists() && !manifest.exists());
    }
    let safe = local_request(dir.path(), "safe", &url);
    let dest = safe.dest_path.clone();
    tauri::async_runtime::block_on(sched.download(&client, safe, &cancel)).unwrap_err();
    server.join().unwrap();
    assert_eq!(
        seen.lock().unwrap()[1].headers["x-api-key"],
        "private-value"
    );
    assert_eq!(store.list().len(), 1);
    let json = fs::read_to_string(&manifest).unwrap();
    assert!(!json.contains("private-value") && !json.contains("x-api-key"));
    for path in [part_path_for(&dest), meta_path_for(&dest)] {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(
                std::time::SystemTime::now() - DEFAULT_RESUME_TTL - Duration::from_secs(5),
            )
            .unwrap();
    }
    fs::write(dir.path().join("fresh.part"), b"keep").unwrap();
    assert!(store.list().is_empty());
    assert!(!manifest.exists());
    assert_eq!(
        cleanup_expired_resume_artifacts(dir.path(), DEFAULT_RESUME_TTL),
        2
    );
    assert!(dir.path().join("fresh.part").exists());
}

#[test]
fn mirror_round_retries_primary_after_secondary_404() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 1);
    let client = sched.build_client("test").unwrap();
    let (url, seen, server) = spawn_http_server(3, |idx, _| match idx {
        0 => (503, "Unavailable", vec![], vec![]),
        1 => (404, "Not Found", vec![], vec![]),
        _ => (200, "OK", vec![], b"recovered".to_vec()),
    });
    let mut req = local_request(dir.path(), "retry", &url);
    req.headers.push(("x-api-key".into(), "private".into()));
    req.mirror_urls.push(format!("{url}/mirror"));
    let outcome =
        tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
            .unwrap();
    assert_eq!(fs::read(outcome.dest_path).unwrap(), b"recovered");
    let log = seen.lock().unwrap();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].target, "/asset.bin");
    assert_eq!(log[1].target, "/asset.bin/mirror");
    assert_eq!(log[2].target, "/asset.bin");
    assert_eq!(log[0].headers["x-api-key"], "private");
    assert!(!log[1].headers.contains_key("x-api-key"));
    assert_eq!(log[2].headers["x-api-key"], "private");
    server.join().unwrap();
}

#[test]
fn mirror_errors_include_both_hosts_and_preserve_last_status() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 1);
    let client = sched.build_client("test").unwrap();
    let (url, _, server) = spawn_http_server(3, |idx, _| match idx {
        1 => (404, "Not Found", vec![], vec![]),
        _ => (503, "Unavailable", vec![], vec![]),
    });
    let mut req = local_request(dir.path(), "asset", &format!("{url}?token=private"));
    req.mirror_urls.push(url.replace("127.0.0.1", "localhost"));
    let err = tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
        .unwrap_err();
    assert!(err.message.contains("127.0.0.1"), "{}", err.message);
    assert!(err.message.contains("localhost"));
    assert_eq!(err.message.matches("HTTP 503").count(), 1);
    assert_eq!(err.message.matches("HTTP 404").count(), 1);
    assert!(!err.message.contains("private"));
    assert_eq!(err.kind, DownloadErrorKind::Http5xx);
    assert_eq!(err.status_code, Some(503));
    assert!(err.retryable);
    assert_eq!(sched.failed_queue().lock().unwrap().list()[0].attempts, 3);
    server.join().unwrap();
}

#[test]
fn mirror_all_404_stops_after_one_attempt_per_unique_url() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 2);
    let client = sched.build_client("test").unwrap();
    let (url, seen, server) = spawn_http_server(2, |_, _| (404, "Not Found", vec![], vec![]));
    let mut req = local_request(dir.path(), "missing", &url);
    let mirror = format!("{url}/mirror");
    req.mirror_urls = vec![url, mirror.clone(), mirror];
    let err = tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
        .unwrap_err();
    assert_eq!(err.status_code, Some(404));
    assert!(!err.retryable);
    assert_eq!(sched.failed_queue().lock().unwrap().list()[0].attempts, 2);
    let log = seen.lock().unwrap();
    assert_eq!(log[0].target, "/asset.bin");
    assert_eq!(log[1].target, "/asset.bin/mirror");
    server.join().unwrap();
}

#[test]
fn mirror_fallback_never_forwards_origin_headers() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    let (url, origin, a) = spawn_http_server(1, |_, _| (503, "Unavailable", vec![], vec![]));
    let (mirror, other, b) = spawn_http_server(1, |_, _| (200, "OK", vec![], b"abc".to_vec()));
    let mut req = local_request(dir.path(), "mirror", &url);
    req.headers
        .push(("x-api-key".into(), "private-value".into()));
    req.mirror_urls.push(mirror);
    req.expected_hash = Some(ExpectedHash::Md5("900150983cd24fb0d6963f7d28e17f72".into()));
    let outcome =
        tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
            .unwrap();
    assert_eq!(fs::read(outcome.dest_path).unwrap(), b"abc");
    a.join().unwrap();
    b.join().unwrap();
    assert_eq!(
        origin.lock().unwrap()[0].headers["x-api-key"],
        "private-value"
    );
    assert!(!other.lock().unwrap()[0].headers.contains_key("x-api-key"));
}

#[test]
fn valid_206_without_identity_proof_restarts_instead_of_mixing_bytes() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    for saved_tag in [None, Some("\"old\"")] {
        let (url, seen, server) = spawn_http_server(2, move |idx, _| {
            if idx == 0 {
                let mut headers = vec![("Content-Range", "bytes 2-3/4".into())];
                if saved_tag.is_some() {
                    headers.push(("ETag", "W/\"new\"".into()));
                }
                (206, "Partial Content", headers, b"CD".to_vec())
            } else {
                (200, "OK", vec![], b"ABCD".to_vec())
            }
        });
        let req = local_request(dir.path(), "partial", &url);
        fs::write(part_path_for(&req.dest_path), b"xx").unwrap();
        write_part_meta(
            &meta_path_for(&req.dest_path),
            &PartMeta {
                url,
                etag: saved_tag.map(String::from),
                last_modified: None,
                total_size: Some(4),
            },
        );
        let result =
            tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
                .unwrap();
        assert_eq!(fs::read(result.dest_path).unwrap(), b"ABCD");
        assert!(result.fell_back_to_full);
        server.join().unwrap();
        let log = seen.lock().unwrap();
        assert_eq!(log[0].headers["range"], "bytes=2-");
        assert!(!log[1].headers.contains_key("range"));
    }
}

#[test]
fn api_key_redirect_cannot_reach_another_origin() {
    let dir = tempdir().unwrap();
    let sched = local_scheduler(1, 0);
    let client = sched.build_client("test").unwrap();
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let location = format!("http://{}/elsewhere", target.local_addr().unwrap());
    let (url, seen, server) = spawn_http_server(1, move |_, _| {
        (302, "Found", vec![("Location", location.clone())], vec![])
    });
    let mut req = local_request(dir.path(), "redirect", &url);
    req.headers
        .push(("X-Api-Key".into(), "private-value".into()));
    let err = tauri::async_runtime::block_on(sched.download(&client, req, &AtomicBool::new(false)))
        .unwrap_err();
    server.join().unwrap();
    assert_eq!(
        seen.lock().unwrap()[0].headers["x-api-key"],
        "private-value"
    );
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(err.kind, DownloadErrorKind::Http4xx);
    assert!(!err.message.contains("private-value"));
}

#[test]
fn commit_failure_never_moves_an_existing_directory() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("existing");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("keep"), b"original").unwrap();
    let part = part_path_for(&dest);
    fs::write(&part, b"verified").unwrap();
    let err = finalize_part_file(&part, &meta_path_for(&dest), &dest).unwrap_err();
    assert_eq!(err.kind, DownloadErrorKind::DiskIo);
    assert_eq!(fs::read(dest.join("keep")).unwrap(), b"original");
    assert_eq!(fs::read(part).unwrap(), b"verified");
}
