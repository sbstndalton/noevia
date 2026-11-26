//! port-11 live oracle: a project's image assets on a native prepared turn, against real
//! `noevia-core` (`createChatHandler` with `nativeHandoff`, at the pin in
//! `chat-prepare-native-oracle-core.ref`). Real asset files (png, jpg, webp, gif, a 6 MiB one, a
//! corrupt one, an empty one, a symlink to a file outside the asset folder, ids that look like
//! paths, and more than 12 assets) sit in the asset folder core reads.
//!
//! - A turn that attaches none (`turnImageIds: []`, or ids matching no asset): core reads no asset
//!   file, and the native wire (`unattached_images` + `unattached_pass` on core's wire for the same
//!   turn without assets) is core's frame `messages`, exactly (Code route note included).
//! - A turn attaching any one of them, or sending no list: core reads (or names it missing); the
//!   native turn defers (`assets-attached`, `assets-unnamed`) and never reads.
//! - `turnImageIds` shapes: the native check agrees with core's `requestShapeError`.
//!
//! MUST FAIL (never skip) when `NOEVIA_CORE_CHECKOUT` is unset or not at the pin.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use js_json::JValue;
use noevia_server::chat_prepare_native::{
    unattached_images, unattached_pass, valid_turn_image_ids,
};
use std::path::{Path, PathBuf};

/// A user dir with nothing in it (no RAG index): multimodal off makes no look anyway.
fn no_user_dir() -> &'static Path {
    Path::new("/nonexistent/port21-no-user-dir")
}

const SCRIPT: &str = r#"
'use strict';
const path = require('node:path');
for (const k of ['log', 'info', 'warn', 'error', 'debug']) console[k] = (...a) => { process.stderr.write(a.map(String).join(' ') + '\n'); };
const fs = require('node:fs');
const os = require('node:os');
const { EventEmitter } = require('node:events');
const root = process.argv[1];
const serverRequire = (f) => require(path.join(root, 'server', f));
const { createChatHandler } = serverRequire('chat.cjs');
const toolboxesLib = serverRequire('toolboxes.cjs');
const { missingRoles, staleRolesError } = serverRequire('auto-roles-check.cjs');
const { requestShapeError } = serverRequire('chat-mode.cjs');
process.env.MODEL_MANAGER_KIND = 'llamacpp';
process.env.INFERENCE_BASE_URL = 'http://qa-engine.invalid';
process.env.TZ = 'UTC';
const NOW = 1767225600000;
Date.now = () => NOW;
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'port11-oracle-'));
const tb = toolboxesLib.createToolboxes({ mcpBoxes: () => [], offered: () => true, prefill: { budgetFor: () => null, rateFor: () => null } });
const coreBox = tb.allToolboxes()[0];
const PIXEL = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const FILES = {
  'img-png': PIXEL,
  'img-jpg': Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0, 16, 0x4a, 0x46, 0x49, 0x46, 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0xff, 0xd9]),
  'img-webp': Buffer.concat([Buffer.from('RIFF'), Buffer.from([26, 0, 0, 0]), Buffer.from('WEBPVP8L'), Buffer.from([13, 0, 0, 0, 0x2f, 0, 0, 0, 0x10, 0x07, 0x10, 0x11, 0x11, 0x88, 0x88, 0xfe, 0x07, 0])]),
  'img-gif': Buffer.from('R0lGODlhAQABAIAAAP///wAAACH5BAEAAAAALAAAAAABAAEAAAICRAEAOw==', 'base64'),
  'img-large': Buffer.alloc(6 * 1024 * 1024, 0x41),
  'img-corrupt': Buffer.from([0x89, 0x50, 0x4e, 0x47, 0xde, 0xad, 0xbe, 0xef, 0, 0xff]),
  'img-empty': Buffer.alloc(0),
};
const ASSETS = [
  { id: 'img-png', name: 'pixel.png', mime: 'image/png' },
  { id: 'img-jpg', name: 'he said "hi".jpg', mime: 'image/jpeg' },
  { id: 'img-webp', name: 'café ü.webp', mime: 'image/webp' },
  { id: 'img-gif', name: 'anim.gif', mime: 'image/gif' },
  { id: 'img-large', name: 'large.png', mime: 'image/png' },
  { id: 'img-corrupt', name: 'corrupt.png', mime: 'image/png' },
  { id: 'img-empty', name: 'empty.png', mime: 'image/png' },
  { id: 'img-link', name: 'link.png', mime: 'image/png' },
  { id: 'img-gone', name: 'gone.png', mime: 'image/png' },
  { id: '../qa-outside-secret.txt', name: 'traversal.png', mime: 'image/png' },
  { id: 'a/b', name: 'slash.png', mime: 'image/png' },
  { id: '..', name: 'dots.png', mime: 'image/png' },
  { id: '', name: 'empty-id.png', mime: 'image/png' },
  { id: 'img-dir', name: 'dir.png', mime: 'image/png' },
  ...Array.from({ length: 14 }, (_, i) => ({ id: `img-m${String(i).padStart(2, '0')}`, name: `many ${i}.png`, mime: 'image/png' })),
];
function workspace(name, projects) {
  const wsDir = path.join(dir, name.replace(/[^a-zA-Z0-9_-]/g, '_'));
  const assetDir = path.join(wsDir, 'project-assets');
  fs.mkdirSync(wsDir, { recursive: true });
  fs.writeFileSync(path.join(wsDir, 'free-chats.json'), '[]');
  fs.writeFileSync(path.join(wsDir, 'projects.json'), JSON.stringify({ projects }));
  fs.writeFileSync(path.join(wsDir, 'qa-outside-secret.txt'), 'QA-SECRET');
  for (const p of projects) {
    const d = path.join(assetDir, p.id);
    fs.mkdirSync(path.join(d, 'img-dir'), { recursive: true });
    for (const [id, bytes] of Object.entries(FILES)) fs.writeFileSync(path.join(d, id), bytes);
    for (let i = 0; i < 14; i++) fs.writeFileSync(path.join(d, `img-m${String(i).padStart(2, '0')}`), PIXEL);
    fs.symlinkSync(path.join(wsDir, 'qa-outside-secret.txt'), path.join(d, 'img-link'));
    fs.writeFileSync(path.join(assetDir, 'qa-outside-secret.txt'), 'QA-SECRET');
  }
  return wsDir;
}
async function runCase(c) {
  const wsDir = workspace(c.name, c.projects);
  const reads = [];
  const fsRec = { ...fs, readFileSync: (p, ...a) => { const s = String(p); if (s.includes('project-assets') || s.includes('secret')) reads.push(path.relative(wsDir, s)); return fs.readFileSync(p, ...a); } };
  const handler = createChatHandler({
    fs: fsRec, path, crypto: require('node:crypto'), fetch: async () => { throw new Error('unexpected fetch'); },
    HISTORY_CAP: 1000, DEFAULT_PROVIDER_ID: 'default', DIARY_BASE: 'http://qa-diary.invalid', TOOL_RESULT_CAP: 8000,
    reasoningEffort: serverRequire('reasoning-effort.cjs'), diaryExtras: serverRequire('diary-extras.cjs'),
    createToolExchange: serverRequire('tool-exchange.cjs').createToolExchange,
    rag: { filesContext: async () => ({ text: '', sources: [] }) },
    prefill: { recordSample() {}, budgetFor: () => null }, reduceToolResult: (t) => ({ text: String(t) }),
    authService: { diaryEnabled: () => false, db: { prepare: () => ({ get: () => undefined }) } },
    toolPolicy: { mode: () => 'allow' },
    modelManager: { enabled: true, baseUrl: 'http://qa-engine.invalid', props: async () => ({}), acquireLease: async () => null },
    requestScope: { getStore: () => ({ authn: { user: { id: 'qa-user', role: 'admin' } }, workspace: { userId: 'qa-user', dir: wsDir } }) },
    currentWorkspace: () => ({ userId: 'qa-user', dir: wsDir, assetDir: (pid) => path.join(wsDir, 'project-assets', String(pid).replace(/[^a-zA-Z0-9_-]/g, '')) }),
    json: (res, status, payload) => { res.status = status; res.jsonBody = payload; res.writableEnded = true; },
    getProject: (id) => c.projects.find((p) => p.id === id) || null,
    getProvider: () => ({ id: 'default', label: 'Local inference', baseUrl: 'http://qa-engine.invalid', apiKey: '', shared: true, capabilities: { jsonSchemaParam: true } }),
    providerHeaders: () => ({}), saveChats: () => [], endpointApproved: () => true, diaryHeaders: () => ({}),
    autoRoles: () => c.roles || null, lastLoadedModel: () => 'good',
    classifyFastOrSmart: async (msg) => {
      const ar = serverRequire('auto-router.cjs').createAutoRouter({});
      if (c.roles && c.roles.code && ar.heuristicWantsCode(msg)) return { role: 'code', routingDecision: null };
      return { role: ar.heuristicWantsSmart(msg) ? 'smart' : 'fast', routingDecision: null };
    },
    servedCatalogue: async () => [{ name: 'good', loaded: true, labels: [] }],
    modelsInstalled: async () => [{ name: 'good', loaded: true, labels: [] }],
    missingRoles, staleRolesError,
    visionProbe: async () => ({ supported: true, reason: null }), visionDescriptions: new Map(),
    skillsIndexFor: () => [], chatSkillRouter: { select: async () => ({ loaded: [] }) },
    chatToolRouter: { select: async (ids) => ({ ids, routed: false }) }, chatFramingEnabled: () => false, freeChats: () => [],
    DEFAULT_TOOLBOXES: ['core'], CONNECTOR_BOXES: new Set(['gdrive']), connectedBoxes: () => [], allToolboxes: () => [coreBox],
    resolveTools: tb.resolveTools, isWriteTool: () => false, executeToolCall: async () => 'unused',
    oauthServerIds: () => new Set(), accountReady: () => false, chatWideApproved: () => false, awaitApproval: async () => 'deny',
    recordUsage() {}, recordToolUse() {}, sourceJobs: { settle: async () => ({ notReady: [], aborted: false }) },
    chatTitles: { save() {}, autoNamed: () => true }, grantContext: async () => ({ holder: { kind: 'absent' } }),
    routingModes: { enabled: () => false }, toolGate: null,
    brainContext: { enabled: () => false, chats: () => [], read: () => null, maxChars: () => 2000 },
    nativeHandoff: { requested: () => true, capabilities: () => new Set(['skills', 'once', 'turn-fence', 'images']), supervising: () => false },
  });
  const res = new EventEmitter();
  res.status = 200; res.chunks = []; res.headersSent = false; res.writableEnded = false;
  res.writeHead = (s) => { res.status = s; res.headersSent = true; };
  res.write = (chunk) => { res.chunks.push(String(chunk)); };
  res.end = () => { res.writableEnded = true; };
  const req = { headers: { 'x-noevia-chat-handoff': 'qa-oracle-handoff-secret-0123456789abcdef', 'x-noevia-chat-handoff-caps': 'skills,once,turn-fence,images' } };
  await handler.handleChat(req, res, c.body, { user: { id: 'qa-user', role: 'admin' } });
  const lines = res.chunks.join('').split('\n').map((l) => l.replace(/^data:\s*/, '').trim()).filter((l) => l.startsWith('{')).map((l) => JSON.parse(l));
  const prepared = lines.find((e) => e.type === 'prepared') || null;
  return { name: c.name, status: res.status, messages: !prepared ? null : /^(native|twin):/.test(c.name) ? prepared.messages : [], // deferred cases: no megabytes of data URLs
    imageParts: prepared ? JSON.stringify(prepared.messages).split("\"image_url\"").length - 1 : 0, imageWarning: prepared?.skills?.imageWarning ?? null, events: lines.filter((e) => e.type === 'status').map((e) => e.id), reads, body: c.body, project: c.projects[0] };
}
const manual = (assets) => [{ id: 'pa', name: 'QA assets', routing: 'manual', model: 'good', toolsMode: 'manual', toolboxes: [], files: [], assets }];
const auto = (assets) => [{ id: 'pa', name: 'QA assets', routing: 'auto', toolsMode: 'manual', toolboxes: [], files: [], assets }];
const code = { fast: 'good', smart: 'good', code: 'good' };
const codeMsg = 'Fix this bug:\n```rust\nfn main() { panic!(); }\n```';
const history = [{ role: 'user', content: 'QA before' }, { role: 'assistant', content: 'QA ok' }];
const cases = [
  { name: 'native:none', projects: manual(ASSETS), body: { projectId: 'pa', chatId: 'pc1', message: 'QA what is here?', history: [], turnImageIds: [] } },
  { name: 'twin:none', projects: manual([]), body: { projectId: 'pa', chatId: 'pc1', message: 'QA what is here?', history: [], turnImageIds: [] } },
  { name: 'native:unknown', projects: manual(ASSETS), body: { projectId: 'pa', chatId: 'pc2', message: 'QA hi', history, turnImageIds: ['img-nope'] } },
  { name: 'twin:unknown', projects: manual([]), body: { projectId: 'pa', chatId: 'pc2', message: 'QA hi', history, turnImageIds: ['img-nope'] } },
  { name: 'native:code', roles: code, projects: auto(ASSETS), body: { projectId: 'pa', chatId: 'pc3', message: codeMsg, history: [], turnImageIds: [] } },
  { name: 'twin:code', roles: code, projects: auto([]), body: { projectId: 'pa', chatId: 'pc3', message: codeMsg, history: [], turnImageIds: [] } },
  ...ASSETS.slice(0, 14).map((a) => ({ name: `attached:${a.id}`, projects: manual(ASSETS), body: { projectId: 'pa', chatId: 'pc4', message: 'QA look', history: [], turnImageIds: [a.id] } })),
  { name: 'attached:many', projects: manual(ASSETS), body: { projectId: 'pa', chatId: 'pc5', message: 'QA look', history: [], turnImageIds: ASSETS.slice(14, 26).map((a) => a.id) } },
  { name: 'unnamed', projects: manual(ASSETS), body: { projectId: 'pa', chatId: 'pc6', message: 'QA look', history: [] } },
];
const shapes = [[], ['a'], ['x'.repeat(80)], ['x'.repeat(81)], [''], [1], 'a', null, {}, Array.from({ length: 12 }, (_, i) => `i${i}`), Array.from({ length: 13 }, (_, i) => `i${i}`), ['é'.repeat(80)], ['😀'.repeat(40)], ['😀'.repeat(41)]];
(async () => {
  const out = [];
  for (const c of cases) out.push(await runCase(c));
  if (requestShapeError({ message: 'x' }) !== null) throw new Error('base body refused');
  const shapeOut = shapes.map((v) => ({ v, refused: requestShapeError({ message: 'x', turnImageIds: v }) !== null }));
  process.stdout.write(JSON.stringify({ dir, out, shapes: shapeOut }));
  process.exit(0);
})().catch((err) => { console.error(err); process.exit(1); });
"#;

fn core_checkout() -> PathBuf {
    let core = std::env::var_os("NOEVIA_CORE_CHECKOUT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .expect("NOEVIA_CORE_CHECKOUT must point to a noevia-core checkout (oracle must not skip)");
    let pin = include_str!("chat-prepare-native-oracle-core.ref").trim();
    for rel in [
        "server/chat.cjs",
        "server/chat-mode.cjs",
        "server/toolboxes.cjs",
    ] {
        assert!(
            core.join(rel).is_file(),
            "NOEVIA_CORE_CHECKOUT={} is missing {rel}",
            core.display()
        );
    }
    if core.join(".git").exists() {
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(&core)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse");
        assert_eq!(
            String::from_utf8_lossy(&head.stdout).trim(),
            pin,
            "NOEVIA_CORE_CHECKOUT must be at the oracle pin"
        );
    }
    core
}

/// Core's twin wire without the Code route note `prepare` (its trailing part) already wrote:
/// `unattached_pass` writes it after the unattached note, as chat.cjs's vision step does.
fn without_code_note(mut wire: Vec<JValue>) -> Vec<JValue> {
    let suffix = format!("\n\n{}", chat_prepare::shadow::CODE_ROUTE_NOTE);
    for m in &mut wire {
        if m.get("role").as_str() == Some("system") {
            let text = m.get("content").as_str().unwrap().to_owned();
            let stripped = text
                .strip_suffix(&suffix)
                .expect("twin has the Code route note")
                .to_owned();
            if let JValue::Obj(items) = m {
                js_json::wtf16::set(items, "content", JValue::Str(stripped));
            }
        }
    }
    wire
}

fn reads(r: &JValue) -> &[JValue] {
    match r.get("reads") {
        JValue::Arr(a) => a,
        _ => panic!("reads"),
    }
}

#[test]
#[ignore = "live: needs node and NOEVIA_CORE_CHECKOUT (run with --ignored; fails if checkout missing)"]
fn live_core_assets_oracle() {
    let core = core_checkout();
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(SCRIPT)
        .arg(&core)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node must run the assets oracle");
    assert!(
        output.status.success(),
        "node oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let parsed = js_json::wtf16::parse(&String::from_utf8(output.stdout).unwrap()).unwrap();
    let JValue::Arr(results) = parsed.get("out") else {
        panic!("out")
    };
    let by = |name: &str| {
        results
            .iter()
            .find(|r| r.get("name").as_str() == Some(name))
            .unwrap_or_else(|| panic!("{name}"))
    };
    let (mut native, mut deferred) = (0, 0);
    for r in results {
        let name = r.get("name").as_str().unwrap();
        assert_eq!(r.get("status").as_num(), Some(200.0), "{name}: core status");
        assert!(
            matches!(r.get("messages"), JValue::Arr(_)),
            "{name}: core handed off a frame"
        );
        let got = unattached_images(r.get("project"), r.get("body"), false, no_user_dir());
        if let Some(kind) = name.strip_prefix("native:") {
            assert!(reads(r).is_empty(), "{name}: core reads no asset file");
            assert_eq!(r.get("imageWarning").as_str(), Some(""), "{name}");
            let images = got.expect("native").expect("images");
            let JValue::Arr(wire) = by(&format!("twin:{kind}")).get("messages").clone() else {
                panic!("twin")
            };
            let code = kind == "code";
            let wire = if code { without_code_note(wire) } else { wire };
            let message = r.get("body").get("message").as_str().unwrap();
            let out = unattached_pass(images, wire, code, message).expect("pass");
            assert_eq!(
                &JValue::Arr(out),
                r.get("messages"),
                "{name}: the native wire must be core's frame messages"
            );
            let text = js_json::wtf16::stringify(r.get("messages")).unwrap();
            assert!(
                text.contains("that are not attached to this message"),
                "{name}"
            );
            assert!(
                !text.contains("QA-SECRET") && !text.contains("image_url"),
                "{name}"
            );
            native += 1;
        } else if name.starts_with("twin:") {
            assert_eq!(got, Ok(None), "{name}");
        } else if name.starts_with("attached:") {
            assert_eq!(got.err(), Some("assets-attached"), "{name}");
            deferred += 1;
        } else if name == "unnamed" {
            assert_eq!(got.err(), Some("assets-unnamed"), "{name}");
            assert!(
                reads(r).len() >= 20,
                "core reads every image: {:?}",
                reads(r)
            );
            deferred += 1;
        } else {
            panic!("unexpected case {name}");
        }
    }
    // Core really reads what the deferred turns attach (the symlink followed, a missing file and a
    // directory tried), and never a path-looking id.
    for (id, read) in [
        ("img-png", true),
        ("img-large", true),
        ("img-empty", true),
        ("img-link", true),
        ("img-gone", true),
        ("img-dir", true),
        ("../qa-outside-secret.txt", false),
        ("a/b", false),
        ("..", false),
        ("", false),
    ] {
        let r = by(&format!("attached:{id}"));
        assert_eq!(!reads(r).is_empty(), read, "attached:{id}: {:?}", reads(r));
    }
    // The fixtures are real: core sends the readable ones as image parts.
    for id in [
        "img-png",
        "img-jpg",
        "img-webp",
        "img-gif",
        "img-large",
        "img-corrupt",
        "img-empty",
    ] {
        let parts = by(&format!("attached:{id}")).get("imageParts").as_num();
        assert!(parts.is_some_and(|n| n >= 1.0), "attached:{id}: {parts:?}");
    }
    assert_eq!((native, deferred), (3, 16));
    // The `turnImageIds` check agrees with core's requestShapeError (core's 400 stays core's).
    let JValue::Arr(shapes) = parsed.get("shapes") else {
        panic!("shapes")
    };
    for s in shapes {
        let refused = s.get("refused").as_bool().unwrap();
        assert_eq!(
            !valid_turn_image_ids(s.get("v")),
            refused,
            "turnImageIds {:?}",
            s.get("v")
        );
    }
    // Multimodal retrieval on with a RAG index (or an entry there): core's asset plan and retrieved
    // images; never native (port-21 ports only the no-index case, chat_assets_multimodal_oracle.rs).
    let none = by("native:none");
    let ud = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ud.path().join("rag")).unwrap();
    std::fs::write(ud.path().join("rag").join("pa.db"), b"").unwrap();
    assert_eq!(
        unattached_images(none.get("project"), none.get("body"), true, ud.path()).err(),
        Some("assets-multimodal")
    );
    let _ = std::fs::remove_dir_all(parsed.get("dir").as_str().unwrap());
}

/// Shapes core would throw on or that are not a list stay core's; no assets is no image step.
#[test]
fn asset_shapes_fail_closed() {
    let p = |s: &str| js_json::wtf16::parse(s).unwrap();
    let body = p(r#"{"message":"x","turnImageIds":[]}"#);
    assert_eq!(
        unattached_images(&p(r#"{"id":"a"}"#), &body, false, no_user_dir()),
        Ok(None)
    );
    assert_eq!(
        unattached_images(&p(r#"{"id":"a","assets":[]}"#), &body, false, no_user_dir()),
        Ok(None)
    );
    assert_eq!(
        unattached_images(
            &p(r#"{"id":"a","assets":null}"#),
            &body,
            false,
            no_user_dir()
        ),
        Ok(None)
    );
    for assets in [r#""x""#, "{}", "1", "true", "false"] {
        let project = p(&format!(r#"{{"id":"a","assets":{assets}}}"#));
        assert_eq!(
            unattached_images(&project, &body, false, no_user_dir()).err(),
            Some("assets-shape"),
            "{assets}"
        );
    }
    let project = p(r#"{"id":"a","assets":[null]}"#);
    assert_eq!(
        unattached_images(&project, &body, false, no_user_dir()).err(),
        Some("assets-shape")
    );
    let project = p(r#"{"id":"a","assets":[{"id":"img-1","name":"n"}]}"#);
    let named = p(r#"{"message":"x","turnImageIds":["img-1"]}"#);
    assert_eq!(
        unattached_images(&project, &named, false, no_user_dir()).err(),
        Some("assets-attached")
    );
    let unnamed = p(r#"{"message":"x"}"#);
    assert_eq!(
        unattached_images(&project, &unnamed, false, no_user_dir()).err(),
        Some("assets-unnamed")
    );
}
