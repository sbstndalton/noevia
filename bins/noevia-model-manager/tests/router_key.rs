//! noevia#2122: the backend test and its model probe against a router that wants a key. Synthetic
//! values only; a fake llama-server on 127.0.0.1 and a fake Docker. No Docker daemon or model.
#![cfg(feature = "native-backend-control")]
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
use noevia_model_manager::{
    backends::Backends, router_key::RouterKey, BackendSpec, Container, DockerRead,
};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const KEY: &str = "qa-synthetic-router-key";
const NAME: &str = "127.0.0.1";

type Job<'a, T> = Pin<Box<dyn Future<Output = Result<T, &'static str>> + Send + 'a>>;

struct OneBackend(u16);
impl DockerRead for OneBackend {
    fn containers(&self) -> Job<'_, Vec<Container>> {
        Box::pin(async { Ok(Vec::new()) })
    }
    fn logs<'a>(&'a self, _: &'a str, _: usize) -> Job<'a, Vec<u8>> {
        Box::pin(async { Err("not used") })
    }
    fn backend_spec<'a>(&'a self, _: &'a str) -> Job<'a, Option<BackendSpec>> {
        let port = self.0;
        Box::pin(async move {
            Ok(Some(BackendSpec {
                ports: vec![(format!("{port}/tcp"), vec![])],
                cmd: Vec::new(),
                entrypoint: Vec::new(),
                env: Vec::new(),
            }))
        })
    }
    fn restart_backend<'a>(&'a self, _: &'a str) -> Job<'a, ()> {
        Box::pin(async { Err("not used") })
    }
}

/// llama-server with `--api-key`: every request needs it (the model list too, to prove it is sent).
async fn keyed_router(seen: Arc<Mutex<Vec<String>>>) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 65536];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let ok = request
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {KEY}"));
            seen.lock().unwrap().push(request.clone());
            let (status, body) = if !ok {
                (401, r#"{"error":{"message":"Invalid API Key"}}"#)
            } else if request.starts_with("GET ") {
                (
                    200,
                    r#"{"data":[{"id":"qa-model","status":{"value":"loaded"}}]}"#,
                )
            } else {
                (
                    200,
                    r#"{"choices":[{"message":{"content":"QA keyed answer"}}]}"#,
                )
            };
            let out = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(out.as_bytes()).await;
        }
    });
    port
}

async fn run(key: Option<&str>) -> (String, Vec<String>) {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let port = keyed_router(seen.clone()).await;
    let configured = RouterKey::from_lookup(|k| {
        (k == "ROUTER_API_KEY")
            .then(|| key.map(str::to_owned))
            .flatten()
    })
    .unwrap();
    let backends = Backends::with_clock(Some(8080), Arc::new(|| 1000.0))
        .unwrap()
        .with_router_key(&configured)
        .unwrap();
    let Ok(answer) = backends.test(&OneBackend(port), NAME, "QA hello", 8).await else {
        panic!("the test raised");
    };
    let seen = seen.lock().unwrap().clone();
    (answer, seen)
}

#[tokio::test]
async fn the_probe_and_the_test_carry_the_key_when_set() {
    let (answer, seen) = run(Some(KEY)).await;
    assert!(answer.contains("QA keyed answer"), "{answer}");
    assert!(!answer.contains(KEY));
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[1].starts_with("POST /v1/chat/completions "));
}

#[tokio::test]
async fn unset_nothing_is_sent_and_a_keyed_router_refuses() {
    let (answer, seen) = run(None).await;
    assert!(answer.contains("401"), "{answer}");
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(!seen[0].to_ascii_lowercase().contains("authorization"));
}
