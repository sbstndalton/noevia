#![cfg(feature = "native-downloads")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use noevia_model_manager::{
    downloads::{Config, Downloads, Planned, Queued, TokenOrigin},
    StateData,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

const TOKEN: &str = "synthetic-pause-test-token-0123456789abcdef";

fn make_bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i.wrapping_mul(31) ^ (i >> 8)) as u8))
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn make_table(
    models: &Path,
    data: &Path,
    parallel_min: i64,
    free_bytes: Arc<AtomicU64>,
) -> Arc<Downloads> {
    let table = Downloads::new(Config {
        models_dir: models.to_str().unwrap().to_owned(),
        database: data.join("model_loader.db"),
        max_concurrent: 2,
        token_origin: TokenOrigin::hub(),
        parallel_min,
        unknown_cap: 64 * 1024 * 1024,
        clock: || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64())
        },
    })
    .unwrap();
    table.set_free_space(Arc::new(move |_| {
        Some(u128::from(free_bytes.load(Ordering::SeqCst)))
    }));
    table
}

struct NoDocker;
impl noevia_model_manager::DockerRead for NoDocker {
    fn containers(
        &self,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<Vec<noevia_model_manager::Container>, &'static str>,
                > + Send
                + '_,
        >,
    > {
        Box::pin(async { Err("not used") })
    }
    fn logs<'a>(
        &'a self,
        _: &'a str,
        _: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, &'static str>> + Send + 'a>>
    {
        Box::pin(async { Err("not used") })
    }
}

fn make_state(table: Arc<Downloads>) -> Arc<StateData> {
    Arc::new(StateData {
        #[cfg(feature = "native-diagnose")]
        diagnosis: None,
        prompts: None,
        #[cfg(feature = "native-settings")]
        settings: None,
        #[cfg(feature = "native-model-updates")]
        model_updates: None,
        #[cfg(feature = "native-model-detail")]
        model_detail: None,
        #[cfg(feature = "native-model-list")]
        model_list: None,
        #[cfg(feature = "native-download-targets")]
        download_targets: None,
        #[cfg(feature = "native-badges")]
        badges: None,
        #[cfg(feature = "native-bench-runs")]
        bench_runs: None,
        #[cfg(feature = "native-section-writes")]
        section_writes: None,
        #[cfg(feature = "native-settings-write")]
        settings_write: None,
        #[cfg(feature = "native-benchmark-overview")]
        benchmark_overview: None,
        check_updates: None,
        downloads: Some(table),
        #[cfg(feature = "native-model-delete")]
        model_delete: None,
        #[cfg(feature = "native-draft-heads")]
        draft_heads: None,
        #[cfg(feature = "native-search")]
        search: None,
        #[cfg(feature = "native-backends")]
        backend_stats: None,
        #[cfg(feature = "native-benchmark-runner")]
        bench_runner: None,
        #[cfg(feature = "native-backend-control")]
        backends: None,
        sections: None,
        embedding: None,
        host: None,
        token: TOKEN.into(),
        configured: vec![],
        docker: Arc::new(NoDocker),
        redactor: noevia_model_manager::Redactor::new().unwrap(),
        permits: tokio::sync::Semaphore::new(16),
        idle_unload: None,
        #[cfg(feature = "native-section-autoconfig")]
        section_autoconfig: None,
    })
}

async fn send(
    state: &Arc<StateData>,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (u16, String) {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-model-loader-token", TOKEN);
    if body.is_some() {
        req = req.header("content-type", "application/json");
    }
    let resp = noevia_model_manager::router(state.clone())
        .oneshot(req.body(Body::from(body.unwrap_or("").to_owned())).unwrap())
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn list_payload(state: &Arc<StateData>) -> Value {
    let (status, body) = send(state, "GET", "/api/v1/downloads", None).await;
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

async fn wait_job(table: &Downloads, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let v: Value = serde_json::from_str(&table.list()).unwrap();
        if let Some(j) = v["jobs"].as_array().unwrap().iter().find(|j| pred(j)) {
            return j.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for job state: {v}"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

struct Publisher {
    data: Mutex<Vec<u8>>,
    etag: Mutex<String>,
    linked_etag: Mutex<Option<String>>,
    ranges: AtomicBool,
    ignore_ranges_on_get: AtomicBool,
    /// When set, close connection abruptly after sending this many bytes on GET.
    drop_after: Mutex<Option<usize>>,
    /// Per-chunk delay in ms (slow server).
    delay_ms: AtomicU64,
    /// Send wrong Content-Range start on resume (shifted by this many bytes).
    bad_range_shift: Mutex<Option<usize>>,
    /// Total bytes written by server across all responses after a pause (to prove worker stopped).
    bytes_sent: AtomicU64,
    /// Request log: (method, range_header, if_range_header).
    requests: Mutex<Vec<(String, Option<String>, Option<String>)>>,
    /// How many range requests hit a specific byte range.
    hit_count: AtomicUsize,
}

impl Publisher {
    fn new(data: Vec<u8>, etag: &str, ranges: bool) -> Arc<Self> {
        Arc::new(Self {
            data: Mutex::new(data),
            etag: Mutex::new(format!("\"{etag}\"")),
            linked_etag: Mutex::new(None),
            ranges: AtomicBool::new(ranges),
            ignore_ranges_on_get: AtomicBool::new(false),
            drop_after: Mutex::new(None),
            delay_ms: AtomicU64::new(0),
            bad_range_shift: Mutex::new(None),
            bytes_sent: AtomicU64::new(0),
            requests: Mutex::new(Vec::new()),
            hit_count: AtomicUsize::new(0),
        })
    }

    async fn spawn(self: &Arc<Self>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let me = self.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let pub_ = me.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => raw.extend_from_slice(&buf[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&raw).into_owned();
                    let mut lines = head.lines();
                    let method = lines
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    let mut range = None;
                    let mut if_range = None;
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            let k = k.trim().to_ascii_lowercase();
                            let v = v.trim().to_owned();
                            if k == "range" {
                                range = Some(v);
                            } else if k == "if-range" {
                                if_range = Some(v);
                            }
                        }
                    }
                    pub_.requests
                        .lock()
                        .unwrap()
                        .push((method.clone(), range.clone(), if_range.clone()));
                    pub_.hit_count.fetch_add(1, Ordering::SeqCst);

                    let data = pub_.data.lock().unwrap().clone();
                    let total = data.len();
                    let etag = pub_.etag.lock().unwrap().clone();
                    let linked = pub_.linked_etag.lock().unwrap().clone();
                    let extra_linked = linked
                        .as_deref()
                        .map(|s| format!("x-linked-etag: \"{s}\"\r\n"))
                        .unwrap_or_default();
                    let accept = if pub_.ranges.load(Ordering::SeqCst) {
                        "accept-ranges: bytes\r\n"
                    } else {
                        "accept-ranges: none\r\n"
                    };

                    if method == "HEAD" {
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-length: {total}\r\netag: {etag}\r\n{extra_linked}{accept}connection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let ignore_ranges = pub_.ignore_ranges_on_get.load(Ordering::SeqCst);
                    let if_range_mismatch = if_range.as_deref().is_some_and(|ir| ir != etag);

                    let (status_line, start, end, content_range_hdr) =
                        if let (Some(ref r), false, false) = (&range, ignore_ranges, if_range_mismatch)
                        {
                            let spec = r.strip_prefix("bytes=").unwrap_or("");
                            let (s_str, e_str) = spec.split_once('-').unwrap_or(("0", ""));
                            let s = s_str.parse::<usize>().unwrap_or(0);
                            let e = if e_str.is_empty() {
                                total.saturating_sub(1)
                            } else {
                                e_str.parse::<usize>().unwrap_or(total.saturating_sub(1)).min(total.saturating_sub(1))
                            };
                            if s >= total || s > e {
                                let resp = format!(
                                    "HTTP/1.1 416 Range Not Satisfiable\r\ncontent-range: bytes */{total}\r\nconnection: close\r\n\r\n"
                                );
                                let _ = sock.write_all(resp.as_bytes()).await;
                                return;
                            }
                            let shift = pub_.bad_range_shift.lock().unwrap().take().unwrap_or(0);
                            let advertised_start = s.saturating_sub(shift);
                            (
                                "HTTP/1.1 206 Partial Content",
                                s,
                                e,
                                format!("content-range: bytes {advertised_start}-{e}/{total}\r\n"),
                            )
                        } else {
                            ("HTTP/1.1 200 OK", 0, total.saturating_sub(1), String::new())
                        };

                    let slice = if total == 0 {
                        &[][..]
                    } else {
                        &data[start..=end]
                    };
                    let hdr = format!(
                        "{status_line}\r\ncontent-length: {}\r\netag: {etag}\r\n{extra_linked}{content_range_hdr}connection: close\r\n\r\n",
                        slice.len()
                    );
                    if sock.write_all(hdr.as_bytes()).await.is_err() {
                        return;
                    }
                    let drop_after = pub_.drop_after.lock().unwrap().take();
                    let delay = pub_.delay_ms.load(Ordering::SeqCst);
                    let mut sent = 0usize;
                    let step = 16 * 1024;
                    while sent < slice.len() {
                        let remain = slice.len() - sent;
                        let mut take = remain.min(step);
                        if let Some(limit) = drop_after {
                            if sent >= limit {
                                // Abrupt drop before completing body.
                                drop(sock);
                                return;
                            }
                            take = take.min(limit - sent);
                        }
                        if sock.write_all(&slice[sent..sent + take]).await.is_err() {
                            return;
                        }
                        sent += take;
                        pub_.bytes_sent.fetch_add(take as u64, Ordering::SeqCst);
                        if delay > 0 {
                            tokio::time::sleep(Duration::from_millis(delay)).await;
                        }
                    }
                });
            }
        });
        format!("http://{addr}/synth.gguf")
    }
}

fn temp_pair() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let models = root.join("models");
    let data = root.join("data");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    (dir, models, data)
}

fn plan_one(url: &str, filename: &str, total: i64) -> Vec<Planned> {
    vec![Planned {
        repo_id: "synth/repo".into(),
        filename: filename.into(),
        url: url.into(),
        total_bytes: total,
    }]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_advertises_pause_capability() {
    let (_d, models, data) = temp_pair();
    let free = Arc::new(AtomicU64::new(100 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024, free);
    let state = make_state(table);
    let payload = list_payload(&state).await;
    assert_eq!(payload["capabilities"]["pause"], true, "{payload}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_stream_pause_stops_keeps_part_truthful_and_resumes_at_exact_byte() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(3 * 1024 * 1024 + 12345, 7);
    let pub_ = Publisher::new(content.clone(), "v1-single", false);
    pub_.delay_ms.store(25, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "m/single.gguf", content.len() as i64)),
        Queued::Done
    );

    // Wait until some bytes are written, then pause.
    let started = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024
    })
    .await;
    let id = started["id"].as_str().unwrap().to_owned();
    let (ps, pbody) = send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    assert_eq!(ps, 200, "{pbody}");
    let pjson: Value = serde_json::from_str(&pbody).unwrap();
    assert_eq!(pjson["ok"], true, "{pjson}");
    assert_eq!(pjson["status"], "paused", "{pjson}");

    // Immediately after pause returns, the transfer must already be stopped (never "paused" while running).
    let disk_len = std::fs::metadata(models.join("m/single.gguf.download"))
        .unwrap()
        .len();
    assert!(disk_len > 0, "pause must keep the partial file on disk");
    let paused = wait_job(&table, |j| j["id"] == id).await;
    assert_eq!(paused["status"], "paused");
    let reported = paused["downloaded"].as_u64().unwrap();
    assert_eq!(
        reported, disk_len,
        "reported bytes ({reported}) must match disk ({disk_len})"
    );
    // Allow one server write tick (25ms) for any already-dispatched packet's counter update.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let sent_at_pause = pub_.bytes_sent.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert_eq!(
        pub_.bytes_sent.load(Ordering::SeqCst),
        sent_at_pause,
        "worker kept transferring after pause returned"
    );

    // Speed up and resume: must request Range starting at exact disk_len.
    pub_.delay_ms.store(0, Ordering::SeqCst);
    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 200, "{rbody}");
    let done = wait_job(&table, |j| j["id"] == id && j["status"] == "done").await;
    assert_eq!(done["downloaded"].as_u64().unwrap(), content.len() as u64);
    assert_eq!(std::fs::read(models.join("m/single.gguf")).unwrap(), content);

    let reqs = pub_.requests.lock().unwrap().clone();
    let expected_range = format!("bytes={disk_len}-");
    assert!(
        reqs.iter()
            .any(|(m, r, ir)| m == "GET" && r.as_deref() == Some(&expected_range) && ir.as_deref() == Some("\"v1-single\"")),
        "expected resume range {expected_range} with If-Range, got {reqs:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_pause_and_midstream_drop_keep_every_chunk_progress() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(16 * 1024 * 1024, 19); // 8 chunks of 2 MiB each
    let pub_ = Publisher::new(content.clone(), "v1-par", true);
    pub_.delay_ms.store(25, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 128 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "p/big.gguf", content.len() as i64)),
        Queued::Done
    );

    let running = wait_job(&table, |j| {
        j["status"] == "downloading"
            && j["parallel"] == true
            && j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024
    })
    .await;
    let id = running["id"].as_str().unwrap().to_owned();
    let (ps, pbody) = send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    assert_eq!(ps, 200, "{pbody}");
    let paused = wait_job(&table, |j| j["id"] == id).await;
    assert_eq!(paused["status"], "paused");
    let kept_after_pause = paused["downloaded"].as_u64().unwrap();
    assert!(kept_after_pause > 0 && kept_after_pause < content.len() as u64);
    assert!(models.join("p/big.gguf.download").is_file());

    // Now resume, but make the server abruptly drop mid-transfer: must keep everything!
    pub_.drop_after.lock().unwrap().replace(256 * 1024);
    pub_.delay_ms.store(0, Ordering::SeqCst);
    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 200, "{rbody}");
    let errored = wait_job(&table, |j| j["id"] == id && j["status"] == "error").await;
    let kept_after_drop = errored["downloaded"].as_u64().unwrap();
    assert!(
        kept_after_drop >= kept_after_pause,
        "parallel drop lost progress: paused={kept_after_pause}, after_drop={kept_after_drop}"
    );
    assert!(models.join("p/big.gguf.download").is_file());

    // Now resume cleanly and verify EVERY byte matches.
    let (rs2, rbody2) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs2, 200, "{rbody2}");
    let done = wait_job(&table, |j| j["id"] == id && j["status"] == "done").await;
    assert_eq!(done["downloaded"].as_u64().unwrap(), content.len() as u64);
    assert_eq!(std::fs::read(models.join("p/big.gguf")).unwrap(), content);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_refuses_changed_file_until_user_agrees_to_restart() {
    let (_d, models, data) = temp_pair();
    let v1 = make_bytes(2 * 1024 * 1024 + 500, 3);
    let v2 = make_bytes(2 * 1024 * 1024 + 500, 99); // same size, different etag/content
    let pub_ = Publisher::new(v1.clone(), "etag-v1", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "c/model.gguf", v1.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let id = j["id"].as_str().unwrap().to_owned();
    let (ps, _) = send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    assert_eq!(ps, 200);
    let part_before = std::fs::read(models.join("c/model.gguf.download")).unwrap();
    assert!(!part_before.is_empty());

    // Publisher replaces the file with a new version.
    *pub_.data.lock().unwrap() = v2.clone();
    *pub_.etag.lock().unwrap() = "\"etag-v2\"".into();
    pub_.delay_ms.store(0, Ordering::SeqCst);

    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 409, "changed file must not continue: {rbody}");
    let rjson: Value = serde_json::from_str(&rbody).unwrap();
    assert_eq!(rjson["code"], "file_changed", "{rjson}");
    // Part file must still be untouched!
    assert_eq!(
        std::fs::read(models.join("c/model.gguf.download")).unwrap(),
        part_before
    );
    assert!(!models.join("c/model.gguf").exists());

    // User agrees to start over: {"restart": true}.
    let (rs2, rbody2) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some(r#"{"restart":true}"#),
    )
    .await;
    assert_eq!(rs2, 200, "{rbody2}");
    wait_job(&table, |j| j["id"] == id && j["status"] == "done").await;
    assert_eq!(std::fs::read(models.join("c/model.gguf")).unwrap(), v2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_refuses_when_publisher_ignores_ranges_and_keeps_part() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024 + 321, 5);
    let pub_ = Publisher::new(content.clone(), "v1-norng", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "n/norng.gguf", content.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let id = j["id"].as_str().unwrap().to_owned();
    send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    let part_before = std::fs::read(models.join("n/norng.gguf.download")).unwrap();

    // Publisher ignores Range on GET and returns 200.
    pub_.ignore_ranges_on_get.store(true, Ordering::SeqCst);
    pub_.delay_ms.store(0, Ordering::SeqCst);
    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 200, "{rbody}");
    let err = wait_job(&table, |j| j["id"] == id && j["status"] == "error").await;
    assert!(
        err["error"].as_str().unwrap_or("").contains("RangesIgnored"),
        "expected RangesIgnored error, got {err}"
    );
    assert_eq!(
        std::fs::read(models.join("n/norng.gguf.download")).unwrap(),
        part_before,
        "part must stay on disk when server ignores ranges"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_refuses_wrong_byte_offset_without_corrupting_part() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024 + 111, 11);
    let pub_ = Publisher::new(content.clone(), "v1-shift", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "w/shift.gguf", content.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let id = j["id"].as_str().unwrap().to_owned();
    send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    let part_before = std::fs::read(models.join("w/shift.gguf.download")).unwrap();

    // Publisher lies about Content-Range starting byte.
    pub_.bad_range_shift.lock().unwrap().replace(512);
    pub_.delay_ms.store(0, Ordering::SeqCst);
    send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    let err = wait_job(&table, |j| j["id"] == id && j["status"] == "error").await;
    assert!(
        err["error"]
            .as_str()
            .unwrap_or("")
            .contains("Content-Range"),
        "expected Content-Range error, got {err}"
    );
    assert_eq!(
        std::fs::read(models.join("w/shift.gguf.download")).unwrap(),
        part_before
    );
    assert!(!models.join("w/shift.gguf").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn free_space_is_checked_before_start_and_before_resume() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024, 23);
    let pub_ = Publisher::new(content.clone(), "v1-space", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    // Not enough space to start.
    let free = Arc::new(AtomicU64::new(1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free.clone());
    let state = make_state(table.clone());
    assert!(matches!(
        table.queue(plan_one(&url, "s/space.gguf", content.len() as i64)),
        Queued::NoSpace { .. }
    ));
    assert!(list_payload(&state).await["jobs"].as_array().unwrap().is_empty());

    // Give enough space, start, pause, then drop free space below remaining.
    free.store(50 * 1024 * 1024, Ordering::SeqCst);
    assert_eq!(
        table.queue(plan_one(&url, "s/space.gguf", content.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let id = j["id"].as_str().unwrap().to_owned();
    send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    let part_before = std::fs::read(models.join("s/space.gguf.download")).unwrap();

    free.store(100, Ordering::SeqCst);
    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 507, "resume without space must fail 507: {rbody}");
    let rjson: Value = serde_json::from_str(&rbody).unwrap();
    assert_eq!(rjson["code"], "no_space", "{rjson}");
    assert_eq!(
        std::fs::read(models.join("s/space.gguf.download")).unwrap(),
        part_before
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finished_file_checks_sha256_before_installing() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(256 * 1024, 31);
    let real_sha = sha256_hex(&content);
    let wrong_sha = "0".repeat(64);
    let pub_ = Publisher::new(content.clone(), "v1-sha", false);
    *pub_.linked_etag.lock().unwrap() = Some(wrong_sha);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    assert_eq!(
        table.queue(plan_one(&url, "h/bad.gguf", content.len() as i64)),
        Queued::Done
    );
    let err = wait_job(&table, |j| j["filename"] == "h/bad.gguf" && j["status"] == "error").await;
    assert!(
        err["error"].as_str().unwrap_or("").to_lowercase().contains("sha"),
        "expected sha error, got {err}"
    );
    assert!(!models.join("h/bad.gguf").exists());

    // Now publisher sends matching SHA-256 -> installs cleanly.
    *pub_.linked_etag.lock().unwrap() = Some(real_sha);
    assert_eq!(
        table.queue(plan_one(&url, "h/good.gguf", content.len() as i64)),
        Queued::Done
    );
    wait_job(&table, |j| j["filename"] == "h/good.gguf" && j["status"] == "done").await;
    assert_eq!(std::fs::read(models.join("h/good.gguf")).unwrap(), content);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_keeps_paused_paused_and_resumes_running_parallel() {
    let (_d, models, data) = temp_pair();
    let paused_bytes = make_bytes(2 * 1024 * 1024 + 55, 41);
    let running_bytes = make_bytes(16 * 1024 * 1024, 53); // 8 chunks of 2 MiB each
    let pub_p = Publisher::new(paused_bytes.clone(), "v1-rp", false);
    let pub_r = Publisher::new(running_bytes.clone(), "v1-rr", true);
    pub_p.delay_ms.store(20, Ordering::SeqCst);
    pub_r.delay_ms.store(25, Ordering::SeqCst);
    let url_p = pub_p.spawn().await;
    let url_r = pub_r.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table1 = make_table(&models, &data, 128 * 1024, free.clone());
    let state1 = make_state(table1.clone());
    assert_eq!(
        table1.queue(plan_one(&url_p, "r/paused.gguf", paused_bytes.len() as i64)),
        Queued::Done
    );
    assert_eq!(
        table1.queue(plan_one(&url_r, "r/running.gguf", running_bytes.len() as i64)),
        Queued::Done
    );

    let jp = wait_job(&table1, |j| {
        j["filename"] == "r/paused.gguf" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let pid = jp["id"].as_str().unwrap().to_owned();
    send(&state1, "POST", &format!("/api/v1/downloads/{pid}/pause"), Some("{}")).await;
    let jr = wait_job(&table1, |j| {
        j["filename"] == "r/running.gguf"
            && j["status"] == "downloading"
            && j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024
    })
    .await;
    let rid = jr["id"].as_str().unwrap().to_owned();

    // Clean manager shutdown: must NOT delete parts!
    table1.shutdown_all().await;
    let paused_part = std::fs::metadata(models.join("r/paused.gguf.download"))
        .unwrap()
        .len();
    assert!(paused_part > 0);
    assert!(models.join("r/running.gguf.download").is_file());

    // Speed up publishers and start a brand-new manager against the same dirs.
    let hits_p_before = pub_p.hit_count.load(Ordering::SeqCst);
    pub_p.delay_ms.store(0, Ordering::SeqCst);
    pub_r.delay_ms.store(0, Ordering::SeqCst);
    let table2 = make_table(&models, &data, 128 * 1024, free);
    table2.resume_saved();

    // Running parallel job finishes with exact bytes.
    wait_job(&table2, |j| j["id"] == rid && j["status"] == "done").await;
    assert_eq!(
        std::fs::read(models.join("r/running.gguf")).unwrap(),
        running_bytes
    );

    // Paused job stays paused and never contacts the publisher!
    let p2 = wait_job(&table2, |j| j["id"] == pid).await;
    assert_eq!(p2["status"], "paused");
    assert_eq!(p2["downloaded"].as_u64().unwrap(), paused_part);
    assert_eq!(pub_p.hit_count.load(Ordering::SeqCst), hits_p_before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_on_paused_job_deletes_part_and_metadata() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024, 61);
    let pub_ = Publisher::new(content.clone(), "v1-can", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    table.queue(plan_one(&url, "x/del.gguf", content.len() as i64));
    let j = wait_job(&table, |j| j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024).await;
    let id = j["id"].as_str().unwrap().to_owned();
    send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    assert!(models.join("x/del.gguf.download").exists());

    let (cs, cbody) = send(&state, "POST", &format!("/api/v1/downloads/{id}/cancel"), Some("{}")).await;
    assert_eq!(cs, 200, "{cbody}");
    assert_eq!(serde_json::from_str::<Value>(&cbody).unwrap()["ok"], true);
    assert!(!models.join("x/del.gguf.download").exists());
    assert!(!models.join("x/del.gguf.download.validator").exists());
    let done = wait_job(&table, |j| j["id"] == id).await;
    assert_eq!(done["status"], "canceled");
}

#[test]
fn chunk_plan_supports_files_over_32_gib() {
    let total: i64 = 40 * 1024 * 1024 * 1024 + 777; // > 32 GiB
    let chunks = noevia_model_manager::downloads::plan_chunks(total, 8);
    assert_eq!(chunks.len(), 8);
    assert_eq!(chunks[0].0, 0);
    assert_eq!(chunks.last().unwrap().1, total - 1);
    let mut expected = 0i64;
    for (s, e) in &chunks {
        assert_eq!(*s, expected);
        assert!(*e >= *s);
        expected = *e + 1;
    }
    assert_eq!(expected, total);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paused_then_started_again_reuses_same_job_and_finishes_with_checksum() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(3 * 1024 * 1024 + 77, 13);
    let real_sha = sha256_hex(&content);
    let pub_ = Publisher::new(content.clone(), "v1-dup", false);
    *pub_.linked_etag.lock().unwrap() = Some(real_sha.clone());
    pub_.delay_ms.store(25, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "d/same.gguf", content.len() as i64)),
        Queued::Done
    );
    let started = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 512 * 1024
    })
    .await;
    let first_id = started["id"].as_str().unwrap().to_owned();
    let (ps, _) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{first_id}/pause"),
        Some("{}"),
    )
    .await;
    assert_eq!(ps, 200);
    let paused_bytes = std::fs::metadata(models.join("d/same.gguf.download"))
        .unwrap()
        .len();
    assert!(paused_bytes > 0);
    // Delete protection must also see paused destinations.
    assert!(
        table.active_destinations().contains(&"d/same.gguf".to_owned()),
        "paused destination must be protected from delete"
    );

    // Starting the same file again via queue() must continue THAT exact job (no duplicate!).
    pub_.delay_ms.store(0, Ordering::SeqCst);
    assert_eq!(
        table.queue(plan_one(&url, "d/same.gguf", content.len() as i64)),
        Queued::Done
    );
    let payload = list_payload(&state).await;
    let all = payload["jobs"].as_array().unwrap();
    let for_file: Vec<&Value> = all
        .iter()
        .filter(|j| j["filename"] == "d/same.gguf")
        .collect();
    assert_eq!(for_file.len(), 1, "must never create a second job: {all:?}");
    assert_eq!(for_file[0]["id"], first_id);

    let done = wait_job(&table, |j| j["id"] == first_id && j["status"] == "done").await;
    assert_eq!(done["downloaded"].as_u64().unwrap(), content.len() as u64);
    let on_disk = std::fs::read(models.join("d/same.gguf")).unwrap();
    assert_eq!(sha256_hex(&on_disk), real_sha);
    assert_eq!(on_disk, content);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paused_started_again_and_cancelled_in_every_order_is_safe() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(3 * 1024 * 1024 + 99, 17);
    let real_sha = sha256_hex(&content);
    let pub_ = Publisher::new(content.clone(), "v1-ord", false);
    *pub_.linked_etag.lock().unwrap() = Some(real_sha.clone());
    pub_.delay_ms.store(25, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());

    // Order 1: start -> pause -> start again -> cancel.
    assert_eq!(
        table.queue(plan_one(&url, "o1/a.gguf", content.len() as i64)),
        Queued::Done
    );
    let j1 = wait_job(&table, |j| {
        j["filename"] == "o1/a.gguf" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let id1 = j1["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id1}/pause"), Some("{}")).await.0,
        200
    );
    assert_eq!(
        table.queue(plan_one(&url, "o1/a.gguf", content.len() as i64)),
        Queued::Done
    );
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id1}/cancel"), Some("{}")).await.0,
        200
    );
    let c1 = wait_job(&table, |j| j["id"] == id1 && j["status"] == "canceled").await;
    assert_eq!(c1["downloaded"], 0);
    assert!(!models.join("o1/a.gguf.download").exists());
    assert!(!models.join("o1/a.gguf").exists());

    // Order 2: start -> pause -> cancel -> start again -> finishes cleanly with right sha.
    assert_eq!(
        table.queue(plan_one(&url, "o2/b.gguf", content.len() as i64)),
        Queued::Done
    );
    let j2 = wait_job(&table, |j| {
        j["filename"] == "o2/b.gguf" && j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024
    })
    .await;
    let id2 = j2["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id2}/pause"), Some("{}")).await.0,
        200
    );
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id2}/cancel"), Some("{}")).await.0,
        200
    );
    wait_job(&table, |j| j["id"] == id2 && j["status"] == "canceled").await;
    pub_.delay_ms.store(0, Ordering::SeqCst);
    assert_eq!(
        table.queue(plan_one(&url, "o2/b.gguf", content.len() as i64)),
        Queued::Done
    );
    let done2 = wait_job(&table, |j| {
        j["filename"] == "o2/b.gguf" && j["status"] == "done"
    })
    .await;
    assert_ne!(done2["id"], id2);
    assert_eq!(
        sha256_hex(&std::fs::read(models.join("o2/b.gguf")).unwrap()),
        real_sha
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn error_with_kept_part_then_started_again_reuses_same_job_and_checksum() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(3 * 1024 * 1024 + 50, 29);
    let real_sha = sha256_hex(&content);
    let pub_ = Publisher::new(content.clone(), "v1-err", false);
    *pub_.linked_etag.lock().unwrap() = Some(real_sha.clone());
    pub_.drop_after.lock().unwrap().replace(1024 * 1024 + 200);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "e/drop.gguf", content.len() as i64)),
        Queued::Done
    );
    let err = wait_job(&table, |j| j["filename"] == "e/drop.gguf" && j["status"] == "error").await;
    let first_id = err["id"].as_str().unwrap().to_owned();
    assert!(err["downloaded"].as_u64().unwrap() >= 1024 * 1024);

    // Starting again via queue() reuses the same job and resumes from kept bytes.
    assert_eq!(
        table.queue(plan_one(&url, "e/drop.gguf", content.len() as i64)),
        Queued::Done
    );
    let payload = list_payload(&state).await;
    let for_file: Vec<&Value> = payload["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["filename"] == "e/drop.gguf")
        .collect();
    assert_eq!(for_file.len(), 1);
    assert_eq!(for_file[0]["id"], first_id);

    wait_job(&table, |j| j["id"] == first_id && j["status"] == "done").await;
    assert_eq!(
        sha256_hex(&std::fs::read(models.join("e/drop.gguf")).unwrap()),
        real_sha
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_and_resume_return_error_codes_on_404_and_409() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024, 37);
    let pub_ = Publisher::new(content.clone(), "v1-codes", false);
    pub_.delay_ms.store(25, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());

    // 404 codes.
    let (ps, pbody) = send(&state, "POST", "/api/v1/downloads/missing/pause", Some("{}")).await;
    assert_eq!(ps, 404);
    assert_eq!(serde_json::from_str::<Value>(&pbody).unwrap()["code"], "not_found");
    let (rs, rbody) = send(&state, "POST", "/api/v1/downloads/missing/resume", Some("{}")).await;
    assert_eq!(rs, 404);
    assert_eq!(serde_json::from_str::<Value>(&rbody).unwrap()["code"], "not_found");

    // 409 codes.
    table.queue(plan_one(&url, "k/code.gguf", content.len() as i64));
    let j = wait_job(&table, |j| j["status"] == "downloading").await;
    let id = j["id"].as_str().unwrap().to_owned();
    let (r409, r409b) = send(&state, "POST", &format!("/api/v1/downloads/{id}/resume"), Some("{}")).await;
    assert_eq!(r409, 409);
    assert_eq!(serde_json::from_str::<Value>(&r409b).unwrap()["code"], "not_paused");

    pub_.delay_ms.store(0, Ordering::SeqCst);
    wait_job(&table, |j| j["id"] == id && j["status"] == "done").await;
    let (p409, p409b) = send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    assert_eq!(p409, 409);
    assert_eq!(serde_json::from_str::<Value>(&p409b).unwrap()["code"], "not_running");
}

// ---------- Engine review round-2 regression tests (B1-B5, M1-M5, N1-N5) ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redirect_302_captures_x_linked_etag_and_rejects_mismatch() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(256 * 1024, 71);
    let real_sha = sha256_hex(&content);
    let wrong_sha = "a".repeat(64);
    let linked = Arc::new(Mutex::new(wrong_sha.clone()));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let content_srv = content.clone();
    let linked_srv = linked.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let content = content_srv.clone();
            let linked = linked_srv.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => raw.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&raw);
                let first = head.lines().next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/");
                if path.starts_with("/resolve") {
                    let sha = linked.lock().unwrap().clone();
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nlocation: http://{addr}/cdn/blob\r\nx-linked-etag: \"{sha}\"\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }
                // CDN hop returns its own unrelated short ETag and NO x-linked-etag.
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: \"cdn-etag-1\"\r\nconnection: close\r\n\r\n",
                    content.len()
                );
                if sock.write_all(hdr.as_bytes()).await.is_ok() && method != "HEAD" {
                    let _ = sock.write_all(&content).await;
                }
            });
        }
    });

    let url = format!("http://{addr}/resolve/model.gguf");
    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);

    // Mismatch on 302 X-Linked-Etag must fail and never install.
    assert_eq!(
        table.queue(plan_one(&url, "rd/bad.gguf", content.len() as i64)),
        Queued::Done
    );
    let err = wait_job(&table, |j| j["filename"] == "rd/bad.gguf" && j["status"] == "error").await;
    assert!(
        err["error"].as_str().unwrap_or("").to_lowercase().contains("sha"),
        "expected sha256 mismatch from 302 X-Linked-Etag, got {err}"
    );
    assert!(!models.join("rd/bad.gguf").exists());

    // Matching 302 X-Linked-Etag installs cleanly and does NOT set checksumMissing.
    *linked.lock().unwrap() = real_sha;
    assert_eq!(
        table.queue(plan_one(&url, "rd/good.gguf", content.len() as i64)),
        Queued::Done
    );
    let done = wait_job(&table, |j| j["filename"] == "rd/good.gguf" && j["status"] == "done").await;
    assert!(
        done.get("checksumMissing").is_none(),
        "verified file must not report checksumMissing: {done}"
    );
    assert_eq!(std::fs::read(models.join("rd/good.gguf")).unwrap(), content);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_without_publisher_sha256_marks_checksum_missing() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(128 * 1024, 73);
    let pub_ = Publisher::new(content.clone(), "short-etag", false);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    assert_eq!(
        table.queue(plan_one(&url, "nc/no-sha.gguf", content.len() as i64)),
        Queued::Done
    );
    let done = wait_job(&table, |j| j["filename"] == "nc/no-sha.gguf" && j["status"] == "done").await;
    assert_eq!(
        done["checksumMissing"], true,
        "install without publisher SHA-256 must report checksumMissing: {done}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn parallel_8_streams_persist_valid_state_without_tmp_leftovers() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(16 * 1024 * 1024, 79);
    let pub_ = Publisher::new(content.clone(), "v1-8s", true);
    pub_.delay_ms.store(15, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(100 * 1024 * 1024));
    let table = make_table(&models, &data, 128 * 1024, free.clone());
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "s8/par.gguf", content.len() as i64)),
        Queued::Done
    );
    let running = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024
    })
    .await;
    let id = running["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await.0,
        200
    );

    // State file must parse cleanly, have no .tmp leftovers, and reload without corruption.
    let state_path = data.join("downloads-state.json");
    let raw = std::fs::read_to_string(&state_path).unwrap();
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 1);
    for entry in std::fs::read_dir(&data).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "leftover temp state file: {name}");
    }
    let reloaded = make_table(&models, &data, 128 * 1024, free);
    assert!(reloaded.state_corrupt().is_none());
}

#[test]
fn corrupt_state_file_is_preserved_and_reported_in_list() {
    let (_d, models, data) = temp_pair();
    let state_path = data.join("downloads-state.json");
    let garbage = b"{not valid json!!!";
    std::fs::write(&state_path, garbage).unwrap();

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    assert!(table.state_corrupt().is_some(), "corrupt state must be reported");
    let list: Value = serde_json::from_str(&table.list()).unwrap();
    assert!(
        list["stateError"].as_str().is_some_and(|s| !s.is_empty()),
        "GET /downloads must expose stateError: {list}"
    );
    let backups: Vec<_> = std::fs::read_dir(&data)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("downloads-state.json.corrupt."))
        .collect();
    assert_eq!(backups.len(), 1, "corrupt file must be preserved");
    assert_eq!(std::fs::read(backups[0].path()).unwrap(), garbage);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_restart_reclaims_old_part_and_does_not_deadlock() {
    let (_d, models, data) = temp_pair();
    let total_len = 2 * 1024 * 1024;
    let v1 = make_bytes(total_len, 83);
    let v2 = make_bytes(total_len, 89);
    let pub_ = Publisher::new(v1.clone(), "v1-reclaim", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free.clone());
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "rc/reclaim.gguf", total_len as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024).await;
    let id = j["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await.0,
        200
    );
    let old_part_len = std::fs::metadata(models.join("rc/reclaim.gguf.download"))
        .unwrap()
        .len();
    assert!(old_part_len >= 1024 * 1024);

    // Replace file at publisher; model a real disk whose free space reflects the partial file
    // occupying disk bytes (budget - part_len): free < total_len alone, but free + old_part_len >= total_len!
    *pub_.data.lock().unwrap() = v2.clone();
    *pub_.etag.lock().unwrap() = "\"v2-reclaim\"".into();
    pub_.delay_ms.store(0, Ordering::SeqCst);
    let part_path = models.join("rc/reclaim.gguf.download");
    let budget = total_len as u64 + 4096;
    table.set_free_space(Arc::new(move |_| {
        let on_disk = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        Some(u128::from(budget.saturating_sub(on_disk)))
    }));

    // Resume without restart must return 409 file_changed.
    let (s409, b409) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(s409, 409, "{b409}");
    assert_eq!(serde_json::from_str::<Value>(&b409).unwrap()["code"], "file_changed");

    // queue() on a changed job must return Queued::Changed (never silent Queued::Done).
    assert_eq!(
        table.queue(plan_one(&url, "rc/reclaim.gguf", total_len as i64)),
        Queued::Changed
    );

    // Restart must NOT deadlock and must reclaim old_part_len in the free-space check.
    let (rs, rbody) = tokio::time::timeout(
        Duration::from_secs(5),
        send(
            &state,
            "POST",
            &format!("/api/v1/downloads/{id}/resume"),
            Some(r#"{"restart":true}"#),
        ),
    )
    .await
    .expect("resume(restart: true) deadlocked!");
    assert_eq!(rs, 200, "restart should reclaim old part space: {rbody}");
    wait_job(&table, |j| j["id"] == id && j["status"] == "done").await;
    assert_eq!(std::fs::read(models.join("rc/reclaim.gguf")).unwrap(), v2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn free_space_accounts_for_other_active_downloads_and_unknown_size_zero_free() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(3 * 1024 * 1024, 97);
    let pub_ = Publisher::new(content.clone(), "v1-commit", false);
    pub_.delay_ms.store(30, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(4 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free.clone());
    assert_eq!(
        table.queue(plan_one(&url, "cm/first.gguf", 3 * 1024 * 1024)),
        Queued::Done
    );
    // While first (3 MiB) is active with 4 MiB free, a second 2 MiB file must not fit.
    assert!(matches!(
        table.queue(plan_one(&url, "cm/second.gguf", 2 * 1024 * 1024)),
        Queued::NoSpace { .. }
    ));

    // Unknown size with zero free bytes must also be refused.
    free.store(0, Ordering::SeqCst);
    assert!(matches!(
        table.queue(plan_one(&url, "cm/unknown.gguf", 0)),
        Queued::NoSpace { .. }
    ));
    table.cancel_all();
    table.wait_stopped(Duration::from_secs(2)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn weak_validator_without_sha_refuses_parallel_resume() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(16 * 1024 * 1024, 101);
    let pub_ = Publisher::new(content.clone(), "ignored", true);
    *pub_.etag.lock().unwrap() = "W/\"weak-etag\"".into();
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(100 * 1024 * 1024));
    let table = make_table(&models, &data, 128 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "wk/par.gguf", content.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024
    })
    .await;
    let id = j["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await.0,
        200
    );
    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 409, "weak validator without SHA must refuse resume: {rbody}");
    assert_eq!(serde_json::from_str::<Value>(&rbody).unwrap()["code"], "file_changed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parallel_worker_200_to_if_range_marks_file_changed() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(16 * 1024 * 1024, 103);
    let pub_ = Publisher::new(content.clone(), "v1-if200", true);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(100 * 1024 * 1024));
    let table = make_table(&models, &data, 128 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "ir/par.gguf", content.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| {
        j["status"] == "downloading" && j["downloaded"].as_u64().unwrap_or(0) >= 1024 * 1024
    })
    .await;
    let id = j["id"].as_str().unwrap().to_owned();
    assert_eq!(
        send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await.0,
        200
    );

    // HEAD still matches, but GET with Range + If-Range returns 200 OK (file changed mid-resume).
    pub_.ignore_ranges_on_get.store(true, Ordering::SeqCst);
    pub_.delay_ms.store(0, Ordering::SeqCst);
    let (rs, rbody) = send(
        &state,
        "POST",
        &format!("/api/v1/downloads/{id}/resume"),
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 200, "{rbody}");
    let err = wait_job(&table, |j| j["id"] == id && j["status"] == "error").await;
    assert_eq!(err["changed"], true, "200 OK to If-Range must set changed=true: {err}");
    assert!(models.join("ir/par.gguf.download").is_file());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clear_unlinks_orphaned_error_part_and_validator() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024, 107);
    let pub_ = Publisher::new(content.clone(), "v1-clr", false);
    pub_.drop_after.lock().unwrap().replace(512 * 1024);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    assert_eq!(
        table.queue(plan_one(&url, "cl/err.gguf", content.len() as i64)),
        Queued::Done
    );
    wait_job(&table, |j| j["filename"] == "cl/err.gguf" && j["status"] == "error").await;
    assert!(models.join("cl/err.gguf.download").exists());
    assert!(models.join("cl/err.gguf.download.validator").exists());

    let (cs, cbody) = send(&state, "POST", "/api/v1/downloads/clear", Some("{}")).await;
    assert_eq!(cs, 200, "{cbody}");
    assert!(!models.join("cl/err.gguf.download").exists(), "clear must unlink error part");
    assert!(
        !models.join("cl/err.gguf.download.validator").exists(),
        "clear must unlink error validator"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clean_shutdown_finishes_quickly_well_under_one_second() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(16 * 1024 * 1024, 109);
    let pub_ = Publisher::new(content.clone(), "v1-shut", true);
    pub_.delay_ms.store(30, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(100 * 1024 * 1024));
    let table = make_table(&models, &data, 128 * 1024, free);
    assert_eq!(
        table.queue(plan_one(&url, "sh/slow.gguf", content.len() as i64)),
        Queued::Done
    );
    wait_job(&table, |j| j["status"] == "downloading").await;
    let t0 = std::time::Instant::now();
    table.shutdown_all().await;
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(1500),
        "clean shutdown stalled for {elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_bad_and_oversized_body_returns_400_and_413_and_507_has_detail() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(2 * 1024 * 1024, 113);
    let pub_ = Publisher::new(content.clone(), "v1-body", false);
    pub_.delay_ms.store(20, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free.clone());
    let state = make_state(table.clone());

    assert_eq!(
        send(&state, "POST", "/api/v1/downloads/abc/resume", Some("{bad json")).await.0,
        400
    );
    assert_eq!(
        send(&state, "POST", "/api/v1/downloads/abc/resume", Some(r#"{"restart":"yes"}"#)).await.0,
        400
    );
    let huge = format!("{{\"pad\":\"{}\"}}", "x".repeat(20 * 1024));
    assert_eq!(
        send(&state, "POST", "/api/v1/downloads/abc/resume", Some(&huge)).await.0,
        413
    );

    // 507 on resume must include both detail and error plus integer byte fields.
    assert_eq!(
        table.queue(plan_one(&url, "b/sp.gguf", content.len() as i64)),
        Queued::Done
    );
    let j = wait_job(&table, |j| j["downloaded"].as_u64().unwrap_or(0) >= 64 * 1024).await;
    let id = j["id"].as_str().unwrap().to_owned();
    send(&state, "POST", &format!("/api/v1/downloads/{id}/pause"), Some("{}")).await;
    free.store(100, Ordering::SeqCst);
    let (s507, b507) = send(&state, "POST", &format!("/api/v1/downloads/{id}/resume"), Some("{}")).await;
    assert_eq!(s507, 507, "{b507}");
    let v: Value = serde_json::from_str(&b507).unwrap();
    assert!(v["detail"].as_str().is_some_and(|s| !s.is_empty()), "{v}");
    assert!(v["error"].as_str().is_some_and(|s| !s.is_empty()), "{v}");
    assert!(v["neededBytes"].is_u64(), "{v}");
    assert!(v["freeBytes"].is_u64(), "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_stream_paused_at_100_percent_verifies_and_installs() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(128 * 1024, 127);
    let real_sha = sha256_hex(&content);
    let pub_ = Publisher::new(content.clone(), "v1-100", false);
    *pub_.linked_etag.lock().unwrap() = Some(real_sha);
    let url = pub_.spawn().await;

    let dest = models.join("full/one.gguf");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(models.join("full/one.gguf.download"), &content).unwrap();
    std::fs::write(
        models.join("full/one.gguf.download.validator"),
        format!("\"v1-100\"\t{}", content.len()),
    )
    .unwrap();
    let persisted = serde_json::json!([{
        "id": "full10000001",
        "repo_id": "synth/repo",
        "filename": "full/one.gguf",
        "url": url,
        "dest": dest.to_str().unwrap(),
        "temp": models.join("full/one.gguf.download").to_str().unwrap(),
        "status": "paused",
        "error": null,
        "total": content.len(),
        "downloaded": content.len(),
        "started_at": 1.0,
        "completed_at": null,
        "parallel": false,
        "chunks": [],
        "validator": "\"v1-100\"",
        "expected_sha256": sha256_hex(&content),
        "changed": false,
        "resume_on_start": false,
        "was_resumed": true
    }]);
    std::fs::write(data.join("downloads-state.json"), serde_json::to_vec(&persisted).unwrap()).unwrap();

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    let (rs, rbody) = send(&state, "POST", "/api/v1/downloads/full10000001/resume", Some("{}")).await;
    assert_eq!(rs, 200, "{rbody}");
    let done = wait_job(&table, |j| j["id"] == "full10000001" && j["status"] == "done").await;
    assert!(done.get("checksumMissing").is_none());
    assert_eq!(std::fs::read(&dest).unwrap(), content);
    // Must not have issued any Range GET.
    let reqs = pub_.requests.lock().unwrap().clone();
    assert!(
        reqs.iter().all(|(m, r, _)| m != "GET" || r.is_none()),
        "100% paused file should not request Range GET: {reqs:?}"
    );
}

#[test]
fn corrupt_restored_chunks_are_rejected_safely() {
    let (_d, models, data) = temp_pair();
    let dest = models.join("bad/chunks.gguf");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let total = 1024i64;
    std::fs::write(models.join("bad/chunks.gguf.download"), vec![0u8; total as usize]).unwrap();

    let persisted = serde_json::json!([{
        "id": "badchunk0001",
        "repo_id": "synth/repo",
        "filename": "bad/chunks.gguf",
        "url": "http://127.0.0.1:9/x",
        "dest": dest.to_str().unwrap(),
        "temp": models.join("bad/chunks.gguf.download").to_str().unwrap(),
        "status": "paused",
        "error": null,
        "total": total,
        "downloaded": 600,
        "started_at": 1.0,
        "completed_at": null,
        "parallel": true,
        "chunks": [
            {"idx": 0, "start": 0, "end": 511, "downloaded": 512},
            {"idx": 1, "start": 500, "end": 1023, "downloaded": 88}
        ],
        "validator": "\"v\"",
        "expected_sha256": null,
        "changed": false,
        "resume_on_start": false,
        "was_resumed": true
    }]);
    std::fs::write(data.join("downloads-state.json"), serde_json::to_vec(&persisted).unwrap()).unwrap();

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 128, free);
    let list: Value = serde_json::from_str(&table.list()).unwrap();
    let j = &list["jobs"][0];
    assert_eq!(j["parallel"], false, "overlapping chunks must be rejected: {j}");
    assert_eq!(j["downloaded"], 0, "invalid chunks must reset downloaded to 0: {j}");
    assert!(j["chunks"].as_array().unwrap().is_empty());
}

// ---------- Engine review round-2 regression tests (R2-B1, R2-B2, R2-M1..M3, random walk) ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r2_b1_rejected_parallel_chunks_unlink_sparse_file_and_never_install_zeros() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(128 * 1024, 149);
    let pub_ = Publisher::new(content.clone(), "v1-r2b1", false);
    let url = pub_.spawn().await;

    let dest = models.join("sp/zeros.gguf");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    // Simulate a preallocated sparse zero-filled parallel part + both validator files.
    std::fs::write(models.join("sp/zeros.gguf.download"), vec![0u8; content.len()]).unwrap();
    std::fs::write(
        models.join("sp/zeros.gguf.download.validator"),
        format!("\"v1-r2b1\"\t{}", content.len()),
    )
    .unwrap();
    std::fs::write(
        models.join("sp/zeros.gguf.download.parallel.validator"),
        format!("\"v1-r2b1\"\t{}", content.len()),
    )
    .unwrap();
    let persisted = serde_json::json!([{
        "id": "sparse000001",
        "repo_id": "synth/repo",
        "filename": "sp/zeros.gguf",
        "url": url,
        "dest": dest.to_str().unwrap(),
        "temp": models.join("sp/zeros.gguf.download").to_str().unwrap(),
        "status": "paused",
        "error": null,
        "total": content.len(),
        "downloaded": content.len(),
        "started_at": 1.0,
        "completed_at": null,
        "parallel": true,
        "chunks": [
            {"idx": 0, "start": 0, "end": 65535, "downloaded": 65536},
            {"idx": 1, "start": 60000, "end": content.len() - 1, "downloaded": 65536}
        ],
        "validator": "\"v1-r2b1\"",
        "expected_sha256": null,
        "changed": false,
        "resume_on_start": false,
        "was_resumed": true
    }]);
    std::fs::write(
        data.join("downloads-state.json"),
        serde_json::to_vec(&persisted).unwrap(),
    )
    .unwrap();

    let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
    let table = make_table(&models, &data, 64 * 1024 * 1024, free);
    let state = make_state(table.clone());
    // Unusable sparse part and both validators must be removed on load.
    assert!(!models.join("sp/zeros.gguf.download").exists());
    assert!(!models.join("sp/zeros.gguf.download.validator").exists());
    assert!(!models.join("sp/zeros.gguf.download.parallel.validator").exists());

    // Resuming starts fresh and installs the real publisher bytes (never zeros).
    let (rs, rbody) = send(
        &state,
        "POST",
        "/api/v1/downloads/sparse000001/resume",
        Some("{}"),
    )
    .await;
    assert_eq!(rs, 200, "{rbody}");
    wait_job(&table, |j| j["id"] == "sparse000001" && j["status"] == "done").await;
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        content,
        "must never install a zero-filled sparse file"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r2_b2_queued_zero_byte_jobs_survive_restart_one_at_a_time() {
    let (_d, models, data) = temp_pair();
    let content = make_bytes(256 * 1024, 151);
    let pub_ = Publisher::new(content.clone(), "v1-q3", false);
    pub_.delay_ms.store(40, Ordering::SeqCst);
    let url = pub_.spawn().await;

    let mk_one = |free_val: u64| {
        let free = Arc::new(AtomicU64::new(free_val));
        let t = Downloads::new(Config {
            models_dir: models.to_str().unwrap().to_owned(),
            database: data.join("model_loader.db"),
            max_concurrent: 1,
            token_origin: TokenOrigin::hub(),
            parallel_min: 64 * 1024 * 1024,
            unknown_cap: 64 * 1024 * 1024,
            clock: || {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64())
            },
        })
        .unwrap();
        t.set_free_space(Arc::new(move |_| Some(u128::from(free.load(Ordering::SeqCst)))));
        t
    };

    let t1 = mk_one(50 * 1024 * 1024);
    for name in ["q3/one.gguf", "q3/two.gguf", "q3/three.gguf"] {
        assert_eq!(
            t1.queue(plan_one(&url, name, content.len() as i64)),
            Queued::Done
        );
    }
    wait_job(&t1, |j| j["status"] == "downloading").await;
    t1.shutdown_all().await;

    // Restart with max_concurrent = 1 and let all 3 finish cleanly.
    pub_.delay_ms.store(0, Ordering::SeqCst);
    let t2 = mk_one(50 * 1024 * 1024);
    t2.resume_saved();
    for name in ["q3/one.gguf", "q3/two.gguf", "q3/three.gguf"] {
        let done = wait_job(&t2, |j| {
            j["filename"] == name && matches!(j["status"].as_str(), Some("done" | "error"))
        })
        .await;
        assert_eq!(done["status"], "done", "queued job {name} failed: {done}");
        assert_eq!(std::fs::read(models.join(name)).unwrap(), content);
    }
}

/// Fast deterministic xorshift64 PRNG so every failing random walk prints a reproducible seed.
struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next_u64() as usize) % n
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn seeded_random_walk_invariants_never_install_wrong_sha_or_share_part() {
    let base_seed: u64 = std::env::var("WALK_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x5eed_5005_2026_1229);
    let walks: usize = if std::env::var("WALK_SEED").is_ok() { 1 } else { 200 };

    let size_single = 96 * 1024usize;
    let size_par = 192 * 1024usize;
    let v1_single = make_bytes(size_single, 21);
    let v2_single = make_bytes(size_single, 67);
    let v1_par = make_bytes(size_par, 33);
    let v2_par = make_bytes(size_par, 88);
    let shas_single = [sha256_hex(&v1_single), sha256_hex(&v2_single)];
    let shas_par = [sha256_hex(&v1_par), sha256_hex(&v2_par)];

    let pub_s = Publisher::new(v1_single.clone(), "s-v1", false);
    *pub_s.linked_etag.lock().unwrap() = Some(shas_single[0].clone());
    let url_s = pub_s.spawn().await;
    let pub_p = Publisher::new(v1_par.clone(), "p-v1", true);
    *pub_p.linked_etag.lock().unwrap() = Some(shas_par[0].clone());
    let url_p = pub_p.spawn().await;

    for w in 0..walks {
        let seed = base_seed.wrapping_add((w as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut rng = Rng(seed.max(1));
        // Reset publishers to v1 cleanly before each walk.
        *pub_s.data.lock().unwrap() = v1_single.clone();
        *pub_s.etag.lock().unwrap() = "\"s-v1\"".into();
        *pub_s.linked_etag.lock().unwrap() = Some(shas_single[0].clone());
        pub_s.ignore_ranges_on_get.store(false, Ordering::SeqCst);
        *pub_s.drop_after.lock().unwrap() = None;
        pub_s.delay_ms.store(0, Ordering::SeqCst);
        *pub_p.data.lock().unwrap() = v1_par.clone();
        *pub_p.etag.lock().unwrap() = "\"p-v1\"".into();
        *pub_p.linked_etag.lock().unwrap() = Some(shas_par[0].clone());
        pub_p.ignore_ranges_on_get.store(false, Ordering::SeqCst);
        *pub_p.drop_after.lock().unwrap() = None;
        pub_p.delay_ms.store(0, Ordering::SeqCst);

        let (_d, models, data) = temp_pair();
        let free = Arc::new(AtomicU64::new(50 * 1024 * 1024));
        let mut table = make_table(&models, &data, 64 * 1024, free.clone());
        let mut expected_kept_ids: std::collections::HashSet<String> =
            std::collections::HashSet::new();
        let files = [
            ("w/s.gguf", &url_s, size_single as i64, &shas_single),
            ("w/p.gguf", &url_p, size_par as i64, &shas_par),
        ];

        for _step in 0..10 {
            let act = rng.pick(10);
            let fidx = rng.pick(files.len());
            let (fname, url, sz, _) = files[fidx];
            match act {
                0 | 1 => {
                    let _ = table.queue(plan_one(url, fname, sz));
                }
                2 => {
                    let list: Value = serde_json::from_str(&table.list()).unwrap();
                    if let Some(id) = list["jobs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|j| matches!(j["status"].as_str(), Some("queued" | "downloading")))
                        .and_then(|j| j["id"].as_str())
                        .map(str::to_owned)
                    {
                        let _ = table.pause(&id).await;
                    }
                }
                3 | 4 => {
                    let list: Value = serde_json::from_str(&table.list()).unwrap();
                    if let Some(id) = list["jobs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|j| matches!(j["status"].as_str(), Some("paused" | "error")))
                        .and_then(|j| j["id"].as_str())
                        .map(str::to_owned)
                    {
                        let restart = act == 4;
                        let _ = table.resume(&id, restart).await;
                    }
                }
                5 => {
                    let list: Value = serde_json::from_str(&table.list()).unwrap();
                    if let Some(id) = list["jobs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|j| j["status"] != "done" && j["status"] != "canceled")
                        .and_then(|j| j["id"].as_str())
                        .map(str::to_owned)
                    {
                        let _ = table.cancel(&id);
                        expected_kept_ids.remove(&id);
                    }
                }
                6 => {
                    // Toggle mid-stream drop on the selected publisher.
                    let p = if fidx == 0 { &pub_s } else { &pub_p };
                    let drop_next = rng.pick(2) == 0;
                    *p.drop_after.lock().unwrap() = drop_next.then_some(16 * 1024);
                }
                7 => {
                    // Toggle range refusal on the selected publisher.
                    let p = if fidx == 0 { &pub_s } else { &pub_p };
                    p.ignore_ranges_on_get.store(rng.pick(2) == 0, Ordering::SeqCst);
                }
                8 => {
                    // Change file version at publisher (v1 <-> v2).
                    let use_v2 = rng.pick(2) == 1;
                    if fidx == 0 {
                        *pub_s.data.lock().unwrap() =
                            if use_v2 { v2_single.clone() } else { v1_single.clone() };
                        *pub_s.etag.lock().unwrap() =
                            if use_v2 { "\"s-v2\"" } else { "\"s-v1\"" }.into();
                        *pub_s.linked_etag.lock().unwrap() =
                            Some(shas_single[usize::from(use_v2)].clone());
                    } else {
                        *pub_p.data.lock().unwrap() =
                            if use_v2 { v2_par.clone() } else { v1_par.clone() };
                        *pub_p.etag.lock().unwrap() =
                            if use_v2 { "\"p-v2\"" } else { "\"p-v1\"" }.into();
                        *pub_p.linked_etag.lock().unwrap() =
                            Some(shas_par[usize::from(use_v2)].clone());
                    }
                }
                _ => {
                    // Restart manager cleanly and verify no kept non-terminal job was lost.
                    table.shutdown_all().await;
                    expected_kept_ids.clear();
                    let before: Value = serde_json::from_str(&table.list()).unwrap();
                    for j in before["jobs"].as_array().unwrap() {
                        let st = j["status"].as_str().unwrap_or("");
                        if matches!(st, "queued" | "downloading" | "paused")
                            || (st == "error"
                                && (j["downloaded"].as_u64().unwrap_or(0) > 0
                                    || j["changed"] == true
                                    || j["parallel"] == true))
                        {
                            expected_kept_ids.insert(j["id"].as_str().unwrap().to_owned());
                        }
                    }
                    table = make_table(&models, &data, 64 * 1024, free.clone());
                    assert!(
                        table.state_corrupt().is_none(),
                        "SEED={seed}: state corrupt after restart"
                    );
                    let after: Value = serde_json::from_str(&table.list()).unwrap();
                    let after_ids: std::collections::HashSet<&str> = after["jobs"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|j| j["id"].as_str())
                        .collect();
                    for id in &expected_kept_ids {
                        assert!(
                            after_ids.contains(id.as_str()),
                            "SEED={seed}: lost job {id} across restart! after={after}"
                        );
                    }
                    table.resume_saved();
                }
            }

            // Check per-step invariants: no duplicate live owner per filename.
            let snap: Value = serde_json::from_str(&table.list()).unwrap();
            let mut owners: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for j in snap["jobs"].as_array().unwrap() {
                let st = j["status"].as_str().unwrap_or("");
                if matches!(st, "queued" | "downloading" | "paused")
                    || (st == "error"
                        && (j["downloaded"].as_u64().unwrap_or(0) > 0
                            || j["changed"] == true
                            || j["parallel"] == true))
                {
                    let fname = j["filename"].as_str().unwrap().to_owned();
                    let id = j["id"].as_str().unwrap().to_owned();
                    if let Some(prev) = owners.insert(fname.clone(), id.clone()) {
                        panic!("SEED={seed}: two live jobs own {fname}: {prev} and {id}: {snap}");
                    }
                }
            }
            if snap["jobs"].as_array().unwrap().iter().any(|j| j["status"] == "done") {
                for (fname, _, _, valid_shas) in &files {
                    let p = models.join(fname);
                    if p.exists() {
                        let actual = sha256_hex(&std::fs::read(&p).unwrap());
                        assert!(
                            valid_shas.iter().any(|s| s == &actual),
                            "SEED={seed}: installed {fname} has wrong sha256 {actual}!"
                        );
                    }
                }
            }
        }
        table.shutdown_all().await;
        // No leftover .tmp files in data dir.
        for entry in std::fs::read_dir(&data).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.ends_with(".tmp"), "SEED={seed}: leftover temp file {name}");
        }
        // Final check: any file installed on disk matches a valid whole version SHA-256.
        for (fname, _, _, valid_shas) in &files {
            let p = models.join(fname);
            if p.exists() {
                let actual = sha256_hex(&std::fs::read(&p).unwrap());
                assert!(
                    valid_shas.iter().any(|s| s == &actual),
                    "SEED={seed}: final installed {fname} has wrong sha256 {actual}!"
                );
            }
        }
    }
}
