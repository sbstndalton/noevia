'use strict';
// Her menu's pages in the next front end's frame: each address shows its page, Code has its small page and today's whole, one channel says whose it is, and what stands under her screen and
// her place is there only when there is something. Made-up servers; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const FLAGS = { agents: true, novieTab: true, tryNew: true, nextPage: true, codeHarness: true };
const soon = () => new Date(Date.now() + 300000).toISOString();
async function app({ hash, next = true, phone = true, browser = false }, fn) {
  const asked = [];
  const handler = (p) => {
    asked.push(p);
    if (p === '/api/workspace') return { projects: [], freeChats: [] };
    if (p === '/api/features') return { flags: FLAGS, features: [] };
    if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running: 0, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
    if (p.startsWith('/api/agents/runs')) return { runs: [] };
    if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
    if (p.startsWith('/api/agents/outputs')) return { outputs: [] };
    if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
    if (p === '/api/agents/browser/sessions') return { enabled: browser, sessions: [] };
    if (p === '/api/channels') return { channels: [{ id: 'c1', name: 'ops', personaPrompt: '', createdAt: 1 }] };
    if (p.startsWith('/api/code/active')) return { tasks: [], total: 0 };
    if (p === '/api/novie-tab/status') return { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null };
    if (p.startsWith('/api/novie-tab/history')) return { messages: [], older: null };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash, handler }, async (d) => {
    if (next) { const m = d.w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); d.w.document.head.append(m); }
    d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name], E = d.React.createElement;
    const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
    await d.settle(500);
    try { await fn(d, asked); } finally { (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); }
  });
}
const lit = (d) => d.qa('[data-next-place][aria-current]').map((x) => x.dataset.nextPlace);

test('each address of her menu shows its own page', async () => {
  for (const page of ['search', 'made', 'channels', 'earlier', 'code']) {
    await app({ hash: `#/agents/more/${page}` }, async (d) => {
      await d.waitFor(() => d.q(`main [data-next-page="${page}"]`), { what: page });
      assert.deepEqual(lit(d), ['code', 'made'].includes(page) ? [page] : []);
    });
  }
});

test('Code in the bar leads to the small page, and from there to all of today\'s Code; an address into Code is as ever', async () => {
  for (const phone of [true, false]) await app({ hash: '#/diary', phone }, async (d) => {
    await d.click(d.q('[data-next-place="code"]')); await d.settle(200);
    assert.equal(d.w.location.hash, '#/agents/more/code');
    assert.equal(d.q('[data-next-code-today]').getAttribute('href'), '#/code');
  });
  await app({ hash: '#/code' }, async (d) => {
    await d.waitFor(() => d.q('[data-code-page], .code-note'), { what: 'today\'s Code' });
    assert.equal(d.q('[data-next-page="code"]'), null); assert.deepEqual(lit(d), ['code']);
    await d.click(d.q('[data-next-place="code"]')); await d.settle(200);
    assert.equal(d.w.location.hash, '#/agents/more/code', 'pressed again: where Code begins');
  });
});

test('one channel is today\'s page, with whose it is above it; today\'s app doesn\'t have the line', async () => {
  await app({ hash: '#/agents/channels/ops' }, async (d) => {
    await d.waitFor(() => d.q('[data-next-channel-note]'), { what: 'the line' });
    assert.match(d.q('[data-next-channel-note]').textContent, /The old agents answer here, not Novie\./);
    assert.equal(d.q('[data-next-channel-note] a').getAttribute('href'), '#/agents/more/channels');
  });
  await app({ hash: '#/agents/channels/ops', next: false }, async (d) => { assert.equal(d.q('[data-next-channel-note]'), null); });
  await app({ hash: '#/agents/channels/nope' }, async (d) => {
    await d.waitFor(() => d.q('[data-channel-not-found]'), { what: 'not there' });
    assert.doesNotMatch(d.q('[data-channel-not-found]').textContent, /Everything/);
    await d.click([...d.qa('[data-channel-not-found] button')].at(-1)); await d.settle(100);
    assert.equal(d.w.location.hash, '#/agents/more/channels');
  });
});

test('the old agents\' browser stands under her screen only where there is one, folded, and by its name', async () => {
  for (const enabled of [true, false]) await withDom(server, { role: 'admin', hash: '#/workspace/novie-computer', handler: (p) => (p === '/api/agents/browser/sessions' ? { enabled, sessions: [] } : p.startsWith('/api/agents/summary') ? { runs: [] } : undefined) }, async (d) => {
    const { NextOldBrowser } = await d.ssr('/src/v2/next/menu/screen/index.tsx'), { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx'), E = d.React.createElement;
    await d.mount(E(AgentsAvailabilityProvider, null, E(NextOldBrowser))); await d.settle(300);
    const it = d.q('[data-next-old-browser]');
    assert.equal(!!it, enabled); if (it) { assert.equal(it.open, false); assert.match(it.querySelector('summary').textContent, /old agents/); }
  });
});

test('nothing is said about what she shows while nobody knows, and no card of her screen is made by the page itself', async () => {
  await withDom(server, { role: 'admin', hash: '#/workspace/novies-place', handler: () => undefined }, async (d) => {
    const { NextThings } = await d.ssr('/src/v2/next/menu/place/index.tsx');
    await d.mount(d.React.createElement(NextThings)); assert.equal(d.q('[data-next-things]'), null);
  });
});
