'use strict';
// Phone notice ("Novie wrote"): sandboxed service worker tests, browser cleanup/ownership tests,
// serialized controller tests (races, rollback, pending-clear, offline turn-off, stale look),
// CriOS/iPad-as-Mac detection, locale parity (zero leftover "phone"), and Settings search gating.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const WEB_ROOT = path.join(__dirname, '..', '..');
const SW_FILE = path.join(WEB_ROOT, 'public', 'sw.js');
const BROWSER_FILE = path.join(WEB_ROOT, 'src', 'shared', 'phone-notice-browser.ts');
const LIB_FILE = path.join(WEB_ROOT, 'src', 'shared', 'phone-notice.ts');
const SECTION_FILE = path.join(WEB_ROOT, 'src', 'v2', 'shell', 'PhoneNoticeSection.tsx');
const I18N_DIR = path.join(WEB_ROOT, 'src', 'v2', 'i18n', 'settings');
const SEARCH_FILE = path.join(WEB_ROOT, 'src', 'v2', 'lib', 'settings-search.ts');

const SW_SOURCE = fs.readFileSync(SW_FILE, 'utf8');
const BROWSER_SOURCE = fs.readFileSync(BROWSER_FILE, 'utf8');
const LIB_SOURCE = fs.readFileSync(LIB_FILE, 'utf8');
const SECTION_SOURCE = fs.readFileSync(SECTION_FILE, 'utf8');

const plain = (value) => JSON.parse(JSON.stringify(value));
const { safeStorageModule } = require('./src-path.cjs');

function transpile(filePath) {
  return ts.transpileModule(fs.readFileSync(filePath, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
  }).outputText;
}

function fakeStorage() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => { map.set(k, String(v)); },
    removeItem: (k) => { map.delete(k); },
    _map: map,
  };
}

function loadSw({ href = 'https://app.example/sw.js?lang=en-GB', clients = [] } = {}) {
  const listeners = new Map();
  const shown = [];
  const opened = [];
  let skipWaitingCalled = 0;
  let claimCalled = 0;
  const self = {
    location: new URL(href),
    skipWaiting() { skipWaitingCalled += 1; },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    registration: {
      showNotification: async (title, options) => { shown.push({ title, options }); },
    },
    clients: {
      matchAll: async () => clients,
      openWindow: async (url) => { opened.push(url); },
      claim: async () => { claimCalled += 1; },
    },
  };
  vm.runInNewContext(SW_SOURCE, { self, URL, Set, JSON, Object, console: { log() { throw new Error('sw logged'); } } });
  const fire = async (type, event = {}) => {
    const waited = [];
    const e = { ...event, waitUntil(p) { waited.push(p); } };
    for (const fn of listeners.get(type) || []) fn(e);
    await Promise.all(waited);
  };
  return { listeners, shown, opened, fire, get skipWaitingCalled() { return skipWaitingCalled; }, get claimCalled() { return claimCalled; } };
}

function loadBrowser({ localStorage = fakeStorage(), navigator, window = { location: { origin: 'https://app.example' } } } = {}) {
  const ex = {};
  vm.runInNewContext(transpile(BROWSER_FILE), {
    exports: ex,
    require: (id) => (id === './safe-storage' ? safeStorageModule({ localStorage }) : {}),
    localStorage,
    URL,
    Set,
    Promise,
    setTimeout,
    clearTimeout,
    ...(navigator ? { navigator } : {}),
    window,
  });
  return { ex, localStorage };
}

function loadLib({ apiFetch = async () => new Response('', { status: 404 }), navigator, window = { location: { origin: 'https://app.example' } }, Notification, localStorage = fakeStorage() } = {}) {
  const browserMod = loadBrowser({ localStorage, navigator, window }).ex;
  const ex = {};
  vm.runInNewContext(transpile(LIB_FILE), {
    exports: ex,
    require: (id) => {
      if (id === './api') return { apiFetch };
      if (id === './phone-notice-browser') return browserMod;
      return {};
    },
    URL,
    Uint8Array,
    ArrayBuffer,
    Set,
    JSON,
    Object,
    Date,
    Promise,
    atob,
    btoa,
    encodeURIComponent,
    setInterval,
    clearInterval,
    ...(navigator ? { navigator } : {}),
    window,
    ...(Notification ? { Notification } : {}),
  });
  return { ex, browserMod, localStorage };
}

const VALID_KEY = Buffer.concat([Buffer.from([0x04]), Buffer.alloc(64, 0x2a)]).toString('base64url');
const OTHER_KEY = Buffer.concat([Buffer.from([0x04]), Buffer.alloc(64, 0x3b)]).toString('base64url');
const VALID_DEVICE = { id: 'nd_1', name: 'iPhone', added: '2026-12-20T12:00:00.000Z', this: true, kinds: ['novie-wrote'], state: 'ok' };
const VALID_PAYLOAD = { key: VALID_KEY, kinds: ['novie-wrote'], devices: [VALID_DEVICE] };

function makeSub(keyB64 = VALID_KEY, unsubFn = async () => true) {
  const padded = keyB64.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (keyB64.length % 4)) % 4);
  const bytes = Buffer.from(padded, 'base64');
  return {
    endpoint: 'https://fcm.googleapis.com/fcm/send/made-up-token',
    options: { applicationServerKey: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) },
    getKey: () => new Uint8Array(16).fill(0x11).buffer,
    unsubscribe: unsubFn,
  };
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

// --- Service worker tests ---

test('sw.js registers only lifecycle/push/click/subscriptionchange (no fetch, no cache, no storage)', async () => {
  const sw = loadSw();
  assert.deepEqual([...sw.listeners.keys()].sort(), ['activate', 'install', 'notificationclick', 'push', 'pushsubscriptionchange']);
  assert.equal(sw.listeners.has('fetch'), false, 'must never intercept fetch');
  for (const forbidden of [/\bcaches\b/, /\blocalStorage\b/, /\bsessionStorage\b/, /\bindexedDB\b/, /\bconsole\./, /\bfetch\s*\(/]) {
    assert.equal(forbidden.test(SW_SOURCE), false, `sw.js must not reference ${forbidden}`);
  }
  await sw.fire('install');
  await sw.fire('activate');
  assert.equal(sw.skipWaitingCalled, 1, 'install calls skipWaiting');
  assert.equal(sw.claimCalled, 1, 'activate calls clients.claim');
});

test('sw.js shows localized copy for valid {v:1, kind} with one shared tag and never leaks push words', async () => {
  const cases = [
    ['en-GB', 'Novie wrote to you.', 'Test notice from Noevia.', 'Noevia: something new'],
    ['de-DE', 'Novie hat dir geschrieben.', 'Testbenachrichtigung von Noevia.', 'Noevia: etwas Neues'],
    ['es-ES', 'Novie te escribió.', 'Aviso de prueba de Noevia.', 'Noevia: algo nuevo'],
    ['fr-FR', 'Novie vous a écrit.', 'Notification de test de Noevia.', 'Noevia : du nouveau'],
    ['it-IT', 'Novie ti ha scritto.', 'Avviso di prova da Noevia.', 'Noevia: qualcosa di nuovo'],
    ['nb-NO', 'Novie skrev til deg.', 'Testvarsel fra Noevia.', 'Noevia: noe nytt'],
    ['nl-NL', 'Novie heeft je geschreven.', 'Testmelding van Noevia.', 'Noevia: iets nieuws'],
    ['pt-BR', 'Novie escreveu para você.', 'Aviso de teste da Noevia.', 'Noevia: algo novo'],
    ['sv-SE', 'Novie skrev till dig.', 'Testnotis från Noevia.', 'Noevia: något nytt'],
  ];
  for (const [lang, wrote, testWord, unknown] of cases) {
    const sw = loadSw({ href: `https://app.example/sw.js?lang=${lang}` });
    await sw.fire('push', { data: { text: () => JSON.stringify({ v: 1, kind: 'novie-wrote', title: 'INJECTED', body: 'SECRET' }) } });
    assert.equal(sw.shown[0].options.body, wrote, `${lang} novie-wrote`);
    assert.equal(sw.shown[0].options.tag, 'noevia-notice');
    assert.equal(JSON.stringify(sw.shown[0]).includes('SECRET'), false);

    await sw.fire('push', { data: { text: () => JSON.stringify({ v: 1, kind: 'test' }) } });
    assert.equal(sw.shown[1].options.body, testWord, `${lang} test`);
    assert.equal(sw.shown[1].options.tag, 'noevia-notice');

    await sw.fire('push', { data: { text: () => 'not json at all' } });
    assert.equal(sw.shown[2].title, unknown, `${lang} neutral`);
    assert.equal(sw.shown[2].options.tag, 'noevia-notice');
  }
});

test('sw.js shows neutral notice for malformed, unknown or oversized payloads and falls back on bad lang', async () => {
  const sw = loadSw({ href: 'https://app.example/sw.js?lang=xx-YY' });
  const bad = [
    '',
    '{"v":2,"kind":"novie-wrote"}',
    '{"v":"1","kind":"novie-wrote"}',
    '{"v":1,"kind":"other-secret"}',
    '{"v":1}',
    '["novie-wrote"]',
    '"novie-wrote"',
    'null',
    '{bad json',
    JSON.stringify({ v: 1, kind: 'novie-wrote', pad: 'x'.repeat(600) }),
  ];
  for (const text of bad) await sw.fire('push', { data: { text: () => text } });
  assert.equal(sw.shown.length, bad.length);
  for (const n of sw.shown) {
    assert.equal(n.title, 'Noevia: something new');
    assert.equal(n.options.body, undefined);
    assert.equal(n.options.tag, 'noevia-notice');
  }
});

test('sw.js notificationclick skips /device and cross-origin, guards focus(), and opens /#/agents fallback', async () => {
  const posted = [];
  const otherPosted = [];
  const clients = [
    { url: 'https://evil.example/', postMessage: (m) => otherPosted.push(m), focus: async () => { throw new Error('cross-origin'); } },
    { url: 'https://app.example/device?code=1234', postMessage: (m) => otherPosted.push(m), focus: async () => { throw new Error('non-app route'); } },
    { url: 'https://app.example/#/settings', postMessage: (m) => posted.push(m), focus: async () => {} },
  ];
  const sw = loadSw({ clients });
  await sw.fire('notificationclick', { notification: { close() {}, data: { url: 'https://evil.example/phish' } } });
  assert.deepEqual(plain(posted), [{ type: 'noevia:open-novie' }]);
  assert.deepEqual(plain(otherPosted), []);
  assert.deepEqual(plain(sw.opened), []);

  // Focus throws -> falls back to openWindow('/#/agents').
  const swReject = loadSw({
    clients: [{ url: 'https://app.example/ui-v2.html#/chat', postMessage: () => { throw new Error('must not post'); }, focus: async () => { throw new Error('focus denied'); } }],
  });
  await swReject.fire('notificationclick', { notification: { close() {}, data: { url: 'https://evil.example/phish' } } });
  assert.deepEqual(plain(swReject.opened), ['https://app.example/#/agents']);

  // Only /device open -> opens new /#/agents window.
  const swDeviceOnly = loadSw({ clients: [{ url: 'https://app.example/device', focus: async () => { throw new Error('nope'); } }] });
  await swDeviceOnly.fire('notificationclick', { notification: { close() {} } });
  assert.deepEqual(plain(swDeviceOnly.opened), ['https://app.example/#/agents']);
});

test('sw.js pushsubscriptionchange notifies open windows without logging or storing keys', async () => {
  const posted = [];
  const sw = loadSw({ clients: [{ url: 'https://app.example/', postMessage: (m) => posted.push(m) }] });
  await sw.fire('pushsubscriptionchange', { oldSubscription: { endpoint: 'https://fcm.googleapis.com/old' } });
  assert.deepEqual(plain(posted), [{ type: 'noevia:push-subscription-changed' }]);
});

// --- Browser cleanup, ownership, and message-source verification ---

test('isOurWorkerMessage accepts only our /sw.js on this origin', () => {
  const { ex } = loadBrowser();
  assert.equal(ex.isOurWorkerMessage({ source: { scriptURL: 'https://app.example/sw.js?lang=de-DE' } }), true);
  assert.equal(ex.isOurWorkerMessage({ source: { scriptURL: 'https://app.example/other-sw.js' } }), false);
  assert.equal(ex.isOurWorkerMessage({ source: { scriptURL: 'https://evil.example/sw.js' } }), false);
  assert.equal(ex.isOurWorkerMessage({ source: null }), false);
});

test('clearPhoneNoticeBrowser keeps PENDING_CLEAR_KEY on failure, clears it + owner on success, and claim clears foreign owner', async () => {
  const storage = fakeStorage();
  storage.setItem('noevia:phone-notice-owner', 'user-a');
  let unsubResult = false;
  let unregResult = true;
  const reg = {
    active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' },
    pushManager: { getSubscription: async () => makeSub(VALID_KEY, async () => unsubResult) },
    unregister: async () => unregResult,
  };
  const nav = { serviceWorker: { getRegistrations: async () => [reg] } };
  const { ex } = loadBrowser({ localStorage: storage, navigator: nav });

  const fail1 = await ex.clearPhoneNoticeBrowser();
  assert.equal(fail1.ok, false);
  assert.equal(fail1.unsubscribed, false);
  assert.equal(ex.hasPendingNoticeClear(), true, 'keeps pending-clear flag when unsubscribe returns false');
  assert.equal(ex.readNoticeOwner(), 'user-a');

  unsubResult = true;
  unregResult = false;
  const fail2 = await ex.clearPhoneNoticeBrowser();
  assert.equal(fail2.ok, false);
  assert.equal(ex.hasPendingNoticeClear(), true, 'keeps pending-clear flag when unregister returns false');

  unregResult = true;
  const ok = await ex.clearPhoneNoticeBrowser();
  assert.equal(ok.ok, true);
  assert.equal(ex.hasPendingNoticeClear(), false);
  assert.equal(ex.readNoticeOwner(), null);

  // claimPhoneNoticeBrowser clears when owner differs.
  let clearedCount = 0;
  const reg2 = {
    active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' },
    pushManager: { getSubscription: async () => makeSub(VALID_KEY, async () => { clearedCount += 1; return true; }) },
    unregister: async () => true,
  };
  const b2 = loadBrowser({ localStorage: storage, navigator: { serviceWorker: { getRegistrations: async () => [reg2] } } });
  b2.ex.writeNoticeOwner('user-a');
  b2.ex.claimPhoneNoticeBrowser('user-a');
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(clearedCount, 0, 'same owner is kept');
  b2.ex.claimPhoneNoticeBrowser('user-b');
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(clearedCount, 1, 'different owner triggers cleanup');
});

test('clearPhoneNoticeBrowserWithin caps hanging cleanup at timeout', async () => {
  const nav = { serviceWorker: { getRegistrations: () => new Promise(() => {}) } };
  const { ex } = loadBrowser({ navigator: nav });
  assert.equal(await ex.clearPhoneNoticeBrowserWithin(25), 'timeout');
});

// --- Environment detection & honest state derivation ---

test('detectPushEnv and defaultDeviceLabel handle iPad-as-Mac, CriOS, Safari, Chrome, Firefox, Edge and denied', () => {
  const { ex } = loadLib();
  const base = { platform: 'Linux', maxTouchPoints: 0, standalone: false, hasServiceWorker: true, hasPushManager: true, hasNotification: true, permission: 'default' };
  const iosUa = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1';
  const criosUa = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.0.0 Mobile/15E148 Safari/604.1';
  const ipadDesktopUa = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15';
  const chromeUa = 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36';
  const firefoxUa = 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0';
  const edgeUa = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0';

  assert.equal(ex.detectPushEnv({ ...base, userAgent: iosUa, platform: 'iPhone', maxTouchPoints: 5 }), 'ios-tab');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: criosUa, platform: 'iPhone', maxTouchPoints: 5, standalone: false }), 'ios-tab');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: criosUa, platform: 'iPhone', maxTouchPoints: 5, standalone: true }), 'unsupported');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: ipadDesktopUa, platform: 'MacIntel', maxTouchPoints: 5 }), 'ios-tab');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: ipadDesktopUa, platform: 'Linux', maxTouchPoints: 5 }), 'ios-tab');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: iosUa, platform: 'iPhone', maxTouchPoints: 5, standalone: true }), 'ready');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: chromeUa }), 'ready');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: firefoxUa }), 'unsupported');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: edgeUa }), 'unsupported');
  assert.equal(ex.detectPushEnv({ ...base, userAgent: chromeUa, permission: 'denied' }), 'denied');

  assert.equal(ex.defaultDeviceLabel(ipadDesktopUa, 'MacIntel', 5), 'iPad');
  assert.equal(ex.defaultDeviceLabel(ipadDesktopUa, 'Linux', 5), 'iPad');
  assert.equal(ex.defaultDeviceLabel(ipadDesktopUa, 'MacIntel', 0), 'Mac');
});

test('derivePhoneNoticeState requires permission, worker, key match, server this+novie-wrote, and owner match', () => {
  const { ex } = loadLib();
  const base = { load: 'ok', data: VALID_PAYLOAD, env: 'ready', permission: 'granted', hasWorker: true, browserSubscribedKeyMatches: true, ownerMatches: true };
  assert.equal(ex.derivePhoneNoticeState(base).kind, 'on');
  assert.equal(ex.derivePhoneNoticeState({ ...base, pendingClearFailed: true }).kind, 'pending-clear');
  assert.equal(ex.derivePhoneNoticeState({ ...base, permission: 'default' }).kind, 'off');
  assert.equal(ex.derivePhoneNoticeState({ ...base, hasWorker: false }).kind, 'off');
  assert.equal(ex.derivePhoneNoticeState({ ...base, browserSubscribedKeyMatches: false }).kind, 'off');
  assert.equal(ex.derivePhoneNoticeState({ ...base, ownerMatches: false }).kind, 'off');
  assert.equal(ex.derivePhoneNoticeState({ ...base, data: { ...VALID_PAYLOAD, devices: [{ ...VALID_DEVICE, kinds: [] }] } }).kind, 'off');
  assert.equal(ex.derivePhoneNoticeState({ ...base, data: { ...VALID_PAYLOAD, devices: [{ ...VALID_DEVICE, this: false }] } }).kind, 'off');
  assert.equal(ex.derivePhoneNoticeState({ ...base, data: { ...VALID_PAYLOAD, kinds: [] } }).kind, 'hidden');
  assert.equal(ex.derivePhoneNoticeState({ ...base, load: 'off', data: null }).kind, 'hidden');
  assert.equal(ex.derivePhoneNoticeState({ ...base, load: 'error', data: null }).kind, 'error');
});

// --- Serialized controller tests (races, rollback, pending-clear, offline turn-off, 404 cleanup) ---

function makeControllerRig(overrides = {}) {
  let owner = overrides.owner ?? null;
  let pending = overrides.pending ?? false;
  let perm = overrides.permission ?? 'default';
  let reg = overrides.reg ?? null;
  let sub = overrides.sub ?? null;
  const calls = { ask: 0, register: 0, subscribe: 0, save: 0, del: 0, clear: 0, test: 0, fetch: 0 };
  const baseDeps = {
    getEnv: () => ({ userAgent: 'Mozilla/5.0 (Linux; Android 14) Chrome/131.0.0.0 Mobile Safari/537.36', platform: 'Linux', maxTouchPoints: 0, standalone: false, hasServiceWorker: true, hasPushManager: true, hasNotification: true, permission: perm }),
    getLocale: () => 'en-GB',
    getUserId: () => 'user-a',
    getDeviceLabel: () => 'Android',
    fetchNotices: async () => { calls.fetch += 1; return { status: 'ok', data: { key: VALID_KEY, kinds: ['novie-wrote'], devices: [] } }; },
    findRegistration: async () => reg,
    registerWorker: async (url) => { calls.register += 1; reg = { active: { scriptURL: `https://app.example${url}` } }; return reg; },
    getSubscription: async () => sub,
    subscribe: async (_r, keyBuf) => { calls.subscribe += 1; sub = { ...makeSub(VALID_KEY), options: { applicationServerKey: keyBuf } }; return sub; },
    requestPermission: async () => { calls.ask += 1; perm = 'granted'; return perm; },
    extractPayload: () => ({ endpoint: 'https://fcm.googleapis.com/x', p256dh: 'p', auth: 'a', name: 'Android', kinds: ['novie-wrote'] }),
    registerDevice: async () => { calls.save += 1; return { ok: true, id: 'nd_1' }; },
    deleteDevice: async () => { calls.del += 1; return { ok: true }; },
    sendTest: async () => { calls.test += 1; return { ok: true }; },
    clearBrowser: async () => { calls.clear += 1; reg = null; sub = null; pending = false; owner = null; return { ok: true, unsubscribed: true, unregistered: true }; },
    hasPendingClear: () => pending,
    readOwner: () => owner,
    writeOwner: (u) => { owner = u; },
    clearOwner: () => { owner = null; },
  };
  const { ex } = loadLib();
  const ctrl = ex.createPhoneNoticeController({ ...baseDeps, ...overrides.deps });
  return { ctrl, calls, setPerm: (p) => { perm = p; }, setReg: (r) => { reg = r; }, setSub: (s) => { sub = s; }, setOwner: (o) => { owner = o; }, setPending: (p) => { pending = p; }, getOwner: () => owner };
}

test('controller serializes actions and discards stale look answers', async () => {
  const slowLook = deferred();
  let fetchN = 0;
  const rig = makeControllerRig({
    deps: {
      fetchNotices: async () => {
        fetchN += 1;
        if (fetchN === 1) return { status: 'ok', data: { key: VALID_KEY, kinds: ['novie-wrote'], devices: [] } };
        if (fetchN === 2) return slowLook.promise;
        return { status: 'ok', data: { key: VALID_KEY, kinds: ['novie-wrote'], devices: [VALID_DEVICE] } };
      },
    },
  });
  await rig.ctrl.look();
  assert.equal(rig.ctrl.getSnapshot().view.kind, 'off');

  const staleLook = rig.ctrl.look();
  // Two quick taps while turning on: second press must be dropped.
  const t1 = rig.ctrl.turnOn();
  const t2 = rig.ctrl.turnOn();
  await Promise.all([t1, t2]);
  assert.equal(rig.calls.ask, 1, 'double tap only prompts once');
  assert.equal(rig.calls.save, 1, 'double tap only saves once');
  assert.equal(rig.ctrl.getSnapshot().view.kind, 'on');

  // Now the older slow look resolves with empty devices: must be discarded!
  slowLook.resolve({ status: 'ok', data: { key: VALID_KEY, kinds: ['novie-wrote'], devices: [] } });
  await staleLook;
  assert.equal(rig.ctrl.getSnapshot().view.kind, 'on', 'stale look must not overwrite newer on state');
});

test('controller rolls back register+subscribe on partial turnOn failure, and reports rollbackFailed', async () => {
  // 1. subscribe() throws after registerWorker() succeeded -> must clearBrowser().
  const r1 = makeControllerRig({
    deps: { subscribe: async () => { throw new Error('boom'); } },
  });
  await r1.ctrl.look();
  await r1.ctrl.turnOn();
  assert.equal(r1.calls.register, 1);
  assert.equal(r1.calls.clear, 1, 'rolls back worker when subscribe fails');
  assert.equal(r1.ctrl.getSnapshot().view.kind, 'off');

  // 2. Pre-existing matching subscription + server returns too_many -> must still clearBrowser().
  const r2 = makeControllerRig({
    permission: 'granted',
    reg: { active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' } },
    sub: makeSub(VALID_KEY),
    deps: { registerDevice: async () => ({ ok: false, code: 'too_many' }) },
  });
  await r2.ctrl.look();
  await r2.ctrl.turnOn();
  assert.equal(r2.calls.clear, 1, 'clears pre-existing sub when server refuses too_many');
  assert.equal(r2.ctrl.getSnapshot().feedback?.key, 'settings.phoneNotice.tooMany');

  // 3. Rollback itself fails -> pending-clear + rollbackFailed alert.
  const r3 = makeControllerRig({
    deps: {
      registerDevice: async () => ({ ok: false, code: 'error' }),
      clearBrowser: async () => ({ ok: false, unsubscribed: false, unregistered: false }),
    },
  });
  await r3.ctrl.look();
  await r3.ctrl.turnOn();
  assert.equal(r3.ctrl.getSnapshot().view.kind, 'pending-clear');
  assert.equal(r3.ctrl.getSnapshot().feedback?.key, 'settings.phoneNotice.rollbackFailed');
});

test('controller turnOff stays honest when browser clear fails and clears browser even offline', async () => {
  const rFail = makeControllerRig({
    permission: 'granted',
    owner: 'user-a',
    reg: { active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' } },
    sub: makeSub(VALID_KEY),
    deps: {
      fetchNotices: async () => ({ status: 'ok', data: VALID_PAYLOAD }),
      clearBrowser: async () => ({ ok: false, unsubscribed: false, unregistered: true }),
    },
  });
  await rFail.ctrl.look();
  assert.equal(rFail.ctrl.getSnapshot().view.kind, 'on');
  await rFail.ctrl.turnOff();
  assert.equal(rFail.ctrl.getSnapshot().view.kind, 'pending-clear');
  assert.equal(rFail.ctrl.getSnapshot().feedback?.key, 'settings.phoneNotice.turnOffBrowserFailed');

  // Offline server delete (status 0) still ends browser subscription!
  const rOffline = makeControllerRig({
    permission: 'granted',
    owner: 'user-a',
    reg: { active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' } },
    sub: makeSub(VALID_KEY),
    deps: {
      fetchNotices: async () => ({ status: 'ok', data: { key: VALID_KEY, kinds: ['novie-wrote'], devices: [] } }),
      deleteDevice: async () => ({ ok: false, status: 0 }),
    },
  });
  await rOffline.ctrl.look();
  await rOffline.ctrl.turnOff();
  assert.equal(rOffline.calls.clear, 1, 'offline turnOff still ends browser subscription');
  assert.equal(rOffline.ctrl.getSnapshot().view.kind, 'off');
});

test('controller cleans browser on 404/missing kind, leaves browser alone on 500 error, and re-looks on test 404', async () => {
  const r404 = makeControllerRig({
    reg: { active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' } },
    deps: { fetchNotices: async () => ({ status: 'off' }) },
  });
  await r404.ctrl.look();
  assert.equal(r404.calls.clear, 1, '404 clears existing worker');
  assert.equal(r404.ctrl.getSnapshot().view.kind, 'hidden');
  assert.equal(r404.ctrl.getSnapshot().offered, false);

  const r500 = makeControllerRig({
    reg: { active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' } },
    deps: { fetchNotices: async () => ({ status: 'error' }) },
  });
  await r500.ctrl.look();
  assert.equal(r500.calls.clear, 0, '500/error must NOT unregister worker');
  assert.equal(r500.ctrl.getSnapshot().view.kind, 'error');

  let testLookCount = 0;
  const rTest = makeControllerRig({
    permission: 'granted',
    owner: 'user-a',
    reg: { active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' } },
    sub: makeSub(VALID_KEY),
    deps: {
      fetchNotices: async () => { testLookCount += 1; return { status: 'ok', data: testLookCount === 1 ? VALID_PAYLOAD : { key: VALID_KEY, kinds: ['novie-wrote'], devices: [] } }; },
      sendTest: async () => ({ ok: false, code: 'not_found' }),
    },
  });
  await rTest.ctrl.look();
  assert.equal(rTest.ctrl.getSnapshot().view.kind, 'on');
  await rTest.ctrl.sendTest(VALID_DEVICE);
  assert.equal(rTest.ctrl.getSnapshot().view.kind, 'off', 'test 404 triggers re-look and clears stale on');
});

test('syncNoticeLanguage checks waiting before active so en-GB -> de-DE -> en-GB switches back', async () => {
  const registered = [];
  const reg = {
    active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' },
    waiting: { scriptURL: 'https://app.example/sw.js?lang=de-DE' },
  };
  const nav = {
    serviceWorker: {
      getRegistrations: async () => [reg],
      register: async (url) => { registered.push(url); return reg; },
    },
  };
  const { ex } = loadLib({ navigator: nav });
  await ex.syncNoticeLanguage('en-GB');
  assert.deepEqual(plain(registered), ['/sw.js?lang=en-GB']);
});

test('createHerePinger pings immediately and every 30s, tears down when inactive, and stops on 404', async () => {
  const { ex } = loadLib();
  let active = true;
  let pings = 0;
  let tickFn = null;
  let cleared = 0;
  let pingResult = 'ok';
  const pinger = ex.createHerePinger({
    isActive: () => active,
    ensureAvailable: async () => true,
    ping: async () => { pings += 1; return pingResult; },
    setIntervalFn: (fn, ms) => { assert.equal(ms, 30_000); tickFn = fn; return 7; },
    clearIntervalFn: () => { cleared += 1; tickFn = null; },
  });
  await pinger.sync();
  assert.equal(pings, 1);
  tickFn();
  assert.equal(pings, 2);
  active = false;
  await pinger.sync();
  assert.equal(cleared, 1, 'stops timer when page goes inactive/occluded');
  active = true;
  pingResult = 'off';
  await pinger.sync();
  assert.equal(tickFn, null, 'does not start timer after 404');
  pinger.dispose();
});

// --- Privacy, leftover words, pt-BR articles, and search gating ---

test('phone-notice files never log or store endpoints/keys, and settings search has no hardcoded notice words', () => {
  for (const [name, src] of [['phone-notice-browser.ts', BROWSER_SOURCE], ['phone-notice.ts', LIB_SOURCE], ['PhoneNoticeSection.tsx', SECTION_SOURCE]]) {
    for (const bad of [/\bconsole\./, /\blocalStorage\b/, /\bsessionStorage\b/, /\bindexedDB\b/, /\bcaches\b/]) {
      assert.equal(bad.test(src), false, `${name} must not use ${bad}`);
    }
  }
  const searchMod = {};
  vm.runInNewContext(transpile(SEARCH_FILE), { exports: searchMod, require: () => ({}) });
  assert.deepEqual(plain(searchMod.searchSettings(['General'], 'phone notice')), [], 'General must not match when not offered');
  assert.deepEqual(plain(searchMod.searchSettings(['General'], 'novie wrote')), [], 'General must not match when not offered');
});

test('all 9 locales carry every settings.phoneNotice.* key with no leftover phone words and consistent pt-BR articles', () => {
  const loadLocale = (file) => {
    const ex = {};
    vm.runInNewContext(transpile(path.join(I18N_DIR, file)), { exports: ex, require: () => ({}) });
    return Object.values(ex).find((v) => v && typeof v === 'object') || {};
  };
  const en = loadLocale('en-GB.ts');
  const keys = Object.keys(en).filter((k) => k.startsWith('settings.phoneNotice.') || k === 'settings.words.phoneNotice');
  assert.ok(keys.length >= 36, 'expected all phone notice i18n keys incl. rollback/turnOffBrowser/pendingClear');
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const table = loadLocale(`${loc}.ts`);
    for (const k of keys) {
      assert.equal(typeof table[k], 'string', `${loc} missing ${k}`);
      assert.ok(table[k].trim().length > 0, `${loc} empty ${k}`);
      if (k.startsWith('settings.phoneNotice.')) {
        assert.equal(/\b(phone|telefon|handy|teléfono|téléphone|telefono|telefoon|telefone)\b/i.test(table[k]), false, `${loc} ${k} has leftover phone word: ${table[k]}`);
      }
    }
  }
  const pt = loadLocale('pt-BR.ts');
  assert.equal(/\ba Noevia\b|\bda Noevia\b/.test(pt['settings.phoneNotice.iosTab']), false);
  assert.equal(/\ba Noevia\b|\bda Noevia\b/.test(pt['settings.phoneNotice.unsupported']), false);
  assert.equal(en['settings.phoneNotice.toggle'], 'Tell this device when Novie writes');
  assert.equal(en['settings.phoneNotice.testSent'].toLowerCase().includes('arrived'), false);
});
