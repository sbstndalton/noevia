'use strict';
// Phone notice ("Novie wrote"): sandboxed service worker tests, pure state/env/API tests,
// presence ping timer tests, language sync/cleanup tests, privacy/hygiene invariants, and i18n parity.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const WEB_ROOT = path.join(__dirname, '..', '..');
const SW_FILE = path.join(WEB_ROOT, 'public', 'sw.js');
const LIB_FILE = path.join(WEB_ROOT, 'src', 'shared', 'phone-notice.ts');
const SECTION_FILE = path.join(WEB_ROOT, 'src', 'v2', 'shell', 'PhoneNoticeSection.tsx');
const I18N_DIR = path.join(WEB_ROOT, 'src', 'v2', 'i18n', 'settings');
const SEARCH_FILE = path.join(WEB_ROOT, 'src', 'v2', 'lib', 'settings-search.ts');

const SW_SOURCE = fs.readFileSync(SW_FILE, 'utf8');
const LIB_SOURCE = fs.readFileSync(LIB_FILE, 'utf8');
const SECTION_SOURCE = fs.readFileSync(SECTION_FILE, 'utf8');

function transpile(filePath) {
  return ts.transpileModule(fs.readFileSync(filePath, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
  }).outputText;
}

/** Loads public/sw.js into an isolated VM sandbox with a fake ServiceWorkerGlobalScope. */
function loadSw({ href = 'https://app.example/sw.js?lang=en-GB', clients = [] } = {}) {
  const listeners = new Map();
  const shown = [];
  const opened = [];
  const self = {
    location: new URL(href),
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
    },
  };
  vm.runInNewContext(SW_SOURCE, { self, URL, Set, JSON, Object, console: { log() { throw new Error('sw logged'); } } });
  const fire = async (type, event = {}) => {
    const waited = [];
    const e = { ...event, waitUntil(p) { waited.push(p); } };
    for (const fn of listeners.get(type) || []) fn(e);
    await Promise.all(waited);
  };
  return { listeners, shown, opened, fire };
}

/** Loads src/shared/phone-notice.ts with a controllable fake apiFetch and optional navigator/window. */
function loadLib({ apiFetch = async () => new Response('', { status: 404 }), navigator, window, Notification } = {}) {
  const ex = {};
  const ctx = {
    exports: ex,
    require: (id) => (id === './api' ? { apiFetch } : {}),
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
    ...(window ? { window } : {}),
    ...(Notification ? { Notification } : {}),
  };
  vm.runInNewContext(transpile(LIB_FILE), ctx);
  return ex;
}

const plain = (value) => JSON.parse(JSON.stringify(value));
const VALID_KEY = Buffer.concat([Buffer.from([0x04]), Buffer.alloc(64, 0x2a)]).toString('base64url');
const OTHER_KEY = Buffer.concat([Buffer.from([0x04]), Buffer.alloc(64, 0x3b)]).toString('base64url');
const VALID_DEVICE = { id: 'nd_1', name: 'iPhone', added: '2026-12-20T12:00:00.000Z', this: true, kinds: ['novie-wrote'], state: 'ok' };
const VALID_PAYLOAD = { key: VALID_KEY, kinds: ['novie-wrote'], devices: [VALID_DEVICE] };

// --- Service worker tests ---

test('sw.js registers ONLY push, notificationclick and pushsubscriptionchange (no fetch, no cache, no storage)', () => {
  const { listeners } = loadSw();
  assert.deepEqual([...listeners.keys()].sort(), ['notificationclick', 'push', 'pushsubscriptionchange']);
  assert.equal(listeners.has('fetch'), false, 'must never intercept fetch');
  for (const forbidden of [/\bcaches\b/, /\blocalStorage\b/, /\bsessionStorage\b/, /\bindexedDB\b/, /\bconsole\./, /\bfetch\s*\(/]) {
    assert.equal(forbidden.test(SW_SOURCE), false, `sw.js must not reference ${forbidden}`);
  }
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
    assert.equal(sw.shown.length, 1);
    assert.equal(sw.shown[0].options.body, wrote, `${lang} novie-wrote`);
    assert.equal(sw.shown[0].options.tag, 'noevia-notice');
    assert.equal(JSON.stringify(sw.shown[0]).includes('INJECTED'), false);
    assert.equal(JSON.stringify(sw.shown[0]).includes('SECRET'), false);

    await sw.fire('push', { data: { text: () => JSON.stringify({ v: 1, kind: 'test' }) } });
    assert.equal(sw.shown[1].options.body, testWord, `${lang} test`);
    assert.equal(sw.shown[1].options.tag, 'noevia-notice');

    await sw.fire('push', { data: { text: () => 'not json at all' } });
    assert.equal(sw.shown[2].title, unknown, `${lang} neutral`);
    assert.equal(sw.shown[2].options.tag, 'noevia-notice');
  }
});

test('sw.js shows neutral notice for every malformed, unknown or oversized payload and falls back on bad lang', async () => {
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
  for (const text of bad) {
    await sw.fire('push', { data: { text: () => text } });
  }
  assert.equal(sw.shown.length, bad.length);
  for (const n of sw.shown) {
    assert.equal(n.title, 'Noevia: something new');
    assert.equal(n.options.body, undefined);
    assert.equal(n.options.tag, 'noevia-notice');
    assert.equal(JSON.stringify(n).includes('secret'), false);
  }
});

test('sw.js notificationclick closes notice, focuses same-origin window and falls back to fixed /#/agents', async () => {
  let closed = false;
  let focused = false;
  const posted = [];
  const otherPosted = [];
  const clients = [
    { url: 'https://evil.example/steal', postMessage: (m) => otherPosted.push(m), focus: async () => { throw new Error('must not focus cross-origin'); } },
    { url: 'https://app.example/#/settings', postMessage: (m) => posted.push(m), focus: async () => { focused = true; } },
  ];
  const sw = loadSw({ clients });
  await sw.fire('notificationclick', { notification: { close() { closed = true; }, data: { url: 'https://evil.example/phish' } } });
  assert.equal(closed, true);
  assert.equal(focused, true);
  assert.deepEqual(plain(posted), [{ type: 'noevia:open-novie' }]);
  assert.deepEqual(plain(otherPosted), []);
  assert.deepEqual(plain(sw.opened), []);

  // No window open: opens fixed /#/agents, never push data URL.
  const swEmpty = loadSw({ clients: [] });
  await swEmpty.fire('notificationclick', { notification: { close() {}, data: { url: 'https://evil.example/phish' } } });
  assert.deepEqual(plain(swEmpty.opened), ['https://app.example/#/agents']);
});

test('sw.js pushsubscriptionchange notifies open windows without logging or storing keys', async () => {
  const posted = [];
  const sw = loadSw({ clients: [{ url: 'https://app.example/', postMessage: (m) => posted.push(m) }] });
  await sw.fire('pushsubscriptionchange', { oldSubscription: { endpoint: 'https://fcm.googleapis.com/old' } });
  assert.deepEqual(plain(posted), [{ type: 'noevia:push-subscription-changed' }]);
});

// --- Environment detection & honest state derivation ---

test('detectPushEnv handles iOS tabs, standalone, Safari, Chrome, blocked browsers and denied', () => {
  const lib = loadLib();
  const base = { platform: 'Linux', maxTouchPoints: 0, standalone: false, hasServiceWorker: true, hasPushManager: true, hasNotification: true, permission: 'default' };
  const iosUa = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1';
  const ipadDesktopUa = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15';
  const chromeUa = 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36';
  const safariMacUa = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15';
  const firefoxUa = 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0';
  const edgeUa = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0';
  const operaUa = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36 OPR/116.0.0.0';
  const samsungUa = 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/125.0.0.0 Mobile SamsungBrowser/27.0 Safari/537.36';

  assert.equal(lib.detectPushEnv({ ...base, userAgent: iosUa, platform: 'iPhone', maxTouchPoints: 5, standalone: false }), 'ios-tab');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: ipadDesktopUa, platform: 'MacIntel', maxTouchPoints: 5, standalone: false }), 'ios-tab');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: iosUa, platform: 'iPhone', maxTouchPoints: 5, standalone: true }), 'ready');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148', platform: 'iPhone', maxTouchPoints: 5, standalone: true }), 'ready');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: chromeUa }), 'ready');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: safariMacUa, platform: 'MacIntel' }), 'ready');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: firefoxUa }), 'unsupported');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: edgeUa }), 'unsupported');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: operaUa }), 'unsupported');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: samsungUa }), 'unsupported');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: chromeUa, hasPushManager: false }), 'unsupported');
  assert.equal(lib.detectPushEnv({ ...base, userAgent: chromeUa, permission: 'denied' }), 'denied');
});

test('derivePhoneNoticeState reflects every honest state and never lies about on', () => {
  const lib = loadLib();
  const base = { load: 'ok', data: VALID_PAYLOAD, env: 'ready', browserSubscribedKeyMatches: true };
  assert.equal(lib.derivePhoneNoticeState({ ...base, load: 'loading' }).kind, 'loading');
  assert.equal(lib.derivePhoneNoticeState({ ...base, load: 'off', data: null }).kind, 'hidden');
  assert.equal(lib.derivePhoneNoticeState({ ...base, data: { ...VALID_PAYLOAD, kinds: [] } }).kind, 'hidden');
  assert.equal(lib.derivePhoneNoticeState({ ...base, load: 'error', data: null }).kind, 'error');
  assert.equal(lib.derivePhoneNoticeState({ ...base, env: 'ios-tab' }).kind, 'ios-tab');
  assert.equal(lib.derivePhoneNoticeState({ ...base, env: 'unsupported' }).kind, 'unsupported');
  assert.equal(lib.derivePhoneNoticeState({ ...base, serverRefusedPush: true }).kind, 'unsupported');
  assert.equal(lib.derivePhoneNoticeState({ ...base, env: 'denied' }).kind, 'denied');
  assert.deepEqual(plain(lib.derivePhoneNoticeState({ ...base, switchingTo: true })), { kind: 'switching', target: true });
  assert.deepEqual(plain(lib.derivePhoneNoticeState({ ...base, switchingTo: false })), { kind: 'switching', target: false });
  assert.equal(lib.derivePhoneNoticeState(base).kind, 'on');
  // Must be "off" if browser subscription is missing or key does not match.
  assert.equal(lib.derivePhoneNoticeState({ ...base, browserSubscribedKeyMatches: false }).kind, 'off');
  // Must be "off" if server does not have this device.
  assert.equal(lib.derivePhoneNoticeState({ ...base, data: { ...VALID_PAYLOAD, devices: [{ ...VALID_DEVICE, this: false }] } }).kind, 'off');
  // Failing state with since.
  const failing = lib.derivePhoneNoticeState({ ...base, data: { ...VALID_PAYLOAD, devices: [{ ...VALID_DEVICE, state: 'failing', since: '2026-12-25T10:00:00.000Z' }] } });
  assert.equal(failing.kind, 'failing');
  assert.equal(failing.since, '2026-12-25T10:00:00.000Z');
});

test('subscriptionMatchesKey checks exact VAPID public key bytes', () => {
  const lib = loadLib();
  const matching = { options: { applicationServerKey: lib.base64UrlToBytes(VALID_KEY).buffer } };
  const wrong = { options: { applicationServerKey: lib.base64UrlToBytes(OTHER_KEY).buffer } };
  assert.equal(lib.subscriptionMatchesKey(matching, VALID_KEY), true);
  assert.equal(lib.subscriptionMatchesKey(wrong, VALID_KEY), false);
  assert.equal(lib.subscriptionMatchesKey(null, VALID_KEY), false);
  assert.equal(lib.subscriptionMatchesKey({ options: {} }, VALID_KEY), false);
});

// --- API client & lifecycle tests ---

test('API client maps 404, 400 not_a_push_service, 409 too_many, 202, 429 and 204 cleanly', async () => {
  const calls = [];
  const respond = (url, init = {}) => {
    calls.push({ url, method: init.method || 'GET', body: init.body });
    if (url === '/api/notices') return new Response(JSON.stringify(VALID_PAYLOAD), { status: 200 });
    if (url === '/api/notices/devices' && init.body.includes('bad-host')) return new Response(JSON.stringify({ code: 'not_a_push_service' }), { status: 400 });
    if (url === '/api/notices/devices' && init.body.includes('full-account')) return new Response(JSON.stringify({ code: 'too_many' }), { status: 409 });
    if (url === '/api/notices/devices') return new Response(JSON.stringify({ id: 'nd_new' }), { status: 201 });
    if (url === '/api/notices/devices/nd_1' && init.method === 'DELETE') return new Response(null, { status: 204 });
    if (url === '/api/notices/devices/nd_1/test') return new Response(null, { status: 202 });
    if (url === '/api/notices/devices/nd_rate/test') return new Response(null, { status: 429 });
    if (url === '/api/notices/here') return new Response(null, { status: 204 });
    return new Response(null, { status: 404 });
  };
  const lib = loadLib({ apiFetch: async (u, i) => respond(u, i) });
  assert.deepEqual((await lib.fetchNotices()).status, 'ok');
  assert.equal(lib.noticesAvailableCached(), true);
  assert.deepEqual(plain(await lib.registerNoticeDevice({ endpoint: 'https://bad-host/x', p256dh: 'a', auth: 'b', name: 'Phone', kinds: ['novie-wrote'] })), { ok: false, code: 'not_a_push_service' });
  assert.deepEqual(plain(await lib.registerNoticeDevice({ endpoint: 'https://full-account/x', p256dh: 'a', auth: 'b', name: 'Phone', kinds: ['novie-wrote'] })), { ok: false, code: 'too_many' });
  assert.deepEqual(plain(await lib.registerNoticeDevice({ endpoint: 'https://fcm.googleapis.com/x', p256dh: 'a', auth: 'b', name: 'Phone', kinds: ['novie-wrote'] })), { ok: true, id: 'nd_new' });
  assert.deepEqual(plain(await lib.deleteNoticeDevice('nd_1')), { ok: true });
  assert.deepEqual(plain(await lib.sendTestNotice('nd_1')), { ok: true });
  assert.deepEqual(plain(await lib.sendTestNotice('nd_rate')), { ok: false, code: 'rate_limited' });
  assert.equal(await lib.pingNoticesHere(), 'ok');

  // 404 turns cached availability off.
  const libOff = loadLib({ apiFetch: async () => new Response(null, { status: 404 }) });
  assert.equal((await libOff.fetchNotices()).status, 'off');
  assert.equal(libOff.noticesAvailableCached(), false);
  assert.equal(await libOff.pingNoticesHere(), 'off');
});

test('syncNoticeLanguage updates only an existing registration, and clearPhoneNoticeBrowser cleans up', async () => {
  const registered = [];
  let unsubscribed = false;
  let unregistered = false;
  const reg = {
    active: { scriptURL: 'https://app.example/sw.js?lang=en-GB' },
    pushManager: { getSubscription: async () => ({ unsubscribe: async () => { unsubscribed = true; return true; } }) },
    unregister: async () => { unregistered = true; return true; },
  };
  let hasReg = false;
  const nav = {
    serviceWorker: {
      getRegistrations: async () => (hasReg ? [reg] : []),
      register: async (url) => { registered.push(url); return reg; },
    },
  };
  const lib = loadLib({ navigator: nav, window: { location: { origin: 'https://app.example' } } });
  await lib.syncNoticeLanguage('de-DE');
  assert.deepEqual(plain(registered), [], 'must not register SW when not already enabled');

  hasReg = true;
  await lib.syncNoticeLanguage('en-GB');
  assert.deepEqual(plain(registered), [], 'no-op when lang already matches');
  await lib.syncNoticeLanguage('de-DE');
  assert.deepEqual(plain(registered), ['/sw.js?lang=de-DE']);

  await lib.clearPhoneNoticeBrowser();
  assert.equal(unsubscribed, true);
  assert.equal(unregistered, true);
});

test('createHerePinger pings immediately and every 30s only while active, and stops on 404', async () => {
  const lib = loadLib();
  let active = false;
  let available = true;
  let pingResult = 'ok';
  let pings = 0;
  let tickFn = null;
  let cleared = 0;

  const pinger = lib.createHerePinger({
    isActive: () => active,
    ensureAvailable: async () => available,
    ping: async () => { pings += 1; return pingResult; },
    setIntervalFn: (fn, ms) => { assert.equal(ms, 30_000); tickFn = fn; return 7; },
    clearIntervalFn: () => { cleared += 1; tickFn = null; },
  });

  await pinger.sync();
  assert.equal(pings, 0, 'does not ping while locked/hidden');

  active = true;
  await pinger.sync();
  assert.equal(pings, 1, 'pings immediately when active');
  tickFn();
  assert.equal(pings, 2, 'pings on interval');

  pingResult = 'off';
  tickFn();
  await Promise.resolve();
  assert.equal(cleared, 1, 'stops when server returns 404');

  pinger.dispose();
});

// --- Security hygiene, settings search, and i18n parity ---

test('phone-notice.ts and PhoneNoticeSection.tsx never log or write to browser storage', () => {
  for (const [name, src] of [['phone-notice.ts', LIB_SOURCE], ['PhoneNoticeSection.tsx', SECTION_SOURCE]]) {
    for (const bad of [/\bconsole\./, /\blocalStorage\b/, /\bsessionStorage\b/, /\bindexedDB\b/, /\bcaches\b/]) {
      assert.equal(bad.test(src), false, `${name} must not use ${bad}`);
    }
  }
  assert.equal(SECTION_SOURCE.includes('arrived'), false, 'must say sent, never arrived');
});

test('all 9 locales carry every settings.phoneNotice.* key and settings search finds General', () => {
  const loadLocale = (file) => {
    const ex = {};
    vm.runInNewContext(transpile(path.join(I18N_DIR, file)), { exports: ex, require: () => ({}) });
    return Object.values(ex).find((v) => v && typeof v === 'object') || {};
  };
  const en = loadLocale('en-GB.ts');
  const keys = Object.keys(en).filter((k) => k.startsWith('settings.phoneNotice.') || k === 'settings.words.phoneNotice');
  assert.ok(keys.length >= 30, 'expected all phone notice i18n keys');
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const table = loadLocale(`${loc}.ts`);
    for (const k of keys) {
      assert.equal(typeof table[k], 'string', `${loc} missing ${k}`);
      assert.ok(table[k].trim().length > 0, `${loc} empty ${k}`);
    }
  }
  assert.equal(en['settings.phoneNotice.toggle'], 'Tell this device when Novie writes');
  assert.ok(en['settings.phoneNotice.privacy'].includes('Apple'));
  assert.ok(en['settings.phoneNotice.privacy'].includes('Google'));
  assert.equal(en['settings.phoneNotice.testSent'].toLowerCase().includes('arrived'), false);
  assert.equal(en['settings.phoneNotice.testSent'].toLowerCase().includes('sent'), true);

  const searchMod = {};
  vm.runInNewContext(transpile(SEARCH_FILE), { exports: searchMod, require: () => ({}) });
  assert.deepEqual(plain(searchMod.searchSettings(['Appearance', 'General', 'Account'], 'phone notice').map((h) => h.id)), ['General']);
  assert.deepEqual(plain(searchMod.searchSettings(['Appearance', 'General', 'Account'], 'phone').map((h) => h.id)), ['General']);
  assert.deepEqual(plain(searchMod.searchSettings(['Appearance', 'General', 'Account'], 'device').map((h) => h.id)), ['General']);
  const deWords = loadLocale('de-DE.ts')['settings.words.phoneNotice'];
  const deHits = searchMod.searchSettings(['General'], 'Handy', searchMod.withLocalWords(searchMod.SETTINGS_KEYWORDS, { General: deWords }));
  const deDeviceHits = searchMod.searchSettings(['General'], 'Gerät', searchMod.withLocalWords(searchMod.SETTINGS_KEYWORDS, { General: deWords }));
  assert.deepEqual(plain(deHits.map((h) => h.id)), ['General']);
  assert.deepEqual(plain(deDeviceHits.map((h) => h.id)), ['General']);
});
