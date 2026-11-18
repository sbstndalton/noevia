#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
//! The policy: production asks the worker for engine.py's `raw` and applies crates/docling-extract to
//! the raw results, asking for each picture's PNG separately. The retired extract.py target is only
//! reachable by setting `Config::policy` (the transport tests' pinned Python reference).
use docling_service::{Config, Failure, Policy, Worker};
use serde_json::json;
use std::time::Duration;
use tokio::time::Instant;

fn fixture(policy: Policy) -> (tempfile::TempDir, Config) {
    let directory = tempfile::tempdir().unwrap();
    // Test collaborator: answers by the target it was started with, without importing any engine. Every
    // request line is appended to calls.log so the tests can see what was asked.
    std::fs::write(directory.path().join("isolated_worker.py"), r#"
import json,os,struct,sys
def send(v):
 b=json.dumps(v).encode();sys.stdout.buffer.write(struct.pack('>I',len(b))+b);sys.stdout.buffer.flush()
target=sys.argv[2]
log=open(os.path.join(os.path.dirname(sys.argv[0]),'calls.log'),'a')
send({'ready':True})
for line in sys.stdin:
 r=json.loads(line);log.write(line);log.flush()
 if 'picture' in r:
  i=r['picture']
  if i is None:send({'ok':None})
  elif i==2:send({'error':True})
  elif i==3:send({'ok':{'png':None}})
  elif i==9:send({'ok':{'png':'not base64!'}})
  else:send({'ok':{'png':'AQID'}})
  continue
 d=open(r['path'],'rb').read()
 if target!='engine:raw':send({'ok':{'target':target,'request':r}})
 elif d==b'notraw':send({'ok':{'pages':[]}})
 elif d==b'badpng':send({'ok':{'page_count':1,'grouped':{'1':['x']},'native':{'1':'word '*60},
  'pictures':[{'page':1,'image':True,'caption':'','text':''}]*10}})
 else:send({'ok':{'page_count':3,'converted_pages':[1,2,3],'grouped':{'1':['Title','Body'],'2':[' '],'3':['Three']},
  'grouped_last':3,'native':{'2':'word '*60,'3':'layer text of page three'},
  'pictures':[{'page':1,'image':True,'caption':' Chart ','text':''},{'page':3,'image':False,'caption':'','text':''},
   {'page':3,'image':True,'caption':'','text':''},{'page':3,'image':True,'caption':'','text':''},
   {'page':3,'image':True,'caption':' Map ','text':' words '}]}})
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
    // Page 1 was read by OCR (engine text, no text layer) and picture 1 has no image: neither is asked
    // for. Picture 2 raised in the engine and picture 3 is too small: both skipped, as extract.py does.
    // Then the worker is told to drop the document's pictures.
    let asked: Vec<_> = calls(&directory)
        .into_iter()
        .filter_map(|c| c.get("picture").cloned())
        .collect();
    assert_eq!(asked, [json!(2), json!(3), json!(4), json!(null)]);
    // Without figures the same raw reply has no OCR marks, no figures key and no picture calls.
    // Truncate, not remove: the fake keeps the log open for appending.
    std::fs::write(directory.path().join("calls.log"), "").unwrap();
    let plain = worker.convert(&path, "a.pdf", deadline()).await.unwrap();
    assert!(plain.get("figures").is_none() && plain["pages"][0].get("ocr").is_none());
    assert_eq!(calls(&directory).len(), 1);
    // A reply that is not the raw shape is a conversion failure, and the warm worker stays usable.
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

#[tokio::test]
async fn a_picture_reply_that_is_not_base64_fails_the_conversion() {
    let (directory, config) = fixture(Policy::Rust);
    let path = directory.path().join("input.pdf");
    std::fs::write(&path, "badpng").unwrap();
    let mut worker = Worker::new(config);
    let deadline = || Instant::now() + Duration::from_secs(5);
    assert_eq!(
        worker.convert_with(&path, "a.pdf", true, deadline()).await,
        Err(Failure::Conversion)
    );
    // Picture 9 answered garbage: nothing after it was asked for, and no figures were returned.
    let asked: Vec<_> = calls(&directory)
        .into_iter()
        .filter_map(|c| c.get("picture").cloned())
        .collect();
    assert_eq!(asked.last(), Some(&json!(9)));
    worker.stop().await;
}
