'use strict';
// #190: page-save approval card shows the Space id when another Space has the same name,
// and a stopped-in-flight space_page_save shows a note + link to the Space.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const SPACE_A = '11111111-1111-4111-8111-111111111111';
const SPACE_B = '22222222-2222-4222-8222-222222222222';

// The Space list answers late on purpose: under a full gate on a loaded build machine it does (web#305), and a fixed pause then read the card
// before its destination line was there. Each test waits for the line the answer produces instead.
const SPACES_DELAY_MS = 300;
function makeHandler(spacesReply) {
  return async (rel, method) => {
    if (rel === '/api/spaces' && method === 'GET') {
      await new Promise((r) => setTimeout(r, SPACES_DELAY_MS));
      return typeof spacesReply === 'function' ? spacesReply() : json({ revision: 1, spaces: spacesReply }, 200);
    }
    return undefined;
  };
}
const waitText = (d, re) => d.waitFor(() => re.test(d.text()), { what: String(re) });

test('#190: pending space_page_save renders page-save card with Space id when twin name exists', async () => {
  const spaces = [
    { id: SPACE_A, name: 'Notes', createdAt: 1, updatedAt: 1 },
    { id: SPACE_B, name: 'Notes', createdAt: 2, updatedAt: 2 },
  ];
  await withDom(server, { role: 'member', handler: makeHandler(spaces) }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const calls = [{
      name: 'space_page_save',
      args: JSON.stringify({ spaceId: SPACE_B, title: 'Weekly plan', content: 'Draft body' }),
      status: 'pending',
      approvalId: 'ap-ps-1',
      once: true,
    }];
    const decisions = [];
    await d.mount(d.React.createElement(ToolCalls, { calls, onDecide: (id, dec) => decisions.push([id, dec]) }));
    await waitText(d, /This page will be saved to Notes/);
    const text = d.text();
    assert.match(text, /Save a page/);
    assert.match(text, new RegExp(`This page will be saved to Notes \\(Space id: ${SPACE_B}\\)\\. Another Space has the same name\\.`));
    assert.match(text, /Weekly plan/);
    assert.match(text, /Draft body/);
    const approveBtn = Array.from(d.qa('button')).find((b) => b.textContent.includes('Approve & save'));
    const declineBtn = Array.from(d.qa('button')).find((b) => b.textContent.includes('Decline'));
    assert.ok(approveBtn, 'Approve & save button');
    assert.ok(declineBtn, 'Decline button');
    assert.equal(Array.from(d.qa('button')).some((b) => b.textContent.includes('Allow for this chat')), false);
    await d.click(approveBtn);
    assert.deepEqual(decisions, [['ap-ps-1', 'approve']]);
  });
});

test('#190: pending space_page_save omits Space id when Space name is unique, and shows unverified on fetch error', async () => {
  const uniqueSpaces = [{ id: SPACE_A, name: 'Journal', createdAt: 1, updatedAt: 1 }];
  await withDom(server, { role: 'member', handler: makeHandler(uniqueSpaces) }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const calls = [{
      name: 'space_page_save',
      args: JSON.stringify({ spaceId: SPACE_A, title: 'Entry', content: 'Body' }),
      status: 'pending',
      approvalId: 'ap-ps-2',
      once: true,
    }];
    await d.mount(d.React.createElement(ToolCalls, { calls, onDecide: () => {} }));
    await waitText(d, /This page will be saved to Journal/);
    const text = d.text();
    assert.match(text, /This page will be saved to Journal\./);
    assert.doesNotMatch(text, new RegExp(SPACE_A));
  });

  await withDom(server, { role: 'member', handler: makeHandler(() => json({ error: 'boom' }, 500)) }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const calls = [{
      name: 'space_page_save',
      args: JSON.stringify({ spaceId: SPACE_A, title: 'Entry', content: 'Body' }),
      status: 'pending',
      approvalId: 'ap-ps-3',
      once: true,
    }];
    await d.mount(d.React.createElement(ToolCalls, { calls, onDecide: () => {} }));
    await waitText(d, /Could not check the destination/);
    assert.match(d.text(), new RegExp(`Could not check the destination \\(Space id: ${SPACE_A}\\)`));
  });
});

test('#190: stopped in-flight space_page_save warns that page may be saved and links to Space', async () => {
  await withDom(server, { role: 'member', handler: makeHandler([]) }, async (d) => {
    const { ToolCalls } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const calls = [{
      name: 'space_page_save',
      args: JSON.stringify({ spaceId: SPACE_A, title: 'Entry', content: 'Body' }),
      status: 'stopped',
    }];
    await d.mount(d.React.createElement(ToolCalls, { calls }));
    await waitText(d, /Stopped while saving/);
    assert.match(d.text(), /Stopped while saving\. The page may already be saved\./);
    const link = d.q(`a[href="#/spaces/${SPACE_A}"]`);
    assert.ok(link, 'link to Space');
  });
});

test('#190: all 9 shipped locales include pageSave.stoppedInFlight and pageSave.openSpace', () => {
  const dir = path.join(__dirname, '../../src/shared/i18n/assistants');
  for (const file of fs.readdirSync(dir).filter((f) => /^[a-z]{2}-[A-Z]{2}\.ts$/.test(f) && f !== 'en-US.ts')) {
    const text = fs.readFileSync(path.join(dir, file), 'utf8');
    for (const key of ['pageSave.stoppedInFlight', 'pageSave.openSpace']) {
      assert.ok(text.includes(`'${key}':`), `${file} lacks ${key}`);
    }
  }
});
