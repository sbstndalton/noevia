'use strict';
// Review of #3525 (B1), switch OFF (Node decision settings): a Settings save rewrites the old TypeSafe id kev-0.8b
// to `typesafe`. The outgoing TypeSafe request must still name the model the old setting sent while the deployment
// names the old id; an explicit served model still wins; with nothing to resolve the body says model:null and a
// startup warning names the missing setting. A blank new system-one key never hides a real old one (R5).
// The switch-ON (Rust) half is rs/bins/noevia-server/tests/decision_resave_served_model.rs. Keys are synthetic.
const test = require('node:test'), assert = require('node:assert/strict');
const { createDecisionSettings, startupWarnings } = require('./decision-settings.cjs');
const { servedModelFor, systemOneKeyFrom } = require('./decision-models.cjs');

const URL_ = 'http://10.1.0.5:8040';
const LEGACY_SERVED = 'ollaya.dev/library/kev:0.8b';
const resaved = JSON.stringify({ url: URL_, timeoutMs: 3000, model: 'typesafe' });

async function sentAfterResave(env) {
  let init = null;
  const s = createDecisionSettings({
    store: { get: (k) => (k === 'decision:configuration' ? resaved : null) },
    env: { COWORK_DECISION_URL: URL_, ...env },
    fetchImpl: async (_u, i) => { init = i; return Response.json({ answers: { d: { probabilities: { a: 0.8, b: 0.2 } } } }); },
  });
  const b = s.backend();
  assert.equal(b.model, 'typesafe');
  await b.decide({ question: 'QA synthetic: which?', context: { stateText: 'QA synthetic' }, options: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }] }).catch(() => null);
  assert.ok(init, 'a request went out');
  return { body: JSON.parse(init.body), servedModel: b.servedModel };
}

test('a re-save keeps the old served model while the deployment names the old id', async () => {
  const r = await sentAfterResave({ COWORK_DECISION_MODEL: 'kev-0.8b' });
  assert.equal(r.body.model, LEGACY_SERVED);
  assert.equal(r.servedModel, LEGACY_SERVED);
  assert.deepEqual(startupWarnings({ COWORK_DECISION_URL: URL_, COWORK_DECISION_MODEL: 'kev-0.8b' }), []);
});

test('an explicit served model still wins after a re-save', async () => {
  const r = await sentAfterResave({ COWORK_DECISION_MODEL: 'kev-0.8b', NOEVIA_DECISION_SERVED_MODEL: 'syn/served' });
  assert.equal(r.body.model, 'syn/served');
});

test('with nothing to resolve the body has no model and the startup warning says so', async () => {
  const r = await sentAfterResave({ COWORK_DECISION_MODEL: 'typesafe' });
  assert.equal(r.body.model, null);
  const w = startupWarnings({ COWORK_DECISION_URL: URL_, COWORK_DECISION_MODEL: 'typesafe' });
  assert.equal(w.length, 1);
  assert.match(w[0], /NOEVIA_DECISION_SERVED_MODEL/);
  assert.equal(servedModelFor({ COWORK_DECISION_MODEL: 'kev-0.8b' }, 'typesafe'), LEGACY_SERVED);
});

test('a blank new system-one key counts as unset (R5)', () => {
  assert.equal(systemOneKeyFrom({ NOEVIA_SYSTEM_ONE_API_KEY: '  ', LAYA_API_KEY: 'syn-old-key' }), 'syn-old-key');
  assert.equal(systemOneKeyFrom({ NOEVIA_SYSTEM_ONE_API_KEY: '', LAYA_API_KEY: 'syn-old-key' }), 'syn-old-key');
  assert.equal(systemOneKeyFrom({ NOEVIA_SYSTEM_ONE_API_KEY: 'syn-new-key', LAYA_API_KEY: 'syn-old-key' }), 'syn-new-key');
  assert.equal(systemOneKeyFrom({}), undefined);
});
