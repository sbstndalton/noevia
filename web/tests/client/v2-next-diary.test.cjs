'use strict';
// The Diary in the new front (src/v2/next/diary): today's page with its own top and foot. Every control of today's page is reached, today's front has nothing of it,
// and nothing he writes there leaves the Diary. Against the played server (qa/diary-talk-play.cjs). Made-up text only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { diary, play, localDay, yest } = require('./v2-diary-talk-kit.cjs');

const SRC = path.join(__dirname, '..', '..', 'src', 'v2');
const mark = (dom) => { const m = dom.w.document.createElement('meta'); m.setAttribute('name', 'noevia-front'); m.setAttribute('content', 'next'); dom.w.document.head.append(m); };
const next = (p, fn, options = {}) => diary(p, fn, { ...options, start: (dom) => { mark(dom); options.start?.(dom); } });
const place = (t) => t.q('[data-diary-top]')?.getAttribute('data-diary-top');
const press = async (t, sel) => { await t.click(await t.waitFor(() => t.q(sel), { what: sel })); };
/** What a control is called; what only changes with the hour or the state is left out. */
const names = (t) => new Set(t.qa('button, a[href], input, textarea').filter((e) => !e.closest('[hidden]')).map((e) => (e.getAttribute('aria-label') || e.textContent || e.getAttribute('placeholder') || '').trim()).filter(Boolean));
const day = (p, d, xid = '22222222-2222-4222-8222-222222222222') => {
  p.st.days[d] = [{ xid, time: '09:00', me: `Said on ${d}.`, assistant: 'Short.' }];
  const prev = p.handle, m = d.slice(0, 7);
  p.handle = (u, method, b) => (u === '/api/diary/source' && method === 'GET' ? { status: 200, json: { source: 'synthetic', months: [{ id: m, label: m }] } } : prev(u, method, b));
};

test('today’s front has nothing of it', async () => {
  await diary(play(), async (t) => {
    assert.equal(t.q('[data-diary-top], [data-diary-under]'), null);
    assert.ok(t.q('.dt-steps [data-day-before]') && t.q('.dt-hello h2'));
  });
});

test('on top: the day before and after, calendar, list, search and files', async () => {
  const p = play(), y = yest(); day(p, y);
  // Search only covers the open month. Yesterday may belong to a different one.
  day(p, localDay(), '33333333-3333-4333-8333-333333333333');
  await next(p, async (t) => {
    assert.equal(place(t), 'talk'); assert.equal(t.q('.dt-steps'), null); assert.equal(t.qa('h1').length, 1);
    assert.ok(t.q('.thread > [data-sky-stage]:first-child:empty'), 'room for the moon, first in what scrolls, and nothing in it');
    assert.match(t.q('[data-diary-top]').textContent, /How was today\?.*Nothing you write here becomes a task\./);
    assert.equal(t.q('[data-day-after]'), null, 'there is no tomorrow');
    await press(t, '[data-day-before]'); await t.waitFor(() => t.bubbles()[0] === `Said on ${y}.`);
    await press(t, '[data-day-after]'); await t.waitFor(() => t.q(`[data-diary-talk="${localDay()}"]`));
    await press(t, '[data-diary-top] [data-diary-calendar]'); await t.waitFor(() => place(t) === 'calendar' && t.q(`[data-day="${localDay()}"]`));
    await press(t, '.journal-view [data-journal-list]'); await t.waitFor(() => place(t) === 'list');
    await press(t, '[data-back-talk]'); await t.waitFor(() => place(t) === 'talk');
    await press(t, '[data-diary-find]'); await t.waitFor(() => t.w.document.activeElement?.getAttribute('role') === 'searchbox', { what: 'the search box, ready to type' });
  });
});

test('files, and from there back into the day, the calendar and the search', async () => {
  const p = play(); day(p, localDay());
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
  const p = play(), d = yest(); p.st.days[d] = [{ raw: 'Planted beans, by hand.\n' }];
  await next(p, async (t) => {
    const asked = () => t.requests.filter((r) => r.url.startsWith('/api/diary/on-this-day')).length;
    await t.waitFor(() => t.q('[data-diary-under]')); assert.equal(asked(), 0);
    await press(t, '[data-diary-earlier]'); await t.waitFor(() => t.q('[data-diary-on-this-day]') && asked() === 1);
    assert.equal(t.q('[data-diary-earlier]').getAttribute('aria-expanded'), 'true');
    await press(t, '[data-day-before]'); await t.waitFor(() => t.bubbles().length === 1); assert.equal(t.q('[data-diary-earlier]'), null, 'that is about today');
    await press(t, '[data-diary-page]'); await t.waitFor(() => place(t) === 'day' && t.q('[data-diary-writing]'));
    await press(t, '[data-back-talk]'); await t.waitFor(() => place(t) === 'talk' && t.bubbles().length === 1);
  });
});

test('a day that is only a talk offers no page to change: there would be none', async () => {
  const p = play(); day(p, yest());
  await next(p, async (t) => { await press(t, '[data-day-before]'); await t.waitFor(() => t.bubbles().length === 1); await t.settle(200); assert.equal(t.q('[data-diary-page], [data-diary-under]'), null); assert.ok(t.q('[data-turn-menu]')); });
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
  const instead = (n) => n === 'Back to the conversation' /* the new top's "Back to today" */ || /Open the calendar$|^Calendar, older days, search$/.test(n); // the day in the head opens the calendar, as the top's own button does
  for (const at of ['talk', 'calendar', 'list']) {
    assert.ok(of.today[at].size > 4, at);
    assert.deepEqual([...of.today[at]].filter((n) => !of.next[at].has(n) && !instead(n)), [], `missing on ${at}`);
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

test('the box: one panel with Send in words, never sent twice, not emptied when nobody took it, and Stop while the answer is written', async () => {
  const p = play(); p.st.next.push({ busyMs: 1500, answer: 'Slowly.', summary: 'S.' });
  await next(p, async (t) => {
    const send = () => t.q('.nd-box [data-control=send]'); assert.ok(t.q('.nx-box > form.composer')); assert.equal(send().textContent, 'Send'); assert.equal(send().disabled, true); assert.equal(t.q('.composer svg'), null, 'no round arrow');
    await t.setValue(t.box(), '  Two  spaces.\n'); await t.act(async () => { send().click(); send().click(); });
    await t.waitFor(() => t.sent().length === 1); assert.equal(t.sent()[0].message, '  Two  spaces.\n', 'as he typed it'); assert.equal(t.box().value, '');
    await t.waitFor(() => t.q('.nd-box [data-control=stop]')); assert.equal(send(), null); await t.setValue(t.box(), 'More.'); assert.ok(send() && t.q('.nd-box [data-control=stop]'), 'he can write on, and stop');
    await t.settle(200); assert.equal(t.sent().length, 1);
  });
  await diary(play(), async (t) => { assert.equal(t.q('.nx-box'), null); assert.ok(t.q('.composer [data-control=send] svg'), 'today’s box is today’s'); });
});

test('the header has the page’s name only: the day is the page’s own title, the calendar one button', async () => {
  await next(play(), async (t) => { assert.equal(t.q('.dt-day'), null); assert.equal(t.qa('[data-diary-calendar]').length, 1); assert.ok(t.q('[data-diary-top] .nd-date').textContent.length > 6); });
});

test('yesterday in one line over today: its newest summary, else his last words; it opens that day, and is gone when there is nothing', async () => {
  const p = play(), y = yest(); p.st.days[y] = [{ xid: '22222222-2222-4222-8222-222222222222', time: '09:00', me: 'Rain all day.', assistant: 'Rain, soup, an early night.' }, { xid: '33333333-3333-4333-8333-333333333333', time: '21:00', me: 'Off to bed.', assistant: '' }];
  await next(p, async (t) => {
    const card = () => t.q('[data-diary-yesterday]'); await t.waitFor(card); assert.equal(card().textContent, 'YesterdayRain, soup, an early night.');
    await t.click(card()); await t.waitFor(() => t.q(`[data-diary-talk="${y}"]`)); assert.equal(!!card(), false, 'only over today');
    assert.deepEqual([t.q('[data-day-before]').textContent, !!t.q('[data-day-after]').getAttribute('aria-label')], ['', true], 'arrows with a name'); assert.ok(t.q('[data-diary-go-on].nx-box'));
    const { lineOf } = await t.ssr('/src/v2/next/diary/YesterdayCard.tsx'); assert.deepEqual([lineOf(''), lineOf('## Monday, May 6, 2030\n\nPlanted beans,\nby hand.\n')], ['', 'Planted beans, by hand.']);
  });
  await next(play(), async (t) => { await t.settle(300); assert.equal(!!t.q('[data-diary-yesterday]'), false); });
  await diary(p, async (t) => { await t.settle(300); assert.equal(!!t.q('[data-diary-yesterday], .nx-box'), false, 'today’s front has none'); });
});

test('opened from outside: at a day, at the calendar, at "On this day", also before the page is there', async () => {
  const p = play(), y = yest(); day(p, y);
  await next(p, async (t) => {
    const { openDiary, takeDiaryWish } = await t.ssr('/src/v2/next/diary/open.ts'), at = (what) => t.act(async () => { openDiary(what); });
    await at({ day: y }); await t.waitFor(() => t.q(`[data-diary-talk="${y}"]`) && t.bubbles()[0] === `Said on ${y}.`);
    await at('today'); await t.waitFor(() => t.q(`[data-diary-talk="${localDay()}"]`)); assert.equal(t.q('[data-diary-on-this-day]'), null);
    await at('earlier'); await t.waitFor(() => t.q('[data-diary-on-this-day]')); assert.equal(t.q('[data-diary-earlier]').getAttribute('aria-expanded'), 'true');
    await at('calendar'); await t.waitFor(() => place(t) === 'calendar');
    await press(t, '[data-diary-files]'); await t.waitFor(() => place(t) === 'files'); await at({ day: y }); await t.waitFor(() => t.q(`[data-diary-talk="${y}"]`)); assert.equal(t.w.location.hash, '#/diary');
    await at({ day: 'violet' }); await at({ day: '2999-01-01' }); await t.settle(100); assert.ok(t.q(`[data-diary-talk="${y}"]`), 'no day, or one to come: nothing happens');
    await t.mount(null); await at({ day: y }); await t.show(); await t.waitFor(() => t.q(`[data-diary-talk="${y}"]`), { what: 'the day that was asked for before the page was there' });
    assert.equal(takeDiaryWish(), null, 'once'); await t.show(); await t.waitFor(() => t.q(`[data-diary-talk="${localDay()}"]`));
  });
});

test('a list of days hears that a day has something now, and never a word', async () => {
  const p = play(), y = yest(), heard = []; day(p, y);
  await next(p, async (t) => {
    const { onDiaryDay } = await t.ssr('/src/v2/next/diary/open.ts'), end = onDiaryDay((...told) => heard.push(told));
    await t.write('The violet lantern.'); await t.waitFor(() => t.q('[data-saved]')); await t.waitFor(() => heard.some(([d, has]) => d === localDay() && has));
    await press(t, '[data-day-before]'); await t.waitFor(() => heard.some(([d, has]) => d === y && has)); end();
    for (const told of heard) { assert.equal(told.length, 2); assert.match(told[0], /^\d{4}-\d\d-\d\d$/); assert.equal(typeof told[1], 'boolean'); }
    const n = heard.length; await press(t, '[data-day-after]'); await t.settle(200); assert.equal(heard.length, n, 'nobody is told who has gone');
  });
});

test('the moon behind every place of it is one fixed line: it gets nothing from the Diary', async () => {
  const src = fs.readFileSync(path.join(SRC, 'next', 'diary', 'index.tsx'), 'utf8');
  assert.deepEqual(src.match(/<Sky\b[^>]*>/g), ['<Sky picture="moon" />']);
  await next(play(), async (t) => {
    const { NextDiary } = await t.ssr('/src/v2/next/diary/index.tsx');
    await t.mount(t.React.createElement(NextDiary)); await t.waitFor(() => t.box());
    const ground = t.q('[data-diary-ground]'), scrolls = () => ground.querySelectorAll('[data-sky-scroll]');
    assert.equal(scrolls().length, 1); assert.ok(scrolls()[0].firstElementChild.querySelector('[data-sky-stage]'));
    await press(t, '[data-diary-top] [data-diary-calendar]'); await t.waitFor(() => place(t) === 'calendar'); assert.equal(t.q('[data-diary-ground]'), ground, 'the same ground, the same moon');
    assert.equal(scrolls().length, 1); assert.ok(scrolls()[0].firstElementChild.querySelector('[data-sky-stage]'));
  });
});

test('nothing in the Diary’s files knows the dots, the tasks or the search in the menu', () => {
  const files = ['next/diary', 'surfaces', 'data', 'lib'].flatMap((dir) => fs.readdirSync(path.join(SRC, dir)).filter((f) => dir === 'next/diary' || /^diary/i.test(f)).map((f) => path.join(SRC, dir, f))).filter((f) => /\.tsx?$/.test(f));
  assert.ok(files.length > 20, `${files.length} files`);
  for (const f of files) {
    const uses = [...fs.readFileSync(f, 'utf8').matchAll(/(?:from|import\()\s*'([^']+)'/g)].map((m) => m[1]);
    if (path.basename(f) === 'index.tsx') { assert.deepEqual(uses, ['../../surfaces/Diary', '../Sky']); continue; }
    assert.deepEqual(uses.filter((u) => /dots|NovieDots|moving-background|\/tasks?|nav-tasks|palette|next\/(?!diary)/i.test(u)), [], path.relative(SRC, f));
  }
  // And the other way round: what draws and what searches asks the Diary for nothing.
  const dots = fs.readdirSync(path.join(SRC, 'lib', 'dots')).map((f) => path.join(SRC, 'lib', 'dots', f)).filter((f) => f.endsWith('.ts'));
  assert.ok(dots.length > 0);
  for (const f of [...dots, path.join(SRC, 'next', 'Sky.tsx'), path.join(SRC, 'next', 'SkyBehind.tsx')]) assert.equal(/from '[^']*diary|\/api\/diary/i.test(fs.readFileSync(f, 'utf8')), false, path.basename(f));
});
