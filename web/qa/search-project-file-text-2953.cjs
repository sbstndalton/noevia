'use strict';
// sbstndalton/noevia#2953: the sidebar search listed a project file only when its NAME matched (#2950). With a server that
// offers GET /api/workspace/search, a file whose TEXT holds the query is listed too, under "Files", with the words around
// the match; a file matched both ways is one row; an archived project's file stays out; an incomplete search says so.
// A server without the route (404) leaves the name matches exactly as they were: no extra row, no error, and it is
// asked once. Fails on a build of main (which never asks), passes with the change. 375 and 768 px, light and dark.
// Synthetic data only; /api/workspace, /api/chats/search and /api/workspace/search are mocked.
const assert = require('node:assert/strict');
const { VIEWS, themedPage, shot, run } = require('./ui-batch-harness.cjs');

const base = { goal: '', instructions: '', memories: [], chats: [], createdAt: 1, modes: ['chat'], pinned: false };
const projects = [
  { ...base, id: 'qa2953-p', name: 'QA 2953 project', updatedAt: 5000, archived: false, files: [{ name: 'qa-heliotrope-notes.md', chars: 40 }, { name: 'qa-report.pdf', chars: 900 }, { name: 'qa-other.txt', chars: 12 }] },
  { ...base, id: 'qa2953-old', name: 'QA 2953 archived', updatedAt: 4000, archived: true, files: [{ name: 'qa-old.md', chars: 9 }] },
];
const answer = {
  files: [
    { projectId: 'qa2953-p', name: 'qa-heliotrope-notes.md', excerpt: 'Synthetic note about the heliotrope plan.' },
    { projectId: 'qa2953-p', name: 'qa-report.pdf', excerpt: '…page 2 of the synthetic report: the Heliotrope budget for next year is unchanged, and the rest of this line is long enough to wrap…' },
    { projectId: 'qa2953-old', name: 'qa-old.md', excerpt: 'an archived heliotrope line' },
  ],
  truncated: true,
};

async function openSearch(page, origin, fileSearch) {
  const asked = [];
  await page.route('**/api/workspace', (r) => r.fulfill({ json: { projects, freeChats: [] } }));
  await page.route('**/api/chats/search**', (r) => r.fulfill({ json: { chats: [], truncated: false } }));
  await page.route('**/api/workspace/search**', (r) => { asked.push(new URL(r.request().url()).searchParams.get('q')); return fileSearch(r); });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Send', exact: true }).waitFor({ timeout: 20000 });
  const toggle = page.getByRole('button', { name: 'Open navigation', exact: true });
  if (await toggle.isVisible()) await toggle.click();
  const box = page.locator('input.shell-search').filter({ visible: true }).first();
  if (!(await box.waitFor({ timeout: 6000 }).then(() => true, () => false))) await page.getByRole('button', { name: 'Search noevia' }).filter({ visible: true }).first().click();
  await box.waitFor({ timeout: 15000 });
  return { box, asked };
}

run('search-project-file-text-2953', Number(process.env.QA_PORT || 32953), async (check, browser, origin) => {
  for (const view of VIEWS) {
    const tag = `${view[0]} px ${view[2]}`;
    await check(`${tag}: a file's text finds it, once, with the words around the match, and opening it opens its project`, async () => {
      const page = await themedPage(browser, view);
      try {
        const { box, asked } = await openSearch(page, origin, (r) => r.fulfill({ json: answer }));
        await box.fill('heliotrope');
        const byText = page.getByRole('button', { name: 'qa-report.pdf, in QA 2953 project', exact: true });
        await byText.waitFor({ timeout: 5000 });
        const rows = page.getByTestId('search-file');
        assert.deepEqual(await rows.evaluateAll((els) => els.map((el) => el.getAttribute('aria-label'))),
          ['qa-heliotrope-notes.md, in QA 2953 project', 'qa-report.pdf, in QA 2953 project'], 'the name match first, each file once, nothing from the archived project');
        assert.deepEqual(asked, ['heliotrope'], 'one request, after the pause');
        const excerpt = byText.getByTestId('search-file-excerpt');
        assert.match(await excerpt.innerText(), /the Heliotrope budget/);
        assert.equal(await excerpt.locator('mark').innerText(), 'Heliotrope', 'the match is marked inside the excerpt');
        assert.match(await byText.getAttribute('aria-description'), /Heliotrope budget/);
        // The excerpt stays inside its row and is cut after two lines; the row does not push the sidebar wide.
        const fits = await byText.evaluate((el) => {
          const row = el.getBoundingClientRect(), ex = el.querySelector('[data-testid="search-file-excerpt"]').getBoundingClientRect();
          const line = parseFloat(getComputedStyle(el.querySelector('[data-testid="search-file-excerpt"]')).lineHeight);
          return { inside: ex.left >= row.left && ex.right <= row.right + 0.5 && ex.bottom <= row.bottom + 0.5, lines: ex.height / line, wide: el.scrollWidth > el.clientWidth + 1 };
        });
        assert.ok(fits.inside && !fits.wide, `the excerpt lies inside its row (${JSON.stringify(fits)})`);
        assert.ok(fits.lines <= 2.2, `at most two lines (${fits.lines})`);
        await page.getByText('File search may be incomplete. Narrow the search to see more matches.', { exact: true }).waitFor({ timeout: 3000 });
        assert.equal(await page.getByText('No matching chats, projects or pages.', { exact: true }).count(), 0);
        await shot(page, `search-project-file-text-2953-${view[0]}-${view[2]}`);
        await byText.click();
        await page.waitForURL(/\/p\/qa2953-p/, { timeout: 10000, waitUntil: 'commit' });
        await page.locator('h1.project-title').waitFor({ timeout: 5000 });
      } finally { await page.close(); }
    });
    await check(`${tag}: a server without the route leaves the name matches as they were, and is asked once`, async () => {
      const page = await themedPage(browser, view);
      const problems = [];
      page.on('pageerror', (e) => problems.push(String(e)));
      try {
        const { box, asked } = await openSearch(page, origin, (r) => r.fulfill({ status: 404, json: { error: 'not found' } }));
        await box.fill('heliotrope');
        await page.getByRole('button', { name: 'qa-heliotrope-notes.md, in QA 2953 project', exact: true }).waitFor({ timeout: 5000 });
        await page.waitForTimeout(900);
        assert.equal(await page.getByTestId('search-file').count(), 1, 'the name match only');
        assert.equal(await page.getByTestId('search-file-excerpt').count(), 0);
        // A word only a file's text could hold: nothing found, said the usual way, and no second request.
        await box.fill('budget');
        await page.getByText('No matching chats, projects or pages.', { exact: true }).waitFor({ timeout: 3000 });
        await page.waitForTimeout(900);
        assert.deepEqual(asked, ['heliotrope'], 'asked once, not again after the 404');
        assert.equal(await page.getByTestId('search-file').count(), 0);
        assert.equal(await page.getByText('File search may be incomplete. Narrow the search to see more matches.', { exact: true }).count(), 0);
        assert.deepEqual(problems, []);
        await shot(page, `search-project-file-text-2953-absent-${view[0]}-${view[2]}`);
      } finally { await page.close(); }
    });
  }
});
