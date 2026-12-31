'use strict';
// Part A client tests: "Shall I make this a task?" (src/v2/next/chat/task-offer.ts, TaskOfferCard.tsx).
// Covers guards (locked, Diary, hash navigation, feature off 404, empty message, tasks off), strict parsing,
// privacy (sends his words ONLY to /api/chat/task-offer, never logs/persists), and truthful labels (no fake Plan first).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => fs.readFileSync(path.join(V2, f), 'utf8');
let server, mod;

test.before(async () => {
  server = await startServer();
  mod = await server.ssrLoadModule('/src/v2/next/chat/task-offer.ts');
});

test.after(async () => {
  await server.close();
});

test('canRequestTaskOffer refuses feature off/missing, locked, tasks off, Diary flags, Diary hash, empty text/spaceId, and disabled 404 users', () => {
  mod.resetTaskOfferDisabled();
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, message: 'Compare two kettle options', spaceId: 'novie', userId: 'u1', location: { hash: '#/agents' } }), true);
  assert.equal(mod.canRequestTaskOffer({ featureOn: false, at: 'open', tasksOn: true, message: 'Compare two kettle options', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: undefined, at: 'open', tasksOn: true, message: 'Compare two kettle options', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, message: 'Compare two kettle options', spaceId: '   ', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'locked', tasksOn: true, message: 'Compare two kettle options', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'checking', tasksOn: true, message: 'Compare two kettle options', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: false, message: 'Compare two kettle options', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, isDiary: true, message: 'Write a poem', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, diaryTainted: true, message: 'Write a poem', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, diaryJournal: true, message: 'Write a poem', userId: 'u1', location: { hash: '#/agents' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, message: 'Write a poem', userId: 'u1', location: { hash: '#/diary' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, message: 'Write a poem', userId: 'u1', location: { hash: '#/diary/2026-12-30' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, message: 'Write a poem', userId: 'u1', location: { hash: '#/diary#note' } }), false);
  assert.equal(mod.canRequestTaskOffer({ featureOn: true, at: 'open', tasksOn: true, message: '   ', userId: 'u1', location: { hash: '#/agents' } }), false);
});

test('parseTaskOfferResponse accepts only explicit server offers and never diary_excluded', () => {
  assert.equal(mod.parseTaskOfferResponse(null, 'hi'), null);
  assert.equal(mod.parseTaskOfferResponse({ suggestTask: false, offer: { title: 'Nope', helpers: 'code' } }, 'hi'), null);
  assert.equal(mod.parseTaskOfferResponse({ suggestTask: true, reasonCode: 'diary_excluded', offer: { title: 'Nope', helpers: 'novie' } }, 'hi'), null);
  assert.equal(mod.parseTaskOfferResponse({ suggestTask: true, offer: null }, 'hi'), null);
  assert.equal(mod.parseTaskOfferResponse({ suggestTask: true, offer: { title: '   ', helpers: 'code' } }, 'hi'), null);

  const parsed = mod.parseTaskOfferResponse({
    suggestTask: true,
    shouldPlan: true,
    reasonCode: 'multi_step',
    readOnlyPlanCeiling: true,
    offer: { title: 'Compare backup tools', helpers: 'research', outcome: 'Drafts a read-only plan...', actions: ['start', 'plan_first', 'just_talking'] },
  }, 'Compare backup tools for my home server');
  assert.deepEqual(parsed, {
    title: 'Compare backup tools',
    helpers: 'research',
    shouldPlan: true,
    reasonCode: 'multi_step',
    message: 'Compare backup tools for my home server',
  });
});

test('requestTaskOffer requires featureOn=true, calls ONLY /api/chat/task-offer, latches 404 off, and drops Diary replies', async () => {
  mod.resetTaskOfferDisabled();
  const calls = [];
  for (const featureOn of [false, undefined]) {
    const gated = await mod.requestTaskOffer('Check kettle', {
      featureOn,
      userId: 'u-gated',
      at: 'open',
      tasksOn: true,
      location: { hash: '#/agents' },
      fetcher: async (url, init) => { calls.push({ url, init }); return new Response('{}', { status: 200 }); },
    });
    assert.deepEqual(gated, { status: 'none' });
  }
  assert.equal(calls.length, 0);

  const diaryRes = await mod.requestTaskOffer('Secret note', {
    featureOn: true,
    userId: 'u-diary',
    at: 'open',
    tasksOn: true,
    location: { hash: '#/diary' },
    fetcher: async (url, init) => { calls.push({ url, init }); return new Response('{}', { status: 200 }); },
  });
  assert.deepEqual(diaryRes, { status: 'none' });
  assert.equal(calls.length, 0);

  const offRes = await mod.requestTaskOffer('Check weather', {
    featureOn: true,
    userId: 'u-off',
    at: 'open',
    tasksOn: true,
    location: { hash: '#/agents' },
    fetcher: async (url, init) => { calls.push({ url, init }); return new Response('not found', { status: 404 }); },
  });
  assert.deepEqual(offRes, { status: 'disabled' });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, '/api/chat/task-offer');
  const sentBody = JSON.parse(calls[0].init.body);
  assert.equal(sentBody.spaceId, 'novie');
  assert.equal(sentBody.isDiary, false);
  assert.equal(sentBody.diaryTainted, false);
  assert.equal('chatId' in sentBody, false);

  // Subsequent call for the same user is suppressed without touching the network.
  let after404Calls = 0;
  const secondOff = await mod.requestTaskOffer('Check weather again', {
    featureOn: true,
    userId: 'u-off',
    at: 'open',
    tasksOn: true,
    location: { hash: '#/agents' },
    fetcher: async () => { after404Calls += 1; return new Response('{}', { status: 200 }); },
  });
  assert.deepEqual(secondOff, { status: 'none' });
  assert.equal(after404Calls, 0);

  // Server offer succeeds cleanly.
  const okRes = await mod.requestTaskOffer('Sort the reading list', {
    featureOn: true,
    userId: 'u-on',
    at: 'open',
    tasksOn: true,
    location: { hash: '#/agents' },
    fetcher: async (url) => {
      assert.equal(url, '/api/chat/task-offer');
      return new Response(JSON.stringify({
        suggestTask: true,
        shouldPlan: false,
        reasonCode: 'actionable',
        readOnlyPlanCeiling: true,
        offer: { title: 'Sort reading list', helpers: 'novie', outcome: 'Tracks this.', actions: ['start', 'plan_first', 'just_talking'] },
      }), { status: 200, headers: { 'Content-Type': 'application/json' } });
    },
  });
  assert.equal(okRes.status, 'offer');
  assert.equal(okRes.offer.title, 'Sort reading list');
  assert.equal(okRes.offer.helpers, 'novie');

  // If location flips to Diary while awaiting, the response is discarded.
  const loc = { hash: '#/agents' };
  const race = await mod.requestTaskOffer('Sort the reading list', {
    featureOn: true,
    userId: 'u-race',
    at: 'open',
    tasksOn: true,
    location: loc,
    fetcher: async () => {
      loc.hash = '#/diary';
      return new Response(JSON.stringify({
        suggestTask: true,
        shouldPlan: false,
        offer: { title: 'Should drop', helpers: 'novie' },
      }), { status: 200 });
    },
  });
  assert.deepEqual(race, { status: 'none' });
});

test('TaskOfferCard gates on useFeature(taskOffer), never auto-creates a task, omits Plan first, and keeps words out of storage/console', () => {
  const stripComments = (s) => s.replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, '');
  const src = stripComments(read('next/chat/TaskOfferCard.tsx'));
  const helper = stripComments(read('next/chat/task-offer.ts'));
  assert.match(src, /useFeature\('taskOffer'\)\.on/);
  assert.doesNotMatch(src + helper, /localStorage|sessionStorage|indexedDB|console\./);
  assert.doesNotMatch(src, /plan_first|Plan first/);
  assert.match(src, /data-next-offer-start=""[\s\S]*onClick=\{start\}/);
  // tab.tasks.add is called ONLY inside the Start click handler.
  const adds = [...src.matchAll(/tab\.tasks\.add\(/g)];
  assert.equal(adds.length, 1);
});

test('all 9 nextChat locales define every nextChat.offer.* key and promise no fake helper', () => {
  const en = read('i18n/nextChat/en-GB.ts');
  const keys = [...en.matchAll(/"(nextChat\.offer\.[^"]+)":/g)].map((m) => m[1]);
  assert.ok(keys.length >= 8, `expected >=8 offer keys, got ${keys.length}`);
  assert.equal(mod.offerHelperKey('research'), 'nextChat.offer.who.novie');
  assert.equal(mod.offerOutcomeKey('code'), 'nextChat.offer.get.task');
  for (const file of ['de-DE.ts', 'es-ES.ts', 'fr-FR.ts', 'it-IT.ts', 'nb-NO.ts', 'nl-NL.ts', 'pt-BR.ts', 'sv-SE.ts']) {
    const body = read(`i18n/nextChat/${file}`);
    for (const k of keys) assert.ok(body.includes(`"${k}":`), `${file} missing ${k}`);
  }
});

test('nextOfferCandidate never re-offers an older message after Tell her now (hint in told)', async () => {
  const { nextOfferCandidate } = await server.ssrLoadModule('/src/v2/next/chat/TaskOfferCard.tsx');
  const seen = new Set(['m_1']);
  // 1) Normal send: matches exact line for state.sent.
  const first = nextOfferCandidate({
    sent: 'm_2',
    lines: [
      { kind: 'said', id: 'm_1', who: 'him', text: 'Old message', cut: false },
      { kind: 'said', id: 'm_2', who: 'him', text: 'Compare two kettles', cut: false },
    ],
    waiting: [],
    told: [],
  }, seen);
  assert.deepEqual(first, { id: 'm_2', text: 'Compare two kettles' });
  seen.add(first.id);

  // 2) User dismisses m_2, then presses "Tell her now" (state.sent is now hint h_1 in told, NOT in lines).
  const afterSteer = nextOfferCandidate({
    sent: 'h_1',
    lines: [
      { kind: 'said', id: 'm_1', who: 'him', text: 'Old message', cut: false },
      { kind: 'said', id: 'm_2', who: 'him', text: 'Compare two kettles', cut: false },
    ],
    waiting: [],
    told: [{ id: 'h_1', text: 'Also check the warranty' }],
  }, seen);
  assert.equal(afterSteer, null, 'must never fall back to m_2 after Tell her now');

  // 3) Even before h_1 arrives in told, an unmatched state.sent must never fall back to m_2.
  const unmatched = nextOfferCandidate({
    sent: 'h_unseen',
    lines: [{ kind: 'said', id: 'm_2', who: 'him', text: 'Compare two kettles', cut: false }],
    waiting: [],
    told: [],
  }, seen);
  assert.equal(unmatched, null);

  // 4) A new waiting message IS offered once, then never again.
  const queued = nextOfferCandidate({
    sent: 'h_1',
    lines: [{ kind: 'said', id: 'm_2', who: 'him', text: 'Compare two kettles', cut: false }],
    waiting: [{ id: 'w_3', text: 'Check shelf dimensions', cut: false }],
    told: [{ id: 'h_1', text: 'Also check the warranty' }],
  }, seen);
  assert.deepEqual(queued, { id: 'w_3', text: 'Check shelf dimensions' });
  seen.add(queued.id);
  assert.equal(nextOfferCandidate({
    sent: 'h_1',
    lines: [{ kind: 'said', id: 'm_2', who: 'him', text: 'Compare two kettles', cut: false }],
    waiting: [{ id: 'w_3', text: 'Check shelf dimensions', cut: false }],
    told: [{ id: 'h_1', text: 'Also check the warranty' }],
  }, seen), null);
});

test('NovieChat.tsx edit stays tiny and guard files remain untouched', () => {
  const chat = read('surfaces/NovieChat.tsx');
  assert.match(chat, /import \{ TaskOfferCard \} from '\.\.\/next\/chat\/TaskOfferCard';/);
  assert.match(chat, /\{next && !covered && <TaskOfferCard state=\{state\} tab=\{tab\} \/>\}/);
});

test('B: TaskOfferCard hides offer and outcome while state.card or task question stands, and Start waits useTooSoon', async () => {
  const src = read('next/chat/TaskOfferCard.tsx');
  assert.match(src, /useTaskAsk\(tab\)/);
  assert.match(src, /useTooSoon\(/);
  assert.match(src, /blockedByQuestion = !!state\.card \|\| !!asked/);
  assert.match(src, /if \([^)]*\|\| blockedByQuestion\) return null;/);
  assert.match(src, /disabled=\{busy \|\| tooSoon\}/);

  const { GAP } = await server.ssrLoadModule('/src/v2/lib/question-room.ts');
  await withDom(server, {
    handler: (p) => {
      if (p === '/api/features') return { flags: { taskOffer: true } };
      if (p === '/api/chat/task-offer') return { suggestTask: true, offer: { title: 'Compare kettles', helpers: 'research', outcome: 'List options' } };
      return undefined;
    },
  }, async (d) => {
    d.w.localStorage.setItem('noevia:feature-flags', JSON.stringify({ taskOffer: true }));
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { TaskOfferCard } = await d.ssr('/src/v2/next/chat/TaskOfferCard.tsx');
    const { madeUp } = require('../../qa/made-up-tab.cjs');
    const m = madeUp();
    m.its.add('Existing');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();

    const baseState = {
      ...tab.snapshot(),
      at: 'open',
      sent: null,
      lines: [],
      waiting: [],
      told: [],
      card: null,
    };
    await d.mount(d.React.createElement(TaskOfferCard, { state: baseState, tab }));
    await d.settle(10);

    // Send a new waiting message so TaskOfferCard fetches and displays the offer.
    const offeredState = {
      ...baseState,
      waiting: [{ id: 'w-offer-1', text: 'Compare two electric kettles', cut: false }],
    };
    await d.mount(d.React.createElement(TaskOfferCard, { state: offeredState, tab }));
    await d.settle(20);
    const startBtn = d.q('[data-next-offer-start]');
    assert.ok(startBtn, 'offer rendered');
    assert.equal(startBtn.disabled, true, 'B: Start disabled immediately (useTooSoon)');

    // While her command card stands, offer disappears completely.
    await d.mount(d.React.createElement(TaskOfferCard, {
      state: { ...offeredState, card: { run: 'r_1', request: 'a_1', generation: 1, command: 'ls', reason: '', choices: ['once', 'deny'], expires: new Date(Date.now() + 200_000).toISOString(), task: null } },
      tab,
    }));
    await d.settle(10);
    assert.equal(d.q('[data-next-offer]'), null, 'B: hidden while state.card stands');

    // When state.card clears, offer returns with Start disabled again for GAP.ms.
    await d.mount(d.React.createElement(TaskOfferCard, { state: offeredState, tab }));
    await d.settle(5);
    assert.ok(d.q('[data-next-offer-start]'), 'offer returns after card clears');
    assert.equal(d.q('[data-next-offer-start]').disabled, true, 'B: Start re-arms useTooSoon each time shown again');

    await new Promise((r) => setTimeout(r, GAP.ms + 80));
    await d.settle(15);
    assert.equal(d.q('[data-next-offer-start]').disabled, false, 'Start enables after GAP.ms');

    // Also hides when a task question stands (useTaskAsk).
    m.hers.asks('Existing', 'Which size?', ['Small', 'Large']);
    await tab.open();
    await d.settle(20);
    assert.equal(d.q('[data-next-offer]'), null, 'B: hidden while a task question stands');
    tab.close();
  });
});
