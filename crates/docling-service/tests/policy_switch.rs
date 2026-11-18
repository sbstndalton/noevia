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
def prefix(t,k):
 seen=0
 for i,c in enumerate(t):
  if not c.isspace():
   seen+=1
   if seen>=k:return t[:i+1],i+1==len(t)
 return t,True
target=sys.argv[2]
log=open(os.path.join(os.path.dirname(sys.argv[0]),'calls.log'),'a')
send({'ready':True})
mode=b'';texts={};native={};pics=[]
for line in sys.stdin:
 r=json.loads(line);log.write(line);log.flush()
 if 'path' not in r:
  if r=={'release':True}:send({'ok':None})
  elif 'text' in r:
   if mode==b'texterror':send({'error':True})
   else:send({'ok':{'text':texts[r['text']][:r['chars']]}})
  elif 'native' in r:
   t,w=prefix(native[r['native']],r['visible']);send({'ok':{'text':t,'whole':w}})
  elif 'picture' in r:
   p=pics[r['picture']];send({'ok':{'page':p[0],'image':p[1],'caption':p[2],'text':p[3]}})
  elif 'png' in r:
   i=r['png']
   if i==2:send({'error':True})
   elif i==3:send({'ok':{'png':None}})
   elif i==9:send({'ok':{'png':'not base64!'}})
   else:send({'ok':{'png':'AQID'}})
  else:send({'error':True})
  continue
 d=open(r['path'],'rb').read();mode=d
 if target!='engine:raw':send({'ok':{'target':target,'request':r}});continue
 if d==b'notraw':send({'ok':{'page_count':1,'grouped':{'1':['x']}}});continue
 if d==b'badpng':
  texts={1:'x'};native={1:'word '*60};pics=[(1,True,'','')]*10
 else:
  texts={1:'Title\n\nBody',2:' ',3:'Three'};native={2:'word '*60,3:'layer text of page three'}
  pics=[(1,True,' Chart ',''),(3,False,'',''),(3,True,'',''),(3,True,'',''),(3,True,' Map ',' words ')]
 send({'ok':{'page_count':len(texts),'converted_pages':sorted(texts),'grouped_last':max(texts),
  'pages':{str(n):{'length':len(t),'visible':vis(t)} for n,t in texts.items()},
  'native':{str(n):{'visible':vis(t)} for n,t in native.items()},'pictures':len(pics)}})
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
    // layer: one more than the page cap in visible characters), then every picture's metadata. Page 1
    // was read by OCR (engine text, no text layer), so picture 0 is looked at but its PNG is not asked
    // for; picture 1 has no image: no PNG either. Picture 2's encoder raised and picture 3 is too small:
    // both skipped, as extract.py does. Then the worker is told to drop the conversion's cache.
    assert_eq!(
        follow_requests(&directory),
        [
            json!({"text": 1, "chars": 11}),
            json!({"native": 2, "visible": 200_001}),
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
            json!({"native": 2, "visible": 200_001}),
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
    // Png 9 answered garbage: nothing after it was asked for (no release either), and no figures were
    // returned.
    assert_eq!(follow_requests(&directory).last(), Some(&json!({"png": 9})));
    worker.stop().await;
}

#[tokio::test]
async fn an_error_to_a_text_request_fails_the_conversion_and_keeps_the_worker() {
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
        [json!({"text": 1, "chars": 11})]
    );
    // The same warm worker answers the next document.
    std::fs::write(&path, "x").unwrap();
    assert!(worker.convert(&path, "a.pdf", deadline()).await.is_ok());
    worker.stop().await;
}
