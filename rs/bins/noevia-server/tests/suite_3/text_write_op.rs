//! Track R14 step 5: `POST /v1/projects/text-write` on the front's internal project store, end to
//! end (the write itself is server_projects::text_write, recorded against core in its own tests):
//! the store token, the body core sends, the account core names (gone, disabled, a member), and a
//! write on local storage that lands in the account's projects.json and index outbox only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::project_store::{serve_with_context, Store, TOKEN_HEADER};
use noevia_server::{config::Config, App};
use server_store::rusqlite::Connection;
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "synthetic-store-token-0123456789abcdef";
const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const GONE: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const OFF: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

fn seed(dir: &std::path::Path) {
    std::fs::write(dir.join("secrets.key"), [7u8; 32]).unwrap();
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    for (uid, role) in [(A, "admin"), (B, "member"), (OFF, "member")] {
        db.execute("INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'QA synthetic',?2,'x',?1,1,1)", (uid, role)).unwrap();
    }
    db.execute("UPDATE users SET disabled_at=5 WHERE id=?1", [OFF])
        .unwrap();
    for uid in [A, B, OFF] {
        let user = dir.join("users").join(uid);
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            user.join("projects.json"),
            r#"{"projects":[{"id":"qa-p","name":"QA","modes":["chat"],"chats":[],"instructionSkills":{},"files":[]}]}"#,
        )
        .unwrap();
    }
}

fn j(s: &str) -> serde_json::Value {
    serde_json::from_str(s).unwrap()
}

#[tokio::test]
async fn the_op_writes_for_the_account_core_names_and_nobody_else() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", d.path().display().to_string()),
    ]);
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let store = Store {
        data_dir: d.path().to_path_buf(),
        token: TOKEN.into(),
        switch: server_store::RustProjects::owned(),
        start_id: "".into(),
    };
    tokio::spawn(serve_with_context(
        listener,
        store,
        None,
        Some(app),
        std::future::pending(),
    ));
    let op = |token: Option<&'static str>, body: String| async move {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let mut req = format!("POST /v1/projects/text-write HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n", body.len());
        if let Some(t) = token {
            req.push_str(&format!("{TOKEN_HEADER}: {t}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).await.unwrap();
        s.write_all(body.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.unwrap();
        let text = String::from_utf8_lossy(&out).into_owned();
        let status: u16 = text[9..12].parse().unwrap();
        assert!(
            text.to_ascii_lowercase()
                .contains("cache-control: no-store"),
            "{text}"
        );
        (status, j(text.split_once("\r\n\r\n").unwrap().1))
    };
    let create = |user: &str, name: &str| {
        format!(
            r#"{{"user":"{user}","project":"qa-p","name":"{name}","text":"QA synthetic text"}}"#
        )
    };
    // The store token, the body core sends, the account.
    assert_eq!(op(None, create(A, "a.md")).await.0, 401);
    assert_eq!(
        op(
            Some("wrong-token-wrong-token-wrong-token!"),
            create(A, "a.md")
        )
        .await
        .0,
        401
    );
    assert_eq!(op(Some(TOKEN), "[]".into()).await.0, 400);
    assert_eq!(
        op(
            Some(TOKEN),
            r#"{"user":"../x","project":"qa-p","name":"a.md","text":""}"#.into()
        )
        .await
        .0,
        400
    );
    assert_eq!(op(Some(TOKEN), r#"{"user":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","project":"","name":"a.md","text":""}"#.into()).await.0, 400);
    assert_eq!(
        op(Some(TOKEN), create(GONE, "a.md")).await,
        (404, j(r#"{"error":"no such account"}"#))
    );
    assert_eq!(op(Some(TOKEN), create(OFF, "a.md")).await.0, 404);
    // A write on local storage: the record is answered and saved, and only that account changes.
    let (status, reply) = op(Some(TOKEN), create(B, "b.md")).await;
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["file"]["name"], "b.md");
    let listed = |uid: &str| {
        let text = std::fs::read_to_string(d.path().join("users").join(uid).join("projects.json"))
            .unwrap();
        j(&text)["projects"][0]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(B), vec!["b.md".to_owned()]);
    assert!(listed(A).is_empty() && listed(OFF).is_empty());
    let jobs = server_projects::outbox::jobs(&d.path().join("users").join(B)).unwrap();
    assert_eq!(
        jobs.iter()
            .map(|r| (r.kind.as_str(), r.file.as_deref()))
            .collect::<Vec<_>>(),
        vec![("index", Some("b.md"))]
    );
    // A refusal is the model's text with a 200, and nothing changes.
    let (status, reply) = op(
        Some(TOKEN),
        r#"{"user":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb","project":"qa-p","name":"c.md","text":"QA","expectName":"gone.md"}"#.into(),
    )
    .await;
    assert_eq!(
        (status, reply),
        (
            200,
            j(r#"{"error":"\"gone.md\" is no longer in this project; nothing was saved"}"#)
        )
    );
    assert_eq!(listed(B), vec!["b.md".to_owned()]);

    // This door notes who writes, for the whole text as it is saved: core has put an edit's text together before it asks.
    use server_projects::origins::{Known, Origin};
    let home = d.path().join("users").join(B);
    let origin = |name: &str, source: Option<&str>, text: &str| {
        let f = serde_json::json!({"name": name, "source": source}).to_string();
        Known::read(&home, "qa-p").of(&js_json::parse(&f).unwrap(), text)
    };
    let first = "QA synthetic text";
    let whole = "QA synthetic text\nand a piece";
    assert_eq!(origin("b.md", None, first), Origin::Tool);
    assert_eq!(origin("Docs/copy.md", Some("Docs"), whole), Origin::Folder);
    let edit = |text: &str| {
        serde_json::json!({"user": B, "project": "qa-p", "name": "b.md", "text": text, "expectName": "b.md",
            "expectContent": first, "expectAttachment": attachment(&home)})
        .to_string()
    };
    let (status, reply) = op(Some(TOKEN), edit(whole)).await;
    assert_eq!((status, &reply["error"]), (200, &serde_json::Value::Null), "{reply}");
    // The same text comes back under any name; the piece alone was never the file.
    assert_eq!(origin("Docs/copy.md", Some("Docs"), whole), Origin::Tool);
    assert_eq!(origin("Docs/piece.md", Some("Docs"), "and a piece"), Origin::Folder);
    // Not noted: not written.
    let list = home.join("project-origins/written");
    std::fs::remove_file(&list).unwrap();
    std::fs::create_dir(&list).unwrap();
    let (status, reply) = op(Some(TOKEN), create(B, "more.md")).await;
    assert_eq!(status, 200);
    assert!(reply["error"].as_str().unwrap().contains("could not note"), "{reply}");
    assert_eq!(listed(B), vec!["b.md".to_owned()]);
}

/// The id of the one file's original, as core sends it with an edit.
fn attachment(home: &std::path::Path) -> serde_json::Value {
    let text = std::fs::read_to_string(home.join("projects.json")).unwrap();
    j(&text)["projects"][0]["files"][0]["attachment"]["id"].clone()
}

/// Set for the run of this test inside itself: the switch is read once a process.
const INSIDE: &str = "NOEVIA_QA_INAPP_INSIDE";

/// With the front's own project tools on (`NOEVIA_RUST_INAPP_WRITES=1`), core isn't asked and the mark is the same.
#[test]
fn the_fronts_own_project_tools_note_who_writes_too() {
    if std::env::var_os(INSIDE).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "text_write_op::the_fronts_own_project_tools_note_who_writes_too", "--nocapture"])
            .env(INSIDE, "1")
            .env("NOEVIA_RUST_INAPP_WRITES", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    use server_projects::origins::{Known, Origin};
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let home = d.path().join("users").join(A);
    let env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", d.path().display().to_string()),
    ]);
    let threads = tokio::runtime::Runtime::new().unwrap();
    let write = |name: &'static str| {
        threads.block_on(async {
            let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
            let ask = js_json::parse(&serde_json::json!({"name": name, "text": "a day"}).to_string()).unwrap();
            tokio::task::spawn_blocking(move || {
                noevia_server::inapp_writes::answer(&app, A, Some("qa-p"), "project_create_file", &ask, None, true)
            })
            .await
            .unwrap()
            .expect("the front's own answer")
        })
    };
    let said = write("own.md");
    assert!(!said.get("isError").truthy(), "{said:?}");
    let f = js_json::parse(r#"{"name":"Docs/copy.md","source":"Docs"}"#).unwrap();
    assert_eq!(Known::read(&home, "qa-p").of(&f, "a day"), Origin::Tool);
    let list = home.join("project-origins/written");
    std::fs::remove_file(&list).unwrap();
    std::fs::create_dir(&list).unwrap();
    assert!(write("more.md").get("isError").truthy());
    assert!(!std::fs::read_to_string(home.join("projects.json")).unwrap().contains("more.md"));
}
