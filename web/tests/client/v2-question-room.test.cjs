'use strict';
// Her question above the message box: what room it gets (src/v2/lib/question-room.ts), and that nothing sent from the box ever answers it (Security, 29 Dec 2026, A to F).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const load = () => server.ssrLoadModule('/src/v2/lib/question-room.ts');

test('the room: half of what he sees; else the box waits; while he writes it never does', async () => {
  const { roomFor } = await load(), h = { free: 620, sees: 700, answers: 90, text: 200, line: 20, box: 60 };
  assert.deepEqual(roomFor(h, false), { room: 'normal', most: 350 }); assert.deepEqual(roomFor(h, true), roomFor(h, false), 'writing changes nothing where there is room');
  const low = { ...h, free: 230, sees: 270 }; assert.deepEqual(roomFor(low, false), { room: 'alone', most: 230 }); assert.deepEqual(roomFor(low, true), { room: 'compact', most: 170 });
  assert.deepEqual(roomFor({ ...low, free: 260 }, true), { room: 'typing', most: 200 }, 'three lines and the answers, with a line of the box');
  assert.equal(roomFor({ ...low, text: 30 }, true).room, 'normal', 'a short one needs less');
  assert.deepEqual(roomFor({ ...low, free: 170 }, false), { room: 'low', most: 170 }, 'not even alone: everything scrolls together'); assert.equal(roomFor({ ...low, free: 174 }, false).room, 'alone');
  for (let free = 80; free < 900; free += 7) for (const text of [20, 90, 4000]) for (const writes of [true, false]) { const r = roomFor({ ...h, free, sees: free + 60, text }, writes); assert.ok(r.most <= free && r.most >= 0); assert.ok(!writes || r.room !== 'alone', 'he never loses the box he writes in'); assert.ok(writes || r.room !== 'compact', 'he can always read it'); }
});

test('what stands below the text: the line that leads on has its room from the beginning, unless all of it is seen at once', async () => {
  const { roomWith } = await load(), h = { free: 620, sees: 700, text: 200, line: 20, box: 60 }, row = { row: 100, leads: 44, says: 30 };
  assert.deepEqual(roomWith(h, row, false), { room: 'normal', most: 350, reads: 250 }, 'all of it at once'); assert.deepEqual(roomWith({ ...h, text: 251 }, row, false), { room: 'normal', most: 350, reads: 176 });
  assert.equal(roomWith({ ...h, free: 200, sees: 240 }, row, false).room, 'low'); assert.equal(roomWith({ ...h, free: 200, sees: 240 }, row, true).room, 'compact');
  for (let free = 80; free < 900; free += 7) for (const text of [20, 90, 4000]) for (const writes of [true, false]) { const r = roomWith({ ...h, free, sees: free + 60, text }, row, writes); if (r.room === 'low' || r.room === 'compact') continue; assert.ok(r.reads + 100 + (r.reads >= text ? 0 : 74) <= r.most, `${free} ${text}`); assert.ok(r.reads >= Math.min(text, 84), 'three lines, or all'); }
});

test('one at a time: the next question comes after a moment without any, also after an answer', async () => {
  await withDom(server, {}, async (d) => {
    const { useOneAtATime, GAP } = await d.ssr('/src/v2/lib/question-room.ts'); GAP.ms = 120;
    const R = d.React, seen = () => d.q('p').textContent; let put;
    await d.mount(R.createElement(() => { const [c, set] = R.useState(null); put = set; return R.createElement('p', null, useOneAtATime(c, (x) => x) ?? 'none'); }));
    const go = (c, ms = 0) => d.act(async () => { put(c); await new Promise((r) => { setTimeout(r, ms); }); });
    await go('a'); assert.equal(seen(), 'a', 'the first one at once'); await go('b'); assert.equal(seen(), 'none'); await go('b', 160); assert.equal(seen(), 'b');
    await go(null); await go('c'); assert.equal(seen(), 'none', 'answered, and the next one right behind it'); await go('c', 160); assert.equal(seen(), 'c');
    GAP.ms = 700;
  });
});
