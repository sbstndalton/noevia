'use strict';
// sbstndalton/noevia#2674: "Create a passkey" on the sign-in "Secure your account" card opened Settings > Appearance as if the
// account were new (the same fault #2581 fixed for "Set up later"). The card now closes and the app stays on the page the address
// was at. 375 and 1280 px, light and dark. Offline (diary-fixture.cjs, mocked auth; a virtual authenticator makes the credential).
// Fails on a build of main.
const assert = require('node:assert/strict');
const { themedPage, shot, run } = require('./ui-batch-harness.cjs');

const VIEWS = [[375, 812, 'light'], [375, 812, 'dark'], [1280, 900, 'light'], [1280, 900, 'dark']];

function mockAuth(page) {
  const state = { signedIn: false, verified: 0 };
  const user = () => ({ id: 'qa-2674', username: 'qa-member', displayName: 'QA member', role: 'member', disabled: false, diaryEnabled: false, onboarded: true });
  return page.route('**/api/**', (route) => {
    const req = route.request(), p = new URL(req.url()).pathname, json = (b, status = 200) => route.fulfill({ status, json: b });
    if (p === '/api/auth/session') return state.signedIn ? json({ user: user() }) : json({ error: 'Not signed in' }, 401);
    if (p === '/api/auth/login/password') { state.signedIn = true; return json({ user: user() }); }
    if (p === '/api/auth/passkeys/register/options') return json({ challengeToken: 'qa-token', options: {
      challenge: 'cWEtMjY3NC1jaGFsbGVuZ2U', rp: { name: 'QA', id: 'localhost' },
      user: { id: 'cWEtMjY3NA', name: 'qa-member', displayName: 'QA member' },
      pubKeyCredParams: [{ type: 'public-key', alg: -7 }], authenticatorSelection: { residentKey: 'required', userVerification: 'required' }, timeout: 20000, attestation: 'none' } });
    if (p === '/api/auth/passkeys/register/verify') { state.verified++; return json({ verified: true }); }
    if (p === '/api/profile') return json({ user: user(), passkeys: [] });
    if (p === '/api/setup/status') return json({ configured: true });
    if (p === '/api/integrations/storage') return json({ kind: 'local', corpusRoot: '' });
    if (p === '/api/models/routing-default' || p === '/api/routing-default') return json({ routing: 'auto' });
    return route.continue();
  }).then(() => state);
}

run('passkey-create-2674', Number(process.env.QA_PORT || 32674), async (check, browser, origin) => {
  for (const view of VIEWS) {
    const [width, , theme] = view;
    await check(`${width} px ${theme}: "Create a passkey" on the sign-in card closes it and stays on the page (no Settings)`, async () => {
      const page = await themedPage(browser, view);
      try {
        const cdp = await page.context().newCDPSession(page);
        await cdp.send('WebAuthn.enable');
        await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } });
        const state = await mockAuth(page);
        await page.goto(origin);
        await page.locator('#username').fill('qa-member');
        await page.locator('#password').fill('qa synthetic password 2674');
        await page.getByRole('button', { name: 'Sign in with password' }).click();
        await page.getByRole('heading', { name: 'Secure your account' }).waitFor({ timeout: 15000 });
        await shot(page, `passkey-create-2674-card-${width}-${theme}`);
        await page.getByRole('button', { name: 'Create a passkey' }).click();
        await page.getByRole('textbox', { name: 'Message', exact: true }).waitFor({ timeout: 15000 });
        await page.waitForTimeout(600);
        assert.equal(state.verified, 1, 'the passkey was registered');
        assert.equal(await page.getByRole('dialog', { name: 'Settings', exact: true }).count(), 0, 'Settings did not open');
        assert.ok(!new URL(page.url()).pathname.startsWith('/settings'), `the address stays on the page (${new URL(page.url()).pathname})`);
        await shot(page, `passkey-create-2674-after-${width}-${theme}`);
      } finally { await page.close(); }
    });
  }
});
