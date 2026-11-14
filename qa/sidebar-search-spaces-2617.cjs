'use strict';
// sbstndalton/noevia#2617: every settled query in the sidebar search listed the Spaces again (GET /api/spaces) before asking each Space
// for pages. The list is now asked once for an open search; refining a query costs only the page requests, and a search that was
// closed and opened again lists the Spaces afresh. 375 and 1280 px, light and dark. Offline (spaces-harness: /api/spaces is a stub).
// Fails on a build of main (the Spaces are listed once per query).
const assert = require('node:assert/strict');
const { themedPage, run, createSpacesServer, mountSpaces, open, openNav } = require('./spaces-harness.cjs');

const VIEWS = [[375, 812, 'light'], [375, 812, 'dark'], [1280, 900, 'light'], [1280, 900, 'dark']];

async function openSearch(page) {
  await openNav(page);
  const field = page.getByRole('textbox', { name: 'Search noevia' });
  if (!(await field.isVisible().catch(() => false))) await page.getByRole('button', { name: 'Search noevia' }).filter({ visible: true }).first().click();
  await field.waitFor({ timeout: 10000 });
  return field;
}
const spaceLists = (server) => server.calls.filter((c) => c.method === 'GET' && /^\/api\/spaces\/?(\?.*)?$/.test(c.path)).length;

run('sidebar-search-spaces-2617', Number(process.env.QA_PORT || 32617), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: refining a query asks only for pages; closing the search and opening it again lists the Spaces afresh`, async () => {
      const page = await themedPage(browser, view);
      const server = createSpacesServer();
      const a = server.addSpace('QA-2617 space A');
      server.addSpace('QA-2617 space B');
      server.addPage(a.id, 'QA-2617 alpha page', 'body');
      try {
        await page.route('**/api/chats/search**', (r) => r.fulfill({ json: { chats: [], truncated: false } }));
        await mountSpaces(page, server);
        await open(page, origin, '/');
        const field = await openSearch(page);
        const hit = page.getByRole('button', { name: 'QA-2617 alpha page, in QA-2617 space A', exact: true });
        await field.fill('QA-2617');
        await hit.waitFor({ timeout: 10000 });
        const afterFirst = spaceLists(server);
        assert.ok(afterFirst >= 1, 'the Spaces were listed for the first query');
        const pagesBefore = server.calls.filter((c) => /\/pages\?/.test(c.path)).length;
        await field.fill('QA-2617 alpha');
        await hit.waitFor({ timeout: 10000 });
        await page.waitForTimeout(600);
        await field.fill('QA-2617 alpha page');
        await page.waitForTimeout(900);
        await hit.waitFor({ timeout: 10000 });
        assert.ok(server.calls.filter((c) => /\/pages\?/.test(c.path)).length > pagesBefore, 'the refined queries asked for pages');
        assert.equal(spaceLists(server), afterFirst, `the Spaces were not listed again for the refinements (${spaceLists(server)} lists after ${afterFirst})`);
        // Clear the search: the kept list goes; the next search lists the Spaces again.
        await field.fill('');
        await page.waitForTimeout(500);
        await field.fill('QA-2617');
        await hit.waitFor({ timeout: 10000 });
        assert.equal(spaceLists(server), afterFirst + 1, 'a new search lists the Spaces again');
      } finally { await page.close(); }
    });
  }
});
