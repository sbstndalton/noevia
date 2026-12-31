'use strict';
// The bar of the next front end and its logo, and where Back leads. Made-up servers; no network. The rest of that front end: v2-front.test.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const read = (...p) => fs.readFileSync(path.join(__dirname, '../..', ...p), 'utf8');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const { app, markIt, quiet, moves, hold } = require('./v2-front-app.cjs')(() => server);
const names = (d, where, what) => d.qa(`${where} [data-next-${what}]`).map((x) => x.getAttribute(`data-next-${what}`));

test('an address her menu has no page for leads to the talk, and leaves no step in the history', async () => {
  for (const at of ['dreams', 'nothing', '']) await app({ hash: `#/agents/more/${at}` }, async (d) => {
    const steps = d.w.history.length; await quiet(d);
    assert.equal(d.w.location.hash, '#/agents'); assert.equal(d.w.history.length, steps);
    assert.deepEqual(d.qa('[data-next-place][aria-current]').map((x) => x.dataset.nextPlace), ['agent']);
  });
  const files = ['src/v2/next/HerMenu.tsx', 'src/v2/next/menu/index.tsx', 'src/v2/next/menu/pages.ts', 'src/v2/i18n/next/en-GB.ts'];
  for (const f of files) assert.doesNotMatch(read(...f.split('/')), /dream/i, `${f}: no word of what isn't there`);
});

test('Back leads to the everyday page he came from, and so does the phone\'s own; her places are one step; a task is one of its own; after a reload as before', async () => {
  const at = (d) => d.w.location.hash, TO = { novie: '#/agents', agent: '#/agents', tasks: '#/agents/our-tasks', made: '#/agents/more/made' }, TASK = '#/agents/our-tasks/t1';
  const has = (d) => names(d, '[data-next-bar]', 'place')[0] === 'back';
  // Each press comes as soon as the one before has led somewhere. The clock is the test's: what steps.ts plans in case the browser doesn't move comes too, and changes nothing.
  const press = async (d, id, to = TO[id]) => { const b = await d.waitFor(() => d.q(`[data-next-bar] [data-next-place="${id}"]`), { what: `${id} at ${at(d)}: ${names(d, '[data-next-bar]', 'place')}` }); await moves(d, to, () => d.click(b)); };
  const intoTask = (d) => moves(d, TASK, () => { d.w.location.hash = TASK; });
  const stays = async (d, clock, to, why) => { assert.equal(at(d), to, why); await d.act(async () => { clock.pass(1000); }); await d.settle(5); assert.equal(at(d), to, `${why}, and stays there`); };
  for (const how of ['bar', 'phone']) for (const from of ['#/code', '#/diary', '#/chat']) await app({ hash: from }, async (d) => {
    const clock = hold(d.w), back = (to) => (how === 'bar' ? press(d, 'back', to) : moves(d, to, () => { d.w.history.back(); }));
    assert.equal(has(d), false);
    await press(d, 'novie'); assert.deepEqual([at(d), has(d)], ['#/agents', true]);
    await press(d, 'tasks'); await press(d, 'made'); await press(d, 'agent'); await press(d, 'tasks'); assert.equal(at(d), '#/agents/our-tasks');
    await back(from); assert.deepEqual([at(d), has(d)], [from, false], `${how}: from ${from}`); await stays(d, clock, from, `${how}: from ${from}`);
    // Into a task: the phone's own back is the list first, the bar's leads out at once.
    await press(d, 'novie'); await press(d, 'tasks'); await intoTask(d);
    if (how === 'phone') { await back('#/agents/our-tasks'); await stays(d, clock, '#/agents/our-tasks', 'the list first'); } await back(from); await stays(d, clock, from, `${how}: out of a task`);
    // Out of a task to another of her places: the task doesn't stay behind him.
    await press(d, 'novie'); await press(d, 'tasks'); await intoTask(d); await press(d, 'made'); await stays(d, clock, '#/agents/more/made', 'out of the task'); await back(from); await stays(d, clock, from, `${how}: out of what she made`);
  });
  // Straight to her, by a link or a notice: never to nothing.
  for (const how of ['bar', 'phone']) for (const hash of ['#/agents', TASK, '#/workspace/novie-computer']) await app({ hash }, async (d) => {
    const clock = hold(d.w); await d.waitFor(() => has(d), { what: 'her bar' }); assert.equal(at(d), hash);
    if (how === 'bar') await press(d, 'back', '#/diary'); else await moves(d, '#/diary', () => { d.w.history.back(); });
    assert.deepEqual([at(d), has(d)], ['#/diary', false], `${how}: ${hash}: ${JSON.stringify(d.w.history.state)} of ${d.w.history.length}`); await stays(d, clock, '#/diary', `${how}: ${hash}`);
  });
  // Pressed twice before the browser has gone, it is one press: never a page too far.
  await app({ hash: '#/code' }, async (d) => {
    const clock = hold(d.w), from = '#/chat', { backToDay, toHers } = await d.ssr('/src/v2/next/steps.ts');
    await press(d, 'classic', from); await press(d, 'novie'); await press(d, 'tasks');
    await moves(d, from, () => { backToDay('#/diary', d.w); backToDay('#/diary', d.w); }); await stays(d, clock, from, 'Back twice');
    await press(d, 'novie'); await press(d, 'tasks'); await intoTask(d);
    await moves(d, '#/agents/more/made', () => { toHers('#/agents', d.w); toHers('#/agents/more/made', d.w); }); await stays(d, clock, '#/agents/more/made', 'the last press counts'); await press(d, 'back', from); await stays(d, clock, from, 'and out');
  });
  // The mark stands in the step itself, so a reload (the watching begins anew) changes nothing.
  await app({ hash: '#/code' }, async (d) => {
    const clock = hold(d.w);
    await press(d, 'novie'); await press(d, 'tasks'); const { watchSteps } = await d.ssr('/src/v2/next/steps.ts'), steps = d.w.history.length; watchSteps('#/diary', d.w)(); assert.equal(d.w.history.length, steps);
    await press(d, 'back', '#/code'); await stays(d, clock, '#/code', 'after a reload');
  });
});

test('the bar turns in its place: Tasks and every button stay, what changes meaning shows both signs for a moment and can be pressed all the while; the focus is where he is', async () => {
  await app({ hash: '#/code' }, async (d) => {
    const bar = () => d.q('[data-next-bar]'), focus = () => d.w.document.activeElement?.dataset?.nextPlace ?? null, slots = () => d.qa('[data-next-bar] > button'), out = () => d.qa('[data-turns="out"]').length;
    // How far the turn has come is the test's to say: 320 ms (Frame.tsx).
    const clock = hold(d.w), pass = (ms) => d.act(async () => { clock.pass(ms); }), go = async (id, to) => { const b = d.q(`[data-next-place="${id}"]`); await d.act(async () => b.focus()); await moves(d, to, () => d.click(b)); };
    assert.equal(out(), 0, 'nothing moves at the first look'); const same = bar(), all = slots(), col = () => slots().map((b) => b.style.gridColumn);
    assert.deepEqual(col(), ['1', '2', '3', '4', '5']); assert.equal(bar().style.getPropertyValue('--n'), '5');
    await go('novie', '#/agents'); assert.deepEqual([out(), slots()[3].querySelector('[data-turns]')], [4, null], 'all but Tasks'); assert.ok(d.qa('[data-turns="out"]').every((x) => x.getAttribute('aria-hidden') === 'true'));
    // Drawn again in the middle of it, it goes on; and a press half way does what is shown.
    const turning = d.qa('[data-turns]'); await pass(160); d.w.dispatchEvent(new d.w.Event('resize')); d.w.dispatchEvent(new d.w.Event('focus')); await d.settle(0); assert.equal(d.qa('[data-turns]').length, turning.length); assert.ok(d.qa('[data-turns]').every((x, i) => x === turning[i]), 'the same signs');
    await moves(d, '#/agents/more/made', () => d.click(d.q('[data-next-place="made"]'))); assert.equal(d.w.location.hash, '#/agents/more/made'); await moves(d, '#/agents', () => d.click(d.q('[data-next-place="agent"]')));
    await pass(159); assert.equal(out(), 4, 'until its time is over'); await pass(1); assert.equal(out(), 0, 'then the old signs are gone'); assert.ok(bar() === same && slots().every((b, i) => b === all[i]), 'the same buttons'); assert.deepEqual([bar().getAttribute('aria-label'), focus(), bar().style.getPropertyValue('--at')], ['Novie', 'agent', '2'], 'her Chat stands where her sign was');
    await go('made', '#/agents/more/made'); await pass(1000); assert.deepEqual([out(), focus(), bar().style.getPropertyValue('--at')], [0, 'made', '1']);
    await go('back', '#/code'); await pass(1000); assert.deepEqual([d.w.location.hash, bar().getAttribute('aria-label'), focus()], ['#/code', 'Noevia', 'code'], 'not on the Diary, which stands where Back was');
    await go('tasks', '#/agents/our-tasks'); await pass(1000); assert.deepEqual([d.w.location.hash, focus(), bar().style.getPropertyValue('--at')], ['#/agents/our-tasks', 'tasks', '3'], 'Tasks stays under the finger');
    await go('back', '#/code'); await pass(1000); assert.equal(d.w.location.hash, '#/code');
  });
  const css = read('src', 'v2', 'next', 'frame.css'), turns = css.slice(css.indexOf('@media (prefers-reduced-motion: no-preference)')); assert.match(turns, /nx-turn-in var/); assert.equal(css.match(/animation: nx-turn/g).length, 2, 'only there, so nothing turns with reduced motion');
});

test('pressed again, an everyday place leads to its own beginning and opens no menu', async () => {
  await app({ hash: '#/code/new' }, async (d) => { await moves(d, '#/agents/more/code', () => d.click(d.q('[data-next-place="code"]'))); assert.equal(d.w.location.hash, '#/agents/more/code'); await d.click(d.q('[data-next-place="code"]')); await quiet(d); assert.deepEqual([d.w.location.hash, d.qa('[data-next-menu][data-open="true"]').length], ['#/agents/more/code', 0]); });
});

test('how high the bar is said to be is always a number, also when the one that kept its place is gone', async () => {
  const watched = new Set(), real = global.ResizeObserver;
  const Watch = class { constructor(f) { this.f = f; } observe(el) { this.el = el; watched.add(this); } unobserve() {} disconnect() { watched.delete(this); } };
  await withDom(server, {}, async (d) => {
    markIt(d.w); global.ResizeObserver = Watch;
    try {
      const { NextBar } = await d.ssr('/src/v2/next/Frame.tsx'), E = d.React.createElement, nav = (ids) => ({ hers: false, bar: ids.map((id) => ({ id, lit: id === 'diary' })) });
      const draw = (ids) => d.mount(E('div', { id: 'around' }, E(NextBar, { nav: nav(ids), onPick() {}, inert: false })));
      await draw([]); const first = [...watched].find((x) => x.el.matches?.('[data-next-bar="kept"]')); assert.ok(first, 'the kept place is measured');
      await draw(['diary', 'classic', 'novie', 'tasks', 'code']); assert.equal([...watched].filter((x) => x.el.matches?.('.nx-bar')).map((x) => x.el.dataset.nextBar).join(), '', 'then the real one, and only that');
      const say = d.q('#around').style.getPropertyValue('--nx-bar'); d.q('#around').style.setProperty('--nx-bar', '71px'); first.f(); assert.equal(d.q('#around').style.getPropertyValue('--nx-bar'), '71px', 'the one that has gone says nothing'); assert.doesNotMatch(say, /NaN/);
    } finally { global.ResizeObserver = real; }
  });
});

test('on an account without Code the everyday phone bar fills the width with 4 equal places; her own bar stays 5 slotted', async () => {
  await withDom(server, {}, async (d) => {
    markIt(d.w);
    const { NextBar } = await d.ssr('/src/v2/next/Frame.tsx'), E = d.React.createElement;
    await d.mount(E(NextBar, { nav: { hers: false, bar: ['diary', 'classic', 'novie', 'tasks'].map((id) => ({ id, lit: id === 'diary' })) }, onPick() {}, inert: false }));
    assert.equal(d.q('[data-next-bar]').style.getPropertyValue('--n'), '4');
    assert.deepEqual(d.qa('[data-next-bar] > button').map((b) => [b.dataset.nextPlace, b.style.gridColumn]), [['diary', '1'], ['classic', '2'], ['novie', '3'], ['tasks', '4']]);
    await d.mount(E(NextBar, { nav: { hers: true, bar: ['back', 'made', 'agent', 'tasks', 'screen'].map((id) => ({ id, lit: id === 'agent' })) }, onPick() {}, inert: false }));
    assert.equal(d.q('[data-next-bar]').style.getPropertyValue('--n'), '5');
    assert.deepEqual(d.qa('[data-next-bar] > button').map((b) => [b.dataset.nextPlace, b.style.gridColumn]), [['back', '1'], ['made', '2'], ['agent', '3'], ['tasks', '4'], ['screen', '5']]);
  });
});

test('the logo is drawn in dots for its width, with a light for what is known: she works, something needs him', async () => {
  const { levelFor, logoInside, dotsOf } = await server.ssrLoadModule('/src/v2/next/logo.ts');
  assert.deepEqual([20, 27, 44, 66, 150].map(levelFor), ['xs', 's', 'm', 'l', 'xl']);
  const counts = ['xs', 's', 'm', 'l', 'xl'].map((l) => dotsOf(l).length); assert.ok(counts.every((n, i) => n > 20 && (i === 0 || n > counts[i - 1])), counts.join());
  for (const l of ['xs', 's', 'm', 'l', 'xl']) {
    assert.ok(dotsOf(l).every((p) => p.x >= 0 && p.x <= 48 && p.y >= 0 && p.y <= 48 && p.r > 0 && p.r <= 3 && p.part <= 2)); assert.equal(logoInside(l).match(/<circle /g).length, counts[['xs', 's', 'm', 'l', 'xl'].indexOf(l)]);
    assert.doesNotMatch(logoInside(l), /nx-lit|NaN|undefined/); for (const on of ['working', 'needs', 'ready']) { const s = logoInside(l, { [on]: true }); assert.deepEqual(s.match(/nx-lit-\w+/g), [`nx-lit-${on}`]); assert.doesNotMatch(s, /NaN|undefined/); }
  }
  await app({}, async (d) => { const logo = d.q('.nx-mark-button .nx-logo'); assert.deepEqual([logo.getAttribute('width'), logo.dataset.lit, logo.getAttribute('aria-hidden')], ['34', undefined, 'true']); assert.equal(d.q('.nx-brand .nx-logo').getAttribute('width'), '32'); });
  await app({ hash: '#/diary' }, async (d) => { assert.equal(d.q('[data-next-place="novie"] .nx-logo').getAttribute('width'), '27'); });
});
