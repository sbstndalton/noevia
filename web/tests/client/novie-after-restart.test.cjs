'use strict';
// Tests for /api/features startup grace (FEATURE_RUNTIME_CONTEXT_UNAVAILABLE) retries:
// unknown then yes; unknown then no; plain no asks nothing more; hidden tab doesn't ask (asks again when visible).
const assert = require('node:assert/strict');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const NOT_KNOWN = [503, { error: 'Feature runtime context is unavailable.', code: 'FEATURE_RUNTIME_CONTEXT_UNAVAILABLE' }];

async function withFakeTimers(fn) {
  const realSet = globalThis.setTimeout;
  const realClear = globalThis.clearTimeout;
  const timers = [];
  globalThis.setTimeout = (cb, ms) => {
    const t = { cb, ms, cleared: false };
    timers.push(t);
    return t;
  };
  globalThis.clearTimeout = (t) => {
    if (t) t.cleared = true;
    const i = timers.indexOf(t);
    if (i >= 0) timers.splice(i, 1);
  };
  const flush = () => new Promise((r) => realSet(r, 10));
  try {
    await fn({
      timers,
      flush,
      runNext: async () => {
        const next = timers.shift();
        assert.ok(next, 'expected a scheduled retry timer');
        next.cb();
        await flush();
      },
    });
  } finally {
    globalThis.setTimeout = realSet;
    globalThis.clearTimeout = realClear;
  }
}

test('novie after restart: unknown then yes shows Novie without reload', async () => {
  let asked = 0;
  const answers = [NOT_KNOWN, NOT_KNOWN, [200, { flags: { novieTab: true } }]];
  const handler = (rel) => {
    if (rel === '/api/features') {
      const [status, body] = answers[Math.min(asked++, answers.length - 1)];
      return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
    }
    return undefined;
  };
  await withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { startFlagReads } = await d.ssr('/src/shared/features/useFeatureFlags.ts');
    const { fetchFeatureFlags } = await d.ssr('/src/shared/features/api.ts');
    const applied = [];
    await withFakeTimers(async (ft) => {
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]));
      await ft.flush();
      assert.equal(asked, 1);
      assert.deepEqual(applied, []);
      assert.equal(ft.timers[0].ms, 2000);

      await ft.runNext();
      assert.equal(asked, 2);
      assert.deepEqual(applied, []);
      assert.equal(ft.timers[0].ms, 5000);

      await ft.runNext();
      assert.equal(asked, 3);
      assert.deepEqual(applied, [[{ novieTab: true }, false]]);
      assert.equal(ft.timers.length, 0);
      stop();
    });
  });
});

test('novie after restart: unknown then no settles as off and asks nothing more', async () => {
  let asked = 0;
  const answers = [NOT_KNOWN, [200, { flags: {} }]];
  const handler = (rel) => {
    if (rel === '/api/features') {
      const [status, body] = answers[Math.min(asked++, answers.length - 1)];
      return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
    }
    return undefined;
  };
  await withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { startFlagReads } = await d.ssr('/src/shared/features/useFeatureFlags.ts');
    const { fetchFeatureFlags } = await d.ssr('/src/shared/features/api.ts');
    const applied = [];
    await withFakeTimers(async (ft) => {
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]));
      await ft.flush();
      assert.equal(ft.timers[0].ms, 2000);
      await ft.runNext();
      assert.equal(asked, 2);
      assert.deepEqual(applied, [[{}, false]]);
      assert.equal(ft.timers.length, 0);
      stop();
    });
  });
});

test('novie after restart: plain no (200 or 403) asks nothing more', async () => {
  for (const ans of [[200, { flags: {} }], [403, { error: 'no' }]]) {
    let asked = 0;
    const handler = (rel) => {
      if (rel === '/api/features') {
        asked += 1;
        return new Response(JSON.stringify(ans[1]), { status: ans[0], headers: { 'content-type': 'application/json' } });
      }
      return undefined;
    };
    await withDom(server, { handler }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { startFlagReads } = await d.ssr('/src/shared/features/useFeatureFlags.ts');
      const { fetchFeatureFlags } = await d.ssr('/src/shared/features/api.ts');
      const applied = [];
      await withFakeTimers(async (ft) => {
        const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]));
        await ft.flush();
        assert.equal(asked, 1);
        assert.deepEqual(applied, [[{}, false]]);
        assert.equal(ft.timers.length, 0);
        // Becoming visible again must not trigger an extra request for a plain "no".
        d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
        await ft.flush();
        assert.equal(asked, 1);
        stop();
      });
    });
  }
});

test('novie after restart: hidden tab does not retry; becoming visible retries; 5 retries stop automatically', async () => {
  let asked = 0;
  let answer = NOT_KNOWN;
  const handler = (rel) => {
    if (rel === '/api/features') {
      asked += 1;
      return new Response(JSON.stringify(answer[1]), { status: answer[0], headers: { 'content-type': 'application/json' } });
    }
    return undefined;
  };
  await withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { startFlagReads } = await d.ssr('/src/shared/features/useFeatureFlags.ts');
    const { fetchFeatureFlags } = await d.ssr('/src/shared/features/api.ts');
    Object.defineProperty(d.w.document, 'visibilityState', { value: 'hidden', configurable: true });
    const applied = [];
    await withFakeTimers(async (ft) => {
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]));
      await ft.flush();
      assert.equal(asked, 1);
      assert.equal(ft.timers.length, 0, 'hidden tab schedules no retry');

      // Tab becomes visible again -> retries immediately.
      Object.defineProperty(d.w.document, 'visibilityState', { value: 'visible', configurable: true });
      d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
      await ft.flush();
      assert.equal(asked, 2);

      // Exhaust remaining retries: 5000, 10000, 20000, 30000, then stops.
      for (const ms of [5000, 10_000, 20_000, 30_000]) {
        assert.equal(ft.timers[0].ms, ms);
        await ft.runNext();
      }
      assert.equal(ft.timers.length, 0, 'stops after 30 s retry');
      assert.deepEqual(applied, [[{}, true]]);

      // Becoming visible again after stopping asks once more and picks up novieTab: true.
      answer = [200, { flags: { novieTab: true } }];
      d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
      await ft.flush();
      assert.deepEqual(applied.at(-1), [{ novieTab: true }, false]);
      assert.equal(ft.timers.length, 0);
      stop();
    });
  });
});
