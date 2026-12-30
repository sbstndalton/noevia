'use strict';
// The whole shell of one of the app's two faces, for the tests of the frame (v2-front*.test.cjs). Made-up servers; no network. `getServer`: the test file's own, once it has started.
const { withDom } = require('./v2-dom-harness.cjs');

/** Until nothing changes any more: no question to the server, no address and nothing on the page, five looks long. It goes by what happens and not by the clock, so a slow machine only takes longer. */
const quiet = async (d) => {
  for (let was = '', same = 0, i = 0; i < 200 && same < 4; i += 1) {
    await d.settle(20);
    const now = `${d.requests.length} ${d.w.location.hash} ${d.w.document.body.innerHTML}`;
    same = now === was ? same + 1 : 0; was = now;
  }
};
/** Does something, and waits until the browser has told the page that it is at this address, and the page is drawn. */
const moves = async (d, to, act) => {
  let there = false;
  const told = () => { there ||= d.w.location.hash === to; };
  d.w.addEventListener('hashchange', told);
  try { await d.act(async () => { await act(); }); await d.waitFor(() => there, { interval: 5, what: `the address ${to}, not ${d.w.location.hash}` }); } finally { d.w.removeEventListener('hashchange', told); }
  await d.settle(0);
};
/** The page's clock in the test's hand: what the page plans for a tenth of a second or later comes only when `pass` has let that time go by. The browser's own steps (0 ms) go on by themselves. */
const hold = (w) => {
  const set = w.setTimeout, clear = w.clearTimeout, planned = new Map(); let now = 0, last = 1e9;
  w.setTimeout = (f, ms = 0, ...more) => { if (!(ms >= 100)) return set.call(w, f, ms, ...more); last += 1; planned.set(last, { f, more, at: now + ms }); return last; };
  w.clearTimeout = (id) => { if (!planned.delete(id)) clear.call(w, id); };
  return { pass(ms) {
    const end = now + ms;
    for (;;) {
      const next = [...planned].filter(([, x]) => x.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
      if (!next) break;
      planned.delete(next[0]); now = next[1].at; next[1].f(...next[1].more);
    }
    now = end;
  } };
};

module.exports = (getServer) => {
  const soon = () => new Date(Date.now() + 300000).toISOString();
  const BOTH = { agents: true, novieTab: true, tryNew: true, nextPage: true, codeHarness: true, workspaceNovieComputer: true };
  const markIt = (w) => { const m = w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); w.document.head.append(m); };

  async function app({ next = true, flags = BOTH, phone = true, hash = '#/agents', open = true, running = 0, waits = {}, place = null, features = null, status: givenStatus = null, hidden = false, areas = false }, fn) {
    const status = open ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null } : { unlocked: false };
    const handler = (p) => {
      if (p === '/api/workspace') return { projects: [], freeChats: [] };
      if (p === '/api/features') return features?.() ?? { flags, features: [] };
      if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
      if (p.startsWith('/api/agents/runs')) return { runs: waits.runs ?? [] };
      if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
      if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
      if (p === '/api/channels') return { channels: [] };
      if (areas && p === '/api/spaces') return { spaces: [] };
      if (areas && p === '/api/specialists') return { specialists: [] };
      if (p.startsWith('/api/code/active')) return { tasks: waits.code ?? [], total: waits.total ?? waits.code?.length ?? 0 };
      if (p === '/api/novie-tab/status') return givenStatus ? (typeof givenStatus === 'function' ? givenStatus() : givenStatus) : status;
      if (place && p === '/app/novies-place/') return new Response('<title>x</title>', { status: 200, headers: { 'x-noevia-workspace': 'novies-place', 'x-noevia-snapshot-state': place } });
      if (place && p.startsWith('/app/novies-place/meta')) return { state: place, caption: 'Morning walk', generatedAt: null, ageSeconds: 7200, snapshot: 's1', parts: 1, covered: 0 };
      if (p.startsWith('/api/novie-tab/history')) return { messages: [{ message: 'm1', at: soon(), who: 'novie', text: 'Hi there.', cut: false, pictures: 0 }], older: null };
      return undefined;
    };
    await withDom(getServer(), { role: 'admin', hash, handler }, async (d) => {
      if (hidden) Object.defineProperty(d.w.document, 'visibilityState', { value: 'hidden', configurable: true });
      if (next) markIt(d.w);
      d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
      // The pages the shell fetches when they are first opened, one after the other. Two of them on their way at once can meet in the modules they share, and Vite's loader then hands out one that
      // isn't finished ("Cannot access ... before initialization"); a browser waits for the whole of it.
      for (const file of ['surfaces/NovieChat.tsx', 'next/chat/Beside.tsx', 'next/tasks/NextTasks.tsx', 'next/diary/index.tsx', 'surfaces/Code.tsx', 'next/menu/index.tsx', 'next/menu/place/index.tsx', 'next/menu/screen/index.tsx', 'next/Cover.tsx', 'next/KeepsLights.tsx', 'next/SkyBehind.tsx']) await d.ssr(`/src/v2/${file}`);
      const E = d.React.createElement;
      const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider'), ...(areas ? [await load('data/areas.tsx', 'AreasProvider')] : [])];
      await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
      await quiet(d);
      try { await fn(d); } finally { (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); (await d.ssr('/src/v2/data/novie-mood.ts')).tellHer(null); }
    });
  }
  return { app, BOTH, markIt, soon, quiet, moves, hold };
};
