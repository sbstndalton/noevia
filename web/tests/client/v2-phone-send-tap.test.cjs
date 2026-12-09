'use strict';
// Phone, new chat: the screen collapses while the message box has focus (#3565), so a button tap that blurred the box moved the button
// before the click landed (Send did nothing the first time). A mousedown on a button there must be default-prevented, which keeps focus in
// the box. jsdom neither lays out nor moves focus on mousedown; the real tap proof is qa/v2-phone-send-tap.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const handler = (rel, method, body) => {
  if (rel === '/api/workspace') return { projects: [], freeChats: [] };
  if (rel === '/api/features') return { flags: {} };
  if (rel === '/api/freechats' && method === 'POST') return { ok: true, chats: body.chats };
  if (rel === '/api/models/installed') return [];
  if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
  if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
  if (rel.includes('/context')) return { project: null };
  return undefined;
};

test('new chat: pressing a button keeps focus in the message box; other presses behave as before', async () => {
  await withDom(server, { role: 'member', hash: '#/chat', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
    const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    // The harness shell has an empty layout: this one shows the suggestions, as the default layout does.
    const { ShellContext } = await d.ssr('/src/v2/shell/shell-context.tsx');
    const shell = { isMobile: true, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openHistory() {}, openSettings() {}, layout: { suggestions: 'show' }, setLayout() {} };
    await d.mount(d.React.createElement(ShellContext.Provider, { value: shell }, d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface))));
    await d.waitFor(() => d.q('textarea'), { what: 'composer' });
    await d.settle(100);

    const box = d.q('textarea');
    const send = () => d.q('button[aria-label="Send"]');
    const suggestion = () => d.q('ul li button');
    /** True when the press was default-prevented, i.e. the browser would leave focus where it is. */
    const held = (el) => !el.dispatchEvent(new d.w.MouseEvent('mousedown', { bubbles: true, cancelable: true }));

    assert.equal(held(send()), false, 'box not focused: a press is left alone');

    await d.setValue(box, 'QA first tap');
    await d.act(async () => { box.focus(); });
    assert.equal(held(send()), true, 'Send');
    assert.equal(held(send().querySelector('svg')), true, 'the icon inside Send');
    assert.equal(held(d.q('button[aria-label^="Attach"]')), true, 'attach');
    assert.equal(held(suggestion()), true, 'a suggestion');
    assert.equal(held(box), false, 'the box itself: the caret can still be placed');
    assert.equal(held(d.q('h1').parentElement), false, 'empty space: a tap there still leaves the box');
  });
});
