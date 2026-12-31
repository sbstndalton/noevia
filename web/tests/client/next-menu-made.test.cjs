'use strict';
// Rendered DOM checks for the next front end's What she made page (uses v2-dom-harness.cjs).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const { startServer, withDom: dom } = require('./v2-dom-harness.cjs');

const root = path.resolve(__dirname, '../..');
const read = (rel) => fs.readFileSync(path.join(root, rel), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

/** The message box under the page has the one chat of this account, which asks her door again and again: it ends with the test. */
const withDom = (at, given, fn) => dom(at, given, async (d) => { try { await fn(d); } finally { (await d.ssr('/src/v2/data/novie-tab.ts')).novieTabOf('u1').close(); } });
const jsonRes = (body, status = 200) => new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });

async function mountMade(d) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { NextMadePage } = await d.ssr('/src/v2/next/menu/made/index.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const { AreasProvider } = await d.ssr('/src/v2/data/areas.tsx');
  const E = d.React.createElement;
  await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(AgentsAvailabilityProvider, null, E(AreasProvider, null, E(NextMadePage, null))))));
}

test('made page: old agents results shown separately; two Spaces picks chosen one; Save turns into Open in Space link', async () => {
  const savedTo = [];
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true, spaces: true }, features: ['agents', 'spaces'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') {
      return {
        outputs: [{ id: 'o1', runId: 'r1', title: 'Morning brief', body: 'All quiet.', points: ['Point one'], createdAt: Date.now() - 60000 }],
      };
    }
    if (rel === '/api/spaces') return { spaces: [{ id: 's1', name: 'Notes' }, { id: 's2', name: 'Garden' }] };
    if (rel.startsWith('/api/spaces/') && rel.endsWith('/pages') && method === 'GET') return { pages: [] };
    if (rel.startsWith('/api/spaces/') && rel.endsWith('/pages') && method === 'POST') {
      savedTo.push(rel);
      return { page: { id: 'pg9', title: body.title, content: body.content, updatedAt: Date.now(), bytes: 20 } };
    }
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made-output="o1"]'), { what: 'agent result card' });
    assert.equal(d.q('h1.nx-title')?.textContent, 'What she made');
    assert.equal(d.q('p.nx-subtitle')?.textContent, 'Files she has given you, all in one place.');
    assert.equal(d.q('[data-next-made-hers]'), null, 'without Novie there is no list of hers');
    assert.match(d.q('[data-next-made-old-agents]').textContent, /From the old agents, not Novie’s/);
    assert.equal(d.q('[data-next-made-inspect="o1"]').getAttribute('href'), '#/agents/tasks/r1');
    assert.equal(d.q('[data-next-made-sandbox]'), null);
    assert.equal(d.q('[data-next-made-limit]'), null);

    await d.waitFor(() => d.q('[data-next-made-space-select]'), { what: 'space picker' });
    await d.act(async () => { const at = d.q('[data-next-made-space-select]'); at.value = 's2'; at.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
    await d.click(d.q('[data-next-made-save="o1"]'));
    await d.waitFor(() => d.q('[data-next-made-open-space="o1"]'), { what: 'Open in Space link' });
    assert.deepEqual(savedTo, ['/api/spaces/s2/pages']);
    const link = d.q('[data-next-made-open-space="o1"]');
    assert.equal(link.tagName, 'A');
    assert.equal(link.getAttribute('href'), '#/spaces/s2/pg9');
    assert.match(link.textContent, /Open in Space/);
    assert.equal(d.q('[data-next-made-save="o1"]'), null);
  });
});

test('made page: 24 results shows newest 24 notice; body is clamped to 3 lines', async () => {
  const outputs = Array.from({ length: 24 }, (_, i) => ({
    id: `o${i}`,
    runId: `r${i}`,
    title: `Brief ${i}`,
    body: 'A long body line that gets clamped.',
    points: [],
    createdAt: Date.now() - i * 1000,
  }));
  const handler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') return { outputs };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made-limit]'), { what: 'newest 24 notice' });
    assert.match(d.q('[data-next-made-limit]').textContent, /Only the newest 24 are shown\./);
    assert.ok(d.q('[data-next-made-output="o0"] p').classList.contains('line-clamp-3'));
  });
});

test('made page: old agents off shows unavailable; failed probe shows Can’t tell right now and retries', async () => {
  const offHandler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: false }, features: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler: offHandler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="unavailable"]'), { what: 'unavailable notice' });
  });

  let probeFail = true;
  const probeHandler = (rel) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true }, features: ['agents'] };
    if (rel === '/api/agents/summary') return probeFail ? jsonRes({ error: 'down' }, 500) : { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') return { outputs: [] };
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler: probeHandler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="error"]'), { what: 'probe error' });
    assert.match(d.q('[data-next-made="error"]').textContent, /Can’t tell right now\./);
    probeFail = false;
    await d.click(d.q('[data-next-made-retry]'));
    await d.waitFor(() => !d.q('[data-next-made-old-agents]'), { what: 'the page without the old agents, who made nothing' });
    assert.equal(d.q('[data-next-made-hers]'), null, 'and her list is only where she is');
  });
});

test('made page: failed outputs read recovers; failed save keeps button; unreadable Spaces shows retry', async () => {
  let outputsFail = true;
  let spacesFail = true;
  let asked = 0; // the first question is only whether there are Spaces at all (data/areas.tsx)
  const handler = (rel, method) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [] };
    if (rel === '/api/features') return { flags: { agents: true, spaces: true }, features: ['agents', 'spaces'] };
    if (rel === '/api/agents/summary') return { runs: [] };
    if (rel === '/api/agents/outputs?limit=24') {
      return outputsFail
        ? jsonRes({ error: 'down' }, 500)
        : { outputs: [{ id: 'o1', runId: 'r1', title: 'Report', body: 'Done', points: [], createdAt: Date.now() }] };
    }
    if (rel === '/api/spaces') return spacesFail && (asked += 1) > 1 ? jsonRes({ error: 'down' }, 500) : { spaces: [{ id: 's1', name: 'Notes' }] };
    if (rel === '/api/spaces/s1/pages' && method === 'GET') return { pages: [] };
    if (rel === '/api/spaces/s1/pages' && method === 'POST') return jsonRes({ error: 'refused' }, 500);
    return undefined;
  };
  await withDom(server, { role: 'admin', hash: '#/agents/more/made', handler }, async (d) => {
    await mountMade(d);
    await d.waitFor(() => d.q('[data-next-made="error"]'), { what: 'outputs error' });
    await d.waitFor(() => d.q('[data-next-made-spaces-error]'), { what: 'spaces error' });
    assert.match(d.q('[data-next-made-spaces-error]').textContent, /Your Spaces can’t be read right now\./);

    outputsFail = false;
    await d.click(d.q('[data-next-made-retry]'));
    await d.waitFor(() => d.q('[data-next-made-output="o1"]'), { what: 'recovered output' });

    spacesFail = false;
    await d.click(d.q('[data-next-made-spaces-retry]'));
    await d.waitFor(() => d.q('[data-next-made-save="o1"]'), { what: 'Save to Space button after Spaces retry' });

    await d.click(d.q('[data-next-made-save="o1"]'));
    await d.waitFor(() => d.q('[data-next-made-save-error]'), { what: 'save error alert' });
    assert.ok(d.q('[data-next-made-save="o1"]'));
    assert.equal(d.q('[data-next-made-open-space="o1"]'), null);
  });
});

test('made page: all nine nextMenu locales define every nextMenu.made key', () => {
  const en = read('src/v2/i18n/nextMenu/en-GB.ts');
  const keys = [...en.matchAll(/^\s*"(nextMenu\.made\.[^"]+)":/gm)].map((m) => m[1]);
  assert.ok(keys.length >= 10, `expected nextMenu.made keys, got ${keys.length}`);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = read(`src/v2/i18n/nextMenu/${loc}.ts`);
    for (const k of keys) {
      assert.ok(src.includes(`"${k}"`), `${loc} is missing ${k}`);
    }
  }
});

// Everything she gave him (AllSheMade.tsx): a made-up door, made-up names.
const file = (n, more = {}) => ({ made: `a_${n}`, name: `plan ${n}.md`, type: 'text/markdown', size: 4, at: new Date(Date.UTC(2026, 11, 30, 9, 60 - n)).toISOString(), gone: false, task: null, ...more });
async function hers(d, answers, { tasks = true } = {}) {
  const { AllSheMade } = await d.ssr('/src/v2/next/menu/made/AllSheMade.tsx'), { NovieMadeStore } = await d.ssr('/src/v2/data/novie-made.ts');
  const asked = [], signals = [], saved = [], locks = [], on = { on: tasks }, made = new NovieMadeStore({ small: async (bytes, type) => `data:${type};small,${bytes.length}`, fetch: async (url, init) => { asked.push(url); signals.push(init?.signal); const a = answers.shift(); if (!a) throw new Error('offline'); return typeof a === 'function' ? a() : a; }, locked: () => locks.push(1), save: (bytes, name) => saved.push([name, new TextDecoder().decode(bytes)]) });
  await d.mount(d.React.createElement(AllSheMade, { userId: 'u1', tab: { made, tasks: { subscribe: () => () => {}, snapshot: () => on } } })); await d.settle(30);
  const names = () => d.qa('.nxm-made > li bdi').map((x) => x.textContent), press = async (sel) => { await d.click(d.q(sel)); await d.settle(30); };
  const back = async () => { await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); }); await d.settle(30); };
  return { asked, signals, saved, locks, names, press, back, made };
}
const page = (list, older = null, complete = true) => jsonRes({ list, older, complete });

test('all she made: tiles with drawn sheets, newest first, a page at a time; date, size, save and task link inside the opened file', async () => {
  await withDom(server, {}, async (d) => {
    const kept = JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]);
    const p = await hers(d, [page([file(1), file(2, { task: 't_9', type: 'image/png', name: 'boat.png' }), file(3, { type: 'text/html', name: 'page.html' })], 'a_3'), page([file(4, { gone: true, type: 'application/octet-stream', size: 0 })]), new Response('plan', { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } })]);
    assert.deepEqual(p.names(), ['plan 1.md', 'boat.png', 'page.html']); assert.deepEqual(p.asked, ['/api/novie-tab/made-all?limit=30'], 'no file is fetched before he presses');
    assert.equal(d.qa('.nxm-made time').length, 0, 'no date on the tile');
    assert.equal(d.qa('.nxm-made [data-novie-made-save]').length, 0, 'no download button on the tile');
    assert.equal(d.qa('.nxm-made svg.nxm-art').length, 2, 'drawn sheet for text and web page');
    assert.equal(d.qa('.nxm-made span.nxm-art-unknown').length, 1, 'plain picture sign for image');
    assert.doesNotMatch(d.q('.nxm-made').textContent, /4 B/, 'no size on the tile');
    assert.ok(!d.q('[data-next-made-older]'));
    await p.press('[data-next-made-more]'); assert.equal(p.asked[1], '/api/novie-tab/made-all?limit=30&before=a_3'); assert.deepEqual(p.names(), ['plan 1.md', 'boat.png', 'page.html', 'plan 4.md']); assert.ok(!d.q('[data-next-made-more]')); assert.ok(d.w.document.activeElement === d.q('.nxm-made'), 'the focus stays with the list');
    const last = d.qa('.nxm-made > li')[3]; assert.match(last.textContent, /This file is gone\./); assert.ok(last.querySelector('.nxm-art-unknown')); assert.equal(last.querySelector('.nxm-tile').getAttribute('aria-disabled'), 'true');
    // Date, size, Save and task link stand inside the opened dialog.
    await d.click(d.qa('.nxm-made > li .nxm-tile')[1]); await d.settle(30);
    const dialog = d.q('[data-novie-made-open]');
    assert.ok(dialog && dialog.querySelector('time'));
    assert.equal(dialog.querySelector('[data-next-made-task]').getAttribute('href'), '#/agents/our-tasks/t_9');
    assert.equal(JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]), kept, 'nothing of it is kept in the browser');
  });
  await withDom(server, {}, async (d) => {
    const p = await hers(d, [page([file(1, { task: 't_9' })]), new Response('plan', { status: 200, headers: { 'content-type': 'text/plain; charset=utf-8' } })], { tasks: false });
    await p.press('.nxm-made > li .nxm-tile');
    const dialog = d.q('[data-novie-made-open]');
    assert.ok(!dialog.querySelector('[data-next-made-task]'), 'no way to tasks where he has none');
    await p.press('[data-novie-made-open] [data-novie-made-save]'); assert.deepEqual(p.saved, [['plan 1.md', 'plan']]);
  });
});

test('all she made: a file that turns out gone stays gone after closing, keeps date and task link, and a PDF waits for Save', async () => {
  await withDom(server, {}, async (d) => {
    const p = await hers(d, [page([file(1, { name: 'late.md', task: 't_5' }), file(2, { gone: true, task: 't_7', type: 'application/octet-stream', size: 0 }), file(3, { name: 'doc.pdf', type: 'application/pdf', size: 4 })]), jsonRes({ code: 'not_found' }, 409), jsonRes({ code: 'lost' }, 503), new Response('%PDF', { status: 200, headers: { 'content-type': 'application/pdf' } })]);
    // Already-gone file from a task keeps its date and task link outside the button.
    const goneTile = d.qa('.nxm-made > li')[1];
    assert.ok(goneTile.querySelector('time'), 'gone tile keeps date');
    assert.equal(goneTile.querySelector('[data-next-made-task]').getAttribute('href'), '#/agents/our-tasks/t_7');
    assert.equal(goneTile.querySelector('.nxm-tile').contains(goneTile.querySelector('[data-next-made-task]')), false);
    assert.match(goneTile.querySelector('.nxm-tile').getAttribute('aria-label'), /This file is gone\./);
    // File that turns out gone on press keeps gone state, aria-disabled, aria-label, date and task link after closing.
    await d.click(d.qa('.nxm-made > li .nxm-tile')[0]); await d.settle(30);
    assert.ok(d.q('[data-novie-made-open="gone"]'));
    await d.act(async () => { p.made.shut(); }); await d.settle(20);
    const turnedGone = d.qa('.nxm-made > li')[0], turnedBtn = turnedGone.querySelector('.nxm-tile');
    assert.match(turnedBtn.textContent, /This file is gone\./);
    assert.equal(turnedBtn.getAttribute('aria-disabled'), 'true');
    assert.match(turnedBtn.getAttribute('aria-label'), /This file is gone\./);
    assert.ok(turnedGone.querySelector('time'));
    assert.equal(turnedGone.querySelector('[data-next-made-task]').getAttribute('href'), '#/agents/our-tasks/t_5');
    // PDF opens without fetching; a failed Save says so in the window and clears when reopened; Save again fetches once more and saves.
    const beforePdf = p.asked.length;
    await d.click(d.qa('.nxm-made > li .nxm-tile')[2]); await d.settle(30);
    const dialog = d.q('[data-novie-made-open="here"]');
    const cannot = [...dialog.querySelectorAll('p')].find((el) => /can’t be shown here/.test(el.textContent));
    assert.ok(cannot);
    assert.equal(cannot.getAttribute('role'), 'status', 'cannot sentence is status, not alert');
    assert.equal(p.asked.length, beforePdf, 'PDF is not fetched before Save');
    await p.press('[data-novie-made-open] [data-novie-made-save]');
    assert.equal(p.asked.length, beforePdf + 1, 'Save fetches the PDF once');
    assert.match(d.q('[data-novie-made-save-status]').textContent, /couldn’t|can’t|Could not|didn’t/i, 'failed Save is reported in the window');
    assert.equal(d.q('[data-novie-made-again]'), null, 'no Try again for PDF');
    // Reopening clears the old lost status; status line stays beside the button on the tile too.
    await d.act(async () => { p.made.shut(); }); await d.settle(20);
    await d.click(d.qa('.nxm-made > li .nxm-tile')[2]); await d.settle(30);
    assert.equal(d.q('[data-novie-made-save-status]').textContent, '', 'old failure is cleared when opened anew');
    await p.press('[data-novie-made-open] [data-novie-made-save]');
    assert.equal(p.asked.length, beforePdf + 2, 'pressing Save again fetches once more');
    assert.deepEqual(p.saved, [['doc.pdf', '%PDF']]);
  });
});

// "Show pictures": for this visit, one at a time, only tiles on the screen, and his own press goes first.
const png = (n, more = {}) => file(n, { type: 'image/png', name: `boat ${n}.png`, ...more });
const drawing = () => new Response('abcd', { status: 200, headers: { 'content-type': 'image/png' } });
const held = () => { let go; const it = new Promise((r) => { go = r; }); return { it: () => it, go }; };
function eyes(d) {
  const all = []; global.IntersectionObserver = class { constructor(cb) { this.cb = cb; all.push(this); } observe(el) { this.el = el; } unobserve() {} disconnect() { this.off = true; } };
  return { open: () => all.filter((e) => !e.off).length, see: async (n, on) => { const li = d.qa('.nxm-made > li')[n]; await d.act(async () => { for (const e of all) if (!e.off && e.el === li) e.cb([{ target: li, isIntersecting: on }]); }); await d.settle(20); } };
}
test('small pictures only after a press for them: one at a time, only tiles on the screen, and gone with a lock and with the page', async () => {
  await withDom(server, {}, async (d) => {
    const eye = eyes(d), kept = JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]), first = held();
    const p = await hers(d, [page([png(1), png(2), file(3, { type: 'image/svg+xml', name: 'lemon.svg' }), png(4, { gone: true }), png(5)]), first.it, drawing(), new Response('abcd', { status: 200, headers: { 'content-type': 'text/plain' } }), drawing(), drawing()]);
    const button = () => d.q('[data-next-made-pictures]'), small = () => d.qa('.nxm-art-small').length;
    assert.equal(button().textContent, 'Show pictures'); assert.equal(eye.open(), 0); assert.equal(p.asked.length, 1, 'nothing before he presses');
    await p.press('[data-next-made-pictures]'); assert.equal(eye.open(), 3, 'no drawing, no page, nothing that is gone'); assert.equal(p.asked.length, 1, 'nothing for tiles that are not on the screen');
    await eye.see(0, true); await eye.see(1, true); assert.match(p.asked[1], /made=a_1$/); assert.equal(p.asked.length, 2, 'one at a time');
    await eye.see(0, false); assert.equal(p.signals[1].aborted, true, 'what left the screen is dropped'); assert.match(p.asked[2], /made=a_2$/); assert.equal(small(), 1); assert.ok(d.qa('.nxm-made > li')[1].querySelector('img[alt=""]'));
    await d.act(async () => { first.go(drawing()); }); await d.settle(20); assert.equal(small(), 1, 'one that comes too late is not drawn');
    await eye.see(4, true); assert.equal(small(), 1); assert.equal(d.q('[data-next-made-missed]').textContent, 'Some pictures can’t be shown here.', 'the server saw something else in it');
    const n = p.asked.length; await eye.see(4, false); await eye.see(4, true); assert.equal(p.asked.length, n, 'and it is not asked for again');
    await p.press('[data-next-made-pictures]'); assert.equal(small(), 0); assert.ok(!d.q('[data-next-made-missed]')); assert.equal(eye.open(), 0); assert.equal(button().textContent, 'Show pictures');
    await p.press('[data-next-made-pictures]'); await eye.see(1, true); assert.equal(small(), 1);
    await d.act(async () => { p.made.clear(); }); await d.settle(20); assert.equal(small(), 0, 'a lock takes them'); assert.equal(p.made.snapshot().peeks, null);
    await p.press('[data-next-made-pictures]'); await eye.see(1, true); assert.equal(small(), 1); await d.mount(d.React.createElement('p')); await d.settle(20); assert.equal(p.made.snapshot().peeks, null, 'they are for this visit');
    assert.equal(JSON.stringify([{ ...d.w.localStorage }, { ...d.w.sessionStorage }]), kept);
  });
});
test('small pictures: his own press goes first, a page out of sight asks for nothing, one that is gone is told, and three that fail are enough', async () => {
  await withDom(server, {}, async (d) => {
    const eye = eyes(d), slow = held(), opened = held(), later = held(), away = () => jsonRes({ code: 'away' }, 503);
    const p = await hers(d, [page([png(1), file(2), png(3), png(4), png(5), png(6), png(7)]), slow.it, opened.it, drawing(), later.it, jsonRes({ code: 'not_found' }, 404), away(), away(), away()]);
    await p.press('[data-next-made-pictures]'); await eye.see(0, true); assert.match(p.asked[1], /made=a_1$/);
    await d.click(d.qa('.nxm-made > li .nxm-tile')[1]); await d.settle(20); assert.equal(p.signals[1].aborted, true); assert.match(p.asked[2], /made=a_2$/); assert.equal(p.asked.length, 3, 'nothing beside the file he pressed');
    await d.act(async () => { opened.go(new Response('plan', { status: 200, headers: { 'content-type': 'text/plain' } })); }); await d.settle(20); assert.match(p.asked[3], /made=a_1$/, 'then it goes on'); assert.equal(d.qa('.nxm-art-small').length, 1);
    await d.act(async () => { p.made.shut(); }); await eye.see(2, true); assert.match(p.asked[4], /made=a_3$/);
    await d.act(async () => { p.made.restPeeks(true); }); assert.equal(p.signals[4].aborted, true); assert.equal(p.asked.length, 5);
    await d.act(async () => { p.made.restPeeks(false); }); await d.settle(20); assert.match(d.qa('.nxm-made > li')[2].textContent, /This file is gone\./);
    for (const n of [3, 4, 5, 6]) await eye.see(n, true);
    assert.equal(p.asked.length, 9, 'three failures in a row, and nothing more'); assert.ok(d.q('[data-next-made-missed]'));
  });
});

test('all she made says only what is so: nothing yet, not all of it, not known, an older door, a place in the list that is gone', async () => {
  const says = async (answers, look) => withDom(server, {}, async (d) => look(d, await hers(d, answers)));
  await says([page([])], (d) => { assert.match(d.q('[data-next-made-nothing]').textContent, /hasn’t given you a file yet/); assert.ok(!d.q('[data-next-made-older]')); });
  assert.match(read('src/v2/next/menu/menu.css'), /\[data-next-page="made"\]\s+\[data-next-made-nothing\][\s\S]*?background:\s*none;\s*box-shadow:\s*none;/);
  await says([page([], null, false)], (d) => { assert.ok(!d.q('[data-next-made-nothing]'), 'never "nothing" when some are not listed'); assert.equal(d.q('[data-next-made-older]').textContent, 'Older ones are in the talks where she gave them.'); });
  await says([page([file(1), { made: 'a_2', name: 'x' }])], (d, p) => { assert.deepEqual(p.names(), ['plan 1.md']); assert.ok(d.q('[data-next-made-older]'), 'one that can’t be read is not hushed up'); });
  await says([jsonRes({ code: 'away' }, 503), page([file(1)])], async (d, p) => { assert.match(d.q('[data-next-made-lost]').textContent, /Can’t tell right now/); assert.ok(!d.q('[data-next-made-nothing]')); await p.press('[data-next-made-again]'); assert.deepEqual(p.names(), ['plan 1.md']); });
  await says([jsonRes({ code: 'bad_request' }, 400)], (d) => { assert.equal(d.q('[data-next-made-hers]').dataset.nextMadeHers, 'none'); assert.match(d.q('[data-next-made-hers]').textContent, /Her files are on her messages/); assert.doesNotMatch(d.w.document.body.textContent, /Not there yet/); });
  await says([jsonRes({ code: 'locked' }, 423)], (d, p) => { assert.equal(p.locks.length, 1); assert.deepEqual(p.names(), []); });
  await says([page([file(1)], 'a_1'), jsonRes({ code: 'lost' }, 503), jsonRes({ code: 'not_found' }, 409), page([file(5)])], async (d, p) => { await p.press('[data-next-made-more]'); assert.deepEqual(p.names(), ['plan 1.md']); assert.match(d.q('[role=alert]').textContent, /Can’t tell/); await p.press('[data-next-made-more]'); assert.deepEqual(p.names(), ['plan 5.md'], 'it begins again'); assert.ok(d.w.document.activeElement === d.q('.nxm-made'), 'and the focus with it'); });
});

test('all she made: back on the page what is new stands above what he has, and a look that fails takes nothing away', async () => {
  await withDom(server, {}, async (d) => {
    const p = await hers(d, [page([file(3), file(4)], 'a_4'), page([file(5)]), page([file(1), file(2), file(3)], 'a_3'), null, page([file(0)], 'a_0')]);
    await p.press('[data-next-made-more]'); await p.back(); assert.deepEqual(p.names(), [1, 2, 3, 4, 5].map((n) => `plan ${n}.md`)); assert.ok(!d.q('[data-next-made-more]'), 'he has the end already');
    await p.back(); assert.equal(p.names().length, 5); await p.back(); assert.deepEqual(p.names(), ['plan 0.md']); assert.ok(d.q('[data-next-made-more]'));
  });
  // One that couldn't be read is still missing after he was away.
  await withDom(server, {}, async (d) => {
    const p = await hers(d, [page([file(1), file(2)], 'a_2'), page([file(3), { made: 'a_4', name: 'x' }]), page([file(1), file(2)], 'a_2')]);
    await p.press('[data-next-made-more]'); assert.ok(d.q('[data-next-made-older]')); await p.back(); assert.equal(p.names().length, 3); assert.ok(d.q('[data-next-made-older]'), 'it is still said');
  });
});
