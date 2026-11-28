'use strict';
// sbstndalton/noevia#2948: on Models > Routing, a member who set Fast and Smart back to "— pick a model —" and pressed Save routing
// got no request and, as testers saw it, no message: the refusal replaced the whole routing form (it was kept as the section's
// load error). Auto needs both, so nothing is sent, and the reason now shows beside the button with the form still there; picking
// a model clears it, and a save then goes out. Offline: the fixture serves the build; the Models endpoints are stubs. Fails on a
// build of main, passes with the change. Synthetic data only.
//   PLAYWRIGHT_MODULE=<playwright-core> QA_CHROME_PATH=<Chrome> QA_DIST=<dist> QA_CORE_SERVER=<core server/> [QA_SHOTS=<dir>] node qa/routing-clear-2948.cjs
const assert = require('node:assert/strict');
const { run, openPage, shot } = require('./web-fixes-lib.cjs');

const MEMBER = { id: 'qa-member', username: 'qa-member', displayName: 'QA member', role: 'member', diaryEnabled: false, onboarded: true };
const VIEWS = [{ name: '375', options: { viewport: { width: 375, height: 812 } } }, { name: '1280', options: { viewport: { width: 1280, height: 900 } } }];
const MODEL = 'QA-Synthetic-Q4';

run('routing-clear-2948', Number(process.env.QA_PORT || 32948), async (check, browser, origin) => {
  for (const view of VIEWS) {
    for (const theme of ['light', 'dark']) {
      await check(`${view.name} px ${theme}: clearing Fast and Smart says Auto needs both, keeps the form, and sends nothing`, async () => {
        const puts = [];
        const mock = async (page) => {
          await page.route('**/api/models/installed', (r) => r.fulfill({ json: [{ name: MODEL, labels: [], loaded: true }] }));
          await page.route('**/api/models/capabilities', (r) => r.fulfill({ json: { kind: 'llamacpp', admin: false, autotune: false, presets: true, download: true, runtimeOptions: false, modelManagement: false } }));
          await page.route('**/api/auto-roles', (r) => {
            if (r.request().method() === 'PUT') { puts.push(r.request().postDataJSON()); return r.fulfill({ json: { ok: true } }); }
            return r.fulfill({ json: { configured: true, roles: { fast: MODEL, smart: MODEL }, missing: [] } });
          });
          await page.route('**/api/routing-default', (r) => r.fulfill({ json: { routing: 'auto' } }));
          await page.route('**/api/model-manager/**', (r) => r.fulfill({ status: 403, json: { error: 'Administrator required' } }));
        };
        const { page, context } = await openPage(browser, view, theme, { user: MEMBER, mock });
        await page.goto(`${origin}/models?section=routing`);
        const save = page.getByRole('button', { name: 'Save routing', exact: true });
        await save.waitFor({ timeout: 15000 });
        const fast = page.locator('.route-roles label', { hasText: 'Fast' }).locator('select');
        const smart = page.locator('.route-roles label', { hasText: 'Smart' }).locator('select');
        await fast.selectOption('');
        await smart.selectOption('');
        await save.click();
        const note = page.getByTestId('routing-save-error');
        await note.waitFor({ timeout: 5000 });
        assert.equal((await note.textContent()).trim(), 'Auto needs both a fast and a smart model.');
        assert.equal(await note.getAttribute('role'), 'alert');
        assert.equal(await fast.count(), 1, 'the routing form is still there');
        assert.equal(await fast.getAttribute('aria-invalid'), 'true');
        assert.deepEqual(puts, [], 'nothing was sent');
        await shot(page, `2948-routing-cleared-${view.name}-${theme}`, { fullPage: true });
        // Picking models again clears the reason, and the save goes out.
        await fast.selectOption(MODEL);
        await smart.selectOption(MODEL);
        assert.equal(await note.count(), 0);
        await save.click();
        await page.getByText('Saved. Models load on demand.', { exact: true }).waitFor({ timeout: 5000 });
        assert.equal(puts.length, 1);
        assert.equal(puts[0].fast, MODEL);
        await context.close();
      });
    }
  }
});
