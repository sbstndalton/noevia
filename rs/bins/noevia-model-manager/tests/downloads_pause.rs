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
