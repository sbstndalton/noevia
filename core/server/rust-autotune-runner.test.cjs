'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { IMPL_ENV, AUTOTUNE_RUNNER_OWNER, frontOwnsRunner } = require('./rust-autotune-runner.cjs');
const { createModelManager } = require('./model-manager.cjs');

test('auto-tune is the front\'s unless AUTOTUNE_RUNNER_IMPL is exactly node (an older front\'s rollback value)', () => {
  assert.equal(IMPL_ENV, 'AUTOTUNE_RUNNER_IMPL');
  assert.equal(AUTOTUNE_RUNNER_OWNER, 'noevia-autotune-runner-rust/1');
  for (const env of [{}, undefined, { AUTOTUNE_RUNNER_IMPL: '' }, { AUTOTUNE_RUNNER_IMPL: 'rust' }, { AUTOTUNE_RUNNER_IMPL: 'autoengine' }])
    assert.equal(frontOwnsRunner(env), true, JSON.stringify(env));
  assert.equal(frontOwnsRunner({ AUTOTUNE_RUNNER_IMPL: 'node' }), false);
});

test('the manager builds no auto-tuner and reports auto-tune only through the front facade', t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-autotune-owner-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const ini = path.join(dir, 'models.ini');
  fs.writeFileSync(ini, 'version = 1\n[qa-synthetic]\nmodel = /models/qa-synthetic.gguf\n');
  const base = { kind: 'llamacpp', baseUrl: 'http://synthetic', presetPath: ini, fetchJson: async () => ({ ok: true, body: { data: [] } }),
    calibrationStatePath: path.join(dir, 'cal.json') };
  const alone = createModelManager({ ...base, autotuneStatePath: path.join(dir, 'tune.json') });
  assert.equal(alone.autotune, null);
  assert.equal(alone.capabilities.autotune, false);
  assert.equal(fs.existsSync(path.join(dir, 'tune.json')), false);
  const fronted = createModelManager({ ...base, frontAutotune: { tuningActive: () => false, flushReload: async () => {} } });
  assert.equal(fronted.autotune, null);
  assert.equal(fronted.capabilities.autotune, true);
});

const { createFrontAutotune } = require('./rust-autotune-runner.cjs');
function fakeFront(replies) {
  const asked = [];
  return { asked, client: { async autotune(op, payload) { asked.push([op, payload]); const r = replies[op]; if (r instanceof Error) throw r; return r; } } };
}

test('#2516: the front facade reads the run\'s state and asks the front for the owed re-read', async () => {
  const f = fakeFront({ state: { status: 200, body: { running: true } }, flush: { status: 200, body: { flushed: true } } });
  const facade = createFrontAutotune({ client: f.client, intervalMs: 60000 });
  assert.equal(facade.tuningActive(), false, 'false until the front answers');
  await facade.poll();
  assert.equal(facade.tuningActive(), true);
  await facade.flushReload('qa-synthetic');
  assert.deepEqual(f.asked.at(-1), ['flush', { model: 'qa-synthetic' }]);
  await facade.flushReload();
  assert.deepEqual(f.asked.at(-1), ['flush', {}]);
});

test('the facade keeps no timer: it asks again only when read, at most once per interval', async () => {
  const f = fakeFront({ state: { status: 200, body: { running: true } } });
  const facade = createFrontAutotune({ client: f.client, intervalMs: 50 });
  facade.start();
  await new Promise((r) => setImmediate(r));
  assert.equal(f.asked.length, 1, 'one ask at start');
  assert.equal(facade.tuningActive(), true);
  assert.equal(f.asked.length, 1, 'a read inside the interval asks nothing');
  await new Promise((r) => setTimeout(r, 80));
  assert.equal(f.asked.length, 1, 'nothing is asked while nobody reads');
  facade.tuningActive();
  assert.equal(f.asked.length, 2, 'a read after the interval asks again');
});

test('#2516: a front that cannot re-read, or cannot be reached, refuses the load with the runner\'s sentence', async () => {
  const says = 'The model server has not re-read the restored settings yet. Try again shortly.';
  const refused = createFrontAutotune({ client: fakeFront({ flush: { status: 503, body: { error: says } }, state: new Error('down') }).client, log: () => {} });
  await assert.rejects(refused.flushReload('m'), (e) => e.publicMessage === says);
  await refused.poll();
  assert.equal(refused.tuningActive(), false, 'an unreachable front is no active run');
  const gone = createFrontAutotune({ client: fakeFront({ flush: new Error('timeout') }).client, log: () => {} });
  await assert.rejects(gone.flushReload('m'), (e) => e.publicMessage === says);
  // A front without the routes runs no auto-tune: nothing is owed.
  const older = createFrontAutotune({ client: fakeFront({ flush: { status: 404, body: { error: 'Not found' } } }).client });
  await older.flushReload('m');
});

test('#2516: the manager asks the front facade before a load and counts its run as tuning', async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-autotune-facade-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const ini = path.join(dir, 'models.ini');
  fs.writeFileSync(ini, 'version = 1\n[qa-synthetic]\nmodel = /models/qa-synthetic.gguf\n');
  const f = fakeFront({ state: { status: 200, body: { running: true } }, flush: { status: 200, body: { flushed: true } } });
  const frontAutotune = createFrontAutotune({ client: f.client, intervalMs: 60000 });
  const manager = createModelManager({ kind: 'llamacpp', baseUrl: 'http://synthetic', presetPath: ini,
    fetchJson: async () => ({ ok: true, body: { data: [] } }), calibrationStatePath: path.join(dir, 'cal.json'), frontAutotune });
  assert.equal(manager.autotune, null);
  assert.equal(manager.tuningActive(), false);
  await frontAutotune.poll();
  assert.equal(manager.tuningActive(), true);
  await manager.prepareLoad('qa-synthetic').catch(() => {});
  assert.ok(f.asked.some(([op, p]) => op === 'flush' && p.model === 'qa-synthetic'), JSON.stringify(f.asked));
});

test('#3123: after an idle period with no reads, the first fresh read sees a tune started by the front', async (t) => {
  let frontRunning = false;
  const asked = [];
  const client = {
    async autotune(op, payload) {
      asked.push([op, payload]);
      await new Promise((r) => setTimeout(r, 10));
      return { status: 200, body: { running: frontRunning } };
    },
  };
  const frontAutotune = createFrontAutotune({ client, intervalMs: 30, freshTimeoutMs: 500 });
  frontAutotune.start();
  // Initial poll settles with running=false.
  assert.equal(await frontAutotune.tuningActiveFresh(), false);
  assert.equal(asked.length, 1);
  // Idle period past intervalMs with no reads in between; meanwhile the front starts a tune.
  await new Promise((r) => setTimeout(r, 50));
  frontRunning = true;
  assert.equal(asked.length, 1, 'no background timer polled while idle');
  // The very first read after idle must return true (never stale false).
  assert.equal(await frontAutotune.tuningActiveFresh(), true);
  assert.equal(asked.length, 2);
  // Inside the fresh window, another read uses the fresh cache without asking again.
  assert.equal(await frontAutotune.tuningActiveFresh(), true);
  assert.equal(asked.length, 2);

  // End-to-end through createModelManager, createCodeEngineBridge (paused), and createFolderSync (busy).
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'qa-autotune-stale-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const ini = path.join(dir, 'models.ini');
  fs.writeFileSync(ini, 'version = 1\n[qa-synthetic]\nmodel = /models/qa-synthetic.gguf\n');
  frontRunning = false;
  await new Promise((r) => setTimeout(r, 50));
  assert.equal(await frontAutotune.tuningActiveFresh(), false);

  const manager = createModelManager({
    kind: 'llamacpp', baseUrl: 'http://synthetic', presetPath: ini,
    fetchJson: async () => ({ ok: true, body: { data: [] } }),
    calibrationStatePath: path.join(dir, 'cal.json'), frontAutotune,
  });
  const { createCodeEngineBridge } = require('./rust-code-executor.cjs');
  const { createFolderSync } = require('./model-folder-sync.cjs');
  let sent = null;
  const handle = createCodeEngineBridge({
    secret: '0'.repeat(32),
    json: (_res, status, body) => { sent = { status, body }; },
    readJson: async () => ({ user: 'qa-user', projectId: 'qa-project' }),
    asUser: async (_user, fn) => fn(),
    getProject: () => ({ id: 'qa-project' }),
    engine: () => ({ baseUrl: 'http://qa-engine.invalid:8080/v1', apiKey: null, model: 'qa', contextTokens: 4096 }),
    machine: () => false,
    paused: () => manager.tuningActiveFresh(),
    context: () => '',
  });
  // Idle past intervalMs, front starts a tune with no reads in between.
  await new Promise((r) => setTimeout(r, 50));
  frontRunning = true;
  await handle({ url: '/internal/code/engine', method: 'POST', socket: { remoteAddress: '127.0.0.1' }, headers: { 'x-noevia-store-token': '0'.repeat(32) } }, {});
  assert.equal(sent.status, 200);
  assert.equal(sent.body.paused, true, 'first paused() read after idle must observe running tune');

  // Same for folderSync busy() after idle.
  frontRunning = false;
  await new Promise((r) => setTimeout(r, 50));
  assert.equal(await manager.tuningActiveFresh(), false);
  await new Promise((r) => setTimeout(r, 50));
  frontRunning = true;
  let scanned = false;
  const folderSync = createFolderSync({
    busy: () => manager.tuningActiveFresh(),
    listUnregistered: async () => { scanned = true; return ['qa-model']; },
    register: async () => {},
    reloadPresets: async () => ({ ok: true }),
  });
  const res = await folderSync.run();
  assert.equal(res.deferred, true, 'first folderSync busy() check after idle must defer');
  assert.equal(scanned, false);
});

test('#3123: stale fresh read respects the short deadline and coalesces concurrent callers', async () => {
  let release;
  let calls = 0;
  const client = {
    autotune() {
      calls += 1;
      return new Promise((resolve) => { release = resolve; });
    },
  };
  const facade = createFrontAutotune({ client, intervalMs: 20, freshTimeoutMs: 40 });
  facade.start();
  const startedAt = Date.now();
  const [a, b] = await Promise.all([facade.tuningActiveFresh(), facade.tuningActiveFresh()]);
  const elapsed = Date.now() - startedAt;
  assert.equal(a, false);
  assert.equal(b, false);
  assert.equal(calls, 1, 'concurrent stale reads share one in-flight poll');
  assert.ok(elapsed < 400, `bounded by freshTimeoutMs, took ${elapsed}ms`);
  // Once the slow poll answers, subsequent reads see the updated state.
  release({ status: 200, body: { running: true } });
  await new Promise((r) => setImmediate(r));
  assert.equal(facade.tuningActive(), true);
});
