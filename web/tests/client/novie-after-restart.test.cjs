'use strict';
// Tests for /api/features startup grace (FEATURE_RUNTIME_CONTEXT_UNAVAILABLE): asks sooner (after 2, 7, 17, 37, 67 s),
// keeps asking every 60 s after 67 s elapsed, decides grace expiry by elapsed time (not switch count), and stays quiet while hidden.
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
  let clock = 1_000;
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
      now: () => clock,
      advance: (ms) => { clock += ms; },
      flush,
      runNext: async () => {
        const next = timers.shift();
        assert.ok(next, 'expected a scheduled retry timer');
        clock += next.ms;
        next.cb();
        await flush();
      },
    });
  } finally {
    globalThis.setTimeout = realSet;
    globalThis.clearTimeout = realClear;
  }
}

test('asks sooner: unknown then yes shows Novie without reload (first retry at 2 s, earlier than main 3 s)', async () => {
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
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]), ft.now);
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

test('asks sooner: unknown then no settles as off and asks nothing more', async () => {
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
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]), ft.now);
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

test('asks sooner: plain no (200 or 403) asks nothing more', async () => {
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
        const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]), ft.now);
        await ft.flush();
        assert.equal(asked, 1);
        assert.deepEqual(applied, [[{}, false]]);
        assert.equal(ft.timers.length, 0);
        d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
        await ft.flush();
        assert.equal(asked, 1);
        stop();
      });
    });
  }
});

test('asks sooner: six returns to the tab within 10 s leave everything as it was', async () => {
  let asked = 0;
  const handler = (rel) => {
    if (rel === '/api/features') {
      asked += 1;
      return new Response(JSON.stringify(NOT_KNOWN[1]), { status: NOT_KNOWN[0], headers: { 'content-type': 'application/json' } });
    }
    return undefined;
  };
  await withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { startFlagReads } = await d.ssr('/src/shared/features/useFeatureFlags.ts');
    const { fetchFeatureFlags } = await d.ssr('/src/shared/features/api.ts');
    const applied = [];
    await withFakeTimers(async (ft) => {
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]), ft.now);
      await ft.flush();
      assert.equal(asked, 1);
      for (let i = 0; i < 6; i += 1) {
        Object.defineProperty(d.w.document, 'visibilityState', { value: 'hidden', configurable: true });
        d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
        ft.advance(1_500);
        Object.defineProperty(d.w.document, 'visibilityState', { value: 'visible', configurable: true });
        d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
        await ft.flush();
      }
      // 9 s are over: nothing is turned off, and the next try comes when it would have come anyway, 17 s after the first.
      assert.deepEqual(applied, []);
      assert.equal(asked, 7);
      assert.deepEqual(ft.timers.map((x) => x.ms), [8000]);
      stop();
    });
  });
});

test('asks sooner: hidden tab stays quiet; after 67 s marks failed and keeps asking every 60 s', async () => {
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
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]), ft.now);
      await ft.flush();
      assert.equal(asked, 1);
      await ft.runNext();
      assert.equal(asked, 1, 'a hidden tab asks nothing');
      assert.equal(ft.timers.length, 0);

      Object.defineProperty(d.w.document, 'visibilityState', { value: 'visible', configurable: true });
      d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
      await ft.flush();
      assert.equal(asked, 2);

      while (applied.length === 0) await ft.runNext();
      assert.deepEqual(applied, [[{}, true]]);
      assert.equal(ft.timers.length, 1, 'keeps asking after marking failed');
      assert.equal(ft.timers[0].ms, 60_000);

      answer = [200, { flags: { novieTab: true } }];
      await ft.runNext();
      assert.deepEqual(applied.at(-1), [{ novieTab: true }, false]);
      assert.equal(ft.timers.length, 0);
      stop();
    });
  });
});

test('a server that is down while the tab is hidden: looked at again, the tab asks again', async () => {
  let asked = 0;
  let answer = [502, { error: 'down' }];
  const handler = (rel) => {
    if (rel !== '/api/features') return undefined;
    asked += 1;
    return new Response(JSON.stringify(answer[1]), { status: answer[0], headers: { 'content-type': 'application/json' } });
  };
  await withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { startFlagReads } = await d.ssr('/src/shared/features/useFeatureFlags.ts');
    const { fetchFeatureFlags } = await d.ssr('/src/shared/features/api.ts');
    const applied = [];
    await withFakeTimers(async (ft) => {
      const stop = startFlagReads(fetchFeatureFlags, (flags, failed = false) => applied.push([flags, failed]), ft.now);
      await ft.flush();
      assert.deepEqual(applied, [[{}, true]]);
      Object.defineProperty(d.w.document, 'visibilityState', { value: 'hidden', configurable: true });
      await ft.runNext();
      assert.equal(asked, 1, 'hidden, it asks nothing');
      answer = [200, { flags: { novieTab: true } }];
      Object.defineProperty(d.w.document, 'visibilityState', { value: 'visible', configurable: true });
      d.w.document.dispatchEvent(new d.w.Event('visibilitychange'));
      await ft.flush();
      assert.equal(asked, 2);
      assert.deepEqual(applied.at(-1), [{ novieTab: true }, false]);
      assert.equal(ft.timers.length, 0);
      stop();
    });
  });
});

test('asks sooner: useAskNovieHome flips to on=true, known=true when the 2 s retry answers yes', async () => {
  let asked = 0;
  const handler = (rel) => {
    if (rel === '/api/features') {
      asked += 1;
      const [status, body] = asked === 1 ? NOT_KNOWN : [200, { flags: { novieTab: true } }];
      return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
    }
    return undefined;
  };
  await withDom(server, { handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { useAskNovieHome } = await d.ssr('/src/v2/shell/novie-home.ts');
    const E = d.React.createElement;
    function Probe() {
      const h = useAskNovieHome();
      return E('div', { 'data-probe': `${h.known}:${h.on}:${Boolean(h.failed)}` });
    }
    await d.mount(E(Probe, null));
    await d.waitFor(() => d.q('[data-probe="true:true:false"]'), { what: 'novie home became known+on' });
    assert.equal(asked, 2);
  });
});
