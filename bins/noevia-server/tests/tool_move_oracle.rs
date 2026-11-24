//! port-20: the native #1550 tool-capable move against core's own.
//!
//! The live oracle runs core's real `toolCapableRoute` (tools-mode.cjs) with its template verdict
//! `createToolsGate().allowsTools` (chat-template-caps.cjs over core's dav-parse.wasm) on core's real
//! llama.cpp manager `props` (llamacpp-manager.cjs over http.cjs fetchJson) against a recording
//! `/props` stub, and `chat_tool_move_native` against the same stub logic in Rust, case by case: the
//! exact `/props` request paths each side sends (and how many, cache and shared lookups included), the
//! outcome (moved, model, role, or a throw), the `[tools]` move line, the routingDecision after the
//! move and routeSource for the moved role. It FAILS (never skips) when `NOEVIA_CORE_CHECKOUT` is
//! unset or the checkout lacks the files it runs.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use chat_prepare::roles::Role;
use js_json::JValue;
use noevia_server::chat_tool_move_native as native;
use noevia_server::model_maint::router::Router;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Templates the stub serves, by mode (synthetic).
const TOOLS_TEMPLATE: &str = "{% if tools %}{{ tools | tojson }}{% endif %}{{ messages }}";
const RAISE_TEMPLATE: &str = "{{ raise_exception('Conversation roles must alternate') }}";

/// The cases. `props` maps a model to its stub mode; `calls` is how many times the whole move runs
/// on one gate (the cache); `concurrent` asks the routed model twice at once first (shared lookup).
const CASES: &str = r#"[
  {"name":"routed_takes_tools","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart","code":"qa-code"},"props":{"qa-fast":"tools"}},
  {"name":"move_to_smart","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart","code":"qa-code"},"props":{"qa-fast":"raise","qa-smart":"tools"}},
  {"name":"move_to_code","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart","code":"qa-code"},"props":{"qa-fast":"raise","qa-smart":"raise","qa-code":"tools"}},
  {"name":"none_takes_tools","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart","code":"qa-code"},"props":{"qa-fast":"raise","qa-smart":"raise","qa-code":"raise"}},
  {"name":"smart_same_model_skipped","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-fast","code":"qa-code"},"props":{"qa-fast":"raise","qa-code":"tools"}},
  {"name":"routed_smart_to_fast","model":"qa smart/27b","routed":"smart","roles":{"fast":"qa-fast","smart":"qa smart/27b"},"props":{"qa smart/27b":"raise","qa-fast":"tools"}},
  {"name":"creative_to_code","model":"qa-creative","routed":"creative","roles":{"fast":"qa-fast","smart":"qa-smart","code":"qa-code","creative":"qa-creative"},"props":{"qa-creative":"raise","qa-smart":"raise","qa-code":"tools"},"classified":"code"},
  {"name":"props_404_is_unknown","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"404"}},
  {"name":"template_not_text","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"number"}},
  {"name":"template_too_large","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"big"}},
  {"name":"template_blank","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"blank"}},
  {"name":"cache_second_turn","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"raise","qa-smart":"tools"},"calls":2},
  {"name":"unknown_cached_too","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"404"},"calls":2},
  {"name":"shared_lookup","model":"qa-fast","routed":"fast","roles":{"fast":"qa-fast","smart":"qa-smart"},"props":{"qa-fast":"tools"},"concurrent":true},
  {"name":"roles_null_refused","model":"qa-fast","routed":"fast","roles":null,"props":{"qa-fast":"raise"}},
  {"name":"roles_null_allowed","model":"qa-fast","routed":"fast","roles":null,"props":{"qa-fast":"tools"}}
]"#;

/// The stub's reply for one model: `(status, body)`. Same logic as the Node stub.
fn reply(mode: &str) -> (u16, String) {
    match mode {
        "tools" => (
            200,
            js_json::stringify(&JValue::obj([(
                "chat_template",
                JValue::from(TOOLS_TEMPLATE),
            )]))
            .unwrap(),
        ),
        "raise" => (
            200,
            js_json::stringify(&JValue::obj([(
                "chat_template",
                JValue::from(RAISE_TEMPLATE),
            )]))
            .unwrap(),
        ),
        "number" => (200, r#"{"chat_template":5}"#.into()),
        "blank" => (200, r#"{"chat_template":"  "}"#.into()),
        "big" => (
            200,
            format!(r#"{{"chat_template":"{}"}}"#, "x".repeat(256 * 1024 + 1)),
        ),
        _ => (404, r#"{"error":"no such model"}"#.into()),
    }
}

const NODE: &str = r#"
'use strict';
const path = require('node:path');
const http = require('node:http');
for (const k of ['log', 'info', 'warn', 'error', 'debug']) console[k] = (...a) => process.stderr.write(a.map(String).join(' ') + '\n');
const root = process.argv[1];
const cases = JSON.parse(process.argv[2]);
const [TOOLS_T, RAISE_T] = [process.argv[3], process.argv[4]];
const sr = (f) => require(path.join(root, 'server', f));
const { fetchJson } = sr('http.cjs');
const { createToolsGate } = sr('chat-template-caps.cjs');
const { toolCapableRoute } = sr('tools-mode.cjs');
const { routeSource } = sr('system-one-router.cjs');
function reply(mode) {
  switch (mode) {
    case 'tools': return [200, JSON.stringify({ chat_template: TOOLS_T })];
    case 'raise': return [200, JSON.stringify({ chat_template: RAISE_T })];
    case 'number': return [200, '{"chat_template":5}'];
    case 'blank': return [200, '{"chat_template":"  "}'];
    case 'big': return [200, JSON.stringify({ chat_template: 'x'.repeat(256 * 1024 + 1) })];
    default: return [404, '{"error":"no such model"}'];
  }
}
async function runCase(c) {
  const requests = [];
  const server = http.createServer((req, res) => {
    requests.push(req.url);
    const model = new URL(req.url, 'http://x').searchParams.get('model');
    const [status, text] = reply(c.props[model] || '404');
    setTimeout(() => { res.writeHead(status, { 'content-type': 'application/json' }); res.end(text); }, 20);
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const mm = sr('llamacpp-manager.cjs').createLlamaCppManager({ baseUrl: `http://127.0.0.1:${server.address().port}`, fetchJson });
  const gate = createToolsGate();
  const allowsTools = (m) => gate.allowsTools(mm, m, undefined);
  if (c.concurrent) await Promise.all([allowsTools(c.model), allowsTools(c.model)]);
  const outs = [];
  for (let i = 0; i < (c.calls || 1); i++) {
    try {
      // chat.cjs ~1381 with no Inference machine roles: localRoles(autoRoles()) is autoRoles().
      const moved = await toolCapableRoute({ model: c.model, routedRole: c.routed, roles: c.roles, allowsTools });
      const decision = { status: 'accepted', role: c.classified || c.routed, confidence: 0.9, reason: 'QA decision', effectiveRole: c.routed };
      const after = moved.rerouted ? { ...decision, effectiveRole: moved.role } : decision;
      outs.push({ moved, line: moved.rerouted ? `[tools] ${c.model} cannot take tools; this Automatic turn needs a tool and goes to ${moved.role} (${moved.model})` : null,
        decision: after, source: routeSource({ wantsAuto: true, classification: { role: c.classified || c.routed, routingDecision: decision }, effectiveRole: moved.role }) });
    } catch (e) { outs.push({ thrown: true }); }
  }
  server.close();
  return { name: c.name, requests, outs };
}
(async () => {
  const results = [];
  for (const c of cases) results.push(await runCase(c));
  process.stdout.write(JSON.stringify(results));
  process.exit(0);
})().catch((e) => { console.error(e); process.exit(1); });
"#;

type Seen = Arc<Mutex<Vec<String>>>;

async fn stub(props: JValue) -> (String, Seen) {
    let seen: Seen = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let s = Arc::clone(&seen);
    let app = axum::Router::new().fallback(move |req: axum::extract::Request| {
        let s = Arc::clone(&s);
        let props = props.clone();
        async move {
            let uri = req.uri().to_string();
            s.lock().unwrap().push(uri.clone());
            let model = req
                .uri()
                .query()
                .unwrap_or("")
                .split('&')
                .find_map(|kv| kv.strip_prefix("model="))
                .map(|m| urlencoding_decode(m))
                .unwrap_or_default();
            let (status, text) = reply(props.get(&model).as_str().unwrap_or("404"));
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            axum::response::Response::builder()
                .status(status)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(text))
                .unwrap()
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://127.0.0.1:{port}"), seen)
}

/// `decodeURIComponent` for the stub's synthetic names (ASCII only).
fn urlencoding_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn role_of(s: &str) -> Role {
    *Role::ALL.iter().find(|r| r.as_str() == s).unwrap()
}

async fn run_native(c: &JValue) -> (Vec<String>, Vec<JValue>) {
    let (base, seen) = stub(c.get("props").clone()).await;
    let router = Router::new(&base, None).unwrap();
    let gate = native::ToolsGate::new();
    let model = c.get("model").as_str().unwrap();
    let routed = role_of(c.get("routed").as_str().unwrap());
    let classified = role_of(c.get("classified").as_str().unwrap_or(routed.as_str()));
    if c.get("concurrent").truthy() {
        tokio::join!(
            gate.allows_tools(Some(&router), model),
            gate.allows_tools(Some(&router), model)
        );
    }
    let calls = match c.get("calls") {
        JValue::Num(n) => *n as usize,
        _ => 1,
    };
    let mut outs = Vec::new();
    for _ in 0..calls {
        match native::route(&gate, Some(&router), model, routed, c.get("roles")).await {
            Ok(m) => {
                let decision = JValue::obj([
                    ("status", JValue::from("accepted")),
                    ("role", JValue::from(classified.as_str())),
                    ("confidence", JValue::Num(0.9)),
                    ("reason", JValue::from("QA decision")),
                    ("effectiveRole", JValue::from(routed.as_str())),
                ]);
                outs.push(JValue::obj([
                    (
                        "moved",
                        JValue::obj([
                            ("rerouted", JValue::Bool(m.rerouted)),
                            ("model", m.model.clone()),
                            ("role", JValue::from(m.role.as_str())),
                        ]),
                    ),
                    (
                        "line",
                        m.log_line().unwrap().map_or(JValue::Null, JValue::from),
                    ),
                    ("decision", m.decision(&decision)),
                    (
                        "source",
                        JValue::from(noevia_server::chat_decision_native::route_source(
                            &decision,
                            classified == m.role,
                        )),
                    ),
                ]));
            }
            Err(u) => {
                assert_eq!(u.0, "tool-move-roles");
                outs.push(JValue::obj([("thrown", JValue::Bool(true))]));
            }
        }
    }
    let seen = seen.lock().unwrap().clone();
    (seen, outs)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "live: needs node and NOEVIA_CORE_CHECKOUT (run with --ignored; fails if checkout missing)"]
async fn live_core_tool_move_parity_oracle() {
    let core = PathBuf::from(std::env::var("NOEVIA_CORE_CHECKOUT").expect(
        "NOEVIA_CORE_CHECKOUT must point to a noevia-core checkout (oracle must not skip)",
    ));
    for rel in [
        "server/chat-template-caps.cjs",
        "server/tools-mode.cjs",
        "server/llamacpp-manager.cjs",
        "server/http.cjs",
        "server/system-one-router.cjs",
        "server/wasm/dav-parse.wasm",
    ] {
        assert!(
            core.join(rel).is_file(),
            "NOEVIA_CORE_CHECKOUT={} is missing required file {rel}",
            core.display()
        );
    }
    let out = std::process::Command::new("node")
        .arg("-e")
        .arg(NODE)
        .arg(&core)
        .arg(CASES)
        .arg(TOOLS_TEMPLATE)
        .arg(RAISE_TEMPLATE)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node must run the tool-move oracle");
    assert!(
        out.status.success(),
        "node oracle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let core_out = js_json::wtf16::parse(&String::from_utf8(out.stdout).unwrap()).unwrap();
    let JValue::Arr(core_cases) = core_out else {
        panic!("oracle output")
    };
    let JValue::Arr(cases) = js_json::wtf16::parse(CASES).unwrap() else {
        unreachable!()
    };
    assert_eq!(core_cases.len(), cases.len());
    let mut moved = 0;
    for (c, k) in cases.iter().zip(&core_cases) {
        let name = c.get("name").as_str().unwrap();
        assert_eq!(k.get("name").as_str(), Some(name));
        let (seen, outs) = run_native(c).await;
        let core_seen: Vec<String> = match k.get("requests") {
            JValue::Arr(r) => r.iter().map(|v| v.as_str().unwrap().to_owned()).collect(),
            _ => panic!("requests"),
        };
        assert_eq!(seen, core_seen, "{name}: /props requests");
        let ours = js_json::stringify(&JValue::Arr(outs.clone())).unwrap();
        let theirs = js_json::stringify(k.get("outs")).unwrap();
        assert_eq!(ours, theirs, "{name}: outcome");
        moved += outs
            .iter()
            .filter(|o| o.get("moved").get("rerouted") == &JValue::Bool(true))
            .count();
    }
    // The cases do exercise both outcomes.
    assert!(moved >= 4, "moves seen: {moved}");
}

#[tokio::test]
async fn gate_is_bounded_and_unknown_without_router() {
    let g = native::ToolsGate::new();
    assert!(g.allows_tools(None, "qa-model").await);
    assert_eq!(g.size(), 1);
    g.mark_unsupported("qa-model");
    assert!(!g.allows_tools(None, "qa-model").await);
}
