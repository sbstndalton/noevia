'use strict';
// #3505 PR 2: a role whose saved model is gone answers with another model (noevia-rs PR 757), and the chat says so.
//  - the stream's meta event carries `fallbacks: [{role, was, now, why: "model_gone"}]` (also inside `routingDecision.fallbacks`): the reply shows a plain translated note
//    beside its route, in the route "why" panel, and keeps it when the chat is saved and opened again;
//  - when every role is gone the chat answers 409 `{error, code: "auto_roles_stale", missing: [{role, model}]}`: the failed reply says so in a fixed translated
//    sentence naming the roles, and offers "Choose models" (Settings > Engine, where the Automatic roles are chosen) beside Retry;
//  - anything absent or shaped wrong shows nothing extra and never throws (an older server, an old saved chat). Model names here are synthetic and come only from the data.
// jsdom through Vite SSR with a fetch stub that streams server events (not a real browser: the pictures are checked in Chrome, see the PR).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const ROOT = path.join(__dirname, '..', '..');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const WAS = 'Synthetic-Chat-A';
const NOW = 'Synthetic-Chat-B';
const GONE_FAST = 'Synthetic-Gone-Fast';
const GONE_SMART = 'Synthetic-Gone-Smart';
const FB = { role: 'smart', was: WAS, now: NOW, why: 'model_gone' };
const SENTENCE = new RegExp(`The Smart role used ${NOW} because ${WAS} is no longer installed\\.`);
const OFFERED = [{ id: 'fast', label: 'x' }, { id: 'smart', label: 'y' }, { id: 'code', label: 'z' }];
const DECISION = { offered: OFFERED, scores: { fast: 0.1, smart: 0.8, code: 0.1 }, selectedRole: 'smart', effectiveRole: 'smart', backend: 'decision-service', model: null, calibrated: false, latencyMs: 40, status: 'accepted', fallbackReason: null };

const PROJECT = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [{ id: 'c1', title: 'Dinners', updatedAt: 1, createdAt: 1 }], createdAt: 1, updatedAt: 1 };
const sse = (...evs) => new Response(evs.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(''), { status: 200, headers: { 'content-type': 'text/event-stream' } });

function world({ events, chat, history = [] }) {
  return (rel, method) => {
    if (rel === '/api/workspace') return { projects: [PROJECT], freeChats: [] };
    if (rel === '/api/chats/c1/history' && method === 'GET') return { history, revision: 'r1' };
    if (rel === '/api/chats/c1/history' && method === 'POST') return { ok: true, revision: 'r2' };
    if (rel === '/api/chat') return chat ? chat() : sse(...events, { type: 'done', model: 'm' });
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    if (rel.includes('/context-window')) return json({ error: 'none' }, 404);
    if (rel.includes('/context')) return { project: null };
    return undefined;
  };
}

/** Mounts the chat with its own Shell so the calls to openSettings can be read. `send` types and sends a message. */
async function open(d, { send } = {}) {
  (await d.ssr('/src/v2/data/chat-draft.ts')).resetDraftClaim();
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  const { ChatSurface } = await d.ssr('/src/v2/surfaces/Chat.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { ShellContext } = await d.ssr('/src/v2/shell/shell-context.tsx');
  const opened = [];
  const shell = { isMobile: false, isTablet: false, inspectorOpen: false, setInspectorOpen() {}, openHistory() {}, openSettings: (c) => opened.push(c), layout: {}, setLayout() {} };
  await d.mount(d.React.createElement(ShellContext.Provider, { value: shell }, d.React.createElement(WorkspaceProvider, null, d.React.createElement(ChatSurface))));
  await d.settle(250);
  if (send) {
    await d.setValue(d.q('textarea[aria-label="Message"]'), send);
    await d.click(d.q('button[aria-label="Send"]'));
    await d.settle(300);
  }
  return opened;
}
const note = (d) => d.q('[data-testid="route-fallbacks"]');
const chooseButtons = (d) => d.qa('button').filter((b) => b.textContent.trim() === 'Choose models');

// ── the shapes (noevia-rs PR 757), read defensively ──────────────────────────────────────────────────────────────────

test('the fallbacks list is read defensively: well-formed items are kept, anything else is nothing, and nothing throws', async () => {
  const m = await server.ssrLoadModule('/src/shared/route-fallbacks.ts');
  assert.deepEqual(m.parseFallbacks([FB]), [FB]);
  assert.deepEqual(m.parseFallbacks([{ ...FB, why: undefined }]), [{ ...FB, why: '' }], 'a missing code is kept as "no code"');
  for (const bad of [undefined, null, 'x', 4, {}, true, [], [null], ['x'], [{}], [{ role: 'gpt', was: 'a', now: 'b' }], [{ role: 'smart', was: 'a' }], [{ role: 'smart', was: 1, now: 'b' }], [{ role: 'smart', was: 'a', now: '  ' }]]) {
    assert.deepEqual(m.parseFallbacks(bad), [], JSON.stringify(bad));
  }
  assert.equal(m.parseFallbacks([{ ...FB, why: 'x'.repeat(500) }])[0].why, '', 'a code that does not look like a code is dropped');
  assert.equal(m.parseFallbacks([{ ...FB, was: 'w'.repeat(900) }])[0].was.length, 200, 'a name stays short');
  assert.equal(m.parseFallbacks([FB, { ...FB, now: 'later' }]).length, 1, 'one item per role');
  // The meta event's own list wins; the decision's list is the fallback; a record that has neither gives nothing.
  assert.deepEqual(m.fallbacksFromMeta({ fallbacks: [FB], routingDecision: { fallbacks: [{ ...FB, now: 'other' }] } }), [FB]);
  assert.deepEqual(m.fallbacksFromMeta({ routingDecision: { fallbacks: [FB] } }), [FB]);
  assert.deepEqual(m.fallbacksFromMeta({ fallbacks: 'broken', routingDecision: null }), []);
  assert.deepEqual(m.fallbacksOfReply({ routeFallbacks: [FB] }), [FB]);
  assert.deepEqual(m.fallbacksOfReply({ routingDecision: { fallbacks: [FB] } }), [FB]);
  assert.deepEqual(m.fallbacksOfReply({}), []);
});

test('the 409 is recognised only with its code and status; `missing` is read defensively', async () => {
  const m = await server.ssrLoadModule('/src/shared/route-fallbacks.ts');
  const e = (extra) => Object.assign(new Error('x'), extra);
  assert.deepEqual(m.staleRolesOf(e({ code: 'auto_roles_stale', status: 409, missing: [{ role: 'fast', model: GONE_FAST }, { role: 'smart', model: GONE_SMART }] })), { missing: [{ role: 'fast', model: GONE_FAST }, { role: 'smart', model: GONE_SMART }] });
  assert.deepEqual(m.staleRolesOf(e({ code: 'auto_roles_stale', status: 409 })), { missing: [] });
  assert.deepEqual(m.staleRolesOf(e({ code: 'auto_roles_stale', status: 409, missing: 'no' })), { missing: [] });
  assert.deepEqual(m.staleRolesOf(e({ code: 'auto_roles_stale', status: 409, missing: [null, { role: 'gpt', model: 'a' }, { role: 'fast' }, { role: 'fast', model: 'b' }] })), { missing: [{ role: 'fast', model: null }] });
  for (const other of [e({}), e({ code: 'something_else', status: 409 }), e({ code: 'auto_roles_stale', status: 500 }), e({ code: 'auto_roles_stale' }), null, undefined, 'x']) assert.equal(m.staleRolesOf(other), null);
});

test('the route facts carry one sentence per replaced role: the model_gone code has its own words, an unknown code a general one, absent fields none', async () => {
  const m = await server.ssrLoadModule('/src/v2/lib/route-why.ts');
  assert.deepEqual(m.routeFacts({ ...DECISION, fallbacks: [FB] }).fallbacks, [`The Smart role used ${NOW} because ${WAS} is no longer installed.`]);
  assert.deepEqual(m.routeFacts({ ...DECISION, fallbacks: [{ ...FB, why: 'something_new' }] }).fallbacks, [`The Smart role used ${NOW} instead of ${WAS}.`]);
  assert.deepEqual(m.routeFacts({ ...DECISION, fallbacks: [{ ...FB, why: '' }] }).fallbacks, [`The Smart role used ${NOW} instead of ${WAS}.`]);
  for (const none of [DECISION, { ...DECISION, fallbacks: null }, { ...DECISION, fallbacks: 'x' }, { ...DECISION, fallbacks: [{ nope: 1 }] }]) assert.deepEqual(m.routeFacts(none).fallbacks, []);
  assert.equal(m.routeFacts({ ...DECISION, fallbacks: [FB] }).summary.includes(WAS), false, 'the summary of the decision is untouched');
});

test('the 409 sentence is fixed translated words naming the roles (and models when sent); a list with nothing in it is still a sentence', async () => {
  const m = await server.ssrLoadModule('/src/v2/lib/route-fallback-note.ts');
  assert.equal(m.staleRolesSentence([{ role: 'fast', model: GONE_FAST }, { role: 'vision', model: null }]), `Auto can’t answer: Fast (${GONE_FAST}), Vision use models that are no longer installed.`);
  assert.equal(m.staleRolesSentence([]), 'Auto can’t answer: its saved models are no longer installed.');
});

// ── the note beside a reply ────────────────────────────────────────────────────────────────────────────────────────

test('the meta event\'s `fallbacks` (no routing decision at all) show a note and "Choose models", which opens Settings > Engine; the note is plain text, not a live region', async () => {
  const events = [{ type: 'meta', model: 'm', fallbacks: [FB] }, { type: 'delta', text: 'Hello.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ events }) }, async (d) => {
    const opened = await open(d, { send: 'hi' });
    assert.match(d.text(), /Hello\./);
    const n = note(d);
    assert.ok(n, 'the note is there');
    assert.match(n.textContent, SENTENCE);
    assert.equal(n.getAttribute('role'), 'group');
    assert.equal(n.getAttribute('aria-label'), 'Replaced models');
    for (const el of [n, ...n.querySelectorAll('*')]) {
      assert.ok(!el.hasAttribute('aria-live') && !['alert', 'status', 'log'].includes(el.getAttribute('role') || ''), `${el.tagName} is not a live region`);
    }
    const [button, ...more] = chooseButtons(d);
    assert.equal(more.length, 0);
    assert.equal(button.tagName, 'BUTTON', 'a real button: Tab reaches it and Enter or Space press it');
    assert.ok(!button.disabled && button.tabIndex >= 0 && button.getAttribute('aria-hidden') !== 'true');
    button.focus();
    assert.equal(d.w.document.activeElement, button, 'it takes focus');
    await d.click(button);
    assert.deepEqual(opened, ['Engine'], 'it opens Settings on the Engine category, where the Automatic roles are chosen');
    assert.equal(d.requests.filter((r) => r.url === '/api/chat').length, 1, 'opening Settings sends nothing');
  });
});

test('the same list inside routingDecision shows the note and the route "why" panel says it too', async () => {
  const events = [{ type: 'meta', model: 'm', routingDecision: { ...DECISION, fallbacks: [FB] } }, { type: 'delta', text: 'Hello.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ events }) }, async (d) => {
    await open(d, { send: 'hi' });
    assert.match(note(d).textContent, SENTENCE);
    const why = d.qa('button').find((b) => /^Why this model\?$/.test(b.textContent.trim()));
    assert.ok(why, 'the reply also has its "Why this model?" line');
    await d.click(why);
    assert.equal(d.qa('li').filter((li) => SENTENCE.test(li.textContent)).length, 1, 'the sentence is on screen once, under the reply, not again in the panel');
    assert.equal(d.qa('[aria-label="Replaced models"]').length, 1, 'only the note under the reply carries the Replaced models label');
  });
});

test('a "Why" panel shown without the note under its reply still says the replaced role; with the note shown below it leaves the sentence out', async () => {
  const decision = { ...DECISION, fallbacks: [FB] };
  for (const [props, want, why] of [[{}, 1, 'no note below: the panel keeps the sentence'], [{ noteShownBelow: true }, 0, 'note shown below: the panel leaves it out']]) {
    await withDom(server, { hash: '#/chat/c1', handler: world({ events: [] }) }, async (d) => {
      const { RouteWhy } = await d.ssr('/src/v2/components/RouteWhy.tsx');
      await d.mount(d.React.createElement(RouteWhy, { decision, ...props }));
      await d.click(d.qa('button').find((b) => /^Why this model\?$/.test(b.textContent.trim())));
      assert.ok(d.qa('p').some((p) => /scored|chose|picked|Smart/i.test(p.textContent)), 'the panel is open');
      assert.equal(d.qa('li').filter((li) => SENTENCE.test(li.textContent)).length, want, why);
    });
  }
});

test('the note is saved with the reply and shows again when the chat is opened later (a turn with no decision keeps it too)', async () => {
  const events = [{ type: 'meta', model: 'm', fallbacks: [FB] }, { type: 'delta', text: 'Hello.' }];
  let saved;
  await withDom(server, { hash: '#/chat/c1', handler: world({ events }) }, async (d) => {
    await open(d, { send: 'hi' });
    const posts = d.requests.filter((r) => r.url === '/api/chats/c1/history' && r.method === 'POST');
    assert.ok(posts.length, 'the chat was saved');
    saved = posts.at(-1).body.history;
  });
  const reply = saved.find((h) => h.role === 'assistant');
  assert.deepEqual(reply.routeFallbacks, [FB], 'the saved reply keeps what fell back');
  await withDom(server, { hash: '#/chat/c1', handler: world({ history: saved }) }, async (d) => {
    await open(d);
    assert.match(note(d).textContent, SENTENCE, 'a replay of the saved chat shows it');
    assert.equal(chooseButtons(d).length, 1);
  });
});

test('a saved reply whose routingDecision holds the list (and nothing else saved) shows the note', async () => {
  const history = [{ role: 'user', content: 'q' }, { role: 'assistant', content: 'The answer.', model: 'm', routingDecision: { ...DECISION, fallbacks: [FB] } }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ history }) }, async (d) => {
    await open(d);
    assert.match(note(d).textContent, SENTENCE);
  });
});

test('an unknown `why` code gets the general sentence, never the code itself', async () => {
  const history = [{ role: 'user', content: 'q' }, { role: 'assistant', content: 'The answer.', model: 'm', routeFallbacks: [{ ...FB, why: 'brand_new_reason' }] }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ history }) }, async (d) => {
    await open(d);
    assert.match(note(d).textContent, new RegExp(`The Smart role used ${NOW} instead of ${WAS}\\.`));
    assert.ok(!d.text().includes('brand_new_reason'));
  });
});

test('absent or wrongly shaped fallbacks show no note and never an error: a stream without them, and saved records that are damaged', async () => {
  const events = [{ type: 'meta', model: 'm', routingDecision: DECISION }, { type: 'delta', text: 'Plain reply.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ events }) }, async (d) => {
    await open(d, { send: 'hi' });
    assert.match(d.text(), /Plain reply\./);
    assert.equal(note(d), null);
    assert.equal(chooseButtons(d).length, 0);
    assert.equal(d.qa('[role="alert"]').length, 0);
  });
  for (const broken of ['broken', 7, { role: 'smart' }, [{ role: 'smart' }], [null, 4, 'x'], [{ role: 'gpt', was: 'a', now: 'b', why: 'model_gone' }]]) {
    const history = [{ role: 'user', content: 'q' }, { role: 'assistant', content: 'Saved answer.', model: 'm', routeFallbacks: broken, routingDecision: { ...DECISION, fallbacks: broken } }];
    await withDom(server, { hash: '#/chat/c1', handler: world({ history }) }, async (d) => {
      await open(d);
      assert.match(d.text(), /Saved answer\./, JSON.stringify(broken));
      assert.equal(note(d), null, JSON.stringify(broken));
      assert.equal(d.qa('[role="alert"]').length, 0, JSON.stringify(broken));
    });
  }
  const bare = [{ type: 'meta', model: 'm', fallbacks: 'broken' }, { type: 'delta', text: 'No note.' }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ events: bare }) }, async (d) => {
    await open(d, { send: 'hi' });
    assert.match(d.text(), /No note\./);
    assert.equal(note(d), null);
  });
});

test('the model names come from the data: other names read through, and no model name is written in the new sources', async () => {
  const other = { role: 'fast', was: 'Synthetic-Old-X', now: 'Synthetic-Live-Y', why: 'model_gone' };
  const history = [{ role: 'user', content: 'q' }, { role: 'assistant', content: 'The answer.', model: 'm', routeFallbacks: [other, FB] }];
  await withDom(server, { hash: '#/chat/c1', handler: world({ history }) }, async (d) => {
    await open(d);
    assert.match(note(d).textContent, /The Fast role used Synthetic-Live-Y because Synthetic-Old-X is no longer installed\./);
    assert.match(note(d).textContent, SENTENCE);
  });
  const model = /gemma|qwen|llama|mistral|phi-?\d|deepseek|gpt-?\d|claude|\bq\d_k|\.gguf|nomic/i;
  for (const f of ['src/shared/route-fallbacks.ts', 'src/v2/lib/route-fallback-note.ts', 'src/v2/components/RouteFallbackNote.tsx']) {
    assert.doesNotMatch(fs.readFileSync(path.join(ROOT, f), 'utf8'), model, f);
  }
  const newKeys = fs.readFileSync(path.join(ROOT, 'src/v2/i18n/chat/en-GB.ts'), 'utf8').split('\n').filter((l) => /"chat\.(route\.fallback|failure\.rolesStale)/.test(l)).join('\n');
  assert.ok(newKeys.length > 100);
  assert.doesNotMatch(newKeys, model);
});

// ── the chat's 409 ─────────────────────────────────────────────────────────────────────────────────────────────────────

const STALE_TEXT = 'Auto routing uses models that are no longer installed: Fast (Synthetic-Gone-Fast), Smart (Synthetic-Gone-Smart). Choose new ones in Settings → Models & routing.';
const stale409 = (extra = {}) => () => json({ error: STALE_TEXT, ...extra }, 409);
const CODED = { code: 'auto_roles_stale', missing: [{ role: 'fast', model: GONE_FAST }, { role: 'smart', model: GONE_SMART }] };

test('the 409 with its code is a fixed translated sentence naming the roles and models, with "Choose models" beside Retry; the server\'s English never shows', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world({ chat: stale409(CODED) }) }, async (d) => {
    const opened = await open(d, { send: 'hi' });
    const alert = d.q('[role="alert"]');
    assert.ok(alert, 'the failure is where failed replies are');
    assert.equal(alert.textContent.replace(/\s+/g, ' ').trim().replace(/\s*Choose models\s*Retry$/, ''), `Auto can’t answer: Fast (${GONE_FAST}), Smart (${GONE_SMART}) use models that are no longer installed.`);
    assert.ok(!d.text().includes('Settings → Models & routing'), 'the server text is not shown');
    const labels = [...alert.querySelectorAll('button')].map((b) => b.textContent.trim());
    assert.deepEqual(labels, ['Choose models', 'Retry']);
    const [button] = chooseButtons(d);
    assert.equal(button.tagName, 'BUTTON');
    assert.ok(!button.disabled && button.tabIndex >= 0);
    button.focus();
    assert.equal(d.w.document.activeElement, button);
    await d.click(button);
    assert.deepEqual(opened, ['Engine'], 'it opens Settings on the Engine category');
    assert.equal(d.requests.filter((r) => r.url === '/api/chat').length, 1, 'opening Settings does not send again');
  });
});

test('Retry stays on the failed reply, and the sentence with its button is saved so a reload shows them again', async () => {
  let saved;
  let tries = 0;
  const handler = world({ chat: () => { tries += 1; return tries === 1 ? stale409(CODED)() : sse({ type: 'meta', model: 'm' }, { type: 'delta', text: 'Back.' }, { type: 'done', model: 'm' }); } });
  await withDom(server, { hash: '#/chat/c1', handler }, async (d) => {
    await open(d, { send: 'hi' });
    const posts = d.requests.filter((r) => r.url === '/api/chats/c1/history' && r.method === 'POST');
    saved = posts.at(-1)?.body.history;
    const retry = d.qa('button').find((b) => b.textContent.trim() === 'Retry');
    assert.ok(retry, 'Retry is offered');
    await d.click(retry);
    await d.settle(300);
    assert.match(d.text(), /Back\./, 'Retry sends the turn again');
    assert.equal(d.q('[role="alert"]'), null, 'the failure is gone once it works');
  });
  const failed = saved?.find((h) => h.role === 'assistant');
  assert.ok(failed, 'the failed reply is saved');
  assert.equal(failed.failureAction, 'auto-roles');
  assert.match(failed.failure, /^Auto can’t answer: Fast \(Synthetic-Gone-Fast\)/);
  await withDom(server, { hash: '#/chat/c1', handler: world({ history: saved }) }, async (d) => {
    await open(d);
    assert.match(d.q('[role="alert"]').textContent, /Auto can’t answer/);
    assert.equal(chooseButtons(d).length, 1, 'the button is back on the reloaded failure');
  });
});

test('the 409 with its code but no list of roles still says it plainly, with the button', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world({ chat: stale409({ code: 'auto_roles_stale' }) }) }, async (d) => {
    await open(d, { send: 'hi' });
    assert.match(d.q('[role="alert"]').textContent, /^Auto can’t answer: its saved models are no longer installed\./);
    assert.equal(chooseButtons(d).length, 1);
  });
});

test('the 409 without the code (an older server) keeps the generic failure text and has no button', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world({ chat: stale409() }) }, async (d) => {
    await open(d, { send: 'hi' });
    const alert = d.q('[role="alert"]');
    assert.ok(alert);
    assert.ok(alert.textContent.includes(STALE_TEXT), 'the server text, as before');
    assert.equal(chooseButtons(d).length, 0);
    assert.deepEqual([...alert.querySelectorAll('button')].map((b) => b.textContent.trim()), ['Retry']);
  });
});

test('a different coded 409 and the same code with another status are not this refusal', async () => {
  await withDom(server, { hash: '#/chat/c1', handler: world({ chat: () => json({ error: 'Chat is busy.', code: 'other_conflict' }, 409) }) }, async (d) => {
    await open(d, { send: 'hi' });
    assert.ok(d.q('[role="alert"]').textContent.includes('Chat is busy.'));
    assert.equal(chooseButtons(d).length, 0);
  });
  await withDom(server, { hash: '#/chat/c1', handler: world({ chat: () => json({ error: 'Server trouble.', ...CODED }, 500) }) }, async (d) => {
    await open(d, { send: 'hi' });
    assert.ok(d.q('[role="alert"]').textContent.includes('Server trouble.'));
    assert.equal(chooseButtons(d).length, 0);
  });
});

// ── the strings ───────────────────────────────────────────────────────────────────────────────────────────────────────

test('every new string is in all ten locale files with the same placeholders', () => {
  const keys = ['chat.route.fallback.label', 'chat.route.fallback.modelGone', 'chat.route.fallback.general', 'chat.route.fallback.choose', 'chat.failure.rolesStale', 'chat.failure.rolesStaleUnnamed'];
  const dir = path.join(ROOT, 'src/v2/i18n/chat');
  const en = fs.readFileSync(path.join(dir, 'en-GB.ts'), 'utf8');
  const line = (src, k) => new RegExp(`^\\s*"${k.replace(/\./g, '\\.')}": "(.*)",$`, 'm').exec(src)?.[1];
  const ph = (s) => [...new Set(s.match(/\{[A-Za-z0-9_]+\}/g) || [])].sort().join(',');
  for (const loc of ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const src = fs.readFileSync(path.join(dir, `${loc}.ts`), 'utf8');
    for (const k of keys) {
      const text = line(src, k);
      assert.ok(text && text.trim(), `${loc} has ${k}`);
      assert.equal(ph(text), ph(line(en, k)), `${loc} ${k} keeps the placeholders`);
    }
  }
});
