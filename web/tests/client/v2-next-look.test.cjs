'use strict';
// The look of the next front end (src/v2/next/look.css, and its tokens in tokens.css): it exists only under html[data-front="next"], so today's app can't change by it;
// blur, stacking and fixed places live in tokens.css; its layers are the ones whose contrast v2-see-through.test.cjs measures for Tinted; and "ready" never looks like "needs you".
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
const value = (sel, prop) => { let v = null; tokens.walkRules((r) => { if (r.selector === sel && r.parent.type === 'root') r.each((d) => { if (d.type === 'decl' && d.prop === prop) v = d.value; }); }); return v?.replace(/\s+/g, ' ') ?? null; };
test('its layers are Tinted\'s own, dark and light, so what is measured there holds here', () => {
  for (const theme of ['', '[data-theme="light"]']) for (const layer of ['base', 'card', 'pane', 'top', 'me', 'on', 'on2', 'on-pane', 'on2-pane', 'go', ...(theme ? [] : ['btn-main'])]) {
    const tinted = value(`:root[data-transparency="tinted"]${theme}`, `--tint-${layer}`), next = value(`html[data-front="next"]${theme}`, `--nx-${layer}`);
    assert.ok(tinted && next, `${theme} ${layer}`); assert.equal(next, tinted.replaceAll('--tint-', '--nx-'), `${theme} ${layer}`);
  }
  for (const c of ['c1', 'c2', 'c3']) assert.equal(value('html[data-front="next"]', `--nx-${c}`), `color-mix(in oklab, var(--nx-base) ${value(':root[data-transparency="tinted"]', `--tint-${c}-pct`)}, transparent)`);
});

test('"ready" has a light of its own, worked out on the layer, and it lies under the words', () => {
  assert.equal(value('html[data-front="next"]', '--nx-state-wash'), null, 'on the root it would keep the root\'s yellow');
  const both = 'html[data-front="next"] :is(.nx-card-needs, .nx-card-ready, .nx-box-asks)';
  assert.match(value(`${both}::before`, '--nx-state-wash'), /var\(--nx-state-colour\)/); assert.equal(value(`${both}::before`, 'z-index'), '-1'); assert.equal(value(both, 'isolation'), 'isolate');
  assert.equal(value('html[data-front="next"] .nx-card-ready::before', '--nx-state-colour'), 'var(--success)');
});

test('the row chosen with the arrow keys has the ground of the active place in the menu, and a ring that is 3 to 1 on every preset, dark and light', () => {
  const { rootVars, resolve, contrastOf, over } = require('./css-color-eval.cjs'), row = 'html[data-front="next"] .nx-row[aria-selected="true"]::before';
  let menu = null; look.walkRules((r) => { if (r.selector === 'html[data-front="next"] .nx-nav-item[aria-current="page"]') r.walkDecls('background', (d) => { menu = d.value; }); });
  assert.equal(menu, 'var(--nx-on2)'); assert.equal(value(row, 'background'), menu); assert.equal(value(row, 'outline'), null, 'under the mouse the ground only');
  assert.equal(value('html[data-front="next"] .nx-row[aria-selected="true"]:not(:hover)::before', 'outline'), '2px solid var(--accent)');
  let forced = null; tokens.walkAtRules('media', (m) => { if (/forced-colors: active/.test(m.params)) m.walkRules((r) => { if (r.selector === row) r.walkDecls('outline', (d) => { forced = d.value; }); }); }); assert.equal(forced, '2px solid Highlight', 'in high contrast always');
  const src = fs.readFileSync(path.join(V2, 'shell', 'theme.ts'), 'utf8'), from = src.indexOf('export const PRESETS'), presets = [...src.slice(from, src.indexOf('] as const;', from)).matchAll(/id: '([a-z]+)'/g)].map((m) => m[1]); assert.ok(presets.length >= 10);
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
  const sel = 'html[data-front="next"] :is(.top, [data-diary-talk] > .run-foot, .nt .nt-foot-run, .nx-box .composer)', found = []; tokens.walkRules((r) => { if (r.selector === sel) found.push(r); });
  assert.equal(found.length, 1); assert.equal(found[0].parent.params, 'not (forced-colors: active)');
  const has = {}; found[0].each((d) => { assert.ok(d.important, d.prop); has[d.prop] = d.value; });
  assert.deepEqual(has, { 'border-color': 'transparent', background: 'none', 'box-shadow': 'none', '-webkit-backdrop-filter': 'none', 'backdrop-filter': 'none' });
});
