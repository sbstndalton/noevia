'use strict';
// A chart card is drawn for the width it has (it was at least 480 px wide, so a phone showed half of it), and code shows the signs that were typed
// ("!=" and "==" were joined by the font). The browser proof is qa/v2-live-cards.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const chart = (labels, over = {}) => ({ type: 'chart', kind: 'bar', xLabel: 'Season', yLabel: 'Visitors', points: labels.map((label, i) => ({ label, value: 1000 + i * 900 })), ...over });
/** The chart's drawing in a card whose inside is `width` px. */
async function drawn(node, width, look) {
  await withDom(server, {}, async (d) => {
    Object.defineProperty(d.w.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => width });
    const { GenUi } = await d.ssr('/src/v2/genui/Renderer.tsx');
    const { textWidth } = await d.ssr('/src/v2/genui/flow.ts');
    await d.mount(d.React.createElement(GenUi, { uiId: 'ui_t', spec: { v: 1, nodes: [node] }, fallback: 'x', onAnswer: async () => 'sent' }));
    await d.settle(30);
    look(d.q('svg[role="img"]'), textWidth);
  });
}

test('a chart is as wide as its card, up to 576 px, and every one of four bars keeps its name', async () => {
  for (const [room, width] of [[256, 256], [329, 329], [560, 560], [900, 576]]) {
    await drawn(chart(['Early spring', 'Summer', 'Autumn holidays', 'Winter']), room, (svg, textWidth) => {
      assert.equal(Number(svg.getAttribute('width')), width, `${room} px`);
      assert.equal(svg.getAttribute('viewBox'), `0 0 ${width} 240`, 'letters keep their size');
      assert.equal(svg.parentElement.getAttribute('tabindex'), null, 'nothing to scroll, so no stop for the keyboard');
      const names = [...svg.querySelectorAll('[data-genui-point]')];
      const spots = [...new Set(names.map((n) => Number(n.getAttribute('x'))))];
      assert.equal(spots.length, 4);
      const step = spots[1] - spots[0];
      for (const n of names) assert.ok(textWidth(n.textContent, 13) <= step, `"${n.textContent}" stays under its bar at ${room}`);
      assert.ok(names.some((n) => n.textContent === 'Summer'));
      for (const r of svg.querySelectorAll('rect')) assert.ok(Number(r.getAttribute('x')) >= 0 && Number(r.getAttribute('x')) + Number(r.getAttribute('width')) <= width);
    });
  }
});

test('forty points fit a phone too: bars apart from each other, names that do not touch', async () => {
  await drawn(chart(Array.from({ length: 40 }, (_, i) => `Day ${i + 1}`)), 256, (svg, textWidth) => {
    const bars = [...svg.querySelectorAll('rect')].map((r) => [Number(r.getAttribute('x')), Number(r.getAttribute('width'))]);
    assert.equal(bars.length, 40);
    bars.slice(1).forEach(([x], i) => assert.ok(x > bars[i][0] + bars[i][1], `bar ${i + 2} stands free`));
    const names = [...svg.querySelectorAll('[data-genui-point]')].map((n) => [Number(n.getAttribute('x')), textWidth(n.textContent, 13)]);
    assert.ok(names.length >= 4);
    names.slice(1).forEach(([x, w], i) => assert.ok(x - w / 2 >= names[i][0] + names[i][1] / 2 || names[i][0] === x));
  });
});

test('very large text: the drawing keeps a readable size, and then it says that it scrolls', async () => {
  await withDom(server, {}, async (d) => {
    Object.defineProperty(d.w.HTMLElement.prototype, 'clientWidth', { configurable: true, get: () => 256 });
    d.w.document.documentElement.style.fontSize = '32px';
    const { GenUi } = await d.ssr('/src/v2/genui/Renderer.tsx');
    await d.mount(d.React.createElement(GenUi, { uiId: 'ui_t', spec: { v: 1, nodes: [chart(['A', 'B'], { title: 'Two' })] }, fallback: 'x', onAnswer: async () => 'sent' }));
    await d.settle(30);
    const svg = d.q('svg[role="img"]');
    assert.equal(Number(svg.getAttribute('width')), 400);
    assert.equal(svg.parentElement.getAttribute('tabindex'), '0');
    assert.match(svg.parentElement.getAttribute('aria-label'), /^Two \(scrolls/);
  });
});

test('the name under a bar: whole, in two lines, or cut with "…", never a broken word', async () => {
  const { pointLabel } = await server.ssrLoadModule('/src/v2/genui/flow.ts');
  assert.deepEqual(pointLabel('Q4', 46), ['Q4']);
  assert.deepEqual(pointLabel('Early spring', 60), ['Early', 'spring']);
  assert.match(pointLabel('Donnerstag', 46).join('|'), /^Do[a-z]+…$/);
  assert.match(pointLabel('one two six ten more', 46)[1], /…$/);
});

test('code is never joined by the font: everywhere the code font is used, and in the cards that ask for a yes', () => {
  const dir = path.join(__dirname, '..', '..', 'src/v2');
  const rule = /:is\(([^)]*)\) \{ font-variant-ligatures: none \}/.exec(fs.readFileSync(path.join(dir, 'fonts.css'), 'utf8'));
  assert.ok(rule);
  const off = rule[1].split(',').map((s) => s.trim());
  for (const s of ['code', 'pre', '.font-mono', '.md-code-bar', '.approval-args', '.nt-command', '.xterm', '[data-approval]', '[data-question]']) assert.ok(off.includes(s), s);
  // Every rule that sets the code font is on that list (a colour field and a key's label hold no code).
  const css = fs.readdirSync(dir, { recursive: true }).filter((f) => String(f).endsWith('.css')).map((f) => fs.readFileSync(path.join(dir, String(f)), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')).join('\n');
  const users = [...css.matchAll(/([^{};]+)\{[^{}]*font(?:-family)?:[^;{}]*var\(--(?:font-mono|mono-font)\)/g)].map((m) => m[1].trim());
  assert.ok(users.length >= 7, `${users.length} rules with the code font`);
  const missed = users.filter((u) => !/^\.ap-hex$|kbd|palette|rail|chip/.test(u) && !off.some((s) => new RegExp(`(^|[\\s,>(])${s.replace(/[.[\]]/g, '\\$&')}(?![\\w-])`).test(u)));
  assert.deepEqual(missed, []);
});
