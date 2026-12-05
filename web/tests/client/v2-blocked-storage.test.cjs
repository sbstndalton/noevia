'use strict';
// A browser with storage blocked (Safari private tabs, "block all cookies") throws on every localStorage and sessionStorage access,
// sometimes already when the property is read. v2 used to render blank there. Every access now goes through src/shared/safe-storage.ts,
// so the app signs in and renders with nothing remembered on the device. jsdom through Vite SSR.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const SRC = path.join(__dirname, '..', '..', 'src');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const USER = { id: 'u1', username: 'sam', displayName: 'Sam', role: 'member', disabled: false, diaryEnabled: true, onboarded: true };

/** Storage that refuses everything: the methods throw, and so does reading the window.localStorage / sessionStorage property. */
const refusals = { count: 0 };
function blockStorage(w) {
  const denied = () => { refusals.count += 1; throw new w.DOMException('The operation is insecure.', 'SecurityError'); };
  for (const name of ['getItem', 'setItem', 'removeItem', 'clear', 'key']) Object.defineProperty(w.Storage.prototype, name, { value: denied, configurable: true });
  Object.defineProperty(w.Storage.prototype, 'length', { get: denied, configurable: true });
  for (const name of ['localStorage', 'sessionStorage']) {
    Object.defineProperty(w, name, { get: denied, configurable: true });
    Object.defineProperty(global, name, { get: denied, configurable: true });
  }
}

function world() {
  const st = { signedIn: false };
  const handler = (rel, method) => {
    if (rel === '/api/setup/status') return { configured: true, publicOrigin: '' };
    if (rel === '/api/auth/session') return st.signedIn ? { user: USER } : json({ error: 'not signed in' }, 401);
    if (rel === '/api/auth/login/password' && method === 'POST') { st.signedIn = true; return { user: USER }; }
    if (rel.startsWith('/api/chats') || rel.startsWith('/api/projects')) return [];
    return undefined;
  };
  return { st, handler };
}

async function mountApp(d) {
  const { SessionGate } = await d.ssr('/src/v2/data/session.tsx');
  const { SignIn } = await d.ssr('/src/v2/shell/SignIn.tsx');
  const { PasskeyOffer, SetupWizard } = await d.ssr('/src/v2/shell/SetupWizard.tsx');
  const { AppShell } = await d.ssr('/src/v2/shell/AppShell.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
  const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
  const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
  const { AreasProvider } = await d.ssr('/src/v2/data/areas.tsx');
  const h = d.React.createElement;
  await d.mount(
    h(SessionGate, {
      signIn: (p) => h(SignIn, p),
      guided: (p) => (p.mode === 'passkey' && p.user ? h(PasskeyOffer, { user: p.user, onFinished: p.onFinished }) : p.mode !== 'passkey' && h(SetupWizard, { ...p, initialUser: p.user })),
    }, h(UnfinishedProvider, null, h(WorkspaceProvider, null, h(ActiveTasksProvider, null, h(AgentsAvailabilityProvider, null, h(AreasProvider, null, h(AppShell))))))));
  await d.settle();
}

test('with storage blocked, v2 shows the sign-in, signs in with a password and renders the app', async () => {
  const { handler } = world();
  await withDom(server, { handler }, async (d) => {
    blockStorage(d.w);
    await mountApp(d);
    assert.match(d.q('h1')?.textContent ?? '', /Sign in to Noevia/, 'the sign-in page renders, not a blank page');
    const use = d.qa('button').find((b) => b.textContent.trim() === 'Use a password instead');
    if (use) await d.click(use);
    await d.setValue(d.qa('input').find((i) => i.autocomplete.includes('username')), 'sam');
    await d.setValue(d.qa('input').find((i) => i.autocomplete === 'current-password'), 'a long enough password');
    await d.act(async () => { d.q('form').dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); });
    await d.settle(200);
    assert.equal(d.requests.some((r) => r.url === '/api/auth/login/password' && r.method === 'POST'), true, 'the sign-in request was sent');
    assert.ok(d.q('nav, aside, main, [data-surface]') || /Chat|New chat/.test(d.text()), 'the signed-in app renders: ' + d.text().slice(0, 200));
    assert.doesNotMatch(d.text(), /Something went wrong/i);
    assert.ok(refusals.count > 0, 'the app did try to use storage, and was refused');
  });
});

// ── the helper ───────────────────────────────────────────────────────────────────────────

function fakeStorage(over = {}) {
  const store = new Map();
  return Object.assign({ getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => { store.set(k, String(v)); }, removeItem: (k) => { store.delete(k); }, key: (i) => [...store.keys()][i] ?? null, get length() { return store.size; } }, over);
}

function helperWith(globals) {
  return require('./src-path.cjs').safeStorageModule(globals);
}

test('safe-storage: with working storage it reads, writes, removes and lists like Storage', () => {
  const { safeLocal } = helperWith({ localStorage: fakeStorage() });
  assert.equal(safeLocal.get('a'), null);
  assert.equal(safeLocal.set('a', '1'), true);
  assert.equal(safeLocal.get('a'), '1');
  assert.deepEqual([...safeLocal.keys()], ['a']);
  assert.equal(safeLocal.length, 1);
  assert.equal(safeLocal.usable(), true);
  assert.equal(safeLocal.remove('a'), true);
  assert.equal(safeLocal.get('a'), null);
});

test('safe-storage: when every call throws, get is null, set and remove are false, and the page keeps what it wrote in memory', () => {
  const boom = () => { throw new Error('SecurityError'); };
  const { safeLocal } = helperWith({ localStorage: fakeStorage({ getItem: boom, setItem: boom, removeItem: boom, key: boom }) });
  assert.equal(safeLocal.usable(), false);
  assert.equal(safeLocal.get('a'), null);
  assert.equal(safeLocal.set('a', 'kept'), false);
  assert.equal(safeLocal.get('a'), 'kept', 'readable again for the life of the page');
  assert.deepEqual([...safeLocal.keys()], ['a']);
  assert.equal(safeLocal.remove('a'), false);
  assert.equal(safeLocal.get('a'), null);
});

test('safe-storage: reading the storage property itself may throw, and there may be no storage at all', () => {
  const sandbox = {};
  Object.defineProperty(sandbox, 'localStorage', { get() { throw new Error('SecurityError'); }, enumerable: true });
  const blocked = helperWith(sandbox).safeLocal;
  assert.equal(blocked.get('a'), null);
  assert.equal(blocked.set('a', '1'), false);
  assert.equal(blocked.usable(), false);
  const none = helperWith({}).safeSession;
  assert.equal(none.get('a'), null);
  assert.equal(none.set('a', '1'), false);
  assert.equal(none.get('a'), '1');
});

test('safe-storage: a full storage (setItem throws, the rest works) still answers reads and keeps the new value in memory', () => {
  const { safeLocal } = helperWith({ localStorage: fakeStorage({ setItem: () => { throw new Error('QuotaExceededError'); } }) });
  assert.equal(safeLocal.set('a', '1'), false);
  assert.equal(safeLocal.get('a') ?? '1', '1');
  assert.equal(safeLocal.usable(), true);
});

// ── no raw access is left ───────────────────────────────────────────────────────────────

test('src/v2 and src/shared touch localStorage and sessionStorage only through safe-storage', () => {
  const walk = (dir, out = []) => { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { if (e.name.startsWith('.')) continue; const f = path.join(dir, e.name); if (e.isDirectory()) walk(f, out); else if (/\.(ts|tsx)$/.test(e.name)) out.push(f); } return out; };
  const strip = (text) => text.replace(/\/\*[\s\S]*?\*\//g, '').split('\n').map((l) => l.replace(/(^|[^:'"`])\/\/.*$/, '$1')).join('\n');
  const hits = [];
  for (const file of [...walk(path.join(SRC, 'v2')), ...walk(path.join(SRC, 'shared'))]) {
    if (file.endsWith(path.join('shared', 'safe-storage.ts'))) continue;
    if (/\b(?:window\.|globalThis\.)?(?:localStorage|sessionStorage)\b(?!\s*[:'",)\]])/.test(strip(fs.readFileSync(file, 'utf8')))) hits.push(path.relative(SRC, file));
  }
  assert.deepEqual(hits, []);
});
