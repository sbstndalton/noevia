'use strict';
// Phone notice ("Novie wrote"): the service worker in a sandbox; the controller and its mark against a made-up browser and server, with the real clean-up,
// two accounts, two tabs and every step that can fail, hang or be cut off;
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
  // Keep the real ANSWER_MS (1000ms) instead of clamping to 30ms so busy test hosts never time out MessageChannel replies.
  vm.runInNewContext(SW_SOURCE, { self, URL, Set, JSON, Object, Promise, MessageChannel, clearTimeout, setTimeout, console: { log() { throw new Error('sw logged'); } } });
  const fire = async (type, event = {}) => {
    const waited = [];
    const e = { ...event, waitUntil(p) { waited.push(p); } };
    for (const fn of listeners.get(type) || []) fn(e);
    await Promise.all(waited);
    return waited.length;
  };
  return { listeners, shown, opened, fire, get skipWaitingCalled() { return skipWaitingCalled; }, get claimCalled() { return claimCalled; } };
}

/** The long limits must not keep this process waiting for a step that a test holds back for good. */
const later = (fn, ms) => { const t = setTimeout(fn, ms); if (ms >= 5000) t.unref(); return t; };
function loadBrowser({ localStorage = fakeStorage(), navigator, window = { location: { origin: 'https://app.example' } } } = {}) {
  const ex = {};
  vm.runInNewContext(transpile(BROWSER_FILE), {
    exports: ex,
    require: (id) => (id === './safe-storage' ? safeStorageModule({ localStorage }) : {}),
    localStorage,
    URL,
    Set,
    Promise,
    setTimeout: later,
    clearTimeout,
    ...(navigator ? { navigator } : {}),
    window,
  });
  return { ex, localStorage };
}

function loadLib({ apiFetch = async () => new Response('', { status: 404 }), navigator, window = { location: { origin: 'https://app.example' } }, Notification, localStorage = fakeStorage(), replaced = () => false } = {}) {
  const browserMod = loadBrowser({ localStorage, navigator, window }).ex;
  const ex = {};
  vm.runInNewContext(transpile(LIB_FILE), {
    exports: ex,
    require: (id) => {
      if (id === './api') return { apiFetch };
      if (id === './account-session') return { accountChangedElsewhere: replaced };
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
    Error,
    setTimeout: later,
    clearTimeout,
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
  assert.equal(await sw.fire('install'), 1, 'install waits for skipWaiting');
  assert.equal(await sw.fire('activate'), 1);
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

const ALARM_WORDS = {
  'en-GB': ['A new device opened Novie.', 'The password for Novie was changed or removed.', 'Too many wrong passwords for Novie.'],
  'en-US': ['A new device opened Novie.', 'The password for Novie was changed or removed.', 'Too many wrong passwords for Novie.'],
  'de-DE': ['Ein neues Gerät hat Novie geöffnet.', 'Das Passwort für Novie wurde geändert oder entfernt.', 'Zu viele falsche Passwörter für Novie.'],
  'es-ES': ['Un dispositivo nuevo abrió Novie.', 'La contraseña de Novie se cambió o se quitó.', 'Demasiadas contraseñas incorrectas para Novie.'],
  'fr-FR': ['Un nouvel appareil a ouvert Novie.', 'Le mot de passe de Novie a été modifié ou supprimé.', 'Trop de mots de passe incorrects pour Novie.'],
  'it-IT': ['Un nuovo dispositivo ha aperto Novie.', 'La password di Novie è stata cambiata o rimossa.', 'Troppe password errate per Novie.'],
  'nb-NO': ['En ny enhet åpnet Novie.', 'Passordet for Novie ble endret eller fjernet.', 'For mange feil passord for Novie.'],
  'nl-NL': ['Een nieuw apparaat heeft Novie geopend.', 'Het wachtwoord voor Novie is gewijzigd of verwijderd.', 'Te veel verkeerde wachtwoorden voor Novie.'],
  'pt-BR': ['Um novo dispositivo abriu a Novie.', 'A senha da Novie foi alterada ou removida.', 'Muitas senhas erradas para a Novie.'],
  'sv-SE': ['En ny enhet öppnade Novie.', 'Lösenordet för Novie ändrades eller togs bort.', 'För många fel lösenord för Novie.'],
};
test('the three alarms: fixed words in every language, a tag of their own that nothing else replaces, and nothing out of the push', async () => {
  for (const [lang, words] of Object.entries(ALARM_WORDS)) {
    const sw = loadSw({ href: `https://app.example/sw.js?lang=${lang}` });
    for (const kind of ['new-device', 'password-changed', 'wrong-tries', 'novie-wrote']) await sw.fire('push', { data: { text: () => JSON.stringify({ v: 1, kind, device: 'SECRET', from: 'SECRET' }) } });
    assert.deepEqual(sw.shown.slice(0, 3).map((n) => n.options.body), words, lang);
    assert.deepEqual(sw.shown.map((n) => n.options.tag), ['noevia-notice-new-device', 'noevia-notice-password-changed', 'noevia-notice-wrong-tries', 'noevia-notice']);
    assert.equal(JSON.stringify(sw.shown).includes('SECRET'), false);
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

/** A window: `app` answers the worker's question as the signed-in app does; without it nobody listens (signed out, or asleep). */
const win = (url, { app = false, focus = async () => {} } = {}) => {
  const got = []; let focused = 0;
  return { url, got, get focused() { return focused; }, focus: async () => { await focus(); focused += 1; }, postMessage(m, ports) { got.push(plain(m).type); if (app && m.type === 'noevia:can-open') ports[0].postMessage(true); } };
};
test('a tap leads the signed-in app to Novie; a signed-out tab at the same address, /device and other sites are not used', async () => {
  const tap = async (...clients) => { const sw = loadSw({ clients }); await sw.fire('notificationclick', { notification: { close() {}, data: { url: 'https://evil.example/phish' } } }); return plain(sw.opened); };
  const foreign = win('https://evil.example/', { app: true }), device = win('https://app.example/device?code=1234', { app: true }), out = win('https://app.example/'), app = win('https://app.example/#/settings', { app: true });
  assert.deepEqual(await tap(foreign, device, out, app), []);
  assert.deepEqual(app.got, ['noevia:can-open', 'noevia:open-novie']); assert.equal(app.focused, 1);
  assert.deepEqual([foreign.got, device.got, foreign.focused, device.focused, out.focused], [[], [], 0, 0, 0]);
  assert.deepEqual(out.got, ['noevia:can-open'], 'asked, but it is nobody’s app');
  assert.deepEqual(await tap(win('https://app.example/')), ['https://app.example/#/agents'], 'only a signed-out tab: a new one opens');
  const stuck = win('https://app.example/ui-v2.html#/chat', { app: true, focus: async () => { throw new Error('denied'); } });
  assert.deepEqual(await tap(stuck), ['https://app.example/#/agents']); assert.deepEqual(stuck.got, ['noevia:can-open']);
  assert.deepEqual(await tap(), ['https://app.example/#/agents']);
});

test('a press opens the page it was switched on from, with a window of it and without one; a window of the other page is left alone', async () => {
  const TODAY = ['/', '/ui-v2.html', '/index.html'], NEXT = ['/next', '/next/', '/ui-next.html'];
  for (const [query, own, other, opens] of [['', TODAY, NEXT, 'https://app.example/#/agents'], ['&page=next', NEXT, TODAY, 'https://app.example/next#/agents'], ['&page=https://evil.example', TODAY, NEXT, 'https://app.example/#/agents']]) {
    const tap = async (...clients) => { const sw = loadSw({ href: `https://app.example/sw.js?lang=en-GB${query}`, clients }); await sw.fire('notificationclick', { notification: { close() {} } }); return plain(sw.opened); };
    assert.deepEqual(await tap(), [opens], `${query}: no window`);
    for (const path of own) { const w = win(`https://app.example${path}#/chat`, { app: true }); assert.deepEqual(await tap(w), [], path); assert.equal(w.focused, 1); assert.deepEqual(w.got, ['noevia:can-open', 'noevia:open-novie']); }
    for (const path of other) { const w = win(`https://app.example${path}#/chat`, { app: true }); assert.deepEqual(await tap(w), [opens], path); assert.deepEqual([w.focused, w.got], [0, []]); }
  }
});

test('the page he switches it on from stands in the worker’s address, and stays when only the language changes', async () => {
  for (const next of [true, false]) {
    const w = world(), t = w.tab('a'); t.ex.setPhoneNoticePage(next); await t.c.look(); await t.c.turnOn(); assert.equal(t.view, 'on');
    const page = () => new URL(w.reg.active.scriptURL).searchParams.get('page');
    assert.equal(page(), next ? 'next' : null);
    // The other page looks at it, in another language.
    const u = w.tab('a'); u.ex.setPhoneNoticePage(!next); await u.ex.syncNoticeLanguage('de-DE');
    assert.match(w.reg.active.scriptURL, /lang=de-DE/); assert.equal(page(), next ? 'next' : null);
    w.calls.length = 0; await u.ex.syncNoticeLanguage('de-DE'); assert.ok(!w.calls.includes('register'));
    // Switched on again from there.
    await u.c.look(); await u.c.turnOff(); await u.c.turnOn(); assert.equal(page(), next ? null : 'next');
  }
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

test('what stands on the card: "on" needs the server’s entry with the kind and everything here; what is stuck is only said where it is offered', () => {
  const { ex } = loadLib();
  const base = { load: 'ok', data: VALID_PAYLOAD, env: 'ready', alive: true };
  const kind = (more) => ex.derivePhoneNoticeState({ ...base, ...more }).kind;
  assert.equal(kind({}), 'on');
  assert.equal(kind({ alive: false }), 'off');
  assert.equal(kind({ data: { ...VALID_PAYLOAD, devices: [{ ...VALID_DEVICE, kinds: [] }] } }), 'off');
  assert.equal(kind({ data: { ...VALID_PAYLOAD, devices: [{ ...VALID_DEVICE, this: false }] } }), 'off');
  assert.equal(kind({ stuck: true }), 'pending-clear');
  assert.equal(kind({ stuck: true, load: 'off', data: null }), 'hidden');
  assert.equal(kind({ stuck: true, data: { ...VALID_PAYLOAD, kinds: [] } }), 'hidden');
  assert.equal(kind({ stuck: true, load: 'error', data: null }), 'error');
});

// --- The mark and the controller, with the real clean-up ---

const MARK = 'noevia:phone-notice';
const ANDROID = 'Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36';
const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));

/** One browser with one server. `tab()` is a page in it: closing one is leaving it; `at(step)` holds, breaks or cuts a step. */
function world() {
  const w = { storage: fakeStorage(), calls: [], reg: null, perm: 'default', cookie: 'a', offered: { a: true, b: true }, status: 200, kinds: ['novie-wrote'], devices: [], hold: {}, fail: {} };
  const step = async (name) => { w.calls.push(name); if (w.hold[name]) await w.hold[name].promise; if (w.fail[name]) throw new Error(`${name} fails`); };
  const newReg = (url) => {
    const reg = { active: { scriptURL: `https://app.example${url}` }, sub: null };
    reg.pushManager = {
      getSubscription: async () => { await step('getSubscription'); return reg.sub; },
      subscribe: async (o) => { await step('subscribe'); if (w.reg !== reg) throw new Error('not registered'); const sub = { ...makeSub(VALID_KEY), endpoint: `https://fcm.googleapis.com/x/${w.calls.length}`, options: { applicationServerKey: o.applicationServerKey } }; sub.unsubscribe = async () => { await step('unsubscribe'); if (w.refuse) return false; if (reg.sub === sub) reg.sub = null; return true; }; reg.sub = sub; return sub; },
    };
    reg.unregister = async () => { await step('unregister'); if (w.refuse) return false; if (w.reg === reg) w.reg = null; reg.sub = null; return true; };
    return reg;
  };
  /** Whose notices still arrive here: what the server would send to, and this browser would take. */
  w.arrivesFor = () => w.devices.filter((d) => w.reg?.sub && d.endpoint === w.reg.sub.endpoint).map((d) => d.who);
  w.appear = () => { w.reg = newReg('/sw.js?lang=en-GB'); };
  w.mark = () => JSON.parse(w.storage.getItem(MARK));
  w.tab = (user = w.cookie, { controlled = false } = {}) => {
    // A page that is closed goes no step further, whatever the browser or the server had begun for it.
    const life = { closed: false }; const here = async (p) => { const v = await p.then((x) => [x], (e) => [null, e]); if (life.closed) await new Promise(() => {}); if (v[1]) throw v[1]; return v[0]; };
    const seenSub = (sub) => (sub ? { endpoint: sub.endpoint, options: sub.options, getKey: sub.getKey, unsubscribe: () => here(sub.unsubscribe()) } : null);
    const seen = (reg) => (reg ? { get active() { return reg.active; }, get waiting() { return reg.waiting; }, pushManager: { getSubscription: () => here(reg.pushManager.getSubscription().then(seenSub)), subscribe: (o) => here(reg.pushManager.subscribe(o).then(seenSub)) }, unregister: () => here(reg.unregister()) } : null);
    const navigator = { userAgent: ANDROID, platform: 'Linux', maxTouchPoints: 0, serviceWorker: {
      get controller() { return controlled ? w.reg?.active ?? null : null; },
      getRegistrations: () => { const there = w.reg; return here(step('getRegistrations').then(() => (there && there === w.reg ? [seen(there)] : []))); },
      register: async (url) => { await step('register'); if (w.reg) w.reg.active = { scriptURL: `https://app.example${url}` }; else w.reg = newReg(url); return here(Promise.resolve(seen(w.reg))); },
      get ready() { return Promise.resolve(seen(w.reg)); },
    } };
    const Notification = { get permission() { return w.perm; }, requestPermission: async () => { await here(step('ask')); w.perm = w.answer ?? 'granted'; return w.perm; } };
    const apiFetch = async (url, init = {}) => {
      const method = init.method ?? 'GET';
      const who = w.cookie; // the cookie at the moment of sending
      const name = method === 'GET' ? 'list' : url.endsWith('/test') ? 'test' : method === 'POST' ? 'save' : 'delete';
      const answer = () => {
        if (!who) return new Response('{}', { status: 401 });
        if (!w.offered[who]) return new Response('', { status: 404 });
        if (w.status !== 200) return new Response(w.status === 'damaged' ? '{"key":1}' : '{}', { status: w.status === 'damaged' ? 200 : w.status });
        const mine = w.devices.filter((d) => d.who === who);
        if (name === 'list') return Response.json({ key: VALID_KEY, kinds: w.kinds, devices: mine.map((d) => ({ id: d.id, name: 'Android', added: '2026-12-26T00:00:00.000Z', this: d.browser, kinds: d.kinds, state: 'ok' })) });
        if (name === 'save') { if (w.save) return Response.json({ code: w.save }, { status: w.save === 'too_many' ? 409 : 400 }); const b = JSON.parse(init.body); const id = `nd_${w.calls.length}`; w.devices = w.devices.filter((d) => d.endpoint !== b.endpoint); w.devices.push({ id, who, endpoint: b.endpoint, browser: true, kinds: b.kinds }); return Response.json({ id }, { status: 201 }); }
        const id = url.split('/')[4];
        if (!mine.some((d) => d.id === id)) return new Response('', { status: 404 });
        if (name === 'test') return new Response(null, { status: 202 });
        w.devices = w.devices.filter((d) => d.id !== id); return new Response(null, { status: 204 });
      };
      const said = answer(); // what the server decided does not change while the answer is under way
      await here(step(name));
      return said;
    };
    const { ex, browserMod } = loadLib({ apiFetch, navigator, Notification, localStorage: w.storage, replaced: () => life.replaced === true, window: { location: { origin: 'https://app.example' }, PushManager() {}, Notification } });
    const t = { close() { life.closed = true; }, replaced() { life.replaced = true; }, ex, b: browserMod, c: ex.phoneNoticeController, get view() { return ex.phoneNoticeController.getSnapshot().view.kind; }, get says() { return ex.phoneNoticeController.getSnapshot().feedback?.key.split('.').pop() ?? null; } };
    if (user) browserMod.claimPhoneNotice(user); else void browserMod.endPhoneNoticeOfNobody();
    return t;
  };
  /** The server's side of signing in and out: at a sign-out it forgets the devices of that session. */
  w.signIn = (user) => { w.cookie = user; };
  w.signOutOnServer = () => { w.devices = w.devices.filter((d) => d.who !== w.cookie); w.cookie = null; };
  return w;
}
const holdAt = (w, name) => { const d = deferred(); w.hold[name] = d; return () => { delete w.hold[name]; d.resolve(); }; };
/** Switched on by A in one tab. */
async function switchedOn() { const w = world(); const t = w.tab('a'); await t.c.look(); assert.equal(t.view, 'off'); await t.c.turnOn(); assert.equal(t.view, 'on'); assert.deepEqual(w.arrivesFor(), ['a']); w.calls.length = 0; return { w, t }; }
const nothingLeft = (w, why = '') => { assert.equal(w.reg, null, `worker ${why}`); assert.equal(w.mark(), null, `mark ${why}`); assert.deepEqual(w.arrivesFor(), [], why); };
/** The end of a page's work that nobody waits for. */
const quiet = async () => { for (let i = 0; i < 6; i += 1) await tick(2); };

test('the mark stands before anything is made, holds only the account id, and goes when all of it is gone', async () => {
  const w = world(); const t = w.tab('a'); await t.c.look();
  const go = holdAt(w, 'register');
  const on = t.c.turnOn(); await quiet();
  assert.deepEqual(w.mark(), { for: 'a' }); assert.equal(w.reg, null, 'nothing made yet');
  go(); await on; assert.equal(t.view, 'on');
  assert.deepEqual([...w.storage._map.keys()], [MARK]);
  await t.c.turnOff(); assert.equal(t.view, 'off'); nothingLeft(w); assert.deepEqual(w.devices, []);
});

test('a browser that keeps nothing is not switched on: nobody could find it again', async () => {
  const w = world(); const t = w.tab('a'); await t.c.look();
  w.storage.setItem = () => { throw new Error('full'); };
  await t.c.turnOn();
  assert.equal(t.view, 'off'); assert.equal(t.says, 'turnOnFailed'); assert.equal(w.reg, null); assert.ok(!w.calls.includes('register'));
});

test('whoever never switched it on causes no call at loading, sign-in, sign-out, a session’s end or another account, and no word in storage', async () => {
  for (const browser of ['ordinary', 'refuses to look']) {
    const w = world(); if (browser !== 'ordinary') w.fail.getRegistrations = true;
    const none = w.tab(null); await quiet();
    const t = w.tab('a'); await t.ex.syncNoticeLanguage('de-DE');
    t.b.retryPhoneNoticeEnd(); await t.b.shortly(t.b.endOwnPhoneNotice()); await t.b.releasePhoneNotice(); t.b.claimPhoneNotice('b'); await none.b.releasePhoneNotice(); await quiet();
    assert.deepEqual(w.calls, [], browser); assert.equal(w.storage._map.size, 0, browser);
    // Not offered: the card asks the server, and the browser nothing.
    w.offered.b = false; w.signIn('b'); await t.c.look();
    assert.equal(t.view, 'hidden'); assert.deepEqual(w.calls, ['list'], browser); assert.equal(w.storage._map.size, 0);
  }
});

test('sign-out ends it, also with the network gone; the next account gets nothing', async () => {
  const { w, t } = await switchedOn();
  w.fail.delete = w.fail.list = true; // no server of ours is needed for it
  await t.b.shortly(t.b.endOwnPhoneNotice()); nothingLeft(w, 'offline');
  assert.deepEqual(w.calls.filter((c) => ['delete', 'save'].includes(c)), []);
  const again = await switchedOn();
  await again.t.b.releasePhoneNotice(); nothingLeft(again.w); assert.equal(again.t.view, 'loading', 'nothing of the account stays on the card');
  again.w.signOutOnServer(); again.w.signIn('b'); const b = again.w.tab('b'); await b.c.look(); assert.equal(b.view, 'off');
});

test('a session that ended without a word, another account’s sign-in and another tab’s change all end it', async () => {
  let s = await switchedOn(); s.w.cookie = null; s.w.tab(null); await quiet(); nothingLeft(s.w, 'signed out when loading');
  s = await switchedOn(); s.w.signIn('b'); s.w.tab('b'); await quiet(); nothingLeft(s.w, 'B signs in'); // A's session lives on at the server
  s = await switchedOn(); await s.t.b.endOwnPhoneNotice(); nothingLeft(s.w, 'account changed in another tab');
  // But not what B has switched on in that other tab.
  s = await switchedOn(); s.w.signIn('b'); const b = s.w.tab('b'); await quiet(); await b.c.look(); await b.c.turnOn(); assert.equal(b.view, 'on');
  await s.t.b.endOwnPhoneNotice(); await s.t.b.releasePhoneNotice(); await quiet();
  assert.deepEqual(s.w.arrivesFor(), ['b']); assert.deepEqual(s.w.mark(), { for: 'b' });
  // Nor by a look or a press on A's card, in the moment before that tab reloads.
  s = await switchedOn(); s.w.signIn('b'); const c = s.w.tab('b'); await quiet(); await c.c.look(); await c.c.turnOn(); s.t.replaced(); s.w.calls.length = 0;
  await s.t.c.look(); await s.t.c.turnOn(); assert.deepEqual(s.w.calls, []); assert.deepEqual(s.w.arrivesFor(), ['b']);
});

test('closed in the middle of switching on, at every step: another account gets nothing, the same one sees "off" and it is off', async () => {
  for (const at of ['register', 'getSubscription', 'subscribe', 'save', 'saved']) {
    for (const next of ['b', 'a', null]) {
      const w = world(); const t = w.tab('a'); await t.c.look();
      const step = at === 'saved' ? 'save' : at; const go = holdAt(w, step); void t.c.turnOn(); await quiet();
      t.close(); // what the browser had begun may still end
      if (at === 'save') w.devices = []; // it never reached the server
      assert.deepEqual(w.mark(), { for: 'a' }, at);
      delete w.hold[step];
      w.signIn(next); const n = w.tab(next); await quiet();
      // The server had taken it: then it is on for A, and the card says so.
      if (next === 'a' && at === 'saved') { await n.c.look(); assert.equal(n.view, 'on'); assert.deepEqual(w.arrivesFor(), ['a']); continue; }
      if (next === 'a') { await n.c.look(); assert.equal(n.view, 'off'); }
      go(); await quiet();
      // A worker that only then appears has no subscription and is known to no server; the card ends it at its next look.
      if (w.reg && next) { assert.equal(w.reg.sub, null, at); await n.c.look(); }
      if (next) nothingLeft(w, `${at}, then ${next}`); else assert.deepEqual(w.arrivesFor(), []);
    }
  }
});

test('closed in the middle of switching off: the next start finishes it before anything else', async () => {
  for (const at of ['getRegistrations', 'unsubscribe', 'unregister', 'delete']) {
    const { w, t } = await switchedOn();
    holdAt(w, at); void t.c.turnOff(); await quiet(); t.close();
    if (at !== 'delete') assert.deepEqual(w.mark(), { end: true }, at);
    delete w.hold[at];
    const n = w.tab('a'); n.b.retryPhoneNoticeEnd(); await quiet(); nothingLeft(w, at);
    await n.c.look(); assert.equal(n.view, 'off');
  }
});

test('signed out or switched off elsewhere while switching on: what comes late is ended again, and nothing is said to the next account', async () => {
  for (const at of ['ask', 'register', 'subscribe', 'save']) {
    const w = world(); const t = w.tab('a'); await t.c.look();
    const go = holdAt(w, at); const on = t.c.turnOn(); await quiet();
    const gone = t.b.releasePhoneNotice(); w.signOutOnServer(); w.signIn('b'); t.b.claimPhoneNotice('b');
    go(); await on; await gone; await quiet();
    nothingLeft(w, at); assert.equal(t.says, null, at);
    await t.c.look(); assert.equal(t.view, 'off'); assert.deepEqual(w.devices.filter((d) => d.who === 'b'), []);
  }
  // Another tab of the same account switches off in between.
  const w = world(); const t = w.tab('a'); await t.c.look();
  const go = holdAt(w, 'save'); const on = t.c.turnOn(); await quiet();
  const other = w.tab('a'); await other.b.endPhoneNotice(); go(); await on;
  assert.equal(t.view, 'off'); assert.equal(t.says, 'turnOnFailed'); nothingLeft(w); assert.deepEqual(w.devices, [], 'the server forgets it, too');
});

test('B switches on while A’s end still hangs: the old one stops at B’s mark', async () => {
  const { w, t } = await switchedOn();
  const go = holdAt(w, 'getRegistrations'); const old = t.b.releasePhoneNotice(); await quiet();
  delete w.hold.getRegistrations; w.signIn('b');
  const b = w.tab('b'); await quiet(); await b.c.look(); await b.c.turnOn(); assert.equal(b.view, 'on');
  go(); await old; await quiet();
  assert.equal(b.view, 'on'); assert.deepEqual(w.arrivesFor(), ['b']);
});

test('a subscription without a mark: ended on the settings card and at sign-in, never taken over', async () => {
  let s = await switchedOn(); s.w.storage.removeItem(MARK);
  s.w.signIn('b'); let n = s.w.tab('b'); await quiet(); await n.c.look(); assert.equal(n.view, 'off'); nothingLeft(s.w, 'card');
  s = await switchedOn(); s.w.storage.removeItem(MARK); s.w.signIn('b'); s.w.tab('b', { controlled: true }); await quiet(); nothingLeft(s.w, 'sign-in');
  s = await switchedOn(); s.w.storage.setItem(MARK, '{'); s.w.tab('a'); await quiet(); nothingLeft(s.w, 'damaged mark');
  // It appears after the look and before the press: ended first, a new address for B.
  const w = world(); w.signIn('b'); n = w.tab('b'); await n.c.look(); const a = await switchedOn(); w.reg = a.w.reg; const old = w.reg.sub.endpoint; w.reg.unregister = async () => { w.reg = null; return true; };
  await n.c.turnOn(); assert.equal(n.view, 'on'); assert.notEqual(w.reg.sub.endpoint, old);
});

test('ended twice at once: a worker that appears after the first had looked goes, too', async () => {
  const w = world(); const t = w.tab('a'); const go = holdAt(w, 'getRegistrations');
  const one = t.b.endPhoneNotice(); await quiet(); w.appear(); const two = t.b.endPhoneNotice(); go();
  assert.deepEqual([await one, await two], [true, true]); nothingLeft(w);
});

test('a browser that will not let go: the mark stays, it is said, tried again, and only said where it is offered', async () => {
  for (const how of ['refuse', 'throw']) {
    const { w, t } = await switchedOn(); const set = (on) => { if (how === 'refuse') w.refuse = on; else w.fail.unsubscribe = w.fail.unregister = on; };
    set(true); await t.c.turnOff();
    assert.equal(t.view, 'pending-clear', how); assert.equal(t.says, 'turnOffBrowserFailed'); assert.deepEqual(w.mark(), { end: true }); assert.deepEqual(w.devices, [], 'the server’s entry goes anyway');
    w.offered.b = false; w.signIn('b'); const b = w.tab('b'); await b.c.look(); assert.equal(b.view, 'hidden', 'no word of it where it is not offered');
    set(false); w.signIn('a'); await t.c.look(); assert.equal(t.view, 'off', 'our own clean-up does not throw away the look that asked for it'); nothingLeft(w, how);
  }
  // It fails while switching on.
  const w = world(); const t = w.tab('a'); await t.c.look(); w.save = 'too_many'; w.refuse = true;
  await t.c.turnOn(); assert.equal(t.view, 'pending-clear'); assert.equal(t.says, 'rollbackFailed');
  w.refuse = false; await t.c.look(); assert.equal(t.view, 'off'); nothingLeft(w);
});

test('switching on that fails at a step leaves nothing, and says so', async () => {
  for (const [how, set] of [['register', (w) => { w.fail.register = true; }], ['subscribe', (w) => { w.fail.subscribe = true; }], ['save', (w) => { w.fail.save = true; }]]) {
    const w = world(); const t = w.tab('a'); await t.c.look(); set(w); await t.c.turnOn();
    assert.equal(t.view, 'off', how); assert.equal(t.says, 'turnOnFailed', how); nothingLeft(w, how);
  }
  let w = world(); let t = w.tab('a'); await t.c.look(); w.save = 'too_many'; await t.c.turnOn(); assert.equal(t.says, 'tooMany'); nothingLeft(w);
  w = world(); t = w.tab('a'); await t.c.look(); w.save = 'not_a_push_service'; await t.c.turnOn(); assert.equal(t.view, 'unsupported'); nothingLeft(w);
  w = world(); t = w.tab('a'); await t.c.look(); w.answer = 'denied'; await t.c.turnOn(); assert.equal(t.view, 'denied'); assert.equal(w.mark(), null); assert.ok(!w.calls.includes('register'));
});

test('one switch for all that is offered; a device that was switched on for less is not "on", and nothing goes on arriving there', async () => {
  const ALL = ['novie-wrote', 'new-device', 'password-changed', 'wrong-tries'];
  const w = world(); w.kinds = [...ALL, 'something-later']; const t = w.tab('a');
  await t.c.look(); await t.c.turnOn();
  assert.equal(t.view, 'on'); assert.deepEqual(w.devices.map((d) => d.kinds), [ALL], 'and nothing this page has no words for');
  const less = await switchedOn(); assert.deepEqual(less.w.devices.map((d) => d.kinds), [['novie-wrote']], 'an older server');
  less.w.kinds = ALL; await less.t.c.look();
  assert.equal(less.t.view, 'off'); nothingLeft(less.w, 'switched on for less');
  await less.t.c.turnOn(); assert.equal(less.t.view, 'on'); assert.deepEqual(less.w.devices.at(-1).kinds, ALL);
});

test('404 or the kind missing ends it without a word; an answer that failed or came damaged changes nothing', async () => {
  let s = await switchedOn(); s.w.offered.a = false; await s.t.c.look(); assert.equal(s.t.view, 'hidden'); nothingLeft(s.w);
  for (const status of [500, 'damaged']) {
    s = await switchedOn(); s.w.status = status; await s.t.c.look();
    assert.equal(s.t.view, 'error'); assert.deepEqual(s.w.arrivesFor(), ['a']); assert.deepEqual(s.w.mark(), { for: 'a' });
    s.w.status = 200; await s.t.c.look(); assert.equal(s.t.view, 'on');
  }
  s = await switchedOn(); s.w.perm = 'default'; await s.t.c.look(); assert.equal(s.t.view, 'off'); nothingLeft(s.w, 'permission taken back');
  s = await switchedOn(); s.w.devices = []; await s.t.c.look(); assert.equal(s.t.view, 'off'); nothingLeft(s.w, 'removed from another device');
});

test('a press while a look runs counts and makes it worthless; a press during a press is dropped', async () => {
  const w = world(); const t = w.tab('a'); await t.c.look();
  const go = holdAt(w, 'list'); const old = t.c.look(); await quiet(); delete w.hold.list;
  const hold = holdAt(w, 'ask'); const one = t.c.turnOn(), two = t.c.turnOn(), three = t.c.turnOff(); await quiet();
  assert.equal(t.view, 'switching');
  hold(); await Promise.all([one, two, three]); assert.equal(t.view, 'on');
  assert.equal(w.calls.filter((c) => c === 'ask').length, 1); assert.equal(w.calls.filter((c) => c === 'save').length, 1);
  go(); await old; assert.equal(t.view, 'on', 'the old answer had no device in it');
  // An old "not offered" must not end what was switched on after it.
  const x = world(); const u = x.tab('a'); await u.c.look(); x.offered.a = false; const late = holdAt(x, 'list'); const before = u.c.look(); await quiet(); delete x.hold.list; x.offered.a = true;
  await u.c.turnOn(); late(); await before; await quiet(); assert.equal(u.view, 'on'); assert.deepEqual(x.arrivesFor(), ['a']);
});

test('whatever breaks, a press ends: the card can be used again', async () => {
  const { w, t } = await switchedOn();
  const real = w.reg.pushManager.getSubscription; w.reg.pushManager = { getSubscription: () => { throw new Error('unexpected'); } };
  await t.c.look(); assert.equal(t.view, 'error');
  await t.c.sendTest({ id: 'x', this: true, kinds: [] }); await t.c.remove({ id: 'x', this: false, kinds: [] });
  w.reg.pushManager = { getSubscription: real }; await t.c.look(); assert.equal(t.view, 'on');
  w.fail.test = true; await t.c.sendTest({ id: w.devices[0].id, this: true }); assert.equal(t.says, 'testFailed'); assert.equal(t.view, 'on');
  w.devices = []; w.fail.test = false; await t.c.sendTest({ id: 'gone', this: true }); assert.equal(t.view, 'off', 'a test on a device that is gone looks again');
});

test('leaving waits 2 seconds at most for a browser that hangs; the mark stays for the next start', async () => {
  const { w, t } = await switchedOn(); const go = holdAt(w, 'getRegistrations');
  const from = Date.now(); await t.b.shortly(t.b.releasePhoneNotice(), 30); assert.ok(Date.now() - from < 1000);
  assert.equal(t.b.NOTICE_LEAVE_MS, 2000); assert.deepEqual(w.mark(), { end: true });
  delete w.hold.getRegistrations; w.cookie = null; const n = w.tab(null); n.b.retryPhoneNoticeEnd(); await quiet(); nothingLeft(w); go();
});

test('an answer that comes after the account has changed says nothing about the new one', async () => {
  const w = world(); const t = w.tab('a'); const go = holdAt(w, 'list'); const old = t.ex.fetchNotices(); await quiet();
  t.b.claimPhoneNotice('b'); go(); await old; assert.equal(t.ex.noticesAvailableCached(), null);
});

test('the worker’s language follows, by what is waiting before what is active, and never brings back a worker that has gone', async () => {
  const { w, t } = await switchedOn(); const url = () => w.reg.active.scriptURL;
  await t.ex.syncNoticeLanguage('en-GB'); assert.ok(!w.calls.includes('register'));
  w.reg.waiting = { scriptURL: 'https://app.example/sw.js?lang=de-DE' }; await t.ex.syncNoticeLanguage('en-GB'); assert.equal(w.calls.filter((c) => c === 'register').length, 1);
  delete w.reg.waiting; await t.ex.syncNoticeLanguage('de-DE'); assert.match(url(), /de-DE/);
  const go = holdAt(w, 'register'); const late = t.ex.syncNoticeLanguage('fr-FR'); await quiet(); const out = t.b.releasePhoneNotice(); await out; go(); await late; await quiet(); nothingLeft(w);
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
  assert.equal(en['settings.phoneNotice.toggle'], 'Tell this device when Novie writes, and when a new device opens her with the password');
  // Only what her door tells today: a changed password and too many tries come into the words when it says them.
  assert.equal(/changed|tries/i.test(en['settings.phoneNotice.toggle'] + en['settings.phoneNotice.privacy']), false);
  assert.equal(en['settings.phoneNotice.testSent'].toLowerCase().includes('arrived'), false);
});
