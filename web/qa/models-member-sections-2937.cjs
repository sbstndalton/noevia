'use strict';
// sbstndalton/noevia#2937: a member could open /models?section=performance and see administrators' controls (Check again, Run the
// prompt suite, Optimize, the memory budget and idle unload) while the server refuses every read behind them (403 on calibration,
// autotune, inference-budget, idle-unload, backends, downloads). Performance is now an administrators' section: a member has no
// Performance tab, and an address or link to it opens Models. Routing stays for a member: it is their own workspace's routing (PUT
// /api/auto-roles and /api/routing-default accept a member). An administrator keeps all four sections.
// Offline: the fixture serves the build; the Models endpoints are stubs. Fails on a build of main, passes with the change.
//   PLAYWRIGHT_MODULE=<playwright-core> QA_CHROME_PATH=<Chrome> QA_DIST=<dist> QA_CORE_SERVER=<core server/> [QA_SHOTS=<dir>] node qa/models-member-sections-2937.cjs
const assert = require('node:assert/strict');
const { run, openPage, shot, ADMIN } = require('./web-fixes-lib.cjs');

const MEMBER = { id: 'qa-member', username: 'qa-member', displayName: 'QA member', role: 'member', diaryEnabled: false, onboarded: true };
const VIEWS = [{ name: '375', options: { viewport: { width: 375, height: 812 } } }, { name: '1280', options: { viewport: { width: 1280, height: 900 } } }];
const ADMIN_CONTROLS = ['Check again', 'Run the prompt suite', 'Optimize'];

const mock = ({ admin }) => async (page) => {
  await page.route('**/api/models/installed', (r) => r.fulfill({ json: [{ name: 'QA-Synthetic-Q4', labels: [], loaded: true }] }));
  await page.route('**/api/models/capabilities', (r) => r.fulfill({ json: { kind: 'llamacpp', admin, autotune: admin, presets: true, download: true, runtimeOptions: false, modelManagement: admin } }));
  await page.route('**/api/auto-roles', (r) => r.fulfill({ json: { configured: true, roles: { fast: 'QA-Synthetic-Q4', smart: 'QA-Synthetic-Q4' }, missing: [] } }));
  await page.route('**/api/routing-default', (r) => r.fulfill({ json: { routing: 'auto' } }));
  // What production answers a member for the Performance reads; an administrator gets empty, valid answers.
  for (const p of ['calibration', 'autotune', 'inference-budget', 'idle-unload', 'backends', 'downloads', 'hardware', 'evidence']) {
    await page.route(`**/api/models/${p}**`, (r) => admin ? r.fulfill({ json: p === 'autotune' || p === 'calibration' ? { job: null, history: [] } : {} }) : r.fulfill({ status: 403, json: { error: 'administrator required' } }));
  }
  await page.route('**/api/model-manager/**', (r) => admin ? r.fulfill({ json: { models: [], unregistered: [], revision: 'r1' } }) : r.fulfill({ status: 403, json: { error: 'Administrator required' } }));
};

const tabs = async (page) => {
  const row = page.locator('.model-manager-page .mm-tabs-row');
  await row.getByRole('tab', { name: 'Models', exact: true }).waitFor({ timeout: 15000 });
  await page.waitForTimeout(300); // the profile answer lands; the strip settles
  return (await row.getByRole('tab').allTextContents()).map((s) => s.trim());
};

run('models-member-sections-2937', Number(process.env.QA_PORT || 32937), async (check, browser, origin) => {
  for (const view of VIEWS) {
    for (const theme of ['light', 'dark']) {
      const tag = `${view.name} px ${theme}`;

      await check(`${tag}: a member's /models?section=performance opens Models, with no Performance tab and no admin controls`, async () => {
        const { page, context, errors } = await openPage(browser, view, theme, { user: MEMBER, mock: mock({ admin: false }) });
        await page.goto(`${origin}/models?section=performance`);
        assert.deepEqual(await tabs(page), ['Models', 'Routing', 'Advanced']);
        await page.locator('.model-manager-page [role=tab][aria-selected=true]', { hasText: 'Models' }).waitFor({ timeout: 5000 });
        await page.waitForFunction(() => window.location.search === '', null, { timeout: 5000 });
        for (const name of ADMIN_CONTROLS) assert.equal(await page.getByRole('button', { name, exact: true }).count(), 0, `a member sees ${name}`);
        assert.equal(await page.getByText('How models run on this machine', { exact: false }).count(), 0, 'the Performance section rendered');
        await shot(page, `2937-member-performance-${view.name}-${theme}`, { fullPage: true });
        assert.deepEqual(errors, []);
        await context.close();
      });

      await check(`${tag}: a member keeps Routing, their own workspace's routing`, async () => {
        const { page, context, errors } = await openPage(browser, view, theme, { user: MEMBER, mock: mock({ admin: false }) });
        await page.goto(`${origin}/models?section=routing`);
        await tabs(page);
        await page.locator('.model-manager-page [role=tab][aria-selected=true]', { hasText: 'Routing' }).waitFor({ timeout: 5000 });
        await page.getByRole('button', { name: 'Save routing', exact: true }).waitFor({ timeout: 10000 });
        assert.deepEqual(errors, []);
        await context.close();
      });

      await check(`${tag}: an administrator keeps all four sections and Performance`, async () => {
        const { page, context } = await openPage(browser, view, theme, { user: ADMIN, mock: mock({ admin: true }) });
        await page.goto(`${origin}/models?section=performance`);
        assert.deepEqual(await tabs(page), ['Models', 'Routing', 'Performance', 'Advanced']);
        await page.locator('.model-manager-page [role=tab][aria-selected=true]', { hasText: 'Performance' }).waitFor({ timeout: 5000 });
        await page.getByText('How models run on this machine', { exact: false }).first().waitFor({ timeout: 10000 });
        assert.equal(new URL(page.url()).search, '?section=performance');
        await shot(page, `2937-admin-performance-${view.name}-${theme}`, { fullPage: true });
        await context.close();
      });
    }
  }
});
