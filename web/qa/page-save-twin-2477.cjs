'use strict';
// sbstndalton/noevia#2477 (the card part): the coworker's page-save approval card named only the Space, so two Spaces with one name
// looked identical. When another Space carries the same name the card now adds the Space id; a Space with a name of its own reads
// as before. 375 and 1280 px, light and dark. Offline: the diary fixture streams the pending call (tool_pending), Spaces and
// coworkers are mocked. Fails on a build of main (no id on the card).
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const { createFixture } = require('./diary-fixture.cjs');
const { withLocale } = require('./qa-locale.cjs');
const { createSpacesServer, mountSpaces, addSpecialists, mountSpecialists } = require('./spaces-harness.cjs');

const VIEWS = [[375, 812, 'light'], [375, 812, 'dark'], [1280, 900, 'light'], [1280, 900, 'dark']];
const SHOTS = process.env.QA_SHOTS || '';
if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
const PORT = Number(process.env.QA_PORT || 32477), origin = `http://localhost:${PORT}`;

(async () => {
  const fixture = createFixture(PORT); await fixture.listen();
  const browser = await chromium.launch({ headless: true, ...(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' }) });
  let failed = 0;
  const check = async (label, fn) => {
    try { await fn(); console.log(`PASS page-save-twin-2477: ${label}`); }
    catch (e) { failed++; console.log(`FAIL page-save-twin-2477: ${label}\n  ${String(e.message).split('\n').slice(0, 6).join('\n  ')}`); }
  };
  /** The card for a draft naming `pick(spaces)`, in a coworker's conversation. */
  async function cardFor(view, pick) {
    const page = await browser.newPage(withLocale({ viewport: { width: view[0], height: view[1] }, colorScheme: view[2] }));
    const server = createSpacesServer();
    const spaces = [server.addSpace('QA-2477 Notes'), server.addSpace('QA-2477 Notes'), server.addSpace('QA-2477 Other')];
    addSpecialists(server, {});
    const co = server.sp.add({ name: 'QA Talker', glyph: '✎', tint: 'success', spaces: [spaces[0].id, spaces[1].id, spaces[2].id], defaultSpace: spaces[0].id, projectId: 'specialist-qa-1', chatId: 'chat-qa-1' });
    await mountSpaces(page, server);
    await mountSpecialists(page, server);
    await page.route('**/api/chats/chat-qa-**/history', (r) => r.fulfill({ json: { history: [], revision: null } }));
    await page.route('**/api/chats/*/context', (r) => r.fulfill({ json: { project: { id: 'specialist-qa-1', name: 'QA Talker', model: 'synthetic', files: [], assets: [], toolboxes: ['core'] } } }));
    await page.goto(`${origin}/coworkers/${co.id}`);
    const box = page.getByPlaceholder('Message noevia…');
    await box.waitFor({ timeout: 20000 });
    await box.fill('live synthetic');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    for (let i = 0; i < 100 && !fixture.requests.length; i++) await page.waitForTimeout(50);
    await page.waitForTimeout(200);
    const target = pick(spaces);
    fixture.liveEvent({ type: 'tool_pending', index: 0, id: 'qa-2477', name: 'space_page_save', args: JSON.stringify({ title: 'QA page', content: 'Synthetic draft body.', spaceId: target.id }) });
    const dest = page.getByTestId('page-save-destination');
    await dest.waitFor({ timeout: 15000 });
    return { page, dest, target };
  }
  try {
    for (const view of VIEWS) {
      const tag = `${view[0]} px ${view[2]}`;
      await check(`${tag}: a Space whose name another Space also has shows its id on the card`, async () => {
        const { page, dest, target } = await cardFor(view, (s) => s[1]);
        try {
          const text = await dest.textContent();
          assert.match(text, /QA-2477 Notes/);
          assert.ok(text.includes(target.id), `the card names the Space id (${text})`);
          await dest.scrollIntoViewIfNeeded();
          if (SHOTS) await page.screenshot({ path: `${SHOTS}/page-save-twin-2477-twin-${view[0]}-${view[2]}.png` });
        } finally { fixture.finishLive(); await page.close(); }
      });
      await check(`${tag}: a Space with a name of its own reads as before, without the id`, async () => {
        const { page, dest, target } = await cardFor(view, (s) => s[2]);
        try {
          const text = await dest.textContent();
          assert.equal(text.trim(), 'This page will be saved to QA-2477 Other.');
          assert.ok(!text.includes(target.id));
          if (SHOTS) await page.screenshot({ path: `${SHOTS}/page-save-twin-2477-unique-${view[0]}-${view[2]}.png` });
        } finally { fixture.finishLive(); await page.close(); }
      });
    }
  } finally { await browser.close(); await fixture.close(); }
  if (failed) process.exitCode = 1;
})().catch((e) => { console.error(e); process.exitCode = 1; });
