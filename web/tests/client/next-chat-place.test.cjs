'use strict';
// Contract checks for /next Chat with a model (next/chat-place):
// Living Saturn & real active tool scene mapping (never leaking Diary), ContextMeter 70% threshold,
// and clean CSS rules under html[data-front="next"].
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

test('chatToolScene maps real active tool calls to dot scenes and never leaks Diary', async () => {
  const { chatToolScene } = await server.ssrLoadModule('/src/v2/next/rooms/ChatSky.tsx');
  assert.equal(chatToolScene(undefined, false, false), null);
  assert.equal(chatToolScene(undefined, true, false), 'write');
  assert.equal(chatToolScene(undefined, true, true), 'weigh');
  assert.equal(chatToolScene([{ name: 'web_search', status: 'running' }], true, false), 'look');
  assert.equal(chatToolScene([{ name: 'file_read', status: 'running' }], true, false), 'read');
  assert.equal(chatToolScene([{ name: 'bash_exec', status: 'running' }], true, false), 'code');
  assert.equal(chatToolScene([{ name: 'plan_steps', status: 'running' }], true, false), 'weigh');
  assert.equal(chatToolScene([{ name: 'web_search', status: 'done' }], true, false), 'write');
  // Never leak Diary activity via the dot scene.
  assert.equal(chatToolScene([{ name: 'diary_read', status: 'running' }], true, false), 'write');
  assert.equal(chatToolScene([{ name: 'diary_search', status: 'running' }], true, false), 'write');
});

test('ContextMeter hides below 70% in /next chat when not compactable, shows from 70% on, and leaves classic unchanged', async () => {
  const makeState = (percent, compactable = false) => ({
    show: true,
    compactable,
    busy: false,
    status: '',
    failed: false,
    compact: async () => false,
    view: {
      level: percent >= 90 ? 'full' : percent >= 75 ? 'warn' : 'ok',
      percent,
      used: percent * 100,
      meter: { limit: 10000, reserve: 1000, safety: 500, threshold: 7500, parts: [], compactedAt: null, covered: 0 },
    },
  });
  await withDom(server, { role: 'admin', hash: '#/chat/c1' }, async (d) => {
    const { ContextMeter } = await d.ssr('/src/v2/components/ContextMeter.tsx');
    await d.mount(d.React.createElement(ContextMeter, { state: makeState(38), nextChat: true }));
    assert.equal(d.q('[data-context-meter]'), null, 'hidden at 38% in /next');

    await d.mount(d.React.createElement(ContextMeter, { state: makeState(70), nextChat: true }));
    assert.ok(d.q('[data-context-meter][data-next-memory]'), 'shown at 70% in /next');

    await d.mount(d.React.createElement(ContextMeter, { state: makeState(38), nextChat: false }));
    assert.ok(d.q('[data-context-meter]'), 'classic keeps 38% visible');
  });
});

test('model-chat.css stays scoped to /next and clean of forbidden literals or approval overrides', () => {
  const css = read('src/v2/next/rooms/model-chat.css');
  const noComments = css.replace(/\/\*[\s\S]*?\*\//g, '');
  assert.doesNotMatch(noComments, /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\boklch\(|!important|backdrop-filter|z-index|position:\s*fixed|transition:\s*all|100vh/);
  assert.doesNotMatch(noComments, /\.nv-approval|data-approval="open"/);
  assert.match(noComments, /html\[data-front="next"\]/);
});

test('planet mode keeps two waiting yellow lights apart when words push both to the margin', async () => {
  const { arrange, EDGE } = await server.ssrLoadModule('/src/v2/lib/dots/lights.ts');
  const makeLight = (id, place) => ({
    id, place, state: 'needs', crew: [place + 1], merged: true, loud: false, aside: false, behind: false, slot: -1, spot: [0, 0], hidden: false,
  });
  const list = [makeLight('t1', 0), makeLight('t2', 1)];
  const fakeWords = { beside: () => 6 }; // simulates narrow 320-de column pushing both to left edge x=6
  arrange(list, { stage: { x: 0, y: 54, w: 320, h: 200 }, W: 320, H: 700, R: 80, cx: 160, cy: 154, cover: 300, sky: 0, words: fakeWords, planet: true });
  const dist = Math.hypot(list[0].spot[0] - list[1].spot[0], list[0].spot[1] - list[1].spot[1]);
  assert.ok(dist >= EDGE - 1, `expected waiting lights >= ${EDGE}px apart on planet, got ${dist}px (${JSON.stringify(list.map((k) => k.spot))})`);
});
