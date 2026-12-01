'use strict';
// noevia#2394: with the model loader unreachable, the download status is "unavailable", not a fault.
// The facts bridge (rust-model-downloads-read-facts.cjs) answers {kind:'failed'} for a manager answer
// that is not ok (the front maps it to 502 "Download status unavailable") and {kind:'fault'} (500) for
// a throw; a refused connection used to be that throw.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createLlamaCppManager } = require('./llamacpp-manager.cjs');

function managerWith(fetchJson, t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'downloads-2394-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return createLlamaCppManager({
    baseUrl: 'http://127.0.0.1:9/v1', fetchJson,
    fetchStream: async () => { throw new Error('connect ECONNREFUSED'); },
    downloadStatePath: path.join(dir, 'downloads.json'),
  });
}

test('a refused loader connection is an unavailable download status, not a throw', async (t) => {
  const refused = Object.assign(new Error('connect ECONNREFUSED 127.0.0.1:9'), { code: 'ECONNREFUSED' });
  const manager = managerWith(async () => { throw refused; }, t);
  assert.deepEqual(await manager.downloads(), { ok: false, status: 502, body: { error: 'Download status unavailable' } });
});

test('an answered but malformed listing stays a fault, and a good one is a listing', async (t) => {
  const malformed = managerWith(async () => ({ ok: true, status: 200, body: { data: 'nope' } }), t);
  await assert.rejects(malformed.downloads(), /Invalid router download listing/);
  const good = managerWith(async () => ({ ok: true, status: 200, body: { data: [] } }), t);
  const answer = await good.downloads();
  assert.equal(answer.ok, true);
  assert.deepEqual(answer.body.jobs, []);
});
