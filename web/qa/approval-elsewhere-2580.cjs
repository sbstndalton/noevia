'use strict';
// sbstndalton/noevia#2580: a chat open in a second tab while its reply waits for a write approval in the first. Only the first
// tab's stream carries the card, so this tab showed a blank reply, and kept it after the card was answered. It now asks the
// server for the account's open questions in the chat (GET /api/tool-approvals?chat=, noevia-rs fix/web-gaps-server), says
// the reply waits in another tab, and once nothing is open reads the saved copy, whose written reply replaces the blank one.
// Mocked routes only (this tab is "tab B"; the mocks stand for the first tab answering). Fails on a build of main (no line,
// and the blank reply stays), passes with the change. 375 and 768 px, light and dark. Synthetic data only.
const assert = require('node:assert/strict');
const { VIEWS, themedPage, shot, run } = require('./ui-batch-harness.cjs');

const CHAT = 'qa-2580';
const USER = { role: 'user', content: 'QA: save the synthetic page about spring planting.' };
const BLANK = { role: 'assistant', content: '' };
const WRITTEN = { role: 'assistant', content: 'Saved the synthetic page “Spring planting”.' };

run('approval-elsewhere-2580', Number(process.env.QA_PORT || 32580), async (check, browser, origin) => {
  for (const view of VIEWS) {
    await check(`${view[0]} px ${view[2]}: the second tab says the reply waits in another tab, then shows it once answered`, async () => {
      const page = await themedPage(browser, view);
      try {
        let answered = false;
        const asked = [];
        await page.route('**/api/**', (route) => {
          const req = route.request(), url = new URL(req.url()), p = url.pathname, json = (b, status = 200) => route.fulfill({ status, json: b });
          if (p === '/api/tool-approvals' && req.method() === 'GET') {
            asked.push(url.searchParams.get('chat'));
            return json({ pending: answered ? [] : [{ id: 'ap-qa-2580', kind: 'write', once: true, expiresInMs: 240000 }] });
          }
          if (p === `/api/chats/${CHAT}/history` && req.method() === 'GET') return json({ history: answered ? [USER, WRITTEN] : [USER, BLANK], revision: answered ? 'qa-r2' : 'qa-r1' });
          if (/\/context$/.test(p)) return json({ project: null, freeContext: null });
          if (p === '/api/toolboxes') return json({ toolboxes: [], mcp: { enabled: false } });
          if (p === '/api/workspace') return json({ projects: [], freeChats: [{ id: CHAT, title: 'QA approval chat', updatedAt: Date.now(), messages: [] }] });
          return route.fallback();
        });
        await page.goto(`${origin}/c/${CHAT}`);
        await page.getByText(USER.content).waitFor({ timeout: 15000 });
        const note = page.getByTestId('approval-elsewhere');
        await note.waitFor({ timeout: 15000 });
        assert.equal((await note.textContent()).trim(), 'Waiting for your approval in another tab or window. This chat updates once you answer there.');
        assert.equal(await note.getAttribute('role'), 'status');
        assert.ok(asked.length > 0 && asked.every((c) => c === CHAT), `asked for ${asked.join(', ')}`);
        await shot(page, `approval-elsewhere-2580-waiting-${view[0]}-${view[2]}`);
        // The first tab answers the card and its reply finishes there.
        answered = true;
        await page.getByText(WRITTEN.content).waitFor({ timeout: 20000 });
        await note.waitFor({ state: 'detached', timeout: 10000 });
        assert.equal(await page.locator('.msg[data-role="assistant"]').count(), 1, 'the written reply replaced the blank one (no second reply)');
        await shot(page, `approval-elsewhere-2580-answered-${view[0]}-${view[2]}`);
      } finally { await page.close(); }
    });
  }
});
