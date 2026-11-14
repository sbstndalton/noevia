'use strict';
// sbstndalton/noevia#2468 (the hint part): a Settings search that finds a section through a keyword, not its name, shows that keyword
// under the name, so the list says why the section matches. A name match, and an empty search, show none. 375 and 1280 px, light and
// dark. Offline (diary-fixture.cjs). Fails on a build of main (no hint).
const assert = require('node:assert/strict');
const { themedPage, shot, run } = require('./ui-batch-harness.cjs');
const { openSettings } = require('./nav.cjs');

const VIEWS = [[375, 812, 'light'], [375, 812, 'dark'], [1280, 900, 'light'], [1280, 900, 'dark']];

run('settings-search-hint-2468', Number(process.env.QA_PORT || 32469), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: a keyword match names the keyword under the section; a name match and no search show none`, async () => {
      const page = await themedPage(browser, view);
      try {
        await page.goto(origin);
        await page.getByRole('textbox', { name: 'Message', exact: true }).waitFor();
        await openSettings(page);
        const settings = page.getByRole('dialog', { name: 'Settings', exact: true });
        const search = settings.getByLabel('Search settings');
        const row = settings.locator('.settings-navigation nav button', { hasText: 'Security and login' });
        await row.waitFor();
        assert.equal(await settings.locator('.settings-nav-match').count(), 0, 'no hint without a search');
        await search.fill('passkey');
        await row.locator('.settings-nav-match').waitFor({ timeout: 5000 });
        assert.equal((await row.locator('.settings-nav-match').textContent()).trim(), 'passkeys');
        assert.equal(await settings.getByRole('button', { name: 'Security and login', exact: true }).count(), 1, 'the hint does not change the name of the button');
        assert.equal(await row.getAttribute('aria-describedby'), await row.locator('.settings-nav-match').getAttribute('id'), 'it is the button\'s description');
        await page.waitForTimeout(700); // the Settings window has finished springing in
        await shot(page, `settings-search-hint-2468-keyword-${view[0]}-${view[2]}`);
        await search.fill('security');
        await row.waitFor();
        assert.equal(await settings.locator('.settings-nav-match').count(), 0, 'the name holds the query: no hint');
        await search.fill('');
        assert.equal(await settings.locator('.settings-nav-match').count(), 0, 'a cleared search shows none');
      } finally { await page.close(); }
    });
  }
});
