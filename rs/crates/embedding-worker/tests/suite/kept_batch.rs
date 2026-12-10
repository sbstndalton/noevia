//! sbstndalton/noevia#2363: a batch whose publication lost only its ownership proof is published
//! again from the vectors already computed, without a second engine call.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use embedding_worker::{fill::*, http::Http, *};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

struct LosesProofOnce {
    publications: Arc<AtomicUsize>,
}
impl Store for LosesProofOnce {
    fn missing(
        &self,
        _: &Index,
        _: &Target,
        _: usize,
        _: &BTreeSet<i64>,
    ) -> Result<Option<Vec<Row>>, String> {
        Ok(Some(vec![Row {
            id: 1,
            hash: "hash".into(),
            text: "synthetic".encode_utf16().collect(),
        }]))
    }
    fn remaining(&self, _: &Index, _: &Target) -> Result<usize, String> {
        Ok(0)
    }
    fn current(&self, _: u64, _: &Control) -> bool {
        true
    }
    fn publish(
        &self,
        _: &Index,
        _: &Target,
        rows: &[Row],
        vectors: &[Vec<f32>],
        _: u64,
        control: &Control,
    ) -> Result<usize, String> {
        assert_eq!(vectors, [vec![1.0, 2.0]]);
        if self.publications.fetch_add(1, Ordering::SeqCst) == 0 {
            control.suspend();
            return Err("ownership proof expired during publication".into());
        }
        Ok(rows.len())
    }
}

async fn engine(calls: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let calls = Arc::clone(&calls);
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let n = socket.read(&mut buffer).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&request);
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
                calls.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"data":[{"index":0,"embedding":[1.0,2.0]}]}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

#[tokio::test]
async fn a_batch_that_lost_its_proof_is_not_embedded_twice() {
    let calls = Arc::new(AtomicUsize::new(0));
    let publications = Arc::new(AtomicUsize::new(0));
    let base = engine(Arc::clone(&calls)).await;
    let http = Http::new("", None, &base, None).unwrap();
    let filler = Filler {
        store: LosesProofOnce {
            publications: Arc::clone(&publications),
        },
        embedder: http.clone(),
    };
    let index = Index {
        user: None,
        project: "p".into(),
    };
    let target = Target {
        profile: "nomic-v1".into(),
        model: "synthetic".into(),
        base_url: None,
    };
    let exclude = BTreeSet::new();
    let first = filler
        .fill(&index, &target, 4, &exclude, 0, &Control::default())
        .await;
    assert!(first.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let second = filler
        .fill(&index, &target, 4, &exclude, 0, &Control::default())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.embedded, 1);
    assert_eq!(publications.load(Ordering::SeqCst), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the vectors were reused");
    // Used once: a later batch of the same text is embedded again.
    filler
        .fill(&index, &target, 4, &exclude, 0, &Control::default())
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
