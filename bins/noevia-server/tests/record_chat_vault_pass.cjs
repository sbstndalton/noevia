#!/usr/bin/env node
'use strict';
// Recorded Diary mirror passes for bins/noevia-server src/chat_vault_pass.rs (replayed by tests/chat_vault_pass.rs).
//
//   NOEVIA_CORE_CHECKOUT=<noevia-core checkout> \
//     node bins/noevia-server/tests/record_chat_vault_pass.cjs > bins/noevia-server/tests/fixtures/node-chat-vault-pass.v1.json
//   ... node bins/noevia-server/tests/record_chat_vault_pass.cjs --check bins/noevia-server/tests/fixtures/node-chat-vault-pass.v1.json
//     records again and fails unless the result is byte-identical to the committed file.
//
// Every answer is computed by noevia-core's own server/chat-vault-mirror.cjs (`createChatVaultMirror().pass`) over
// synthetic, QA-named inputs: hand cases for every rule, then seeded random multi-pass scenarios built from edge
// atoms. A case is a small world (chat lists, tombstones, histories, brains, the index, an in-memory Diary vault);
// each step runs one pass and records its outcome, log lines, every call made to the files client, the index it
// wrote and the vault afterwards. Notes are recorded as version, length and sha256 (and the text when short).
//
// The in-memory files client (the same rules are in tests/chat_vault_pass.rs):
//   read: 404 when absent. write: 409 unless the version given is the file's (null for a new file); a write sets
//   version `v<n>` (n counts writes in the case). mkdir: 405 when the folder was made already. ops: move (404 no
//   source, 409 destination exists or version differs, keeps the version), delete (404, 409 on version; the
//   file goes to trash), preserve (404; a copy goes to trash), stat (404; isDir, version).
//   `fail` names calls that answer 500 'boom': read/write/mkdir paths, ops as "<op> <path>", history/brain chat
//   ids, and `lists` / `index` (the call throws).

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

const checkout = process.env.NOEVIA_CORE_CHECKOUT;
if (!checkout) {
  process.stderr.write('Set NOEVIA_CORE_CHECKOUT to a noevia-core checkout.\n');
  process.exit(2);
}
const core = path.resolve(checkout);
const FILES = ['server/chat-vault-mirror.cjs', 'server/chat-export.cjs', 'server/chat-brain.cjs'];
const SOURCES = {};
for (const rel of FILES) SOURCES[rel] = crypto.createHash('sha256').update(fs.readFileSync(path.join(core, rel))).digest('hex');
for (const level of ['log', 'info', 'warn', 'error']) console[level] = (...args) => process.stderr.write(`${args.map(String).join(' ')}\n`);
const { createChatVaultMirror } = require(path.join(core, 'server/chat-vault-mirror.cjs'));

const U = '11111111-2222-4333-8444-555555555555';
const boom = (status = 500) => Object.assign(new Error('boom'), { status });
const clone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
// `{"$repeat": [text, n]}` stands for text repeated n times (a long chat without a long fixture).
const expand = (v) => (Array.isArray(v) ? v.map(expand) : v && typeof v === 'object' ? (v.$repeat ? v.$repeat[0].repeat(v.$repeat[1]) : Object.fromEntries(Object.entries(v).map(([k, x]) => [k, expand(x)]))) : v);
const sha = (t) => crypto.createHash('sha256').update(t).digest('hex');
const summary = (f) => ({ version: f.version, len: Buffer.byteLength(f.content), sha: sha(f.content), ...(Buffer.byteLength(f.content) <= 1500 ? { text: f.content } : {}) });

async function runCase(spec) {
  const world = {
    enabled: spec.enabled !== false, tombstones: spec.tombstones ?? [], histories: expand(clone(spec.histories || {})), brains: clone(spec.brains || {}),
    files: new Map(Object.entries(clone(spec.files || {}))), dirs: new Set(spec.dirs || []), index: clone(spec.index ?? null),
    lists: { freeChats: [], projects: [] }, fail: {}, counter: 0, trash: [], trace: [], logs: [],
  };
  const failed = (kind, key) => (world.fail[kind] || []).includes(key);
  const files = {
    async read(_u, p) { world.trace.push(`read ${p}`); if (failed('read', p)) throw boom(); const f = world.files.get(p); if (!f) throw boom(404); return { content: f.content, version: f.version }; },
    async write(_u, { path: p, content, version }) {
      world.trace.push(`write ${p} v=${version ?? null}`); if (failed('write', p)) throw boom();
      const f = world.files.get(p); if ((f ? f.version : null) !== (version ?? null)) throw boom(409);
      const next = `v${++world.counter}`; world.files.set(p, { content, version: next }); return { version: next };
    },
    async mkdir(_u, p) { world.trace.push(`mkdir ${p}`); if (failed('mkdir', p)) throw boom(); if (world.dirs.has(p)) throw boom(405); world.dirs.add(p); return {}; },
    async ops(_u, o) {
      world.trace.push(`ops ${o.op} ${o.path}${o.destination ? ` -> ${o.destination}` : ''} v=${o.version ?? null}`);
      if (failed('ops', `${o.op} ${o.path}`)) throw boom();
      const f = world.files.get(o.path);
      if (o.op === 'stat') { if (f) return { isDir: false, version: f.version }; if (world.dirs.has(o.path)) return { isDir: true, version: null }; throw boom(404); }
      if (!f) throw boom(404);
      if (o.op === 'preserve') { world.trash.push({ path: o.path, how: 'preserve', ...summary(f) }); return {}; }
      if (o.version !== f.version) throw boom(409);
      if (o.op === 'delete') { world.files.delete(o.path); world.trash.push({ path: o.path, how: 'delete', ...summary(f) }); return {}; }
      if (o.op === 'move') { if (world.files.has(o.destination)) throw boom(409); world.files.delete(o.path); world.files.set(o.destination, f); return {}; }
      throw boom(400);
    },
  };
  const mirror = createChatVaultMirror({
    enabled: () => world.enabled,
    lists: () => { if (world.fail.lists) throw boom(); return clone(world.lists); },
    deleted: () => (world.tombstones === null ? null : new Set(world.tombstones)),
    readHistory: (_u, id) => { if (failed('history', id)) throw boom(); return clone(world.histories[id] ?? []); },
    readBrain: (_u, id) => { if (failed('brain', id)) throw boom(); return clone(world.brains[id] ?? null); },
    files,
    index: { read: () => clone(world.index), write: (_u, state) => { if (world.fail.index) throw boom(); world.index = clone(state); } },
    log: (...args) => world.logs.push(args.map(String).join(' ')),
  });
  const steps = [];
  for (const step of spec.steps) {
    for (const key of ['enabled', 'tombstones']) if (key in step) world[key] = step[key];
    if ('lists' in step) world.lists = clone(step.lists);
    if ('histories' in step) world.histories = expand(clone(step.histories));
    if ('brains' in step) world.brains = clone(step.brains);
    if ('fail' in step) world.fail = clone(step.fail);
    for (const [p, f] of Object.entries(step.vaultSet || {})) { if (f === null) world.files.delete(p); else world.files.set(p, clone(f)); }
    world.trace = []; world.logs = []; world.trash = [];
    const outcome = await mirror.pass(U, step.dirty || []);
    steps.push({ outcome, logs: world.logs, trace: world.trace, index: clone(world.index),
      vault: Object.fromEntries([...world.files].sort(([a], [b]) => (a < b ? -1 : 1)).map(([p, f]) => [p, summary(f)])),
      dirs: [...world.dirs].sort(), trash: world.trash });
  }
  return steps;
}

// ── Hand cases ─────────────────────────────────────────────────────────────────────────────────
const chat = (id, title, extra = {}) => ({ id, title, createdAt: 1700000000000, updatedAt: 1700000100000, ...extra });
const turns = (...texts) => texts.map((t, i) => ({ role: i % 2 ? 'assistant' : 'user', content: t, createdAt: 1700000000000 + i }));
const BRAIN = { schema: 1, summary: 'QA summary of the planning chat.', decisions: ['Use plan A'], facts: ['The QA budget is fixed'], open_questions: ['Who signs off?'], entities: ['QA Team'] };
const lists = (freeChats, projects = []) => ({ freeChats, projects });
const proj = (name, chats) => ({ id: `p-${name}`, name, chats });
const note = (p, content, version) => ({ [p]: { content, version } });
const CASES = [];
const add = (name, spec) => CASES.push({ name, user: U, ...spec });

add('fresh mirror: free chat, project chat, links, tags, kind', { histories: { c1: turns('Hello QA', 'Hi back'), c2: turns('Second chat') }, steps: [
  { dirty: [], lists: lists([chat('c1', 'Plan the QA week', { frame: { kind: 'plan', tags: ['qa', '', 7, 'week'], links: ['c2', 'c2', 'c1', 'nope'] } })], [proj('Alpha QA', [chat('c2', 'Notes: day 1')])]) },
  { dirty: [] }, { dirty: ['c1'] },
] });
add('rename and move', { histories: { c1: turns('one') }, steps: [
  { dirty: [], lists: lists([chat('c1', 'Before')]) },
  { dirty: ['c1'], lists: lists([chat('c1', 'After')]) },
  { dirty: ['c1'], lists: lists([], [proj('Beta QA', [chat('c1', 'After')])]) },
  { dirty: [], lists: lists([], [proj('Inbox', [chat('c1', 'After')])]) },
] });
add('one title, several chats: names get a suffix in stable order', { steps: [
  { dirty: [], lists: lists([chat('b', 'Same'), chat('B', 'Same'), chat('a', 'Same'), chat('a_1', 'Same'), chat('a-1', 'Same'), chat('a1', 'Same', { createdAt: 5 }), chat('Z9', 'Same', { createdAt: 0, updatedAt: 0 })]) },
  { dirty: [], lists: lists([chat('b', 'Same')]) },
] });
add('a note noevia did not write is in the way', { files: note('Chats/Inbox/Taken QA.md', 'someone else', 'x1'), dirs: ['Chats', 'Chats/Inbox'], steps: [
  { dirty: [], lists: lists([chat('c1', 'Taken QA')]) },
  { dirty: [], lists: lists([chat('c1', 'Taken QA')]) },
  { dirty: [], vaultSet: { 'Chats/Inbox/Taken QA.md': null } },
  { dirty: [] },
] });
add('a note edited in the vault is preserved before the rewrite', { histories: { c1: turns('one') }, steps: [
  { dirty: [], lists: lists([chat('c1', 'Edited QA')]) },
  { dirty: ['c1'], vaultSet: { 'Chats/Inbox/Edited QA.md': { content: 'my own edit', version: 'ed1' } } },
  { dirty: ['c1'], histories: { c1: turns('one', 'two') } },
] });
add('destination is this chat own last write, or someone else', { histories: { c1: turns('one') }, steps: [
  { dirty: [], lists: lists([chat('c1', 'Old QA')]) },
  { dirty: [], lists: lists([chat('c1', 'New QA')]), vaultSet: { 'Chats/Inbox/New QA.md': { content: 'x', version: 'v1' } } },
  { dirty: [], lists: lists([chat('c1', 'Other QA')]), vaultSet: { 'Chats/Inbox/Other QA.md': { content: 'y', version: 'nope' } } },
  { dirty: [], lists: lists([chat('c1', 'Gone QA')]), vaultSet: { 'Chats/Inbox/Other QA.md': null } },
  { dirty: [], lists: lists([chat('c1', 'Back QA')]), vaultSet: { 'Chats/Inbox/Gone QA.md': { content: 'edited later', version: 'ed2' } }, fail: { ops: ['move Chats/Inbox/Gone QA.md'] } },
] });
add('tombstones trash notes; absence alone does not; the empty-list brake', { histories: { c1: turns('one'), c2: turns('two'), c3: turns('three') }, tombstones: [], steps: [
  { dirty: [], lists: lists([chat('c1', 'One'), chat('c2', 'Two'), chat('c3', 'Three')]) },
  { dirty: [], lists: lists([chat('c1', 'One')]) },
  { dirty: [], tombstones: ['c2'] },
  { dirty: [], lists: lists([]), tombstones: ['c1', 'c3'] },
  { dirty: [], lists: lists([chat('c9', 'Nine')]), tombstones: ['c1'] },
  { dirty: [], tombstones: null },
] });
add('brains: valid, invalid, throwing', { histories: { c1: turns('one'), c2: turns('two'), c3: turns('three') }, brains: { c1: BRAIN, c2: { summary: 5 } }, steps: [
  { dirty: [], lists: lists([chat('c1', 'Brainy'), chat('c2', 'Bad brain'), chat('c3', 'No brain')]), fail: { brain: ['c3'] } },
  { dirty: [], brains: { c1: { ...BRAIN, summary: 'Changed.' } } },
  { dirty: [], brains: {} },
] });
add('switched off, and failures: lists, history, write, mkdir, index', { histories: { c1: turns('one'), c2: turns('two') }, steps: [
  { dirty: [], enabled: false, lists: lists([chat('c1', 'One')]) },
  { dirty: [], enabled: true, fail: { lists: true } },
  { dirty: [], fail: { history: ['c1'] } },
  { dirty: [], fail: { write: ['Chats/Inbox/One.md'] } },
  { dirty: [], fail: { mkdir: ['Chats'] } },
  { dirty: [], fail: { index: true } },
  { dirty: [], fail: {}, lists: lists([chat('c1', 'One'), chat('c2', 'Two')]) },
  { dirty: ['c1', 'c2'], fail: { read: ['Chats/Inbox/Two.md'] } },
] });
add('names: reserved, unicode, long, dots, odd types', { steps: [
  { dirty: [], lists: lists([chat('c1', 'con'), chat('c2', 'école'), chat('c3', 'x'.repeat(130)), chat('c4', '...'), chat('c5', 'a/b\\c:d*e?f"g<h>i|j#k^l[m]n%o{p}q'), chat('c6', 42), chat('c7', null), chat('c8', '\u0001\u0002'), chat('c9', ` ${'é'.repeat(99)}. `), chat('c10', '😀'.repeat(60)), chat('c11', 'LPT1'), chat('c12', 'com0 ')],
    [proj('Inbox', [chat('p1', 'in inbox')]), proj('a/b', [chat('p2', 'x')]), { id: 'noname', chats: [chat('p3', 'unnamed')] }, proj('COM1', [chat('p4', 'x')])]) },
  { dirty: [] },
] });
add('dates and frames', { steps: [
  { dirty: [], lists: lists([{ id: 'd1', title: 'no dates' }, { id: 'd2', title: 'created only', createdAt: 1700000000000 },     { id: 'd4', title: 'huge', createdAt: 1, updatedAt: 8.64e15 }, { id: 'd5', title: 'too huge', createdAt: 1, updatedAt: 8.64e15 + 1 }, { id: 'd6', title: 'fraction', createdAt: 1.9, updatedAt: 1700000000000.7 },
    { id: 'd7', title: 'array frame', createdAt: 5, frame: [1] }, { id: 'd8', title: 'null frame', createdAt: 6, frame: null }, { id: 'd9', title: 'kind number', createdAt: 7, frame: { kind: 5, tags: 'x' } },
    { id: 'd10', title: 'negative', createdAt: -5, updatedAt: -1 }]) },
] });
add('string dates (one chat: ordering strings is engine-defined)', { steps: [{ dirty: [], lists: lists([{ id: 'd3', title: 'strings', createdAt: '2023-01-01', updatedAt: '5' }]) }] });
add('a chat longer than a note can hold', { histories: { big: turns({ $repeat: ['x', 300000] }, { $repeat: ['é', 300000] }) }, steps: [
  { dirty: [], lists: lists([chat('big', 'Big QA chat', { frame: { links: ['c1'] } }), chat('c1', 'Linked')]) },
] });
add('sanity: lists with junk entries', { steps: [
  { dirty: [], lists: lists([null, 5, { title: 'no id' }, { id: 7, title: 'numeric id' }, chat('ok', 'Fine')], [null, { id: 'p', name: 'P', chats: 'nope' }, proj('Real', [null, chat('ok2', 'Fine too')])]) },
] });

// ── Seeded random multi-pass scenarios ─────────────────────────────────────────────────────────
function rng(seed) { let a = seed >>> 0; return () => { a = (a + 0x6d2b79f5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
const TITLES = ['Plan', 'plan', 'Plan (2)', 'a/b', '..', 'CON', 'é', 'é', 'x'.repeat(120), '  ', '', 'Weekly QA', 'weekly qa', 'Q&A: day #1', 'nul', 'Inbox', 'Notes.', '.hidden', 'tab\there'];
const PROJECT_NAMES = ['Alpha', 'alpha', 'inbox', 'INBOX', 'A:B', 'Beta QA', 'con', '  '];
const IDS = ['a', 'A', 'b', 'a-1', 'a_1', 'a1', '10', '9', 'z-9', 'Z_9', 'm', 'M'];
for (let seed = 1; seed <= 30; seed++) {
  const r = rng(seed), pick = (xs) => xs[Math.floor(r() * xs.length)];
  const ids = IDS.filter(() => r() < 0.6);
  const histories = Object.fromEntries(ids.map((id) => [id, turns(`${id} one`, `${id} two`)]));
  const world = ids.map((id) => ({ id, title: pick(TITLES), createdAt: r() < 0.3 ? 1700000000000 : 1700000000000 + Math.floor(r() * 5) * 1000, updatedAt: 1700000100000, project: r() < 0.5 ? null : pick(PROJECT_NAMES), ...(r() < 0.3 ? { links: ids.filter(() => r() < 0.3) } : {}) }));
  const toLists = (items) => {
    const byProject = new Map(); const free = [];
    for (const w of items) { const c = chat(w.id, w.title, { createdAt: w.createdAt, updatedAt: w.updatedAt, ...(w.links ? { frame: { links: w.links, tags: ['qa'] } } : {}) }); if (w.project === null) free.push(c); else { if (!byProject.has(w.project)) byProject.set(w.project, []); byProject.get(w.project).push(c); } }
    return lists(free, [...byProject].map(([name, chats]) => proj(name, chats)));
  };
  const steps = [{ dirty: [], lists: toLists(world) }];
  let current = world, tomb = [];
  for (let s = 0; s < 3; s++) {
    const next = current.filter(() => r() > 0.15).map((w) => ({ ...w, ...(r() < 0.3 ? { title: pick(TITLES) } : {}), ...(r() < 0.2 ? { project: r() < 0.5 ? null : pick(PROJECT_NAMES) } : {}) }));
    const removed = current.filter((w) => !next.some((n) => n.id === w.id));
    if (r() < 0.7) tomb = [...tomb, ...removed.filter(() => r() < 0.7).map((w) => w.id)];
    const step = { dirty: next.filter(() => r() < 0.3).map((w) => w.id), lists: toLists(next), tombstones: tomb };
    if (r() < 0.25) step.fail = { write: next.filter(() => r() < 0.3).map((w) => `${w.project === null ? 'Chats/Inbox' : 'Chats/x'}/${w.title}.md`), ops: [] };
    if (r() < 0.25) step.vaultSet = Object.fromEntries(next.filter(() => r() < 0.2).map((w) => [`Chats/Inbox/${w.title}.md`, { content: 'edited', version: 'ed' }]));
    steps.push(step); current = next;
  }
  add(`random ${seed}`, { histories, tombstones: [], steps });
}

(async () => {
  const cases = [];
  for (const spec of CASES) cases.push({ name: spec.name, input: spec, steps: await runCase(spec) });
  const out = `{"version":1,"sources":${JSON.stringify(SOURCES)},"cases":[\n${cases.map((c) => JSON.stringify(c)).join(',\n')}\n]}\n`;
  const check = process.argv.indexOf('--check');
  if (check > 0) {
    const same = fs.readFileSync(process.argv[check + 1], 'utf8') === out;
    process.stderr.write(same ? 'recorded fixture is current\n' : 'recorded fixture differs\n');
    process.exit(same ? 0 : 1);
  }
  process.stdout.write(out);
})();
