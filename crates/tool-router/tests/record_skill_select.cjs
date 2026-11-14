#!/usr/bin/env node
'use strict';
// Records core's own chat-skill-routing.cjs `select` answers for tests/node_skill_select_oracle.rs.
//
//   node crates/tool-router/tests/record_skill_select.cjs <noevia-core checkout> > crates/tool-router/tests/fixtures/node-skill-select.v1.json
//
// Run it on the build host (n5run) or in CI, never on MS02. One router (one cache) per scenario
// and a sequence of select calls; the skills, the switch and the embedding identity may change
// between calls. The scripted embedder is the one of record_select.cjs (keyword counts, then 0.01)
// with throws, empty query replies and empty vectors at given call numbers. Recorded per step: the
// answer as JSON.stringify writes it with each loaded skill given by its `file`, and every embed
// call (texts, kind).
//
// Left out on purpose (the Rust port differs): a hang (Node has no deadline: noevia#2822), a reply
// with fewer vectors than texts and a cacheMax small enough to evict (noevia#2821).
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const core = process.argv[2];
if (!core) { process.stderr.write('usage: record_skill_select.cjs <noevia-core checkout>\n'); process.exit(2); }
const FILE = 'server/chat-skill-routing.cjs';
const { createChatSkillRouter } = require(path.resolve(path.join(core, FILE)));
const coreSha256 = { [FILE]: crypto.createHash('sha256').update(fs.readFileSync(path.join(core, FILE))).digest('hex') };

const AXES = ['file', 'calendar', 'wiki', 'notes', 'mail'];
const lower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
const vec = (text) => AXES.map((k) => lower(text).split(k).length - 1).concat([0.01]);

let seed = 0x51c11;
const rand = () => { seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; return seed / 0x100000000; };
const pick = (xs) => xs[Math.floor(rand() * xs.length)];
const some = (n, f) => Array.from({ length: Math.floor(rand() * (n + 1)) }, f);
const WORDS = ['file', 'File', 'calendar', 'wiki', 'notes', 'mail', 'mail', 'read', 'the', 'é', '日本', '\u{1F600}', 'x'];
const sentence = (n) => some(n, () => pick(WORDS)).join(' ');

function genSkill(i) {
  const s = {};
  if (rand() < 0.9) s.file = `s${i}/SKILL.md`;
  if (rand() < 0.9) s.name = pick(['a', 'b', 'files', 'notes-2', 'mail']);
  const d = rand();
  if (d < 0.85) s.description = rand() < 0.05 ? 'mail '.repeat(240) : sentence(4); else if (d < 0.92) s.description = '';
  const c = rand();
  if (c < 0.9) s.content = 'body'; else if (c < 0.95) s.content = '';
  const v = rand();
  if (v < 0.1) s.valid = false; else if (v < 0.6) s.valid = true; else if (v < 0.65) s.valid = 0;
  return s;
}

function genScenario(i) {
  const options = {};
  if (rand() < 0.4) options.threshold = pick([0, 0.2, 0.5, 0.7, 0.95, -1]);
  if (rand() < 0.4) options.margin = pick([0, 0.03, 0.1, 0.5, -1]);
  if (rand() < 0.1) options.cacheMax = Infinity;
  const faults = [];
  if (rand() < 0.3) {
    for (const _ of some(2, () => 0)) {
      const kind = pick(['throw', 'emptyReply', 'emptyVector']);
      faults.push({ call: 1 + Math.floor(rand() * 8), kind, ...(kind === 'throw' ? { message: pick(['down', '']) } : {}) });
    }
  }
  let skills = some(5, (_, k) => genSkill(k));
  let enabled = true;
  let identity = '';
  const steps = [];
  const nSteps = 1 + Math.floor(rand() * 4);
  for (let s = 0; s < nSteps; s++) {
    if (s > 0 && rand() < 0.25) skills = some(5, (_, k) => genSkill(k));
    if (rand() < 0.08) enabled = !enabled;
    if (rand() < 0.2) identity = pick(['', 'embedder-a', 'embedder-b|profile']);
    const r = rand();
    const message = r < 0.06 ? pick(['', '   ', ' ﻿　\n', '\u0085']) : r < 0.09 ? 'x'.repeat(1995) + ' mail notes' : sentence(5);
    steps.push({ skills: JSON.parse(JSON.stringify(skills)), enabled, identity, message });
  }
  return { name: `generated-${String(i).padStart(3, '0')}`, options, faults, steps };
}

async function run(scenario) {
  let call = 0;
  let step;
  const router = createChatSkillRouter({
    enabled: () => step.enabled,
    embedIdentity: () => step.identity,
    embed: async (texts, opts) => {
      call += 1;
      step.calls.push({ texts: [...texts], kind: opts && opts.kind });
      const fault = scenario.faults.find((f) => f.call === call);
      if (fault && fault.kind === 'throw') throw new Error(fault.message);
      if (fault && fault.kind === 'emptyReply' && opts.kind === 'query') return [];
      if (fault && fault.kind === 'emptyVector') return texts.map(() => []);
      return texts.map(vec);
    },
    ...scenario.options,
  });
  const steps = [];
  for (const s of scenario.steps) {
    step = { ...s, calls: [] };
    const out = await router.select(s.skills, s.message);
    steps.push({ ...s, output: JSON.stringify({ ...out, loaded: out.loaded.map((x) => x.file) }), calls: step.calls });
  }
  const options = Object.fromEntries(Object.entries(scenario.options).map(([k, v]) => [k, Number.isFinite(v) ? v : String(v)]));
  return { name: scenario.name, options, faults: scenario.faults, steps };
}

(async () => {
  const scenarios = [];
  for (let i = 0; i < 240; i++) scenarios.push(await run(genScenario(i)));
  process.stdout.write(JSON.stringify({ version: 1, generator: 'crates/tool-router/tests/record_skill_select.cjs', coreSha256, scenarios }, null, 1) + '\n');
})().catch((error) => { process.stderr.write(`${error.stack}\n`); process.exit(1); });
