'use strict';
// What her door can tell now, in her menu and at the head of her page: earlier days, what she is doing, "Stop everything". With a door that can't, none of it
// is there. A made-up server; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const soon = () => new Date(Date.now() + 300000).toISOString();
const SUMMARY = { needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
const refuse = (code, status) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });
/** Noon, `n` days ago, on this computer's clock. */
const noon = (n) => { const d = new Date(); return new Date(d.getFullYear(), d.getMonth(), d.getDate() - n, 12); };
const name = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
const said = (id, who, text, at) => ({ message: id, at: at.toISOString(), who, text, cut: false, pictures: 0, files: [], shown: [] });
const DAYS = [{ day: name(noon(0)), messages: 2, before: null }, { day: name(noon(1)), messages: 2, before: 'm_y' }, ...Array.from({ length: 11 }, (_, i) => ({ day: name(noon(i + 2)), messages: 1, before: `m_${i}` }))];
const card = () => ({ run: 'r1', request: 'a1', generation: 1, command: 'ls', reason: '', choices: ['once', 'deny'], expires: soon() });

/** The whole app. `she`: her door's status; `waiting` is what only the newer door has. */
async function app({ phone = false, she = {}, days = { days: DAYS, more: false }, left = [], agents = true, paused = false, tasks = 2 } = {}, fn) {
  const w = { she: { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null, waiting: [], doing: null, ...she }, days, left, posts: [], tasks };
  const handler = (p, method) => {
    if (method === 'POST') w.posts.push(p);
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p === '/api/features') return { flags: { agents, novieTab: true }, features: [] };
    if (p.startsWith('/api/agents/summary')) return agents ? SUMMARY : undefined;
    if (p.startsWith('/api/agents/runs')) return { runs: [] };
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p === '/api/agents/settings') return { paused, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/agents/stop') return w.tasks === null ? new Response('{}', { status: 502 }) : { paused: true, cancelled: w.tasks };
    if (p === '/api/channels') return { channels: [] };
    if (p.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    if (p === '/api/novie-tab/status') return w.she.unlocked ? w.she : { unlocked: false };
    if (p.startsWith('/api/novie-tab/days')) return typeof w.days === 'function' ? w.days() : w.days;
    if (p === '/api/novie-tab/stop_all') return typeof w.left === 'string' ? refuse(w.left, 503) : { runs: 1, left: w.left.map((where) => ({ where })) };
    if (p.startsWith('/api/novie-tab/history')) {
      const before = new URL(p, 'http://h').searchParams.get('before');
      if (before === 'm_y') return { messages: [said('a', 'novie', 'The day before.', noon(2)), said('b', 'him', 'Asked yesterday', noon(1)), said('c', 'novie', 'Answered yesterday.', noon(1))], older: 'm_old' };
      if (before) return { messages: [said(`o${before}`, 'him', `Of ${before}`, noon(3))], older: null };
      return { messages: [said('t1', 'him', 'Asked today', noon(0)), said('t2', 'novie', 'Answered today.', noon(0))], older: null };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents', handler }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { clearChatStreams } = await d.ssr('/src/v2/data/streaming-state.ts');
    clearChatStreams();
    const load = async (file, what) => (await d.ssr(`/src/v2/${file}`))[what];
    const E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    try {
      await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
      await d.waitFor(() => d.q('[data-novie-tab]')?.dataset.novieTab === (w.she.unlocked ? 'open' : 'locked'), { what: 'her page' });
      await d.settle(200);
      const tab = (await d.ssr('/src/v2/data/novie-tab.ts')).novieTabOf('u1');
      await fn(d, w, tab);
    } finally { clearChatStreams(); }
  });
}
const listed = (d) => d.qa('[data-novie-day]').map((b) => b.dataset.novieDay);

test('earlier days: a list by day, one press opens the day from its beginning, and there are ways on and back', async () => {
  await app({}, async (d) => {
    await d.waitFor(() => d.q('[data-novie-days]'), { what: 'the days' });
    assert.deepEqual(listed(d), DAYS.slice(1, 8).map((x) => x.day), 'the newest one is the talk itself');
    assert.equal(d.q('[data-novie-day]').textContent, 'Yesterday');
    await d.click(d.byText('[data-novie-days] button', 'Show more days'));
    assert.equal(listed(d).length, 12);
    assert.ok(!d.byText('[data-novie-days] button', 'Show more days'));
    await d.click(d.q('[data-novie-day]'));
    await d.waitFor(() => d.q('[data-novie-past]'), { what: 'yesterday' });
    assert.equal(d.q('[data-novie-past] h2').textContent, 'Yesterday');
    assert.match(d.q('.nt-scroll').textContent, /Asked yesterday.*Answered yesterday\./);
    assert.doesNotMatch(d.q('.nt').textContent, /Answered today/);
    const begins = d.q('[data-novie-begins]');
    assert.match(begins.nextElementSibling.textContent + begins.nextElementSibling.nextElementSibling.textContent, /Yesterday.*Asked yesterday/, 'the page starts where that day does');
    assert.equal(d.q('[data-novie-day][aria-current]').textContent, 'Yesterday');
    assert.equal(d.byText('.side button', 'Our talk').getAttribute('aria-current'), null);
    await d.click(d.q('[data-novie-next-day]'));
    await d.waitFor(() => /Answered today/.test(d.text()), { what: 'the next day, which is now' });
    assert.equal(d.q('[data-novie-past]'), null);
    // Back by the button, and by "Our talk".
    for (const back of [() => d.q('[data-novie-now]'), () => d.byText('.side button', 'Our talk')]) {
      await d.click(d.q('[data-novie-day]'));
      await d.waitFor(() => d.q('[data-novie-past]'), { what: 'yesterday' });
      await d.click(back());
      assert.equal(d.q('[data-novie-past]'), null);
    }
  });
});

test('on an earlier day: what he writes is said now, and a question of hers is told', async () => {
  await app({ she: { runs: ['r1'], approval: card() } }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-day]'), { what: 'the days' });
    await d.click(d.q('[data-novie-day]'));
    await d.waitFor(() => d.q('[data-novie-past]'), { what: 'yesterday' });
    assert.equal(d.q('[data-novie-ask]'), null);
    assert.match(d.q('[data-novie-now="question"]').textContent, /question for you/);
    await d.click(d.q('[data-novie-now]'));
    assert.ok(d.q('[data-novie-ask]'));
    await d.click(d.q('[data-novie-day]'));
    await d.waitFor(() => d.q('[data-novie-past]'), { what: 'yesterday' });
    await d.setValue(d.q('[data-novie-box]'), 'Now');
    await d.click(d.q('[data-novie-send]'));
    assert.equal(d.q('[data-novie-past]'), null);
  });
});

test('on a phone a day closes the menu', async () => {
  await app({ phone: true }, async (d) => {
    await d.click(d.q('main [data-menu-button]'));
    await d.waitFor(() => d.q('[data-phone-menu] [data-novie-day]'), { what: 'the days in the menu' });
    await d.click(d.q('[data-phone-menu] [data-novie-day]'));
    await d.waitFor(() => d.q('[data-novie-past]') && !d.q('[role="dialog"][data-phone-menu]'), { what: 'the day, without the menu' });
  });
});

test('a door from before all this: no days, no "Stop everything", nothing about what she does', async () => {
  await app({ she: { waiting: undefined, doing: undefined }, days: () => refuse('bad_request', 400) }, async (d) => {
    assert.equal(d.q('[data-novie-days], [data-novie-doing]'), null);
    assert.doesNotMatch(d.text(), /Stop everything|Earlier days/);
    assert.ok(d.byText('[data-agent-stop] button', 'Stop earlier tasks'));
    assert.equal(d.q('.nt-bar small').textContent, 'Awake');
    assert.equal(d.q('[data-novie-note]')?.textContent ?? '', '', 'and it is no fault');
  });
  // The door that is with her has the days, and nothing else of it.
  await app({ she: { waiting: undefined, doing: undefined } }, async (d) => {
    await d.waitFor(() => d.q('[data-novie-days]'), { what: 'the days' });
    assert.doesNotMatch(d.text(), /Stop everything/);
  });
});

test('what she is doing: under her name and in the menu, in her own words or in her door’s, and gone when it is over', async () => {
  const it = (kind, more = {}) => ({ kind, words: null, done: null, of: null, since: null, ...more });
  await app({}, async (d, w, tab) => {
    for (const [doing, want] of [[null, null], [it('own'), 'Doing something of her own'], [it('elsewhere'), 'Busy in another chat'], [it('own', { words: 'Sorting your photos', done: 214, of: 380 }), 'Sorting your photos, 214 of 380'], [it('own', { words: 'Sorting your photos', done: 214 }), 'Sorting your photos'], [it('here'), null], [null, null]]) {
      w.she.doing = doing;
      await d.act(async () => { await tab.open(); });
      assert.equal(d.q('[data-novie-doing]')?.textContent ?? null, want);
      assert.equal(d.q('.nt-bar small').textContent, want ?? 'Awake');
    }
  });
});

test('"Stop everything" says what became of it: nothing runs only when her door says so', async () => {
  const press = async (d) => {
    await d.click(d.byText('[data-agent-stop] button', 'Stop everything'));
    const asked = d.q('[role="alertdialog"]').textContent;
    await d.click(d.byText('[role="alertdialog"] button', 'Stop all'));
    return { asked, line: await d.waitFor(() => d.q('[data-agent-stop] [role="status"]').textContent, { what: 'the line' }) };
  };
  for (const [left, tasks, want] of [
    [[], 2, 'Nothing of hers runs any more. 2 earlier tasks ended.'],
    [['job', 'helper', 'helper'], 1, 'Still going on: a scheduled job and a helper in the background. 1 earlier task ended.'],
    [['unknown'], 0, 'Whether anything else of hers still runs, nobody could say. 0 earlier tasks ended.'],
    [['night', 'moonbase'], 0, 'Still going on: something of her night. Whether anything else of hers still runs, nobody could say. 0 earlier tasks ended.'],
    ['away', 2, 'Novie was not stopped. 2 earlier tasks ended.'],
    [[], null, 'Nothing of hers runs any more. The earlier tasks were not stopped.'],
  ]) {
    await app({ left, tasks }, async (d, w) => {
      const { asked, line } = await press(d);
      assert.match(asked, /in her other chats too\..*starts something by herself\..*Code goes on\./);
      assert.equal(line, want);
      assert.deepEqual(w.posts.filter((p) => /stop/.test(p)).sort(), ['/api/agents/stop', '/api/novie-tab/stop_all']);
    });
  }
  // The earlier tasks are paused: she can still be stopped. Without them nothing is said of them.
  await app({ paused: true }, async (d) => { assert.ok(d.byText('[data-agent-stop] button', 'Resume tasks') && d.byText('[data-agent-stop] button', 'Stop everything')); });
  await app({ agents: false }, async (d, w) => {
    const { asked, line } = await press(d);
    assert.doesNotMatch(asked, /task/);
    assert.equal(line, 'Nothing of hers runs any more.');
    assert.deepEqual(w.posts.filter((p) => /stop/.test(p)), ['/api/novie-tab/stop_all']);
  });
});

test('locked meanwhile, "Stop everything" is still there; freshly locked nobody knows whether her door can', async () => {
  await app({}, async (d, w, tab) => {
    w.she.unlocked = false;
    await d.act(async () => { await tab.open(); });
    assert.ok(d.byText('.nt-stop button', 'Stop everything'));
  });
  await app({ she: { unlocked: false } }, async (d) => { assert.ok(d.byText('.nt-stop button', 'Stop earlier tasks')); });
});
