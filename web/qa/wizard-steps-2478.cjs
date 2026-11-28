'use strict';
// sbstndalton/noevia#2478: the setup wizard resumed only past steps the server could show as done (Diary on, a passkey).
// (1) A member who left the Diary off and pressed Continue resumed at step 1 again; (2) one who ticked the Diary and signed out
// before the storage choice resumed at Preferences, skipping it. Each step left forward is now recorded in the account's
// preferences record (`setupDone`, noevia-rs fix/web-gaps-server) and a resumed wizard opens at the first step not passed.
// Mocked routes only, the record kept as the server keeps it. Fails on a build of main, passes with the change. 375 and 768 px,
// light and dark. Synthetic account only.
const assert = require('node:assert/strict');
const { VIEWS, themedPage, shot, run } = require('./ui-batch-harness.cjs');

async function wizard(page) {
  const state = { signedIn: false, diaryEnabled: false, setupDone: [], puts: [] };
  const user = () => ({ id: 'qa-2478', username: 'qa-member', displayName: 'QA member', role: 'member', disabled: false, diaryEnabled: state.diaryEnabled, onboarded: false });
  await page.route('**/api/**', (route) => {
    const req = route.request(), p = new URL(req.url()).pathname, json = (b, status = 200) => route.fulfill({ status, json: b });
    if (p === '/api/auth/session') return state.signedIn ? json({ user: user() }) : json({ error: 'Not signed in' }, 401);
    if (p === '/api/auth/login/password') { state.signedIn = true; return json({ user: user() }); }
    if (p === '/api/auth/logout') { state.signedIn = false; return json({ ok: true }); }
    if (p === '/api/profile') return json({ user: user(), passkeys: [] });
    if (p === '/api/profile/features') { state.diaryEnabled = req.postDataJSON().diaryEnabled; return json({ diaryEnabled: state.diaryEnabled }); }
    if (p === '/api/account/preferences') {
      if (req.method() === 'PUT') { const body = req.postDataJSON(); state.puts.push(body); if (Array.isArray(body.setupDone)) state.setupDone = body.setupDone; }
      return json({ notifications: { replyFinished: true, approvalNeeded: true }, sendKey: 'enter', locale: 'system', ...(state.setupDone.length ? { setupDone: state.setupDone } : {}), updatedAt: null });
    }
    if (p === '/api/setup/status') return json({ configured: true });
    if (p === '/api/integrations/storage') return json({ kind: 'local', corpusRoot: '' });
    return route.continue();
  });
  const signIn = async () => {
    await page.locator('#username').fill('qa-member');
    await page.locator('#password').fill('qa synthetic password 2478');
    await page.getByRole('button', { name: 'Sign in with password' }).click();
  };
  const signOut = async () => {
    await page.getByRole('button', { name: 'Sign out — resume later' }).click();
    await page.locator('#username').waitFor({ timeout: 15000 });
  };
  const at = async () => {
    await page.getByRole('heading', { level: 1 }).first().waitFor({ timeout: 15000 });
    await page.getByText(/^\d \/ 3$/).waitFor({ timeout: 15000 });
    return { label: await page.getByText(/^\d \/ 3$/).textContent(), heading: await page.getByRole('heading', { level: 1 }).first().textContent() };
  };
  return { state, signIn, signOut, at };
}

run('wizard-steps-2478', Number(process.env.QA_PORT || 32478), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: Diary left off, Continue, sign out → sign in → the wizard opens past the Diary step`, async () => {
      const page = await themedPage(browser, view);
      try {
        const w = await wizard(page);
        await page.goto(origin);
        await w.signIn();
        await page.getByRole('heading', { name: 'Set up the diary' }).waitFor({ timeout: 15000 });
        await page.getByText('1 / 3', { exact: true }).waitFor();
        await page.getByRole('button', { name: 'Continue', exact: true }).click();
        await page.getByRole('heading', { name: 'Preferences' }).waitFor();
        await w.signOut();
        assert.deepEqual(w.state.puts.map((b) => b.setupDone), [['diary']], 'the Diary step was recorded before signing out');
        await w.signIn();
        const where = await w.at();
        assert.deepEqual(where, { label: '2 / 3', heading: 'Preferences' }, `opened at ${where.label} (${where.heading})`);
        const dots = await page.locator('.wizard-dot').evaluateAll((els) => els.map((e) => e.className));
        assert.ok(/done/.test(dots[0]) && /active/.test(dots[1]), `progress dots: ${dots.join(' | ')}`);
        await shot(page, `wizard-steps-2478-off-${view[0]}-${view[2]}`);
      } finally { await page.close(); }
    });
    await check(`${view[0]} px ${view[2]}: Diary ticked, signed out before the storage choice → the wizard opens at the Diary step`, async () => {
      const page = await themedPage(browser, view);
      try {
        const w = await wizard(page);
        await page.goto(origin);
        await w.signIn();
        await page.getByRole('heading', { name: 'Set up the diary' }).waitFor({ timeout: 15000 });
        await page.getByRole('checkbox', { name: /Enable the Diary add-on/ }).click(); // saved at once; the storage choice shows
        await page.getByRole('button', { name: 'Skip — set up later in Settings' }).waitFor();
        await w.signOut();
        assert.equal(w.state.puts.length, 0, 'no step was passed');
        await w.signIn();
        const where = await w.at();
        assert.deepEqual(where, { label: '1 / 3', heading: 'Set up the diary' }, `opened at ${where.label} (${where.heading})`);
        assert.equal(await page.getByRole('checkbox', { name: /Enable the Diary add-on/ }).isChecked(), true, 'the saved Diary choice is kept');
        await page.getByRole('button', { name: 'Skip — set up later in Settings' }).waitFor({ timeout: 2000 });
        await shot(page, `wizard-steps-2478-storage-${view[0]}-${view[2]}`);
      } finally { await page.close(); }
    });
  }
});
