'use strict';
// #231: Settings > Account > "Signed-in devices" with hundreds of sessions. This device comes first with its own sign-out, the rest follow
// most-recent first, and the list opens short with "Show more". jsdom through Vite SSR with a fetch stub that records every request.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const NOW = Date.now();
/** `n` sessions, newest first by lastSeenAt; `flag(i)` decides what `current` holds on entry i (undefined = no field). */
function sessions(n, flag = () => undefined) {
  return Array.from({ length: n }, (_, i) => {
    const s = { id: `s${i + 1}`, createdAt: NOW - (i + 1) * 90000, lastSeenAt: NOW - (i + 1) * 60000, expiresAt: NOW + 1e9, userAgent: `Browser ${i + 1}` };
    const c = flag(i);
    if (c !== undefined) s.current = c;
    return s;
  });
}

async function open(d, list, signOut = async () => {}) {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { AccountPane } = await d.ssr('/src/v2/shell/SettingsPanes.tsx');
  const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
  const user = { id: 'u1', username: 'sam', displayName: 'Sam', role: 'member', diaryEnabled: true };
  await d.mount(d.React.createElement(SessionContext.Provider, { value: { user, signOut } }, d.React.createElement(AccountPane)));
  await d.settle();
  return list;
}
const world = (list, calls = []) => ({ handler: (rel, method) => {
  if (rel === '/api/profile' && method === 'GET') return { user: { id: 'u1', username: 'sam', displayName: 'Sam', role: 'member', disabled: false, diaryEnabled: true }, passkeys: [], sessions: list };
  if (/^\/api\/auth\/sessions\//.test(rel) && method === 'DELETE') { calls.push(rel); return { ok: true }; }
  return undefined;
} });
const section = (d) => d.qa('section').find((s) => s.querySelector('h3')?.textContent === 'Signed-in devices');
const rows = (d) => [...section(d).querySelectorAll('ul > li')];
const rowName = (li) => li.querySelector('span span').textContent;
const count = (d) => section(d).querySelector('[role="status"]')?.textContent ?? '';

test('this device comes first with the label and its own sign-out; the other devices are capped below it', async () => {
  const list = sessions(307, (i) => (i === 149 ? true : undefined));
  const signOut = [];
  await withDom(server, { role: 'member', handler: world(list).handler }, async (d) => {
    await open(d, list, async () => { signOut.push('out'); });
    const r = rows(d);
    assert.equal(r.length, 6, 'this device plus the 5 most recent others');
    assert.equal(rowName(r[0]), 'This device');
    assert.equal(section(d).querySelector('ul').tagName, 'UL', 'a real list');
    assert.match(r[0].querySelector('button').textContent, /^Sign out$/);
    assert.deepEqual(r.slice(1).map(rowName), ['Browser 1', 'Browser 2', 'Browser 3', 'Browser 4', 'Browser 5'], 'newest first; the current entry is not repeated');
    assert.equal(count(d), '307 devices, showing 6');
    await d.click(r[0].querySelector('button'));
    assert.deepEqual(signOut, ['out'], 'signing out this device is the normal sign-out');
    assert.equal(d.requests.filter((q) => q.method === 'DELETE').length, 0, 'it revokes no other session');
  });
});

test('Show more reveals 20 more and the count follows; Show fewer goes back', async () => {
  const list = sessions(307, (i) => (i === 3 ? true : undefined));
  await withDom(server, { role: 'member', handler: world(list).handler }, async (d) => {
    await open(d, list);
    const more = () => d.qa('button').find((b) => b.textContent.trim() === 'Show more');
    await d.click(more());
    assert.equal(rows(d).length, 26);
    assert.equal(count(d), '307 devices, showing 26');
    assert.equal(section(d).querySelector('[role="status"]').getAttribute('aria-live'), 'polite');
    for (let i = 0; i < 20; i++) if (more()) await d.click(more());
    assert.equal(rows(d).length, 307, 'everything is reachable');
    assert.equal(more(), undefined, 'no Show more once all are shown');
    await d.click(d.qa('button').find((b) => b.textContent.trim() === 'Show fewer devices'));
    assert.equal(rows(d).length, 6);
  });
});

test('without any current flag there is no This device marker and the list is still capped', async () => {
  const list = sessions(307);
  await withDom(server, { role: 'member', handler: world(list).handler }, async (d) => {
    await open(d, list);
    assert.equal(rows(d).length, 5);
    assert.ok(!section(d).textContent.includes('This device'));
    assert.equal(count(d), '307 devices, showing 5');
  });
});

test('a non-boolean current is treated as absent', async () => {
  for (const junk of ['true', 1, {}, null, 'yes']) {
    const list = sessions(12, (i) => (i === 4 ? junk : undefined));
    await withDom(server, { role: 'member', handler: world(list).handler }, async (d) => {
      await open(d, list);
      assert.ok(!section(d).textContent.includes('This device'), `current: ${JSON.stringify(junk)}`);
      assert.equal(rows(d).length, 5);
    });
  }
});

test('the rest are sorted by last use, newest first, whatever order the server sends', async () => {
  const list = sessions(9).reverse();
  await withDom(server, { role: 'member', handler: world(list).handler }, async (d) => {
    await open(d, list);
    assert.deepEqual(rows(d).map(rowName), ['Browser 1', 'Browser 2', 'Browser 3', 'Browser 4', 'Browser 5']);
    assert.match(rows(d)[0].textContent, /Last seen 1 minute ago/);
  });
});

test('signing out another device sends the same single revoke request as before', async () => {
  const list = sessions(20, (i) => (i === 0 ? true : undefined));
  const calls = [];
  await withDom(server, { role: 'member', handler: world(list, calls).handler }, async (d) => {
    await open(d, list);
    const other = rows(d)[1];
    assert.equal(rowName(other), 'Browser 2');
    const button = other.querySelector('button');
    assert.equal(button.getAttribute('aria-label'), 'Sign out Browser 2');
    await d.click(button);
    assert.deepEqual(calls, ['/api/auth/sessions/s2']);
    const delete_ = d.requests.filter((q) => q.method === 'DELETE');
    assert.deepEqual(delete_.map((q) => q.url), ['/api/auth/sessions/s2']);
    assert.equal(delete_[0].body, undefined, 'no body, as before');
  });
});

test('every locale has the new strings, translated, with the same placeholders', async () => {
  const names = { 'en-GB': 'EN_GB', 'de-DE': 'DE_DE', 'es-ES': 'ES_ES', 'fr-FR': 'FR_FR', 'it-IT': 'IT_IT', 'nb-NO': 'NB_NO', 'nl-NL': 'NL_NL', 'pt-BR': 'PT_BR', 'sv-SE': 'SV_SE' };
  const keys = ['settings.devices.showMore', 'settings.devices.count', 'settings.devices.signOutNamed'];
  const en = (await server.ssrLoadModule('/src/v2/i18n/settings/en-GB.ts')).EN_GB_SETTINGS;
  for (const [loc, id] of Object.entries(names)) {
    const cat = (await server.ssrLoadModule(`/src/v2/i18n/settings/${loc}.ts`))[`${id}_SETTINGS`];
    for (const k of keys) {
      assert.equal(typeof cat[k], 'string', `${loc} ${k}`);
      assert.deepEqual((cat[k].match(/\{\w+\}/g) || []).sort(), (en[k].match(/\{\w+\}/g) || []).sort(), `${loc} ${k} placeholders`);
      if (loc !== 'en-GB') assert.notEqual(cat[k], en[k], `${loc} ${k} is translated`);
    }
    assert.equal(cat['settings.devices.showAll'], undefined, `${loc}: the old key is gone`);
  }
});
