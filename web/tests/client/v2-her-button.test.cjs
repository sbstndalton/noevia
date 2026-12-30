'use strict';
// One set of buttons on every page of Novie's in the new look (src/v2/components/HerButton.tsx), and nobody styles one of their own.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

const V2 = path.join(__dirname, '../../src/v2');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

/** The new look's own files by name, whether they use the buttons yet or not. A file that uses them belongs to it too. */
const NEW_LOOK = /^(?:shell\/(?:HeaderEnd|OneNav)|surfaces\/(?:NovieTask|NovieOverview|NovieMade|NovieVoice)\w*)\.tsx$/;
/** Files with buttons from before beside the new ones, each with the reason. It gets shorter, never longer. */
const STILL_OLD = {
  'shell/MenuButton.tsx': 'today\'s look has its own menu button until the old navigation goes',
  'surfaces/NovieChat.tsx': 'her question: Allow and Deny keep their own guarded parts',
  'surfaces/NovieMade.tsx': 'the file cards stand in today\'s talk too, and keep its buttons until the old look goes',
};
/** What makes a button of one's own in a file of the new look. */
function ownButtons(src) {
  const code = src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
  const found = [];
  // To the tag's end: `=>` and braces inside it are not one.
  for (const m of code.matchAll(/<button\b/g)) {
    let depth = 0, i = m.index;
    for (; i < code.length; i += 1) { const c = code[i]; if (c === '{') depth += 1; else if (c === '}') depth -= 1; else if (c === '>' && depth === 0) break; }
    if (!/\sdata-row(?:=|\s|\/|$)/.test(code.slice(m.index, i))) found.push('a <button> of its own');
  }
  if (/<Button\b|\bbuttonVariants\b/.test(code)) found.push('the old Button');
  if (/["'`\s](?:btn|icon-btn|hb)["'`\s]/.test(code)) found.push('a button\'s class');
  if (/role=["']button["']/.test(code)) found.push('something that only says it is a button');
  return found;
}
function* files(dir, ext) { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { const p = path.join(dir, e.name); if (e.isDirectory()) yield* files(p, ext); else if (e.name.endsWith(ext)) yield p; } }
const named = (p) => path.relative(V2, p).split(path.sep).join('/');

/** Its stylesheets. */
const NEW_CSS = /^(?:components\/her-button|shell\/one-nav|surfaces\/novie-(?:task|overview|voice)[\w-]*)\.css$/;
/** A stylesheet without its comments and without what only a device gets that asks for more contrast or draws in its own colours. */
function ordinary(css) {
  let out = css.replace(/\/\*[\s\S]*?\*\//g, '');
  for (let m; (m = /@media[^{]*(?:prefers-contrast:\s*more|forced-colors:\s*active)[^{]*\{/.exec(out));) {
    let depth = 1, i = m.index + m[0].length;
    for (; i < out.length && depth; i += 1) { if (out[i] === '{') depth += 1; else if (out[i] === '}') depth -= 1; }
    out = out.slice(0, m.index) + out.slice(i);
  }
  return out;
}
/** Lines round or between things (the owner, 29 Dec 2026: no outlines). The focus mark is the one that stays. */
function linesIn(css) {
  const found = [], none = /^(?:0(?:px|rem)?|none|transparent|inherit|unset)(?:\s*!important)?$/;
  for (const [, selector, body] of ordinary(css).matchAll(/([^{}]*)\{([^{}]*)\}/g)) for (const part of body.split(';')) {
    const [name, ...rest] = part.split(':'), prop = name.trim(), value = rest.join(':').trim();
    if (!value || none.test(value)) continue;
    const says = `${selector.trim()} { ${prop}: ${value} }`;
    if (/^border(?!-(?:[\w-]*radius|spacing|collapse)$)/.test(prop)) found.push(says);
    else if (/^outline(?!-offset$)/.test(prop) && !/:focus/.test(selector)) found.push(says);
    // A shadow with no blur is a line: a ring, or a hair under something.
    else if (prop === 'box-shadow' && value.split(/,(?![^(]*\))/).some((x) => { const n = x.replace(/[\w-]+\([^)]*\)/g, '').match(/-?[\d.]+(?:px|rem|em)?(?![\w%])/g) ?? []; return n.length >= 2 && !parseFloat(n[2] ?? '0'); })) found.push(says);
  }
  return found;
}
/** Values of its own in a stylesheet: every one stands in look.css. Nothing, everything, a half and the 1px of what is hidden from view are no values of the look. */
function valuesIn(css) {
  const found = [];
  for (const [, selector, body] of ordinary(css).matchAll(/([^{}]*)\{([^{}]*)\}/g)) for (const part of body.split(';')) {
    const [name, ...rest] = part.split(':'), prop = name.trim(), value = rest.join(':').trim();
    if (!value) continue;
    const bare = value.replace(/var\(\s*--[\w-]+\s*\)/g, ' ');
    const own = [...bare.matchAll(/(?<![\w.#-])-?(?:\d+\.?\d*|\.\d+)(rem|em|px|%|m?s|v[whib]|dvh|svh|ch|deg|fr)(?![\w%])/g)].map((m) => m[0]).filter((x) => parseFloat(x) !== 0 && !['100%', '50%', '1fr', '1px'].includes(x));
    const plain = /^(?:font-weight|line-height|opacity|letter-spacing)$/.test(prop) && /^-?[\d.]+$/.test(value) && !['0', '1'].includes(value);
    if (own.length || plain || /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch|color-mix)\(/i.test(bare)) found.push(`${selector.trim()} { ${prop}: ${value} }`);
    // A theme's or the app's own size is a value too: it goes through look.css, where the loop can change it.
    else if (/var\(\s*--(?:sp-|fs-|text-(?:xs|sm|base|lg)|radius-(?!look-)|dur-|ease-|field|surface|elevated|selected|hover)/.test(value)) found.push(`${selector.trim()} { ${prop}: ${value} }`);
  }
  return found;
}
/** The same in classes. */
const lineClasses = (src) => [...src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '').matchAll(/["'`\s]((?:[\w-]+:)*(?:border|divide|ring|outline)(?:-[\w-]+)?)(?=["'`\s])/g)].map((m) => m[1])
  .filter((c) => !/(?:^|:)(?:focus|focus-visible|contrast-more|forced-colors):/.test(c) && !/(?:border|divide|ring|outline)-(?:0|none|transparent|hidden)$/.test(c) && /(?:^|:)(?:border(?:-[trblxyse])?|divide-[xy]|ring|outline)(?:-|$)/.test(c));

test('no page of the new look has a button of its own, draws an outline, or holds a value of the look', () => {
  for (const p of files(V2, '.tsx')) {
    const name = named(p), src = fs.readFileSync(p, 'utf8');
    if (name === 'components/HerButton.tsx' || !(NEW_LOOK.test(name) || /from '[^']*\/HerButton'/.test(src))) continue;
    if (STILL_OLD[name]) continue;
    assert.deepEqual(ownButtons(src), [], `${name}: use HerButton (or data-row on a row that opens something)`);
    assert.deepEqual(lineClasses(src), [], `${name}: no outlines; tone, space or weight instead`);
  }
  for (const p of files(V2, '.css')) if (NEW_CSS.test(named(p))) assert.deepEqual(linesIn(fs.readFileSync(p, 'utf8')), [], `${named(p)}: no outlines; tone, space or weight instead`);
  for (const p of files(V2, '.css')) if (NEW_CSS.test(named(p))) assert.deepEqual(valuesIn(fs.readFileSync(p, 'utf8')), [], `${named(p)}: every value of the new look stands in look.css`);
  for (const name of Object.keys(STILL_OLD)) assert.ok(ownButtons(fs.readFileSync(path.join(V2, name), 'utf8')).length > 0, `${name} has no older button any more: take it off the list`);
  for (const p of files(V2, '.css')) if (named(p) !== 'components/her-button.css') assert.doesNotMatch(fs.readFileSync(p, 'utf8'), /\.hb\b|\.hb-/, `${named(p)} styles HerButton: only her-button.css does`);
});

test('the check sees every way to make one\'s own, and leaves a row alone', () => {
  for (const own of ['<button type="button" onClick={() => go()}>Stop</button>', '<button\n  className="x"\n>', '<Button variant="brand">Start</Button>', '<a className={buttonVariants({})} />', '<a className="btn ink">', '<span role="button" tabIndex={0}>', '<div className="hb">',
    '<button onClick={() => { say("data-row"); }}>', '<button aria-label="no data-rows">']) {
    assert.ok(ownButtons(own).length > 0, own);
  }
  for (const fine of ['<HerButton kind="pill" onClick={stop}>Stop</HerButton>', '<button type="button" data-row="" onClick={() => open(id)}>', '<button data-row={id} className="row">', '// <button> in words', '/* <Button> */', '<a href="#/diary" data-row="">']) {
    assert.deepEqual(ownButtons(fine), [], fine);
  }
});

test('the check sees a line however it is drawn, and leaves the focus mark and a device\'s own wish alone', () => {
  for (const line of ['.a { border: 1px solid var(--border) }', '.a { color: red; border-top: 1px solid }', '.a { border-inline-end: 2px dotted var(--x) }', '.a { border-width: 1px }', '.a { outline: 1px solid var(--border) }', '.a { box-shadow: 0 0 0 1px var(--border) }',
    '.a { box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--text) 10%, transparent) }', '.a { box-shadow: 0 1px var(--border) }', '.a { box-shadow: 0 8px 24px var(--x), 0 0 0 1px var(--y) }', '@media (max-width: 767px) { .a { border-bottom: 1px solid } }', '@media (forced-colors: active) { .b { border: 1px solid } } .a { border: 1px solid }']) {
    assert.equal(linesIn(line).length, 1, line);
  }
  for (const fine of ['.a { border: 0 }', '.a { border-radius: 1rem }', '.a { border-color: transparent }', '.a { outline: none }', '.a:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px }', '.a { box-shadow: 0 8px 24px var(--x) }', '.a { box-shadow: none }', '/* border: 1px solid */',
    '@media (prefers-contrast: more) { .a { box-shadow: inset 0 0 0 1px } .b { border: 1px solid } }', '@media (forced-colors: active) { .a { border: 1px solid } }']) {
    assert.deepEqual(linesIn(fine), [], fine);
  }
  for (const line of ['className="flex border p-2"', 'className="border-t border-border"', "cn('ring-1', x)", 'className="divide-y"', 'className="md:border-b"']) assert.ok(lineClasses(line).length > 0, line);
  for (const fine of ['className="border-0 rounded-lg"', 'className="focus-visible:ring-2"', 'className="outline-none"', '// border', 'className="truncate"']) assert.deepEqual(lineClasses(fine), [], fine);
});

test('the check sees a value that belongs in look.css', () => {
  for (const own of ['.a { gap: .5rem }', '.a { padding: 0 12px }', '.a { background: #241d20 }', '.a { color: color-mix(in srgb, var(--text) 7%, var(--bg)) }', '.a { font-weight: 600 }', '.a { line-height: 1.25 }', '.a { transition: opacity 150ms var(--look-ease) }', '.a { width: calc(100% - 2rem) }',
    '.a { gap: var(--sp-2) }', '.a { background: var(--field) }', '.a { border-radius: var(--radius-lg) }', '@media (max-width: 767px) { .a { height: 3rem } }']) assert.equal(valuesIn(own).length, 1, own);
  for (const fine of ['.a { gap: var(--look-gap); width: 100%; margin: 0 }', '.a { left: 50%; width: 1px }', '.a { flex: 1 1 0; line-height: 1; opacity: 0 }', '.a { padding-bottom: calc(var(--look-gap) + env(safe-area-inset-bottom, 0px)) }', '@media (max-width: 767px) and (max-height: 30rem) { .a { padding: 0 } }',
    '.a { color: var(--text-muted); background: var(--tone-2) }', '.a { grid-template-columns: 1fr auto }', '@media (prefers-contrast: more) { .a { box-shadow: inset 0 0 0 1px } }', '@container x (max-width: 16rem) { .a { display: none } }']) assert.deepEqual(valuesIn(fine), [], fine);
});

test('the tones are steps on every theme: 2 can be seen on the page, 3 on 2, and words can be read on both', () => {
  const css = fs.readFileSync(path.join(V2, 'tokens.css'), 'utf8'), look = fs.readFileSync(path.join(V2, 'look.css'), 'utf8');
  const part = (n) => Number(new RegExp(`--tone-${n}: color-mix\\(in srgb, var\\(--text\\) (\\d+)%, var\\(--bg\\)\\)`).exec(look)[1]) / 100;
  const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16)), lum = (c) => c.reduce((s, x, i) => { const v = x / 255; return s + [0.2126, 0.7152, 0.0722][i] * (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4); }, 0);
  const contrast = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  let themes = 0;
  for (const [, selector, body] of css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]*)\{([^{}]*)\}/g)) {
    const of = (k) => [...body.matchAll(new RegExp(`(?<![\\w-])${k}:\\s*(#[0-9a-f]{6})\\b`, 'gi'))].at(-1)?.[1], bg = of('--bg'), text = of('--text'), muted = of('--text-muted');
    if (!bg || !text || !muted) continue;
    themes += 1;
    for (const page of lum(rgb(bg)) < 0.1 ? [bg, '#000000'] : [bg]) {
      const at = `${selector.trim().slice(-60)} on ${page}`, tone = (n) => rgb(text).map((x, i) => Math.round(x * part(n) + rgb(page)[i] * (1 - part(n))));
      assert.ok(contrast(tone(2), rgb(page)) >= 1.27, `${at}: tone 2 is ${contrast(tone(2), rgb(page)).toFixed(2)}`);
      assert.ok(contrast(tone(3), rgb(page)) >= 1.5, `${at}: tone 3 is ${contrast(tone(3), rgb(page)).toFixed(2)}`);
      for (const n of [1, 2, 3]) for (const [what, words] of [['words', text], ['muted words', muted]]) assert.ok(contrast(rgb(words), tone(n)) >= 4.5, `${at}: ${what} on tone ${n}`);
    }
  }
  assert.ok(themes >= 20, `${themes} themes`);
});

test('the five kinds: a name for a sign alone, no form is sent by accident, a link where it leads, and no look from outside', async () => {
  await withDom(server, { handler: () => undefined }, async (d) => {
    const { HerButton } = await d.ssr('/src/v2/components/HerButton.tsx'), E = d.React.createElement, sign = E('svg'), pressed = [];
    let node = null;
    await d.mount(E('div', null,
      ...['round', 'end', 'go'].map((kind) => E(HerButton, { key: kind, kind, icon: sign, label: `${kind} alone`, onClick: () => pressed.push(kind) })),
      ...['go', 'pill', 'text'].map((kind) => E(HerButton, { key: `${kind}-words`, kind, icon: kind === 'pill' ? sign : undefined, 'data-words': kind }, `Words ${kind}`)),
      E(HerButton, { key: 'styled', kind: 'pill', className: 'mine', style: { color: 'red' }, 'data-styled': '', ref: (n) => { node = n ?? node; } }, 'Mine'),
      E(HerButton, { key: 'link', kind: 'text', href: '#/diary' }, 'On'), E(HerButton, { key: 'send', kind: 'go', type: 'submit', disabled: true, wide: true, 'data-send': '' }, 'Send')));
    for (const kind of ['round', 'end', 'go']) {
      const b = d.q(`.hb-alone[data-kind="${kind}"]`);
      assert.deepEqual([b.getAttribute('aria-label'), b.title, b.type, b.textContent], [`${kind} alone`, `${kind} alone`, 'button', '']);
      assert.equal(b.querySelector('.hb-sign').getAttribute('aria-hidden'), 'true');
      await d.click(b);
    }
    assert.deepEqual(pressed, ['round', 'end', 'go']);
    for (const kind of ['go', 'pill', 'text']) {
      const b = d.q(`[data-words="${kind}"]`);
      assert.deepEqual([b.dataset.kind, b.textContent, b.classList.contains('hb-alone'), b.title, b.hasAttribute('aria-label')], [kind, `Words ${kind}`, false, '', false]);
    }
    const mine = d.q('[data-styled]');
    assert.deepEqual([mine.className, mine.getAttribute('style'), node], ['hb nv-press', null, mine]);
    assert.deepEqual([d.q('a.hb').getAttribute('href'), d.q('a.hb').hasAttribute('type')], ['#/diary', false]);
    const send = d.q('[data-send]');
    assert.deepEqual([send.type, send.disabled, send.dataset.wide], ['submit', true, '']);
  });
});

test('its colours come from the theme, and the filled one is the pair that every theme keeps readable', () => {
  const look = fs.readFileSync(path.join(V2, 'look.css'), 'utf8');
  assert.doesNotMatch(look.replace(/\/\*[\s\S]*?\*\//g, ''), /#[0-9a-f]{3,8}\b|\brgba?\(|\bhsl/i);
  assert.match(look, /--look-button-go: var\(--accent\);\n\s*--look-button-go-fg: var\(--accent-fg\);/, 'ui-v2-shell holds this pair to 4.5 on all themes');
});
