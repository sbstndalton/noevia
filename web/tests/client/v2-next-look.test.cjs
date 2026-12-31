'use strict';
// The look of the next front end (src/v2/next/look.css, and its tokens in tokens.css): it exists only under html[data-front="next"], so today's app can't change by it;
// blur, stacking and fixed places live in tokens.css; its layers are the concept's own (version 61, data-g=d), mixed in srgb as there, and words on them are measured here; and "ready" never looks like "needs you".
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const postcss = require('postcss');
const V2 = path.join(__dirname, '..', '..', 'src', 'v2');
const read = (f) => postcss.parse(fs.readFileSync(path.join(V2, f), 'utf8'));
const look = read('next/look.css'), tokens = read('tokens.css'), NEXT = /^html\[data-front="next"\]/;
/** A nested rule stands under its parent's selector. */
const whole = (r) => { let s = r.selectors; for (let p = r.parent; p; p = p.parent) if (p.type === 'rule') s = p.selectors.flatMap((a) => s.map((b) => (b.includes('&') ? b.replaceAll('&', a) : `${a} ${b}`))); return s; };
/** The words of a comment and of a string are no rule. */
const rules = (sheet) => { const all = []; sheet.walkRules((r) => { if (r.parent.name !== 'keyframes') all.push({ r, sels: whole(r) }); }); return all; };

test('nothing of it applies without html[data-front="next"]', () => {
  const all = rules(look); assert.ok(all.length > 60, `${all.length} rules`);
  for (const { sels } of all) for (const s of sels) assert.match(s, NEXT, `look.css: ${s}`);
  let seen = 0;
  for (const { r, sels } of rules(tokens)) {
    const own = sels.some((s) => /\.nx-|data-front/.test(s)) || r.nodes.some((d) => d.type === 'decl' && d.prop.startsWith('--nx-'));
    if (own) { seen += 1; for (const s of sels) assert.match(s, NEXT, `tokens.css: ${s}`); } else r.walkDecls((d) => assert.doesNotMatch(d.value, /var\(--nx-/, `${r.selector}: ${d}`));
  }
  assert.ok(seen > 15, `${seen} rules in tokens.css`);
});

test('look.css has no blur, no stacking, no fixed place and no colour of its own', () => {
  look.walkDecls((d) => {
    assert.doesNotMatch(d.prop, /backdrop-filter|^z-index$|^filter$/, String(d));
    assert.ok(!(d.prop === 'position' && d.value === 'fixed'), String(d));
    assert.doesNotMatch(d.value, /#[0-9a-f]{3,8}\b|\b(rgb|hsl|oklch|oklab)a?\(|blur\(/i, String(d));
  });
});

/** The value of `prop` in the rule with exactly this selector. */
const value = (sel, prop) => { let v = null; tokens.walkRules((r) => { if (r.selector.replace(/\s+/g, ' ') === sel && r.parent.type === 'root') r.each((d) => { if (d.type === 'decl' && d.prop === prop) v = d.value; }); }); return v?.replace(/\s+/g, ' ') ?? null; };
/** Only burgundy, the default, has the concept's 74 % of the accent on its main button; every other colour has the 46 % the concept gives them. */
const BURGUNDY = 'html[data-front="next"][data-theme="dark"]:is(:not([data-preset]):not([data-custom]), [data-preset="burgundy"])';
/** What holds on the root of the next front end for one theme and preset: today's colours, and over them its own rules in their order. */
const nextVars = (mode, preset) => {
  const vars = require('./css-color-eval.cjs').rootVars({ mode, oled: mode === 'dark', preset }), at = 'html[data-front="next"]', add = (sel) => tokens.walkRules((r) => { if (r.parent.type === 'root' && r.selector === sel) r.each((d) => { if (d.type === 'decl' && d.prop.startsWith('--')) vars[d.prop] = d.value.replace(/\s+/g, ' '); }); });
  add(at); if (mode === 'dark' && preset === 'burgundy') add(BURGUNDY); if (mode === 'light') add(`${at}[data-theme="light"]`);
  return vars;
};
const presetIds = () => { const src = fs.readFileSync(path.join(V2, 'shell', 'theme.ts'), 'utf8'), from = src.indexOf('export const PRESETS'), ids = [...src.slice(from, src.indexOf('] as const;', from)).matchAll(/id: '([a-z]+)'/g)].map((m) => m[1]); assert.ok(ids.length >= 10); return ids; };

test('its layers are the concept\'s, value by value, and nothing of it is mixed in another colour space', () => {
  const { resolve } = require('./css-color-eval.cjs'), vars = nextVars('dark', 'burgundy'), is = (name) => { const c = resolve(`var(--nx-${name})`, vars); return [...c.rgb.map(Math.round), Math.round(c.alpha * 1000) / 1000]; };
  // Worked out by hand from noevia-look.css: --surface #290c13, --accent #df7b90, on the pure black page.
  assert.deepEqual({ base: is('base'), go: is('go'), c1: is('c1')[3], c2: is('c2')[3], c3: is('c3')[3], on: is('on')[3], on2: is('on2')[3], pane: is('on-pane')[3], pane2: is('on2-pane')[3], hi: is('hi')[3], rim: is('rim')[3] },
    { base: [19, 6, 9, 1], go: [165, 91, 107, 1], c1: 0.48, c2: 0.68, c3: 0.82, on: 0.12, on2: 0.2, pane: 0.045, pane2: 0.13, hi: 0.3, rim: 0.13 });
  for (const { r, sels } of rules(tokens)) if (sels.every((s) => NEXT.test(s))) r.walkDecls((d) => { if (d.prop.startsWith('--nx-')) assert.doesNotMatch(d.value, /in oklab/, `${r.selector}: ${d.prop}`); });
});

test('the main button has the concept\'s share of the accent: 74 % on burgundy, 46 % on every other colour, 50 % in white on light', () => {
  assert.equal(value('html[data-front="next"]', '--nx-go'), 'color-mix(in srgb, var(--accent) 46%, #000000)'); assert.equal(value(BURGUNDY, '--nx-go'), 'color-mix(in srgb, var(--accent) 74%, #000000)'); assert.equal(value('html[data-front="next"][data-theme="light"]', '--nx-go'), 'color-mix(in srgb, var(--accent) 50%, #ffffff)');
});

test('yellow and green are the theme\'s own on every layer, not paler; only red keeps its lift', () => {
  let seen = 0; for (const { r, sels } of rules(tokens)) if (sels.every((x) => NEXT.test(x))) r.each((d) => { if (['--warning', '--success'].includes(d.prop)) { seen += 1; assert.equal(d.value, 'inherit', `${r.selector}: ${d}`); } });
  assert.ok(seen >= 2, 'today\'s lift is taken back for the parts that stand in it');
});

test('words on every layer are 4.5 to 1 over the page, on every preset, dark and light', () => {
  const { resolve, over, contrastOf } = require('./css-color-eval.cjs'), low = [];
  const top = (v) => { let depth = 0, cur = ''; const out = []; for (const ch of v) { if (ch === '(') depth += 1; if (ch === ')') depth -= 1; if (ch === ',' && !depth) { out.push(cur.trim()); cur = ''; } else cur += ch; } return [...out, cur.trim()]; };
  /** A background over a ground: at its first and at its last colour stop, bottom layer first. */
  const painted = (value, vars, ground) => [0, 1].map((end) => top(value).reverse().reduce((g, layer) => { const m = /^linear-gradient\((.*)\)$/s.exec(layer), stops = m ? top(m[1]).filter((x) => !/deg$/.test(x)) : [layer]; return over(resolve(stops[end ? stops.length - 1 : 0], vars), g); }, ground));
  for (const mode of ['dark', 'light']) for (const preset of presetIds()) {
    const vars = nextVars(mode, preset), page = resolve('var(--bg)', vars), on = (layer, ground) => painted(vars[`--nx-${layer}`], vars, ground);
    const look = (what, grounds, words) => { for (const w of words) for (const g of grounds) { const ink = resolve(`var(--${w})`, vars), n = contrastOf(over(ink, g), g); if (n < 4.5) low.push(`${mode}/${preset}: ${w} on ${what} ${n.toFixed(2)}`); } };
    const card = on('card', page), pane = on('pane', page), menu = on('top', page);
    look('the page', [page], ['text', 'text-muted', 'warning', 'success']); look('a card', card, ['text', 'nx-group-meta', 'text-muted', 'warning', 'success']); look('the box or bar', pane, ['text', 'nx-placeholder', 'nx-ask-muted', 'text-muted', 'warning']); look('the menu', menu, ['text', 'nx-menu-muted']);
    look('his bubble', on('me', page), ['text']); look('the main button in the box', pane.flatMap((g) => on('btn-main', g)), ['text']); look('the main button on a card', card.flatMap((g) => on('btn-main', g)), ['text']);
    look('a chip', [page, ...card].map((g) => over(resolve('var(--nx-on)', vars), g)), ['text']); look('the open place', pane.map((g) => over(resolve('var(--nx-on2-pane)', vars), g)), ['text']);
  }
  assert.deepEqual([...new Set(low)], []);
});

test('what stands in it from today\'s app is painted with its layers: every --tint- that is painted is its --nx- twin, stronger than any choice, and none reads back', () => {
  const at = 'html[data-front="next"][data-transparency="tinted"]:root:root';
  for (const n of ['base', 'go', 'card', 'pane', 'top', 'me', 'btn-main', 'on', 'on2', 'on-pane', 'on2-pane', 'line', 'edge', 'drop', 'filter-pane', 'filter-top']) assert.equal(value(at, `--tint-${n}`), `var(--nx-${n})`, n);
  const strength = (s) => (s.match(/\[|:root/g) ?? []).length; // attributes and :root count the same
  for (const { r, sels } of rules(tokens)) if (r.nodes.some((d) => d.prop?.startsWith('--tint-'))) for (const s of sels) if (!s.startsWith(at.slice(0, 24))) assert.ok(strength(s) < strength(at) + 1 && !/^html/.test(s), s);
  tokens.walkDecls(/^--nx-/, (d) => assert.doesNotMatch(d.value, /--tint-/, String(d)));
});

test('"ready" has a light of its own, worked out on the layer, and it lies under the words', () => {
  assert.equal(value('html[data-front="next"]', '--nx-state-wash'), null, 'on the root it would keep the root\'s yellow');
  const both = 'html[data-front="next"] :is(.nx-card-needs, .nx-card-ready, .nx-box)', pool = 'html[data-front="next"] :is(.nx-card-needs, .nx-card-ready, .nx-box)::before, html[data-front="next"] .nx-wash::after';
  assert.match(value(pool, '--nx-state-wash'), /var\(--nx-state-colour\)/); assert.equal(value(pool, 'z-index'), '-1'); assert.equal(value(both.replace('.nx-box)', '.nx-box, .nx-wash)'), 'isolation'), 'isolate');
  assert.equal(value('html[data-front="next"] .nx-card-ready::before, html[data-front="next"] .nx-wash-ready::after', '--nx-state-colour'), 'var(--success)');
});

test('the row chosen with the arrow keys has the ground of the active place in the menu, and a ring that is 3 to 1 on every preset, dark and light', () => {
  const { rootVars, resolve, contrastOf, over } = require('./css-color-eval.cjs'), row = 'html[data-front="next"] .nx-row[aria-selected="true"]::before';
  let menu = null; read('next/frame.css').walkRules((r) => { if (r.selector === '.nx-line[aria-current]') r.walkDecls('background', (d) => { menu = d.value; }); });
  assert.equal(menu, 'var(--nx-on2)'); assert.equal(value(row, 'background'), menu); assert.equal(value(row, 'outline'), null, 'under the mouse the ground only');
  assert.equal(value('html[data-front="next"] .nx-row[aria-selected="true"]:not(:hover)::before', 'outline'), '2px solid var(--accent)');
  let forced = null; tokens.walkAtRules('media', (m) => { if (/forced-colors: active/.test(m.params)) m.walkRules((r) => { if (r.selector === row) r.walkDecls('outline', (d) => { forced = d.value; }); }); }); assert.equal(forced, '2px solid Highlight', 'in high contrast always');
  const presets = presetIds();
  for (const preset of presets) for (const [mode, oled] of [['dark', true], ['dark', false], ['light', false]]) {
    const vars = rootVars({ mode, oled, preset }), page = resolve('var(--bg)', vars), chosen = over(resolve(value(`html[data-front="next"]${mode === 'light' ? '[data-theme="light"]' : ''}`, '--nx-on2'), vars), page);
    for (const [on, ground] of [['the page', page], ['a card', resolve('var(--surface)', vars)], ['its own ground', chosen]]) { const is = contrastOf(resolve('var(--accent)', vars), ground); assert.ok(is >= 3, `${mode}${oled ? ' black' : ''}/${preset}: ring on ${on} ${is.toFixed(2)}`); }
  }
});

test('a row that was just brought back has a light for 4 s that only fades; with reduced motion it is there and then gone', () => {
  const at = '.nx-row[data-restored]::after', frames = {}; tokens.walkAtRules('keyframes', (k) => { if (k.params.startsWith('nx-restored')) { frames[k.params] = new Set(); k.walkDecls((d) => frames[k.params].add(d.prop)); } });
  assert.deepEqual(Object.fromEntries(Object.entries(frames).map(([k, v]) => [k, [...v]])), { 'nx-restored': ['opacity'], 'nx-restored-still': ['opacity'] }, 'nothing moves');
  assert.equal(value(`html[data-front="next"] ${at}`, 'animation'), 'nx-restored 4s var(--ease-standard)'); assert.equal(value(`html[data-front="next"] ${at}`, 'opacity'), '0', 'gone afterwards');
  let still = null; tokens.walkAtRules('media', (m) => { if (/prefers-reduced-motion: reduce/.test(m.params)) m.walkRules((r) => { if (r.selector.endsWith(at)) r.walkDecls('animation', (d) => { still = d.value; }); }); });
  for (const v of [still, value(`html[data-front="next"][data-motion="reduce"] ${at}`, 'animation')]) assert.equal(v, 'nx-restored-still 4s step-end');
});

test('the header, the feet of the talks and the field in a message box have no ground and no blur, whatever is chosen; high contrast keeps its own', () => {
  const sel = 'html[data-front="next"] :is(.top, [data-diary-talk] > .run-foot, .nt .nt-foot-run, .nxt .run-foot, .nx-foot, .nx-box .composer)', found = []; tokens.walkRules((r) => { if (r.selector === sel) found.push(r); });
  assert.equal(found.length, 1); assert.equal(found[0].parent.params, 'not (forced-colors: active)');
  const has = {}; found[0].each((d) => { assert.ok(d.important, d.prop); has[d.prop] = d.value; });
  assert.deepEqual(has, { 'border-color': 'transparent', background: 'none', 'box-shadow': 'none', '-webkit-backdrop-filter': 'none', 'backdrop-filter': 'none' });
});

test('the foot of the chat with a model covers the words beneath it with the page\'s plain ground, and is no second slab', () => {
  const found = []; tokens.walkRules((r) => { if (r.selector === 'html[data-front="next"] :is(.run-foot:not([data-diary-talk] > *):has(> .dock), [data-home-docked] .home-box)') found.push(r); });
  assert.equal(found.length, 1); const has = {}; found[0].each((d) => { assert.ok(d.important, d.prop); has[d.prop] = d.value; });
  assert.deepEqual(has, { 'border-color': 'transparent', background: 'var(--bg)', 'box-shadow': 'none', '-webkit-backdrop-filter': 'none', 'backdrop-filter': 'none' });
});

test('Transparency has four columns only where there is a fourth choice: today\'s page keeps its three', () => {
  const found = []; tokens.walkRules((r) => { if (/data-ap="transparency"/.test(r.selector)) found.push(r.selector); });
  assert.deepEqual([...new Set(found)], ['[data-ap="transparency"] .ap-three:has([data-transparency-choice="tinted"])']);
});

test('no pseudo-element stands inside :is() or :where(): a browser drops such a rule without a word', () => {
  for (const [file, sheet] of [['look.css', look], ['tokens.css', tokens], ['frame.css', read('next/frame.css')]]) sheet.walkRules((r) => /data-front|nx-/.test(r.selector) && assert.doesNotMatch(r.selector, /:(?:is|where)\([^()]*::/, `${file}: ${r.selector}`));
});
