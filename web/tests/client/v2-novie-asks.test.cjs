'use strict';
// A question of Novie's is seen from every page (data/novie-asks.ts, data/novie-mood.ts, components/WaitingLine.tsx): that she asks and never what, nothing while she is locked, gone when its
// time is over, and one press leads to her talk. The whole app in jsdom, made-up servers, no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const iso = (ms) => new Date(Date.now() + ms).toISOString();
const SECRET = 'made-up-command-that-belongs-on-the-card';
const card = (ms = 240_000) => ({ run: 'r_1', request: 'q_1', generation: 1, command: SECRET, reason: SECRET, choices: ['once', 'deny'], expires: iso(ms) });
const HERS = { agents: true, novieTab: true };

/** `door.status`: what her door says, read anew each time. */
async function app({ flags = HERS, phone = true, hash = '#/diary', door, code = [], runs = () => ({ runs: [] }), role = 'admin', ms = {} }, fn) {
  const handler = (p) => {
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p === '/api/features') return { flags, features: [] };
    if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
    if (p.startsWith('/api/agents/runs')) return runs();
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/channels') return { channels: [] };
    if (p.startsWith('/api/code/active')) return { tasks: code, total: code.length };
    if (p === '/api/novie-tab/status') { door.asked = (door.asked ?? 0) + 1; return typeof door.status === 'function' ? door.status() : door.status; }
    if (p.startsWith('/api/novie-tab/history')) return { messages: [{ message: 'm1', at: iso(-60_000), who: 'novie', text: 'Hi there.', cut: false, pictures: 0 }], older: null };
    return undefined;
  };
  await withDom(server, { role, hash, handler }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { ASKS_MS } = await d.ssr('/src/v2/data/novie-asks.ts'), was = { ...ASKS_MS }; Object.assign(ASKS_MS, ms);
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name], E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
    await d.settle(500);
    const goTo = async (to) => { await d.act(async () => { d.w.location.hash = to; }); await d.settle(300); };
    /** He looks at the app again. */
    const look = async () => { await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); }); await d.settle(250); };
    try { await fn({ ...d, goTo, look }); } finally { Object.assign(ASKS_MS, was); (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); (await d.ssr('/src/v2/data/novie-mood.ts')).tellHer(null); }
  });
}
const open = (approval = null, more = {}) => ({ unlocked: true, until: iso(3_600_000), novie: 'awake', wakes: null, runs: [], approval, ...more });
const line = (d) => d.q('main [data-waiting-line]');
const waits = (id) => ({ id, projectId: 'p1', projectName: 'Kitchen', title: `Task ${id}`, status: 'waiting_approval', stage: null, updatedAt: Date.now() - 1000, approvalAction: 'execute_command' });

test('on the Diary, Chat, Code, Projects, Settings and the list of what waits: she asks, never what; one press leads to her question', async () => {
  for (const phone of [true, false]) for (const hash of ['#/diary', '#/chat', '#/code', '#/projects', '#/make', '#/settings', '#/waiting', '#/agents/tasks']) {
    await app({ phone, hash, door: { status: open(card()) }, flags: { ...HERS, codeHarness: true } }, async (d) => {
      const at = `${hash} ${phone ? 'phone' : 'wide'}`, says = await d.waitFor(() => line(d), { what: `the line on ${at}` });
      assert.deepEqual([says.textContent, says.getAttribute('href'), says.dataset.waitingLine], ['Novie asks you something', '#/agents', 'hers'], at);
      assert.ok(!d.w.document.documentElement.outerHTML.includes(SECRET), `${at}: nothing of the question`);
      assert.ok(!JSON.stringify({ ...d.w.localStorage, ...d.w.sessionStorage }).includes(SECRET));
      if (hash !== '#/chat') return;
      await d.click(says); await d.settle(500);
      assert.equal(d.w.location.hash, '#/agents');
      await d.waitFor(() => d.q('[data-novie-ask]'), { what: 'her question' });
      assert.equal(line(d), null, 'on her talk the question itself stands there');
    });
  }
});

test('locked, no answer, another account: nothing is said, and nobody else\'s door is asked', async () => {
  for (const status of [{ unlocked: false }, { unlocked: false, approval: card() }, open(null), () => new Response('{}', { status: 502 }), { unlocked: true, approval: { expires: 'soon' } }, open(card(-1000))]) {
    await app({ door: { status } }, async (d) => assert.equal(line(d), null, JSON.stringify(status)));
  }
  const door = { status: open(card()) };
  await app({ door, flags: { agents: true } }, async (d) => { assert.equal(line(d), null); assert.equal(door.asked ?? 0, 0, 'without her nothing is asked'); });
});

test('answered elsewhere it goes with the next look; when nobody answers it goes with its time; no answer takes nothing back', async () => {
  const door = { status: open(card()) };
  await app({ door }, async (d) => {
    assert.ok(line(d));
    door.status = () => new Response('{}', { status: 502 }); await d.look();
    assert.ok(line(d), 'her door is out of reach for a moment: the question still waits');
    door.status = open(null); await d.look();
    assert.equal(line(d), null);
    door.status = open(card(1500)); await d.look();
    assert.ok(line(d), 'a new one');
    door.status = () => new Response('{}', { status: 502 });
    await d.settle(1800);
    assert.equal(line(d), null, 'its time is over');
  });
});

test('her page was open: he goes to another page, and what her talk knows is said there', async () => {
  const door = { status: open(null) };
  await app({ door, hash: '#/agents' }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her talk' });
    await d.goTo('#/diary');
    assert.equal(line(d), null);
    door.status = open(card()); await d.look();
    await d.waitFor(() => line(d), { what: 'the line' });
    assert.equal(line(d).textContent, 'Novie asks you something');
    assert.ok(d.q('[data-novie-asks]'), 'and her sign in the bar has its dot');
    assert.match(d.q('[data-phone-tab="agent"]').textContent, /asks you something/);
    door.status = { unlocked: false }; await d.look();
    await d.waitFor(() => !line(d), { what: 'locked again: nothing is said' });
  });
});

test('something waits in Code as well: hers first, the others beside it, and alone again once she is answered', async () => {
  const door = { status: open(card()) };
  await app({ door, code: [waits('t1'), waits('t2')], flags: { ...HERS, codeHarness: true } }, async (d) => {
    await d.waitFor(() => /2 more/.test(line(d)?.textContent ?? ''), { what: 'both' });
    assert.deepEqual([line(d).textContent, line(d).dataset.short, line(d).getAttribute('href')], ['Novie asks you something · 2 more things wait for you', '3', '#/agents']);
    await d.goTo('#/waiting');
    assert.equal(line(d).textContent, 'Novie asks you something', 'the list has the others itself');
    door.status = open(null); await d.look();
    assert.equal(line(d), null);
    await d.goTo('#/chat');
    assert.deepEqual([line(d).textContent, line(d).getAttribute('href')], ['2 things wait for you', '#/waiting']);
  });
});

test('Settings on a computer is a dialog over the line: it has one of its own, for her alone', async () => {
  await app({ phone: false, hash: '#/settings', door: { status: open(card()) }, code: [waits('t1')], flags: { ...HERS, codeHarness: true } }, async (d) => {
    const own = await d.waitFor(() => d.w.document.querySelector('[data-settings-modal] [data-waiting-line]'), { what: 'the line in the dialog' });
    assert.equal(own.textContent, 'Novie asks you something');
    await d.click(own); await d.settle(400);
    assert.equal(d.w.location.hash, '#/agents');
    assert.equal(d.w.document.querySelector('[data-settings-modal]'), null, 'and the dialog is gone');
  });
});

test('no answer is asked again soon; only a clear "locked" waits long', async () => {
  const quick = { open: 60, shut: 60_000 }, asked = async (status) => { const door = { status }; let n = 0; await app({ door, ms: quick }, async (d) => { const from = door.asked; await d.settle(500); n = door.asked - from; }); return n; };
  for (const none of [() => new Response('{}', { status: 502 }), () => Promise.reject(new TypeError('offline')), () => new Response('not json')]) assert.ok(await asked(none) >= 2, String(none));
  assert.equal(await asked({ unlocked: false }), 0);
  // Her question comes while her door was out of reach for a moment: it is seen with the next look, not two minutes later.
  const door = { status: () => new Response('{}', { status: 502 }) };
  await app({ door, ms: quick }, async (d) => { assert.equal(line(d), null); door.status = open(card()); await d.waitFor(() => line(d), { timeout: 2000, what: 'the line' }); });
});

test('an asking that hangs is given up, the next ones go on, and what it says too late counts no more', async () => {
  let answer; const door = { status: () => new Promise((r) => { answer = r; }) };
  await app({ door, ms: { open: 60, patience: 120 } }, async (d) => {
    const first = answer; door.status = open(null); await d.settle(400);
    assert.ok(door.asked >= 2, `${door.asked} askings`);
    await d.act(async () => { first(open(card())); }); await d.settle(40);
    assert.equal(line(d), null, 'the late answer is not the newest');
    door.status = open(card()); await d.waitFor(() => line(d), { timeout: 2000, what: 'the line' });
  });
});

test('the device slept over the end of her time: the line is gone as soon as the page is back, without an answer and whoever speaks for her', async () => {
  const real = Date.now, gone = () => new Response('{}', { status: 502 });
  for (const hash of ['#/diary', '#/agents']) for (const event of ['visibilitychange', 'focus', 'pageshow', 'online']) {
    const door = { status: open(hash === '#/diary' ? card() : null) };
    await app({ door, hash }, async (d) => {
      if (hash === '#/agents') { await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her talk' }); await d.goTo('#/diary'); door.status = open(card()); await d.look(); }
      await d.waitFor(() => line(d), { what: 'the line' });
      const wake = () => d.act(async () => { (event === 'visibilitychange' ? d.w.document : d.w).dispatchEvent(new d.w.Event(event)); });
      door.status = gone; await wake(); assert.ok(line(d), 'her time is not over');
      Date.now = () => real() + 10 * 60_000;
      try { await wake(); await d.settle(20); assert.equal(line(d), null, `${hash} ${event}`); } finally { Date.now = real; }
    });
  }
});

test('until when: this device\'s clock may be wrong, and never more than five minutes', async () => {
  await withDom(server, {}, async (d) => {
    const { asksUntil } = await d.ssr('/src/v2/data/novie-asks.ts'), now = Date.parse('2026-12-29T12:00:00Z');
    const at = (s) => new Date(now + s * 1000).toUTCString(), said = (s) => ({ unlocked: true, approval: { expires: new Date(now + s * 1000).toISOString() } });
    assert.equal(asksUntil(said(120), at(0), now), now + 120_000);
    assert.equal(asksUntil(said(720), at(600), now), now + 120_000, 'the server is ten minutes ahead');
    assert.equal(asksUntil(said(720), null, now), now + 300_000);
    assert.equal(asksUntil(said(60), at(600), now), 0);
    for (const none of [null, {}, { unlocked: 'yes', approval: { expires: new Date(now + 9e4).toISOString() } }, { unlocked: true, approval: {} }]) assert.equal(asksUntil(none, null, now), 0);
  });
});

/** Fingers and the mouse, as the page hears them. */
const hands = (d) => { const send = (type, more) => d.act(async () => { const e = new d.w.Event(type, { bubbles: true }); Object.assign(e, more); d.w.document.body.dispatchEvent(e); }); return { finger: (n) => send(n ? 'touchstart' : 'touchend', { touches: Array(n).fill({}) }), mouse: (type) => send(type, { pointerType: 'mouse' }), scrolls: () => send('pointercancel', { pointerType: 'touch' }) }; };

test('it doesn\'t come under a press: not while a finger is down, nor right after; with another page it comes at once', async () => {
  const door = { status: open(null) };
  await app({ door }, async (d) => {
    // Longer than in the app: a slow machine must not be over it before the test has looked.
    const { CALM_MS } = await d.ssr('/src/v2/lib/calm-hands.ts'), was = { ...CALM_MS }; CALM_MS.after = 1200;
    const h = hands(d); await h.finger(1); door.status = open(card()); await d.look(); assert.equal(!!line(d), false, 'a finger is down');
    await h.scrolls(); await d.settle(20); assert.equal(!!line(d), false, 'he scrolls with it: it is still down');
    await h.finger(0); await d.settle(350); assert.equal(!!line(d), false, 'just let go'); await d.waitFor(() => line(d), { timeout: 4000, what: 'the line, once nobody presses any more' }); Object.assign(CALM_MS, was);
    await h.finger(1); await d.settle(20); assert.ok(line(d), 'a press takes nothing away'); await h.finger(0);
    door.status = open(null); await d.look(); assert.equal(!!line(d), false, 'it goes at once');
    await h.mouse('pointerdown'); door.status = open(card()); await d.look(); assert.equal(!!line(d), false, 'the mouse, too'); await d.goTo('#/projects'); assert.ok(line(d), 'another page: it is there from the beginning');
  });
});

/** One line by itself, with times of its own. `fn` gets the hands, and what the line says. */
const alone = (ms, fn) => withDom(server, {}, async (d) => {
  const { useComesCalmly, CALM_MS } = await d.ssr('/src/v2/lib/calm-hands.ts'), was = { ...CALM_MS }, E = d.React.createElement, Line = ({ there, place }) => E('p', null, useComesCalmly(there, place) ? 'here' : 'not');
  Object.assign(CALM_MS, ms);
  try { await fn(d, { h: hands(d), says: () => d.q('p').textContent, draw: (there, place = 'a') => d.mount(E(Line, { there, place })) }); } finally { Object.assign(CALM_MS, was); }
});

test('a finger whose going nobody told holds it back for a while only, and that is so for the line of the others, too', async () => {
  await alone({ after: 60, most: 200, soon: 20, more: 200 }, async (d, { h, says, draw }) => {
    await draw(false); await h.finger(1); await draw(true); assert.equal(says(), 'not'); await d.settle(60); assert.equal(says(), 'not'); await d.waitFor(() => says() === 'here', { timeout: 4000, what: 'the line, with the finger still down' });
  });
  const fs = require('node:fs'), path = require('node:path'), src = fs.readFileSync(path.join(__dirname, '../../src/v2/components/WaitingLine.tsx'), 'utf8');
  assert.match(src, /useComesCalmly\(hers \|\| says !== null, hash\)/);
});

test('somebody who goes on tapping sees it all the same, and never in the very moment of a press', async () => {
  await alone({ after: 2000, most: 700, soon: 40, more: 60_000 }, async (d, { h, says, draw }) => {
    await draw(false); await h.finger(1); await draw(true); const from = Date.now(); let taps = 0;
    while (says() === 'not' && Date.now() - from < 8000) {
      await d.settle(30); assert.equal(says(), 'not', `tap ${taps}: a finger is down`); await h.finger(0); await d.settle(150); taps += 1;
      if (says() === 'not') { await h.finger(1); assert.equal(says(), 'not', `tap ${taps}: it came with the press`); }
    }
    assert.equal(says(), 'here'); assert.ok(taps > 1 && Date.now() - from >= 650, `${taps} taps, ${Date.now() - from} ms`);
  });
});

test('the longest wait ends while a finger is down: it comes when that is up, soon after, and not before', async () => {
  await alone({ after: 60_000, most: 150, soon: 600, more: 60_000 }, async (d, { h, says, draw }) => {
    await draw(false); await h.finger(1); await draw(true); await d.settle(600); assert.equal(says(), 'not', 'the press is not over');
    await h.finger(0); assert.equal(says(), 'not', 'its click is still to come'); await d.waitFor(() => says() === 'here', { timeout: 4000, what: 'the line, soon after the finger is up' });
  });
});

test('the time of day has no say in it: a clock that is set brings no line under a finger', async () => {
  await alone({ after: 60, most: 60_000, soon: 20, more: 60_000 }, async (d, { h, says, draw }) => {
    const real = Date.now;
    await draw(false); await h.finger(1); await draw(true); await d.settle(80);
    try { Date.now = () => real() + 3_600_000; await d.settle(150); assert.equal(says(), 'not', 'set forward'); await h.finger(0); Date.now = () => real() - 3_600_000; await d.waitFor(() => says() === 'here', { timeout: 3000, what: 'the line, with the clock set back' }); } finally { Date.now = real; }
  });
});

test('beside hers: how much else there is, at least; with very large letters only a screen reader hears that', async () => {
  const door = { status: open(card()) };
  await app({ door, code: [waits('a'), waits('b')], flags: { ...HERS, codeHarness: true } }, async (d) => {
    await d.waitFor(() => line(d)?.dataset.short === '3', { what: 'all three' }); assert.equal(line(d).textContent, 'Novie asks you something · 2 more things wait for you'); assert.equal(line(d).querySelector('.waiting-rest').textContent, ' · 2 more things wait for you');
  });
  await app({ door, code: [waits('a')], runs: () => new Response('{}', { status: 502 }), flags: { ...HERS, codeHarness: true } }, async (d) => {
    await d.waitFor(() => line(d)?.dataset.short === '2+', { what: 'one more at least' }); assert.match(line(d).textContent, /^Novie asks you something · At least 1 thing/);
  });
  const css = require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/components/waiting.css'), 'utf8');
  assert.match(css, /@media \(max-width: 18rem\) \{[^}]*\}\s*(?:\/\*[^*]*\*\/\s*)?\.waiting-rest \{[^}]*clip-path/);
});
