//! sbstndalton/noevia#2244: `/health` carries a worker heartbeat (whether a conversion is active, and how
//! long ago the worker last showed progress), so a worker that hangs while the HTTP front still answers
//! can be told from a slow healthy conversion. Synthetic worker children only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

/// `hang`: the worker takes the request and never replies, using no CPU. `spin`: it computes for 2.5 s
/// (its CPU time grows, no frame is sent), then replies.
const WORKER: &str = r#"
import json,struct,sys,time
def send(v):
 b=json.dumps(v).encode();sys.stdout.buffer.write(struct.pack('>I',len(b))+b);sys.stdout.buffer.flush()
send({'ready':True})
for line in sys.stdin:
 r=json.loads(line);d=open(r['path'],'rb').read()
 if d==b'hang':time.sleep(120)
 elif d==b'spin':
  end=time.monotonic()+2.5
  while time.monotonic()<end:pass
  send({'ok':{'text':'synthetic'}})
 else:send({'ok':{'text':'synthetic'}})
"#;

async fn serve() -> (
    tempfile::TempDir,
    u16,
    tokio::task::JoinHandle<std::io::Result<()>>,
) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("isolated_worker.py"), WORKER).unwrap();
    let mut config = docling_service::Config::production(directory.path().to_owned());
    config.python = "python3".into();
    config.ready_timeout = Duration::from_secs(5);
    config.short_timeout = Duration::from_secs(60);
    config.policy = docling_service::Policy::Python;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(docling_service::serve(listener, config));
    (directory, port, server)
}

async fn request(port: u16, head: String, body: &[u8]) -> (u16, Vec<u8>) {
    let mut socket = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut data = head.into_bytes();
    data.extend_from_slice(body);
    socket.write_all(&data).await.unwrap();
    let mut response = Vec::new();
    let _ = socket.read_to_end(&mut response).await;
    let split = response.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&response[..split])
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    (status, response[split + 4..].to_vec())
}

async fn health(port: u16) -> Value {
    let (status, body) = request(
        port,
        "GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n".into(),
        b"",
    )
    .await;
    assert_eq!(status, 200, "the front answers /health");
    serde_json::from_slice(&body).unwrap()
}

fn extract(port: u16, body: &'static [u8]) -> tokio::task::JoinHandle<(u16, Vec<u8>)> {
    tokio::spawn(async move {
        let head = format!(
            "POST /extract HTTP/1.0\r\nHost: localhost\r\nContent-Length: {}\r\nX-Document-Name: x.docx\r\n\r\n",
            body.len()
        );
        request(port, head, body).await
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hung_worker_shows_a_growing_idle_age_while_the_front_answers() {
    let (_directory, port, server) = serve().await;
    let idle = health(port).await;
    assert_eq!(
        idle["worker"],
        json!({"active": false, "idleMs": null}),
        "{idle}"
    );
    let pending = extract(port, b"hang");
    let started = Instant::now();
    loop {
        let now = health(port).await;
        if now["worker"]["active"] == true && now["worker"]["idleMs"].as_u64().unwrap_or(0) >= 1500
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "no stalled heartbeat within 15 s; last /health: {now}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    pending.abort();
    server.abort();
}

/// A worker that computes (its CPU time grows) is progressing even though it sends no frame.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computing_worker_keeps_a_fresh_heartbeat_and_goes_idle_after() {
    let (_directory, port, server) = serve().await;
    let pending = extract(port, b"spin");
    let started = Instant::now();
    let mut seen_active = 0;
    while !pending.is_finished() {
        let now = health(port).await;
        if now["worker"]["active"] == true {
            seen_active += 1;
            let idle = now["worker"]["idleMs"]
                .as_u64()
                .expect("idleMs while active");
            assert!(idle < 1000, "a computing worker is not stalled: {now}");
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the spin request ends"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        seen_active >= 5,
        "the conversion was seen active: {seen_active}"
    );
    let (status, _) = pending.await.unwrap();
    assert_eq!(status, 200);
    let after = health(port).await;
    assert_eq!(
        after["worker"],
        json!({"active": false, "idleMs": null}),
        "{after}"
    );
    server.abort();
}
