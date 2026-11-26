//! port-21 live oracle: a project holding image assets and files with multimodal RAG on
//! (`NOEVIA_MULTIMODAL_RAG=1`, as production runs), against real `noevia-core` (`createChatHandler`
//! with `nativeHandoff` and core's REAL `rag.cjs`, at the pin in
//! `chat-prepare-native-oracle-core.ref`).
//!
//! Without a RAG index for the project (`<user dir>/rag/<project id>.db`), core's multimodal
//! retrieval (`searchProjectWithImages`) finds nothing, so a text turn (`turnImageIds: []`) makes
//! no asset plan, retrieves no image and reads no asset file:
//! - core's frame with multimodal on is its frame with multimodal off, exactly;
//! - core's multimodal retrieval really ran (`filesContext` asked with `images: true`), made no
//!   network call and read no asset file (a symlink to a secret sits in the asset folder);
//! - native `prepare_project_files` (multimodal on) gives the off answer, and its files block is in
//!   core's frame; native `unattached_images` + `unattached_pass` on core's twin wire (the same turn
//!   without assets) is core's frame, exactly.
//!
//! With any entry at the index path (a file, a dangling symlink, a non-directory `rag`), or a
//! project id that is not a plain file name, the native turn defers (`assets-multimodal`,
//! `files-multimodal`).
//!
//! MUST FAIL (never skip) when `NOEVIA_CORE_CHECKOUT` is unset or not at the pin, or when core's
//! RAG dependencies (`better-sqlite3`, `sqlite-vec`) cannot be loaded (set `NODE_PATH`): without
//! them core never searches, which would prove nothing about production.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use js_json::JValue;
use noevia_server::chat_prepare_native::{
    no_rag_index, prepare_project_files, prepare_project_files_with, unattached_images,
    unattached_images_probed, unattached_pass, ImageProbe,
};
use std::path::{Path, PathBuf};

const SCRIPT: &str = r#"
'use strict';
const path = require('node:path');
for (const k of ['log', 'info', 'warn', 'error', 'debug']) console[k] = (...a) => { process.stderr.write(a.map(String).join(' ') + '\n'); };
const fs = require('node:fs');
const os = require('node:os');
const { EventEmitter } = require('node:events');
const root = process.argv[1];
// port-22: `indexed` builds a RAG index (text and image vectors, a deterministic embedder) for the project.
const INDEXED = process.argv[2] === 'indexed';
if (INDEXED) { process.env.NODE_ENV = 'test'; process.env.EMBEDDING_IMAGE_MODEL = 'qa-vision'; }
const USER_ID = INDEXED ? '0123abcd-0000-4000-8000-0000000000b2' : 'qa-user';
const serverRequire = (f) => require(path.join(root, 'server', f));
process.env.MODEL_MANAGER_KIND = 'llamacpp';
process.env.INFERENCE_BASE_URL = 'http://qa-engine.invalid';
process.env.TZ = 'UTC';
const NOW = 1767225600000;
Date.now = () => NOW;
const fetches = [];
globalThis.fetch = async (u) => { fetches.push(String(u)); throw new Error('unexpected fetch'); };
const rag = serverRequire('rag.cjs');
const { createChatHandler } = serverRequire('chat.cjs');
const toolboxesLib = serverRequire('toolboxes.cjs');
const { missingRoles, staleRolesError } = serverRequire('auto-roles-check.cjs');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'port21-oracle-'));
let wsDir = null;
const MODEL = { model: 'qa-embed-mm', profile: 'embeddinggemma-2', baseUrl: 'http://127.0.0.1:9' };
rag.init({ dataDir: dir, userDataDirFn: () => wsDir, userActive: () => true, ...(INDEXED ? { inferenceUrl: 'http://127.0.0.1:9/v1', embeddingConfig: { active: () => ({ ...MODEL }) } } : {}) });
const crypto = require('node:crypto');
const VOCAB = ['alpha', 'bravo', 'charlie', 'delta', 'echo', 'foxtrot', 'golf', 'hotel'];
const vectorFor = (text) => {
  const v = new Array(VOCAB.length + 1).fill(0);
  for (const w of String(text).toLowerCase().match(/[a-z]+/g) || []) { const i = VOCAB.indexOf(w); if (i >= 0) v[i] += 1; }
  v[VOCAB.length] += crypto.createHash('sha256').update(String(text)).digest()[0] / 2550;
  return v.map((x) => Math.fround(x));
};
let lastQuery = null;
if (INDEXED) rag._test.setRagFetch(async (_url, init) => {
  const body = JSON.parse(init.body);
  const data = body.input.map((t, index) => ({ index, embedding: vectorFor(t) }));
  if (body.input.length === 1 && String(body.input[0]).startsWith('task: search result | query: ')) lastQuery = data[0].embedding;
  return new Response(JSON.stringify({ data }), { status: 200 });
});
const found = [];
if (!rag.ragAvailable()) throw new Error('core RAG deps (better-sqlite3, sqlite-vec) not loadable: set NODE_PATH');
const asked = [];
const ragRec = { ...rag, filesContext: (...a) => {
  asked.push(a[5] && a[5].images === true);
  if (a[5] && typeof a[5].onImages === 'function') { const inner = a[5].onImages; a[5] = { ...a[5], onImages: (f) => { found.push({ hits: f.hits.length, indexed: f.indexed.length }); return inner(f); } }; }
  return rag.filesContext(...a);
} };
const tb = toolboxesLib.createToolboxes({ mcpBoxes: () => [], offered: () => true, prefill: { budgetFor: () => null, rateFor: () => null } });
const coreBox = tb.allToolboxes()[0];
const PIXEL = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const H1 = 'a'.repeat(64), H2 = 'b'.repeat(64);
const ASSETS = [
  { id: 'img-png', name: 'pixel.png', mime: 'image/png', bytes: PIXEL.length, sourceName: 'pixel.png' },
  { id: 'img-link', name: 'link.png', mime: 'image/png', bytes: 9, sourceName: 'link.png' },
  { id: '../qa-outside-secret.txt', name: 'traversal.png', mime: 'image/png' },
];
const ALL_FILES = [
  { name: 'notes.md', content: 'QA notes: the garden gate is green.' },
  { name: 'big.md', content: 'QA large line about the shed.\n'.repeat(160) },
  { name: 'pixel.png', content: '', attachment: { id: H1, bytes: PIXEL.length, group: 'Images', state: 'ready', assetId: 'img-png' } },
  { name: 'link.png', content: '', attachment: { id: H2, bytes: 9, group: 'Images', state: 'ready', assetId: 'img-link' } },
];
const FILES = INDEXED ? ALL_FILES.filter((f) => f.name !== 'big.md') : ALL_FILES;
const project = (assets, kind) => ({ id: 'pa', name: 'QA mm', routing: kind === 'code' ? 'auto' : 'manual', ...(kind === 'code' ? {} : { model: 'good' }), toolsMode: 'manual', toolboxes: [], files: FILES, assets });
function workspace(name, projects) {
  const root = path.join(dir, name.replace(/[^a-zA-Z0-9_-]/g, '_'));
  const ws = INDEXED ? path.join(root, 'users', USER_ID) : root;
  const assetDir = path.join(ws, 'project-assets', 'pa');
  fs.mkdirSync(assetDir, { recursive: true });
  fs.writeFileSync(path.join(ws, 'free-chats.json'), '[]');
  fs.writeFileSync(path.join(ws, 'projects.json'), JSON.stringify({ projects }));
  fs.writeFileSync(path.join(ws, 'qa-outside-secret.txt'), 'QA-SECRET');
  fs.writeFileSync(path.join(ws, 'project-assets', 'qa-outside-secret.txt'), 'QA-SECRET');
  fs.writeFileSync(path.join(assetDir, 'img-png'), PIXEL);
  fs.symlinkSync(path.join(ws, 'qa-outside-secret.txt'), path.join(assetDir, 'img-link'));
  return ws;
}
// The index core's own writers make: the notes as text, the two images as image vectors.
async function buildIndex() {
  await rag.indexProjectFile('pa', 'notes.md', FILES[0].content, USER_ID);
  const img = (file, label, assetId) => ({ file, hash: `img:${crypto.createHash('sha256').update(label).digest('hex')}`, label, meta: { source: file, assetId }, part: () => ({ type: 'image_url', image_url: { url: `data:image/png;base64,${Buffer.from(label).toString('base64')}` } }) });
  const embedParts = async (parts) => parts.map((p) => vectorFor(Buffer.from(p.image_url.url.split(',')[1], 'base64').toString()));
  await rag.syncProjectMedia('pa', USER_ID, [img('pixel.png', 'qa pixel alpha alpha bravo', 'img-png'), img('link.png', 'qa link hotel golf', 'img-link')], { limit: 10, embedParts });
}
async function runCase(c) {
  if (c.multimodal) process.env.NOEVIA_MULTIMODAL_RAG = '1'; else delete process.env.NOEVIA_MULTIMODAL_RAG;
  wsDir = workspace(c.name, c.projects);
  asked.length = 0; fetches.length = 0; found.length = 0;
  if (INDEXED) await buildIndex();
  lastQuery = null;
  const reads = [];
  const fsRec = { ...fs, readFileSync: (p, ...a) => { const s = String(p); if (s.includes('project-assets') || s.includes('secret')) reads.push(path.relative(wsDir, s)); return fs.readFileSync(p, ...a); } };
  const handler = createChatHandler({
    fs: fsRec, path, crypto: require('node:crypto'), fetch: async (u) => { fetches.push(String(u)); throw new Error('unexpected fetch'); },
    HISTORY_CAP: 1000, DEFAULT_PROVIDER_ID: 'default', DIARY_BASE: 'http://qa-diary.invalid', TOOL_RESULT_CAP: 8000,
    reasoningEffort: serverRequire('reasoning-effort.cjs'), diaryExtras: serverRequire('diary-extras.cjs'),
    createToolExchange: serverRequire('tool-exchange.cjs').createToolExchange,
    rag: ragRec,
    prefill: { recordSample() {}, budgetFor: () => null }, reduceToolResult: (t) => ({ text: String(t) }),
    authService: { diaryEnabled: () => false, db: { prepare: () => ({ get: () => undefined }) } },
    toolPolicy: { mode: () => 'allow' },
    modelManager: { enabled: true, baseUrl: 'http://qa-engine.invalid', props: async () => ({}), acquireLease: async () => null },
    requestScope: { getStore: () => ({ authn: { user: { id: USER_ID, role: 'admin' } }, workspace: { userId: USER_ID, dir: wsDir } }) },
    currentWorkspace: () => ({ userId: USER_ID, dir: wsDir, assetDir: (pid) => path.join(wsDir, 'project-assets', String(pid).replace(/[^a-zA-Z0-9_-]/g, '')) }),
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
  await handler.handleChat(req, res, c.body, { user: { id: USER_ID, role: 'admin' } });
  const lines = res.chunks.join('').split('\n').map((l) => l.replace(/^data:\s*/, '').trim()).filter((l) => l.startsWith('{')).map((l) => JSON.parse(l));
  const prepared = lines.find((e) => e.type === 'prepared') || null;
  return { name: c.name, status: res.status, messages: prepared ? prepared.messages : null, imageWarning: prepared?.skills?.imageWarning ?? null,
    reads: reads.slice(), fetches: fetches.slice(), askedImages: asked.slice(), body: c.body, project: c.projects[0], wsDir,
    indexExists: fs.existsSync(path.join(wsDir, 'rag', 'pa.db')), root: path.dirname(path.dirname(wsDir)), lastQuery, found: found.slice() };
}
const code = { fast: 'good', smart: 'good', code: 'good' };
const codeMsg = 'Fix this bug in the shed:\n```rust\nfn main() { panic!(); }\n```';
const history = [{ role: 'user', content: 'QA before' }, { role: 'assistant', content: 'QA ok' }];
const turns = [
  { kind: 'text', body: { projectId: 'pa', chatId: 'pc1', message: 'QA what does notes.md say about the garden?', history: [], turnImageIds: [] } },
  { kind: 'unknown', body: { projectId: 'pa', chatId: 'pc2', message: 'QA tell me about pixel.png', history, turnImageIds: ['img-nope'] } },
  { kind: 'code', roles: code, body: { projectId: 'pa', chatId: 'pc3', message: codeMsg, history: [], turnImageIds: [] } },
];
const cases = [];
for (const t of turns) {
  cases.push({ name: `on:${t.kind}`, multimodal: true, roles: t.roles, projects: [project(ASSETS, t.kind)], body: t.body });
  cases.push({ name: `off:${t.kind}`, multimodal: false, roles: t.roles, projects: [project(ASSETS, t.kind)], body: t.body });
  cases.push({ name: `twin:${t.kind}`, multimodal: true, roles: t.roles, projects: [project([], t.kind)], body: t.body });
}
(async () => {
  const out = [];
  for (const c of cases) out.push(await runCase(c));
  const searches = [];
  if (INDEXED) for (const q of ['alpha pixel', 'hotel golf', 'zulu']) {
    wsDir = workspace(`search-${q}`, [project(ASSETS, 'text')]);
    await buildIndex();
    lastQuery = null;
    const r = await rag.searchProjectWithImages('pa', q, USER_ID);
    searches.push({ query: q, root: path.dirname(path.dirname(wsDir)), lastQuery, images: r.images.length, indexed: r.indexed.length });
  }
  // Exit only once the (large) answer is flushed: a pipe may take it in 64 KiB pieces.
  process.stdout.write(JSON.stringify({ dir, out, searches }), () => process.exit(0));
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
        "server/rag.cjs",
        "server/multimodal-rag.cjs",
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

fn arr(v: &JValue) -> &[JValue] {
    match v {
        JValue::Arr(a) => a,
        _ => panic!("not a list: {v:?}"),
    }
}

#[test]
#[ignore = "live: needs node, core's RAG deps and NOEVIA_CORE_CHECKOUT (run with --ignored; fails if missing)"]
fn live_core_multimodal_no_index_oracle() {
    let core = core_checkout();
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(SCRIPT)
        .arg(&core)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node must run the multimodal oracle");
    assert!(
        output.status.success(),
        "node oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let parsed = js_json::wtf16::parse(&text).unwrap_or_else(|e| {
        let at = serde_json::from_str::<serde_json::Value>(&text).err();
        let col = at.as_ref().map_or(0, serde_json::Error::column);
        let lo = col.saturating_sub(80);
        panic!(
            "oracle output does not parse ({e:?}, serde {at:?}): {:?}",
            text.get(lo..(col + 80).min(text.len()))
        )
    });
    let results = arr(parsed.get("out"));
    let by = |name: &str| {
        results
            .iter()
            .find(|r| r.get("name").as_str() == Some(name))
            .unwrap_or_else(|| panic!("{name}"))
    };
    let mut checked = 0;
    for kind in ["text", "unknown", "code"] {
        let on = by(&format!("on:{kind}"));
        let off = by(&format!("off:{kind}"));
        let twin = by(&format!("twin:{kind}"));
        for r in [on, off, twin] {
            let name = r.get("name").as_str().unwrap();
            assert_eq!(r.get("status").as_num(), Some(200.0), "{name}: core status");
            assert!(
                matches!(r.get("messages"), JValue::Arr(_)),
                "{name}: core handed off a frame"
            );
            assert!(
                arr(r.get("reads")).is_empty(),
                "{name}: core reads no asset file"
            );
            assert!(arr(r.get("fetches")).is_empty(), "{name}: no network call");
            assert_eq!(
                r.get("indexExists").as_bool(),
                Some(false),
                "{name}: no index made"
            );
        }
        // Core's multimodal retrieval really ran on the multimodal turns, and not on the off one.
        assert_eq!(
            arr(on.get("askedImages")),
            &[JValue::Bool(true)],
            "on:{kind}"
        );
        assert_eq!(
            arr(off.get("askedImages")),
            &[JValue::Bool(false)],
            "off:{kind}"
        );
        // Core: multimodal on without an index is multimodal off, exactly.
        assert_eq!(
            on.get("messages"),
            off.get("messages"),
            "{kind}: core on == off"
        );
        let text = js_json::wtf16::stringify(on.get("messages")).unwrap();
        assert!(
            !text.contains("QA-SECRET") && !text.contains("image_url"),
            "{kind}"
        );

        // Native, in core's workspace (no index there).
        let ud = Path::new(on.get("wsDir").as_str().unwrap());
        assert!(no_rag_index(ud, "pa"));
        let project = on.get("project");
        let body = on.get("body");
        let message = body.get("message").as_str().unwrap();
        let native_on = prepare_project_files(ud, project, message, "qa-user", true)
            .unwrap_or_else(|e| panic!("{kind}: native multimodal files defer {e}"));
        let native_off = prepare_project_files(ud, project, message, "qa-user", false)
            .unwrap_or_else(|e| panic!("{kind}: native files defer {e}"));
        let (Some(native_on), Some(native_off)) = (native_on, native_off) else {
            panic!("{kind}: native files block")
        };
        assert_eq!(native_on.files_block, native_off.files_block, "{kind}");
        assert_eq!(native_on.reply_sources, native_off.reply_sources, "{kind}");
        assert_eq!(
            native_on.injected_sources, native_off.injected_sources,
            "{kind}"
        );
        assert_eq!(
            native_on.coverage_warning, native_off.coverage_warning,
            "{kind}"
        );
        let block = native_on.files_block.as_deref().expect("files block");
        let contents: Vec<&str> = arr(on.get("messages"))
            .iter()
            .filter_map(|m| m.get("content").as_str())
            .collect();
        assert!(
            contents.iter().any(|c| c.contains(block)),
            "{kind}: native files block is in core's frame"
        );
        // Native images step on core's twin wire is core's multimodal frame.
        let images = unattached_images(project, body, true, ud)
            .expect("native")
            .expect("images");
        let code = kind == "code";
        let wire = arr(twin.get("messages")).to_vec();
        let wire = if code { without_code_note(wire) } else { wire };
        let out = unattached_pass(images, wire, code, message).expect("pass");
        assert_eq!(
            &JValue::Arr(out),
            on.get("messages"),
            "{kind}: the native wire must be core's multimodal frame messages"
        );
        assert!(
            text.contains("that are not attached to this message"),
            "{kind}"
        );
        checked += 1;
    }
    assert_eq!(checked, 3);
    let _ = std::fs::remove_dir_all(parsed.get("dir").as_str().unwrap());
}

/// Any entry at core's index path, or one that cannot be ruled out, keeps the turn on core.
#[test]
fn index_entries_and_odd_ids_defer() {
    let p = |s: &str| js_json::wtf16::parse(s).unwrap();
    let project = p(
        r#"{"id":"pa","assets":[{"id":"img-1","name":"n.png","mime":"image/png"}],"files":[{"name":"n.md","content":"QA"}]}"#,
    );
    let body = p(r#"{"message":"x","turnImageIds":[]}"#);
    let fresh = || tempfile::tempdir().unwrap();

    let ud = fresh();
    assert!(no_rag_index(ud.path(), "pa"));
    assert!(matches!(
        unattached_images(&project, &body, true, ud.path()),
        Ok(Some(_))
    ));
    assert!(prepare_project_files(ud.path(), &project, "x", "qa-user", true).is_ok());
    // The rag folder alone (other projects' indexes) is no index for this one.
    std::fs::create_dir_all(ud.path().join("rag")).unwrap();
    std::fs::write(ud.path().join("rag").join("other.db"), b"").unwrap();
    assert!(no_rag_index(ud.path(), "pa"));

    let defer = |ud: &Path, why: &str| {
        assert!(!no_rag_index(ud, "pa"), "{why}");
        assert_eq!(
            unattached_images(&project, &body, true, ud).err(),
            Some("assets-multimodal"),
            "{why}"
        );
        assert_eq!(
            prepare_project_files(ud, &project, "x", "qa-user", true).err(),
            Some("files-multimodal"),
            "{why}"
        );
    };
    let ud = fresh();
    std::fs::create_dir_all(ud.path().join("rag")).unwrap();
    std::fs::write(ud.path().join("rag").join("pa.db"), b"").unwrap();
    defer(ud.path(), "index file");
    let ud = fresh();
    std::fs::create_dir_all(ud.path().join("rag").join("pa.db")).unwrap();
    defer(ud.path(), "index path is a folder");
    let ud = fresh();
    std::fs::create_dir_all(ud.path().join("rag")).unwrap();
    std::os::unix::fs::symlink(ud.path().join("gone"), ud.path().join("rag").join("pa.db"))
        .unwrap();
    defer(ud.path(), "dangling symlink");
    let ud = fresh();
    std::fs::write(ud.path().join("rag"), b"").unwrap();
    defer(ud.path(), "rag is a file");

    let ud = fresh();
    for id in ["", ".", "..", ".hidden", "a/b", "a\\b", "a\0b"] {
        assert!(!no_rag_index(ud.path(), id), "{id:?}");
    }
    let odd = p(r#"{"id":"../pa","assets":[{"id":"img-1","name":"n.png"}]}"#);
    assert_eq!(
        unattached_images(&odd, &body, true, ud.path()).err(),
        Some("assets-multimodal")
    );
    let no_id = p(r#"{"assets":[{"id":"img-1","name":"n.png"}]}"#);
    assert_eq!(
        unattached_images(&no_id, &body, true, ud.path()).err(),
        Some("assets-multimodal")
    );
    // Multimodal off never looks: an index there changes nothing for images.
    let ud = fresh();
    std::fs::create_dir_all(ud.path().join("rag")).unwrap();
    std::fs::write(ud.path().join("rag").join("pa.db"), b"").unwrap();
    assert!(matches!(
        unattached_images(&project, &body, false, ud.path()),
        Ok(Some(_))
    ));
}

const INDEXED_USER: &str = "0123abcd-0000-4000-8000-0000000000b2";

fn run_node_indexed() -> JValue {
    let core = core_checkout();
    let output = std::process::Command::new("node")
        .arg("-e")
        .arg(SCRIPT)
        .arg(&core)
        .arg("indexed")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("node must run the indexed multimodal oracle");
    assert!(
        output.status.success(),
        "node oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    js_json::wtf16::parse(&String::from_utf8(output.stdout).unwrap()).unwrap()
}

/// The native image search (`Retrieval::no_images`' search, with the embedding call answered by the
/// query vector core's own embedder gave the same question) over the index core wrote.
fn native_no_images(root: &Path, project: &str, question: &str, query: &JValue) -> bool {
    use noevia_server::native_retrieval::{retrieve_with, Deps, Inputs, Outcome};
    use project_retrieval::search::{ImageSettings, Versions};
    std::fs::write(
        root.join("embedding-config.json"),
        r#"{"version":1,"active":{"model":"qa-embed-mm","profile":"embeddinggemma-2","baseUrl":"http://127.0.0.1:9"},"next":null,"previous":null}"#,
    )
    .unwrap();
    let vector: Vec<f32> = arr(query)
        .iter()
        .map(|x| x.as_num().expect("query vector") as f32)
        .collect();
    let observed = std::sync::Mutex::new(None);
    let bench = std::sync::Mutex::new(project_retrieval::rerank::Chain::default());
    let knobs = std::collections::HashMap::new();
    let env = std::collections::HashMap::new();
    let clock = || 1_800_000_000_000.0;
    let held = || false;
    let deps = Deps {
        seed: None,
        service_url: Some("http://127.0.0.1:9"),
        observed: &observed,
        bench: &bench,
        clock: &clock,
        knobs: &knobs,
    };
    let want = format!("task: search result | query: {question}");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let out = rt.block_on(retrieve_with(
        &deps,
        Inputs {
            data_dir: root,
            user: INDEXED_USER,
            project,
            question,
            start: "qa-start",
            now_ms: 1_800_000_000_000.0,
            maintenance_held: &held,
            rerank_env: Some(&env),
            versions: Versions::new(),
            limit: project_retrieval::search::TOP_K,
            until: None,
        },
        Some(ImageSettings::from_env(None, None)),
        |_target, framed| {
            assert_eq!(String::from_utf16_lossy(&framed), want);
            let vector = vector.clone();
            async move { Ok(vector) }
        },
        |_, _| async { panic!("the reranker is off") },
    ));
    match out {
        Outcome::Hits(found) => found.images.is_empty(),
        Outcome::Defer(why) => panic!("native search deferred: {why}"),
    }
}

/// port-22: a multimodal project WITH a RAG index (what production projects with files have), built
/// by core's own writers. Where core's image search finds no image, core's multimodal frame is its
/// non-multimodal one, and native prepare (its search agreeing) serves the turn, files block and
/// images step both equal to core's; where an image is found native defers.
#[test]
#[ignore = "live: needs node, core's RAG deps and NOEVIA_CORE_CHECKOUT (run with --ignored; fails if missing)"]
fn live_core_multimodal_indexed_oracle() {
    let parsed = run_node_indexed();
    let results = arr(parsed.get("out"));
    let by = |name: &str| {
        results
            .iter()
            .find(|r| r.get("name").as_str() == Some(name))
            .unwrap_or_else(|| panic!("{name}"))
    };
    let mut checked = 0;
    for kind in ["text", "code"] {
        let on = by(&format!("on:{kind}"));
        let off = by(&format!("off:{kind}"));
        let twin = by(&format!("twin:{kind}"));
        for r in [on, off, twin] {
            let name = r.get("name").as_str().unwrap();
            assert_eq!(r.get("status").as_num(), Some(200.0), "{name}: core status");
            assert!(matches!(r.get("messages"), JValue::Arr(_)), "{name}: frame");
            assert!(
                arr(r.get("reads")).is_empty(),
                "{name}: core reads no asset file"
            );
            assert!(arr(r.get("fetches")).is_empty(), "{name}: no network call");
            assert_eq!(
                r.get("indexExists").as_bool(),
                Some(true),
                "{name}: index built"
            );
        }
        assert_eq!(
            arr(on.get("askedImages")),
            &[JValue::Bool(true)],
            "on:{kind}"
        );
        assert_eq!(
            arr(off.get("askedImages")),
            &[JValue::Bool(false)],
            "off:{kind}"
        );
        // Core's image search ran and found no image (both images are indexed, neither is hit).
        let found = arr(on.get("found"));
        assert_eq!(found.len(), 1, "{kind}: onImages called once");
        assert_eq!(
            found[0].get("hits").as_num(),
            Some(0.0),
            "{kind}: no image hit"
        );
        assert_eq!(
            found[0].get("indexed").as_num(),
            Some(2.0),
            "{kind}: both images indexed"
        );
        assert_eq!(
            on.get("messages"),
            off.get("messages"),
            "{kind}: core on == off"
        );

        let ud = Path::new(on.get("wsDir").as_str().unwrap());
        let root = Path::new(on.get("root").as_str().unwrap());
        let project = on.get("project");
        let body = on.get("body");
        let message = body.get("message").as_str().unwrap();
        assert!(!no_rag_index(ud, "pa"), "{kind}: the index exists");
        // Without a search native keeps it on core, as before this change.
        assert_eq!(
            prepare_project_files(ud, project, message, INDEXED_USER, true).err(),
            Some("files-multimodal")
        );
        assert_eq!(
            unattached_images(project, body, true, ud).err(),
            Some("assets-multimodal")
        );
        // With the native search over core's index and core's own query vector.
        assert!(
            native_no_images(root, "pa", message, on.get("lastQuery")),
            "{kind}: native finds no image where core found none"
        );
        let probe = ImageProbe::new(&|_| true);
        let native_on =
            prepare_project_files_with(ud, project, message, INDEXED_USER, true, &probe)
                .unwrap_or_else(|e| panic!("{kind}: native defers {e}"))
                .expect("files block");
        assert!(probe.proven());
        let native_off = prepare_project_files(ud, project, message, INDEXED_USER, false)
            .unwrap_or_else(|e| panic!("{kind}: {e}"))
            .expect("files block");
        assert_eq!(native_on.files_block, native_off.files_block, "{kind}");
        assert_eq!(native_on.reply_sources, native_off.reply_sources, "{kind}");
        assert_eq!(
            native_on.injected_sources, native_off.injected_sources,
            "{kind}"
        );
        assert_eq!(
            native_on.coverage_warning, native_off.coverage_warning,
            "{kind}"
        );
        let block = native_on.files_block.as_deref().expect("files block");
        assert!(
            arr(on.get("messages"))
                .iter()
                .filter_map(|m| m.get("content").as_str())
                .any(|c| c.contains(block)),
            "{kind}: native files block is in core's frame"
        );
        let images = unattached_images_probed(project, body, true, ud, probe.proven())
            .expect("native")
            .expect("images");
        let code = kind == "code";
        let wire = arr(twin.get("messages")).to_vec();
        let wire = if code { without_code_note(wire) } else { wire };
        let out = unattached_pass(images, wire, code, message).expect("pass");
        assert_eq!(
            &JValue::Arr(out),
            on.get("messages"),
            "{kind}: the native wire must be core's multimodal frame messages"
        );
        checked += 1;
    }
    assert_eq!(checked, 2);

    // Core's searches on the same index: an image hit (native defers) or none (native serves).
    let mut seen = 0;
    for s in arr(parsed.get("searches")) {
        let query = s.get("query").as_str().unwrap();
        let core_images = s.get("images").as_num().unwrap();
        let root = Path::new(s.get("root").as_str().unwrap());
        let native = native_no_images(root, "pa", query, s.get("lastQuery"));
        assert_eq!(
            native,
            core_images == 0.0,
            "{query}: native agrees with core"
        );
        assert_eq!(
            core_images > 0.0,
            query != "zulu",
            "{query}: fixture sanity"
        );
        seen += 1;
    }
    assert_eq!(seen, 3);
    let _ = std::fs::remove_dir_all(parsed.get("dir").as_str().unwrap());
}

/// The probe asks once per turn, and an unset probe never proves anything.
#[test]
fn the_probe_asks_once_and_off_proves_nothing() {
    let asked = std::cell::Cell::new(0);
    let search = |_: &str| {
        asked.set(asked.get() + 1);
        true
    };
    let probe = ImageProbe::new(&search);
    assert!(!probe.proven());
    let project =
        js_json::wtf16::parse(r#"{"id":"pa","files":[{"name":"n.md","content":"QA"}]}"#).unwrap();
    let ud = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(ud.path().join("rag")).unwrap();
    std::fs::write(ud.path().join("rag").join("pa.db"), b"").unwrap();
    for _ in 0..3 {
        assert!(prepare_project_files_with(ud.path(), &project, "x", "u", true, &probe).is_ok());
    }
    assert_eq!(asked.get(), 1);
    assert!(probe.proven());
    // An index-less project asks nothing; multimodal off asks nothing.
    let none = tempfile::tempdir().unwrap();
    let again = ImageProbe::new(&search);
    assert!(prepare_project_files_with(none.path(), &project, "x", "u", true, &again).is_ok());
    assert!(prepare_project_files_with(ud.path(), &project, "x", "u", false, &again).is_ok());
    assert_eq!(asked.get(), 1);
    // A search that doubts leaves the turn on core.
    let doubt = |_: &str| false;
    let probe = ImageProbe::new(&doubt);
    assert_eq!(
        prepare_project_files_with(ud.path(), &project, "x", "u", true, &probe).err(),
        Some("files-multimodal")
    );
    assert!(!probe.proven());
    assert_eq!(
        prepare_project_files_with(ud.path(), &project, "x", "u", true, &ImageProbe::off()).err(),
        Some("files-multimodal")
    );
    // The images step: proven none lets a turnImageIds list through, never a missing one.
    let body = js_json::wtf16::parse(r#"{"message":"x","turnImageIds":[]}"#).unwrap();
    let with_assets = js_json::wtf16::parse(
        r#"{"id":"pa","assets":[{"id":"img-1","name":"n.png","mime":"image/png"}]}"#,
    )
    .unwrap();
    assert!(matches!(
        unattached_images_probed(&with_assets, &body, true, ud.path(), true),
        Ok(Some(_))
    ));
    assert_eq!(
        unattached_images_probed(&with_assets, &body, true, ud.path(), false).err(),
        Some("assets-multimodal")
    );
    let unnamed = js_json::wtf16::parse(r#"{"message":"x"}"#).unwrap();
    assert_eq!(
        unattached_images_probed(&with_assets, &unnamed, true, ud.path(), true).err(),
        Some("assets-unnamed")
    );
}
