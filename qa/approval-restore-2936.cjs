'use strict';
// sbstndalton/noevia#2936 and #2490 (with #2951): a write card waiting for approval was lost on reload or in another tab. The turn
// now waits on its open card after its tab goes away, and GET /api/tool-approvals?chat= returns what the card shows (`card`). A
// reloaded tab, whose saved copy ends with the person's own message (a native turn saves no blank reply), shows the card again,
// answers it, and shows the written reply once nothing is open. Mocked routes only. Fails on a build of main (it never asks
// while the last entry is the person's message, and shows no card), passes with the change. 375 and 768 px, light and dark.
// Synthetic data only.
const assert = require('node:assert/strict');
const { VIEWS, themedPage, shot, run } = require('./ui-batch-harness.cjs');

const CHAT = 'qa-2936';
const ID = 'ap-qa-2936';
const USER = { role: 'user', content: 'QA: write the synthetic file about spring planting.' };
const WRITTEN = { role: 'assistant', content: 'Wrote the synthetic file “spring-planting.md”.' };
const CARD = { id: ID, index: 0, name: 'project_write_file', args: '{"path":"qa/spring-planting.md","content":"QA synthetic notes"}', target: 'qa/spring-planting.md' };

run('approval-restore-2936', Number(process.env.QA_PORT || 32936), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: a reloaded tab shows the waiting card again and answers it`, async () => {
      const page = await themedPage(browser, view);
      try {
        let answered = false;
        const decisions = [];
        await page.route('**/api/**', (route) => {
          const req = route.request(), url = new URL(req.url()), p = url.pathname, json = (b, status = 200) => route.fulfill({ status, json: b });
          if (p === '/api/tool-approvals' && req.method() === 'GET') {
            return json({ pending: answered ? [] : [{ id: ID, kind: 'write', once: false, expiresInMs: 240000, card: CARD }] });
          }
          if (p === `/api/tool-approvals/${ID}` && req.method() === 'POST') {
            decisions.push(req.postDataJSON().decision);
            answered = true;
            return json({ ok: true });
          }
          if (p === `/api/chats/${CHAT}/history` && req.method() === 'GET') return json({ history: answered ? [USER, WRITTEN] : [USER], revision: answered ? 'qa-r2' : 'qa-r1' });
          if (/\/context$/.test(p)) return json({ project: null, freeContext: null });
          if (p === '/api/toolboxes') return json({ toolboxes: [], mcp: { enabled: false } });
          if (p === '/api/workspace') return json({ projects: [], freeChats: [{ id: CHAT, title: 'QA restored card chat', updatedAt: Date.now(), messages: [] }] });
          return route.fallback();
        });
        await page.goto(`${origin}/c/${CHAT}`);
        await page.getByText(USER.content).waitFor({ timeout: 15000 });
        const card = page.getByTestId('approval-restored');
        await card.waitFor({ timeout: 15000 });
        assert.equal((await card.getByTestId('tool-approval-target').count()), 1, 'the card names the file it writes');
        assert.ok((await card.textContent()).includes('qa/spring-planting.md'));
        assert.equal(await page.getByTestId('approval-elsewhere').count(), 0, 'the card itself, not only the notice');
        await shot(page, `approval-restore-2936-card-${view[0]}-${view[2]}`);
        await card.getByRole('button', { name: 'Allow once' }).click();
        await page.getByText(WRITTEN.content).waitFor({ timeout: 20000 });
        await card.waitFor({ state: 'detached', timeout: 10000 });
        assert.deepEqual(decisions, ['approve']);
        assert.equal(await page.locator('.msg[data-role="assistant"]').count(), 1, 'one written reply');
        await shot(page, `approval-restore-2936-answered-${view[0]}-${view[2]}`);
      } finally { await page.close(); }
    });
  }
});
