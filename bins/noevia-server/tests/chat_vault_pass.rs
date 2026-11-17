//! Replays `fixtures/node-chat-vault-pass.v1.json` (written by `record_chat_vault_pass.cjs` from noevia-core's own
//! chat-vault-mirror.cjs): every recorded pass must come out of `chat_vault_pass::pass` the same: its outcome, its log
//! lines, every call it makes to the files client, the index it writes, and the notes it leaves in the vault. Recorded
//! at the core commit in `fixtures/node-chat-vault-pass.core-ref`. The in-memory files client and its rules are the
//! recorder's (see its header).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use chat_mirror_sched::BoxFut;
use js_json::JValue;
use noevia_server::chat_vault_pass::{pass, Fault, Host, Lists, Op, Outcome, Read, Stat};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Mutex;

const USER: &str = "11111111-2222-4333-8444-555555555555";

fn boom(status: u16) -> Fault {
    Fault::new(Some(status), "boom")
}

struct World {
    enabled: bool,
    tombstones: Option<HashSet<String>>,
    histories: JValue,
    brains: JValue,
    files: BTreeMap<String, (String, String)>,
    dirs: BTreeSet<String>,
    index: JValue,
    lists: Option<JValue>,
    fail: JValue,
    counter: u64,
    trash: Vec<Value>,
    trace: Vec<String>,
    logs: Vec<String>,
}

impl Default for World {
    fn default() -> Self {
        World {
            enabled: false,
            tombstones: None,
            histories: JValue::Null,
            brains: JValue::Null,
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
            index: JValue::Null,
            lists: None,
            fail: JValue::Null,
            counter: 0,
            trash: Vec::new(),
            trace: Vec::new(),
            logs: Vec::new(),
        }
    }
}

struct Fake(Mutex<World>);

impl World {
    fn failed(&self, kind: &str, key: &str) -> bool {
        matches!(self.fail.get(kind), JValue::Arr(a) if a.iter().any(|v| v.as_str() == Some(key)))
    }
}

fn summary(content: &str, version: &str) -> Value {
    let mut out = json!({
        "version": version,
        "len": content.len(),
        "sha": Sha256::digest(content.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>(),
    });
    if content.len() <= 1500 {
        out["text"] = json!(content);
    }
    out
}

impl Host for Fake {
    fn enabled(&self, _: &str) -> bool {
        self.0.lock().unwrap().enabled
    }
    fn lists(&self, _: &str) -> Result<Lists, String> {
        let w = self.0.lock().unwrap();
        if w.fail.get("lists").truthy() {
            return Err("boom".into());
        }
        let list = |v: &JValue| match v {
            JValue::Arr(a) => a.clone(),
            _ => Vec::new(),
        };
        let all = w.lists.clone().unwrap_or(JValue::Null);
        Ok(Lists {
            free_chats: list(all.get("freeChats")),
            projects: list(all.get("projects")),
        })
    }
    fn deleted(&self, _: &str) -> Option<HashSet<String>> {
        self.0.lock().unwrap().tombstones.clone()
    }
    fn read_history(&self, _: &str, chat: &str) -> Result<JValue, String> {
        let w = self.0.lock().unwrap();
        if w.failed("history", chat) {
            return Err("boom".into());
        }
        Ok(match w.histories.get(chat) {
            JValue::Undefined => JValue::Arr(Vec::new()),
            h => h.clone(),
        })
    }
    fn read_brain(&self, _: &str, chat: &str) -> Option<JValue> {
        let w = self.0.lock().unwrap();
        if w.failed("brain", chat) {
            return None;
        }
        match w.brains.get(chat) {
            JValue::Undefined | JValue::Null => None,
            b => Some(b.clone()),
        }
    }
    fn index_read(&self, _: &str) -> JValue {
        self.0.lock().unwrap().index.clone()
    }
    fn index_write(&self, _: &str, state: &JValue) -> Result<(), String> {
        let mut w = self.0.lock().unwrap();
        if w.fail.get("index").truthy() {
            return Err("boom".into());
        }
        w.index = state.clone();
        Ok(())
    }
    fn log(&self, line: &str) {
        self.0.lock().unwrap().logs.push(line.to_string());
    }
    fn read(&self, _: &str, path: &str) -> BoxFut<Result<Read, Fault>> {
        let mut w = self.0.lock().unwrap();
        w.trace.push(format!("read {path}"));
        let out = if w.failed("read", path) {
            Err(boom(500))
        } else {
            w.files.get(path).map_or(Err(boom(404)), |(c, v)| {
                Ok(Read {
                    content: Some(c.clone()),
                    version: Some(v.clone()),
                })
            })
        };
        Box::pin(async move { out })
    }
    fn write(
        &self,
        _: &str,
        path: &str,
        content: &str,
        version: Option<&str>,
    ) -> BoxFut<Result<Option<String>, Fault>> {
        let mut w = self.0.lock().unwrap();
        w.trace
            .push(format!("write {path} v={}", version.unwrap_or("null")));
        let out = if w.failed("write", path) {
            Err(boom(500))
        } else if w.files.get(path).map(|(_, v)| v.as_str()) != version {
            Err(boom(409))
        } else {
            w.counter += 1;
            let next = format!("v{}", w.counter);
            w.files
                .insert(path.to_string(), (content.to_string(), next.clone()));
            Ok(Some(next))
        };
        Box::pin(async move { out })
    }
    fn mkdir(&self, _: &str, path: &str) -> BoxFut<Result<(), Fault>> {
        let mut w = self.0.lock().unwrap();
        w.trace.push(format!("mkdir {path}"));
        let out = if w.failed("mkdir", path) {
            Err(boom(500))
        } else if !w.dirs.insert(path.to_string()) {
            Err(boom(405))
        } else {
            Ok(())
        };
        Box::pin(async move { out })
    }
    fn ops(&self, _: &str, op: Op) -> BoxFut<Result<Option<Stat>, Fault>> {
        let mut w = self.0.lock().unwrap();
        let (name, path, dest, version) = match &op {
            Op::Move {
                path,
                destination,
                version,
            } => ("move", path, Some(destination), version.clone()),
            Op::Delete { path, version } => ("delete", path, None, version.clone()),
            Op::Preserve { path, version } => ("preserve", path, None, version.clone()),
            Op::Stat { path } => ("stat", path, None, None),
        };
        w.trace.push(format!(
            "ops {name} {path}{} v={}",
            dest.map_or(String::new(), |d| format!(" -> {d}")),
            version.as_deref().unwrap_or("null")
        ));
        let out = (|| {
            if w.failed("ops", &format!("{name} {path}")) {
                return Err(boom(500));
            }
            let file = w.files.get(path.as_str()).cloned();
            if name == "stat" {
                return match file {
                    Some((_, v)) => Ok(Some(Stat {
                        is_dir: false,
                        version: Some(v),
                    })),
                    None if w.dirs.contains(path.as_str()) => Ok(Some(Stat {
                        is_dir: true,
                        version: None,
                    })),
                    None => Err(boom(404)),
                };
            }
            let Some((content, v)) = file else {
                return Err(boom(404));
            };
            if name == "preserve" {
                let mut s = summary(&content, &v);
                s["path"] = json!(path);
                s["how"] = json!("preserve");
                w.trash.push(s);
                return Ok(None);
            }
            if version.as_deref() != Some(v.as_str()) {
                return Err(boom(409));
            }
            if name == "delete" {
                w.files.remove(path.as_str());
                let mut s = summary(&content, &v);
                s["path"] = json!(path);
                s["how"] = json!("delete");
                w.trash.push(s);
            } else {
                let dest = dest.unwrap();
                if w.files.contains_key(dest.as_str()) {
                    return Err(boom(409));
                }
                w.files.remove(path.as_str());
                w.files.insert(dest.clone(), (content, v));
            }
            Ok(None)
        })();
        Box::pin(async move { out })
    }
}

/// `{"$repeat": [text, n]}` stands for text repeated n times.
fn expand(v: &JValue) -> JValue {
    match v {
        JValue::Arr(a) => JValue::Arr(a.iter().map(expand).collect()),
        JValue::Obj(items) => match items.as_slice() {
            [(k, JValue::Arr(r))] if k == "$repeat" => JValue::Str(
                r[0].as_str()
                    .unwrap()
                    .repeat(r[1].as_num().unwrap() as usize),
            ),
            _ => JValue::Obj(items.iter().map(|(k, x)| (k.clone(), expand(x))).collect()),
        },
        other => other.clone(),
    }
}

fn json_of(v: &JValue) -> Value {
    serde_json::from_str(&js_json::stringify(v).unwrap_or_else(|| "null".into())).unwrap()
}

fn tombstones(v: &JValue) -> Option<HashSet<String>> {
    match v {
        JValue::Arr(a) => Some(
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
        ),
        _ => None,
    }
}

#[tokio::test]
async fn every_recorded_pass_comes_out_the_same() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/node-chat-vault-pass.v1.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; record it with record_chat_vault_pass.cjs",
            file.display()
        )
    });
    let input = js_json::parse(&text).expect("fixture");
    let expected: Value = serde_json::from_str(&text).unwrap();
    let JValue::Arr(cases) = input.get("cases") else {
        panic!("no cases");
    };
    assert!(cases.len() >= 40, "{} cases", cases.len());
    let mut passes = 0;
    for (n, case) in cases.iter().enumerate() {
        let name = case.get("name").as_str().unwrap().to_string();
        let spec = case.get("input");
        let mut world = World {
            enabled: spec.get("enabled") != &JValue::Bool(false),
            tombstones: match spec.get("tombstones") {
                JValue::Arr(_) => tombstones(spec.get("tombstones")),
                _ => Some(HashSet::new()),
            },
            histories: expand(spec.get("histories")),
            brains: spec.get("brains").clone(),
            index: match spec.get("index") {
                JValue::Undefined => JValue::Null,
                v => v.clone(),
            },
            ..World::default()
        };
        if let JValue::Obj(files) = spec.get("files") {
            for (p, f) in files {
                world.files.insert(
                    p.clone(),
                    (
                        f.get("content").as_str().unwrap().into(),
                        f.get("version").as_str().unwrap().into(),
                    ),
                );
            }
        }
        if let JValue::Arr(dirs) = spec.get("dirs") {
            world.dirs = dirs
                .iter()
                .filter_map(|d| d.as_str().map(str::to_string))
                .collect();
        }
        let host = Fake(Mutex::new(world));
        let JValue::Arr(steps) = spec.get("steps") else {
            panic!("{name}: no steps");
        };
        for (s, step) in steps.iter().enumerate() {
            {
                let mut w = host.0.lock().unwrap();
                if let JValue::Bool(b) = step.get("enabled") {
                    w.enabled = *b;
                }
                if !matches!(step.get("tombstones"), JValue::Undefined) {
                    w.tombstones = tombstones(step.get("tombstones"));
                }
                if !matches!(step.get("lists"), JValue::Undefined) {
                    w.lists = Some(step.get("lists").clone());
                }
                if !matches!(step.get("histories"), JValue::Undefined) {
                    w.histories = expand(step.get("histories"));
                }
                if !matches!(step.get("brains"), JValue::Undefined) {
                    w.brains = step.get("brains").clone();
                }
                if !matches!(step.get("fail"), JValue::Undefined) {
                    w.fail = step.get("fail").clone();
                }
                if let JValue::Obj(set) = step.get("vaultSet") {
                    for (p, f) in set {
                        if f.is_nullish() {
                            w.files.remove(p);
                        } else {
                            w.files.insert(
                                p.clone(),
                                (
                                    f.get("content").as_str().unwrap().into(),
                                    f.get("version").as_str().unwrap().into(),
                                ),
                            );
                        }
                    }
                }
                w.trace.clear();
                w.logs.clear();
                w.trash.clear();
            }
            let dirty: Vec<String> = match step.get("dirty") {
                JValue::Arr(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect(),
                _ => Vec::new(),
            };
            let outcome = pass(&host, USER, &dirty).await;
            let w = host.0.lock().unwrap();
            let got = json!({
                "outcome": match outcome { Outcome::Done => "done", Outcome::Off => "off", Outcome::Failed => "failed" },
                "logs": w.logs,
                "trace": w.trace,
                "index": json_of(&w.index),
                "vault": w.files.iter().map(|(p, (c, v))| (p.clone(), summary(c, v))).collect::<serde_json::Map<_, _>>(),
                "dirs": w.dirs,
                "trash": w.trash,
            });
            let want = &expected["cases"][n]["steps"][s];
            assert_eq!(
                &got["outcome"], &want["outcome"],
                "{name} step {s}: outcome"
            );
            assert_eq!(&got["logs"], &want["logs"], "{name} step {s}: logs");
            assert_eq!(&got["trace"], &want["trace"], "{name} step {s}: calls");
            assert_eq!(&got["index"], &want["index"], "{name} step {s}: index");
            assert_eq!(&got["trash"], &want["trash"], "{name} step {s}: trash");
            assert_eq!(&got["dirs"], &want["dirs"], "{name} step {s}: folders");
            assert_eq!(&got["vault"], &want["vault"], "{name} step {s}: vault");
            passes += 1;
        }
    }
    assert!(passes >= 150, "{passes} passes");
}
