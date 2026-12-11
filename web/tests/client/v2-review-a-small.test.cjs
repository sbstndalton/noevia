'use strict';
// Review A4 (diaryRequest on a body that is not JSON), A5 (the /device code leaves the address) and A6 (Memory never overwrites a list that
// changed elsewhere). jsdom through Vite SSR; not a real browser.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('A4: a proxy 502 page (HTML) is a DiaryRequestError with its status and the write flag, not a JSON syntax error', async () => {
  const handler = () => new Response('<html><body>502 Bad Gateway</body></html>', { status: 502, headers: { 'content-type': 'text/html' } });
  await withDom(server, { handler }, async (d) => {
    const { diaryRequest, DiaryRequestError } = await d.ssr('/src/shared/diary-workspace.ts');
    const fail = async (...a) => { try { await diaryRequest(...a); } catch (e) { return e; } assert.fail('should fail'); };
    const put = await fail('entries/save', { text: 'x' }, 'PUT');
    assert.ok(put instanceof DiaryRequestError, String(put));
    assert.equal(put.status, 502);
    assert.equal(put.write, true);
    const read = await fail('history');
    assert.ok(read instanceof DiaryRequestError);
    assert.equal(read.status, 502);
    assert.equal(read.write, false);
  });
});

test('A4: an ok answer that is not JSON is also a DiaryRequestError; a JSON error keeps its message and code', async () => {
  let mode = 'html';
  const handler = () => (mode === 'html' ? new Response('<p>hi</p>', { status: 200 }) : json({ error: 'Storage is down.', code: 'diaryUnavailable', retryAfter: 3 }, 503));
  await withDom(server, { handler }, async (d) => {
    const { diaryRequest, DiaryRequestError } = await d.ssr('/src/shared/diary-workspace.ts');
    await assert.rejects(() => diaryRequest('history'), (e) => e instanceof DiaryRequestError && e.status === 200);
    mode = 'json';
    await assert.rejects(() => diaryRequest('entries/x', { a: 1 }), (e) => e.message === 'Storage is down.' && e.code === 'diaryUnavailable' && e.retryAfter === 3 && e.write === true);
  });
});

test('A5: the /device code is returned for memory and taken off the address', async () => {
  await withDom(server, { hash: '' }, async (d) => {
    d.w.history.replaceState(null, '', '/device?code=BCDF-GHJK');
    const { takeDeviceCodeOffAddress } = await d.ssr('/src/v2/lib/device-route.ts');
    const code = takeDeviceCodeOffAddress(d.w, 'BCDF-GHJK');
    assert.equal(code, 'BCDF-GHJK');
    assert.equal(d.w.location.pathname, '/device');
    assert.equal(d.w.location.search, '');
    assert.equal(takeDeviceCodeOffAddress(d.w, ''), '');
  });
});

function memoryWorld() {
  const st = { memories: ['I live in Oslo', 'I prefer metric units'], changed: false };
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel !== '/api/account/memory') return undefined;
    if (method === 'GET') return { memories: st.memories, useProjectMemories: true, updatedAt: 1, maxItems: 4, maxItemChars: 300 };
    st.memories = body.memories;
    return { memories: st.memories, useProjectMemories: true, updatedAt: 2, maxItems: 4, maxItemChars: 300 };
  };
  return { st, handler };
}

test('A6: Memory refuses to overwrite a list that changed elsewhere since it was read, shows the current one and saves nothing', async () => {
  const { st, handler } = memoryWorld();
  await withDom(server, { role: 'member', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const m = await d.ssr('/src/v2/shell/MemoryPane.tsx');
    await d.mount(d.React.createElement(m.MemoryPane)); await d.settle();
    assert.match(d.text(), /I live in Oslo/);
    // Another device adds a line while this page is open.
    st.memories = ['I live in Oslo', 'I prefer metric units', 'I am vegetarian'];
    await d.setValue(d.q('input[placeholder="I prefer metric units"]'), 'I like tea');
    await d.click(d.byText('button', 'Remember this'));
    await d.settle();
    assert.equal(d.requests.filter((r) => r.method === 'PUT').length, 0, 'nothing was sent');
    assert.deepEqual(st.memories, ['I live in Oslo', 'I prefer metric units', 'I am vegetarian']);
    assert.match(d.text(), /changed somewhere else/);
    assert.match(d.text(), /I am vegetarian/, 'the current list is shown');
    // Making the change again now saves it on top of the current list.
    await d.setValue(d.q('input[placeholder="I prefer metric units"]'), 'I like tea');
    await d.click(d.byText('button', 'Remember this'));
    await d.settle();
    assert.deepEqual(st.memories, ['I live in Oslo', 'I prefer metric units', 'I am vegetarian', 'I like tea']);
  });
});
