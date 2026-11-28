#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
//! The policy: production asks the worker for engine.py's `raw` (protocol v2: sizes only) and applies
//! crates/docling-extract to them, fetching the text in capped slices and each picture's PNG separately.
//! The retired extract.py target is only reachable by setting `Config::policy` (the transport tests'
//! pinned Python reference).
use docling_service::{Config, Failure, Policy, Worker};
use serde_json::json;
use std::time::Duration;
use tokio::time::Instant;

fn fixture(policy: Policy) -> (tempfile::TempDir, Config) {
    let directory = tempfile::tempdir().unwrap();
    // Test collaborator: answers by the target it was started with, without importing any engine. Every
    // request line is appended to calls.log so the tests can see what was asked. For engine:raw it keeps
    // the last document's texts, text layers and pictures, as engine.py does, and answers the follow-up
    // requests (a request without a path) from them.
    std::fs::write(directory.path().join("isolated_worker.py"), r#"
import json,os,struct,sys
def send(v):
 b=json.dumps(v).encode();sys.stdout.buffer.write(struct.pack('>I',len(b))+b);sys.stdout.buffer.flush()
def vis(t):return sum(1 for c in t if not c.isspace())
target=sys.argv[2]
log=open(os.path.join(os.path.dirname(sys.argv[0]),'calls.log'),'a')
send({'ready':True})
pid_log=open(os.path.join(os.path.dirname(sys.argv[0]),'pids.log'),'a')
pid_log.write(f'{os.getpid()}\n');pid_log.flush()
cache_log=open(os.path.join(os.path.dirname(sys.argv[0]),'cache.log'),'a')
mode=b'';texts={};native={};pics=[];cached=False
for line in sys.stdin:
 r=json.loads(line);log.write(line);log.flush()
 if 'path' not in r:
  if r=={'release':True}:
   if mode==b'badrelease':send({'error':True})
   elif mode==b'badreleaseval':send({'ok':{'still':'cached'}})
   else:
    texts={};native={};pics=[];cached=False
    send({'ok':None})
  elif 'text' in r:
   if mode in (b'texterror',b'badrelease',b'badreleaseval'):send({'error':True})
   else:send({'ok':{'text':texts[r['text']][:r['chars']]}})
  elif 'native' in r:
   t=native[r['native']];o=r['from'];c=r['chars'];send({'ok':{'text':t[o:o+c],'whole':o+c>=len(t)}})
  elif 'picture' in r:
   p=pics[r['picture']];send({'ok':{'page':p[0],'image':p[1],'caption':p[2].strip()[:300],'text':p[3].strip()[:4000]}})
  elif 'png' in r:
   i=r['png']
   if i==2:send({'error':True})
   elif i==3:send({'ok':{'png':None}})
   elif i==9:send({'ok':{'png':'not base64!'}})
   else:send({'ok':{'png':'AQID'}})
  else:send({'error':True})
  continue
 cache_log.write(f'{os.getpid()}:{int(cached)}\n');cache_log.flush()
 d=open(r['path'],'rb').read();mode=d
 if target!='engine:raw':send({'ok':{'target':target,'request':r}});continue
 cached=True
 if d==b'notraw':send({'ok':{'page_count':1,'grouped':{'1':['x']}}});continue
 if d==b'badpng':
  texts={1:'x'};native={1:'word '*60};pics=[(1,True,'','')]*10
 else:
  texts={1:'Title\n\nBody',2:' ',3:'Three'};native={2:'word '*60,3:'layer text of page three'}
  pics=[(1,True,' Chart ',''),(3,False,'',''),(3,True,'',''),(3,True,'',''),(3,True,' Map ',' words ')]
 send({'ok':{'page_count':len(texts),'converted_pages':sorted(texts),'grouped_last':max(texts),
  'pages':{str(n):{'length':len(t),'visible':vis(t)} for n,t in texts.items()},
  'native':{str(n):{'length':len(t),'visible':vis(t)} for n,t in native.items()},'pictures':len(pics)}})
"#).unwrap();
    let mut config = Config::production(directory.path().to_owned());
    config.python = "python3".into();
    config.ready_timeout = Duration::from_secs(2);
    config.policy = policy;
    (directory, config)
}

fn calls(directory: &tempfile::TempDir) -> Vec<serde_json::Value> {
    std::fs::read_to_string(directory.path().join("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Every request line without a path: the follow-ups of the policy, in order.
fn follow_requests(directory: &tempfile::TempDir) -> Vec<serde_json::Value> {
    calls(directory)
        .into_iter()
        .filter(|c| c.get("path").is_none())
        .collect()
}

#[test]
fn production_is_the_rust_policy() {
    // Whatever the retired switch says: the environment does not select the Python policy any more.
    let config = Config::production(std::path::PathBuf::from("/app"));
    assert_eq!(config.policy, Policy::Rust);
    assert_eq!(Policy::Python.target(), "extract:extract");
    assert_eq!(Policy::Rust.target(), "engine:raw");
}

#[tokio::test]
async fn the_python_reference_reply_is_returned_untouched() {
    let (directory, config) = fixture(Policy::Python);
    let path = directory.path().join("input.pdf");
    std::fs::write(&path, "x").unwrap();
    let mut worker = Worker::new(config);
    let reply = worker
        .convert_range(
            &path,
            "a.pdf",
            true,
            Some((1, 2)),
            Instant::now() + Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(reply["target"], "extract:extract");
    assert_eq!(
        reply["request"],
        json!({"path": path, "name": "a.pdf", "figures": true, "pages": [1, 2]})
    );
    worker.stop().await;
}

#[tokio::test]
async fn rust_applies_the_policy_and_asks_only_for_the_pictures_it_returns() {
    let (directory, config) = fixture(Policy::Rust);
    let path = directory.path().join("input.pdf");
    std::fs::write(&path, "x").unwrap();
    let mut worker = Worker::new(config);
    let deadline = || Instant::now() + Duration::from_secs(5);
    let reply = worker
        .convert_with(&path, "a.pdf", true, deadline())
        .await
        .unwrap();
    assert_eq!(
        reply,
        json!({
            "pages": [
                {"number": 1, "text": "Title\n\nBody", "status": "native", "method": "docling", "truncated": false, "ocr": true},
                {"number": 2, "text": "word ".repeat(60).trim_end(), "status": "degraded", "method": "pdfium",
                 "truncated": false, "reason": "native-fallback", "ocr": false},
                {"number": 3, "text": "Three", "status": "native", "method": "docling", "truncated": false, "ocr": false},
            ],
            "total": 3,
            "truncatedPages": false,
            "figures": [
                {"page": 3, "index": 4, "mime": "image/png", "data": "AQID", "caption": "Map", "text": "words"},
            ],
        })
    );
    // The exact follow-ups: each page's text sliced to what the caps allow (page 2 is read from the text
    // layer: read in one raw chunk of 262,144 characters), then every picture's metadata. Page 1
    // was read by OCR (engine text, no text layer), so picture 0 is looked at but its PNG is not asked
    // for; picture 1 has no image: no PNG either. Picture 2's encoder raised and picture 3 is too small:
    // both skipped, as extract.py does. Then the worker is told to drop the conversion's cache.
    assert_eq!(
        follow_requests(&directory),
        [
            json!({"text": 1, "chars": 11}),
            json!({"native": 2, "from": 0, "chars": 262_144}),
            json!({"text": 3, "chars": 5}),
            json!({"picture": 0}),
            json!({"picture": 1}),
            json!({"picture": 2}),
            json!({"png": 2}),
            json!({"picture": 3}),
            json!({"png": 3}),
            json!({"picture": 4}),
            json!({"png": 4}),
            json!({"release": true}),
        ]
    );
    // Without figures the same raw reply has no OCR marks, no figures key and no picture calls.
    // Truncate, not remove: the fake keeps the log open for appending.
    std::fs::write(directory.path().join("calls.log"), "").unwrap();
    let plain = worker.convert(&path, "a.pdf", deadline()).await.unwrap();
    assert!(plain.get("figures").is_none() && plain["pages"][0].get("ocr").is_none());
    assert_eq!(calls(&directory).len(), 5);
    assert_eq!(
        follow_requests(&directory),
        [
            json!({"text": 1, "chars": 11}),
            json!({"native": 2, "from": 0, "chars": 262_144}),
            json!({"text": 3, "chars": 5}),
            json!({"release": true}),
        ]
    );
    // A reply that is not the v2 raw shape (here the old one, with the page texts in it) is a conversion
    // failure, and the warm worker stays usable.
    std::fs::write(&path, "notraw").unwrap();
    assert_eq!(
        worker.convert(&path, "a.pdf", deadline()).await,
        Err(Failure::Conversion)
    );
    std::fs::write(&path, "x").unwrap();
    assert_eq!(
        worker.convert(&path, "a.pdf", deadline()).await.unwrap(),
        plain
    );
    // Refusals of the policy (a range on anything but a PDF) are conversion failures too.
    assert_eq!(
        worker
            .convert_range(&path, "a.docx", false, Some((1, 1)), deadline())
            .await,
        Err(Failure::Conversion)
    );
    worker.stop().await;
}

fn pids(directory: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_to_string(directory.path().join("pids.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn cache_states(directory: &tempfile::TempDir) -> Vec<String> {
    std::fs::read_to_string(directory.path().join("cache.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn a_picture_reply_that_is_not_base64_fails_and_releases_cached_document() {
    let (directory, config) = fixture(Policy::Rust);
    let path = directory.path().join("input.pdf");
    std::fs::write(&path, "badpng").unwrap();
    let mut worker = Worker::new(config);
    let deadline = || Instant::now() + Duration::from_secs(5);
    assert_eq!(
        worker.convert_with(&path, "a.pdf", true, deadline()).await,
        Err(Failure::Conversion)
    );
    // #3103: Png 9 answered garbage; nothing further is read from the document, and the worker
    // confirms release before the request returns.
    let follows = follow_requests(&directory);
    assert_eq!(
        follows.get(follows.len() - 2..),
        Some(&[json!({"png": 9}), json!({"release": true})][..]),
        "{follows:?}"
    );
    // Before the next conversion arrives, the worker cache is empty (0).
    std::fs::write(&path, "x").unwrap();
    assert!(worker.convert(&path, "a.pdf", deadline()).await.is_ok());
    assert!(
        cache_states(&directory).iter().all(|s| s.ends_with(":0")),
        "worker still held cached data before next conversion: {:?}",
        cache_states(&directory)
    );
    worker.stop().await;
}

#[tokio::test]
async fn an_error_to_a_text_request_releases_cache_and_keeps_the_warm_worker() {
    let (directory, config) = fixture(Policy::Rust);
    let path = directory.path().join("input.pdf");
    std::fs::write(&path, "texterror").unwrap();
    let mut worker = Worker::new(config);
    let deadline = || Instant::now() + Duration::from_secs(5);
    assert_eq!(
        worker.convert(&path, "a.pdf", deadline()).await,
        Err(Failure::Conversion)
    );
    assert_eq!(
        follow_requests(&directory),
        [json!({"text": 1, "chars": 11}), json!({"release": true})]
    );
    // The same warm worker answers the next document with an empty cache.
    std::fs::write(&path, "x").unwrap();
    assert!(worker.convert(&path, "a.pdf", deadline()).await.is_ok());
    assert_eq!(
        pids(&directory).len(),
        1,
        "warm worker was unexpectedly restarted"
    );
    assert!(
        cache_states(&directory).iter().all(|s| s.ends_with(":0")),
        "worker still held cached data: {:?}",
        cache_states(&directory)
    );
    worker.stop().await;
}

#[tokio::test]
async fn failed_policy_initialization_releases_cached_document_before_next_conversion() {
    let (directory, config) = fixture(Policy::Rust);
    let path = directory.path().join("input.pdf");
    std::fs::write(&path, "x").unwrap();
    let mut worker = Worker::new(config);
    let deadline = || Instant::now() + Duration::from_secs(5);
    // Plan::new refuses a page range on a non-PDF after the worker already cached the raw document.
    assert_eq!(
        worker
            .convert_range(&path, "a.docx", false, Some((1, 1)), deadline())
            .await,
        Err(Failure::Conversion)
    );
    assert_eq!(follow_requests(&directory), [json!({"release": true})]);
    // RawConversion parse failure (`notraw`) also releases before returning.
    std::fs::write(directory.path().join("calls.log"), "").unwrap();
    std::fs::write(&path, "notraw").unwrap();
    assert_eq!(
        worker.convert(&path, "a.pdf", deadline()).await,
        Err(Failure::Conversion)
    );
    assert_eq!(follow_requests(&directory), [json!({"release": true})]);
    // Next conversion starts with empty cache in the same worker.
    std::fs::write(&path, "x").unwrap();
    assert!(worker.convert(&path, "a.pdf", deadline()).await.is_ok());
    assert_eq!(pids(&directory).len(), 1);
    assert!(
        cache_states(&directory).iter().all(|s| s.ends_with(":0")),
        "worker still held cached data: {:?}",
        cache_states(&directory)
    );
    worker.stop().await;
}

#[tokio::test]
async fn unconfirmed_release_after_policy_failure_stops_the_worker() {
    for mode in ["badrelease", "badreleaseval"] {
        let (directory, config) = fixture(Policy::Rust);
        let path = directory.path().join("input.pdf");
        std::fs::write(&path, mode).unwrap();
        let mut worker = Worker::new(config);
        let deadline = || Instant::now() + Duration::from_secs(5);
        assert_eq!(
            worker.convert(&path, "a.pdf", deadline()).await,
            Err(Failure::Conversion),
            "{mode}"
        );
        assert_eq!(
            follow_requests(&directory),
            [json!({"text": 1, "chars": 11}), json!({"release": true})],
            "{mode}"
        );
        // Because release was not confirmed, the worker was stopped; the next conversion spawns a
        // fresh worker process with an empty cache.
        std::fs::write(&path, "x").unwrap();
        assert!(
            worker.convert(&path, "a.pdf", deadline()).await.is_ok(),
            "{mode}"
        );
        let started = pids(&directory);
        assert_eq!(
            started.len(),
            2,
            "{mode}: expected fresh worker after failed release, got {started:?}"
        );
        assert_ne!(started[0], started[1], "{mode}");
        assert!(
            cache_states(&directory).iter().all(|s| s.ends_with(":0")),
            "{mode}: {:?}",
            cache_states(&directory)
        );
        worker.stop().await;
    }
}
