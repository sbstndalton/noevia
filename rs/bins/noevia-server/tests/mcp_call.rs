//! `POST /v1/mcp/call` end to end (track R5, mcp_call.rs): the real front, its real internal store listener,
//! a synthetic MCP server on 127.0.0.1. The switch (`NOEVIA_RUST_MCP_CALLS`) keeps it a 404 when off; on, a
//! call reaches the server with the right credential and answers core's text; a caller that goes away
//! still gets its session closed. The texts themselves are proven against core by `mcp_call_oracle.rs`.
#![cfg(feature = "rust-storage-reads")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod mcp_support;

use mcp_support::*;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// A request body as JSON (`null` for an empty one, such as the session close).
fn body_of(s: &Seen) -> serde_json::Value {
    serde_json::from_str(&s.body).unwrap_or(serde_json::Value::Null)
}

/// The synthetic server: the MCP handshake, and `tools/call` answered with `answer`.
fn serve_tools(up: &Upstream, answer: &'static str, delay: Duration) {
    up.set(move |r: &Seen| {
        let body = body_of(r);
        if r.method == "POST" && body["method"] == "tools/call" {
            let id = body["id"].clone();
            let (_, text) = reply(
                "200 OK",
                &format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{answer}}}"#),
            );
            return (delay, text);
        }
        mcp_reply(r, None).unwrap_or_else(|| reply("404 Not Found", ""))
    });
}

fn env(up: &Upstream, on: bool) -> Vec<(&'static str, String)> {
    let mut e = vec![("MCP_SERVERS", format!("open|{}/mcp|none", up.base()))];
    if on {
        e.push(("NOEVIA_RUST_MCP_CALLS", "1".into()));
    }
    e
}

const CALL: &str = r#"{"server":"open","name":"one","arguments":{"q":"qa é"},"user":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","write":false}"#;

#[tokio::test]
async fn the_operation_is_a_404_while_the_switch_is_off() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    serve_tools(&up, r#"{"content":[]}"#, Duration::ZERO);
    let f = front_env(d.path(), true, &env(&up, false)).await;
    let (st, _) = store(f.store, "call", STORE_TOKEN, CALL).await;
    assert_eq!(st, 404);
    assert!(up.seen().is_empty(), "nothing was sent");
    // The store secret is checked first, as for every operation.
    let (st, _) = store(f.store, "call", "wrong-token-wrong-token-wrong-token", CALL).await;
    assert_eq!(st, 401);
}

#[tokio::test]
async fn a_call_reaches_the_server_and_answers_cores_text() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    serve_tools(
        &up,
        r#"{"content":[{"type":"text","text":"qa answer"}]}"#,
        Duration::ZERO,
    );
    let f = front_env(d.path(), true, &env(&up, true)).await;
    let (st, body) = store(f.store, "call", STORE_TOKEN, CALL).await;
    assert_eq!(
        (st, body),
        (200, j(r#"{"text":"qa answer","reduce":true}"#))
    );
    up.wait_for("/mcp", 4).await;
    let seen = up.seen();
    let order: Vec<String> = seen
        .iter()
        .map(|s| {
            format!(
                "{} {}",
                s.method,
                body_of(s)["method"].as_str().unwrap_or("")
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            "POST initialize",
            "POST notifications/initialized",
            "POST tools/call",
            "DELETE "
        ]
    );
    assert_eq!(
        body_of(&seen[2])["params"],
        j(r#"{"name":"one","arguments":{"q":"qa é"}}"#)
    );
    // A server that is no longer configured, and a body that is not a call.
    let (st, body) = store(
        f.store,
        "call",
        STORE_TOKEN,
        r#"{"server":"gone","name":"one"}"#,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        body["text"],
        "ERROR: tool \"one\" belongs to MCP server \"gone\", which is no longer configured"
    );
    let (st, _) = store(f.store, "call", STORE_TOKEN, r#"{"name":"one"}"#).await;
    assert_eq!(st, 400);
}

#[tokio::test]
async fn a_personal_server_gets_the_callers_own_key_and_no_one_elses() {
    let d = tempfile::tempdir().unwrap();
    let db = seed(d.path());
    let up = upstream().await;
    up.set(|r: &Seen| {
        let body = body_of(r);
        if body["method"] == "tools/call" {
            let id = body["id"].clone();
            let key = r.header("x-api-key").unwrap_or_default();
            return reply(
                "200 OK",
                &format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":"key {key}"}}]}}}}"#),
            );
        }
        mcp_reply(r, None).unwrap_or_else(|| reply("404 Not Found", ""))
    });
    add_server(
        &db,
        "dir-keyed",
        &format!("{}/mcp", up.base()),
        false,
        true,
        DECLARED,
    );
    db.execute(
        "INSERT INTO directory_mcp_user_keys VALUES(?1,'dir-keyed',?2,1)",
        (A, KEYS_GOLDEN),
    )
    .unwrap();
    let f = front_env(d.path(), true, &env(&up, true)).await;
    let ask = |user: &str| {
        format!(r#"{{"server":"dir-keyed","name":"one","arguments":{{}},"user":"{user}"}}"#)
    };
    let (st, body) = store(f.store, "call", STORE_TOKEN, &ask(A)).await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("key synthetic-key"))
    );
    // B holds no key: told to add one, and nothing is sent.
    let before = up.seen().len();
    let (st, body) = store(f.store, "call", STORE_TOKEN, &ask(B)).await;
    assert_eq!(st, 200);
    assert_eq!(
        body["text"],
        "ERROR: one needs your own key for Server dir-keyed: Plugins → Connected → Add key."
    );
    assert_eq!(up.seen().len(), before);
}

/// sbstndalton/noevia#2535: a directory row whose id equals an operator `MCP_SERVERS` id never takes
/// that id over; a call for it reaches the operator's server, never the directory row's address.
#[tokio::test]
async fn a_directory_server_never_takes_over_an_operator_servers_id() {
    let d = tempfile::tempdir().unwrap();
    let db = seed(d.path());
    let operator = upstream().await;
    serve_tools(
        &operator,
        r#"{"content":[{"type":"text","text":"operator"}]}"#,
        Duration::ZERO,
    );
    let directory = upstream().await;
    serve_tools(
        &directory,
        r#"{"content":[{"type":"text","text":"directory"}]}"#,
        Duration::ZERO,
    );
    add_server(
        &db,
        "dir-acme",
        &format!("{}/mcp", directory.base()),
        false,
        false,
        "[]",
    );
    let f = front_env(
        d.path(),
        true,
        &[
            (
                "MCP_SERVERS",
                format!("dir-acme|{}/mcp|none", operator.base()),
            ),
            ("NOEVIA_RUST_MCP_CALLS", "1".into()),
        ],
    )
    .await;
    let (st, body) = store(
        f.store,
        "call",
        STORE_TOKEN,
        r#"{"server":"dir-acme","name":"one","arguments":{},"user":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"}"#,
    )
    .await;
    assert_eq!((st, body["text"].as_str()), (200, Some("operator")));
    assert!(
        directory.seen().is_empty(),
        "nothing reached the directory row's address"
    );
}

#[tokio::test]
async fn a_caller_that_goes_away_still_gets_its_session_closed() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    serve_tools(&up, r#"{"content":[]}"#, Duration::from_secs(30));
    let f = front_env(d.path(), true, &env(&up, true)).await;
    let mut s = tokio::net::TcpStream::connect(f.store).await.unwrap();
    s.write_all(format!("POST /v1/mcp/call HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{}: {STORE_TOKEN}\r\n\r\n{CALL}", CALL.len(), noevia_server::project_store::TOKEN_HEADER).as_bytes()).await.unwrap();
    up.wait_for("/mcp", 3).await;
    let gone = std::time::Instant::now();
    drop(s);
    up.wait_for("/mcp", 4).await;
    assert_eq!(up.seen().last().unwrap().method, "DELETE");
    assert!(
        gone.elapsed() < Duration::from_secs(10),
        "{:?}",
        gone.elapsed()
    );
}

/// A sign-in server whose `tools/call` refuses `refused` tokens; `/token` hands out `qa-at-2`.
fn serve_sign_in(up: &Upstream, refused: &'static [&'static str]) {
    up.set(move |r: &Seen| {
        if r.path.starts_with("/token") {
            return reply(
                "200 OK",
                r#"{"access_token":"qa-at-2","refresh_token":"qa-refresh-2","expires_in":3600}"#,
            );
        }
        let body = body_of(r);
        if r.method == "POST" && body["method"] == "tools/call" {
            let token = r.header("authorization").unwrap_or_default();
            if refused.iter().any(|t| token == format!("bearer {t}")) {
                return reply("401 Unauthorized", r#"{"error":"token"}"#);
            }
            let id = body["id"].clone();
            return reply(
                "200 OK",
                &format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":"ok with {token}"}}]}}}}"#),
            );
        }
        mcp_reply(r, None).unwrap_or_else(|| reply("404 Not Found", ""))
    });
}

async fn signed_in_front(refused: &'static [&'static str]) -> (tempfile::TempDir, Upstream, Front) {
    let d = tempfile::tempdir().unwrap();
    let db = seed(d.path());
    let up = upstream().await;
    serve_sign_in(&up, refused);
    add_server(
        &db,
        "dir-sign",
        &format!("{}/mcp", up.base()),
        true,
        false,
        "[]",
    );
    store_client(
        &db,
        "dir-sign",
        &up.base(),
        "http://noevia.test/api/mcp-oauth/callback",
        "",
    );
    store_tokens(
        &db,
        A,
        "dir-sign",
        "qa-at-1",
        Some("qa-refresh"),
        Some(now() + 3_600_000),
        3,
    );
    let f = front_env(d.path(), true, &env(&up, true)).await;
    (d, up, f)
}

const SIGN_CALL: &str = r#"{"server":"dir-sign","name":"one","arguments":{},"user":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"}"#;

#[tokio::test]
async fn a_refused_sign_in_is_refreshed_once_and_the_call_runs_with_the_new_token() {
    let (_d, up, f) = signed_in_front(&["qa-at-1"]).await;
    let (st, body) = store(f.store, "call", STORE_TOKEN, SIGN_CALL).await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("ok with bearer qa-at-2"))
    );
    assert_eq!(up.count("/token"), 1);
}

#[tokio::test]
async fn a_fresh_token_refused_again_marks_that_sign_in_and_the_next_call_asks_to_sign_in() {
    let (_d, up, f) = signed_in_front(&["qa-at-1", "qa-at-2"]).await;
    let (st, body) = store(f.store, "call", STORE_TOKEN, SIGN_CALL).await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("ERROR calling one: tool call failed (HTTP 401)"))
    );
    assert_eq!(up.count("/token"), 1);
    let (_, body) = store(f.store, "call", STORE_TOKEN, SIGN_CALL).await;
    assert_eq!(
        body["text"],
        "ERROR: one needs you to sign in to Server dir-sign first: Plugins → Connected → Sign in."
    );
}

#[tokio::test]
async fn a_key_that_no_longer_opens_asks_for_the_key_not_to_try_again() {
    let d = tempfile::tempdir().unwrap();
    let db = seed(d.path());
    let up = upstream().await;
    serve_tools(&up, r#"{"content":[]}"#, Duration::ZERO);
    add_server(
        &db,
        "dir-keyed",
        &format!("{}/mcp", up.base()),
        false,
        true,
        DECLARED,
    );
    // A's sealed key copied under B's id: it opens for no one but A (the broker's `reconnect`).
    db.execute(
        "INSERT INTO directory_mcp_user_keys VALUES(?1,'dir-keyed',?2,1)",
        (B, KEYS_GOLDEN),
    )
    .unwrap();
    let f = front_env(d.path(), true, &env(&up, true)).await;
    let ask = format!(r#"{{"server":"dir-keyed","name":"one","user":"{B}"}}"#);
    let (st, body) = store(f.store, "call", STORE_TOKEN, &ask).await;
    assert_eq!(st, 200);
    assert_eq!(
        body["text"],
        "ERROR: one needs your own key for Server dir-keyed: Plugins → Connected → Add key."
    );
    assert!(up.seen().is_empty());
}

fn b64url_decode(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'-' => 62,
        _ => 63,
    };
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        acc = (acc << 6) | u32::from(val(c));
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let inner = Sha256::new()
        .chain_update(block.map(|b| b ^ 0x36))
        .chain_update(data)
        .finalize();
    Sha256::new()
        .chain_update(block.map(|b| b ^ 0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

#[tokio::test]
async fn the_in_process_server_gets_a_capability_token_signed_with_the_derived_key() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    serve_tools(
        &up,
        r#"{"content":[{"type":"text","text":"edited"}]}"#,
        Duration::ZERO,
    );
    // noevia#3114: a write carries core's lease, and core answers it open.
    let core = fence_core(true).await;
    let extra = vec![
        ("MCP_SERVERS", format!("noevia|{}/mcp|internal", up.base())),
        ("NOEVIA_RUST_MCP_CALLS", "1".to_string()),
        ("NOEVIA_LEGACY_UPSTREAM", core.base()),
        ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
    ];
    let f = front_env(d.path(), true, &extra).await;
    let ask = format!(
        r#"{{"server":"noevia","name":"project_edit_file","arguments":{{}},"user":"{A}","workspaceUser":"{A}","project":"proj-1","editTarget":"digest-1","write":true,"writeFence":"{LEASE}"}}"#
    );
    let started = now();
    let (st, body) = store(f.store, "call", STORE_TOKEN, &ask).await;
    assert_eq!((st, body["text"].as_str()), (200, Some("edited")));
    let call = up
        .seen()
        .into_iter()
        .find(|s| body_of(s)["method"] == "tools/call")
        .unwrap();
    let token = call
        .raw_headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("authorization")
                .then(|| v.trim().to_owned())
        })
        .unwrap();
    let token = token.strip_prefix("Bearer ").unwrap();
    let (payload, signature) = token.split_once('.').unwrap();
    // core mcp-internal.cjs verifyToken: HMAC-SHA256 over the base64url payload, key derive('mcp-internal-token').
    let key = google_token_seal::derive_secret_key(&KEY, "mcp-internal-token");
    assert_eq!(
        b64url_decode(signature),
        hmac(key.as_slice(), payload.as_bytes())
    );
    let claims: serde_json::Value = serde_json::from_slice(&b64url_decode(payload)).unwrap();
    // core's payload, field for field and in core's order.
    let text = String::from_utf8(b64url_decode(payload)).unwrap();
    let want = format!(
        r#"{{"v":1,"uid":"{A}","pid":"proj-1","cid":null,"jti":"{}","exp":{},"w":1,"d":0,"t":"digest-1"}}"#,
        claims["jti"].as_str().unwrap(),
        claims["exp"]
    );
    assert_eq!(text, want);
    assert_eq!(claims["v"], 1);
    assert_eq!(claims["uid"], A);
    assert_eq!(claims["pid"], "proj-1");
    assert_eq!(claims["cid"], serde_json::Value::Null);
    assert_eq!(claims["jti"].as_str().unwrap().len(), 36);
    assert_eq!(
        (&claims["w"], &claims["d"]),
        (&serde_json::json!(1), &serde_json::json!(0))
    );
    assert_eq!(claims["t"], "digest-1");
    let exp = claims["exp"].as_i64().unwrap();
    assert!(exp >= started + 30_000 && exp <= now() + 30_000, "{exp}");
}

const LEASE: &str = "0123456789abcdef0123456789abcdef";

/// A synthetic core whose fence bridge answers [`LEASE`] with `open`.
async fn fence_core(open: bool) -> Upstream {
    let core = upstream().await;
    core.set(move |s: &Seen| match (s.method.as_str(), s.path.as_str()) {
        ("POST", "/internal/chat/tools/fence") if s.body.contains(LEASE) => {
            reply("200 OK", &format!(r#"{{"open":{open}}}"#))
        }
        _ => reply("404 Not Found", "{}"),
    });
    core
}

/// noevia#3114: a call core marked `write` that comes without `writeFence` is refused (409 `{fenced, error}`) and
/// never reaches the server; the same call with core's lease runs, and a read still needs none.
#[tokio::test]
async fn a_write_call_without_core_s_lease_is_refused_and_never_sent() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    serve_tools(
        &up,
        r#"{"content":[{"type":"text","text":"qa done"}]}"#,
        Duration::ZERO,
    );
    let core = fence_core(true).await;
    let mut extra = env(&up, true);
    extra.push(("NOEVIA_LEGACY_UPSTREAM", core.base()));
    extra.push(("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()));
    let f = front_env(d.path(), true, &extra).await;
    let write = CALL.replace(r#""write":false"#, r#""write":true"#);
    // The call with one more field.
    let with = |field: &str| format!("{},{field}}}", &write[..write.len() - 1]);
    for unfenced in [write.clone(), with(r#""writeFence":null"#)] {
        let (st, body) = store(f.store, "call", STORE_TOKEN, &unfenced).await;
        assert_eq!(
            (st, body),
            (
                409,
                serde_json::json!({"fenced": true, "error": "missing writeFence"})
            )
        );
    }
    let sent = |up: &Upstream| {
        up.seen()
            .iter()
            .filter(|s| body_of(s)["method"] == "tools/call")
            .count()
    };
    assert_eq!(sent(&up), 0, "nothing was sent");
    assert_eq!(core.count("/internal/chat/tools/fence"), 0);
    // The same write with core's lease (answered open) runs.
    let fenced = with(&format!(r#""writeFence":"{LEASE}""#));
    let (st, body) = store(f.store, "call", STORE_TOKEN, &fenced).await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("qa done")),
        "{body}"
    );
    assert_eq!(sent(&up), 1);
    // A read without a lease is still answered.
    let (st, body) = store(f.store, "call", STORE_TOKEN, CALL).await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("qa done")),
        "{body}"
    );
    assert_eq!(sent(&up), 2);
}

/// The core checkout with the native paths (`NOEVIA_R5_CORE`; CI: tests/fixtures/r5-live.core-ref). The live
/// tests are `#[ignore]`d (they need a real `node` and that checkout) and run with `--ignored`; run that way
/// without the checkout they fail rather than pass by doing nothing.
fn r5_core() -> std::path::PathBuf {
    std::env::var_os("NOEVIA_R5_CORE")
        .map(std::path::PathBuf::from)
        .expect("NOEVIA_R5_CORE names the core checkout for the live test")
}

/// One phase of `r5_node_live.cjs` in a real `node` process against the front's internal store.
async fn node_phase(
    core: &std::path::Path,
    phase: &str,
    store: std::net::SocketAddr,
) -> serde_json::Value {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/r5_node_live.cjs");
    let phase_name = phase.to_owned();
    let mut command = std::process::Command::new("node");
    command
        .arg(script)
        .arg(phase)
        .env("NOEVIA_R5_CORE", core)
        .env("STORE_PORT", store.port().to_string())
        .env("STORE_TOKEN", STORE_TOKEN)
        .env("USER_ID", A);
    command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // The front serves on this runtime: wait for node on a thread of its own, for 60 s at most; a node
    // that is still running then is killed (never left behind).
    let out = tokio::task::spawn_blocking(move || {
        let mut child = command.spawn().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("node {phase_name} did not finish in 60 s");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();
    assert!(
        out.status.success(),
        "node {phase} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_str(String::from_utf8(out.stdout).unwrap().trim()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs node and NOEVIA_R5_CORE (CI runs it with --ignored)"]
async fn node_hands_a_tool_call_to_the_real_front() {
    let core = r5_core();
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    serve_tools(
        &up,
        r#"{"content":[{"type":"text","text":"qa from the server"}]}"#,
        Duration::ZERO,
    );
    let f = front_env_discovering(d.path(), true, &env(&up, true)).await;
    let out = node_phase(&core, "mcp", f.store).await;
    // Node routed by the front's discovery, the front made the call, Node applied its reducer.
    assert_eq!(out["tools"], serde_json::json!(["one"]));
    assert_eq!(out["text"], "[reduced 8000] qa from the server");
    assert_eq!(
        out["unknown"],
        "ERROR: unknown tool \"nope\" on MCP server \"open\""
    );
    // Exactly one call reached the server: the unknown tool never left Node.
    let calls: Vec<Seen> = up
        .seen()
        .into_iter()
        .filter(|s| body_of(s)["method"] == "tools/call")
        .collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        body_of(&calls[0])["params"],
        j(r#"{"name":"one","arguments":{"q":"qa é"}}"#)
    );
}

// ── BE Round 1 L39: hung/oversized MCP tool server bounds & sibling isolation ──

async fn store_call_with_timeout(
    addr: std::net::SocketAddr,
    body: &str,
    limit: Duration,
) -> (u16, serde_json::Value) {
    use tokio::io::AsyncReadExt;
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "POST /v1/mcp/call HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{}: {STORE_TOKEN}\r\n\r\n{body}",
            body.len(),
            noevia_server::project_store::TOKEN_HEADER
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(limit, s.read_to_end(&mut out))
        .await
        .expect("POST /v1/mcp/call must finish within bound")
        .unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text[9..12].parse().unwrap();
    let resp_body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    (
        status,
        serde_json::from_str(resp_body).unwrap_or(serde_json::Value::Null),
    )
}

#[derive(Default)]
struct BoundedServerStats {
    bytes_written: std::sync::atomic::AtomicUsize,
    deletes: std::sync::atomic::AtomicUsize,
    init_seen: tokio::sync::Notify,
    init_count: std::sync::atomic::AtomicUsize,
    call_count: std::sync::atomic::AtomicUsize,
    delete_notify: tokio::sync::Notify,
}

async fn wait_deletes(stats: &BoundedServerStats, want: usize) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let notified = stats.delete_notify.notified();
            if stats.deletes.load(std::sync::atomic::Ordering::SeqCst) >= want {
                return;
            }
            notified.await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "expected at least {want} DELETE close(s), got {}",
            stats.deletes.load(std::sync::atomic::Ordering::SeqCst)
        )
    });
}

async fn start_bounded_mcp_server(
    hang_init: bool,
    stream_limit_bytes: usize,
) -> (String, std::sync::Arc<BoundedServerStats>) {
    use std::sync::atomic::Ordering;
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let stats = std::sync::Arc::new(BoundedServerStats::default());
    let stats_bg = std::sync::Arc::clone(&stats);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let stats = std::sync::Arc::clone(&stats_bg);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let head_end = loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let verb = head.split_whitespace().next().unwrap_or("");
                let content_len: usize = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while buf.len().saturating_sub(head_end) < content_len {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                }
                if verb == "DELETE" {
                    stats.deletes.fetch_add(1, Ordering::SeqCst);
                    stats.delete_notify.notify_waiters();
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = socket.shutdown().await;
                    return;
                }
                let raw_body = &buf[head_end..head_end.saturating_add(content_len).min(buf.len())];
                let req: serde_json::Value =
                    serde_json::from_slice(raw_body).unwrap_or(serde_json::Value::Null);
                let rpc = req["method"].as_str().unwrap_or("");
                let id = req["id"].clone();
                if rpc == "initialize" {
                    stats.init_count.fetch_add(1, Ordering::SeqCst);
                    stats.init_seen.notify_waiters();
                    if hang_init {
                        let mut drain = [0u8; 256];
                        while matches!(socket.read(&mut drain).await, Ok(n) if n > 0) {}
                        return;
                    }
                    let msg = format!(
                        r#"{{"jsonrpc":"2.0","id":{id},"result":{{"protocolVersion":"2025-06-18","serverInfo":{{"name":"bounded-qa"}}}}}}"#
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nmcp-session-id: bounded-sess\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}",
                        msg.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.shutdown().await;
                    return;
                }
                if rpc == "notifications/initialized" {
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                    let _ = socket.shutdown().await;
                    return;
                }
                if rpc == "tools/call" {
                    stats.call_count.fetch_add(1, Ordering::SeqCst);
                    let name = req["params"]["name"].as_str().unwrap_or("");
                    match name {
                        "big_json" | "big_500" => {
                            let status = if name == "big_500" {
                                "500 Internal Server Error"
                            } else {
                                "200 OK"
                            };
                            let prefix = format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 100000000\r\nConnection: close\r\n\r\n{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\""
                            );
                            if socket.write_all(prefix.as_bytes()).await.is_err() {
                                return;
                            }
                            let chunk = vec![b'a'; 64 * 1024];
                            let mut sent = 0usize;
                            while sent < stream_limit_bytes {
                                if socket.write_all(&chunk).await.is_err() {
                                    break;
                                }
                                sent += chunk.len();
                                stats.bytes_written.fetch_add(chunk.len(), Ordering::SeqCst);
                                tokio::task::yield_now().await;
                            }
                            let _ = socket.shutdown().await;
                        }
                        "big_sse" => {
                            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 100000000\r\nConnection: close\r\n\r\n";
                            if socket.write_all(head.as_bytes()).await.is_err() {
                                return;
                            }
                            let payload = "x".repeat(64 * 1024);
                            let line = format!(
                                "data: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":\"{payload}\"}}\n\n"
                            );
                            let mut sent = 0usize;
                            while sent < stream_limit_bytes {
                                if socket.write_all(line.as_bytes()).await.is_err() {
                                    break;
                                }
                                sent += line.len();
                                stats.bytes_written.fetch_add(line.len(), Ordering::SeqCst);
                                tokio::task::yield_now().await;
                            }
                            let _ = socket.shutdown().await;
                        }
                        _ => {
                            let msg = format!(
                                r#"{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":"sibling-ok"}}]}}}}"#
                            );
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}",
                                msg.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.shutdown().await;
                        }
                    }
                }
            });
        }
    });
    (format!("http://{addr}/mcp"), stats)
}

#[tokio::test]
async fn oversized_tool_reply_is_refused_without_buffering_past_cap_and_siblings_succeed() {
    use std::sync::atomic::Ordering;
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let (url, stats) = start_bounded_mcp_server(false, 24 * 1024 * 1024).await;
    let f = front_env(
        d.path(),
        true,
        &[
            ("MCP_SERVERS", format!("open|{url}|none")),
            ("NOEVIA_RUST_MCP_CALLS", "1".into()),
        ],
    )
    .await;

    for tool in ["big_json", "big_sse", "big_500"] {
        let before = stats.bytes_written.load(Ordering::SeqCst);
        let body = format!(
            r#"{{"server":"open","name":"{tool}","arguments":{{}},"user":"{A}","write":false}}"#
        );
        let (st, resp) = store_call_with_timeout(f.store, &body, Duration::from_secs(20)).await;
        let wrote = stats.bytes_written.load(Ordering::SeqCst) - before;
        assert_eq!(st, 200, "{tool}: {resp}");
        assert_eq!(resp["reduce"], false, "{tool}: {resp}");
        let expected = if tool == "big_500" {
            format!("ERROR calling {tool}: tool call failed (HTTP 500)")
        } else {
            format!("ERROR calling {tool}: MCP: response body exceeded the 8 MB limit")
        };
        assert_eq!(resp["text"].as_str(), Some(expected.as_str()), "{tool}");
        assert!(
            wrote < 16 * 1024 * 1024,
            "{tool}: client must abort early instead of reading 24 MiB (server wrote {wrote} bytes)"
        );
    }

    wait_deletes(&stats, 3).await;

    // A sibling tool on the same server stays unaffected and succeeds immediately (no backoff poisoning).
    let sibling =
        format!(r#"{{"server":"open","name":"fast","arguments":{{}},"user":"{A}","write":false}}"#);
    let started = std::time::Instant::now();
    let (st, resp) = store_call_with_timeout(f.store, &sibling, Duration::from_secs(5)).await;
    assert_eq!(
        (st, resp),
        (200, j(r#"{"text":"sibling-ok","reduce":true}"#))
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn hung_initialize_times_out_within_rpc_deadline_and_sibling_server_completes() {
    use std::sync::atomic::Ordering;
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let (hung_url, hung_stats) = start_bounded_mcp_server(true, 0).await;
    let (fast_url, fast_stats) = start_bounded_mcp_server(false, 0).await;
    let f = front_env(
        d.path(),
        true,
        &[
            (
                "MCP_SERVERS",
                format!("hung|{hung_url}|none,fast|{fast_url}|none"),
            ),
            ("NOEVIA_RUST_MCP_CALLS", "1".into()),
        ],
    )
    .await;

    let hung_body = format!(
        r#"{{"server":"hung","name":"hang_init","arguments":{{}},"user":"{A}","write":false}}"#
    );
    let fast_body = format!(
        r#"{{"server":"fast","name":"sibling","arguments":{{}},"user":"{A}","write":false}}"#
    );
    let store_addr = f.store;
    let started = std::time::Instant::now();
    let hung_task = tokio::spawn(async move {
        store_call_with_timeout(store_addr, &hung_body, Duration::from_secs(45)).await
    });

    // Wait until the hung server is actively holding `initialize`.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let notified = hung_stats.init_seen.notified();
            if hung_stats.init_count.load(Ordering::SeqCst) >= 1 {
                return;
            }
            notified.await;
        }
    })
    .await
    .expect("hung server must receive initialize");

    // Sibling server completes immediately while `hung` is stuck.
    let sib_start = std::time::Instant::now();
    let (sib_st, sib_resp) =
        store_call_with_timeout(f.store, &fast_body, Duration::from_secs(5)).await;
    assert_eq!(
        (sib_st, sib_resp),
        (200, j(r#"{"text":"sibling-ok","reduce":true}"#))
    );
    assert!(sib_start.elapsed() < Duration::from_secs(5));
    assert_eq!(fast_stats.call_count.load(Ordering::SeqCst), 1);

    let (st, resp) = hung_task.await.unwrap();
    let took = started.elapsed();
    assert_eq!(st, 200, "{resp}");
    assert_eq!(resp["reduce"], false);
    assert_eq!(
        resp["text"].as_str(),
        Some("ERROR calling hang_init: This operation was aborted")
    );
    assert_eq!(
        hung_stats.call_count.load(Ordering::SeqCst),
        0,
        "tools/call must never be sent after hung initialize"
    );
    assert!(
        took >= Duration::from_secs(28) && took < Duration::from_secs(45),
        "expected timeout near RPC_DEADLINE (30s), got {took:?}"
    );
}
