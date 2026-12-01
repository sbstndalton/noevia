'use strict';
// Settings > Models & routing > Automatic roles (#3505). jsdom through Vite SSR with stub routes for GET/PUT /api/auto-roles and the
// installed-model list. The stub PUT checks like the server (noevia-rs auto_roles_routes.rs `prepared`): Fast and Smart are required, and ONE model
// this engine does not list refuses the WHOLE save with 400 (a model another machine serves is not in its list; a model whose last load failed is).
// Model names are synthetic. jsdom has no layout: the pictures are checked in a real browser (see the PR).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const ROOT = path.join(__dirname, '..', '..');
let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const A = 'Synthetic-Chat-A';
const B = 'Synthetic-Chat-B';
const V = 'Synthetic-Vision-C';
const row = (name, extra = {}) => ({ name, sizeGB: 8, loaded: false, labels: [], maxContext: 32768, suggested: false, ...extra });
const FLAKY = 'Synthetic-Flaky-7B';
const MODELS = [
  row(A, { loaded: true }), row(B), row(V, { labels: ['vision'] }),
  row('Synthetic-Embed', { labels: ['embedding'], sidecarProtected: true }),
  row('Synthetic-Gone-3B', { missingFile: true, failed: true, sizeGB: null }),
];
const FLAKY_ROW = row(FLAKY, { failed: true });
const SYSTEM_ROW = row('Synthetic-System-1B', { system: true });
const FIVE = ['fast', 'smart', 'code', 'creative', 'vision'];

/** A stub of the two routes, with the server's save rules. `fail` makes the PUT answer with the server's own English sentence. `models` is the installed list;
 *  `machineModels` the models other machines serve (they are NOT in this engine's list). `st.moveToMachine(model, machine, roles)` takes a model off this engine and
 *  gives it to a machine, as another change would while the page is open. `st.removed` holds models gone from this engine. */
function stub({ roles, machineModels = [], fail = false, failText, status = 400, models = MODELS }) {
  const st = { roles: { ...roles }, puts: [], machineModels: [...machineModels], removed: new Set(), gets: 0 };
  st.moveToMachine = (model, machine, forRoles) => { st.removed.add(model); st.machineModels.push({ model, machine: { id: 'm1', name: machine }, roles: forRoles }); };
  const installed = () => models.filter((m) => !st.removed.has(m.name));
  // The names this engine lists: a missing file drops a model, a failed load does not. The system and embedding models ARE listed, but the
  // server refuses them for every role with 400 "needs a chat model" (a second check, after the unknown-model one).
  const served = () => installed().filter((m) => !m.missingFile).map((m) => m.name);
  // The server's rule exactly (noevia-rs model_kind.rs `is_chat_generation_model`, as `prepared` calls it): NOT a chat model only when it is the system
  // model, its name has the embed/rerank pattern, or a label is one of the embedding/reranking words. sidecarProtected, servedElsewhere and missingFile
  // do not decide it.
  const isChat = (name) => { const m = installed().find((x) => x.name === name); return !!m && !m.system && !/embed|rerank/i.test(m.name) && !m.labels.some((l) => /^(embedding|embeddings|rerank|reranking|reranker)$/i.test(l)); };
  const handler = (rel, method, body) => {
    if (rel === '/api/models/installed') return installed();
    if (rel === '/api/auto-roles' && method === 'GET') {
      st.gets += 1;
      const machineRoles = st.machineModels.flatMap((m) => m.roles);
      const missing = FIVE.filter((r) => st.roles[r] && !machineRoles.includes(r) && !served().includes(st.roles[r])).map((r) => ({ role: r, model: st.roles[r] }));
      return { configured: true, roles: st.roles, missing, machineModels: st.machineModels, somethingNew: { ignored: true } };
    }
    if (rel === '/api/auto-roles' && method === 'PUT') {
      st.puts.push(body);
      if (fail) return json({ error: failText ?? 'unknown model(s): Secret-Server-Text' }, status);
      if (!body.fast || !body.smart) return json({ error: 'both fast and smart model names are required' }, 400);
      const names = FIVE.map((r) => body[r]).filter(Boolean);
      const unknown = names.filter((n) => !served().includes(n));
      if (unknown.length) return json({ error: `unknown model(s): ${unknown.join(', ')}` }, 400);
      for (const r of FIVE) if (body[r] && !isChat(body[r])) return json({ error: `The ${r} role needs a chat model; ${body[r]} is an embedding, reranking or routing model.` }, 400);
      st.roles = Object.fromEntries(FIVE.filter((r) => body[r]).map((r) => [r, body[r]]));
      return { configured: true, roles: st.roles };
    }
    return undefined;
  };
  return { st, handler };
}

async function open(h, options = {}) {
  const { invalidateModelReads } = await h.ssr('/src/shared/model-reads.ts');
  invalidateModelReads();
  const { AutoRolesEditor } = await h.ssr('/src/v2/shell/AutoRolesEditor.tsx');
  await h.mount(h.React.createElement(AutoRolesEditor));
  await h.settle();
}

const select = (h, role) => h.q(`[data-role="${role}"] select`);
const values = (h) => Object.fromEntries(FIVE.map((r) => [r, select(h, r).value]));
const optionTexts = (el) => [...el.options].map((o) => o.textContent);
const optionValues = (el) => [...el.options].map((o) => o.value);
const pick = (h, el, value) => h.act(async () => { el.value = value; el.dispatchEvent(new h.w.Event('change', { bubbles: true })); });
const button = (h, text) => h.byText('button', text);
const useBtn = (h, model, role) => h.q(`button[aria-label="Use ${model} for ${role}"]`);
const byId = (h, id) => h.w.document.getElementById(id);

test('it shows five pickers in order, one per role, with the saved model in each', async () => {
  const { handler } = stub({ roles: { fast: A, smart: B, code: B, creative: A, vision: V } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.deepEqual(h.qa('[data-role]').map((n) => n.getAttribute('data-role')), FIVE);
    assert.deepEqual(h.qa('[data-role] label').map((n) => n.textContent), ['Fast', 'Smart', 'Code', 'Creative', 'Vision']);
    assert.deepEqual(values(h), { fast: A, smart: B, code: B, creative: A, vision: V });
    for (const r of FIVE) assert.equal(h.q(`label[for="${select(h, r).id}"]`)?.closest('[data-role]'), h.q(`[data-role="${r}"]`), `${r} has a real label`);
    assert.equal(h.qa('[data-role] [role="alert"]').length, 0, 'nothing is wrong, so no warning');
    assert.ok(button(h, 'Save roles').disabled, 'nothing changed yet');
    assert.ok(button(h, 'Reset').disabled);
  });
});

test('only installed models that can chat are offered; Fast and Smart cannot be left empty; the unset choices read as the owner worded them', async () => {
  const { handler } = stub({ roles: { fast: A, smart: B } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    for (const r of ['fast', 'smart']) assert.deepEqual(optionTexts(select(h, r)), [A, B, V], `${r}: no empty choice, no embedding, no missing file`);
    assert.deepEqual(optionTexts(select(h, 'code')), ['Uses the Smart model', A, B, V]);
    assert.deepEqual(optionTexts(select(h, 'creative')), ['Never picked by itself', A, B, V]);
    assert.deepEqual(optionTexts(select(h, 'vision')), ['The chat model looks at images itself', V, A, B], 'Vision lists vision models first');
    assert.deepEqual(optionValues(select(h, 'code')), ['', A, B, V], 'unset saves as the empty name');
    for (const r of FIVE) assert.ok(!optionTexts(select(h, r)).some((x) => /Embed|Gone/.test(x)), `${r}: no embedding or missing model`);
  });
});

test('a role whose model is gone shows a readable warning in its row, and "Use <model>" picks an installed one', async () => {
  const { handler } = stub({ roles: { fast: A, smart: B, code: 'Synthetic-Retired-Code' } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    const rowEl = h.q('[data-role="code"]');
    assert.match(rowEl.textContent, /Model gone\./, 'a word, not only a colour');
    assert.match(rowEl.textContent, /Code uses Synthetic-Retired-Code, which is not installed any more\./);
    assert.match(rowEl.textContent, /Saving now sets it to “Uses the Smart model”\./, 'an optional role says what saving does');
    assert.ok(rowEl.querySelector('svg[aria-hidden="true"]'), 'with an icon');
    assert.deepEqual(optionTexts(select(h, 'code')).slice(0, 2), ['Uses the Smart model', 'Synthetic-Retired-Code (not installed)']);
    assert.ok(select(h, 'code').getAttribute('aria-describedby').split(' ').some((id) => byId(h, id)?.textContent.includes('not installed any more')), 'the warning is the select’s description');
    assert.equal(select(h, 'code').getAttribute('aria-invalid'), 'true');
    for (const r of ['fast', 'smart', 'creative', 'vision']) assert.equal(h.q(`[data-role="${r}"] svg[aria-hidden="true"]`), null, `${r} is fine, no warning`);
    const use = button(h, `Use ${B}`);
    assert.ok(use, 'the suggestion is an installed model (the nearest role that still works)');
    assert.equal(use.getAttribute('aria-label'), `Use ${B} for Code`);
    await h.click(use);
    assert.equal(select(h, 'code').value, B);
    assert.equal(h.q('[data-role="code"]').textContent.includes('Model gone.'), false, 'the warning goes once it is replaced');
    assert.equal(h.w.document.activeElement, select(h, 'code'), 'focus goes back to the picker');
    assert.equal(h.requests.filter((r) => r.method === 'PUT').length, 0, 'nothing is saved until Save');
  });
});

test('MIXED: two roles gone and one fine: one Save sends ONE PUT that replaces the required one, clears the optional one, and leaves the fine role alone', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: 'Synthetic-Retired-Smart', code: 'Synthetic-Retired-Code', creative: B } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.ok(button(h, 'Save roles').disabled, 'Smart is gone and required: blocked');
    assert.match(h.text(), /Choose a model for these roles before saving: Smart\./);
    await h.click(useBtn(h, B, 'Smart')); // Smart borrows from the nearest role that still works: Code is gone, so Creative (Synthetic-Chat-B)
    const smartPick = select(h, 'smart').value;
    assert.equal(smartPick, B);
    assert.ok([A, B, V].includes(smartPick), 'an installed model');
    assert.ok(!button(h, 'Save roles').disabled, 'every required role has a model');
    assert.equal(h.qa('[data-role="code"] svg[aria-hidden="true"]').length, 1, 'Code is still gone: it is cleared by Save, not left to fail the save');
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1, 'one PUT, not one per role');
    assert.deepEqual(st.puts[0], { fast: A, smart: smartPick, code: '', creative: B, vision: '' });
    assert.match(h.text(), /Roles saved\./);
    assert.deepEqual(st.roles, { fast: A, smart: smartPick, creative: B }, 'the server accepted the whole body');
    assert.equal(h.qa('[data-role] svg[aria-hidden="true"]').length, 0, 'no warning left');
    assert.deepEqual(values(h), { fast: A, smart: smartPick, code: '', creative: B, vision: '' });
    assert.ok(button(h, 'Save roles').disabled, 'saved: nothing left to save');
  });
});

test('MIXED: two optional roles gone with Fast and Smart fine: one Save clears both at once (otherwise the server refuses the whole save)', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B, code: 'Synthetic-Retired-Code', vision: 'Synthetic-Retired-Vision' } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.ok(!button(h, 'Save roles').disabled, 'optional roles never block the save');
    assert.equal(h.qa('[data-role] svg[aria-hidden="true"]').length, 2);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1);
    assert.deepEqual(st.puts[0], { fast: A, smart: B, code: '', creative: '', vision: '' });
    assert.match(h.text(), /Roles saved\./);
  });
});

test('END TO END: every case in ONE Save: a gone Fast replaced, a machine-served Code cleared, a failed-load Smart kept, a not-chat Creative cleared, a fine Vision kept', async () => {
  const { st, handler } = stub({
    roles: { fast: 'Synthetic-Retired-Fast', smart: FLAKY, code: REMOTE, creative: SYSTEM_ROW.name, vision: V },
    machineModels: [{ model: REMOTE, machine: { id: 'm1', name: 'Garage box' }, roles: ['code'] }],
    models: [...MODELS, FLAKY_ROW, SYSTEM_ROW],
  });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    // What the person sees before pressing anything: one row per case, in words.
    assert.match(h.q('[data-role="fast"]').textContent, /Model gone\./);
    assert.match(h.q('[data-role="code"]').textContent, /Another machine\..*Garage box/);
    assert.match(h.q('[data-role="creative"]').textContent, /Not a chat model\./);
    assert.match(h.q('[data-role="smart"]').textContent, /failed to load last time\. It is still installed, so you can keep it\./);
    assert.equal(h.qa('[data-role="smart"] svg[aria-hidden="true"]').length, 0, 'the failed-load model is not called a problem');
    assert.equal(h.qa('[data-role="vision"] svg[aria-hidden="true"]').length, 0, 'a fine role has no warning');
    assert.ok(button(h, 'Save roles').disabled, 'Fast is gone and required: blocked');
    assert.match(h.text(), /Choose a model for these roles before saving: Fast\./);
    const use = h.q('button[aria-label$=" for Fast"]');
    assert.ok(use, 'a replacement is offered for Fast');
    const replacement = use.getAttribute('aria-label').replace(/^Use /, '').replace(/ for Fast$/, '');
    assert.ok([A, B, V].includes(replacement), 'an installed chat model, never the failed-load, system or machine-served model');
    await h.click(use);
    assert.ok(!button(h, 'Save roles').disabled);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    // ONE PUT, with all five keys: the replacement for Fast, the failed-load Smart as it was, '' for Code and Creative, Vision as it was.
    assert.equal(st.puts.length, 1, 'one save, not a refusal and a retry');
    assert.deepEqual(st.puts[0], { fast: replacement, smart: FLAKY, code: '', creative: '', vision: V });
    assert.deepEqual(st.roles, { fast: replacement, smart: FLAKY, vision: V }, 'the server accepted it');
    assert.match(h.text(), /Roles saved\./);
    assert.equal(h.qa('[data-role] svg[aria-hidden="true"]').length, 0, 'nothing is flagged after the save');
    assert.deepEqual(values(h), { fast: replacement, smart: FLAKY, code: '', creative: '', vision: V });
  });
});

test('Fast and Smart that are gone cannot be cleared: no empty choice, Save is blocked with a plain message, and nothing is sent', async () => {
  const { st, handler } = stub({ roles: { fast: 'Synthetic-Retired-Fast', smart: 'Synthetic-Retired-Smart' } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    for (const r of ['fast', 'smart']) {
      assert.ok(!optionValues(select(h, r)).includes(''), `${r}: there is no way to clear it`);
      assert.match(h.q(`[data-role="${r}"]`).textContent, /Choose another model to save\./);
    }
    assert.match(h.text(), /Choose a model for these roles before saving: Fast, Smart\./);
    const save = button(h, 'Save roles');
    assert.ok(save.disabled);
    assert.ok(save.getAttribute('aria-describedby') && byId(h, save.getAttribute('aria-describedby')), 'the reason describes the button');
    await h.click(save);
    assert.equal(st.puts.length, 0);
    await h.click(useBtn(h, A, 'Fast')); // no other role still works, so the first loaded chat model
    assert.ok(save.disabled, 'Smart is still gone');
    await h.click(useBtn(h, A, 'Smart'));
    assert.ok(!save.disabled);
  });
});

test('a failed save shows a fixed plain sentence (never the server’s own text) and keeps the edits', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B }, fail: true });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'fast'), V);
    await pick(h, select(h, 'code'), A);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1);
    const alert = h.q('[role="alert"]');
    assert.equal(alert.textContent, 'These choices were not accepted, so nothing was saved. Check these roles and try again: Fast, Smart, Code.', 'it names the roles that were sent, not “each role”');
    assert.ok(!/unknown model|Secret-Server-Text/.test(h.text()), 'no raw server text');
    assert.equal(select(h, 'fast').value, V, 'the edits are kept');
    assert.equal(select(h, 'code').value, A);
    assert.ok(!button(h, 'Save roles').disabled, 'and can be saved again');
  });
  for (const [status, code, expect] of [[403, undefined, 'You can’t change these roles.'], [409, 'auto_roles_stale', 'A model changed while you were editing. Check each role and save again.'], [500, undefined, 'The roles were not saved. Check your connection and try again.']]) {
    const handler2 = (rel, method) => (rel === '/api/auto-roles' && method === 'PUT' ? json({ error: 'Server English that must not show', ...(code ? { code } : {}) }, status) : stub({ roles: { fast: A, smart: B } }).handler(rel, method));
    await withDom(server, { handler: handler2 }, async (h) => {
      await open(h);
      await pick(h, select(h, 'fast'), V);
      await h.click(button(h, 'Save roles'));
      await h.settle();
      assert.equal(h.q('[role="alert"]').textContent, expect, `${status} ${code || ''}`);
      assert.ok(!h.text().includes('Server English'));
    });
  }
});

test('a member edits their own roles with the same editor', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B } });
  await withDom(server, { role: 'member', handler }, async (h) => {
    await open(h);
    assert.match(h.text(), /These are your own choices; they don't change anyone else's\./);
    for (const r of FIVE) assert.ok(!select(h, r).disabled, `${r} can be changed`);
    await pick(h, select(h, 'creative'), V);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: A, smart: B, code: '', creative: V, vision: '' }]);
    assert.match(h.text(), /Roles saved\./);
  });
});

test('Reset puts the saved values back and Save goes quiet again', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B, code: V } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'fast'), B);
    await pick(h, select(h, 'code'), '');
    assert.deepEqual(values(h), { fast: B, smart: B, code: '', creative: '', vision: '' });
    assert.ok(!button(h, 'Reset').disabled);
    await h.click(button(h, 'Reset'));
    assert.deepEqual(values(h), { fast: A, smart: B, code: V, creative: '', vision: '' });
    assert.ok(button(h, 'Reset').disabled && button(h, 'Save roles').disabled);
    assert.equal(st.puts.length, 0);
  });
});

const REMOTE = 'Synthetic-Remote-70B';
const machineWorld = (extra = {}) => stub({ roles: { fast: A, smart: REMOTE, ...extra.roles }, machineModels: [{ model: REMOTE, machine: { id: 'm1', name: 'Synthetic machine' }, roles: ['smart', ...(extra.machineRoles || [])] }] });

test('R1: the stub refuses a role another machine serves with 400, like the server (its model is not in this engine’s list)', async () => {
  const { st, handler } = machineWorld();
  const res = await handler('/api/auto-roles', 'PUT', { fast: A, smart: REMOTE });
  assert.equal(res.status, 400);
  assert.match((await res.json()).error, /unknown model\(s\): Synthetic-Remote-70B/);
  assert.equal(st.puts.length, 1);
  assert.equal((await handler('/api/auto-roles', 'PUT', { fast: A, smart: B })).status, undefined, 'a listed model is accepted');
});

test('R1: a required role another machine serves is named plainly, offers an installed model, and blocks Save until it is replaced; it is never sent as it is', async () => {
  const { st, handler } = machineWorld();
  await withDom(server, { handler }, async (h) => {
    await open(h);
    const rowEl = h.q('[data-role="smart"]');
    assert.ok(!select(h, 'smart').disabled, 'the person can replace it');
    assert.match(rowEl.textContent, /Another machine\./, 'a word, not only a colour');
    assert.match(rowEl.textContent, /Smart uses Synthetic-Remote-70B, which Synthetic machine serves\. Only models installed on this machine can be saved here\. Choose another model to save\./);
    assert.ok(!/not installed any more/.test(rowEl.textContent), 'it is not called gone');
    assert.deepEqual(optionTexts(select(h, 'smart')).slice(0, 1), ['Synthetic-Remote-70B (on Synthetic machine)']);
    assert.ok(rowEl.querySelector('svg[aria-hidden="true"]'));
    assert.equal(select(h, 'smart').getAttribute('aria-invalid'), 'true');
    assert.ok(button(h, 'Save roles').disabled);
    assert.match(h.text(), /Choose a model for these roles before saving: Smart\./);
    await h.click(button(h, 'Save roles'));
    assert.equal(st.puts.length, 0, 'nothing is sent that the server would refuse');
    await h.click(useBtn(h, A, 'Smart'));
    assert.equal(select(h, 'smart').value, A);
    assert.ok(!button(h, 'Save roles').disabled);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: A, smart: A, code: '', creative: '', vision: '' }]);
    assert.match(h.text(), /Roles saved\./);
  });
});

test('R1: an optional role another machine serves is sent empty (the server takes an empty name), and the row says so before Save', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B, code: REMOTE }, machineModels: [{ model: REMOTE, machine: { id: 'm1', name: 'Synthetic machine' }, roles: ['code'] }] });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.match(h.q('[data-role="code"]').textContent, /Saving now sets it to “Uses the Smart model”\./);
    assert.ok(!button(h, 'Save roles').disabled, 'an optional role never blocks the save');
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: A, smart: B, code: '', creative: '', vision: '' }]);
    assert.match(h.text(), /Roles saved\./);
  });
});

test('R1+R4: a model that moved to another machine while the page was open: Save is refused (400), both lists are read again, and the row names the role and offers an installed model', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.equal(h.qa('[data-role] svg[aria-hidden="true"]').length, 0, 'everything looks fine when the page opens');
    await pick(h, select(h, 'code'), V); // an unsaved pick that stays valid
    st.moveToMachine(B, 'Synthetic machine', ['smart']); // B leaves this engine and a machine serves it for Smart
    const getsBefore = { roles: h.requests.filter((r) => r.url === '/api/auto-roles' && r.method === 'GET').length, installed: h.requests.filter((r) => r.url === '/api/models/installed').length };
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1, 'the save was sent once and the server refused it with 400');
    const after = h.requests.slice(h.requests.findIndex((r) => r.method === 'PUT'));
    assert.ok(after.some((r) => r.url === '/api/auto-roles' && r.method === 'GET'), 'the roles are read again');
    assert.ok(after.some((r) => r.url === '/api/models/installed'), 'and so is the installed-model list');
    assert.ok(h.requests.filter((r) => r.url === '/api/auto-roles' && r.method === 'GET').length > getsBefore.roles);
    assert.ok(h.requests.filter((r) => r.url === '/api/models/installed').length > getsBefore.installed);
    const alert = h.q('[role="alert"]');
    assert.equal(alert.textContent, 'Nothing was saved. This machine can only save models installed on it, and another machine serves: Smart. Choose an installed model for each, then save again.');
    assert.match(h.q('[data-role="smart"]').textContent, /Smart uses Synthetic-Chat-B, which Synthetic machine serves\./);
    assert.equal(h.w.document.activeElement, select(h, 'smart'), 'the picker of that role has focus');
    assert.equal(select(h, 'code').value, V, 'the unsaved pick that is still valid is kept');
    assert.ok(button(h, 'Save roles').disabled, 'Smart is required: replace it first');
    const use = useBtn(h, V, 'Smart'); // the nearest role that still works is Code, which holds the vision model
    assert.ok(use, 'an installed model is offered');
    await h.click(use);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts[1], { fast: A, smart: V, code: V, creative: '', vision: '' });
    assert.match(h.text(), /Roles saved\./);
  });
});

test('R4: a model removed while the page was open: the refused save re-reads both lists, the pick that vanished is named, and the others stay', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'code'), V);
    await pick(h, select(h, 'fast'), B);
    st.removed.add(V);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1);
    assert.equal(h.q('[role="alert"]').textContent, 'Nothing was saved. A model was removed in the meantime: Code. The page now shows what is installed. Choose another model and save again.');
    assert.deepEqual(optionTexts(select(h, 'code')), ['Uses the Smart model', A, B], 'the list is fresh: the removed model is not offered');
    assert.equal(select(h, 'code').value, '', 'the vanished pick is dropped');
    assert.equal(select(h, 'fast').value, B, 'a pick that is still valid stays');
    assert.equal(h.w.document.activeElement, select(h, 'code'));
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts[1], { fast: B, smart: B, code: '', creative: '', vision: '' });
    assert.match(h.text(), /Roles saved\./);
  });
});

test('item 1: the refusal names the roles that were SENT, not the draft: Fast was the cause, Code (a machine-served role cleared to empty) is not blamed', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B, code: REMOTE }, machineModels: [{ model: REMOTE, machine: { id: 'm1', name: 'Garage box' }, roles: ['code'] }] });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.match(h.q('[data-role="code"]').textContent, /Garage box/, 'Code is warned about and will be sent empty');
    st.removed.add(A); // Fast's model goes while the page is open
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: A, smart: B, code: '', creative: '', vision: '' }], 'Code was sent empty, Fast was the cause');
    const alert = h.q('[role="alert"]').textContent;
    assert.equal(alert, 'Nothing was saved. A model was removed in the meantime: Fast. The page now shows what is installed. Choose another model and save again.');
    assert.ok(!/Code/.test(alert), 'the draft’s machine-served Code did not cause it');
    assert.equal(h.w.document.activeElement, select(h, 'fast'), 'focus goes to the role that caused it');
  });
});

test('item 1: when a sent role is gone AND another is served by another machine, the refusal names both lists', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B, code: V } });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'vision'), V); // an edit, so Save is on; it is fine and not the cause
    st.moveToMachine(A, 'Garage box', ['fast']); // Fast's model moves to another machine
    st.removed.add(B); // Smart's model is removed
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1);
    assert.equal(h.q('[role="alert"]').textContent, 'Nothing was saved. Another machine serves: Fast. Removed in the meantime: Smart. Choose an installed model for each, then save again.');
    assert.equal(h.w.document.activeElement, select(h, 'fast'), 'focus goes to the first required role at fault');
  });
});

test('R4: only a refusal (400, 409, 422) re-reads the lists; a 403 or a broken connection does not', async () => {
  for (const [status, reads] of [[400, true], [409, true], [422, true], [403, false], [500, false]]) {
    const base = stub({ roles: { fast: A, smart: B } });
    const handler = (rel, method, body) => (rel === '/api/auto-roles' && method === 'PUT' ? json({ error: 'x' }, status) : base.handler(rel, method, body));
    await withDom(server, { handler }, async (h) => {
      await open(h);
      await pick(h, select(h, 'fast'), V);
      const n = h.requests.filter((r) => r.method === 'GET').length;
      await h.click(button(h, 'Save roles'));
      await h.settle();
      const more = h.requests.filter((r) => r.method === 'GET').length - n;
      assert.equal(more > 0, reads, `${status}: ${more} reads after the save`);
      assert.equal(select(h, 'fast').value, V, `${status}: the pick stays`);
    });
  }
});

test('R2: a model whose last load failed is offered in every picker (marked in words), is not called gone, and saves', async () => {
  const { st, handler } = stub({ roles: { fast: A, smart: B }, models: [...MODELS, FLAKY_ROW, SYSTEM_ROW] });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    for (const r of FIVE) assert.ok(optionTexts(select(h, r)).includes('Synthetic-Flaky-7B (failed to load last time)'), `${r} offers it`);
    for (const r of FIVE) assert.ok(!optionTexts(select(h, r)).some((x) => /System/.test(x)), `${r}: the system model (by its flag) is not offered`);
    await pick(h, select(h, 'fast'), FLAKY);
    assert.equal(h.qa('[data-role] svg[aria-hidden="true"]').length, 0, 'no warning');
    assert.ok(!/not installed any more|Model gone/.test(h.text()));
    assert.match(h.q('[data-role="fast"]').textContent, /Synthetic-Flaky-7B failed to load last time\. It is still installed, so you can keep it\./);
    assert.ok(select(h, 'fast').getAttribute('aria-describedby').split(' ').some((id) => byId(h, id)?.textContent.includes('failed to load last time')));
    assert.ok(!button(h, 'Save roles').disabled);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: FLAKY, smart: B, code: '', creative: '', vision: '' }]);
    assert.match(h.text(), /Roles saved\./);
  });
  // A role that already holds it opens fine: not gone, Save is not blocked.
  const again = stub({ roles: { fast: FLAKY, smart: B, code: 'Synthetic-Gone-3B' }, models: [...MODELS, FLAKY_ROW] });
  await withDom(server, { handler: again.handler }, async (h) => {
    await open(h);
    assert.equal(select(h, 'fast').value, FLAKY);
    assert.equal(h.qa('[data-role="fast"] svg[aria-hidden="true"]').length, 0);
    assert.equal(h.qa('[data-role="code"] svg[aria-hidden="true"]').length, 1, 'a model whose FILE is missing is still gone');
    assert.ok(!button(h, 'Save roles').disabled);
    assert.equal(button(h, `Use ${B}`)?.getAttribute('aria-label'), `Use ${B} for Code`, 'the suggestion is a model that works, never the failed one');
  });
});

test('R2: gone means the server says the file is missing or the installed list no longer has it; a failed load, a system model or a model served elsewhere is not gone', async () => {
  const lib = await server.ssrLoadModule('/src/v2/lib/auto-roles.ts');
  const reply = (extra = {}) => ({ configured: true, roles: lib.emptyDraft(), missing: {}, machine: {}, ...extra });
  const rows = [row('ok-a'), row('flaky', { failed: true }), row('nofile', { failed: true, missingFile: true }), row('sys', { system: true }), row('elsewhere', { servedElsewhere: true })];
  assert.equal(lib.roleState('code', 'ok-a', reply(), rows), 'ok');
  assert.equal(lib.roleState('code', 'flaky', reply(), rows), 'ok', 'failed load');
  assert.equal(lib.roleState('code', 'sys', reply(), rows), 'notChat', 'system model: not gone, but the server refuses it for a role');
  assert.equal(lib.roleState('code', 'elsewhere', reply(), rows), 'ok', 'served elsewhere is about where it runs, not what kind of model it is: the server accepts it, so it is never notChat');
  assert.equal(lib.roleState('code', 'nofile', reply(), rows), 'gone', 'file missing');
  assert.equal(lib.roleState('code', 'unlisted', reply(), rows), 'gone', 'not in the installed list');
  assert.equal(lib.roleState('code', 'ok-a', reply({ missing: { code: 'ok-a' } }), rows), 'gone', 'the server says so');
  assert.equal(lib.roleState('code', 'unlisted', reply(), null), 'ok', 'the list could not be read: nothing is called gone');
  assert.equal(lib.roleState('code', 'x', reply({ machine: { code: { model: 'x', machine: 'm' } } }), rows), 'machine');
  assert.deepEqual(lib.roleChoices(rows).map((m) => m.name), ['ok-a', 'flaky'], 'pickers: no missing file, no system, no served-elsewhere; the failed load stays');
});

const SYSTEM_NAME = SYSTEM_ROW.name;
const LOOKALIKE = row('Synthetic-System-One-Lookalike', { loaded: true }); // a name that sounds like a system model, without the server's flag: an ordinary chat model

test('item 3: a system, sidecar or embedding model in a role is notChat (by the server’s flags and labels, never by its name), needs replacing, and is cleared or blocks per the required/optional rules', async () => {
  const lib = await server.ssrLoadModule('/src/v2/lib/auto-roles.ts');
  const reply = { configured: true, roles: lib.emptyDraft(), missing: {}, machine: {} };
  const rows = [row('chat-a'), row('flagged', { system: true }), row('sidecar', { sidecarProtected: true }), row('vec', { labels: ['embedding'] }), row('rr', { labels: ['reranker'] }), row('sounds-like-system-model'), row('nofile', { missingFile: true })];
  for (const name of ['flagged', 'vec', 'rr']) {
    assert.equal(lib.roleState('creative', name, reply, rows), 'notChat', name);
    assert.ok(lib.needsReplacing('notChat'));
    assert.equal(lib.canHoldRole(rows.find((m) => m.name === name)), false, `${name} cannot hold a role`);
  }
  assert.equal(lib.roleState('creative', 'chat-a', reply, rows), 'ok');
  assert.equal(lib.roleState('creative', 'sounds-like-system-model', reply, rows), 'ok', 'a system-sounding name without the flag is a chat model');
  assert.equal(lib.roleState('creative', 'nofile', reply, rows), 'gone', 'a missing file is still gone, not notChat');
  const plan = lib.buildRolesBody({ fast: 'flagged', smart: 'chat-a', code: 'vec', creative: 'sidecar', vision: 'chat-a' }, reply, rows);
  assert.deepEqual(plan.unresolved, ['fast'], 'a required role holding one blocks the save');
  assert.deepEqual(plan.cleared, ['code'], 'an optional role holding one is sent empty; a sidecar-protected chat model is not one');
  assert.deepEqual(plan.body, { fast: '', smart: 'chat-a', code: '', creative: 'sidecar', vision: 'chat-a' });
  assert.deepEqual(plan.reasons, { fast: 'notChat', code: 'notChat' });
});

// R1 (#3505, third follow-up): the client's "not a chat model" is the SERVER's rule and nothing else (noevia-rs model_kind.rs `is_chat_generation_model`).
test('R1: canHoldRole / roleState follow the server rule exactly: only the system flag, the embed/rerank name pattern and the embedding/reranking labels make a model notChat; sidecarProtected, servedElsewhere and missingFile never do', async () => {
  const lib = await server.ssrLoadModule('/src/v2/lib/auto-roles.ts');
  const reply = { configured: true, roles: lib.emptyDraft(), missing: {}, machine: {} };
  const rows = [
    row('plain'),
    row('only-sidecar', { sidecarProtected: true }),
    row('only-elsewhere', { servedElsewhere: true }),
    row('only-nofile', { missingFile: true, failed: true }),
    row('all-three-flags', { sidecarProtected: true, servedElsewhere: true, failed: true }),
    row('flag-system', { system: true }),
    row('Synthetic-EMBED-Name'), // the server's name pattern: "embed" in the name, any case
    row('Synthetic-ReRank-Name'),
    row('label-embeddings', { labels: ['Embeddings'] }),
    row('label-reranking', { labels: ['reranking'] }),
    row('label-rerank', { labels: ['RERANK'] }),
    row('label-embedding', { labels: ['embedding'] }),
    row('label-other', { labels: ['vision', 'tools', 'embedding-adjacent'] }), // only the exact label words count
  ];
  const state = (name) => lib.roleState('code', name, reply, rows);
  // Each flag ALONE does not make a model "not a chat model".
  for (const name of ['only-sidecar', 'only-elsewhere', 'all-three-flags', 'label-other']) { assert.equal(state(name), 'ok', name); assert.equal(lib.canHoldRole(rows.find((m) => m.name === name)), true, name); }
  assert.equal(state('only-nofile'), 'gone', 'a missing file is gone, a different path');
  // The exact server cases.
  for (const name of ['flag-system', 'Synthetic-EMBED-Name', 'Synthetic-ReRank-Name', 'label-embeddings', 'label-reranking', 'label-rerank', 'label-embedding']) {
    assert.equal(state(name), 'notChat', name);
    assert.equal(lib.canHoldRole(rows.find((m) => m.name === name)), false, name);
  }
  // What is offered: a sidecar-protected chat model is; a model served elsewhere or without its file is not (and is not called "not a chat model" for that).
  assert.deepEqual(lib.roleChoices(rows).map((m) => m.name), ['plain', 'only-sidecar', 'label-other']);
});

test('item 3: the row of a role holding a system model says so with a word and an icon, offers “Use <model>”, and Save follows the required/optional rules', async () => {
  const models = [...MODELS, SYSTEM_ROW, LOOKALIKE];
  const { st, handler } = stub({ roles: { fast: A, smart: B, creative: SYSTEM_NAME, vision: LOOKALIKE.name }, models });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    const rowEl = h.q('[data-role="creative"]');
    assert.match(rowEl.textContent, /Not a chat model\./, 'a word, not only a colour');
    assert.match(rowEl.textContent, new RegExp(`Creative uses ${SYSTEM_NAME}, which is a system, embedding or routing model, not a chat model\\.`));
    assert.match(rowEl.textContent, /Saving now sets it to “Never picked by itself”\./);
    assert.ok(rowEl.querySelector('svg[aria-hidden="true"]'));
    assert.equal(select(h, 'creative').getAttribute('aria-invalid'), 'true');
    assert.deepEqual(optionTexts(select(h, 'creative')).slice(0, 2), ['Never picked by itself', `${SYSTEM_NAME} (not a chat model)`]);
    assert.ok(![...select(h, 'creative').options].slice(2).some((o) => o.value === SYSTEM_NAME), 'it is not offered as a choice');
    assert.equal(h.q('[data-role="vision"] svg[aria-hidden="true"]'), null, 'a system-sounding NAME without the flag is fine');
    assert.ok(!button(h, 'Save roles').disabled, 'an optional role is cleared on save, not blocked');
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: A, smart: B, code: '', creative: '', vision: LOOKALIKE.name }]);
    assert.match(h.text(), /Roles saved\./);
  });
  // A required role holding one is blocked, offers an installed chat model, and is never sent as it is.
  const req = stub({ roles: { fast: SYSTEM_NAME, smart: B }, models });
  await withDom(server, { handler: req.handler }, async (h) => {
    await open(h);
    assert.match(h.q('[data-role="fast"]').textContent, /Not a chat model\..*Choose another model to save\./);
    assert.ok(button(h, 'Save roles').disabled);
    assert.match(h.text(), /Choose a model for these roles before saving: Fast\./);
    const use = h.q('button[aria-label^="Use "][aria-label$=" for Fast"]');
    assert.ok(use, 'a suggestion is offered');
    assert.ok(!use.getAttribute('aria-label').includes(SYSTEM_NAME), 'never the system model itself');
    await h.click(use);
    assert.ok(!button(h, 'Save roles').disabled);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(req.st.puts.length, 1);
    assert.notEqual(req.st.puts[0].fast, SYSTEM_NAME);
    assert.equal(req.st.puts[0].fast, select(h, 'fast').value);
  });
});

test('item 3: a refusal names the role(s) involved: a model that turned into a system model after the page loaded is named, and a refusal the lists cannot explain names the roles that were sent', async () => {
  const models = [...MODELS, row('Synthetic-Late-D')];
  const { st, handler } = stub({ roles: { fast: A, smart: B }, models });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'creative'), 'Synthetic-Late-D');
    models.find((m) => m.name === 'Synthetic-Late-D').system = true; // the server now flags it as the system model: the PUT is refused "needs a chat model"
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(st.puts.length, 1);
    assert.equal(h.q('[role="alert"]').textContent, 'Nothing was saved. A role needs a chat model, and these hold another kind of model: Creative. Choose a chat model for each, then save again.');
    assert.ok(!/Check each role|Synthetic-Late-D/.test(h.q('[role="alert"]').textContent), 'no vague text, no model name in the sentence');
    assert.equal(select(h, 'creative').value, '', 'the pick that cannot work is dropped, like a vanished one');
    assert.equal(h.w.document.activeElement, select(h, 'creative'));
  });
  // The lists explain nothing (a plain 400): the message still names the roles that were sent.
  const plain = stub({ roles: { fast: A, smart: B }, fail: true });
  await withDom(server, { handler: plain.handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'vision'), V);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(h.q('[role="alert"]').textContent, 'These choices were not accepted, so nothing was saved. Check these roles and try again: Fast, Smart, Vision.');
  });
});

// R3 (#3505, third follow-up): where the server's refusal text tells the roles apart, only the rejected role(s) are named. The two bodies that name
// something (noevia-rs auto_roles_routes.rs `prepared`): "The <role> role needs a chat model; ..." (names the role) and "unknown model(s): a, b" (names
// the models). Anything else keeps the wording that names every role that was sent.
test('R3: rejectedRoles reads the server’s own refusal text: the role it names, or the sent roles holding the models it names; never a guess', async () => {
  const lib = await server.ssrLoadModule('/src/v2/lib/auto-roles.ts');
  const sent = { fast: A, smart: B, code: A, creative: '', vision: V };
  const err = (message) => Object.assign(new Error(message), { status: 400 });
  assert.deepEqual(lib.rejectedRoles(err(`The code role needs a chat model; ${A} is an embedding, reranking or routing model.`), sent), ['code']);
  assert.deepEqual(lib.rejectedRoles(err(`The vision role needs a chat model; ${V} is an embedding, reranking or routing model.`), sent), ['vision']);
  assert.deepEqual(lib.rejectedRoles(err(`unknown model(s): ${V}`), sent), ['vision']);
  assert.deepEqual(lib.rejectedRoles(err(`unknown model(s): ${A}, ${V}`), sent), ['fast', 'code', 'vision'], 'every sent role holding a named model, in role order');
  assert.deepEqual(lib.rejectedRoles(err('unknown model(s): Something-Not-Sent'), sent), null, 'a model that no sent role holds: not told apart');
  assert.equal(lib.rejectedRoles(err('The creative role needs a chat model; x is an embedding, reranking or routing model.'), sent), null, 'a role that was not sent');
  assert.equal(lib.rejectedRoles(err('both fast and smart model names are required'), sent), null, 'another 400: not about one role');
  assert.equal(lib.rejectedRoles(err('Something new the server says'), sent), null);
  assert.equal(lib.rejectedRoles(null, sent), null);
  assert.equal(lib.rejectedRoles({ status: 400 }, sent), null);
});

test('R3: a refusal that names one role says only that role, not every role that was sent', async () => {
  const chatText = (role, model) => `The ${role} role needs a chat model; ${model} is an embedding, reranking or routing model.`;
  for (const [failText, expected] of [
    [chatText('code', A), 'Code'],
    [`unknown model(s): ${V}`, 'Vision'],
    [`unknown model(s): ${A}, ${V}`, 'Fast, Code, Vision'],
  ]) {
    // The lists show nothing wrong (the stub's own answers are not used for the refusal), so the server's text is the only evidence.
    const { st, handler } = stub({ roles: { fast: A, smart: B }, fail: true, failText });
    await withDom(server, { handler }, async (h) => {
      await open(h);
      await pick(h, select(h, 'code'), A);
      await pick(h, select(h, 'vision'), V);
      await h.click(button(h, 'Save roles'));
      await h.settle();
      assert.equal(st.puts.length, 1);
      assert.equal(h.q('[role="alert"]').textContent, `These choices were not accepted, so nothing was saved. Check these roles and try again: ${expected}.`, failText);
    });
  }
  // Text that does not tell the roles apart keeps the wording that names every sent role.
  const { handler } = stub({ roles: { fast: A, smart: B }, fail: true, failText: 'both fast and smart model names are required' });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    await pick(h, select(h, 'code'), A);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.equal(h.q('[role="alert"]').textContent, 'These choices were not accepted, so nothing was saved. Check these roles and try again: Fast, Smart, Code.');
  });
});

test('R3: Vision’s “Use <model>” only ever suggests a model labelled vision; with none, nothing is suggested and the row says what Automatic does', async () => {
  const lib = await server.ssrLoadModule('/src/v2/lib/auto-roles.ts');
  const reply = { configured: true, roles: lib.emptyDraft(), missing: {}, machine: {} };
  const draft = { fast: A, smart: B, code: '', creative: '', vision: 'Synthetic-Retired-Vision' };
  assert.equal(lib.suggestFor('vision', draft, reply, MODELS), V, 'a vision model exists: suggested');
  assert.equal(lib.suggestFor('vision', draft, reply, MODELS.filter((m) => m.name !== V)), null, 'none labelled vision: none suggested');
  assert.equal(lib.suggestFor('vision', draft, reply, [row(V, { labels: ['vision'], failed: true }), row(A)]), V, 'a failed one is only offered when nothing healthy sees images');
  assert.equal(lib.suggestFor('smart', { ...draft, smart: 'x' }, reply, MODELS.filter((m) => m.name !== V)), A);
  const noVision = MODELS.filter((m) => m.name !== V);
  const { st, handler } = stub({ roles: { fast: A, smart: B, vision: 'Synthetic-Retired-Vision' }, models: noVision });
  await withDom(server, { handler }, async (h) => {
    await open(h);
    assert.match(h.q('[data-role="vision"]').textContent, /Vision uses Synthetic-Retired-Vision, which is not installed any more\. Saving now sets it to “The chat model looks at images itself”\./);
    assert.equal(h.q('[data-role="vision"] button'), null, 'no Use button on Vision');
    assert.ok(!button(h, 'Save roles').disabled);
    await h.click(button(h, 'Save roles'));
    await h.settle();
    assert.deepEqual(st.puts, [{ fast: A, smart: B, code: '', creative: '', vision: '' }]);
  });
});

test('the model list failing to load never calls a role gone, and no models installed says so', async () => {
  await withDom(server, { handler: (rel, method) => (rel === '/api/models/installed' ? json({ error: 'down' }, 500) : stub({ roles: { fast: A, smart: B } }).handler(rel, method)) }, async (h) => {
    await open(h);
    assert.match(h.text(), /could not be loaded/);
    assert.equal(h.qa('[data-role]').length, 0);
  });
  await withDom(server, { handler: (rel, method) => (rel === '/api/models/installed' ? [] : stub({ roles: { fast: A, smart: B } }).handler(rel, method)) }, async (h) => {
    await open(h);
    assert.match(h.text(), /No chat model is installed yet/);
  });
});

test('Settings > Models & routing shows the editor in place of the read-only list', async () => {
  const { handler } = stub({ roles: { fast: A, smart: B } });
  await withDom(server, { handler }, async (h) => {
    const { invalidateModelReads } = await h.ssr('/src/shared/model-reads.ts');
    invalidateModelReads();
    const { EnginePane } = await h.ssr('/src/v2/shell/SettingsPanes.tsx');
    await h.mount(h.React.createElement(EnginePane));
    await h.settle();
    assert.ok(h.byText('h3', 'Automatic roles'));
    assert.equal(h.qa('[data-role] select').length, 5);
  });
});

test('parseRolesReply ignores unknown and missing fields, and reads the ones it knows', async () => {
  const lib = await server.ssrLoadModule('/src/v2/lib/auto-roles.ts');
  const empty = { configured: false, roles: { fast: '', smart: '', code: '', creative: '', vision: '' }, missing: {}, machine: {} };
  assert.deepEqual(lib.parseRolesReply(undefined), empty);
  assert.deepEqual(lib.parseRolesReply({ roles: null, missing: 'x', machineModels: 7, fallbacks: [{ role: 'fast', was: 'a', now: 'b', why: 'model_gone' }] }), empty);
  const r = lib.parseRolesReply({
    configured: true, roles: { fast: A, smart: 5, code: B, bogus: 'x' }, suggestions: [1],
    missing: [{ role: 'code', model: B }, { role: 'nope', model: 'x' }, null, { role: 'fast' }],
    machineModels: [{ model: B, machine: { name: 'M' }, roles: ['code', 'fast', 'bogus'] }, { model: 7 }],
  });
  assert.deepEqual(r.roles, { fast: A, smart: '', code: B, creative: '', vision: '' });
  assert.deepEqual(r.missing, { code: B });
  assert.deepEqual(r.machine, { code: { model: B, machine: 'M' } }, 'only a role that names that model');
  assert.equal(r.configured, true);
});

test('the wording and every language: the three unset labels in English, and the same keys in all ten catalogues (settings and engine)', () => {
  const load = (f) => {
    const code = ts.transpileModule(fs.readFileSync(f, 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
    const exp = {}; vm.runInNewContext(code, { exports: exp, require: () => ({}) });
    return Object.values(exp).find((v) => v && typeof v === 'object') || {};
  };
  const dir = path.join(ROOT, 'src', 'v2', 'i18n', 'settings');
  const en = load(path.join(dir, 'en-GB.ts'));
  assert.equal(en['settings.engine.roles.unset.code'], 'Uses the Smart model');
  assert.equal(en['settings.engine.roles.unset.creative'], 'Never picked by itself');
  assert.equal(en['settings.engine.roles.unset.vision'], 'The chat model looks at images itself');
  assert.ok(!('settings.engine.roles.unset.fast' in en) && !('settings.engine.roles.unset.smart' in en), 'Fast and Smart have no unset choice');
  const keys = Object.keys(en).filter((k) => k.startsWith('settings.engine.roles.') || k === 'settings.engine.role.creative');
  assert.ok(keys.length >= 30);
  for (const k of ['machineLabel', 'machine', 'machineOption', 'failedOption', 'failedNote', 'errMachine', 'errGone', 'errMulti', 'errPartMachine', 'errPartGone', 'errPartNotChat', 'errNotChat', 'errRejectedRoles', 'notChatLabel', 'notChat', 'notChatOption']) assert.ok(keys.includes(`settings.engine.roles.${k}`), `${k} is a role string`);
  assert.ok(!keys.includes('settings.engine.roles.machineNote'), 'the old read-only note is gone');
  const eDir = path.join(ROOT, 'src', 'v2', 'i18n', 'engine');
  const eEn = load(path.join(eDir, 'en-GB.ts'));
  const eKeys = ['engine.row.roleFixFirst', 'engine.row.roleReset', 'engine.row.openRoles', 'engine.row.roleMachineFirst', 'engine.row.roleWillResetGone', 'engine.row.roleWillResetNotChat', 'engine.row.roleResetNotChat', 'engine.row.roleFixFirstChat'];
  for (const k of eKeys) assert.ok(eEn[k], k);
  for (const loc of ['de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE']) {
    const mine = load(path.join(dir, `${loc}.ts`));
    for (const k of keys) assert.ok(mine[k] && mine[k].trim(), `${loc} has ${k}`);
    assert.ok(!('settings.engine.roles.machineNote' in mine), `${loc}: no stale key`);
    const eMine = load(path.join(eDir, `${loc}.ts`));
    for (const k of eKeys) assert.ok(eMine[k] && eMine[k].trim(), `${loc} has ${k}`);
    for (const k of ['settings.engine.roles.machine', 'settings.engine.roles.errMachine', 'settings.engine.roles.errGone', 'settings.engine.roles.failedOption', 'settings.engine.roles.machineOption', 'settings.engine.roles.errMulti', 'settings.engine.roles.errNotChat', 'settings.engine.roles.errRejectedRoles', 'settings.engine.roles.notChat', 'settings.engine.roles.notChatOption']) {
      const want = (en[k].match(/\{\w+\}/g) || []).sort().join();
      assert.equal((mine[k].match(/\{\w+\}/g) || []).sort().join(), want, `${loc} ${k}: the same placeholders as English`);
    }
  }
  for (const text of [...keys.map((k) => en[k]), ...eKeys.map((k) => eEn[k])]) assert.ok(!/laya|kev|gemma|qwen|llama/i.test(text), `no model or assistant name in: ${text}`);
});

test('no model or assistant name is written into the editor, its rules or its stub', () => {
  for (const f of ['src/v2/shell/AutoRolesEditor.tsx', 'src/v2/lib/auto-roles.ts']) {
    assert.doesNotMatch(fs.readFileSync(path.join(ROOT, f), 'utf8'), /laya|kev\b|gemma|qwen|llama|mistral/i, f);
  }
});
