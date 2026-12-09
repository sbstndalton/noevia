'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const { evaluateRouter, makeV1Adapter, DEFAULT_CASES } = require('./autorouter-v2-eval.cjs');

test('route-v2.json has >= 300 synthetic labelled cases covering all 15 categories', () => {
  const data = JSON.parse(fs.readFileSync(DEFAULT_CASES, 'utf8'));
  assert.ok(Array.isArray(data.cases), 'cases must be an array');
  assert.ok(data.cases.length >= 300, `expected >= 300 cases, got ${data.cases.length}`);
  assert.equal(data.categories.length, 15, 'must cover all 15 categories');

  const counts = {};
  for (const c of data.cases) {
    assert.ok(c.id && c.input && c.expected, `malformed case ${c.id}`);
    counts[c.expected.category] = (counts[c.expected.category] || 0) + 1;
  }
  for (const cat of data.categories) {
    assert.ok((counts[cat] || 0) >= 20, `category ${cat} needs >= 20 cases, got ${counts[cat] || 0}`);
  }
});

test('route.json has >= 300 backward-compatible cases', () => {
  const routePath = path.join(__dirname, 'cases', 'route.json');
  const route = JSON.parse(fs.readFileSync(routePath, 'utf8'));
  const total = Object.values(route).reduce((acc, arr) => acc + (Array.isArray(arr) ? arr.length : 0), 0);
  assert.ok(total >= 300, `expected >= 300 cases in route.json, got ${total}`);
  const valid = new Set(['fast', 'smart', 'code', 'creative']);
  for (const [lang, arr] of Object.entries(route)) {
    for (const [label, msg] of arr) {
      assert.ok(valid.has(label), `invalid label ${label} in ${lang}`);
      assert.equal(typeof msg, 'string');
    }
  }
});

test('v1 baseline runs cleanly offline and reports all required metrics', async () => {
  const data = JSON.parse(fs.readFileSync(DEFAULT_CASES, 'utf8'));
  const report = await evaluateRouter(makeV1Adapter(), data);
  assert.equal(report.total_cases, data.cases.length);
  assert.equal(typeof report.metrics.role_accuracy_pct, 'number');
  assert.equal(typeof report.metrics.category_accuracy_pct, 'number');
  assert.equal(typeof report.metrics.diary_private_local_recall_pct, 'number');
  assert.equal(typeof report.metrics.unnecessary_swap_rate_pct, 'number');
  assert.ok(report.metrics.latency_ms.p95 < 5, `fallback p95 latency must be < 5 ms, got ${report.metrics.latency_ms.p95}`);
});
