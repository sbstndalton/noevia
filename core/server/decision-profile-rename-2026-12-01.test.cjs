'use strict';
// Owner order 2026-12-01, phase 1 of the rename: decision profiles are 'system-one' and 'typesafe'. Ids and key
// names saved before the rename are still read; new ones win; the TypeSafe server's model is configuration.
const test = require('node:test'), assert = require('node:assert/strict');
const { profileFor, normalizeProfileId, knownModel, servedModelFor, legacyIdOf, PROFILE_IDS } = require('./decision-models.cjs');
const { createDecisionEndpoint } = require('./decision-endpoint.cjs');
const { describeDecision, DECISION_MODELS } = require('./decision-settings.cjs');

const URL_ = 'http://10.1.0.5:8040';
const ask = { state: 'QA synthetic', question: 'Which?', options: [{ id: 'a', label: 'A' }, { id: 'b', label: 'B' }] };
const typesafeReply = { answers: { d: { probabilities: { a: 0.8, b: 0.2 } } } };
const decisionsReply = { selected: 'a', scores: { a: 0.8, b: 0.2 }, model: 'syn-service-model' };
async function sent(env, reply) {
  let init;
  const e = createDecisionEndpoint({ env: { COWORK_DECISION_URL: URL_, ...env }, fetchImpl: async (_u, i) => { init = i; return Response.json(reply); } });
  const result = await e.choice(ask);
  return { body: JSON.parse(init.body), auth: init.headers.Authorization || null, result, model: e.model };
}

test('old saved ids read as their profile; new ids are the ones offered and reported', () => {
  assert.deepEqual(DECISION_MODELS, ['system-one', 'typesafe']);
  assert.deepEqual(PROFILE_IDS, ['system-one', 'typesafe']);
  assert.equal(profileFor('laya').id, 'system-one');
  assert.equal(profileFor(' KEV-0.8B ').id, 'typesafe');
  assert.equal(profileFor('TypeSafe').id, 'typesafe');
  assert.equal(profileFor(undefined).id, 'system-one');
  assert.equal(normalizeProfileId('qa-model'), '');
  assert.ok(knownModel('kev-0.8b') && knownModel('typesafe') && knownModel('') && !knownModel('qa-model'));
  assert.equal(legacyIdOf('typesafe'), 'kev-0.8b');
  assert.equal(legacyIdOf('qa-model'), null);
});

test('the served model: new name, then old name, then (old id only) what the old setting sent', () => {
  assert.equal(servedModelFor({ NOEVIA_DECISION_SERVED_MODEL: ' syn/new ', COWORK_DECISION_SERVED_MODEL: 'syn/old', COWORK_DECISION_MODEL: 'typesafe' }), 'syn/new');
  assert.equal(servedModelFor({ COWORK_DECISION_SERVED_MODEL: 'syn/old', COWORK_DECISION_MODEL: 'typesafe' }), 'syn/old');
  assert.equal(servedModelFor({ COWORK_DECISION_MODEL: 'typesafe' }), null);
  assert.equal(servedModelFor({ COWORK_DECISION_MODEL: 'kev-0.8b' }), 'ollaya.dev/library/kev:0.8b');
});

test('a TypeSafe request carries the configured served model and the TypeSafe key; the old id still works', async () => {
  const fresh = await sent({ COWORK_DECISION_MODEL: 'typesafe', NOEVIA_DECISION_SERVED_MODEL: 'syn/served', COWORK_DECISION_API_KEY: 'syn-ts-key', NOEVIA_SYSTEM_ONE_API_KEY: 'syn-s1-key' }, typesafeReply);
  assert.equal(fresh.body.model, 'syn/served');
  assert.equal(fresh.auth, 'Bearer syn-ts-key');
  assert.equal(fresh.model, 'typesafe');
  assert.equal(fresh.result.metadata?.model ?? fresh.result.model, 'typesafe');
  const old = await sent({ COWORK_DECISION_MODEL: 'kev-0.8b', COWORK_DECISION_API_KEY: 'syn-ts-key' }, typesafeReply);
  assert.equal(old.body.model, 'ollaya.dev/library/kev:0.8b');
  assert.equal(old.model, 'typesafe');
});

test('a system-one request uses NOEVIA_SYSTEM_ONE_API_KEY, else LAYA_API_KEY, and reports only the profile id', async () => {
  const both = await sent({ NOEVIA_SYSTEM_ONE_API_KEY: 'syn-new', LAYA_API_KEY: 'syn-old', COWORK_DECISION_API_KEY: 'syn-ts-key' }, decisionsReply);
  assert.equal(both.auth, 'Bearer syn-new');
  assert.deepEqual(Object.keys(both.body).sort(), ['options', 'question', 'state']);
  const old = await sent({ LAYA_API_KEY: 'syn-old' }, decisionsReply);
  assert.equal(old.auth, 'Bearer syn-old');
  assert.equal(old.model, 'system-one');
  const none = await sent({ COWORK_DECISION_API_KEY: 'syn-ts-key' }, decisionsReply);
  assert.equal(none.auth, null, 'the TypeSafe key never goes to the system-one service');
});

test('describe names the profile and, for one release, the old id beside it', () => {
  const d = describeDecision({ COWORK_DECISION_URL: URL_, COWORK_DECISION_MODEL: 'kev-0.8b' });
  assert.deepEqual(d.decision, { model: 'typesafe', state: 'active', source: 'deployment', legacyModel: 'kev-0.8b' });
  const n = describeDecision({ COWORK_DECISION_URL: URL_, COWORK_DECISION_MODEL: 'typesafe' });
  assert.equal(n.decision.model, 'typesafe');
  assert.equal(n.decision.legacyModel, 'kev-0.8b');
  const u = describeDecision({ COWORK_DECISION_URL: URL_, COWORK_DECISION_MODEL: 'qa-model' });
  assert.deepEqual(u.decision, { model: 'qa-model', state: 'active', source: 'deployment' });
});
