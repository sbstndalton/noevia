'use strict';
// The Diary in the new front (src/v2/next/diary): today's page with its own top and foot. Every control of today's page is reached, today's front has nothing of it,
// and nothing he writes there leaves the Diary. Against the played server (qa/diary-talk-play.cjs). Made-up text only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { diary, play, localDay, yest, onPage, answerOf, world } = require('./v2-diary-talk-kit.cjs');

const SRC = path.join(__dirname, '..', '..', 'src', 'v2');
const mark = (dom) => { const m = dom.w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); dom.w.document.head.append(m); };
const next = (p, fn, options = {}) => diary(p, fn, { ...options, start: (dom) => { mark(dom); options.start?.(dom); } });
const place = (t) => t.q('[data-diary-top]')?.getAttribute('data-diary-top');
const press = async (t, sel) => { await t.click(await t.waitFor(() => t.q(sel), { what: sel })); };
/** What a control is called; what only changes with the hour or the state is left out. */
const names = (t) => new Set(t.qa('button, a[href], input, textarea').filter((e) => !e.closest('[hidden]')).map((e) => (e.getAttribute('aria-label') || e.textContent || e.getAttribute('placeholder') || '').trim()).filter(Boolean));
const day = (p, d, xid = '22222222-2222-4222-8222-222222222222') => { p.st.days[d] = [{ xid, time: '09:00', me: `Said on ${d}.`, assistant: 'Short.' }]; };

test('today’s front has nothing of it', async () => {
  await diary(play(), async (t) => {
    assert.equal(t.q('[data-diary-top], [data-diary-under]'), null);
    assert.ok(t.q('.dt-steps [data-day-before]') && t.q('.dt-hello h2'));
  });
});

test('on top: the day before and after, calendar, list, search and files', async () => {
  const p = play(), y = yest(); day(p, y);
  await next(p, async (t) => {
    assert.equal(place(t), 'talk'); assert.equal(t.q('.dt-steps'), null); assert.equal(t.qa('h1').length, 1);
    assert.match(t.q('[data-diary-top]').textContent, /How was today\?.*Nothing you write here becomes a task\./);
    assert.equal(t.q('[data-day-after]'), null, 'there is no tomorrow');
    await press(t, '[data-day-before]'); await t.waitFor(() => t.bubbles()[0] === `Said on ${y}.`);
    await press(t, '[data-day-after]'); await t.waitFor(() => t.q(`[data-diary-talk="${localDay()}"]`));
    await press(t, '[data-diary-top] [data-diary-calendar]'); await t.waitFor(() => place(t) === 'calendar' && t.q(`[data-day="${localDay()}"]`));
    await press(t, '[data-diary-top] [data-journal-list]'); await t.waitFor(() => place(t) === 'list');
    await press(t, '[data-back-talk]'); await t.waitFor(() => place(t) === 'talk');
    await press(t, '[data-diary-find]'); await t.waitFor(() => t.w.document.activeElement?.getAttribute('role') === 'searchbox', { what: 'the search box, ready to type' });
  });
});

test('files, and from there back into the day, the calendar and the search', async () => {
  const p = play(); day(p, yest());
  await next(p, async (t) => {
    await press(t, '[data-diary-files]'); await t.waitFor(() => place(t) === 'files'); assert.equal(t.w.location.hash, '#/diary/files');
    assert.equal(t.q('[data-diary-top] h1').textContent, 'Diary files');
    await t.waitFor(() => t.q('[data-diary-section=files]')?.querySelector('button'), { what: 'the files' });
    for (const what of ['Extras', 'Where it’s kept']) assert.ok(t.byText('[data-diary-files-more] button', what), what);
    assert.ok(t.byText('[data-diary-files-more] button', 'Sharing') ?? t.byText('[data-diary-files-more] button', 'Apps with access'));
    await t.click(t.byText('[data-diary-files-more] button', 'Extras')); await t.waitFor(() => place(t) === 'extras');
    await press(t, '[data-diary-find]'); await t.waitFor(() => place(t) === 'list' && t.w.document.activeElement?.getAttribute('role') === 'searchbox', { what: 'the search from the files' });
    assert.equal(t.w.location.hash, '#/diary');
    await press(t, '[data-diary-files]'); await t.waitFor(() => place(t) === 'files');
    await press(t, '[data-back-talk]'); await t.waitFor(() => place(t) === 'talk');
  });
});

test('under the day: its page, and earlier years only when he opens them', async () => {
  const p = play(), d = yest(); day(p, d);
  await next(p, async (t) => {
    const asked = () => t.requests.filter((r) => r.url.startsWith('/api/diary/on-this-day')).length;
    await t.waitFor(() => t.q('[data-diary-under]')); assert.equal(asked(), 0);
    await press(t, '[data-diary-earlier]'); await t.waitFor(() => t.q('[data-diary-on-this-day]') && asked() === 1);
    assert.equal(t.q('[data-diary-earlier]').getAttribute('aria-expanded'), 'true');
    await press(t, '[data-day-before]'); await t.waitFor(() => t.bubbles().length === 1); assert.equal(t.q('[data-diary-earlier]'), null, 'that is about today');
    await press(t, '[data-diary-page]'); await t.waitFor(() => place(t) === 'day' && t.q('[data-diary-writing]'));
    await press(t, '[data-back-talk]'); await t.waitFor(() => place(t) === 'talk' && t.bubbles()[0] === `Said on ${d}.`);
  });
});

test('every control of today’s page is there in the new front, on each of its places', async () => {
  const of = {};
  for (const [face, run] of [['today', diary], ['next', next]]) {
    const p = play(); day(p, yest()); of[face] = {};
    await run(p, async (t) => {
      await press(t, '[data-day-before]'); await t.waitFor(() => t.bubbles().length === 1); await t.settle(200); of[face].talk = names(t);
      await press(t, '[data-diary-calendar]'); await t.waitFor(() => t.q('.journal-days [data-day]')); await t.settle(300); of[face].calendar = names(t);
      await press(t, '.journal-view [data-journal-list]'); await t.waitFor(() => t.q('[role=searchbox]')); await t.settle(200); of[face].list = names(t);
    });
  }
  const instead = new Set(['Back to the conversation']); // the new top's "Back to today"
  for (const at of ['talk', 'calendar', 'list']) {
    assert.ok(of.today[at].size > 4, at);
    assert.deepEqual([...of.today[at]].filter((n) => !of.next[at].has(n) && !instead.has(n)), [], `missing on ${at}`);
  }
});

test('what he writes stays in the Diary: no other request, address, title or key of this browser has a word of it', async () => {
  const words = 'The violet lantern by the old mill', p = play(), seen = [];
  await next(p, async (t) => {
    for (const name of ['storage', 'hashchange', 'popstate']) t.w.addEventListener(name, () => seen.push(name));
    const send = t.w.EventTarget.prototype.dispatchEvent;
    t.w.EventTarget.prototype.dispatchEvent = function (e) { if ('detail' in e && JSON.stringify(e.detail ?? null)?.includes('violet')) seen.push(`event ${e.type}`); return send.call(this, e); };
    try { await t.write(words); await t.waitFor(() => t.q('[data-saved]') && t.answers().length); await t.settle(300); } finally { t.w.EventTarget.prototype.dispatchEvent = send; }
    const told = t.requests.filter((r) => JSON.stringify(r.body ?? null).includes('violet') || decodeURIComponent(r.url).includes('violet'));
    assert.ok(told.length > 0); for (const r of told) assert.ok(r.url.startsWith('/api/diary/') || (r.url === '/api/chat' && r.body.spaceId === 'diary'), r.url);
    assert.equal(JSON.stringify({ ...t.w.localStorage }).includes('violet'), false, 'kept for longer than this tab');
    assert.equal(t.w.document.title.includes('violet') || t.w.location.href.includes('violet'), false);
    assert.deepEqual(seen, []);
    assert.equal(t.requests.some((r) => /task|search|draw/i.test(r.url)), false, 'the Diary asks nobody about tasks, search or pictures');
  });
});

/** The Diary behind her door, which says what `at` says. */
async function behind(at, fn) {
  const p = play(), y = yest(); day(p, y); let state = { at }; const told = new Set();
  const door = { snapshot: () => state, subscribe: (f) => { told.add(f); return () => told.delete(f); }, open: async () => {} };
  await onPage({ hash: '#/diary', handler: answerOf(p, { rest: world({ files: {} }).handler }) }, async (t) => {
    mark(t); (await t.ssr('/src/v2/data/diary-talk.ts')).forgetTalks(); (await t.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { Covered } = await t.ssr('/src/v2/next/diary/index.tsx');
    await t.mount(t.React.createElement(Covered, { userId: 'u1', given: door }));
    await fn(t, async (to) => { await t.act(async () => { state = { at: to }; for (const f of told) f(); }); }, p);
    await t.mount(null); (await t.ssr('/src/v2/data/diary-talk.ts')).forgetTalks();
  });
}
const covered = (t) => t.q('[data-diary-cover]')?.getAttribute('data-diary-cover');
const asksDiary = (t) => t.requests.filter((r) => r.url.startsWith('/api/diary/') || r.url === '/api/chat').length;

test('while she is locked the Diary is covered, and nothing of it is read; unlocked, it is there', async () => {
  await behind('locked', async (t, say) => {
    await t.settle(300); assert.equal(covered(t), 'locked'); assert.equal(asksDiary(t), 0); assert.equal(t.q('[data-diary-talk], [data-diary-top]'), null);
    await say('open'); await t.waitFor(() => t.q('[data-diary-talk]')); assert.equal(covered(t), undefined);
  });
});

test('locked while he writes: his words are off the page and back in the box when she is open again', async () => {
  await behind('open', async (t, say) => {
    await t.waitFor(() => t.q('.composer textarea')); await t.setValue(t.q('.composer textarea'), 'Half a thought.'); await t.settle(100);
    await say('locked'); await t.waitFor(() => covered(t) === 'locked'); assert.equal(t.text().includes('Half a thought.') || t.qa('textarea').length > 0, false);
    await say('open'); await t.waitFor(() => t.q('.composer textarea')?.value === 'Half a thought.', { what: 'his words in the box' });
  });
});

test('her door can’t be reached, or says nothing for a while: the Diary is open as today', async () => {
  await behind('unreachable', async (t) => { await t.waitFor(() => t.q('[data-diary-talk]')); assert.equal(covered(t), undefined); });
  await behind('checking', async (t, say) => {
    assert.equal(covered(t), 'checking'); await t.settle(4300); assert.ok(t.q('[data-diary-talk]'), 'open after a few seconds without an answer');
    await say('checking'); assert.ok(t.q('[data-diary-talk]')); await say('locked'); await t.waitFor(() => covered(t) === 'locked');
  });
});

test('nothing in the Diary’s files knows the dots, the tasks or the search in the menu', () => {
  const files = ['next/diary', 'surfaces', 'data', 'lib'].flatMap((dir) => fs.readdirSync(path.join(SRC, dir)).filter((f) => dir === 'next/diary' || /^diary/i.test(f)).map((f) => path.join(SRC, dir, f))).filter((f) => /\.tsx?$/.test(f));
  assert.ok(files.length > 20, `${files.length} files`);
  for (const f of files) {
    const uses = [...fs.readFileSync(f, 'utf8').matchAll(/(?:from|import\()\s*'([^']+)'/g)].map((m) => m[1]);
    assert.deepEqual(uses.filter((u) => /dots|NovieDots|moving-background|\/tasks?|nav-tasks|palette|next\/(?!diary)/i.test(u)), [], path.relative(SRC, f));
  }
  // And the other way round: what draws and what searches asks the Diary for nothing.
  const dots = fs.readdirSync(path.join(SRC, 'lib', 'dots')).map((f) => path.join(SRC, 'lib', 'dots', f)).filter((f) => f.endsWith('.ts'));
  assert.ok(dots.length > 0);
  for (const f of dots) assert.equal(/from '[^']*diary|\/api\/diary/i.test(fs.readFileSync(f, 'utf8')), false, path.basename(f));
});
