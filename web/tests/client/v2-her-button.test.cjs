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

test('no page of the new look has a button of its own', () => {
  for (const p of files(V2, '.tsx')) {
    const name = named(p), src = fs.readFileSync(p, 'utf8');
    if (name === 'components/HerButton.tsx' || !(NEW_LOOK.test(name) || /from '[^']*\/HerButton'/.test(src))) continue;
    if (!STILL_OLD[name]) assert.deepEqual(ownButtons(src), [], `${name}: use HerButton (or data-row on a row that opens something)`);
  }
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

test('its colours can be read on every theme: words on the accent, the red one, and never a colour of its own', () => {
  const css = fs.readFileSync(path.join(V2, 'components/her-button.css'), 'utf8');
  assert.doesNotMatch(css, /#[0-9a-f]{3,8}\b|\brgba?\(|\bhsl/i);
  assert.match(css, /data-kind="go"\] \{ background: var\(--accent\); color: var\(--accent-fg\) \}/, 'ui-v2-shell holds this pair to 4.5 on all themes');
});
