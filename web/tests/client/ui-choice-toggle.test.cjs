'use strict';
// Quick toggle between the classic interface (/) and UI v2 (/ui-v2.html): the pure entry decision,
// the redirect behaviour against a fake window (no loops, broken storage, entry links), and the
// wiring of both toggles and both entry points.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const ROOT = path.join(__dirname, '..', '..');
const read = (p) => fs.readFileSync(path.join(ROOT, p), 'utf8');
const code = ts.transpileModule(read('src/ui-choice.ts'), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText;

/** Loads the module against a fake window; `storage` null = storage that throws (Safari private mode). */
function load(url, storage = {}) {
  const u = new URL(url, 'https://noevia.test');
  const nav = [];
  const win = {
    location: {
      get pathname() { return u.pathname; }, get search() { return u.search; }, get hash() { return u.hash; },
      replace: (to) => nav.push(['replace', to]), assign: (to) => nav.push(['assign', to]),
    },
    history: { state: null, replaceState: (_s, _t, to) => { const n = new URL(to, u); u.pathname = n.pathname; u.search = n.search; u.hash = n.hash; } },
    localStorage: storage === null
      ? { getItem() { throw new Error('denied'); }, setItem() { throw new Error('denied'); } }
      : { getItem: (k) => (k in storage ? storage[k] : null), setItem: (k, v) => { storage[k] = String(v); } },
  };
  const exports = {};
  vm.runInNewContext(code, { exports, window: win, URLSearchParams });
  return { m: exports, nav, win, u, storage };
}
const { m } = load('/');
const decide = (path, search, stored) => m.decideEntry({ path, search, stored });

test('decideEntry: no choice, v2 chosen, classic chosen', () => {
  assert.equal(decide('/', '', null), 'stay');
  assert.equal(decide('/ui-v2.html', '', null), 'stay');
  assert.equal(decide('/', '', 'classic'), 'stay');
  assert.equal(decide('/', '', 'v2'), 'go-v2');
  assert.equal(decide('/ui-v2.html', '', 'v2'), 'stay');
  assert.equal(decide('/ui-v2.html', '', 'classic'), 'go-classic');
});

test('decideEntry: ?ui= wins over what is stored', () => {
  assert.equal(decide('/', '?ui=classic', 'v2'), 'stay');
  assert.equal(decide('/', '?ui=v2', 'classic'), 'go-v2');
  assert.equal(decide('/', '?ui=v2', null), 'go-v2');
  assert.equal(decide('/ui-v2.html', '?ui=v2', 'classic'), 'stay');
  assert.equal(decide('/ui-v2.html', '?ui=classic', 'v2'), 'go-classic');
  assert.equal(decide('/', '?ui=nonsense', 'v2'), 'go-v2'); // an unknown value is no override
});

test('decideEntry: sign-up, recovery and device links stay in classic, which is the one that reads them', () => {
  for (const s of ['?invite=abc', '?recovery=xyz', '?device=1&ui=v2', '?x=1&invite=abc']) assert.equal(decide('/', s, 'v2'), 'stay', s);
  assert.equal(decide('/device', '?code=ABCD', 'v2'), 'stay');
  assert.equal(decide('/device/', '', 'v2'), 'stay');
  assert.equal(decide('/', '?utm=1', 'v2'), 'go-v2');
});

test('entryUrl keeps other params and the hash and drops ui=', () => {
  assert.equal(m.entryUrl('go-v2', '?a=1&ui=v2&b=2', '#/chat'), '/ui-v2.html?a=1&b=2#/chat');
  assert.equal(m.entryUrl('go-classic', '?ui=classic', ''), '/');
  assert.equal(m.entryUrl('go-v2', '', '#x'), '/ui-v2.html#x');
  assert.equal(m.stripUiParam('?a=1'), '?a=1');
});

// Follows redirects the way the browser would, flipping between the two pages, and fails on a loop.
function follow(start, storage) {
  let url = start; const trail = [];
  for (let i = 0; i < 6; i++) {
    const { m: mod, nav, u } = load(url, storage);
    trail.push(u.pathname + u.search);
    const redirecting = mod.enterUi();
    if (!redirecting) return { final: new URL(u.pathname + u.search + u.hash, 'https://x'), trail, storage };
    assert.equal(nav.length, 1);
    url = nav[0][1];
  }
  assert.fail(`redirect loop: ${trail.join(' -> ')}`);
}

test('enterUi: lands on the chosen interface and never loops, whatever is stored', () => {
  for (const stored of [null, 'v2', 'classic']) {
    for (const start of ['/', '/ui-v2.html', '/?ui=v2', '/?ui=classic', '/ui-v2.html?ui=classic', '/ui-v2.html?ui=v2', '/?invite=t&ui=v2']) {
      const r = follow(start, stored ? { 'noevia.ui': stored } : {});
      assert.ok(['/', '/ui-v2.html', '/?invite=t'].includes(r.final.pathname + r.final.search), `${stored} ${start} -> ${r.final.pathname}${r.final.search}`);
      assert.ok(!r.final.search.includes('ui='), 'ui= is stripped from the address');
    }
  }
});

test('enterUi: the override is stored, so reload and the bare address agree', () => {
  const storage = {};
  assert.equal(follow('/?ui=v2', storage).final.pathname, '/ui-v2.html');
  assert.equal(storage['noevia.ui'], 'v2');
  assert.equal(follow('/', storage).final.pathname, '/ui-v2.html');
  assert.equal(follow('/ui-v2.html', storage).final.pathname, '/ui-v2.html');
  assert.equal(follow('/?ui=classic', storage).final.pathname, '/');
  assert.equal(storage['noevia.ui'], 'classic');
  assert.equal(follow('/', storage).final.pathname, '/');
});

test('enterUi: hash and other params survive; an invite link finishes in classic even when v2 is chosen', () => {
  const storage = { 'noevia.ui': 'v2' };
  const r = follow('/?utm=1#/chat', storage);
  assert.equal(r.final.pathname + r.final.search + r.final.hash, '/ui-v2.html?utm=1#/chat');
  const invite = follow('/?invite=tok', storage);
  assert.equal(invite.final.pathname + invite.final.search, '/?invite=tok');
});

test('broken storage reads as no choice and never throws or loops', () => {
  const { m: mod, nav } = load('/ui-v2.html', null);
  assert.equal(mod.readUiChoice(), null);
  assert.doesNotThrow(() => mod.setUiChoice('v2'));
  assert.equal(mod.enterUi(), false);
  assert.equal(nav.length, 0);
  const esc = load('/ui-v2.html?ui=classic', null);
  assert.equal(esc.m.enterUi(), true);
  assert.equal(esc.nav[0][1], '/'); // still escapes with no storage; the target has no ui= so it cannot bounce
  assert.equal(load('/?ui=classic', null).m.enterUi(), false);
});

test('switchUi stores the choice and navigates with the override so the switch holds even without storage', () => {
  const a = load('/', {});
  a.m.switchUi('v2');
  assert.equal(a.storage['noevia.ui'], 'v2');
  assert.deepEqual(a.nav, [['assign', '/ui-v2.html?ui=v2']]);
  const b = load('/ui-v2.html', { 'noevia.ui': 'v2' });
  b.m.switchUi('classic');
  assert.equal(b.storage['noevia.ui'], 'classic');
  assert.deepEqual(b.nav, [['assign', '/?ui=classic']]);
});

test('both entry points run enterUi before mounting', () => {
  const classic = read('src/main.tsx');
  assert.match(classic, /import \{ enterUi \} from '\.\/ui-choice'/);
  assert.match(classic, /const redirecting = enterUi\(\)/);
  assert.match(classic, /if \(!redirecting\) createRoot/);
  const v2 = read('src/v2/main.tsx');
  assert.match(v2, /import \{ enterUi \} from '\.\.\/ui-choice'/);
  assert.match(v2, /if \(!enterUi\(\)\) createRoot/);
});

test('the toggles sit in the bottom-left account menus, and v2 has a second one in Settings > Appearance', () => {
  const classic = read('src/components/AccountMenu.tsx');
  assert.match(classic, /switchUi\('v2'\)/);
  assert.match(classic, /t\('account\.newInterface'\)/);
  assert.match(read('src/i18n/en-GB.ts'), /'account\.newInterface': 'Try the new interface'/);
  const rail = read('src/v2/shell/Rail.tsx');
  assert.match(rail, /switchUi\('classic'\)\}><ArrowLeft \/> Switch to the classic interface/);
  const settings = read('src/v2/shell/SettingsDialog.tsx');
  assert.match(settings, /switchUi\('classic'\)/);
  assert.match(settings, /Switch to the classic interface/);
  assert.match(settings, /chats and settings are the same in both/);
});

test('ui-v2.html carries the install tags and the icon stamp covers it', () => {
  const html = read('ui-v2.html');
  for (const needle of ['rel="manifest" href="/manifest.webmanifest"', 'rel="apple-touch-icon" href="/apple-touch-icon.png"', 'apple-mobile-web-app-capable', 'apple-mobile-web-app-title" content="noevia"', 'name="theme-color"']) assert.ok(html.includes(needle), needle);
  assert.doesNotMatch(html.replace(/<!--[\s\S]*?-->/g, ''), /<script(?![^>]*\bsrc=)/, 'no inline script');
  assert.match(read('scripts/stamp-icons.cjs'), /\['index\.html', 'ui-v2\.html', 'manifest\.webmanifest'\]/);
});
