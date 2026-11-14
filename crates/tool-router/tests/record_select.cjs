#!/usr/bin/env node
'use strict';
// Records core's own chat-tool-routing.cjs `select` answers for tests/node_select_oracle.rs.
//
//   node crates/tool-router/tests/record_select.cjs <noevia-core checkout> > crates/tool-router/tests/fixtures/node-select.v1.json
//
// Run it on the build host (n5run) or in CI, never on MS02. Each scenario is one router (one
// cache) and a sequence of select calls; between calls the boxes, the switch and the embedding
// identity may change. The embedder is scripted and the same on both sides: per text, the count
// of each keyword in AXES (ASCII-lowercased) and then 0.01; a scenario may fail, hang or answer
// empty at given call numbers (counted from 1 over the whole scenario). Recorded per step: the
// answer as JSON.stringify writes it and every embed call (texts, kind).
//
// Left out on purpose (noevia#2821, fixed in the Rust port, so the answers differ): a reply with
// fewer vectors than texts, and any cacheMax small enough to evict (the default 200 and the
// non-evicting NaN/Infinity only; a scenario has far fewer than 200 distinct keys). So an empty
// reply is given to a query call only (on a document call it is the short reply).
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const core = process.argv[2];
if (!core) { process.stderr.write('usage: record_select.cjs <noevia-core checkout>\n'); process.exit(2); }
const FILES = ['server/chat-tool-routing.cjs', 'server/tool-router.cjs'];
const { createChatToolRouter } = require(path.resolve(path.join(core, FILES[0])));
const coreSha256 = Object.fromEntries(FILES.map((f) => [f, crypto.createHash('sha256').update(fs.readFileSync(path.join(core, f))).digest('hex')]));

const AXES = ['file', 'calendar', 'wiki', 'notes', 'mail'];
const lower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
const vec = (text) => AXES.map((k) => lower(text).split(k).length - 1).concat([0.01]);

let seed = 0x5e1ec7;
const rand = () => { seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; return seed / 0x100000000; };
const pick = (xs) => xs[Math.floor(rand() * xs.length)];
const some = (n, f) => Array.from({ length: Math.floor(rand() * (n + 1)) }, f);

const IDS = ['a', 'b', 'B', 'b-x', 'files', 'cal', 'ref', 'mail', 'notes-2', 'notes-10'];
const WORDS = ['file', 'File', 'files', 'calendar', 'CALENDAR', 'wiki', 'notes', 'mail', 'list', 'read', 'search',
  'the', 'and', 'é', 'naïve', '日本', '\u{1F600}', 'x'];
const sentence = (n) => some(n, () => pick(WORDS)).join(' ');

function genBox() {
  const box = { id: pick(IDS) };
  const r = rand();
  if (r < 0.6) box.label = sentence(2); else if (r < 0.7) box.label = '';
  if (rand() < 0.8) box.description = rand() < 0.04 ? 'file '.repeat(820) : sentence(5);
  if (rand() < 0.9) {
    box.tools = some(3, () => {
      const fn = {};
      if (rand() < 0.9) fn.name = pick(['t_read', 't_list', 't_find', 'file_read', 'cal_list', 'wiki_search']);
      if (rand() < 0.7) fn.description = sentence(4);
      return { type: 'function', function: fn };
    });
  }
  return box;
}

function genScenario(i) {
  const options = {};
  if (rand() < 0.3) options.topK = pick([0, 1, 2, 5, -1, 1.5]);
  if (rand() < 0.4) options.threshold = pick([0, 0.2, 0.35, 0.5, 0.8, 0.99]);
  if (rand() < 0.15) options.cacheMax = pick([NaN, Infinity]);
  const faults = [];
  if (rand() < 0.35) {
    for (const _ of some(2, () => 0)) {
      const kind = pick(['throw', 'hang', 'emptyReply', 'emptyVector']);
      faults.push({ call: 1 + Math.floor(rand() * 8), kind, ...(kind === 'throw' ? { message: pick(['embeddings 503', 'connect refused', '']) } : {}) });
    }
    if (faults.some((f) => f.kind === 'hang')) options.timeoutMs = pick([5, 0, 0.5, 2.7]);
  }
  let boxes = some(6, genBox);
  let enabled = true;
  let model = '';
  const steps = [];
  const nSteps = 1 + Math.floor(rand() * 4);
  for (let s = 0; s < nSteps; s++) {
    if (s > 0 && rand() < 0.25) boxes = some(6, genBox);
    if (rand() < 0.08) enabled = !enabled;
    if (rand() < 0.2) model = pick(['', 'embedder-a', 'embedder-b|profile']);
    const pool = [...boxes.map((b) => b.id), ...IDS];
    const selected = some(5, () => pick(pool));
    const message = rand() < 0.04 ? 'x'.repeat(1990) + ' calendar wiki' : sentence(6);
    steps.push({ boxes: JSON.parse(JSON.stringify(boxes)), enabled, model, selected, message });
  }
  return { name: `generated-${String(i).padStart(3, '0')}`, options, faults, steps };
}

const never = () => new Promise(() => {});

async function run(scenario) {
  let call = 0;
  let step;
  const deps = {
    enabled: () => step.enabled,
    boxes: () => step.boxes,
    embedModel: () => step.model,
    embed: async (texts, opts) => {
      call += 1;
      step.calls.push({ texts: [...texts], kind: opts && opts.kind });
      const fault = scenario.faults.find((f) => f.call === call);
      if (fault && fault.kind === 'throw') throw new Error(fault.message);
      if (fault && fault.kind === 'hang') return never();
      if (fault && fault.kind === 'emptyReply' && opts.kind === 'query') return [];
      if (fault && fault.kind === 'emptyVector') return texts.map(() => []);
      return texts.map(vec);
    },
    ...scenario.options,
  };
  const router = createChatToolRouter(deps);
  const steps = [];
  for (const s of scenario.steps) {
    step = { ...s, calls: [] };
    const out = await router.select(s.selected, s.message);
    steps.push({ ...s, output: JSON.stringify(out), calls: step.calls });
  }
  // NaN and Infinity do not survive JSON: written as strings, read back by the replay.
  const options = Object.fromEntries(Object.entries(scenario.options).map(([k, v]) => [k, Number.isFinite(v) ? v : String(v)]));
  return { name: scenario.name, options, faults: scenario.faults, steps };
}

(async () => {
  const scenarios = [];
  for (let i = 0; i < 240; i++) scenarios.push(await run(genScenario(i)));
  process.stdout.write(JSON.stringify({ version: 1, generator: 'crates/tool-router/tests/record_select.cjs', coreSha256, scenarios }, null, 1) + '\n');
})().catch((error) => { process.stderr.write(`${error.stack}\n`); process.exit(1); });
