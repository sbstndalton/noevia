'use strict';
// Phone notice ("Novie wrote") UI tests rendered in jsdom via Vite SSR (v2-dom-harness.cjs).
// Drives PhoneNoticeSection through the real phoneNoticeController and verifies focus, search gating, and honest states.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom: plainDom, json } = require('./v2-dom-harness.cjs');
/** A server that has notices, unless `flags` says something else. */
const withDom = (served, { flags = { notices: true }, handler, ...opts }, body) => plainDom(served, { ...opts, handler: (rel, ...more) => (rel === '/api/features' ? { flags } : handler?.(rel, ...more)) }, body);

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

/** The module lives as long as the server of these tests: each one starts as a fresh sign-in of `userId`, with what the browser has marked for `marked`. */
async function signedInAs(d, userId, marked = null) {
  const b = await d.ssr('/src/shared/phone-notice-browser.ts');
  d.w.localStorage.removeItem(b.NOTICE_MARK_KEY);
  await b.releasePhoneNotice();
  if (marked) d.w.localStorage.setItem(b.NOTICE_MARK_KEY, JSON.stringify({ for: marked }));
  b.claimPhoneNotice(userId);
}
async function mountSection(d, { userId = 'qa-user', owner = null } = {}) {
  await signedInAs(d, userId, owner);
  const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
  const { PhoneNoticeSection } = await d.ssr('/src/v2/shell/PhoneNoticeSection.tsx');
  const session = { user: { id: userId, username: 'qa', displayName: 'QA', role: 'admin', diaryEnabled: false }, signOut: async () => {}, setDiaryEnabled() {} };
  await d.mount(d.React.createElement(SessionContext.Provider, { value: session }, d.React.createElement(PhoneNoticeSection)));
  await d.settle(120);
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

test('off -> tap asks permission once, keeps focus with aria-disabled while switching, turns on, sends test ("sent")', async () => {
  const devices = [{ id: 'nd_other', name: 'Tablet', added: '2026-12-20T12:00:00.000Z', this: false, kinds: ['novie-wrote'], state: 'ok' }];
  let releaseSave;
  const saveHeld = new Promise((r) => { releaseSave = r; });
  await withDom(server, {
    handler: async (rel, method) => {
      if (rel === '/api/notices' && method === 'GET') return { key: KEY_B64, kinds: ['novie-wrote'], devices };
      if (rel === '/api/notices/devices' && method === 'POST') {
        await saveHeld;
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

    const sw = d.q('[data-phone-notice-switch]');
    sw.focus();
    await d.click(sw);
    await d.settle(40);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'switching');
    assert.equal(d.q('[data-phone-notice-switch]').getAttribute('aria-disabled'), 'true');
    assert.equal(d.q('[data-phone-notice-switch]').disabled, false, 'uses aria-disabled to keep keyboard focus');
    assert.equal(d.w.document.activeElement, d.q('[data-phone-notice-switch]'));

    releaseSave();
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

test('server this:true with mismatched key or wrong owner stays off; failing shows since date; too_many rolls back', async () => {
  const oneThis = (state = 'ok', since) => (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: ['novie-wrote'], devices: [{ id: 'nd_1', name: 'Device', added: '2026-12-20T12:00:00.000Z', this: true, kinds: ['novie-wrote'], state, ...(since ? { since } : {}) }] } : undefined);

  await withDom(server, { handler: oneThis() }, async (d) => {
    setupBrowser(d, { permission: 'granted', subKeyBytes: OTHER_BYTES });
    await mountSection(d, { userId: 'qa-user', owner: 'qa-user' });
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'off');
  });

  await withDom(server, { handler: oneThis() }, async (d) => {
    setupBrowser(d, { permission: 'granted', subKeyBytes: KEY_BYTES });
    await mountSection(d, { userId: 'user-b', owner: 'user-a' });
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'off', 'wrong account owner never sees on');
  });

  await withDom(server, { handler: oneThis('failing', '2026-12-25T10:00:00.000Z') }, async (d) => {
    setupBrowser(d, { permission: 'granted', subKeyBytes: KEY_BYTES });
    await mountSection(d, { userId: 'qa-user', owner: 'qa-user' });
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

test('SettingsPage hides phone-notice search hits when server returns 404 and shows them when offered', async () => {
  await withDom(server, { role: 'admin', hash: '#/settings/appearance', handler: () => json({}, 404) }, async (d) => {
    setupBrowser(d);
    await signedInAs(d, 'u1');
    const { SettingsPage } = await d.ssr('/src/v2/shell/SettingsPage.tsx');
    const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
    const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
    const Host = () => d.React.createElement(SettingsPage, { themeState: useTheme(), layoutState: useLayout(), onResetUi() {} });
    await d.mount(d.React.createElement(Host));
    await d.settle(100);
    await d.setValue(d.q('[data-settings-search]'), 'novie wrote');
    await d.settle(60);
    assert.equal(d.q('[data-settings-page-btn="general"]'), null, '404 must leave no trace in Settings search');
  });

  await withDom(server, { role: 'admin', hash: '#/settings/appearance', handler: (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: ['novie-wrote'], devices: [] } : json({}, 404)) }, async (d) => {
    setupBrowser(d);
    await signedInAs(d, 'u1');
    const { SettingsPage } = await d.ssr('/src/v2/shell/SettingsPage.tsx');
    const { useTheme } = await d.ssr('/src/v2/shell/theme.ts');
    const { useLayout } = await d.ssr('/src/v2/shell/layout.ts');
    const Host = () => d.React.createElement(SettingsPage, { themeState: useTheme(), layoutState: useLayout(), onResetUi() {} });
    await d.mount(d.React.createElement(Host));
    await d.settle(120);
    await d.setValue(d.q('[data-settings-search]'), 'novie wrote');
    await d.settle(60);
    assert.ok(d.q('[data-settings-page-btn="general"]'), 'offered account finds General in Settings search');
  });
});

/** The whole gate: loading, signing in and out, with a browser that writes down every question about workers. */
async function gate(d, st) {
  const asked = [];
  const env = setupBrowser(d, { permission: st.permission ?? 'default', subKeyBytes: st.subscribed ? KEY_BYTES : null });
  const real = d.w.navigator.serviceWorker;
  Object.defineProperty(d.w.navigator, 'serviceWorker', { configurable: true, value: { ...real, get ready() { asked.push('ready'); return real.ready; }, getRegistrations: () => { asked.push('getRegistrations'); return real.getRegistrations(); }, getRegistration: () => { asked.push('getRegistration'); return real.getRegistration(); }, register: (u) => { asked.push('register'); return real.register(u); } } });
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { SessionGate, useSession } = await d.ssr('/src/v2/data/session.tsx');
  const { SignIn } = await d.ssr('/src/v2/shell/SignIn.tsx');
  const h = d.React.createElement;
  const App = () => { const s = useSession(); return h('button', { id: 'out', onClick: () => { s.signOut().catch(() => {}); } }, s.user.username); };
  await d.mount(h(SessionGate, { signIn: (p) => h(SignIn, p) }, h(App)));
  await d.settle(80);
  return { asked, env, marks: () => Object.keys(d.w.localStorage).filter((k) => k.includes('phone-notice')).map((k) => d.w.localStorage.getItem(k)) };
}
const session = (st) => async (rel, method) => {
  const user = { id: st.user, username: st.user, displayName: 'X', role: 'member', onboarded: true };
  if (rel === '/api/auth/session') return st.user ? { user } : json({}, 401);
  if (rel === '/api/auth/login/password' && method === 'POST') { st.user = 'u2'; return { user: { ...user, id: 'u2', username: 'u2' } }; }
  if (rel === '/api/auth/logout') { if (st.hang) await st.hang; if (st.offline) throw new TypeError('Failed to fetch'); st.user = null; return {}; }
  return undefined;
};
const signIn = async (d) => {
  await d.setValue(d.qa('input').find((i) => i.autocomplete.includes('username')), 'u2');
  await d.setValue(d.qa('input').find((i) => i.autocomplete === 'current-password'), 'a long enough password');
  await d.act(async () => { d.q('form').dispatchEvent(new d.w.Event('submit', { bubbles: true, cancelable: true })); });
  await d.settle(80);
};

test('the whole gate, never switched on: loading, sign-in, sign-out and a session’s end ask the browser nothing and keep nothing', async () => {
  const st = { user: null };
  await withDom(server, { handler: session(st) }, async (d) => {
    await signedInAs(d, '');
    const g = await gate(d, st);
    await signIn(d); assert.equal(d.q('#out').textContent, 'u2');
    await d.act(async () => { d.w.dispatchEvent(new d.w.Event('noevia:unauthorized')); }); await d.settle(40); assert.equal(d.q('#out'), null);
    await signIn(d); await d.click(d.q('#out')); await d.settle(80); assert.ok(!d.q('#out'), 'signed out at once');
    assert.deepEqual(g.asked, []); assert.deepEqual(g.marks(), []);
  });
});

test('signing out ends the notices at the press: while the server’s answer hangs, and with the network gone', async () => {
  for (const how of ['hang', 'offline']) {
    let go; const st = { user: 'u1', subscribed: true, permission: 'granted', ...(how === 'hang' ? { hang: new Promise((r) => { go = r; }) } : { offline: true }) };
    await withDom(server, { handler: session(st) }, async (d) => {
      await signedInAs(d, 'u1', 'u1');
      const g = await gate(d, st); assert.equal(g.env.unsubscribed, 0, 'the same account keeps it over a reload');
      await d.click(d.q('#out')); await d.settle(60);
      assert.equal(g.env.unsubscribed, 1, how); assert.equal(g.env.unregistered, 1, how); assert.deepEqual(g.marks(), [], how);
      go?.(); await d.settle(60);
      assert.equal(!!d.q('#out'), how === 'offline', 'a sign-out that failed keeps the app on screen');
    });
  }
});

test('a session that ends while the app is open takes the notices with it', async () => {
  const st = { user: 'u1', subscribed: true, permission: 'granted' };
  await withDom(server, { handler: session(st) }, async (d) => {
    await signedInAs(d, 'u1', 'u1');
    const g = await gate(d, st); assert.equal(g.env.unsubscribed, 0);
    await d.act(async () => { d.w.dispatchEvent(new d.w.Event('noevia:unauthorized')); }); await d.settle(80);
    assert.equal(g.env.unsubscribed, 1); assert.equal(g.env.unregistered, 1); assert.deepEqual(g.marks(), []);
  });
});

test('nobody signed in when the page loads, or another account: what the one before had here goes', async () => {
  for (const user of [null, 'u9']) {
    const st = { user, subscribed: true, permission: 'granted' };
    await withDom(server, { handler: session(st) }, async (d) => {
      await signedInAs(d, 'u1', 'u1');
      const g = await gate(d, st); await d.settle(60);
      assert.equal(g.env.unsubscribed, 1); assert.equal(g.env.unregistered, 1); assert.deepEqual(g.marks(), []);
    });
  }
});

test('a tap on the switch while a look is under way is taken', async () => {
  let hold = null; let asks = 0;
  await withDom(server, { handler: async (rel, method) => { if (rel === '/api/notices' && method === 'GET') { asks += 1; if (hold) await hold; return { key: KEY_B64, kinds: ['novie-wrote'], devices: [] }; } return undefined; } }, async (d) => {
    const env = setupBrowser(d, { grantOnAsk: false }); await mountSection(d);
    let go; hold = new Promise((r) => { go = r; });
    await d.act(async () => { d.w.document.dispatchEvent(new d.w.Event('visibilitychange')); }); await d.settle(20); assert.equal(asks, 2);
    await d.click(d.q('[data-phone-notice-switch]')); await d.settle(20);
    assert.equal(env.asked, 1); go(); hold = null; await d.settle(80);
    assert.equal(d.q('[data-phone-notice-section]').getAttribute('data-phone-notice-state'), 'denied');
  });
});

test('a server without notices: nothing about them is asked, in Settings and on her page; only what is left here from before goes', async () => {
  for (const [flags, want] of [[{}, false], [{ notices: true }, true]]) {
    const asked = [];
    await withDom(server, { flags, handler: (rel) => { if (!rel.startsWith('/api/notices')) return undefined; asked.push(rel); return { key: KEY_B64, kinds: ['novie-wrote'], devices: [] }; } }, async (d) => {
      const b = setupBrowser(d, { subKeyBytes: KEY_BYTES, permission: 'granted' }); await mountSection(d, { owner: 'qa-user' });
      assert.equal(!!d.q('[data-phone-notice-section]'), want); assert.equal(asked.length > 0, want, 'Settings');
      assert.equal(b.registered, null, 'what was here has gone either way');
      asked.length = 0;
      const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts'), { NovieChat } = await d.ssr('/src/v2/surfaces/NovieChat.tsx'), ok = (v) => new Response(JSON.stringify(v), { status: 200 });
      const tab = new NovieTab('qa-user', { fetch: async (url) => (url.includes('/status') ? ok({ unlocked: true, until: new Date(Date.now() + 9e6).toISOString(), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null }) : ok({ messages: [], older: null })),
        touch: async () => ({}), make: async () => ({}), uuid: () => 'u', tab: () => 't1', now: () => Date.now(), later: () => () => {}, visible: () => true, opening: { take: () => false, still: () => false } });
      // What the page has kept about notices from before says nothing here.
      const lib = await d.ssr('/src/shared/phone-notice-browser.ts'); lib.claimPhoneNotice('somebody-else'); lib.claimPhoneNotice('qa-user');
      await d.mount(d.React.createElement(NovieChat, { tab })); await d.waitFor(() => d.q('[data-novie-tab="open"]'), { what: 'her page' }); await d.settle(80);
      assert.equal(asked.length > 0, want, 'her page'); tab.close();
    });
  }
});

test('the server sends none at the moment: it is said, never "on", and there is no test to press', async () => {
  const device = { id: 'nd_1', name: 'Device', added: '2026-12-20T12:00:00.000Z', this: true, kinds: ['novie-wrote'], state: 'ok' };
  for (const held of [true, undefined]) {
    await withDom(server, { handler: (rel) => (rel === '/api/notices' ? { key: KEY_B64, kinds: ['novie-wrote'], devices: [device], held } : undefined) }, async (d) => {
      setupBrowser(d, { subKeyBytes: KEY_BYTES, permission: 'granted' }); await mountSection(d, { owner: 'qa-user' });
      const card = d.q('[data-phone-notice-section]'); assert.equal(card.dataset.phoneNoticeState, held ? 'held' : 'on');
      assert.equal(/On for this device/.test(card.textContent), !held); assert.equal(/isn’t sending any notices at the moment/.test(card.textContent), !!held);
      assert.equal(!!d.q('[data-phone-notice-test]'), !held); assert.equal(d.q('[data-phone-notice-switch]').getAttribute('aria-checked'), 'true');
    });
  }
});
