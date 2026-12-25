//! `POST /v1/gdrive/tool` and `/target` end to end (track R5, gdrive_tools.rs): the real front and its
//! internal store listener, the real token broker over a sealed account file, a synthetic Google (token and
//! Drive API) on 127.0.0.1. The switch (`NOEVIA_RUST_DRIVE_TOOLS`) keeps both a 404 when off; on, a tool
//! reaches Drive with the account's access token, and the read-before-update gate holds across calls. The
//! texts themselves are proven against core by `gdrive_tools_oracle.rs`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod gdrive_support;

use gdrive_support::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

// The golden account file of tests/gdrive.rs (core's gdrive.cjs sealer, key [7;32]) for account A.
const NODE_FILE: &str = "AQIDBAUGBwgJCgsMgIgxgDi+UwWrjb2pgZHTVk5Oe2S+sxp0cQhofG56mOyqJu4MKObbx2YjiOIp95XFlLRpoFsgDgJ1/IeS38BvXz/+MZVPwozLiOOvRCG99kgyZhbaVBN47NmtMEBpqgbKbH3pg0zMV/11xgL0BXiHW9DA/DYPs9ifgguMcyvGCrLfU3M/fg5aQqY2xrOOpQtYrhaJqw43qj4B6g==";

const FILE: &str =
    r#"{"id":"f1","name":"QA f1.txt","mimeType":"text/plain","size":"5","version":"7"}"#;

/// The synthetic Google. Refresh number N hands out `access-N`, except that refreshes past `grants`
/// answer `invalid_grant`. File `deny` refuses every token.
fn google_with(up: &Upstream, grants: usize) -> Arc<AtomicUsize> {
    let refreshes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&refreshes);
    up.set(move |r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match (r.method.as_str(), path) {
            ("POST", "/token") => {
                let n = counted.fetch_add(1, Ordering::SeqCst) + 1;
                if n > grants {
                    return reply("400 Bad Request", r#"{"error":"invalid_grant"}"#);
                }
                reply(
                    "200 OK",
                    &format!(r#"{{"access_token":"access-{n}","expires_in":3600}}"#),
                )
            }
            ("GET", "/drive/v3/files/deny") => reply("401 Unauthorized", "{}"),
            ("GET", "/drive/v3/files") => reply("200 OK", &format!(r#"{{"files":[{FILE}]}}"#)),
            ("GET", "/drive/v3/files/f1") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nqa ok".to_vec(),
            ),
            ("GET", "/drive/v3/files/f1") => reply("200 OK", FILE),
            ("PATCH", "/upload/drive/v3/files/f1") => reply(
                "200 OK",
                r#"{"id":"f1","name":"QA f1.txt","mimeType":"text/plain","version":"8"}"#,
            ),
            _ => reply("404 Not Found", ""),
        }
    });
    refreshes
}

fn google(up: &Upstream) {
    google_with(up, usize::MAX);
}

async fn connected_front(on: bool) -> (tempfile::TempDir, Upstream, Front) {
    connected_front_with(on, &[]).await
}

async fn connected_front_with(
    on: bool,
    more: &[(&str, String)],
) -> (tempfile::TempDir, Upstream, Front) {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    google(&up);
    let dir = d.path().join("google-drive-users");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{A}.sealed")), NODE_FILE).unwrap();
    let mut extra = if on {
        vec![("NOEVIA_RUST_DRIVE_TOOLS", "1".to_string())]
    } else {
        Vec::new()
    };
    extra.extend(more.iter().cloned());
    let f = front(d.path(), &up.base(), &extra).await;
    (d, up, f)
}

fn tool(name: &str, args: &str, exchange: &str) -> String {
    format!(
        r#"{{"user":"{A}","admin":false,"name":"{name}","arguments":{args},"exchangeKey":"{exchange}","cap":8000}}"#
    )
}

#[tokio::test]
async fn both_operations_are_404s_while_the_switch_is_off() {
    let (_d, up, f) = connected_front(false).await;
    let (st, _) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_list_recent", "{}", "x"),
    )
    .await;
    assert_eq!(st, 404);
    let (st, _) = store(
        f.store,
        "gdrive/target",
        STORE_TOKEN,
        &tool("drive_trash_file", r#"{"fileId":"f1"}"#, "x"),
    )
    .await;
    assert_eq!(st, 404);
    assert!(up.seen().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_tool_reaches_drive_with_the_accounts_token_and_an_update_needs_a_full_read_in_this_exchange(
) {
    // noevia#3114: a write carries core's lease (answered open here).
    let core = fence_core().await;
    let (_d, up, f) = connected_front_with(
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", core.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
        ],
    )
    .await;
    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_search_files", r#"{"query":"qa"}"#, "ex-1"),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(
        body["text"],
        "Found 1:\n- QA f1.txt (id f1) · text/plain · 5 bytes"
    );
    let list = up
        .seen()
        .into_iter()
        .find(|s| s.path.starts_with("/drive/v3/files?"))
        .unwrap();
    assert!(
        list.headers.contains("authorization: bearer access-1"),
        "{}",
        list.headers
    );
    // An update before a read is refused; after a full read in the same exchange it runs.
    let update = fenced(tool(
        "drive_update_file",
        r#"{"fileId":"f1","content":"qa new"}"#,
        "ex-1",
    ));
    let (_, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &update).await;
    assert!(
        body["text"]
            .as_str()
            .unwrap()
            .starts_with("ERROR: drive_update_file replaces the whole file"),
        "{body}"
    );
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"f1"}"#, "ex-1"),
    )
    .await;
    assert_eq!(body["text"], "QA f1.txt:\nqa ok");
    let (_, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &update).await;
    assert_eq!(body["text"], "Updated QA f1.txt (id f1).");
    let patch = up.seen().into_iter().find(|s| s.method == "PATCH").unwrap();
    assert_eq!(patch.body, "qa new");
    assert!(patch
        .headers
        .contains("content-type: text/plain; charset=utf-8"));
    // Another exchange has read nothing.
    let other = fenced(tool(
        "drive_update_file",
        r#"{"fileId":"f1","content":"x"}"#,
        "ex-2",
    ));
    let (_, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &other).await;
    assert!(body["text"]
        .as_str()
        .unwrap()
        .starts_with("ERROR: drive_update_file replaces the whole file"));
}

const LEASE: &str = "0123456789abcdef0123456789abcdef";

/// `body` with core's lease [`LEASE`].
fn fenced(body: String) -> String {
    format!(r#"{},"writeFence":"{LEASE}"}}"#, &body[..body.len() - 1])
}

/// A synthetic core whose fence bridge answers [`LEASE`] open.
async fn fence_core() -> Upstream {
    let core = upstream().await;
    core.set(|s| match (s.method.as_str(), s.path.as_str()) {
        ("POST", "/internal/chat/tools/fence") if s.body.contains(LEASE) => {
            reply("200 OK", r#"{"open":true}"#)
        }
        _ => reply("404 Not Found", "{}"),
    });
    core
}

/// noevia#3114: a Drive write tool that comes without core's `writeFence` is refused (409 `{fenced, error}`) before
/// any request to Google; a read still needs none.
#[tokio::test]
async fn a_drive_write_without_core_s_lease_is_refused_and_never_sent() {
    let (_d, up, f) = connected_front(true).await;
    for name in ["drive_update_file", "drive_create_file", "drive_trash_file"] {
        let unfenced = tool(
            name,
            r#"{"fileId":"f1","name":"QA","content":"qa"}"#,
            "ex-m",
        );
        let null = format!(r#"{},"writeFence":null}}"#, &unfenced[..unfenced.len() - 1]);
        for body in [unfenced, null] {
            let (st, answer) = store(f.store, "gdrive/tool", STORE_TOKEN, &body).await;
            assert_eq!(
                (st, answer.clone()),
                (409, j(r#"{"fenced":true,"error":"missing writeFence"}"#)),
                "{name}: {answer}"
            );
        }
    }
    assert!(up.seen().is_empty(), "nothing was sent to Google");
    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"f1"}"#, "ex-m"),
    )
    .await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("QA f1.txt:\nqa ok"))
    );
}

/// noevia-rs#566: a write carrying core's `writeFence` lease reaches Drive only while core answers the lease open,
/// asked after the token await right before the PATCH. Closed (a revoke, an expiry, a newer turn in core), nothing
/// is sent and the route answers 409 `{fenced: true}`; a front that cannot ask core sends nothing either.
#[tokio::test]
async fn a_fenced_update_is_sent_only_while_core_holds_its_fence_open() {
    let core = upstream().await;
    let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let answer = Arc::clone(&open);
    core.set(move |s| match (s.method.as_str(), s.path.as_str()) {
        ("POST", "/internal/chat/tools/fence") if s.body.contains(LEASE) => reply(
            "200 OK",
            &format!(r#"{{"open":{}}}"#, answer.load(Ordering::SeqCst)),
        ),
        _ => reply("404 Not Found", "{}"),
    });
    let (_d, up, f) = connected_front_with(
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", core.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
        ],
    )
    .await;
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"f1"}"#, "ex-f"),
    )
    .await;
    assert_eq!(body["text"], "QA f1.txt:\nqa ok");
    let fenced = format!(
        r#"{{"user":"{A}","admin":false,"name":"drive_update_file","arguments":{{"fileId":"f1","content":"qa fenced"}},"exchangeKey":"ex-f","cap":8000,"writeFence":"{LEASE}"}}"#
    );
    let (st, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &fenced).await;
    assert_eq!((st, body.clone()), (409, j(r#"{"fenced":true}"#)), "{body}");
    assert_eq!(
        core.count("/internal/chat/tools/fence"),
        1,
        "asked once, before the PATCH"
    );
    assert!(
        !up.seen().iter().any(|s| s.method == "PATCH"),
        "nothing was written"
    );
    // Open again: the same write is sent.
    open.store(true, Ordering::SeqCst);
    let (st, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &fenced).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "Updated QA f1.txt (id f1).");
    assert_eq!(up.seen().iter().filter(|s| s.method == "PATCH").count(), 1);
    // A malformed lease is refused before anything is sent.
    let bad = fenced.replace(LEASE, "not-a-lease");
    let (st, _) = store(f.store, "gdrive/tool", STORE_TOKEN, &bad).await;
    assert_eq!(st, 400);
}

/// noevia-rs#566 (review: bind the fence to transport dispatch): a write asks the fence as its body is written, so
/// after DNS and the connection; a revoke landing while it connects still stops it. The read before it (open)
/// is checked before its send; the PATCH's ask finds its connection already accepted, and Drive never gets a
/// whole PATCH. An empty body is chunked, so it too is never complete without the ask.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoke_while_the_write_connects_sends_no_whole_write() {
    let core = upstream().await;
    let google: Arc<std::sync::Mutex<Option<Upstream>>> = Arc::default();
    let asks: Arc<std::sync::Mutex<Vec<bool>>> = Arc::default();
    let closed_from = Arc::new(AtomicUsize::new(2));
    let (g, log, from) = (
        Arc::clone(&google),
        Arc::clone(&asks),
        Arc::clone(&closed_from),
    );
    core.set(move |s| match (s.method.as_str(), s.path.as_str()) {
        ("POST", "/internal/chat/tools/fence") if s.body.contains(LEASE) => {
            // Whether a Drive connection is up that has not yet carried a whole request.
            let connected = g
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|up| up.accepted() > up.seen().len());
            let mut log = log.lock().unwrap();
            log.push(connected);
            let open = log.len() < from.load(Ordering::SeqCst);
            reply("200 OK", &format!(r#"{{"open":{open}}}"#))
        }
        _ => reply("404 Not Found", "{}"),
    });
    let (_d, up, f) = connected_front_with(
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", core.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
        ],
    )
    .await;
    *google.lock().unwrap() = Some(up.clone());
    for content in ["qa connect", ""] {
        // Read first (the read-before-update gate), each time: the update before moved the version on.
        let (_, body) = store(
            f.store,
            "gdrive/tool",
            STORE_TOKEN,
            &tool("drive_read_file", r#"{"fileId":"f1"}"#, "ex-c"),
        )
        .await;
        assert_eq!(body["text"], "QA f1.txt:\nqa ok");
        let whole_patches = || {
            up.seen()
                .iter()
                .filter(|s| s.method == "PATCH" && s.complete)
                .count()
        };
        let before = whole_patches();
        asks.lock().unwrap().clear();
        closed_from.store(2, Ordering::SeqCst);
        let fenced = format!(
            r#"{{"user":"{A}","admin":false,"name":"drive_update_file","arguments":{{"fileId":"f1","content":"{content}"}},"exchangeKey":"ex-c","cap":8000,"writeFence":"{LEASE}"}}"#
        );
        let (st, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &fenced).await;
        assert_eq!(
            (st, body.clone()),
            (409, j(r#"{"fenced":true}"#)),
            "{content:?} {body}"
        );
        assert_eq!(
            *asks.lock().unwrap(),
            vec![false, true],
            "{content:?}: the read asked before connecting, the write once connected"
        );
        assert_eq!(
            whole_patches(),
            before,
            "{content:?}: Drive never got a whole PATCH"
        );
        // Open, the same write arrives whole.
        asks.lock().unwrap().clear();
        closed_from.store(usize::MAX, Ordering::SeqCst);
        let (st, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &fenced).await;
        assert_eq!(st, 200, "{content:?} {body}");
        let whole = up
            .seen()
            .into_iter()
            .filter(|s| s.method == "PATCH" && s.complete)
            .collect::<Vec<_>>();
        assert_eq!(whole.last().map(|s| s.body.contains(content)), Some(true));
        assert_eq!(asks.lock().unwrap().len(), 2, "{content:?}: read + write");
    }
    assert_eq!(
        up.seen()
            .iter()
            .filter(|s| s.method == "PATCH" && s.complete)
            .count(),
        2
    );
}

/// Without a bridge to core, a fenced write is never sent.
#[tokio::test]
async fn a_fenced_update_without_core_is_not_sent() {
    let (_d, up, f) = connected_front(true).await;
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"f1"}"#, "ex-n"),
    )
    .await;
    assert_eq!(body["text"], "QA f1.txt:\nqa ok");
    let fenced = format!(
        r#"{{"user":"{A}","admin":false,"name":"drive_update_file","arguments":{{"fileId":"f1","content":"qa"}},"exchangeKey":"ex-n","cap":8000,"writeFence":"{LEASE}"}}"#
    );
    let (st, _) = store(f.store, "gdrive/tool", STORE_TOKEN, &fenced).await;
    assert_eq!(st, 409);
    assert!(!up.seen().iter().any(|s| s.method == "PATCH"));
}

#[tokio::test]
async fn the_approval_card_names_the_file_and_no_account_is_told_to_sign_in() {
    let (_d, _up, f) = connected_front(true).await;
    let (st, body) = store(
        f.store,
        "gdrive/target",
        STORE_TOKEN,
        &tool("drive_trash_file", r#"{"fileId":"f1"}"#, "x"),
    )
    .await;
    assert_eq!(
        (st, body),
        (
            200,
            j(r#"{"target":{"target":"QA f1.txt (id f1)","kind":"drive"}}"#)
        )
    );
    let (_, body) = store(
        f.store,
        "gdrive/target",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"f1"}"#, "x"),
    )
    .await;
    assert_eq!(body, j(r#"{"target":null}"#));
    let nobody = r#"{"user":null,"name":"drive_list_recent","arguments":{}}"#;
    let (st, body) = store(f.store, "gdrive/tool", STORE_TOKEN, nobody).await;
    assert_eq!(
        (st, body["text"].as_str()),
        (200, Some("ERROR: Sign in first."))
    );
    // B has no connection.
    let other = format!(r#"{{"user":"{B}","name":"drive_list_recent","arguments":{{}}}}"#);
    let (_, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &other).await;
    assert_eq!(body["text"], "ERROR: Google Drive is not connected for this account. Connect it in Settings → Connected apps.");
    let (st, _) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        r#"{"user":null,"name":5}"#,
    )
    .await;
    assert_eq!(st, 400);
}

async fn front_with_grants(
    grants: usize,
) -> (tempfile::TempDir, Upstream, Front, Arc<AtomicUsize>) {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    let refreshes = google_with(&up, grants);
    let dir = d.path().join("google-drive-users");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{A}.sealed")), NODE_FILE).unwrap();
    let f = front(
        d.path(),
        &up.base(),
        &[("NOEVIA_RUST_DRIVE_TOOLS", "1".to_string())],
    )
    .await;
    (d, up, f, refreshes)
}

#[tokio::test]
async fn a_token_refused_twice_drops_that_sign_ins_token_and_the_next_call_refreshes_again() {
    let (_d, up, f, refreshes) = front_with_grants(usize::MAX).await;
    let deny = tool("drive_get_metadata", r#"{"fileId":"deny"}"#, "x");
    let (_, body) = store(f.store, "gdrive/tool", STORE_TOKEN, &deny).await;
    assert_eq!(body["text"], "ERROR: Google Drive answered 401.");
    // The first token, then one past the refused one.
    assert_eq!(refreshes.load(Ordering::SeqCst), 2);
    let tokens: Vec<String> = up
        .seen()
        .into_iter()
        .filter(|s| s.path.starts_with("/drive/v3/files/deny"))
        .map(|s| {
            s.headers
                .lines()
                .find(|l| l.starts_with("authorization:"))
                .unwrap_or("")
                .to_owned()
        })
        .collect();
    assert_eq!(
        tokens,
        [
            "authorization: bearer access-1",
            "authorization: bearer access-2"
        ]
    );
    // That sign-in's cached token was dropped: the next call asks Google again.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_get_metadata", r#"{"fileId":"f1"}"#, "x"),
    )
    .await;
    assert!(
        body["text"]
            .as_str()
            .unwrap()
            .starts_with("- QA f1.txt (id f1)"),
        "{body}"
    );
    assert_eq!(refreshes.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_refresh_google_refuses_after_a_401_is_the_brokers_own_words() {
    let (_d, _up, f, _) = front_with_grants(1).await;
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_get_metadata", r#"{"fileId":"deny"}"#, "x"),
    )
    .await;
    assert_eq!(
        body["text"],
        "ERROR: Google no longer accepts this connection (access was removed in your Google account). Connect again."
    );
}

/// One store call, the answer as raw text (a lone surrogate escape survives).
async fn store_raw(f: &Front, op: &str, body: &str) -> (u16, String) {
    let mut s = tokio::net::TcpStream::connect(f.store).await.unwrap();
    s.write_all(format!("POST /v1/{op} HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{}: {STORE_TOKEN}\r\n\r\n{body}", body.len(), noevia_server::project_store::TOKEN_HEADER).as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(30), s.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text[9..12].parse().unwrap();
    (
        status,
        text.split_once("\r\n\r\n")
            .map(|(_, b)| b.to_owned())
            .unwrap_or_default(),
    )
}

#[tokio::test]
async fn a_lone_surrogate_from_the_model_is_kept_as_core_keeps_it() {
    let (_d, up, f) = connected_front(true).await;
    // The raw arguments text, as Node passes it: {"name":"QA \ud83d note"} (a lone high surrogate).
    let raw = r#"{\"name\":\"QA \\ud83d note\"}"#;
    let body = format!(r#"{{"user":"{A}","name":"drive_create_file","arguments":"{raw}"}}"#);
    let (st, text) = store_raw(&f, "gdrive/target", &body).await;
    // The card names the new file with its broken emoji, written back as JSON.stringify writes it.
    assert_eq!(
        (st, text.as_str()),
        (
            200,
            r#"{"target":{"target":"QA \ud83d note","kind":"drive-new"}}"#
        )
    );
    // In a search query it cannot become an address (core's encodeURIComponent throws): nothing is sent.
    let before = up.seen().len();
    let (st, text) = store_raw(
        &f,
        "gdrive/tool",
        &tool("drive_search_files", r#"{"query":"qa \ud800"}"#, "x"),
    )
    .await;
    assert_eq!(
        (st, text.as_str()),
        (
            200,
            r#"{"text":"ERROR: Google Drive could not be reached."}"#
        )
    );
    assert_eq!(up.seen().len(), before);
}

#[tokio::test]
async fn a_tool_that_runs_out_of_its_time_answers_itself_and_sends_nothing_more() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    // Each Drive answer takes 250 ms; the whole call may take 400 ms (two requests do not fit).
    up.set(|r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match path {
            "/token" => reply("200 OK", r#"{"access_token":"access-1","expires_in":3600}"#),
            _ => {
                let (_, text) = reply("200 OK", FILE);
                (Duration::from_millis(250), text)
            }
        }
    });
    let dir = d.path().join("google-drive-users");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{A}.sealed")), NODE_FILE).unwrap();
    let f = front(
        d.path(),
        &up.base(),
        &[("NOEVIA_RUST_DRIVE_TOOLS", "1".to_string())],
    )
    .await;
    noevia_server::gdrive::of(&f.app)
        .unwrap()
        .set_budgets(Duration::from_secs(5), Duration::from_millis(400));
    let started = std::time::Instant::now();
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"f1"}"#, "x"),
    )
    .await;
    assert_eq!(body["text"], noevia_server::gdrive_tools::TOOK_TOO_LONG);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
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
async fn node_hands_a_drive_tool_to_the_real_front() {
    let core = r5_core();
    let (_d, up, f) = connected_front(true).await;
    let out = node_phase(&core, "drive", f.store).await;
    assert_eq!(out["list"], "- QA f1.txt (id f1) · text/plain · 5 bytes");
    assert!(out["updateBeforeRead"]
        .as_str()
        .unwrap()
        .starts_with("ERROR: drive_update_file replaces the whole file"));
    assert_eq!(out["read"], "QA f1.txt:\nqa ok");
    assert_eq!(out["update"], "Updated QA f1.txt (id f1).");
    assert_eq!(
        out["target"],
        j(r#"{"target":"QA f1.txt (id f1)","kind":"drive"}"#)
    );
    assert_eq!(
        up.seen()
            .into_iter()
            .filter(|s| s.method == "PATCH")
            .count(),
        1
    );
}

#[tokio::test]
async fn octet_stream_textual_read_validates_utf8_nul_and_cap() {
    let (_d, up, f) = connected_front(true).await;
    let over_cap = "a".repeat(noevia_server::gdrive_tools::MAX_READ + 1);
    up.set(move |r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match (r.method.as_str(), path) {
            ("POST", "/token") => reply(
                "200 OK",
                r#"{"access_token":"access-1","expires_in":3600}"#,
            ),
            ("GET", "/drive/v3/files/ok-md") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n# diary md".to_vec(),
            ),
            ("GET", "/drive/v3/files/ok-md") => reply(
                "200 OK",
                r#"{"id":"ok-md","name":"entry.md","mimeType":"application/octet-stream","size":"10","version":"1"}"#,
            ),
            ("GET", "/drive/v3/files/nul-md") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\na\x00b\nc".to_vec(),
            ),
            ("GET", "/drive/v3/files/nul-md") => reply(
                "200 OK",
                r#"{"id":"nul-md","name":"nul.md","mimeType":"application/octet-stream","size":"5","version":"1"}"#,
            ),
            ("GET", "/drive/v3/files/badutf8-md") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n\xff\xfe\xfd\xfc".to_vec(),
            ),
            ("GET", "/drive/v3/files/badutf8-md") => reply(
                "200 OK",
                r#"{"id":"badutf8-md","name":"bad.md","mimeType":"application/octet-stream","size":"4","version":"1"}"#,
            ),
            ("GET", "/drive/v3/files/big-md") if r.path.contains("alt=media") => {
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    over_cap.len()
                )
                .into_bytes();
                resp.extend_from_slice(over_cap.as_bytes());
                (Duration::ZERO, resp)
            }
            ("GET", "/drive/v3/files/big-md") => reply(
                "200 OK",
                &format!(
                    r#"{{"id":"big-md","name":"big.md","mimeType":"application/octet-stream","size":"{}","version":"1"}}"#,
                    over_cap.len()
                ),
            ),
            ("GET", "/drive/v3/files/bin-file") => reply(
                "200 OK",
                r#"{"id":"bin-file","name":"blob.bin","mimeType":"application/octet-stream","size":"4","version":"1"}"#,
            ),
            _ => reply("404 Not Found", ""),
        }
    });

    // Valid UTF-8 .md with application/octet-stream reads as text.
    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"ok-md"}"#, "ex-1"),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "entry.md:\n# diary md");

    // NUL bytes rejected.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"nul-md"}"#, "ex-2"),
    )
    .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("is binary data and cannot be read as text.")
            || body["text"]
                .as_str()
                .unwrap_or("")
                .contains("is binary data and cannot be read as text."),
        "{body}"
    );

    // Invalid UTF-8 rejected.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"badutf8-md"}"#, "ex-3"),
    )
    .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("is binary data and cannot be read as text.")
            || body["text"]
                .as_str()
                .unwrap_or("")
                .contains("is binary data and cannot be read as text."),
        "{body}"
    );

    // Over the cap rejected.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"big-md"}"#, "ex-4"),
    )
    .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("text verification cap.")
            || body["text"]
                .as_str()
                .unwrap_or("")
                .contains("text verification cap."),
        "{body}"
    );

    // Non-textual extension .bin still rejected.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"bin-file"}"#, "ex-5"),
    )
    .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("only text files")
            || body["text"]
                .as_str()
                .unwrap_or("")
                .contains("only text files"),
        "{body}"
    );
}

#[tokio::test]
async fn empty_mime_textual_ext_and_node_ext_list_parity() {
    let (_d, up, f) = connected_front(true).await;
    up.set(move |r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match (r.method.as_str(), path) {
            ("POST", "/token") => reply(
                "200 OK",
                r#"{"access_token":"access-1","expires_in":3600}"#,
            ),
            ("GET", "/drive/v3/files/empty-md") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\n# note ok".to_vec(),
            ),
            ("GET", "/drive/v3/files/empty-md") => reply(
                "200 OK",
                r#"{"id":"empty-md","name":"note.md","mimeType":"","size":"9","version":"1"}"#,
            ),
            ("GET", "/drive/v3/files/missing-bad") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n\xff\xfe\x00\x01".to_vec(),
            ),
            ("GET", "/drive/v3/files/missing-bad") => reply(
                "200 OK",
                r#"{"id":"missing-bad","name":"bad.txt","size":"4","version":"1"}"#,
            ),
            ("GET", "/drive/v3/files/py-octet") => reply(
                "200 OK",
                r#"{"id":"py-octet","name":"script.py","mimeType":"application/octet-stream","size":"12","version":"1"}"#,
            ),
            _ => reply("404 Not Found", ""),
        }
    });

    // Empty mimeType + .md -> accepted and read as text.
    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"empty-md"}"#, "ex-empty-1"),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "note.md:\n# note ok");

    // Missing mimeType + .txt with binary/invalid UTF-8 -> rejected with Node error text.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool(
            "drive_read_file",
            r#"{"fileId":"missing-bad"}"#,
            "ex-empty-2",
        ),
    )
    .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("is binary data and cannot be read as text.")
            || body["text"]
                .as_str()
                .unwrap_or("")
                .contains("is binary data and cannot be read as text."),
        "{body}"
    );

    // .py is not in Node's textual extension list -> rejected.
    let (_, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"py-octet"}"#, "ex-empty-3"),
    )
    .await;
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains("only text files")
            || body["text"]
                .as_str()
                .unwrap_or("")
                .contains("only text files"),
        "{body}"
    );
}

#[tokio::test]
async fn octet_stream_textual_update_keeps_content_type() {
    // noevia#3114 (release): a write carries core's lease (answered open here).
    let core = fence_core().await;
    let (_d, up, f) = connected_front_with(
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", core.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
        ],
    )
    .await;
    up.set(move |r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match (r.method.as_str(), path) {
            ("POST", "/token") => reply(
                "200 OK",
                r#"{"access_token":"access-1","expires_in":3600}"#,
            ),
            ("GET", "/drive/v3/files/oct-md") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec(),
            ),
            ("GET", "/drive/v3/files/oct-md") => reply(
                "200 OK",
                r#"{"id":"oct-md","name":"entry.md","mimeType":"application/octet-stream","size":"5","version":"1"}"#,
            ),
            ("PATCH", "/upload/drive/v3/files/oct-md") => reply(
                "200 OK",
                r#"{"id":"oct-md","name":"entry.md","mimeType":"application/octet-stream","version":"2"}"#,
            ),
            _ => reply("404 Not Found", ""),
        }
    });

    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool("drive_read_file", r#"{"fileId":"oct-md"}"#, "ex-upd-1"),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "entry.md:\nhello");

    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &fenced(tool(
            "drive_update_file",
            r#"{"fileId":"oct-md","content":"updated text"}"#,
            "ex-upd-1",
        )),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "Updated entry.md (id oct-md).");

    let requests = up.seen();
    let patch = requests
        .iter()
        .find(|r| r.method == "PATCH")
        .expect("PATCH request");
    assert!(
        patch
            .headers
            .to_ascii_lowercase()
            .contains("content-type: application/octet-stream; charset=utf-8"),
        "expected octet-stream content-type, got:\n{}",
        patch.headers
    );
}

// #861 R-b: a Drive file whose metadata carries an empty MIME type is written back as
// `text/plain; charset=UTF-8` (no bare `; charset=UTF-8` header).
#[tokio::test]
async fn empty_mime_update_sends_text_plain_content_type() {
    // noevia#3114 (release): a write carries core's lease (answered open here).
    let core = fence_core().await;
    let (_d, up, f) = connected_front_with(
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", core.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
        ],
    )
    .await;
    up.set(move |r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match (r.method.as_str(), path) {
            ("POST", "/token") => {
                reply("200 OK", r#"{"access_token":"access-1","expires_in":3600}"#)
            }
            ("GET", "/drive/v3/files/empty-md") if r.path.contains("alt=media") => (
                Duration::ZERO,
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec(),
            ),
            ("GET", "/drive/v3/files/empty-md") => reply(
                "200 OK",
                r#"{"id":"empty-md","name":"note.md","mimeType":"","size":"5","version":"1"}"#,
            ),
            ("PATCH", "/upload/drive/v3/files/empty-md") => reply(
                "200 OK",
                r#"{"id":"empty-md","name":"note.md","mimeType":"","version":"2"}"#,
            ),
            _ => reply("404 Not Found", ""),
        }
    });

    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &tool(
            "drive_read_file",
            r#"{"fileId":"empty-md"}"#,
            "ex-upd-empty",
        ),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "note.md:\nhello");

    let (st, body) = store(
        f.store,
        "gdrive/tool",
        STORE_TOKEN,
        &fenced(tool(
            "drive_update_file",
            r#"{"fileId":"empty-md","content":"updated text"}"#,
            "ex-upd-empty",
        )),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["text"], "Updated note.md (id empty-md).");

    let requests = up.seen();
    let patch = requests
        .iter()
        .find(|r| r.method == "PATCH")
        .expect("PATCH request");
    let headers = patch.headers.to_ascii_lowercase();
    assert!(
        headers.contains("content-type: text/plain; charset=utf-8"),
        "expected text/plain content-type for an empty MIME type, got:\n{}",
        patch.headers
    );
    assert!(
        !headers.contains("content-type: ; charset"),
        "no bare charset content-type:\n{}",
        patch.headers
    );
}

/// noevia#3573: a Drive holding the off-site backup's mirror beside one document. It answers lists as a
/// Drive that ignored the exclusion in the query would, so the front's own filter is what hides.
fn google_with_mirror(up: &Upstream) {
    const CHUNK: &str = r#"{"id":"c1","name":"snapshots/abc","mimeType":"application/octet-stream","parents":["bk1"]}"#;
    const OLD: &str = r#"{"id":"c2","name":"data/f4/def","mimeType":"application/octet-stream","parents":["bk2"]}"#;
    const FOLDER: &str =
        r#"{"id":"bk1","name":"noevia-offsite","mimeType":"application/vnd.google-apps.folder"}"#;
    up.set(move |r: &Seen| {
        let path = r.path.split('?').next().unwrap_or("");
        match (r.method.as_str(), path) {
            ("POST", "/token") => reply("200 OK", r#"{"access_token":"access-1","expires_in":3600}"#),
            // The folder lookup.
            ("GET", "/drive/v3/files") if r.path.contains("noevia-offsite") => reply(
                "200 OK",
                r#"{"files":[{"id":"bk1","name":"noevia-offsite"},{"id":"bk2","name":"noevia-offsite (2)"},{"id":"mine","name":"noevia-offsite notes"}]}"#,
            ),
            ("GET", "/drive/v3/files") => reply(
                "200 OK",
                &format!(r#"{{"files":[{CHUNK},{OLD},{FOLDER},{FILE}]}}"#),
            ),
            ("GET", "/drive/v3/files/c1") => reply("200 OK", CHUNK),
            ("GET", "/drive/v3/files/c2") => reply("200 OK", OLD),
            ("GET", "/drive/v3/files/f1") => reply("200 OK", FILE),
            ("PATCH", "/drive/v3/files/f1") => reply("200 OK", FILE),
            _ => reply("404 Not Found", ""),
        }
    });
}

#[tokio::test]
async fn the_drive_tools_never_show_or_touch_the_offsite_backup_mirror() {
    let root = tempfile::tempdir().unwrap();
    let backups = root.path().join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    // noevia#3114 (release): a write (drive_trash_file) carries core's lease (answered open here).
    let core = fence_core().await;
    let (_d, up, f) = connected_front_with(
        true,
        &[
            ("OFFSITE_BACKUP_DIR", backups.display().to_string()),
            ("NOEVIA_LEGACY_UPSTREAM", core.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", "qa-bridge-token".to_string()),
        ],
    )
    .await;
    google_with_mirror(&up);
    let call = |name: &'static str, args: &'static str| {
        let body = tool(name, args, "ex-3573");
        let body = if name == "drive_trash_file" {
            fenced(body)
        } else {
            body
        };
        let addr = f.store;
        async move {
            let (st, v) = store(addr, "gdrive/tool", STORE_TOKEN, &body).await;
            assert_eq!(st, 200, "{v}");
            v["text"].as_str().unwrap().to_owned()
        }
    };
    for (name, args) in [
        ("drive_list_recent", "{}"),
        ("drive_search_files", r#"{"query":"a"}"#),
    ] {
        let text = call(name, args).await;
        assert!(text.contains("QA f1.txt"), "{name}: {text}");
        for gone in ["snapshots/", "data/f4", "noevia-offsite", "c1", "c2", "bk1"] {
            assert!(!text.contains(gone), "{name} {gone}: {text}");
        }
    }
    // The query leaves both folders out too, so chunks do not fill the page.
    assert!(up
        .seen()
        .iter()
        .any(|s| s.path.contains("bk1") && s.path.contains("bk2") && s.path.contains("parents")));
    const GONE: &str = "ERROR: Google Drive has no such file, or noevia cannot see it.";
    for id in ["c1", "c2", "bk1"] {
        for name in ["drive_get_metadata", "drive_read_file", "drive_trash_file"] {
            let args: &'static str = Box::leak(format!(r#"{{"fileId":"{id}"}}"#).into_boxed_str());
            assert_eq!(call(name, args).await, GONE, "{name} {id}");
        }
    }
    assert!(
        !up.seen().iter().any(|s| s.method == "PATCH"),
        "nothing was changed"
    );
    // An ordinary file is as before.
    assert_eq!(
        call("drive_trash_file", r#"{"fileId":"f1"}"#).await,
        "Moved QA f1.txt to the Drive trash."
    );
}
