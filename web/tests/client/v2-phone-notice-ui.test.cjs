'use strict';
// Phone notice ("Novie wrote") UI tests rendered in jsdom via Vite SSR (v2-dom-harness.cjs).
// Checks every honest state in PhoneNoticeSection and ensures Notification.requestPermission is only called on tap.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const KEY_BYTES = new Uint8Array(65);
KEY_BYTES[0] = 0x04;
KEY_BYTES.fill(0x42, 1);
const KEY_B64 = Buffer.from(KEY_BYTES).toString('base64url');
const OTHER_BYTES = new Uint8Array(65);
OTHER_BYTES[0] = 0x04;
OTHER_BYTES.fill(0x99, 1);

const CHROME_UA = 'Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36';
const IOS_UA = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1';
const FIREFOX_UA = 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0';

function setupBrowser(d, { ua = CHROME_UA, platform = 'Linux', maxTouchPoints = 0, standalone = false, permission = 'default', hasPush = true, subKeyBytes = null, grantOnAsk = true } = {}) {
  let asked = 0;
  let perm = permission;
  let sub = subKeyBytes ? makeSub(subKeyBytes) : null;
  let registered = sub ? '/sw.js?lang=en-GB' : null;
  let unsubscribed = 0;
  let unregistered = 0;

  function makeSub(keyBuf) {
    return {
      endpoint: 'https://fcm.googleapis.com/fcm/send/made-up-test-token',
      options: { applicationServerKey: keyBuf instanceof Uint8Array ? keyBuf.buffer.slice(keyBuf.byteOffset, keyBuf.byteOffset + keyBuf.byteLength) : keyBuf },
      getKey: () => new Uint8Array(16).fill(0x12).buffer,
      unsubscribe: async () => { unsubscribed += 1; sub = null; return true; },
    };
  }
  const reg = {
    active: registered ? { scriptURL: `http://localhost${registered}` } : null,
    pushManager: {
      getSubscription: async () => sub,
      subscribe: async (opts) => { sub = makeSub(opts.applicationServerKey); return sub; },
    },
    unregister: async () => { unregistered += 1; registered = null; reg.active = null; return true; },
  };
  Object.defineProperty(d.w.navigator, 'userAgent', { value: ua, configurable: true });
  Object.defineProperty(d.w.navigator, 'platform', { value: platform, configurable: true });
  Object.defineProperty(d.w.navigator, 'maxTouchPoints', { value: maxTouchPoints, configurable: true });
  Object.defineProperty(d.w.navigator, 'standalone', { value: standalone, configurable: true });
  if (hasPush) {
    Object.defineProperty(d.w, 'PushManager', { value: function PushManager() {}, configurable: true });
    global.PushManager = d.w.PushManager;
    Object.defineProperty(d.w, 'Notification', {
      value: {
        get permission() { return perm; },
        requestPermission: async () => { asked += 1; perm = grantOnAsk ? 'granted' : 'denied'; return perm; },
      },
      configurable: true,
    });
    global.Notification = d.w.Notification;
    Object.defineProperty(d.w.navigator, 'serviceWorker', {
      value: {
        register: async (url) => { registered = url; reg.active = { scriptURL: `http://localhost${url}` }; return reg; },
        getRegistrations: async () => (registered ? [reg] : []),
        getRegistration: async () => (registered ? reg : null),
        get ready() { return Promise.resolve(reg); },
        addEventListener() {},
        removeEventListener() {},
      },
      configurable: true,
    });
  } else {
    delete d.w.PushManager;
    delete global.PushManager;
    delete d.w.Notification;
    delete global.Notification;
    Object.defineProperty(d.w.navigator, 'serviceWorker', { value: undefined, configurable: true });
  }
  return {
    get asked() { return asked; },
    get registered() { return registered; },
    get unsubscribed() { return unsubscribed; },
    get unregistered() { return unregistered; },
  };
}

async function mountSection(d) {
  const { resetNoticesAvailability } = await d.ssr('/src/shared/phone-notice.ts');
  resetNoticesAvailability();
  const { PhoneNoticeSection } = await d.ssr('/src/v2/shell/PhoneNoticeSection.tsx');
  await d.mount(d.React.createElement(PhoneNoticeSection));
  await d.settle(80);
}

test('404 and missing novie-wrote render nothing at all', async () => {
  await withDom(server, { handler: () => json({}, 404) }, async (d) => {
    setupBrowser(d);
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]'), null);
  });
  await withDom(server, { handler: (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: [], devices: [] } : undefined) }, async (d) => {
    setupBrowser(d);
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]'), null);
  });
});

test('ios-tab, unsupported, denied and error show their own sentence and no switch', async () => {
  const ok = (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: ['novie-wrote'], devices: [] } : undefined);

  await withDom(server, { handler: ok }, async (d) => {
    setupBrowser(d, { ua: IOS_UA, platform: 'iPhone', maxTouchPoints: 5, standalone: false, hasPush: false });
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'ios-tab');
    assert.equal(d.q('[data-phone-notice-switch]'), null);
    assert.match(d.q('[data-phone-notice-note]').textContent, /Home Screen/);
  });

  await withDom(server, { handler: ok }, async (d) => {
    setupBrowser(d, { ua: FIREFOX_UA });
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'unsupported');
    assert.equal(d.q('[data-phone-notice-switch]'), null);
  });

  await withDom(server, { handler: ok }, async (d) => {
    setupBrowser(d, { permission: 'denied' });
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'denied');
    assert.equal(d.q('[data-phone-notice-switch]'), null);
    assert.match(d.q('[data-phone-notice-note]').textContent, /blocked/i);
  });

  await withDom(server, { handler: (rel) => (rel === '/api/notices' ? json({ error: 'boom' }, 500) : undefined) }, async (d) => {
    setupBrowser(d);
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'error');
    assert.equal(d.q('[data-phone-notice-switch]'), null);
    assert.ok(d.q('[data-phone-notice-retry]'));
  });
});

test('off -> tap asks permission once, registers /sw.js, turns on, sends test ("sent"), never arrived', async () => {
  const devices = [{ id: 'nd_other', name: 'Tablet', added: '2026-12-20T12:00:00.000Z', this: false, kinds: ['novie-wrote'], state: 'ok' }];
  await withDom(server, {
    handler: (rel, method) => {
      if (rel === '/api/notices' && method === 'GET') return { key: KEY_B64, kinds: ['novie-wrote'], devices };
      if (rel === '/api/notices/devices' && method === 'POST') {
        devices.unshift({ id: 'nd_me', name: 'Android', added: '2026-12-26T00:00:00.000Z', this: true, kinds: ['novie-wrote'], state: 'ok' });
        return json({ id: 'nd_me' }, 201);
      }
      if (rel === '/api/notices/devices/nd_me/test' && method === 'POST') return new Response(null, { status: 202 });
      return undefined;
    },
  }, async (d) => {
    const env = setupBrowser(d);
    await mountSection(d);
    assert.equal(env.asked, 0, 'never asks permission on load');
    assert.equal(env.registered, null, 'never registers sw on load');
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'off');
    assert.match(d.q('[data-phone-notice-section]').textContent, /Apple.*Google/);

    await d.click(d.q('[data-phone-notice-switch]'));
    await d.settle(120);
    assert.equal(env.asked, 1, 'asks permission only after tap');
    assert.equal(env.registered, '/sw.js?lang=en-GB');
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'on');

    await d.click(d.q('[data-phone-notice-test]'));
    await d.settle(80);
    const fb = d.q('[data-phone-notice-feedback]').textContent;
    assert.match(fb, /sent/i);
    assert.doesNotMatch(fb, /arrived/i);
  });
});

test('server this:true with mismatched key stays honestly off; failing shows since date; too_many shows sentence', async () => {
  await withDom(server, {
    handler: (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: ['novie-wrote'], devices: [{ id: 'nd_1', name: 'Phone', added: '2026-12-20T12:00:00.000Z', this: true, kinds: ['novie-wrote'], state: 'ok' }] } : undefined),
  }, async (d) => {
    setupBrowser(d, { permission: 'granted', subKeyBytes: OTHER_BYTES });
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'off');
  });

  await withDom(server, {
    handler: (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: ['novie-wrote'], devices: [{ id: 'nd_1', name: 'Phone', added: '2026-12-20T12:00:00.000Z', this: true, kinds: ['novie-wrote'], state: 'failing', since: '2026-12-25T10:00:00.000Z' }] } : undefined),
  }, async (d) => {
    setupBrowser(d, { permission: 'granted', subKeyBytes: KEY_BYTES });
    await mountSection(d);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'failing');
    assert.match(d.q('[data-phone-notice-section]').textContent, /failing since/i);
  });

  await withDom(server, {
    handler: (rel, method) => {
      if (rel === '/api/notices') return { key: KEY_B64, kinds: ['novie-wrote'], devices: [] };
      if (rel === '/api/notices/devices' && method === 'POST') return json({ code: 'too_many' }, 409);
      return undefined;
    },
  }, async (d) => {
    const env = setupBrowser(d);
    await mountSection(d);
    await d.click(d.q('[data-phone-notice-switch]'));
    await d.settle(120);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'off');
    assert.match(d.q('[data-phone-notice-feedback]').textContent, /10 devices/);
    assert.equal(env.unsubscribed, 1);
    assert.equal(env.unregistered, 1);
  });
});
