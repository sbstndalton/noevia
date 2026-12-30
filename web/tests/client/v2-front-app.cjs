'use strict';
// The whole shell of one of the app's two faces, for the tests of the frame (v2-front*.test.cjs). Made-up servers; no network. `getServer`: the test file's own, once it has started.
const { withDom } = require('./v2-dom-harness.cjs');

module.exports = (getServer) => {
  const soon = () => new Date(Date.now() + 300000).toISOString();
  const BOTH = { agents: true, novieTab: true, tryNew: true, nextPage: true, codeHarness: true, workspaceNovieComputer: true };
  const markIt = (w) => { const m = w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); w.document.head.append(m); };

  async function app({ next = true, flags = BOTH, phone = true, hash = '#/agents', open = true, running = 0, waits = {}, place = null, features = null }, fn) {
    const status = open ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], approval: null } : { unlocked: false };
    const handler = (p) => {
      if (p === '/api/workspace') return { projects: [], freeChats: [] };
      if (p === '/api/features') return features?.() ?? { flags, features: [] };
      if (p.startsWith('/api/agents/summary')) return { needsYou: 0, unread: 0, running, since: 1, away: { finished: 0, outputs: 0, needs: 0, lines: [] }, agent: { name: 'x', status: 'idle', last: null } };
      if (p.startsWith('/api/agents/runs')) return { runs: waits.runs ?? [] };
      if (p.startsWith('/api/agents/feed')) return { items: [], next: null };
      if (p === '/api/agents/settings') return { paused: false, fullAuto: false, dailyTokenCap: 0, usedToday: 0, runTokenCap: 0, maxRunSecs: 0 };
      if (p === '/api/channels') return { channels: [] };
      if (p.startsWith('/api/code/active')) return { tasks: waits.code ?? [], total: waits.total ?? waits.code?.length ?? 0 };
      if (p === '/api/novie-tab/status') return status;
      if (place && p === '/app/novies-place/') return new Response('<title>x</title>', { status: 200, headers: { 'x-noevia-workspace': 'novies-place', 'x-noevia-snapshot-state': place } });
      if (place && p.startsWith('/app/novies-place/meta')) return { state: place, caption: 'Morning walk', generatedAt: null, ageSeconds: 7200, snapshot: 's1', parts: 1, covered: 0 };
      if (p.startsWith('/api/novie-tab/history')) return { messages: [{ message: 'm1', at: soon(), who: 'novie', text: 'Hi there.', cut: false, pictures: 0 }], older: null };
      return undefined;
    };
    await withDom(getServer(), { role: 'admin', hash, handler }, async (d) => {
      if (next) markIt(d.w);
      d.w.matchMedia = (q) => ({ matches: (phone && q === '(max-width: 767px)') || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
      const E = d.React.createElement;
      const around = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
      await d.mount(around.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
      await d.settle(500);
      try { await fn(d); } finally { (await d.ssr('/src/v2/data/streaming-state.ts')).clearChatStreams(); }
    });
  }
  return { app, BOTH, markIt, soon };
};
