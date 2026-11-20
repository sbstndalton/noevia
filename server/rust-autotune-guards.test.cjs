'use strict';
// Auto-tune is the Rust front's (noevia-rs autoengine_tune.rs, or its trial runner): this process has no auto-tuner and
// no auto-tune bridges. Each auto-tune route that still reaches this port directly is refused before authentication.
const test = require('node:test'), assert = require('node:assert/strict');

const parseRequestUrl = (req) => { try { return new URL(req.url, 'http://localhost'); } catch { return null; } };
function call(mod, method, url) {
  let sent = null;
  const res = {};
  const json = (r, status, body) => { assert.equal(r, res); sent = { status, body }; };
  const refused = require(mod).refuseOwned({ method, url, headers: {} }, res, { parseRequestUrl, json });
  return { refused, sent };
}

const GUARDS = [
  ['./rust-autotune-read.cjs', 'GET', '/api/models/autotune'],
  ['./rust-autotune-cancel.cjs', 'POST', '/api/models/autotune/cancel'],
  ['./rust-autotune-clear.cjs', 'POST', '/api/models/autotune/clear'],
  ['./rust-autotune-resume.cjs', 'POST', '/api/models/autotune/resume'],
  ['./rust-autotune-settings.cjs', 'POST', '/api/models/autotune/settings'],
  ['./rust-autotune-untuned.cjs', 'GET', '/api/models/autotune/untuned'],
];

test('every auto-tune route reaching this port is refused 503 with its own ownership text', () => {
  for (const [mod, method, url] of GUARDS) {
    const { refused, sent } = call(mod, method, url + '?model=qa');
    assert.equal(refused, true, url);
    assert.equal(sent.status, 503, url);
    assert.deepEqual(sent.body, require(mod).ROUTE_REFUSAL, url);
  }
});

test('other paths pass the guards untouched', () => {
  for (const [mod, method] of GUARDS) {
    for (const url of ['/api/models', '/api/models/autotunex', '/api/models/calibration']) {
      assert.deepEqual(call(mod, method, url), { refused: false, sent: null }, `${mod} ${url}`);
    }
  }
});

test('the deleted Node auto-tuner and its bridges stay deleted', () => {
  const fs = require('node:fs'), path = require('node:path');
  for (const f of ['llamacpp-full-autotune.cjs', 'rust-autotune-read-bridge.cjs', 'rust-autotune-cancel-bridge.cjs',
    'rust-autotune-clear-bridge.cjs', 'rust-autotune-resume-bridge.cjs', 'rust-autotune-settings-bridge.cjs',
    'rust-autotune-untuned-facts.cjs']) assert.equal(fs.existsSync(path.join(__dirname, f)), false, f);
  const index = fs.readFileSync(path.join(__dirname, 'index.cjs'), 'utf8');
  assert.doesNotMatch(index, /autotune-[a-z]+-bridge|autotune-untuned-facts|autotuneStatePath/);
});
