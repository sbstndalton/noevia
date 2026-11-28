'use strict';
// Test-only Node oracle for the front's own feature runtime context (src/feature_context_native.rs,
// sbstndalton/noevia-rs#2986). For generated environments and settings rows it runs core's REAL
//   server/features.cjs createReadOnlyFeatures(...).bootFacts        (boot facts Node registers)
//   server/decision-settings.cjs createDecisionSettings(...).unavailable  (the collector's choice)
//   server/system-one-router.cjs configuration(env).reason           (the collector's systemOne)
// exactly as feature-runtime.cjs createContextCollector combines them, and records every case.
// Synthetic data only; nothing is contacted. Exit 2 (loud) when the checkout or a module is missing.
//
//   node bins/noevia-server/tests/feature-context-native-oracle.cjs <core-checkout> <out.json>
//
// Deterministic (seeded generator). The Rust replay is feature_context_native::tests::node_oracle.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const [core, out] = process.argv.slice(2);
if (!core || !out) { console.error('Usage: node feature-context-native-oracle.cjs <core-checkout> <out.json>'); process.exit(2); }
const SERVER = path.join(path.resolve(core), 'server');
const FILES = ['features.cjs', 'decision-settings.cjs', 'system-one-router.cjs', 'feature-runtime.cjs', 'feature-catalog.json'];
for (const f of FILES) if (!fs.existsSync(path.join(SERVER, f))) { console.error(`core module missing: server/${f}`); process.exit(2); }
const { createReadOnlyFeatures, REGISTRY } = require(path.join(SERVER, 'features.cjs'));
const { createDecisionSettings } = require(path.join(SERVER, 'decision-settings.cjs'));
const { configuration: systemOne } = require(path.join(SERVER, 'system-one-router.cjs'));
const sources = Object.fromEntries(FILES.map(f => [f, crypto.createHash('sha256').update(fs.readFileSync(path.join(SERVER, f))).digest('hex')]));

// feature-runtime.cjs REASONS: the only reasons allowed on the wire.
const REASONS = new Map([
  ['Set up the decision service below before enabling this experiment.', 'decision-service-unconfigured'],
  ['The configured decision service does not support choice decisions, so this experiment cannot run.', 'choice-unsupported'],
  ['Not configured. The operator needs to point it at a dedicated local decision-model endpoint, then restart noevia.', 'system-one-unconfigured'],
]);
const reasonId = v => { if (v === null) return null; const id = REASONS.get(v); if (!id) throw new Error('reason not on the wire'); return id; };

function rng(seed) {
  let a = seed >>> 0;
  return () => { a = (a + 0x6d2b79f5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}
const next = rng(2986);
const pick = list => list[Math.floor(next() * list.length)];

const U = undefined;
const ENV = {
  NOEVIA_FEATURE_KIWIX: [U, U, U, '1', 'false', '  TRUE ', 'on', '', 'maybe'],
  NOEVIA_FEATURE_DIARY_MCP_WRITE: [U, U, 'yes', 'off', ' '],
  CODE_HARNESS_ENDPOINT: [U, '', '   ', 'http://qa-code:9000', ' '],
  TRUST_PROXY: [U, 'true', 'TRUE', '1', 'true '],
  NOEVIA_RUST_BROWSER: [U, U, '1', 'true', ' 1'],
  NOEVIA_BROWSER_ENGINE: [U, ' ', 'qa-engine'],
  COWORK_DECISION_URL: [U, '', 'http://10.0.0.2:8080', 'http://10.0.0.2:8080/v1', 'https://example.com', 'http://169.254.10.1', 'ftp://10.0.0.2', ' http://127.0.0.1:9 ', 'http://10.0.0.2/?x'],
  COWORK_SYSTEM_ONE_URL: [U, '', 'http://10.0.0.3/v1', 'http://10.0.0.3/v1/', 'http://10.0.0.3/v2', 'http://169.254.1.1/', '  http://127.0.0.1:9/  ', 'http://u:p@10.0.0.3/'],
};
const ROWS = {
  'feature:kiwix': [U, U, 'true', 'false', 'TRUE', 1],
  'feature:diaryMcpWrite': [U, 'true', 'false'],
  'decision:configuration': [U, U, '{"url":"http://192.168.1.4","timeoutMs":1500}', '{"url":""}', 'not json', '5', '{"url":5}',
    '{"url":["http://10.1.1.1"]}', '{}', 'null', '{"url":"https://example.org"}', '{"url":"http://10.1.1.1/v1"}', '{"url":null}'],
};
// Legacy keys some features still read (features.cjs spec.legacy): one row each, sometimes.
const LEGACY = Object.entries(REGISTRY).filter(([, s]) => s.legacy?.name).map(([id, s]) => [id, s.legacy.name]);
const MACHINE = [null, null, 'http://10.0.0.9:7000', 'http://8.8.8.8:1', ''];

function makeCase(i) {
  const env = {};
  for (const [k, vs] of Object.entries(ENV)) { const v = pick(vs); if (v !== U) env[k] = v; }
  const rows = [];
  for (const [k, vs] of Object.entries(ROWS)) { const v = pick(vs); if (v !== U) rows.push({ key: k, value: v }); }
  for (const [, legacy] of LEGACY) if (next() < 0.3) rows.push({ key: `feature:${legacy}`, value: pick(['true', 'false']) });
  return { name: `case-${i}`, env, rows, machine: pick(MACHINE) };
}

function run(c) {
  const get = key => c.rows.find(r => r.key === key)?.value;
  // features.cjs's typed read: "CASE WHEN typeof(value)='text' AND value IN ('true','false') THEN value ELSE NULL END".
  const db = { prepare: () => ({ get: key => { const v = get(key); return v === undefined ? undefined : { value: typeof v === 'string' && (v === 'true' || v === 'false') ? v : null }; } }) };
  const answer = {};
  try {
    const noop = () => null;
    const setup = createReadOnlyFeatures({ db, runtime: () => null, env: c.env,
      availability: { stepSupervision: noop, toolGate: noop, systemOneRouting: noop, chatFraming: noop, framingReasoner: noop } });
    answer.boot = { ...setup.bootFacts, env: [...setup.bootFacts.env], restart: [...setup.bootFacts.restart] };
  } catch { answer.boot = { threw: true }; }
  const store = { get: key => { const v = get(key); return typeof v === 'string' ? v : v === undefined ? undefined : String(v); } };
  const settings = createDecisionSettings({ store, env: c.env, machineUrl: () => c.machine });
  answer.choice = reasonId(settings.unavailable('choice'));
  answer.systemOne = reasonId(settings.unavailable() && systemOne(c.env).reason);
  return answer;
}

const cases = [];
for (let i = 0; i < 600; i++) { const c = makeCase(i); cases.push({ ...c, answer: run(c) }); }
fs.writeFileSync(out, JSON.stringify({ version: 1, sources, cases }, null, 1) + '\n');
