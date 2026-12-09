//! `POST /v1/specialists/page-save` on the internal store (sbstndalton/noevia#2446, slice 4b): the
//! secret, the account binding, the grants and the answers Node's chat loop turns into a tool
//! result. The grant and same-draft logic is crates/server-specialists `tools`; this is the wire.
//! Synthetic data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::project_store::{self, Store, TOKEN_HEADER};
use serde_json::{json, Value};
use server_specialists::{Backing, NewSpace, NewSpecialist, Store as Specialists};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const TOKEN: &str = "synthetic-store-token-0123456789abcdef";

async fn post(addr: SocketAddr, token: Option<&str>, body: &Value) -> (u16, Value) {
    let body = body.to_string();
    let mut req = format!(
        "POST /v1/specialists/page-save HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n",
        body.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("{TOKEN_HEADER}: {t}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&body);
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8(out).unwrap();
    let status = text[9..12].parse().unwrap();
    let body = text.split_once("\r\n\r\n").unwrap().1;
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn account(root: &std::path::Path, id: &str) -> Specialists {
    let dir = server_projects::store::user_dir(root, id).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    Specialists::new(dir).with_backing(Backing {
        data_dir: root.to_path_buf(),
        user_id: id.to_owned(),
    })
}

#[tokio::test]
async fn the_loop_saves_a_page_for_the_conversations_coworker_only() {
    let dir = tempfile::tempdir().unwrap();
    let mine = account(dir.path(), A);
    let theirs = account(dir.path(), B);
    let space = mine
        .create_space(NewSpace {
            name: "QA notes".into(),
        })
        .unwrap()
        .1
        .id;
    let secret = mine
        .create_space(NewSpace {
            name: "QA secret".into(),
        })
        .unwrap()
        .1
        .id;
    let who = mine
        .create_specialist(NewSpecialist {
            name: "QA writer".into(),
            spaces: Some(vec![space.clone()]),
            default_space: Some(space.clone()),
            ..Default::default()
        })
        .unwrap()
        .1;
    let (project, chat) = (
        who.project_id.clone().unwrap(),
        who.chat_id.clone().unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let store = Store {
        data_dir: dir.path().to_path_buf(),
        token: TOKEN.into(),
        switch: server_store::RustProjects::owned(),
        start_id: "".into(),
    };
    tokio::spawn(project_store::serve_with_context(
        listener,
        store,
        None,
        None,
        std::future::pending(),
    ));
    let call = |user: &str, p: &str, c: &str, extra: Value| {
        let mut body = json!({"user": user, "projectId": p, "chatId": c, "title": "QA plan", "content": "# QA\nbody"});
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    let ok = call(A, &project, &chat, json!({}));

    // noevia-rs#566: a save carrying core's write-fence lease is written only once core answers it open, asked
    // right before the write. This store has no bridge to core, so the fence is closed: 409, nothing written; a
    // malformed lease is refused before that.
    let lease = "0123456789abcdef0123456789abcdef";
    let (status, body) = post(
        addr,
        Some(TOKEN),
        &call(A, &project, &chat, json!({"writeFence": lease})),
    )
    .await;
    assert_eq!((status, body), (409, json!({"fenced": true})));
    assert_eq!(
        mine.list_pages(&space, None, None, 0, None).unwrap().total,
        0
    );
    let (status, _) = post(
        addr,
        Some(TOKEN),
        &call(A, &project, &chat, json!({"writeFence": "ABC"})),
    )
    .await;
    assert_eq!(status, 400);

    // noevia#3114: a save is a write, and core sends each one with its lease: one without `writeFence` (or with a
    // null one) is refused, nothing written. The ones below carry a lease core answers open ([`save`]).
    for unfenced in [
        ok.clone(),
        call(A, &project, &chat, json!({"writeFence": null})),
    ] {
        let (status, body) = post(addr, Some(TOKEN), &unfenced).await;
        assert_eq!(
            (status, body),
            (409, json!({"fenced": true, "error": "missing writeFence"}))
        );
    }
    assert_eq!(
        mine.list_pages(&space, None, None, 0, None).unwrap().total,
        0
    );
    let root = dir.path().to_path_buf();
    let save = |body: &Value| {
        let mut body = body.clone();
        body["writeFence"] = json!(lease);
        let root = root.clone();
        async move {
            let res = noevia_server::specialists_routes::page_save_fenced(
                root,
                body.to_string().as_bytes(),
                |_| noevia_server::write_fence::WriteFence::new(|| Box::pin(async { true })),
            )
            .await;
            let status = res.status().as_u16();
            let bytes = http_body_util::BodyExt::collect(res.into_body())
                .await
                .unwrap()
                .to_bytes();
            (
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            )
        }
    };

    // The secret first; the body is never looked at without it.
    assert_eq!(post(addr, None, &ok).await.0, 401);
    assert_eq!(
        post(addr, Some("wrong-wrong-wrong-wrong-wrong-wrong"), &ok)
            .await
            .0,
        401
    );
    assert_eq!(post(addr, Some(TOKEN), &json!({"nope": 1})).await.0, 400);
    assert_eq!(
        post(addr, Some(TOKEN), &call("../x", &project, &chat, json!({})))
            .await
            .0,
        400
    );

    let (status, saved) = save(&ok).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(saved["spaceId"], space.as_str());
    assert_eq!(saved["title"], "QA plan");
    let page = saved["pageId"].as_str().unwrap().to_owned();
    assert_eq!(saved["link"], format!("/spaces/{space}/{page}"));
    assert_eq!(mine.get_page(&space, &page).unwrap().1, "# QA\nbody");

    // The same draft answers with the same page.
    let (status, again) = save(&ok).await;
    assert_eq!(
        (status, again["pageId"].as_str()),
        (200, Some(page.as_str()))
    );
    assert_eq!(
        mine.list_pages(&space, None, None, 0, None).unwrap().total,
        1
    );

    // A Space the coworker was not given, and one that does not exist: refused, nothing written.
    for s in [secret.as_str(), "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"] {
        let (status, body) = save(&call(A, &project, &chat, json!({"spaceId": s}))).await;
        assert_eq!(status, 400, "{body}");
        assert!(body["error"]
            .as_str()
            .unwrap()
            .contains("nothing was saved"));
    }
    assert_eq!(
        mine.list_pages(&secret, None, None, 0, None).unwrap().total,
        0
    );

    // Another account naming this conversation, or this account naming another's: 404, no page.
    let (status, _) = save(&call(B, &project, &chat, json!({"spaceId": space}))).await;
    assert_eq!(status, 404);
    assert!(theirs.list_specialists().unwrap().specialists.is_empty());
    for (p, c) in [
        ("proj-1-aaaaaa", chat.as_str()),
        (project.as_str(), "free-chat-1"),
    ] {
        assert_eq!(save(&call(A, p, c, json!({}))).await.0, 404);
    }
    assert_eq!(
        mine.list_pages(&space, None, None, 0, None).unwrap().total,
        1
    );

    // A page of control characters is 6 JSON bytes each: 3 MiB on the wire, still a normal save.
    let heavy = "\u{1}".repeat(server_specialists::MAX_PAGE_BYTES);
    let (status, body) = save(&call(A, &project, &chat, json!({"content": heavy}))).await;
    assert_eq!(status, 200, "{body}");

    // Limits: an empty title and an oversized page.
    let (status, _) = save(&call(A, &project, &chat, json!({"title": " "}))).await;
    assert_eq!(status, 400);
    let big = "x".repeat(server_specialists::MAX_PAGE_BYTES + 1);
    let (status, body) = save(&call(A, &project, &chat, json!({"content": big}))).await;
    assert_eq!(
        (status, body["code"].as_str()),
        (413, Some("page_too_large"))
    );
    // The fence as core answers it: asked once, right before the write; closed, nothing; open, the page.
    for open in [false, true] {
        let before = mine.list_pages(&space, None, None, 0, None).unwrap().total;
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = std::sync::Arc::clone(&asked);
        let raw = call(
            A,
            &project,
            &chat,
            json!({"writeFence": lease, "title": "QA fenced"}),
        )
        .to_string();
        let res = noevia_server::specialists_routes::page_save_fenced(
            dir.path().to_path_buf(),
            raw.as_bytes(),
            move |id| {
                assert_eq!(id, lease);
                noevia_server::write_fence::WriteFence::new(move || {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Box::pin(async move { open })
                })
            },
        )
        .await;
        let after = mine.list_pages(&space, None, None, 0, None).unwrap().total;
        assert_eq!(res.status().as_u16(), if open { 200 } else { 409 });
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        if !open {
            assert_eq!(after, before, "nothing written");
        }
    }
}

/// noevia-rs#566 review: a page save takes a place before the blocking pool. One account's saves held by a slow
/// fence fill only that account's places: its next save is 503 at once, another account's save is still answered,
/// and with every place taken any save is 503 at once. Nothing waits for a place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_fence_fills_only_its_accounts_places() {
    use noevia_server::specialists_routes::{page_save_admitted, PageSaveAdmission};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const C: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let dir = tempfile::tempdir().unwrap();
    let coworker = |id: &str| {
        let store = account(dir.path(), id);
        let space = store
            .create_space(NewSpace {
                name: "QA notes".into(),
            })
            .unwrap()
            .1
            .id;
        let who = store
            .create_specialist(NewSpecialist {
                name: "QA writer".into(),
                spaces: Some(vec![space.clone()]),
                default_space: Some(space),
                ..Default::default()
            })
            .unwrap()
            .1;
        (who.project_id.unwrap(), who.chat_id.unwrap())
    };
    let (a, b, c) = (coworker(A), coworker(B), coworker(C));
    let lease = "0123456789abcdef0123456789abcdef";
    // Each save is its own draft (a repeated draft is the page already made: no write, no ask).
    let drafts = AtomicUsize::new(0);
    let call = |user: &str, ids: &(String, String), fenced: bool| {
        let title = format!("QA plan {}", drafts.fetch_add(1, Ordering::SeqCst));
        let mut body = json!({"user": user, "projectId": ids.0, "chatId": ids.1, "title": title, "content": "# QA\nbody"});
        if fenced {
            body["writeFence"] = json!(lease);
        }
        body.to_string()
    };
    let admission = PageSaveAdmission::new(3, 2);
    // A fence that answers open only once the test lets it.
    let (release, gate) = tokio::sync::watch::channel(false);
    let asked = Arc::new(AtomicUsize::new(0));
    let held = |raw: String| {
        let (admission, root) = (Arc::clone(&admission), dir.path().to_path_buf());
        let (gate, asked) = (gate.clone(), Arc::clone(&asked));
        tokio::spawn(async move {
            page_save_admitted(&admission, root, raw.as_bytes(), move |_| {
                noevia_server::write_fence::WriteFence::new(move || {
                    asked.fetch_add(1, Ordering::SeqCst);
                    let mut gate = gate.clone();
                    Box::pin(async move { gate.wait_for(|open| *open).await.is_ok() })
                })
            })
            .await
            .status()
            .as_u16()
        })
    };
    let now = |raw: String| {
        let (admission, root) = (Arc::clone(&admission), dir.path().to_path_buf());
        async move {
            let started = Instant::now();
            let res = page_save_admitted(&admission, root, raw.as_bytes(), |_| {
                noevia_server::write_fence::WriteFence::new(|| Box::pin(async { true }))
            })
            .await;
            let retry = res.headers().get("retry-after").is_some();
            (res.status().as_u16(), retry, started.elapsed())
        }
    };
    let soon = Duration::from_secs(2);

    let slow = [held(call(A, &a, true)), held(call(A, &a, true))];
    let deadline = Instant::now() + Duration::from_secs(10);
    while admission.in_flight() < 2 || asked.load(Ordering::SeqCst) < 1 {
        assert!(Instant::now() < deadline, "the slow saves never started");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // The account's own next save: turned away at once, with a retry.
    let (status, retry, took) = now(call(A, &a, true)).await;
    assert_eq!((status, retry), (503, true));
    assert!(took < soon, "{took:?}");
    // Another account's save is answered while those are held.
    let (status, _, took) = now(call(B, &b, false)).await;
    assert_eq!(status, 200);
    assert!(took < soon, "{took:?}");
    assert_eq!(admission.in_flight(), 2);

    // Every place taken: any account is turned away at once, before its store is opened.
    let third = held(call(B, &b, true));
    let deadline = Instant::now() + Duration::from_secs(10);
    while admission.in_flight() < 3 {
        assert!(Instant::now() < deadline, "the third save never started");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (status, retry, took) = now(call(C, &c, false)).await;
    assert_eq!((status, retry), (503, true));
    assert!(took < soon, "{took:?}");

    // The fence answers: the held saves land and give their places back.
    release.send(true).unwrap();
    for save in slow.into_iter().chain([third]) {
        let status = tokio::time::timeout(Duration::from_secs(20), save)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status, 200);
    }
    assert_eq!(admission.in_flight(), 0);
    assert_eq!(now(call(C, &c, false)).await.0, 200);
}
