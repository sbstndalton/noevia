'use strict';
// sbstndalton/noevia#2950: the sidebar search found chats, projects and Space pages but no project file: searching a source's name
// (qa-file-1.md) listed only chats. Files whose name matches are now listed under "Files" with their project, and opening one
// opens its project. Fails on a build of main, passes with the change. 375 and 768 px, light and dark. Synthetic data only.
const assert = require('node:assert/strict');
const { VIEWS, themedPage, shot, run } = require('./ui-batch-harness.cjs');

const base = { goal: '', instructions: '', memories: [], chats: [], createdAt: 1, modes: ['chat'], pinned: false };
const projects = [
  { ...base, id: 'qa2950-p', name: 'QA 2950 project', updatedAt: 5000, archived: false, files: [{ name: 'qa-file-1.md', chars: 40 }, { name: 'qa-other.txt', chars: 12 }] },
  { ...base, id: 'qa2950-old', name: 'QA 2950 archived', updatedAt: 4000, archived: true, files: [{ name: 'qa-file-1-old.md', chars: 9 }] },
];

run('search-project-files-2950', Number(process.env.QA_PORT || 32950), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: a project file's name finds it, and opening it opens its project`, async () => {
      const page = await themedPage(browser, view);
      try {
        await page.route('**/api/workspace', (r) => r.fulfill({ json: { projects, freeChats: [] } }));
        await page.route('**/api/chats/search**', (r) => r.fulfill({ json: { chats: [], truncated: false } }));
        await page.goto(origin);
        await page.getByRole('button', { name: 'Send', exact: true }).waitFor({ timeout: 20000 });
        const toggle = page.getByRole('button', { name: 'Open navigation', exact: true });
        if (await toggle.isVisible()) await toggle.click();
        const box = page.locator('input.shell-search').filter({ visible: true }).first();
        if (!(await box.waitFor({ timeout: 6000 }).then(() => true, () => false))) await page.getByRole('button', { name: 'Search noevia' }).filter({ visible: true }).first().click();
        await box.waitFor({ timeout: 15000 });
        await box.fill('qa-file-1');
        const hit = page.getByRole('button', { name: 'qa-file-1.md, in QA 2950 project', exact: true });
        await hit.waitFor({ timeout: 5000 });
        assert.equal(await page.getByTestId('search-file').count(), 1, 'only the live project\'s matching file');
        assert.equal(await page.getByText('Files', { exact: true }).filter({ visible: true }).count(), 1);
        await shot(page, `search-project-files-2950-${view[0]}-${view[2]}`);
        await hit.click();
        await page.waitForURL(/\/p\/qa2950-p/, { timeout: 10000, waitUntil: 'commit' });
        await page.locator('h1.project-title').waitFor({ timeout: 5000 });
      } finally { await page.close(); }
    });
  }
});
