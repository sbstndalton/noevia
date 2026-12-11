'use strict';
// Owner report 2026-12-04, "the accounts page with recovery link is broken". Reproduced live on PB45: an administrator makes a
// recovery link in Settings > Members, copies it and opens it in another tab of the same browser. That browser is signed in, so
// the session gate threw the link away and opened the app: no reset form, no word about it, and the token gone from the address.
// A recovery or invitation link opened while signed in now asks first. "Sign out and continue" signs out and shows the link's form
// with the same token; "Keep me signed in" lets the link go. The token stays in memory and is sent nowhere before the choice.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const ROOT = path.join(__dirname, '..', '..');
/** The British English sentence for a key, read from the catalogue (so the test follows the copy, not a duplicate of it). */
function en(key) {
  const text = fs.readFileSync(path.join(ROOT, 'src', 'v2', 'i18n', 'auth', 'en-GB.ts'), 'utf8');
  const m = new RegExp(`"${key.replace(/\./g, '\\.')}": ("(?:[^"\\\\]|\\\\.)*")`).exec(text);
  if (!m) throw new Error(`auth/en-GB has no ${key}`);
  return JSON.parse(m[1]);
}

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const ADMIN = { id: 'u-admin', username: 'qa-admin', displayName: 'QA Admin', role: 'admin', disabled: false, diaryEnabled: true, onboarded: true };
const APP = 'SIGNED-IN-APP';

/** A browser signed in as ADMIN until it signs out. `logoutFails` answers the sign-out with a server error. */
function signedInServer({ logoutFails = false } = {}) {
  const state = { signedIn: true };
  const handler = (rel, method) => {
    if (rel === '/api/auth/session') return state.signedIn ? json({ user: ADMIN }) : json({ error: 'not signed in' }, 401);
    if (rel === '/api/auth/logout' && method === 'POST') {
      if (logoutFails) return json({ error: 'try again' }, 500);
      state.signedIn = false;
      return json({ ok: true });
    }
    if (rel === '/api/auth/recovery/complete' && method === 'POST') return json({ ok: true });
    if (rel === '/api/auth/invitations/accept' && method === 'POST') return json({ user: { ...ADMIN, id: 'u-new', username: 'newbie', displayName: 'newbie', role: 'member' } });
    return undefined;
  };
  return { state, handler };
}

async function gate({ ssr, mount, React }) {
  const { SessionGate } = await ssr('/src/v2/data/session.tsx');
  const { SignIn } = await ssr('/src/v2/shell/SignIn.tsx');
  await mount(React.createElement(SessionGate, { signIn: (p) => React.createElement(SignIn, p) }, React.createElement('p', { id: 'app' }, APP)));
}
const carries = (requests, token) => requests.filter((r) => r.url.includes(token) || JSON.stringify(r.body ?? '').includes(token));
const heading = (q) => q('h1')?.textContent ?? '';

for (const [kind, token, title, body, form] of [
  ['recovery', 'rec-secret-1204', 'auth.linkSignedIn.recoveryTitle', 'auth.linkSignedIn.recoveryBody', 'auth.reset.title'],
  ['invite', 'inv-secret-1204', 'auth.linkSignedIn.inviteTitle', 'auth.linkSignedIn.inviteBody', 'auth.invite.title'],
]) {
  test(`a ${kind} link opened while signed in asks first, sends the token nowhere, and "Sign out and continue" reaches its form`, async () => {
    const { handler } = signedInServer();
    await withDom(server, { search: `?${kind}=${token}`, hash: '', handler }, async ({ React, ssr, mount, waitFor, q, byText, click, setValue, text, requests, w }) => {
      await gate({ ssr, mount, React });
      await waitFor(() => heading(q) === en(title) || text().includes(APP), { what: 'the session check to finish' });
      assert.equal(heading(q), en(title), 'the link screen shows instead of the app');
      assert.ok(text().includes(en(body).replaceAll('{name}', 'QA Admin')), 'says what the link does and who is signed in');
      assert.ok(!text().includes(APP), 'the app does not open over the link');
      assert.equal(w.location.search, '', 'the token is taken off the address');
      assert.ok(!w.location.href.includes(token));
      for (const store of [w.localStorage, w.sessionStorage]) {
        for (let i = 0; i < store.length; i++) assert.ok(!String(store.getItem(store.key(i))).includes(token), 'the token is kept in memory only');
      }
      assert.deepEqual(carries(requests, token), [], 'no request carries the token before the choice');

      await click(byText('button', en('auth.linkSignedIn.signOut')));
      await waitFor(() => heading(q) === en(form), { what: `the ${kind} form after signing out` });
      assert.equal(requests.filter((r) => r.url === '/api/auth/logout' && r.method === 'POST').length, 1, 'signed out once');
      assert.deepEqual(carries(requests, token), [], 'signing out does not send the token either');

      if (kind === 'recovery') {
        await setValue(q('input[type=password]'), 'a brand new password');
      } else {
        const [username, , password] = q('form').querySelectorAll('input:not([role=switch])');
        await setValue(username, 'newbie');
        await setValue(password, 'a brand new password');
      }
      await click(q('button[type=submit]'));
      const url = kind === 'recovery' ? '/api/auth/recovery/complete' : '/api/auth/invitations/accept';
      const sent = await waitFor(() => requests.find((r) => r.url === url), { what: `POST ${url}` });
      assert.equal(sent.body.token, token, 'the form sends the same token');
      assert.equal(sent.body.password, 'a brand new password');
    });
  });
}

test('"Keep me signed in" lets the link go and opens the app without sending the token', async () => {
  const { handler } = signedInServer();
  await withDom(server, { search: '?recovery=rec-keep-1204', hash: '', handler }, async ({ React, ssr, mount, waitFor, q, byText, click, text, requests }) => {
    await gate({ ssr, mount, React });
    await waitFor(() => heading(q) === en('auth.linkSignedIn.recoveryTitle') || text().includes(APP), { what: 'the session check to finish' });
    assert.equal(heading(q), en('auth.linkSignedIn.recoveryTitle'), 'the link screen shows instead of the app');
    await click(byText('button', en('auth.linkSignedIn.stay')));
    await waitFor(() => text().includes(APP), { what: 'the app' });
    assert.ok(!text().includes(en('auth.reset.title')), 'no reset form once the link is let go');
    assert.equal(requests.filter((r) => r.url === '/api/auth/logout').length, 0, 'still signed in');
    assert.deepEqual(carries(requests, 'rec-keep-1204'), []);
  });
});

test('a sign-out that fails says so and keeps the choice on screen', async () => {
  const { handler } = signedInServer({ logoutFails: true });
  await withDom(server, { search: '?recovery=rec-fail-1204', hash: '', handler }, async ({ React, ssr, mount, waitFor, q, byText, click, text, requests }) => {
    await gate({ ssr, mount, React });
    await waitFor(() => heading(q) === en('auth.linkSignedIn.recoveryTitle') || text().includes(APP), { what: 'the session check to finish' });
    assert.equal(heading(q), en('auth.linkSignedIn.recoveryTitle'), 'the link screen shows instead of the app');
    await click(byText('button', en('auth.linkSignedIn.signOut')));
    const alert = await waitFor(() => q('[role=alert]'), { what: 'the sign-out failure' });
    assert.equal(alert.textContent, en('auth.linkSignedIn.signOutFailed'));
    assert.equal(heading(q), en('auth.linkSignedIn.recoveryTitle'), 'the choice is still there to try again');
    assert.ok(!byText('button', en('auth.linkSignedIn.signOut')).disabled, 'the button works again');
    assert.ok(!text().includes(APP));
    assert.deepEqual(carries(requests, 'rec-fail-1204'), []);
  });
});

test('a signed-out browser still goes straight to the reset form (unchanged)', async () => {
  const handler = (rel) => (rel === '/api/auth/session' ? json({ error: 'not signed in' }, 401) : undefined);
  await withDom(server, { search: '?recovery=rec-out-1204', hash: '', handler }, async ({ React, ssr, mount, waitFor, q }) => {
    await gate({ ssr, mount, React });
    await waitFor(() => heading(q) === en('auth.reset.title'), { what: 'the reset form' });
  });
});

test('the new words exist in every interface language', () => {
  const keys = ['recoveryTitle', 'inviteTitle', 'recoveryBody', 'inviteBody', 'signOut', 'signingOut', 'stay', 'signOutFailed'].map((k) => `auth.linkSignedIn.${k}`);
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const text = fs.readFileSync(path.join(ROOT, 'src', 'v2', 'i18n', 'auth', `${loc}.ts`), 'utf8');
    for (const k of keys) assert.match(text, new RegExp(`"${k.replace(/\./g, '\\.')}": "[^"]+"`), `${loc} has ${k}`);
    for (const k of ['recoveryBody', 'inviteBody']) assert.match(new RegExp(`"auth\\.linkSignedIn\\.${k}": "([^"]+)"`).exec(text)[1], /\{name\}/, `${loc} ${k} names the account`);
  }
});
