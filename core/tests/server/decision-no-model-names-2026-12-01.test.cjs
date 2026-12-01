'use strict';
// Owner order 2026-12-01: decision code is keyed by the decision protocol (profile ids 'system-one' and
// 'typesafe'), never by a model name. A model name may appear in code only where an id or key saved before
// the rename is read (LEGACY_*, LAYA_API_KEY, SYSTEM_ONE_HOSTS). Comments are not checked here.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..', '..');
const NODE = ['server/decision-models.cjs', 'server/decision-endpoint.cjs', 'server/decision-settings.cjs',
  'server/system-one-router.cjs', 'server/load-advisor.cjs', 'server/rust-model-assignments-facts.cjs'];
const RUST = ['bins/noevia-server/src/decision_state.rs', 'bins/noevia-server/src/chat_decision_native.rs',
  'bins/noevia-server/src/decision_settings_routes.rs', 'bins/noevia-server/src/model_maint/load_advisor.rs',
  'bins/noevia-server/src/model_assignments_native.rs', 'crates/chat-prepare/src/system_one.rs'];
const NAME = /laya|kev[-_.:]?0|\bkev\b|convaiinnovations|ollaya/i;
const ALLOWED = /LEGACY_|LAYA_API_KEY|SYSTEM_ONE_HOSTS/;

function codeLines(text, rust) {
  const body = rust ? text.split('#[cfg(test)]')[0] : text;
  return body.split('\n').map((line, i) => [i + 1, line.replace(/\/\/.*$/, '')])
    .filter(([, line]) => { const t = line.trim(); return t && !t.startsWith('*') && !t.startsWith('/*'); });
}

test('decision code names no model, except where an old saved id or key is read', (t) => {
  const rsRoot = path.join(root, '..', 'rs');
  const files = NODE.map((f) => [path.join(root, f), false]);
  if (fs.existsSync(rsRoot)) files.push(...RUST.map((f) => [path.join(rsRoot, f), true]));
  else t.diagnostic('rs/ not beside core/: Rust sources not checked');
  const hits = [];
  for (const [file, rust] of files) {
    for (const [n, line] of codeLines(fs.readFileSync(file, 'utf8'), rust)) {
      if (NAME.test(line) && !ALLOWED.test(line)) hits.push(`${path.relative(root, file)}:${n}: ${line.trim()}`);
    }
  }
  assert.deepEqual(hits, []);
});

test('the guard catches a model name in code and lets the legacy table through', () => {
  assert.ok(NAME.test("const id = 'laya';"));
  assert.ok(NAME.test('model: "ollaya.dev/x"'));
  assert.ok(ALLOWED.test("const LEGACY_PROFILE_IDS = { laya: 'system-one' };"));
  assert.deepEqual(codeLines("// laya in a comment\nconst a = 1; // laya", false).filter(([, l]) => NAME.test(l)), []);
});
