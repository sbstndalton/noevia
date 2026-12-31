//! Door-only `/gate/v1/seats` and `/gate/v1/seats/events` integration tests:
//! - 404 when `INFERENCE_GATE_SEATS_TOKEN` is unset
//! - 401 when missing/wrong/duplicate/other-lane/admin token; 200 only with exact `x-noevia-seats-token`
//! - Exact agreed JSON shape (`v`, `mode`, `ctxTotal`, `seats[0..2]` with `seat`, `busy`, `phase`,
//!   `whose`, `tokPerS`, `tokensKept`, `sinceMs`; zero text, no `waiting`/`thinking`)
//! - Tracks `idle` -> `single` -> `split` across `him` (seat 0) and `novie` (seat 1)
//! - Non-ticketed requests pass response bytes through unmodified while updating seat numbers
//! - Wire slot 2 traffic is strictly excluded from `seats` and `mode`
//! - SSE `/gate/v1/seats/events` streams `event: seats` on transitions and enforces `seats_feeds` cap
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use bytes::Bytes;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::{Request, Response};
use noevia_inference_gate::live::LiveStatus;
use noevia_inference_gate::prefill_policy::LaneSlotMap;
use noevia_inference_gate::GateConfig;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{client, json_of, start_gate, test_config, GateHandle, ADMIN};
use tokio::sync::{mpsc, watch};

const MODEL: &str = "synthetic-chat";
const USER: &str = "synthetic-user-secret";
const AGENT: &str = "synthetic-agent-secret";
const HERMES: &str = "synthetic-hermes-secret";
const SEATS: &str = "synthetic-door-seats-secret";

type Answer = Response<http_body_util::combinators::BoxBody<Bytes, std::io::Error>>;

fn whole(status: u16, body: &Value) -> Answer {
    let mut response = Response::new(
        Full::new(Bytes::from(body.to_string()))
            .map_err(|never| match never {})
            .boxed(),
    );
    *response.status_mut() = hyper::StatusCode::from_u16(status).unwrap();
    response
        .headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    response
}

#[derive(Default)]
struct Gates {
    holds: Mutex<HashMap<u64, watch::Receiver<bool>>>,
    seen_slots: Mutex<Vec<u64>>,
}

struct ScriptedEngine {
    url: String,
    gates: Arc<Gates>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ScriptedEngine {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_engine() -> ScriptedEngine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let gates = Arc::new(Gates::default());
    let g_loop = Arc::clone(&gates);

    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let g = Arc::clone(&g_loop);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let g = Arc::clone(&g);
                    async move {
                        let path = req.uri().path().to_owned();
                        if path == "/models" {
                            return Ok::<_, hyper::Error>(whole(
                                200,
                                &json!({
                                    "data": [{
                                        "id": MODEL,
                                        "status": {
                                            "value": "loaded",
                                            "args": ["--parallel", "3", "--ctx-size", "262144"]
                                        }
                                    }]
                                }),
                            ));
                        }
                        if path == "/props" {
                            return Ok(whole(
                                200,
                                &json!({
                                    "total_slots": 3,
                                    "default_generation_settings": { "n_ctx": 262_144 }
                                }),
                            ));
                        }
                        let raw = req.into_body().collect().await.unwrap().to_bytes();
                        let body: Value = serde_json::from_slice(&raw).unwrap_or(json!({}));
                        let slot = body.get("id_slot").and_then(Value::as_u64).unwrap_or(99);
                        let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
                        g.seen_slots.lock().unwrap().push(slot);
                        let hold = g.holds.lock().unwrap().get(&slot).cloned();

                        if !stream {
                            if let Some(mut rx_hold) = hold {
                                let _ = rx_hold.wait_for(|v| *v).await;
                            }
                            return Ok(whole(
                                200,
                                &json!({
                                    "choices": [{"message": {"role": "assistant", "content": "secret-nonstream-reply"}, "finish_reason": "stop"}],
                                    "usage": {"prompt_tokens": 420, "completion_tokens": 12}
                                }),
                            ));
                        }

                        let (tx, rx) = mpsc::channel::<Result<Frame<Bytes>, std::io::Error>>(16);
                        tokio::spawn(async move {
                            let chunks = [
                                format!(
                                    "data: {}\n\n",
                                    json!({
                                        "choices": [{"index": 0, "delta": {"content": "hi "}, "finish_reason": null}]
                                    })
                                ),
                                format!(
                                    "data: {}\n\n",
                                    json!({
                                        "choices": [{"index": 0, "delta": {"content": "there"}, "finish_reason": null}]
                                    })
                                ),
                            ];
                            let _ = tx.send(Ok(Frame::data(Bytes::from(chunks[0].clone())))).await;
                            tokio::time::sleep(Duration::from_millis(120)).await;
                            let _ = tx.send(Ok(Frame::data(Bytes::from(chunks[1].clone())))).await;
                            if let Some(mut rx) = hold {
                                let _ = rx.wait_for(|released| *released).await;
                            }
                            let kept_prompt = match slot {
                                0 => 87_000_u64,
                                1 => 14_000_u64,
                                _ => 3_333_u64,
                            };
                            let fin = format!(
                                "data: {}\n\ndata: [DONE]\n\n",
                                json!({
                                    "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                                    "usage": { "prompt_tokens": kept_prompt, "completion_tokens": 25 },
                                    "timings": { "predicted_n": 25, "predicted_per_second": 52.4 }
                                })
                            );
                            let _ = tx.send(Ok(Frame::data(Bytes::from(fin)))).await;
                        });
                        let stream = futures_util::stream::unfold(rx, |mut rx| async move {
                            rx.recv().await.map(|item| (item, rx))
                        });
                        let mut resp = Response::new(StreamBody::new(stream).boxed());
                        resp.headers_mut()
                            .insert("content-type", "text/event-stream".parse().unwrap());
                        Ok(resp)
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    ScriptedEngine {
        url: format!("http://{addr}"),
        gates,
        task,
    }
}

fn gate_cfg(upstream: &str, seats_token: Option<&str>, seats_feeds: usize) -> GateConfig {
    let mut cfg = test_config(upstream.to_owned());
    cfg.user_token = Some(USER.into());
    cfg.agent_token = Some(AGENT.into());
    cfg.hermes_agent_token = Some(HERMES.into());
    cfg.lane_slot_affinity = true;
    cfg.lane_slot_map =
        LaneSlotMap::parse("user=0,hermes-agent=1,agent=1,background=1,wire=2", 3).unwrap();
    cfg.live_status = Some(LiveStatus {
        every: Duration::from_millis(50),
        keep_alive: Duration::from_secs(5),
        seats_token: seats_token.map(str::to_owned),
        seats_ctx_total: 262_144,
        seats_feeds,
        ..LiveStatus::default()
    });
    cfg
}

async fn get_seats(
    gate: &GateHandle,
    headers: &[(&str, &str)],
) -> (u16, Value, reqwest::header::HeaderMap) {
    let mut req = client().get(gate.url("/gate/v1/seats"));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status().as_u16();
    let hdrs = resp.headers().clone();
    let body = json_of(resp).await;
    (status, body, hdrs)
}

async fn wait_until<F, Fut>(ms: u64, mut check: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
    while tokio::time::Instant::now() < deadline {
        if check().await {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    check().await
}

#[tokio::test]
async fn seats_routes_return_404_when_seats_token_is_unset() {
    let engine = start_engine().await;
    let gate = start_gate(gate_cfg(&engine.url, None, 4)).await;

    let (st1, body1, _) = get_seats(&gate, &[("x-noevia-seats-token", SEATS)]).await;
    assert_eq!(st1, 404, "{body1}");

    let resp = client()
        .get(gate.url("/gate/v1/seats/events"))
        .header("x-noevia-seats-token", SEATS)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 404);
}

#[tokio::test]
async fn seats_routes_enforce_door_only_token_and_reject_other_credentials() {
    let engine = start_engine().await;
    let gate = start_gate(gate_cfg(&engine.url, Some(SEATS), 4)).await;

    // Missing token -> 401
    let (st, body, _) = get_seats(&gate, &[]).await;
    assert_eq!(st, 401, "{body}");
    assert_eq!(body["error"]["code"], "seats_token_required");

    // Wrong token -> 401
    let (st, _, _) = get_seats(&gate, &[("x-noevia-seats-token", "wrong")]).await;
    assert_eq!(st, 401);

    // Other valid gate tokens (user, hermes, admin) MUST NOT open /gate/v1/seats!
    for (hdr, tok) in [
        ("x-noevia-class-token", USER),
        ("x-noevia-class-token", HERMES),
        ("x-noevia-gate-admin", ADMIN),
        ("x-noevia-seats-token", USER),
        ("x-noevia-seats-token", ADMIN),
    ] {
        let (st, _, _) = get_seats(&gate, &[(hdr, tok)]).await;
        assert_eq!(st, 401, "header {hdr} must be rejected");
    }

    // Duplicate header -> 401
    let (st, _, _) = get_seats(
        &gate,
        &[
            ("x-noevia-seats-token", SEATS),
            ("x-noevia-seats-token", SEATS),
        ],
    )
    .await;
    assert_eq!(st, 401);

    // Exact door token -> 200 + Cache-Control: no-store + exact agreed schema
    let (st, body, hdrs) = get_seats(&gate, &[("x-noevia-seats-token", SEATS)]).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(
        hdrs.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(body["v"], 1);
    assert_eq!(body["mode"], "idle");
    assert_eq!(body["ctxTotal"], 262_144);
    let seats = body["seats"].as_array().unwrap();
    assert_eq!(seats.len(), 2);
    for (idx, s) in seats.iter().enumerate() {
        assert_eq!(s["seat"], idx);
        assert_eq!(s["busy"], false);
        assert_eq!(s["phase"], "idle");
        assert_eq!(s["whose"], "idle");
        assert!(s["tokPerS"].is_null());
        assert!(s["tokensKept"].is_null());
        assert!(s["sinceMs"].as_u64().unwrap_or(0) > 0);
        // No waiting/thinking/text fields
        assert!(s.get("waiting").is_none());
        assert!(s.get("thinking").is_none());
    }
}

#[tokio::test]
async fn seats_tracks_idle_single_split_him_novie_tps_kept_and_excludes_wire_slot2() {
    let engine = start_engine().await;
    let gate = start_gate(gate_cfg(&engine.url, Some(SEATS), 4)).await;

    let (rel0, hold0) = watch::channel(false);
    let (rel1, hold1) = watch::channel(false);
    let (rel2, hold2) = watch::channel(false);
    {
        let mut holds = engine.gates.holds.lock().unwrap();
        holds.insert(0, hold0);
        holds.insert(1, hold1);
        holds.insert(2, hold2);
    }

    // 1. Start a wire request on slot 2 FIRST: /gate/v1/seats MUST stay idle!
    let url_w = gate.url("/v1/chat/completions");
    let t_wire = tokio::spawn(async move {
        let resp = client()
            .post(url_w)
            .header("content-type", "application/json")
            .header("x-noevia-client", "t3-trial")
            .header("x-noevia-class", "background")
            .body(
                json!({
                    "model": MODEL,
                    "stream": true,
                    "messages": [{"role": "user", "content": "wire secret text"}]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        resp.bytes().await.unwrap()
    });
    assert!(
        wait_until(3000, || {
            let g = Arc::clone(&engine.gates);
            async move { g.seen_slots.lock().unwrap().contains(&2) }
        })
        .await
    );
    let (st, snap_wire, _) = get_seats(&gate, &[("x-noevia-seats-token", SEATS)]).await;
    assert_eq!(st, 200);
    assert_eq!(
        snap_wire["mode"], "idle",
        "wire slot 2 must never affect mode: {snap_wire}"
    );
    assert_eq!(snap_wire["seats"].as_array().unwrap().len(), 2);
    assert_eq!(snap_wire["seats"][0]["busy"], false);
    assert_eq!(snap_wire["seats"][1]["busy"], false);

    // 2. Start owner chat on seat 0 -> mode="single", seat 0 busy/writing/him
    let url_u = gate.url("/v1/chat/completions");
    let t_user = tokio::spawn(async move {
        let resp = client()
            .post(url_u)
            .header("content-type", "application/json")
            .header("x-noevia-class", "user")
            .header("x-noevia-class-token", USER)
            .body(
                json!({
                    "model": MODEL,
                    "stream": true,
                    "messages": [{"role": "user", "content": "hello from him"}]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        resp.bytes().await.unwrap()
    });

    assert!(
        wait_until(3000, || {
            let g = &gate;
            async move {
                let (_, b, _) = get_seats(g, &[("x-noevia-seats-token", SEATS)]).await;
                b["mode"] == "single"
                    && b["seats"][0]["busy"] == true
                    && b["seats"][0]["phase"] == "writing"
                    && b["seats"][0]["whose"] == "him"
                    && b["seats"][0]["tokPerS"].as_f64().is_some_and(|v| v > 0.0)
            }
        })
        .await
    );

    // 3. Start Novie own turn (Hermes, NO x-noevia-ticket) on seat 1 -> mode="split"
    let url_n = gate.url("/v1/chat/completions");
    let t_novie = tokio::spawn(async move {
        let resp = client()
            .post(url_n)
            .header("content-type", "application/json")
            .header("x-noevia-class", "agent")
            .header("x-noevia-class-token", HERMES)
            .body(
                json!({
                    "model": MODEL,
                    "stream": true,
                    "messages": [{"role": "user", "content": "novie private note"}]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        resp.bytes().await.unwrap()
    });

    assert!(
        wait_until(3000, || {
            let g = &gate;
            async move {
                let (_, b, _) = get_seats(g, &[("x-noevia-seats-token", SEATS)]).await;
                b["mode"] == "split"
                    && b["seats"][0]["whose"] == "him"
                    && b["seats"][1]["busy"] == true
                    && b["seats"][1]["phase"] == "writing"
                    && b["seats"][1]["whose"] == "novie"
            }
        })
        .await
    );

    // Release all three and verify:
    // - Non-ticketed passthrough bytes intact ("hi " + "there" + "[DONE]")
    // - Mode returns to "idle", tokPerS back to null, tokensKept retained (87025 on seat 0, 14025 on seat 1)
    // - Zero prompt/answer text leaked in snapshot
    let _ = rel0.send(true);
    let _ = rel1.send(true);
    let _ = rel2.send(true);

    let user_bytes = t_user.await.unwrap();
    let novie_bytes = t_novie.await.unwrap();
    let _wire_bytes = t_wire.await.unwrap();
    let novie_str = String::from_utf8_lossy(&novie_bytes);
    assert!(
        novie_str.contains("hi ") && novie_str.contains("there") && novie_str.contains("[DONE]"),
        "novie passthrough altered: {novie_str}"
    );
    assert!(String::from_utf8_lossy(&user_bytes).contains("[DONE]"));

    assert!(
        wait_until(3000, || {
            let g = &gate;
            async move {
                let (_, b, _) = get_seats(g, &[("x-noevia-seats-token", SEATS)]).await;
                b["mode"] == "idle"
                    && b["seats"][0]["tokensKept"] == 87_025
                    && b["seats"][1]["tokensKept"] == 14_025
            }
        })
        .await
    );

    let (_, final_snap, _) = get_seats(&gate, &[("x-noevia-seats-token", SEATS)]).await;
    let raw = final_snap.to_string();
    assert!(
        !raw.contains("secret")
            && !raw.contains("private")
            && !raw.contains("hello")
            && !raw.contains(MODEL)
    );
    assert!(final_snap["seats"][0]["tokPerS"].is_null());
    assert!(final_snap["seats"][1]["tokPerS"].is_null());
}

#[tokio::test]
async fn seats_events_sse_streams_transitions_and_caps_concurrent_feeds() {
    let engine = start_engine().await;
    // Cap concurrent seat SSE streams to 1 so second caller gets 503 feeds_full.
    let gate = start_gate(gate_cfg(&engine.url, Some(SEATS), 1)).await;

    // Unauthorized SSE rejected with 401
    let bad = client()
        .get(gate.url("/gate/v1/seats/events"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 401);

    // Open authorized SSE stream
    let mut resp = client()
        .get(gate.url("/gate/v1/seats/events"))
        .header("x-noevia-seats-token", SEATS)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/event-stream")
    );

    // Second concurrent SSE stream hits 503 feeds_full
    let over = client()
        .get(gate.url("/gate/v1/seats/events"))
        .header("x-noevia-seats-token", SEATS)
        .send()
        .await
        .unwrap();
    assert_eq!(over.status().as_u16(), 503);

    // Read initial event: seats (mode=idle)
    assert_eq!(
        resp.headers().get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        resp.headers().get("x-content-type-options").and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        resp.headers().get("x-accel-buffering").and_then(|v| v.to_str().ok()),
        Some("no")
    );
    assert!(resp.headers().get("access-control-allow-origin").is_none());

    let first = tokio::time::timeout(Duration::from_secs(2), resp.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first_str = String::from_utf8_lossy(&first);
    assert!(first_str.starts_with("event: seats\ndata: "), "{first_str}");
    let first_json: Value =
        serde_json::from_str(first_str.trim_start_matches("event: seats\ndata: ").trim()).unwrap();
    assert_eq!(first_json["mode"], "idle");
    assert_eq!(first_json["ctxTotal"], 262_144);

    // Wire slot 2 traffic must produce ZERO SSE events while stream is open.
    let w_resp = client()
        .post(gate.url("/v1/chat/completions"))
        .header("content-type", "application/json")
        .header("x-noevia-client", "t3-trial")
        .header("x-noevia-class", "background")
        .body(
            json!({
                "model": MODEL,
                "stream": true,
                "messages": [{"role": "user", "content": "wire-silent"}]
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(w_resp.status().as_u16(), 200);
    let _ = w_resp.bytes().await;
    let silence = tokio::time::timeout(Duration::from_millis(250), resp.chunk()).await;
    assert!(silence.is_err(), "SSE must not emit any event for wire slot 2 traffic");

    // Fire a user chat and confirm SSE emits a transition event (mode=single)
    let url_u = gate.url("/v1/chat/completions");
    let t_chat = tokio::spawn(async move {
        let r = client()
            .post(url_u)
            .header("content-type", "application/json")
            .header("x-noevia-class", "user")
            .header("x-noevia-class-token", USER)
            .body(
                json!({
                    "model": MODEL,
                    "stream": true,
                    "messages": [{"role": "user", "content": "ping"}]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        let _ = r.bytes().await;
    });

    let mut saw_single = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(Some(chunk))) =
            tokio::time::timeout(Duration::from_millis(500), resp.chunk()).await
        {
            let s = String::from_utf8_lossy(&chunk);
            if s.contains("\"mode\":\"single\"") && s.contains("\"whose\":\"him\"") {
                saw_single = true;
                break;
            }
        }
    }
    t_chat.await.unwrap();
    assert!(saw_single, "SSE stream did not emit mode=single transition");

    // Dropping the SSE response must release the seats_feeds permit so a new stream gets 200.
    drop(resp);
    let mut reconnected = false;
    for _ in 0..20 {
        let r = client()
            .get(gate.url("/gate/v1/seats/events"))
            .header("x-noevia-seats-token", SEATS)
            .send()
            .await
            .unwrap();
        if r.status().as_u16() == 200 {
            reconnected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(reconnected, "dropping SSE client did not release seats_feeds permit");
}

#[tokio::test]
async fn non_streaming_request_reports_reading_phase_and_security_headers() {
    let engine = start_engine().await;
    let (tx0, rx0) = watch::channel(false);
    engine.gates.holds.lock().unwrap().insert(0, rx0);
    let gate = start_gate(gate_cfg(&engine.url, Some(SEATS), 4)).await;

    let url_u = gate.url("/v1/chat/completions");
    let t_chat = tokio::spawn(async move {
        let r = client()
            .post(url_u)
            .header("content-type", "application/json")
            .header("x-noevia-class", "user")
            .header("x-noevia-class-token", USER)
            .body(
                json!({
                    "model": MODEL,
                    "stream": false,
                    "messages": [{"role": "user", "content": "secret-nonstream-prompt"}]
                })
                .to_string(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
        r.text().await.unwrap()
    });

    let mut saw_busy_reading = false;
    for _ in 0..40 {
        let resp = client()
            .get(gate.url("/gate/v1/seats"))
            .header("x-noevia-seats-token", SEATS)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
        assert_eq!(
            resp.headers().get("cache-control").and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            resp.headers().get("x-content-type-options").and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert!(resp.headers().get("access-control-allow-origin").is_none());
        let body_text = resp.text().await.unwrap();
        assert!(!body_text.contains("secret-nonstream"));
        let snap: Value = serde_json::from_str(&body_text).unwrap();
        if snap["seats"][0]["busy"] == true {
            assert_ne!(
                snap["seats"][0]["phase"], "idle",
                "busy seat must never report phase=idle: {snap}"
            );
            assert_eq!(snap["seats"][0]["phase"], "reading");
            assert_eq!(snap["seats"][0]["whose"], "him");
            saw_busy_reading = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let _ = tx0.send(true);
    let reply = t_chat.await.unwrap();
    assert!(reply.contains("secret-nonstream-reply"));
    assert!(saw_busy_reading, "did not observe busy+reading on non-streaming call");

    let mut saw_kept = false;
    for _ in 0..40 {
        let snap = json_of(
            client()
                .get(gate.url("/gate/v1/seats"))
                .header("x-noevia-seats-token", SEATS)
                .send()
                .await
                .unwrap(),
        )
        .await;
        if snap["seats"][0]["busy"] == false && snap["seats"][0]["tokensKept"] == 432 {
            saw_kept = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(saw_kept, "non-streaming completion did not record tokensKept=432");
}
