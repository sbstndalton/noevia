//! `POST /v1/origins/note` on the front's internal project store: what core notes before it writes a file itself, with one of
//! its two switches off. Made-up accounts.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::project_store::{serve_with_context, Store, TOKEN_HEADER};
use noevia_server::{config::Config, App};
use serde_json::json;
use server_projects::origins::{Known, Origin};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "synthetic-store-token-0123456789abcdef";
const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const GONE: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

#[tokio::test]
async fn core_hears_yes_only_when_it_is_kept() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path().join("users").join(A);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(d.path().join("secrets.key"), [7u8; 32]).unwrap();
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
    tokio::spawn(serve_with_context(listener, store, None, Some(app), std::future::pending()));
    let note = |token: bool, body: serde_json::Value| async move {
        let mut s = TcpStream::connect(addr).await.unwrap();
        let body = body.to_string();
        let token = if token { format!("{TOKEN_HEADER}: {TOKEN}\r\n") } else { String::new() };
        let ask = format!("POST /v1/origins/note HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\ncontent-type: application/json\r\n{token}content-length: {}\r\n\r\n{body}", body.len());
        s.write_all(ask.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.unwrap();
        let text = String::from_utf8_lossy(&out).into_owned();
        let status: u16 = text[9..12].parse().unwrap();
        let body: serde_json::Value = serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap();
        (status, body["kept"].clone())
    };
    let origin = |name: &str, source: Option<&str>, text: &str| {
        let f = js_json::parse(&json!({"name": name, "source": source}).to_string()).unwrap();
        Known::read(&home, "qa-p").of(&f, text)
    };
    let call = |tool: &str, write: serde_json::Value| json!({"user": A, "server": "nextcloud", "auth": "nextcloud", "name": tool, "arguments": {"path": "Work/a.md", "content": "a day"}, "write": write});
    let file = |user: &str| json!({"user": user, "project": "qa-p", "file": "new.md", "text": "another day"});

    assert_eq!(note(false, file(A)).await, (401, json!(false)));
    for bad in [json!({}), json!({"user": A}), json!({"user": "../x", "project": "qa-p", "file": "a", "text": "b"}), json!({"user": A, "project": "qa-p", "file": "a"})] {
        assert_eq!(note(true, bad).await, (400, json!(false)));
    }
    assert!(!home.join("project-origins").exists());

    assert_eq!(note(true, call("nc_webdav_read_file", json!(false))).await, (200, json!(true)));
    assert_eq!(origin("Work/a.md", Some("Work"), "x"), Origin::Folder, "a read leaves nothing");
    assert_eq!(note(true, file(A)).await, (200, json!(true)));
    assert_eq!(origin("new.md", None, "another day"), Origin::Tool);
    // Without a plain no it is a write.
    assert_eq!(note(true, call("nc_webdav_read_file", json!(null))).await, (200, json!(true)));
    assert_eq!(origin("Work/a.md", Some("Work"), "x"), Origin::Tool);
    assert_eq!(origin("Work/b.md", Some("Work"), "x"), Origin::Unknown, "nobody knows what it wrote");

    // An account that is gone is not made again, and core hears no.
    assert_eq!(note(true, file(GONE)).await, (503, json!(false)));
    assert!(!d.path().join("users").join(GONE).exists());
}
