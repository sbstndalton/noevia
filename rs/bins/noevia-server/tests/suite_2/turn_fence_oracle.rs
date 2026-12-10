//! port-15 step 2: the front's turn fence registry (src/turn_fence.rs) replays core's own answers.
//! tests/fixtures/node-turn-fence.v1.json is recorded by tests/turn-fence-oracle.cjs from core's
//! server/turn-fence.cjs and the execute, grant, revoke and turn-fence bridges of
//! server/rust-chat-native.cjs at the core named in tests/fixtures/turn-fence-oracle.core-ref.
//! Every step's answer must be core's: tokens and handles as labels (the same label is the same
//! token, a new label a token never seen before). The execute steps replay the bridge's checks
//! (400, refused, unavailable, aborted, run, refused at the outbound write) with core's executor
//! stand-in: a write is sent only while the call's fence is open at the send.
//!
//! Re-record and compare against a core checkout: NOEVIA_TURN_FENCE_ORACLE_CORE=<checkout>
//! (a missing checkout fails the test; unset skips only that comparison).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::turn_fence::{
    is_token, parse_execute_fence, positive_safe_ms, safe_chat_id, text_field, Admission,
    ExecuteFacts, FenceCall, GrantAsk, GrantHandles, TurnFences, CAP, CHAT_ID_CAP, HELD_TTL_MS,
    SCOPE_CAP, SKEW_MS, USER_CAP,
};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

const FIXTURE: &str = include_str!("../fixtures/node-turn-fence.v1.json");
const PIN: &str = include_str!("../fixtures/turn-fence-oracle.core-ref");

struct World {
    f: TurnFences,
    g: GrantHandles<()>,
    by_label: HashMap<String, String>,
    by_token: HashMap<String, String>,
    counts: HashMap<char, usize>,
    base: i64,
    clock: i64,
    tombstones: HashSet<String>,
    no_redeem: bool,
}

fn s(v: &Value) -> Option<&str> {
    v.as_str()
}

impl World {
    fn new(base: i64, no_redeem: bool) -> Self {
        Self {
            f: TurnFences::new(),
            g: GrantHandles::new(),
            by_label: HashMap::new(),
            by_token: HashMap::new(),
            counts: HashMap::new(),
            base,
            clock: base,
            tombstones: HashSet::new(),
            no_redeem,
        }
    }

    fn label(&mut self, prefix: char, token: Option<String>) -> Value {
        let Some(t) = token else { return Value::Null };
        assert!(is_token(&t), "a minted token or handle is 32 hex: {t}");
        if let Some(l) = self.by_token.get(&t) {
            return json!(l);
        }
        let n = self.counts.entry(prefix).or_insert(0);
        *n += 1;
        let l = format!("{prefix}{n}");
        self.by_token.insert(t.clone(), l.clone());
        self.by_label.insert(l.clone(), t);
        json!(l)
    }

    /// A token argument: `{label}` one minted earlier, `{raw}` sent as is (a non-string: none).
    fn token(&self, a: &Value) -> Option<String> {
        if let Some(l) = a.get("label") {
            return self.by_label.get(l.as_str()?).cloned();
        }
        a.get("raw").and_then(Value::as_str).map(str::to_owned)
    }

    fn step(&mut self, st: &Value) -> Value {
        let op = st["op"].as_str().unwrap();
        match op {
            "clock" => {
                self.clock = self.base + st["at"].as_i64().unwrap();
                Value::Null
            }
            "restart" => {
                self.f = TurnFences::new();
                self.g = GrantHandles::new();
                Value::Null
            }
            "start" => {
                let t = match (s(&st["user"]), s(&st["chat"])) {
                    (Some(u), Some(c)) => self.f.start(u, c),
                    _ => None,
                };
                self.label('t', t)
            }
            "startTurn" => {
                let t = match (s(&st["user"]), s(&st["chat"]), s(&st["turn"])) {
                    (Some(u), Some(c), Some(turn)) => self.f.start_turn(u, c, turn),
                    _ => None,
                };
                self.label('t', t)
            }
            "startMany" => {
                let (u, p) = (s(&st["user"]).unwrap(), s(&st["prefix"]).unwrap());
                for i in 0..st["n"].as_u64().unwrap() {
                    self.f.start(u, &format!("{p}{i}"));
                }
                Value::Null
            }
            "known" => json!(match (s(&st["user"]), s(&st["chat"])) {
                (Some(u), Some(c)) => self.f.known(u, c),
                _ => false,
            }),
            "latest" => {
                let t = self.token(&st["token"]);
                json!(match (s(&st["user"]), s(&st["chat"]), t) {
                    (Some(u), Some(c), Some(t)) => self.f.latest(u, c, &t),
                    _ => false,
                })
            }
            "revoke" => {
                if let Some(u) = s(&st["user"]) {
                    let chat = match &st["chat"] {
                        Value::Null => Some(None),
                        Value::String(c) => Some(Some(c.as_str())),
                        _ => None,
                    };
                    if let Some(chat) = chat {
                        let at = positive_safe_ms(&st["at"]);
                        self.f.revoke(u, chat, at, self.clock);
                    }
                }
                Value::Null
            }
            "revokeMany" => {
                let (u, p) = (s(&st["user"]).unwrap(), s(&st["prefix"]).unwrap());
                let (at0, step) = (st["at0"].as_i64().unwrap(), st["stepMs"].as_i64().unwrap());
                for i in 0..st["n"].as_i64().unwrap() {
                    let at = self.base + at0 + i * step;
                    self.f
                        .revoke(u, Some(&format!("{p}{i}")), Some(at), self.clock);
                }
                Value::Null
            }
            "heldInForce" => {
                let at = positive_safe_ms(&st["approvedAt"]);
                let now = self.base + st["now"].as_i64().unwrap();
                json!(self.f.held_in_force(
                    s(&st["user"]).unwrap(),
                    s(&st["chat"]).unwrap(),
                    at,
                    now
                ))
            }
            "fenceOpen" => {
                let t = self.token(&st["token"]).unwrap_or_default();
                let call = FenceCall {
                    // core: deleted() answering anything but exactly false (or throwing) is gone.
                    deleted: st.get("deleted") != Some(&Value::Bool(false)),
                    aborted: st["aborted"].as_bool().unwrap(),
                    held: (!st["held"].is_null())
                        .then(|| positive_safe_ms(&st["held"]["approvedAt"])),
                    inner_open: st["inner"].as_bool(),
                };
                let now = self.base + st["now"].as_i64().unwrap();
                let open = self.f.fence_open(
                    s(&st["user"]).unwrap(),
                    s(&st["chat"]).unwrap(),
                    &t,
                    call,
                    now,
                );
                json!({"open": open, "innerStarted": call.inner_open.is_some()})
            }
            "size" => json!({"size": self.f.size(), "revocations": self.f.revocations()}),
            "tombstone" => {
                self.tombstones = st["chats"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                Value::Null
            }
            "opTurnFence" => {
                let b = &st["body"];
                let token = text_field(&b["user"], USER_CAP).and_then(|u| {
                    let chat = text_field(&b["chat"], CHAT_ID_CAP).map(safe_chat_id)?;
                    if chat.is_empty() {
                        return None;
                    }
                    self.f.start_turn(u, &chat, s(&b["turn"])?)
                });
                match token {
                    Some(t) => json!({"status": 200, "token": self.label('t', Some(t))}),
                    None => json!({"status": 400, "token": null}),
                }
            }
            "revokeBridge" => {
                let b = &st["body"];
                match (
                    text_field(&b["user"], USER_CAP),
                    text_field(&b["chat"], CHAT_ID_CAP),
                ) {
                    (Some(u), Some(c)) => {
                        self.f
                            .revoke(u, Some(&safe_chat_id(c)), Some(self.clock), self.clock);
                        json!({"status": 200, "body": {"revoked": true}})
                    }
                    _ => json!({"status": 400, "body": {"error": "user and chat are required."}}),
                }
            }
            "grant" => {
                let mut b =
                    json!({"exchangeKey": "qa-x", "binding": {"qa": true}, "scope": "qa-scope"});
                merge(&mut b, &st["body"]);
                let (status, handle) = self.grant(&b);
                let handle = self.label('h', handle);
                json!({"status": status, "granted": !handle.is_null(), "handle": handle})
            }
            "grantMany" => {
                let mut granted = 0;
                for _ in 0..st["n"].as_u64().unwrap() {
                    let b = json!({"user": st["user"], "chat": "qa-chat-g", "exchangeKey": "qa-x",
                        "binding": {"qa": true}, "scope": "qa-scope"});
                    if self.grant(&b).1.is_some() {
                        granted += 1;
                    }
                }
                json!({"granted": granted})
            }
            "execute" => self.execute(st),
            other => panic!("unknown step {other}"),
        }
    }

    /// The grant bridge: 400 for a malformed ask, else a handle when there is room.
    fn grant(&mut self, b: &Value) -> (u16, Option<String>) {
        let (Some(u), Some(c)) = (
            text_field(&b["user"], USER_CAP),
            text_field(&b["chat"], CHAT_ID_CAP),
        ) else {
            return (400, None);
        };
        let (Some(scope), true, Some(x)) = (
            text_field(&b["scope"], SCOPE_CAP),
            b["binding"].is_object(),
            text_field(&b["exchangeKey"], 200),
        ) else {
            return (400, None);
        };
        (200, self.g.issue(u, c, scope, x, (), self.clock))
    }

    fn execute(&mut self, st: &Value) -> Value {
        let mut b = json!({"user": "qa-user", "projectId": "qa-project", "name": "qa_write",
            "args": "{}", "allowed": ["qa_write"], "routes": [], "exchangeKey": "qa-x"});
        merge(&mut b, &st["body"]);
        if let Some(f) = st.get("fence") {
            let mut f = f.clone();
            if let Some(t) = f.get("token").cloned() {
                f["token"] = self.token(&t).map_or(Value::Null, Value::String);
            }
            b["turnFence"] = f;
        }
        if let Some(g) = st.get("grant") {
            let mut grant =
                json!({"chat": "qa-chat-g", "scope": "qa-scope", "binding": {"qa": true}});
            merge(&mut grant, g);
            let h = g["handle"].as_str().unwrap();
            grant["handle"] = json!(self.by_label.get(h).map_or(h, String::as_str));
            b["grant"] = grant;
        }
        let invalid = json!({"status": 400, "sent": 0});
        let user = text_field(&b["user"], USER_CAP).unwrap().to_owned();
        let name = text_field(&b["name"], 200).unwrap().to_owned();
        let chat_key = match &b["chatKey"] {
            Value::Null => None,
            Value::String(c) if c.encode_utf16().count() <= CHAT_ID_CAP => Some(c.clone()),
            _ => return invalid,
        };
        let exchange_key = match &b["exchangeKey"] {
            Value::String(x) if x.encode_utf16().count() <= 200 => Some(x.clone()),
            Value::String(_) => return invalid,
            _ => None,
        };
        let grant = match &b["grant"] {
            Value::Null => None,
            g => {
                let ask = g.is_object().then_some(()).and_then(|()| {
                    let handle = g["handle"].as_str().filter(|h| is_token(h))?;
                    let chat = text_field(&g["chat"], CHAT_ID_CAP)?;
                    let scope = text_field(&g["scope"], SCOPE_CAP)?;
                    g["binding"].is_object().then(|| GrantAsk {
                        handle: handle.to_owned(),
                        chat: chat.to_owned(),
                        scope: scope.to_owned(),
                    })
                });
                match (ask, exchange_key.as_deref().filter(|x| !x.is_empty())) {
                    (Some(a), Some(_)) => Some(a),
                    _ => return invalid,
                }
            }
        };
        let Ok((held, fence)) = parse_execute_fence(b.get("held"), b.get("turnFence")) else {
            return invalid;
        };
        let call = ExecuteFacts {
            user: user.clone(),
            chat_key,
            write: name != "qa_read",
            never_standing: name == "space_page_save",
            held,
            fence: fence.clone(),
            grant,
            exchange_key,
            redeem_available: !self.no_redeem,
        };
        let deleted = fence
            .as_ref()
            .is_some_and(|f| self.tombstones.contains(&f.chat));
        // Chat executor slice 2: through the native tool runner admission (tool_runner.rs), the entry production
        // calls. The fixture was recorded from a core that kept its own fences, so the front-owned rule is off here
        // (tests/tool_runner.rs covers it).
        let granted = match noevia_server::tool_runner::admit(
            &self.f,
            &mut self.g,
            &call,
            deleted,
            self.clock,
            false,
        ) {
            Admission::Refused => return json!({"status": 200, "redeem": "refused", "sent": 0}),
            Admission::Unavailable => {
                return json!({"status": 200, "redeem": "unavailable", "sent": 0})
            }
            Admission::Aborted => return json!({"status": 200, "redeem": "aborted", "sent": 0}),
            Admission::Proceed { grant } => grant.is_some(),
        };
        // The executor awaits, then sends its write through the call's fence (tool-write-fence.cjs).
        let mut aborted = false;
        if let Some(d) = st.get("during") {
            if d["op"] == "abort" {
                aborted = true;
            } else {
                self.step(d);
            }
        }
        if let Some(f) = &fence {
            let check = FenceCall {
                deleted: self.tombstones.contains(&f.chat),
                aborted,
                held: held.then_some(f.approved_at),
                inner_open: granted.then_some(true),
            };
            if !self
                .f
                .fence_open(&user, &f.chat, &f.token, check, self.clock)
            {
                return json!({"status": 200, "notRun": true, "sent": 0});
            }
        }
        json!({"status": 200, "ran": true, "failed": false, "sent": 1})
    }
}

fn merge(into: &mut Value, from: &Value) {
    if let (Value::Object(a), Value::Object(b)) = (into, from) {
        for (k, v) in b {
            a.insert(k.clone(), v.clone());
        }
    }
}

fn replay(doc: &Value) -> usize {
    let base = doc["base"].as_i64().unwrap();
    let mut steps = 0;
    for case in doc["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let no_redeem = case["opts"]["noRedeem"].as_bool().unwrap_or(false);
        let mut w = World::new(base, no_redeem);
        for (i, st) in case["steps"].as_array().unwrap().iter().enumerate() {
            let mut bare: Map<String, Value> = st.as_object().unwrap().clone();
            let want = bare.remove("out").unwrap();
            let got = w.step(&Value::Object(bare));
            assert_eq!(got, want, "case {name:?} step {i}: {st}");
            steps += 1;
        }
    }
    steps
}

#[test]
fn every_core_answer_is_replayed_identically() {
    let doc: Value = serde_json::from_str(FIXTURE).unwrap();
    let steps = replay(&doc);
    assert!(steps >= 300, "the oracle covers {steps} steps");
    assert_eq!(doc["cases"].as_array().unwrap().len(), 20);
}

#[test]
fn the_oracle_is_pinned_to_core_and_its_constants_are_ours() {
    let doc: Value = serde_json::from_str(FIXTURE).unwrap();
    let pin = PIN.trim();
    assert!(
        pin.len() == 40 && pin.bytes().all(|b| b.is_ascii_hexdigit()),
        "{pin}"
    );
    assert_eq!(doc["coreRef"], json!(pin));
    assert_eq!(doc["consts"]["CAP"], json!(CAP));
    assert_eq!(doc["consts"]["HELD_TTL_MS"], json!(HELD_TTL_MS));
    assert_eq!(doc["consts"]["SKEW_MS"], json!(SKEW_MS));
}

#[test]
fn a_fresh_recording_at_the_named_core_matches_the_fixture() {
    let Ok(core) = std::env::var("NOEVIA_TURN_FENCE_ORACLE_CORE") else {
        return;
    };
    let out =
        std::env::temp_dir().join(format!("qa-turn-fence-oracle-{}.json", std::process::id()));
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/turn-fence-oracle.cjs");
    let status = std::process::Command::new("node")
        .args([script, &core, out.to_str().unwrap(), PIN.trim()])
        .status()
        .expect("node runs");
    assert!(
        status.success(),
        "the recorder failed (a missing core checkout fails loudly)"
    );
    let fresh: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    let _ = std::fs::remove_file(&out);
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(
        fresh["coreRef"], fixture["coreRef"],
        "re-pin turn-fence-oracle.core-ref first"
    );
    assert_eq!(fresh, fixture);
}
