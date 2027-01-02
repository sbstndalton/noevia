'use strict';
// The #/continue page: it passes a signed-in person on to the address the server names. The real main.tsx runs in jsdom, with a made-up server and a made-up
// address. jsdom does not leave a page, so the post is caught where the browser would send it; what a real browser sends along is checked in qa/v2-continue.cjs.
const nodeTest = require('node:test');
const test = (name, fn) => nodeTest(name, { timeout: 30000 }, fn);
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { JSDOM, VirtualConsole } = require('jsdom');
const { build } = require('esbuild');

const WEB = path.resolve(__dirname, '../..');
const read = (...p) => fs.readFileSync(path.join(WEB, ...p), 'utf8');
const N = 'Abc-_9'.repeat(7) + 'Z'; // 43 characters
const TICKET = 'made-up-ticket-0123456789';
const DOOR = 'https://next.example.test';
// As the server sets them: the locked name over HTTPS, the old one beside it, and the old one alone on plain HTTP. Tokens have 43 characters.
const NEW = 'New-csrf_'.repeat(4) + 'token-1', OLD = 'Old-csrf_'.repeat(4) + 'token-0';
const COOKIES = [`__Host-noevia_csrf=${NEW}; Secure; Path=/`, `cowork_csrf=${OLD}; Path=/`];
const START = DOOR + '/_door/start';
const USER = { id: 'made-up-user', username: 'sam', displayName: 'Sam', role: 'member', disabled: false, diaryEnabled: false, onboarded: true };

const MAIL_KEY = /MAIL_RETURN_KEY = '([^']+)'/.exec(read('src/shared/account-session.ts'))[1];

let bundle;
const code = async () => {
  bundle ??= build({
    entryPoints: [path.join(WEB, 'src/v2/main.tsx')], jsx: 'automatic', bundle: true, write: false, format: 'iife', platform: 'browser', loader: { '.css': 'empty', '.svg': 'text' },
    define: { 'process.env.NODE_ENV': '"production"', 'import.meta.glob': 'Object', __NOEVIA_BUILD__: '"test"' }, logLevel: 'silent',
    // The app itself is not needed; where it would be drawn it leaves a mark, so a flash of it is seen.
    plugins: [{ name: 'no-app', setup(b) {
      b.onResolve({ filter: /\/shell\/SignedIn$/ }, () => ({ path: 'app', namespace: 'no-app' }));
      b.onResolve({ filter: /\/shell\/DiaryVaultShell$/ }, () => ({ path: 'vault', namespace: 'no-vault' }));
      b.onLoad({ filter: /.*/, namespace: 'no-app' }, () => ({ contents: 'export function SignedInApp() { window.appDrawn = true; return "THE APP"; }' }));
      b.onLoad({ filter: /.*/, namespace: 'no-vault' }, () => ({ contents: 'export function DiaryVaultShell() { return null; }' }));
    } }],
  });
  return (await bundle).outputFiles[0].text;
};

/** One tab. `answers` may be changed while it is open: a value, a function, or 'offline' and 'silent' (an answer that never comes). */
async function tab(t, { hash = `#/continue?n=${N}`, base = 'https://localhost/', cookies = COOKIES, signedIn = true, language = 'en-GB', left = null, words = {}, lastAccount = '', ...over } = {}) {
  const answers = { features: { flags: {}, continue: { origin: DOOR } }, ticket: { ticket: TICKET, expires_in: 30 }, ...over };
  const console_ = [], posts = [], calls = [], long = [];
  let reloads = 0;
  const vc = new VirtualConsole();
  for (const k of ['log', 'info', 'warn', 'error', 'debug']) vc.on(k, (...a) => console_.push(a.map(String).join(' ')));
  vc.on('jsdomError', (e) => { if (/navigation/i.test(e.message)) reloads++; else console_.push(String(e.message)); });
  const dom = new JSDOM('<!doctype html><title>Noevia</title><div id="root"></div>', { url: base + hash, runScripts: 'outside-only', pretendToBeVisual: true, virtualConsole: vc });
  const w = dom.window;
  Object.defineProperty(w.navigator, 'languages', { value: [language], configurable: true });
  Object.defineProperty(w.navigator, 'language', { value: language, configurable: true });
  for (const key of ['Headers', 'Response', 'TextEncoder', 'TextDecoder', 'ReadableStream']) w[key] = globalThis[key];
  w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
  w.indexedDB = undefined;
  if (left) w.sessionStorage.setItem(MAIL_KEY, JSON.stringify(left));
  if (lastAccount) w.localStorage.setItem('noevia:last-account', lastAccount);
  for (const [k, v] of Object.entries(words)) w.sessionStorage.setItem(k, v);
  for (const c of cookies) w.document.cookie = c;
  let ahead = 0;
  const now = w.Date.now.bind(w.Date);
  w.Date.now = () => now() + ahead;
  // The page's own long waits are run by hand.
  const later = w.setTimeout.bind(w);
  w.setTimeout = (f, ms, ...a) => (ms === 15000 ? (long.push(f), -long.length) : later(f, ms, ...a));
  const stop = w.clearTimeout.bind(w);
  w.clearTimeout = (id) => { if (id < 0) long[-id - 1] = null; else stop(id); };
  let session = signedIn;
  w.fetch = async (input, init = {}) => {
    const url = String(input), method = (init.method || 'GET').toUpperCase();
    calls.push({ url, method, body: init.body, headers: Object.fromEntries(new Headers(init.headers)), credentials: init.credentials, address: w.location.href, drawn: w.document.getElementById('root').childNodes.length });
    const reply = async (v) => {
      const a = typeof v === 'function' ? await v() : v;
      if (a === 'offline') throw new TypeError('Failed to fetch');
      if (a === 'silent') return new Promise(() => {});
      return new Response(JSON.stringify(a?.status ? a.body ?? {} : a), { status: a?.status ?? 200, headers: { 'content-type': 'application/json' } });
    };
    const p = url.split('?')[0];
    if (p === '/api/setup/status') return reply({ configured: true, publicOrigin: '' });
    if (p === '/api/auth/session') return reply(session ? { user: answers.user ?? USER, ...answers.session } : { status: 401 });
    if (p === '/api/auth/login/password') { session = true; answers.onSignIn?.(w); return reply({ user: answers.user ?? USER }); }
    if (p === '/api/features') return reply(answers.features);
    if (p === '/api/continue/ticket') return reply(answers.ticket);
    return reply({ status: 404 });
  };
  w.HTMLFormElement.prototype.submit = function () {
    posts.push({ action: this.action, method: this.method, enctype: this.enctype, target: this.target, fields: [...this.elements].map((x) => [x.type, x.name, x.value]), attached: this.isConnected,
      policies: [...w.document.querySelectorAll('meta[name="referrer"]')].map((m) => m.content), address: w.location.href });
  };
  w.eval(await code());
  t.after(() => w.close());
  const q = (s) => w.document.querySelector(s);
  const until = async (check, what) => { for (let i = 0; i < 400; i++) { const v = check(); if (v) return v; await new Promise((r) => setTimeout(r, 10)); } throw new Error(`waited for ${what}; the page says: ${w.document.body.textContent}`); };
  const quiet = (ms = 80) => new Promise((r) => setTimeout(r, ms));
  const state = (s) => until(() => q(`[data-continue="${s}"]`), s);
  const type = (el, v) => { Object.getOwnPropertyDescriptor(w.HTMLInputElement.prototype, 'value').set.call(el, v); el.dispatchEvent(new w.Event('input', { bubbles: true })); };
  const signIn = async () => {
    const inputs = await until(() => { const l = [...w.document.querySelectorAll('form input')]; return l.length === 2 && l; }, 'the sign-in');
    type(inputs[0], 'sam'); type(inputs[1], 'made-up-password');
    await quiet(20);
    q('form').dispatchEvent(new w.Event('submit', { bubbles: true, cancelable: true }));
  };
  const stored = () => [w.localStorage, w.sessionStorage].flatMap((s) => Array.from({ length: s.length }, (_, i) => `${s.key(i)}=${s.getItem(s.key(i))}`)).join('\n') + w.document.cookie;
  return { w, q, answers, posts, calls, console_, long, until, quiet, state, signIn, stored, text: () => w.document.body.textContent, tickets: () => calls.filter((c) => c.url === '/api/continue/ticket'), token: () => calls.find((c) => c.url === '/api/continue/ticket')?.headers['x-csrf-token'],
    wait: (ms) => { ahead += ms; }, reloads: () => reloads, elapse: () => long.splice(0).forEach((f) => f?.()) };
}
/** Neither value is anywhere it could stay or be read. */
function nowhere(x) {
  for (const v of [N, TICKET]) {
    assert.ok(!x.w.location.href.includes(v), 'not in the address');
    assert.ok(!x.stored().includes(v), 'not in storage or a cookie');
    assert.ok(!x.console_.join('\n').includes(v), 'not in the console');
    assert.ok(!JSON.stringify(x.w.history.state ?? '').includes(v), 'not in the history entry');
    assert.ok(!x.text().includes(v), 'not on the page');
  }
  for (const v of [NEW, OLD]) assert.ok(!(x.w.location.href + x.text() + x.console_.join('\n') + JSON.stringify(x.posts)).includes(v), 'the sign-in\'s token goes to Noevia only');
  assert.equal(x.w.appDrawn, undefined, 'the app was never drawn');
  for (const c of x.calls) {
    assert.ok(c.url.startsWith('/'), `only this Noevia is asked: ${c.url}`);
    assert.ok(!c.url.includes(N) && !c.url.includes(TICKET), 'not in a request address');
    if (c.url !== '/api/continue/ticket') assert.ok(!String(c.body ?? '').includes(N), 'the value goes to one route only');
    assert.ok(!String(c.body ?? '').includes(TICKET), 'the ticket goes to no route');
  }
}
/** What went wrong is said once, with one link to a fresh start; nothing was tried again. */
async function says(x, kind, sentence, link) {
  await x.state(kind);
  assert.equal(x.q('[role="alert"]').textContent, sentence);
  const links = [...x.w.document.querySelectorAll('a')];
  assert.deepEqual(links.map((a) => [a.textContent, a.href]), link ? [[link, START]] : []);
  await x.quiet();
  assert.ok(x.q(`[data-continue="${kind}"]`), 'it stays');
}

test('signed in: the value is off the address before anything is asked or drawn, and the ticket is posted as the contract says', async (t) => {
  const x = await tab(t);
  await x.until(() => x.posts.length, 'the post');
  assert.equal(x.w.location.hash, '#/continue');
  assert.equal(x.w.history.length, 1, 'no history entry of its own');
  assert.ok(x.calls.length && x.calls.every((c) => !c.address.includes('n=')), 'every request was sent from the clean address');
  assert.equal(x.tickets().length, 1);
  const [ask] = x.tickets();
  assert.equal(ask.method, 'POST');
  assert.equal(ask.body, JSON.stringify({ nonce_hash: N }));
  assert.equal(ask.credentials, 'same-origin');
  assert.equal(ask.headers['content-type'], 'application/json');
  assert.equal(ask.headers['x-csrf-token'], NEW);
  assert.deepEqual(x.posts, [{ action: DOOR + '/_door/exchange', method: 'post', enctype: 'application/x-www-form-urlencoded', target: '', fields: [['hidden', 'ticket', TICKET]], attached: true, policies: ['strict-origin'], address: 'https://localhost/#/continue' }]);
  assert.equal(x.text(), 'Opening…');
  assert.equal(x.w.document.title, 'Noevia');
  assert.deepEqual([...new Set(x.calls.map((c) => c.url.split('?')[0]))].sort(), ['/api/auth/session', '/api/continue/ticket', '/api/features', '/api/setup/status'], 'nothing of the app is fetched');
  nowhere(x);
});

test('the address is cleaned by the first line that runs: a page that never gets an answer has it clean too', async (t) => {
  const x = await tab(t, { features: 'silent' });
  assert.equal(x.w.location.href, 'https://localhost/#/continue');
  assert.equal(x.calls.filter((c) => c.drawn).filter((c) => c.address.includes(N)).length, 0);
});

test('signed out: a sign-in like any other, with no request, link or word about what follows; then on with the kept value', async (t) => {
  const x = await tab(t, { signedIn: false });
  await x.until(() => x.q('form input'), 'the sign-in');
  assert.match(x.text(), /Sign in to Noevia.*Sign in to continue\./);
  assert.equal(x.q('a'), null);
  assert.ok(!x.w.document.documentElement.outerHTML.includes('example.test'));
  assert.equal(x.q('meta[name="referrer"]'), null);
  assert.ok(!x.calls.some((c) => /features|continue/.test(c.url)));
  nowhere(x);
  await x.signIn();
  await x.until(() => x.posts.length, 'the post');
  assert.equal(x.tickets()[0].body, JSON.stringify({ nonce_hash: N }));
  nowhere(x);
});

test('an ordinary sign-in does not say "to continue"', async (t) => {
  const x = await tab(t, { hash: '#/chat', signedIn: false });
  await x.until(() => x.q('form input'), 'the sign-in');
  assert.doesNotMatch(x.text(), /to continue/);
  await x.signIn();
  await x.until(() => x.w.appDrawn, 'the app');
});

test('a wrong or missing value asks for no ticket', async (t) => {
  // Every other shape: 'the address rules' below.
  for (const hash of ['#/continue', `#/continue?n=${N}A`]) {
    const x = await tab(t, { hash });
    await says(x, 'none', 'This page only works once.', 'Start again');
    assert.equal(x.w.location.hash, '#/continue', hash);
    assert.equal(x.tickets().length + x.posts.length, 0, hash);
  }
});

test('refused, broken or empty answers: one sentence, one link, one try', async (t) => {
  for (const ticket of [{ status: 404 }, { status: 429 }, { status: 500 }, { status: 201, body: { ticket: TICKET } }, 'offline', {}, { ticket: '' }, { ticket: 7 }, null]) {
    const x = await tab(t, { ticket });
    await says(x, 'failed', 'Could not continue.', 'Try again');
    assert.equal(x.tickets().length, 1);
    assert.equal(x.posts.length, 0);
    nowhere(x);
  }
});

test('a ticket that never comes ends "Opening…", and one that comes later goes nowhere', async (t) => {
  let give;
  const x = await tab(t, { ticket: () => new Promise((r) => { give = r; }) });
  await x.until(() => give, 'the question');
  assert.equal(x.text(), 'Opening…');
  x.elapse();
  await says(x, 'failed', 'Could not continue.', 'Try again');
  give({ ticket: TICKET });
  await x.quiet();
  assert.equal(x.posts.length, 0);
});

test('it took too long: at 4:50 no ticket is asked for, just before it is; a ticket that comes after 5:00 is not posted', async (t) => {
  const slow = await tab(t, { signedIn: false });
  await slow.until(() => slow.q('form input'), 'the sign-in');
  slow.wait(290_000);
  await slow.signIn();
  await says(slow, 'late', 'That took too long.', 'Start again');
  assert.equal(slow.tickets().length, 0);

  const intime = await tab(t, { signedIn: false });
  await intime.until(() => intime.q('form input'), 'the sign-in');
  intime.wait(285_000);
  await intime.signIn();
  await intime.until(() => intime.posts.length, 'the post');

  const asleep = await tab(t, { ticket: 'silent' });
  asleep.answers.ticket = () => { asleep.wait(300_000); return { ticket: TICKET }; };
  await says(asleep, 'late', 'That took too long.', 'Start again');
  assert.equal(asleep.posts.length, 0);
});

test('the server names no address, or a bad one: there is no such page, Noevia opens instead, and no ticket is asked for', async (t) => {
  // Every other shape: 'the address rules' below.
  for (const features of [{ flags: {} }, { flags: {}, continue: { origin: DOOR + '/x' } }, { flags: {}, continue: { origin: 'http://next.example.test' } }]) {
    const x = await tab(t, { features });
    await x.until(() => x.reloads(), 'the way to the start page');
    await x.quiet();
    assert.equal(x.reloads(), 1);
    assert.equal(x.w.location.hash, '#/chat', 'as for any address Noevia does not know');
    assert.equal(x.q('[role="alert"]'), null, 'no sentence');
    assert.equal(x.q('a'), null, 'no link');
    assert.equal(x.tickets().length + x.posts.length, 0);
  }
});

test('an address in the ticket answer is not used', async (t) => {
  const x = await tab(t, { ticket: { ticket: TICKET, exchange_url: 'https://elsewhere.example.test/_door/exchange', origin: 'https://elsewhere.example.test' } });
  await x.until(() => x.posts.length, 'the post');
  assert.equal(x.posts[0].action, DOOR + '/_door/exchange');
});

test('the switches could not be read: it says so, and only his press tries again, with the same value', async (t) => {
  const x = await tab(t, { features: 'offline' });
  await says(x, 'unread', 'Could not continue.', null);
  assert.equal(x.calls.filter((c) => c.url === '/api/features').length, 1);
  x.answers.features = { continue: { origin: DOOR } };
  x.q('button').click();
  await x.until(() => x.posts.length, 'the post');
  assert.equal(x.tickets()[0].body, JSON.stringify({ nonce_hash: N }));
});

test('the browser refuses the post, or never leaves: the sentence comes, the form with the ticket and the policy are gone', async (t) => {
  for (const how of ['refused', 'stays']) {
    const x = await tab(t);
    await x.until(() => x.posts.length, 'the post');
    if (how === 'stays') x.elapse();
    else {
      const other = Object.assign(new x.w.Event('securitypolicyviolation'), { effectiveDirective: 'img-src' });
      x.w.document.dispatchEvent(other);
      await x.quiet(30);
      assert.ok(x.q('[data-continue="opening"]'), 'another refusal is not ours');
      x.w.document.dispatchEvent(Object.assign(new x.w.Event('securitypolicyviolation'), { effectiveDirective: 'form-action' }));
    }
    await says(x, 'failed', 'Could not continue.', 'Try again');
    assert.equal(x.q('form'), null);
    assert.equal(x.q('meta[name="referrer"]'), null);
    assert.ok(!x.w.document.documentElement.outerHTML.includes(TICKET));
    assert.equal(x.tickets().length, 1);
    assert.equal(x.posts.length, 1);
  }
});

test('Back to the page as the browser kept it: nothing is posted again and the ticket is gone', async (t) => {
  const x = await tab(t);
  await x.until(() => x.posts.length, 'the post');
  x.w.dispatchEvent(Object.assign(new x.w.Event('pageshow'), { persisted: false }));
  await x.quiet(30);
  assert.ok(x.q('[data-continue="opening"]'));
  x.w.dispatchEvent(Object.assign(new x.w.Event('pageshow'), { persisted: true }));
  await says(x, 'none', 'This page only works once.', 'Start again');
  assert.equal(x.posts.length, 1);
  assert.ok(!x.w.document.documentElement.outerHTML.includes(TICKET));
});

test('a reload has nothing left to use, before and after signing in', async (t) => {
  const first = await tab(t, { signedIn: false });
  await first.until(() => first.q('form input'), 'the sign-in');
  const again = await tab(t, { hash: first.w.location.hash, signedIn: false });
  await again.signIn();
  await says(again, 'none', 'This page only works once.', 'Start again');
  assert.equal(again.tickets().length, 0);
});

test('two tabs: each has its own value', async (t) => {
  const M = 'q'.repeat(43);
  const a = await tab(t, { signedIn: false }), b = await tab(t, { hash: `#/continue?n=${M}` });
  await b.until(() => b.posts.length, 'the post');
  await a.signIn();
  await a.until(() => a.posts.length, 'the post');
  assert.equal(b.tickets()[0].body, JSON.stringify({ nonce_hash: M }));
  assert.equal(a.tickets()[0].body, JSON.stringify({ nonce_hash: N }));
});

test('the session ends while the ticket is asked for: the sign-in comes, nothing is posted, and the value is gone afterwards', async (t) => {
  let give;
  const x = await tab(t, { features: () => new Promise((r) => { give = r; }) });
  await x.until(() => give, 'the question');
  give({ status: 401 });
  await x.until(() => x.q('form input'), 'the sign-in');
  x.answers.features = { continue: { origin: DOOR } };
  await x.signIn();
  await says(x, 'none', 'This page only works once.', 'Start again');
  assert.equal(x.tickets().length + x.posts.length, 0);

  let late;
  const y = await tab(t, { ticket: () => new Promise((r) => { late = r; }) });
  await y.until(() => late, 'the question');
  y.w.dispatchEvent(new y.w.Event('noevia:unauthorized'));
  await y.until(() => y.q('form input'), 'the sign-in');
  late({ ticket: TICKET });
  await y.quiet();
  assert.equal(y.posts.length, 0);
});

test('the address rules, and signing out drops a value that is still held', async () => {
  const { startServer, withDom } = require('./v2-dom-harness.cjs');
  const server = await startServer();
  try {
    await withDom(server, {}, async (d) => {
      const hold = await d.ssr('/src/shared/continue-hold.ts');
      const { clearDeviceState } = await d.ssr('/src/shared/account-device-state.ts');
      hold.holdContinue(N);
      clearDeviceState();
      assert.equal(hold.takeContinue(), null);
      hold.holdContinue(N);
      clearDeviceState({ keepDiary: true });
      assert.equal(hold.takeContinue(), null, 'also when the Diary\'s words stay');
      hold.holdContinue(N);
      assert.equal(hold.takeContinue().value, N);
      assert.equal(hold.takeContinue(), null, 'read once');

      const route = await d.ssr('/src/v2/lib/continue-route.ts');
      for (const h of ['#/continue', '#/continue/', '#continue', '#/continue?x=1']) assert.equal(route.isContinue(h), true, h);
      for (const h of ['', '#/chat', '#/continued', '#/continue/x', '#/chat/continue']) assert.equal(route.isContinue(h), false, h);
      assert.equal(route.continueValue(`#/continue?n=${N}`), N);
      for (const h of ['#/continue', '#/continue?n=', `#/continue?n=${N.slice(1)}`, `#/continue?n=${N}A`, `#/continue?n=${N.slice(1)}%2B`, `#/continue?n=${N}&n=${N}`, `#/continue?m=${N}`, `#/continue?n=${N}%0A`]) assert.equal(route.continueValue(h), '', h);
      const { continueOrigin, CONTINUE } = await d.ssr('/src/v2/lib/continue-model.ts');
      assert.equal(continueOrigin(DOOR), DOOR);
      const bad = [undefined, null, '', 7, 'next.example.test', 'http://next.example.test', DOOR + '/', DOOR + '/x', DOOR + '?a', DOOR + '#a', DOOR + ':443', 'https://a@next.example.test', 'https://a:b@next.example.test', 'https://NEXT.example.test', ' ' + DOOR, 'javascript:alert(1)', 'https://', [DOOR]];
      for (const o of bad) assert.equal(continueOrigin(o), '', String(o));
      assert.deepEqual([CONTINUE.lifeMs, CONTINUE.ticket, CONTINUE.start, CONTINUE.exchange], [300_000, '/api/continue/ticket', '/_door/start', '/_door/exchange']);
      // An address that cannot be cleaned is not used.
      const stiff = { location: { hash: `#/continue?n=${N}`, pathname: '/', search: '' }, history: { state: null, replaceState() { throw new Error('no'); } } };
      assert.equal(route.openContinue(stiff), true);
      assert.equal(hold.takeContinue(), null);

      // Going there in an open tab, or away from it, loads the page anew; nothing it carried is kept or stays in the address.
      let reloads = 0;
      const go = (h) => { d.w.history.replaceState(null, '', h); d.w.dispatchEvent(new d.w.Event('hashchange')); };
      let end = route.watchContinue(d.w, false, () => { reloads++; });
      go('#/projects'); assert.equal(reloads, 0);
      go(`#/continue?n=${N}`); assert.equal(reloads, 1);
      assert.equal(d.w.location.hash, '#/continue');
      assert.equal(hold.takeContinue(), null);
      end();
      end = route.watchContinue(d.w, true, () => { reloads++; });
      go('#/chat'); assert.equal(reloads, 2);
      end(); go('#/continue'); assert.equal(reloads, 2);
    });
  } finally { await server.close(); }
});

test('the link in the menus: after Code, to the start, only while the server names a good address', async () => {
  const { startServer, withDom } = require('./v2-dom-harness.cjs');
  const server = await startServer();
  try {
    for (const [origin, shown] of [[DOOR, true], [undefined, false], [DOOR + '/x', false], ['http://next.example.test', false]]) {
      await withDom(server, { handler: (rel) => (rel === '/api/features' ? { flags: {}, continue: { origin } } : undefined) }, async (d) => {
        (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
        const { SlimMenu } = await d.ssr('/src/v2/shell/SlimMenu.tsx');
        const menu = (modes) => d.React.createElement(SlimMenu, { places: [...modes, 'make', 'settings'].map((id) => ({ id, lit: false })), current: 'classic', onPage: true, needsYou: 0, onPick() {} });
        await d.mount(menu(['agent', 'classic', 'code', 'diary']));
        await d.settle();
        const names = () => d.qa('.slim-menu a').map((a) => a.textContent);
        assert.deepEqual(names(), ['Agents', 'Chat', 'Code', ...(shown ? ['New Chat and Code'] : []), 'Diary', 'Make', 'Settings']);
        if (shown) {
          assert.equal(d.q('[data-next-link]').getAttribute('href'), START);
          await d.mount(menu(['classic', 'diary']));
          await d.settle();
          assert.deepEqual(names().slice(0, 3), ['Chat', 'New Chat and Code', 'Diary'], 'without Code it stands where Code would');
        }
        assert.ok(!JSON.stringify({ ...d.w.localStorage, ...d.w.sessionStorage }).includes('example.test'), 'the address is not stored');
      });
    }
  } finally { await server.close(); }
});

test('on the phone the link stands in the menu of Code, and in no other', async () => {
  const { startServer, withDom } = require('./v2-dom-harness.cjs');
  const server = await startServer();
  try {
    await withDom(server, { handler: (rel) => (rel === '/api/features' ? { flags: {}, continue: { origin: DOOR } } : undefined) }, async (d) => {
      (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
      const { PhoneMenu } = await d.ssr('/src/v2/shell/PhoneMenu.tsx');
      const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');
      const places = { projects: false, assistants: false, novie: false, agents: false };
      for (const [mode, href] of [['code', START], ['chat', undefined], ['diary', undefined]]) {
        await d.mount(d.React.createElement(TooltipProvider, null, d.React.createElement(PhoneMenu, { key: mode, panel: { current: null }, mode, surface: mode, open: true, mounted: true, rail: [], agentNav: { recent: [] }, places, homeHref: '#/chat', onHome: () => false, onClose() {} })));
        await d.settle();
        assert.equal(d.q('[data-next-link]')?.getAttribute('href'), href, mode);
      }
    });
  } finally { await server.close(); }
});

test('the token sent with the ticket request: the locked cookie first, the old one alone on plain HTTP, no other name', async (t) => {
  const asks = async (o) => { const x = await tab(t, o); await x.until(() => x.tickets().length, 'the ticket request'); await x.quiet(20); nowhere(x); return x.token(); };
  assert.equal(await asks({ cookies: [...COOKIES].reverse() }), NEW, 'whatever their order');
  assert.equal(await asks({ cookies: [COOKIES[0]] }), NEW);
  assert.equal(await asks({ base: 'http://localhost/', cookies: [COOKIES[1]] }), OLD);
  assert.equal(await asks({ cookies: [`noevia_csrf=${NEW}; Path=/`] }), undefined, 'the name without the lock is nobody\'s');
  assert.equal(await asks({ cookies: ['__Host-noevia_csrf=too-short; Secure; Path=/', COOKIES[1]] }), undefined, 'a broken new one is not replaced by the old one');
  assert.equal(await asks({ cookies: [COOKIES[1]], session: { oldCookieNames: false } }), undefined, 'the server no longer takes the old name');
  // Signing in gives a new token: that one is sent, not the one the page was opened with.
  const FRESH = 'F'.repeat(43);
  const x = await tab(t, { signedIn: false, onSignIn: (w) => { w.document.cookie = `__Host-noevia_csrf=${FRESH}; Secure; Path=/`; } });
  await x.signIn();
  await x.until(() => x.posts.length, 'the post');
  assert.equal(x.token(), FRESH);
});

test('a refused token: the same one sentence and the way to start again, one try, nothing posted', async (t) => {
  // The address behind the ticket answers 404 to everything it refuses; the rest of Noevia says 403 with these words, which are not for this page.
  for (const ticket of [{ status: 404, body: { error: 'not found' } }, { status: 403, body: { error: 'invalid CSRF token' } }]) {
    const x = await tab(t, { ticket });
    await says(x, 'failed', 'Could not continue.', 'Try again');
    assert.equal(x.tickets().length, 1);
    assert.equal(x.posts.length, 0);
    assert.doesNotMatch(x.text(), /reload|csrf|token/i);
    nowhere(x);
  }
});

test('the session ends while handing over: before the ticket, with it, and after the post', async (t) => {
  // With it: 404 as from the real server. He is not told more than that, and starting again leads to the sign-in.
  const a = await tab(t, { ticket: { status: 404 } });
  await says(a, 'failed', 'Could not continue.', 'Try again');
  const again = await tab(t, { signedIn: false, hash: `#/continue?n=${'r'.repeat(43)}` });
  await again.signIn();
  await again.until(() => again.posts.length, 'the post');
  assert.equal(again.tickets()[0].body, JSON.stringify({ nonce_hash: 'r'.repeat(43) }));

  // With it, said as the rest of Noevia says it: the sign-in, and the value is used up.
  const b = await tab(t, { ticket: { status: 401 } });
  await b.until(() => b.q('form input'), 'the sign-in');
  assert.equal(b.q('a'), null, 'no link while signed out');
  b.answers.ticket = { ticket: TICKET };
  await b.signIn();
  await says(b, 'none', 'This page only works once.', 'Start again');
  assert.equal(b.tickets().length, 1);
  assert.equal(b.posts.length, 0);

  // After the post, while the browser is still here: the ticket leaves the page with the screen, and is not posted again.
  const c = await tab(t);
  await c.until(() => c.posts.length, 'the post');
  c.w.dispatchEvent(new c.w.Event('noevia:unauthorized'));
  await c.until(() => c.q('form input[autocomplete="current-password"]'), 'the sign-in');
  assert.ok(!c.w.document.documentElement.outerHTML.includes(TICKET));
  assert.equal(c.q('meta[name="referrer"]'), null);
  c.elapse();
  await c.quiet();
  assert.ok(c.q('form input'), 'a wait that ran out changes nothing any more');
  assert.equal(c.posts.length, 1);
  nowhere(c);
});

test('beside the Diary\'s waiting words: when a session ends by itself they stay for the same account, and the value goes', async (t) => {
  const PREFIX = /talk: '([^']+)'/.exec(read('src/shared/diary-draft-keys.ts'))[1];
  const MINE = `${PREFIX}${USER.id}:2026-12-26`, WORDS = 'words nobody saved yet', SAYS = /Unsaved words from your Diary are waiting in this tab/;
  const OTHER = { ...USER, id: 'somebody-else', username: 'kim', displayName: 'Kim' };
  const kept = (x) => x.w.sessionStorage.getItem(MINE);

  // The two ways a session ends without a sign-out, each while the page still holds the value.
  for (const [how, end] of [['ended', (x) => x.w.dispatchEvent(new x.w.Event('noevia:unauthorized'))], ['sign in again', (x) => x.w.dispatchEvent(new x.w.Event('noevia:sign-in-again'))]]) {
    let give;
    const open = async (user) => {
      const x = await tab(t, { words: { [MINE]: WORDS }, features: () => new Promise((r) => { give = r; }) });
      await x.until(() => give, 'the question'); end(x);
      await x.until(() => x.q('form input'), 'the sign-in');
      assert.equal(kept(x), WORDS, `${how}: the words wait`);
      assert.match(x.text(), SAYS);
      give({ continue: { origin: DOOR } });
      await x.quiet();
      assert.equal(x.tickets().length + x.posts.length, 0, `${how}: the late answer starts nothing`);
      x.answers.features = { continue: { origin: DOOR } }; x.answers.user = user;
      await x.signIn();
      await says(x, 'none', 'This page only works once.', 'Start again');
      assert.equal(x.tickets().length, 0, `${how}: the value is gone`);
      give = null;
      return x;
    };
    assert.equal(kept(await open(USER)), WORDS, `${how}: the same account finds its words`);
    assert.equal(kept(await open(OTHER)), null, `${how}: another account does not, nor the value`);
  }

  // A visit that starts signed out, in a tab where words wait: the value is used all the same, and leaving is not held up by a question about the words.
  const a = await tab(t, { signedIn: false, words: { [MINE]: WORDS } });
  await a.until(() => a.q('form input'), 'the sign-in');
  assert.match(a.text(), SAYS);
  await a.until(() => !a.w.dispatchEvent(new a.w.Event('beforeunload', { cancelable: true })), 'the question before the tab closes');
  await a.signIn();
  await a.until(() => a.posts.length, 'the post');
  assert.equal(kept(a), WORDS);
  assert.equal(a.w.dispatchEvent(new a.w.Event('beforeunload', { cancelable: true })), true, 'the way on does not');
  nowhere(a);

  // The same tab after somebody else had been here: their words go at once, and that takes nothing from the visit.
  const b = await tab(t, { signedIn: false, words: { [`${PREFIX}somebody-else:2026-12-26`]: WORDS, [MINE]: WORDS }, lastAccount: USER.id });
  await b.until(() => b.q('form input'), 'the sign-in');
  assert.equal(b.w.sessionStorage.getItem(`${PREFIX}somebody-else:2026-12-26`), null);
  await b.signIn();
  await b.until(() => b.posts.length, 'the post');
  assert.equal(kept(b), WORDS);
});

test('beside the way back from Google: each takes only its own address, and neither loses or keeps the other\'s', async (t) => {
  const kept = (x) => JSON.parse(x.w.sessionStorage.getItem(MAIL_KEY) ?? 'null');
  const MAIL = '#/settings/accounts-ai?mail=his&result=connected';
  const clean = (x) => { assert.doesNotMatch(x.w.location.href, /[?&](?:n|mail|result)=/); assert.equal(x.w.history.length, 1); assert.ok(!x.stored().includes(N), 'the value is not stored'); for (const c of x.calls) assert.doesNotMatch(c.address, /[?&](?:n|mail|result)=/, 'clean before anything is asked'); };

  // #/continue while a connection is on its way: the note of who left for Google stays, and the page goes on.
  const a = await tab(t, { left: { by: USER.id } });
  await a.until(() => a.posts.length, 'the post');
  assert.deepEqual(kept(a), { by: USER.id });
  clean(a);

  // The way back: the app opens with the result kept, and there is no value and no ticket.
  const b = await tab(t, { hash: MAIL, left: { by: USER.id } });
  await b.until(() => b.w.appDrawn, 'the app');
  assert.deepEqual([kept(b).by, kept(b).id, kept(b).result], [USER.id, 'his', 'connected']);
  assert.equal(b.w.location.hash, '#/settings/accounts-ai#mail');
  assert.equal(b.tickets().length, 0);
  clean(b);

  // Odd ones, which no server writes: the beginning decides, and all of it goes.
  for (const [hash, page] of [[`#/continue?n=${N}&mail=his&result=connected`, 'opening'], [`#/continue?n=${N}${MAIL}`, 'none'], [`${MAIL}&n=${N}`, ''], [`${MAIL}#/continue?n=${N}`, '']]) {
    const x = await tab(t, { hash, left: { by: USER.id } });
    if (page) await x.state(page); else await x.until(() => x.w.appDrawn, 'the app');
    await x.quiet(40);
    clean(x);
    assert.equal(kept(x)?.result, page ? undefined : 'connected', hash);
    assert.equal(x.tickets().length, page === 'opening' ? 1 : 0, hash);
  }

  // One address after the other in the same tab. The page loads anew, with both off the address by then.
  const c = await tab(t, { left: { by: USER.id } });
  await c.until(() => c.posts.length, 'the post');
  c.w.location.hash = MAIL;
  await c.until(() => c.reloads(), 'the reload');
  assert.equal(c.w.location.hash, '#/settings/accounts-ai#mail');
  assert.equal(kept(c).result, 'connected');
  const d = await tab(t, { hash: MAIL, left: { by: USER.id } });
  await d.until(() => d.w.appDrawn, 'the app');
  d.w.location.hash = `#/continue?n=${N}`;
  await d.until(() => d.reloads(), 'the reload');
  assert.equal(d.w.location.hash, '#/continue');
  assert.equal(kept(d).result, 'connected', 'the result is still there');
  assert.equal(d.tickets().length, 0);

  // In that order: when the page loads anew, the result is off the address already.
  const main = read('src/v2/main.tsx');
  const at = (x) => { const i = main.indexOf(x); assert.ok(i > 0, x); return i; };
  assert.ok(at('\ntakeMailReturn(window);') < at('= openContinue(window);'));
  assert.ok(at("window.addEventListener('hashchange', () => { if (parseMailReturn(") < at('\nwatchContinue(window, continuePage);'));
  assert.ok(at('\nwatchContinue(window, continuePage);') < at('= entryAction({'));
});

test('nine languages say it in their own words', () => {
  const areas = path.join(WEB, 'src/v2/i18n');
  const keys = ['auth/auth.continue.signIn', 'auth/auth.continue.opening', 'auth/auth.continue.failed', 'auth/auth.continue.retry', 'auth/auth.continue.late', 'auth/auth.continue.again', 'auth/auth.continue.once', 'shell/shell.nav.next'];
  for (const k of keys) {
    const [area, key] = k.split('/');
    const words = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'].map((l) => {
      const m = new RegExp(`"${key.replaceAll('.', '\\.')}": "(.+)"`).exec(fs.readFileSync(path.join(areas, area, `${l}.ts`), 'utf8'));
      assert.ok(m, `${key} in ${l}`);
      return m[1];
    });
    assert.equal(new Set(words).size, 9, key);
  }
});

const files = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(path.join(dir, e.name)) : [path.join(dir, e.name)]));
test('the address stands in no file, and nothing in the page names what is behind it', () => {
  const own = ['src/shared/continue-hold.ts', 'src/v2/lib/continue-route.ts', 'src/v2/lib/continue-model.ts', 'src/v2/shell/ContinuePage.tsx', 'src/v2/shell/use-next-address.ts'];
  for (const f of own) {
    assert.doesNotMatch(read(f), /https?:\/\//, `${f} holds an address`);
    assert.doesNotMatch(read(f), /console\.|localStorage|sessionStorage|safeLocal|safeSession/, `${f} logs or stores`);
  }
  // Any address in the page's code must be one of these. A new one has to be looked at. Bare numbers and names inside a container are samples.
  const known = new Set(['localhost', 'openrouter.ai', 'cloud.example.com', 'noevia.example.com', 'example.com', 'example.net', 'www.w3.org', 'huggingface.co', 'github.com', 'api.openai.com',
    'generativelanguage.googleapis.com', 'api.anthropic.com', 'scripts.sil.org', 'platform.openai.com', 'openfontlicense.org', 'integrate.api.nvidia.com', 'console.anthropic.com', 'aistudio.google.com', 'myaccount.google.com', 'noevia.invalid', 'myserver', 'domain.tld']);
  const secret = process.env.NOEVIA_CONTINUE_ORIGIN ? new URL(process.env.NOEVIA_CONTINUE_ORIGIN).host : '';
  const built = path.join(WEB, 'dist');
  for (const f of [...files(path.join(WEB, 'src')), ...files(path.join(WEB, 'public')), path.join(WEB, 'ui-v2.html'), ...(fs.existsSync(built) ? files(built) : [])]) {
    const rel = path.relative(WEB, f), text = fs.readFileSync(f, 'latin1');
    assert.doesNotMatch(rel, /fork/i);
    if (secret) assert.ok(!text.includes(secret), `${rel} holds the address`);
    if (rel.startsWith('dist')) continue; // libraries bring addresses of their own; there the real one is looked for by name
    if (/\.(tsx?|css|html|js|json|svg)$/.test(f)) for (const m of text.matchAll(/https?:\/\/([a-z0-9][a-z0-9.-]*[a-z0-9])/gi)) assert.ok(known.has(m[1].toLowerCase()) || /^\d+(\.\d+){3}$|\.internal$/.test(m[1]), `${rel}: ${m[0]}`);
  }
});
