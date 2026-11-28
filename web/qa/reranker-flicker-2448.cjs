'use strict';
// sbstndalton/noevia#2448 (item 3): a reranker that the deployment switched on with no model chosen read "Configured" with its switch
// ON until the machines probe answered, then flipped to Off. Until the probe has answered the row now reads "Checking…" with the
// switch off, and settles on Off. 375 and 768 px, light and dark. Offline; the probe answer is held back to see the first state.
// Fails on a build of main (Configured, switch on, before the probe).
const assert = require('node:assert/strict');
const { VIEWS, themedPage, shot, run, mockModelsApi } = require('./ui-batch-harness.cjs');
const { openModelsPage, openModelsTab } = require('./nav.cjs');

const reranker = { id: 'reranker', model: null, state: 'off', canChange: true, enabled: true, source: 'deployment', choice: null, choices: [] };
const services = { admin: true, services: [
  { id: 'embedding', model: 'Synthetic-Embed-Q8', state: 'active', canChange: false }, reranker,
  { id: 'ocr', model: null, state: 'active', canChange: false }, { id: 'documents', model: null, state: 'active', canChange: false }] };

run('reranker-flicker-2448', Number(process.env.QA_PORT || 32448), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: before the probe answers the reranker row reads Checking… with its switch off, then settles on Off`, async () => {
      const page = await themedPage(browser, view);
      let release; const held = new Promise((r) => { release = r; });
      try {
        await mockModelsApi(page, { extra: (p, req, json) => {
          if (p === '/api/models/assignments') return json(services);
          if (p === '/api/models/machines') return held.then(() => json({ machines: [{ id: 'local', builtIn: true, name: null, address: null, services: ['embedding', 'reranker', 'ocr', 'documents'] }], services: [], health: { services: { reranker: { state: 'unknown' } }, machines: { local: 'up' } } }));
        } });
        const root = await openModelsPage(page, origin, { direct: true });
        await openModelsTab(root, 'Your models');
        const rowEl = root.getByRole('region', { name: 'What each service uses' }).locator('[data-service="reranker"]');
        await rowEl.waitFor({ timeout: 15000 });
        await rowEl.getByText('Checking…', { exact: true }).waitFor({ timeout: 5000 });
        const toggle = rowEl.getByRole('switch');
        assert.equal(await toggle.isChecked(), false, 'the switch is not on while nothing is known');
        assert.equal(await rowEl.getByText('Configured', { exact: true }).count(), 0, 'no Configured pill yet');
        await rowEl.scrollIntoViewIfNeeded();
        await shot(page, `reranker-checking-${view[0]}-${view[2]}`);
        release();
        await rowEl.getByText('Off', { exact: true }).waitFor({ timeout: 10000 });
        assert.equal(await toggle.isChecked(), false);
        assert.equal(await rowEl.getByText('Checking…', { exact: true }).count(), 0);
        await shot(page, `reranker-settled-${view[0]}-${view[2]}`);
      } finally { release(); await page.close(); }
    });
  }
});
