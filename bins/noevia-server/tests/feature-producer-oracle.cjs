'use strict';
// Test-only Node oracle for the front's own feature-runtime producer (feature_producer.rs). For every case
// (an environment and the settings rows of a synthetic auth database) it runs core's REAL code at the checkout
// given and records (the sha256 of every core file it loaded goes in the fixture):
//   - features.cjs createReadOnlyFeatures(...).bootFacts (env choices in catalog order, the two restart
//     values, the browser fact, code, trustProxy), or that construction threw (an invalid env boolean);
//   - feature-runtime.cjs collect()'s two availability facts: decision-settings.cjs unavailable('choice')
//     and `unavailable() && system-one-router.cjs configuration(env).reason`, as reason ids.
// No inference machines row is written (machineUrl answers null); synthetic data only, nothing is contacted.
//
//   node bins/noevia-server/tests/feature-producer-oracle.cjs <core-checkout> <out.json>
//
// Deterministic (a fixed-seed case generator). tests/feature_producer_oracle.rs replays it; the sha256 of
// every core file it loads is in the fixture.
console.warn = () => {};
console.log = () => {};
const fs = require('node:fs');
const crypto = require('node:crypto');
const path = require('node:path');

const [core, out] = process.argv.slice(2);
if (!core || !out) throw new Error('Usage: node feature-producer-oracle.cjs <core-checkout> <out.json>');
const server = path.join(path.resolve(core), 'server');
const SOURCES = ['features.cjs', 'feature-catalog.cjs', 'feature-catalog.json', 'decision-settings.cjs',
  'decision-endpoint.cjs', 'system-one-router.cjs', 'service-endpoint.cjs', 'rust-browser-executor.cjs'];
const req = (m) => require(path.join(server, m));
const Database = require(require.resolve('better-sqlite3', { paths: [server] }));
const features = req('features.cjs');
const { createDecisionSettings } = req('decision-settings.cjs');
const systemOne = req('system-one-router.cjs');

const REASONS = new Map([
  ['Set up the decision service below before enabling this experiment.', 'unconfigured'],
  ['The configured decision service does not support choice decisions, so this experiment cannot run.', 'unsupported'],
  ['Not configured. The operator needs to point it at a dedicated local decision-model endpoint, then restart noevia.', 'unconfigured'],
]);
const reasonId = (value) => (value === null || value === undefined ? null : REASONS.get(value) || `other:${value}`);

// Axes. `undefined` = the variable is unset.
const AXES = {
  TRUST_PROXY: [undefined, 'true', 'TRUE', '1', ' true'],
  CODE_HARNESS_ENDPOINT: [undefined, '', '  ', ' ', '﻿', 'http://sandbox:9', ' x '],
  browser: [{}, { NOEVIA_RUST_BROWSER: '1' }, { NOEVIA_RUST_BROWSER: '1', NOEVIA_BROWSER_ENGINE: 'ws://engine:9' },
    { NOEVIA_RUST_BROWSER: '1', NOEVIA_BROWSER_ENGINE: ' \t' }, { NOEVIA_RUST_BROWSER: 'true', NOEVIA_BROWSER_ENGINE: 'x' },
    { NOEVIA_RUST_BROWSER: ' 1', NOEVIA_BROWSER_ENGINE: 'x' }],
  NOEVIA_FEATURE_KIWIX: [undefined, '', '1', 'off', ' Yes ', 'TRUE', 'maybe'],
  NOEVIA_FEATURE_DIARY_MCP_WRITE: [undefined, 'true', '0', 'no'],
  COWORK_DECISION_URL: [undefined, '', 'http://192.168.1.20:8040', 'http://192.168.1.20:8040/', 'http://192.168.1.20:8040/v1',
    'http://8.8.8.8', ' http://laya:8040 ', 'http://169.254.1.2', 'ftp://10.0.0.1', 'http://u:p@10.0.0.1'],
  COWORK_SYSTEM_ONE_URL: [undefined, '', 'http://10.0.0.1', 'http://10.0.0.1/v1', 'http://10.0.0.1/v1/', 'http://10.0.0.1/v2',
    'http://169.254.1.2', 'http://[fe80::1]', 'http://pi5.lan', 'http://8.8.8.8/v1', 'http://10.0.0.1/?q'],
  rows: [
    [],
    [['feature:kiwix', 'true']],
    [['feature:kiwix', 'yes']],
    [['feature:kiwix', 'false'], ['feature:diaryMcpWrite', 'true']],
    [['decision:configuration', '{"url":"","timeoutMs":1500}']],
    [['decision:configuration', '{"url":"http://10.0.0.9:8040","timeoutMs":900}']],
    [['decision:configuration', '{"url":"http://10.0.0.9:8040/x","timeoutMs":900}']],
    [['decision:configuration', '{"url":8040,"timeoutMs":900}']],
    [['decision:configuration', '{"url":["http://10.0.0.9:8040"],"timeoutMs":900}']],
    [['decision:configuration', '{bad json']],
    [['decision:configuration', '']],
    [['decision:configuration', 'null']],
    [['decision:configuration', '{"url":"http://10.0.0.9:8040","model":"laya"}'], ['feature:diaryMcpWrite', 'false']],
  ],
};

// Fixed-seed LCG: the same cases on every run.
let seed = 0x5eed1234;
const next = (n) => { seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; return seed % n; };
const pick = (axis) => AXES[axis][next(AXES[axis].length)];
const base = () => Object.fromEntries(Object.keys(AXES).map((axis) => [axis, AXES[axis][0]]));
const plans = [];
for (const axis of Object.keys(AXES)) for (const value of AXES[axis]) plans.push({ ...base(), [axis]: value });
for (let i = 0; i < 360; i++) plans.push(Object.fromEntries(Object.keys(AXES).map((axis) => [axis, pick(axis)])));

function run(plan) {
  const env = {};
  for (const [axis, value] of Object.entries(plan)) {
    if (axis === 'rows') continue;
    if (axis === 'browser') Object.assign(env, value);
    else if (value !== undefined) env[axis] = value;
  }
  const db = new Database(':memory:');
  db.exec('CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT)');
  for (const [key, value] of plan.rows) db.prepare('INSERT INTO settings(key,value) VALUES(?,?)').run(key, value);
  const availability = Object.fromEntries(['stepSupervision', 'toolGate', 'systemOneRouting', 'chatFraming', 'framingReasoner']
    .map((name) => [name, () => null]));
  let bootFacts = null, error = false;
  try {
    bootFacts = features.createReadOnlyFeatures({ db, runtime: () => null, env, availability }).bootFacts;
  } catch { error = true; }
  const settings = createDecisionSettings({
    store: { get: (key) => db.prepare('SELECT value FROM settings WHERE key=?').get(key)?.value },
    env, machineUrl: () => null, sensitivityMachineUrl: () => null,
  });
  const choice = reasonId(settings.unavailable('choice'));
  const unavailable = settings.unavailable();
  const systemOneReason = reasonId(unavailable && systemOne.configuration(env).reason);
  db.close();
  return { env, rows: plan.rows, error, bootFacts: bootFacts && JSON.parse(JSON.stringify(bootFacts)),
    choice, systemOne: systemOneReason };
}

const cases = plans.map(run);
// Every core file that was loaded (require.cache, JSON included), plus the named ones.
const loaded = Object.keys(require.cache).filter((f) => f.startsWith(server + path.sep) && !f.includes(`${path.sep}node_modules${path.sep}`))
  .map((f) => path.relative(server, f));
const pins = Object.fromEntries([...new Set([...SOURCES, ...loaded])].sort().map((f) => [`server/${f}`,
  crypto.createHash('sha256').update(fs.readFileSync(path.join(server, f))).digest('hex')]));
fs.writeFileSync(out, `${JSON.stringify({ version: 1, sources: pins, cases }, null, 1)}\n`);
