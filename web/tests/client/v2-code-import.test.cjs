'use strict';
// A chat project's files as a folder Code works in (surfaces/CodeImport.tsx, data/code-import.ts), inside the sheet it is made for, against a made-up server with the agreed
// shapes (qa/code-folders-stub.cjs). jsdom through Vite SSR is not a real browser: qa/v2-code-import.cjs looks at sizes.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');
const { foldersServer, folder } = require('../../qa/code-folders-stub.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const PROJECTS = { garden: 'Garden plan', recipes: 'Recipe box', bikes: 'Bike log' };
const project = (id, name, over = {}) => ({ id, name, goal: '', instructions: '', memories: [], files: [], chats: [], createdAt: 1, updatedAt: 1, ...over });
const CLOUD = { kind: 'cloud', assistants: ['Example Cloud'] };

/** The sheet, open, as a page would hold it. `page`: the button of a project's own page instead. */
async function sheet({ s = foldersServer(), role = 'admin', page = '', projects = Object.entries(PROJECTS).map(([id, name]) => project(id, name)), language, phone = false } = {}, fn) {
  s.projects = { ...PROJECTS, ...s.projects };
  const handler = (rel, method, body) => {
    if (rel === '/api/features') return { flags: { codeHarness: true }, features: [] };
    if (rel === '/api/workspace') return { projects, freeChats: [], chats: [], folders: [] };
    const r = s.routes(rel, method, body);
    return r && json(r.body, r.status);
  };
  return withDom(server, { role, hash: '#/projects/garden', handler, language }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    d.w.localStorage.removeItem('noevia.v2.codeFolder.u1');
    const { JOB } = await d.ssr('/src/v2/data/code-import.ts'); Object.assign(JOB, { everyMs: 20, silent: 3 });
    const { useCodeImport, WorkInCode, SETTLE } = await d.ssr('/src/v2/surfaces/CodeImport.tsx'); SETTLE.ms = 5;
    const { ChoiceSheet } = await d.ssr('/src/v2/components/ChoiceSheet.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { lastFolder } = await d.ssr('/src/v2/data/code-folder.ts');
    const E = d.React.createElement;
    const chosen = [];
    function Host() {
      const [open, setOpen] = d.React.useState(false);
      const [id, setId] = d.React.useState('');
      const own = useCodeImport({ open, chosen: id, onChoose: (f) => { chosen.push(f.id); setId(f.id); setOpen(false); } });
      return E(ChoiceSheet, { title: own.title ?? 'Where', open, onOpen: setOpen, trigger: E('button', { type: 'button', 'data-trigger': '' }, own.busy || own.nameOf(id) || 'Choose') }, own.view, own.deep ? null : E('p', { 'data-host': '' }, 'the server’s folders'));
    }
    await d.mount(E(WorkspaceProvider, null, page ? E(WorkInCode, { project: { id: page, name: PROJECTS[page] } }) : E(Host)));
    await d.settle(150);
    const at = () => d.q('[data-code-import]')?.dataset.codeImport ?? '';
    const box = () => d.q('[data-choice-sheet]');
    const press = async (sel) => { const el = typeof sel === 'string' ? d.q(sel) : sel; assert.ok(el, `${sel} is there`); assert.ok(!el.disabled, `${sel} can be pressed`); await d.click(el); await d.settle(60); };
    const open = async () => { if (!box()) await press(page ? '[data-work-in-code]' : '[data-trigger]'); };
    const button = (label) => [...box().querySelectorAll('button')].find((b) => b.textContent === label);
    const says = (re) => assert.match(box().textContent, re);
    const calls = (method, re = /./) => s.calls.filter((c) => c.method === method && re.test(c.path));
    return fn({ ...d, s, at, box, press, open, button, says, calls, chosen, last: () => lastFolder('u1') });
  });
}
const names = (d, sel) => d.qa(sel).map((e) => e.querySelector('span').firstChild.textContent);

test('nothing of it shows without the server: the switch off, a member, or a server that can do none of it', async () => {
  const off = foldersServer({ off: true });
  await sheet({ s: off }, async (d) => { await d.open(); assert.equal(d.at(), ''); assert.ok(d.q('[data-host]')); assert.equal(d.box().querySelectorAll('button').length, 0); });
  await sheet({ s: off, page: 'garden' }, async (d) => assert.equal(d.q('[data-work-in-code]'), null));
  await sheet({ role: 'member', page: 'garden' }, async (d) => { assert.equal(d.q('[data-work-in-code]'), null); assert.equal(d.s.calls.length, 0, 'a member is not even asked for'); });
  const none = { import: false, empty: false, refresh: false, rename: false, remove: false };
  await sheet({ s: foldersServer({ can: none, folders: [{ id: 'garden-app', name: 'garden-app', kind: 'server' }] }) }, async (d) => { await d.open(); assert.equal(d.at(), ''); });
  await sheet({ s: foldersServer({ can: { ...none, empty: true } }), page: 'garden' }, async (d) => assert.equal(d.q('[data-work-in-code]'), null));
});

test('each button is there only while the server says it can', async () => {
  const one = () => [folder({ unaccepted: 1 })];
  for (const [gone, sel] of [['import', '[data-project]'], ['empty', '[data-new-empty]']]) {
    const s = foldersServer({ folders: one() }); s.can[gone] = false;
    await sheet({ s }, async (d) => { await d.open(); assert.equal(d.q(sel), null, gone); assert.ok(d.q('[data-own-folder="f_1"]')); });
  }
  for (const [gone, to] of [['refresh', 'newer'], ['rename', 'name'], ['remove', 'out']]) {
    const s = foldersServer({ folders: one() }); s.can[gone] = false;
    await sheet({ s }, async (d) => { await d.open(); await d.press('[data-more="f_1"]'); assert.deepEqual(d.qa('[data-to]').map((b) => b.dataset.to), ['newer', 'name', 'out'].filter((x) => x !== to)); });
  }
  const s = foldersServer({ folders: one() }); Object.assign(s.can, { refresh: false, rename: false, remove: false });
  await sheet({ s }, async (d) => { await d.open(); assert.equal(d.q('[data-more]'), null, 'no dots with nothing behind them'); });
});

test('his projects stand first, those in Code before the others; the server’s folders are left to the page', async () => {
  const s = foldersServer({ folders: [folder({ id: 'f_2', name: 'Recipes', project: { id: 'recipes', name: 'Recipe box' }, newer: 3 }), folder({ id: 'f_3', name: 'Notes tool', kind: 'empty', project: null, running: true }), { id: 'garden-app', name: 'garden-app', kind: 'server' }] });
  await sheet({ s, projects: [project('garden', 'Garden plan'), project('recipes', 'Recipe box'), project('old', 'Old one', { archived: true })] }, async (d) => {
    await d.open();
    assert.deepEqual(d.qa('[data-code-import] [role="group"]').map((g) => g.getAttribute('aria-label')), ['Your projects', 'Your own folders']);
    assert.deepEqual(names(d, '[data-own-folder]'), ['Recipes', 'Notes tool']); assert.deepEqual(names(d, '[data-project]'), ['Garden plan']);
    assert.match(d.q('[data-own-folder="f_2"]').textContent, /from Recipe box3 newer files/); assert.match(d.q('[data-own-folder="f_3"]').textContent, /a task is working/);
    assert.doesNotMatch(d.q('[data-code-import]').textContent, /garden-app/); assert.ok(d.q('[data-host]'));
    await d.press('[data-own-folder="f_2"]');
    assert.deepEqual(d.chosen, ['f_2']); assert.equal(d.q('[data-trigger]').textContent, 'Recipes');
  });
});

test('before anything is brought in: how many files, how big, what stays out and why; protected files have no names, even if the server sent some', async () => {
  const s = foldersServer({ preview: { garden: { leftOut: [{ reason: 'protected', count: 2, names: ['secret.md'] }, { reason: 'origin', count: 1, names: ['told.md'] }, { reason: 'tool', count: 4, names: ['chat.md'] }, { reason: 'too_large', count: 6, names: ['a.raw', 'b.raw', 'c.raw', 'd.raw', 'e.raw'] }, { reason: 'something new', count: 1, names: [] }] } } });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]');
    assert.equal(d.at(), 'project'); assert.equal(d.q('[data-host]'), null, 'one thing at a time');
    assert.match(d.q('[data-comes-in]').textContent, /^42 files come in · 17\d(\.\d)?\s?k/i);
    const out = d.q('[data-left-out]').textContent;
    assert.match(out, /^14 stay out/); assert.match(out, /Protected with your Diary and memory2/); assert.match(out, /Nobody can say where they come from1/); assert.match(out, /Written by a chat or a tool, not by you4/); assert.match(out, /Too big6a\.raw, b\.raw, c\.raw and 3 more/); assert.match(out, /Another reason1/);
    assert.doesNotMatch(d.box().textContent, /secret|told\.md|chat\.md/);
    await d.press(d.button('Show names')); assert.match(d.q('[data-left-out]').textContent, /a\.raw, b\.raw, c\.raw, d\.raw, e\.raw and 1 more/);
    assert.equal(d.calls('POST', /folders$/).length, 0, 'looking brings nothing in');
    assert.ok(d.q('[data-goes="local"]')); assert.doesNotMatch(d.box().textContent, /outside/);
    await d.press('[data-back]'); assert.equal(d.at(), 'list');
  });
});

test('bringing in sends the preview’s own token and chooses the folder; nobody is asked for a name', async () => {
  await sheet({}, async (d) => {
    await d.open(); await d.press('[data-project="garden"]');
    assert.equal(d.q('[data-choice-sheet] input'), null);
    assert.equal(d.q('[data-bring-in]').textContent, 'Bring in'); await d.press('[data-bring-in]'); await d.settle(100);
    const [made] = d.calls('POST', /folders$/);
    assert.match(made.body.token, /^token-garden/); assert.deepEqual({ ...made.body, token: '' }, { projectId: 'garden', name: 'Garden plan', token: '' }, 'no yes to a cloud nobody was asked about');
    assert.equal(d.box(), null); assert.equal(d.chosen.length, 1); assert.equal(d.q('[data-trigger]').textContent, 'Garden plan');
  });
});

test('an assistant outside is named before his yes, and the yes is sent only with that', async () => {
  await sheet({ s: foldersServer({ goesTo: CLOUD }) }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]');
    assert.match(d.q('[data-goes="cloud"]').textContent, /Example Cloud runs outside your machines/);
    assert.equal(d.q('[data-bring-in]'), null, 'a permission has the look of one'); assert.match(d.q('[data-foot] [data-question] p').textContent, /^Example Cloud would see the files in this folder\. Allow it/);
    assert.deepEqual([...d.q('[data-foot]').querySelectorAll('button')].map((b) => b.textContent), ['Decline', 'Allow']);
    assert.ok(d.q('[data-goes="cloud"]').compareDocumentPosition(d.q('[data-foot]')) & 4, 'it stands before the button');
    await d.press('[data-answer="deny"]'); assert.equal(d.at(), 'list'); assert.equal(d.calls('POST', /folders$/).length, 0, 'a no brings nothing in');
    await d.press('[data-project="garden"]'); await d.press('[data-answer="approve"]'); await d.settle(80);
    assert.equal(d.calls('POST', /folders$/)[0].body.cloudOk, true); assert.equal(d.chosen.length, 1);
  });
  // Neither a name nor a plain "local": it counts as outside, and says so.
  await sheet({ s: foldersServer({ goesTo: { kind: 'who knows', assistants: [] } }) }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]');
    assert.match(d.q('[data-goes="cloud"]').textContent, /The coding assistant runs outside/); assert.match(d.q('[data-foot] [data-question] p').textContent, /^The coding assistant would see/);
  });
});

test('the assistant became one outside while he looked: he is shown it, nothing is brought in without a new yes', async () => {
  const s = foldersServer();
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]');
    s.goesTo = CLOUD;
    await d.press('[data-bring-in]'); await d.settle(80);
    assert.equal(s.folders.length, 0); assert.equal(d.at(), 'project'); d.says(/Something changed in the meantime/); d.says(/Example Cloud runs outside/);
    assert.equal(d.calls('POST', /folders$/).length, 1);
    await d.press('[data-answer="approve"]'); await d.settle(80); assert.equal(d.calls('POST', /folders$/)[1].body.cloudOk, true); assert.equal(s.folders.length, 1);
  });
});

test('a project that may not come in says why and has no button', async () => {
  for (const [code, re] of [['local_only', /stays on your own machines/], ['empty', /no file in this project/], ['too_many', /more files than/], ['too_large', /more than a Code folder can hold/], ['a new one', /That didn’t work/]]) {
    await sheet({ s: foldersServer({ preview: { garden: { allowed: false, code } } }) }, async (d) => {
      await d.open(); await d.press('[data-project="garden"]'); d.says(re); assert.equal(d.q('[data-bring-in]'), null, code); assert.equal(!!d.q('[data-comes-in]'), ['local_only', 'a new one'].includes(code), code);
    });
  }
});

test('a name that is taken is asked for then, and the server’s own words are never shown', async () => {
  const s = foldersServer({ folders: [folder({ id: 'f_9', name: 'garden plan', kind: 'empty', project: null })] });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]'); await d.press('[data-bring-in]'); await d.settle(60);
    d.says(/Another folder has this name/); assert.doesNotMatch(d.box().textContent, /Made-up words/);
    await d.setValue(d.q('[data-choice-sheet] input'), 'a/b'); await d.press('[data-bring-in]'); d.says(/can’t be used/); assert.equal(d.calls('POST', /folders$/).length, 1, 'a bad name is not sent');
    await d.setValue(d.q('[data-choice-sheet] input'), ' My garden '); await d.press('[data-bring-in]'); await d.settle(60);
    assert.equal(d.calls('POST', /folders$/)[1].body.name, 'My garden'); assert.equal(d.chosen.length, 1);
  });
});

test('a long one goes on while the sheet is closed; a count shows only where the server counts', async () => {
  for (const counted of [false, true]) {
    const s = foldersServer({ job: 14, counted });
    await sheet({ s }, async (d) => {
      await d.open(); await d.press('[data-project="garden"]'); await d.click(d.q('[data-bring-in]')); await d.settle(70);
      d.says(/Bringing in….*You can close this/); assert.equal(/12 of 42 files/.test(d.box().textContent), counted);
      await d.press('[data-trigger]'); await d.waitFor(() => !d.box(), { what: 'the sheet to close' });
      assert.equal(d.q('[data-trigger]').textContent, 'Bringing in Garden plan…');
      await d.waitFor(() => d.chosen.length === 1, { what: 'the folder' }); assert.equal(d.q('[data-trigger]').textContent, 'Garden plan');
    });
  }
});

test('one that fails while the sheet is closed is said at the top of the list, once', async () => {
  const s = foldersServer({ job: 6 });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]'); await d.click(d.q('[data-bring-in]')); await d.settle(30); await d.press('[data-trigger]');
    s.refuse.job = { status: 200, body: { state: 'failed', folder: null, code: 'disk_full' } };
    await d.waitFor(() => d.q('[data-trigger]').textContent === 'Choose', { what: 'the end' });
    assert.equal(d.chosen.length, 0); await d.open(); d.says(/Garden plan was not brought in\. The server doesn’t have enough free space/);
    await d.press('[data-project="garden"]'); await d.press('[data-back]'); assert.doesNotMatch(d.box().textContent, /was not brought in/);
  });
});

test('newer files: what comes, what stays, and nothing over work done in Code', async () => {
  const s = foldersServer({ folders: [folder({ newer: 3 })], newer: { f_1: { removed: 1 } } });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-more="f_1"]'); await d.press('[data-to="newer"]');
    assert.match(d.q('[data-newer]').textContent, /New2Changed1Gone from the project, kept here1/);
    await d.press('[data-bring-in]'); await d.settle(60); assert.match(d.calls('POST', /refresh$/)[0].body.token, /^token-f_1/); assert.equal(d.at(), 'folder'); d.says(/44 files/);
    s.newer.f_1 = { added: 0, changed: 0, both: ['plan.md'], allowed: false, code: 'both_changed' };
    await d.press('[data-to="newer"]'); d.says(/Changed in the project and in Code1plan\.md/); d.says(/Nothing is brought in/); assert.equal(d.q('[data-bring-in]'), null);
    s.newer.f_1 = { added: 0, changed: 0 }; await d.press('[data-back]'); await d.press('[data-to="newer"]'); d.says(/Nothing newer/); assert.equal(d.q('[data-bring-in]'), null);
  });
});

test('renaming, and taking out with the number of tasks whose work goes too', async () => {
  const s = foldersServer({ folders: [folder({ unaccepted: 1 }), folder({ id: 'f_2', name: 'Other', kind: 'empty', project: null })] });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-more="f_1"]'); await d.press('[data-to="name"]');
    await d.setValue(d.q('[data-choice-sheet] input'), 'Other'); await d.press(d.button('Save')); d.says(/Another folder has this name/);
    await d.setValue(d.q('[data-choice-sheet] input'), 'Beds'); await d.press(d.button('Save')); assert.equal(d.at(), 'folder'); assert.equal(d.q('.ci-head h2').textContent, 'Beds');
    await d.press('[data-to="out"]'); d.says(/Take Beds out of Code\?/); d.says(/The work of 1 finished task/); d.says(/Your project Garden plan stays as it is/);
    s.folders[0].unaccepted = 2;
    await d.press('[data-take-out]'); await d.settle(40); assert.equal(s.folders.length, 2); d.says(/The number of tasks has changed/); d.says(/The work of 2 finished tasks/);
    await d.press('[data-take-out]'); await d.settle(40); assert.equal(s.folders.length, 1); assert.equal(d.at(), 'list'); assert.deepEqual(d.calls('DELETE').map((c) => c.query), ['unaccepted=1', 'unaccepted=2']);
    assert.ok(d.q('[data-project="garden"]'), 'the project can come in again');
  });
});

test('a folder a task works in offers no newer files and no way out; a closed one can’t be chosen and says why', async () => {
  const s = foldersServer({ folders: [folder({ running: true }), folder({ id: 'f_2', name: 'Shut', kind: 'empty', project: null, closed: 'protected' })] });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-more="f_1"]'); assert.deepEqual(d.qa('[data-to]').map((b) => b.dataset.to), ['name']); d.says(/A task is working in it/);
    await d.press('[data-back]'); assert.equal(d.q('[data-own-folder="f_2"]').disabled, true);
    await d.press('[data-more="f_2"]'); d.says(/A file in this folder is protected now/); assert.deepEqual(d.qa('[data-to]').map((b) => b.dataset.to), ['out']);
  });
});

test('an empty folder with a name', async () => {
  await sheet({}, async (d) => {
    await d.open(); await d.press('[data-new-empty]'); assert.equal(d.button('Make folder').disabled, true);
    await d.setValue(d.q('[data-choice-sheet] input'), 'Notes tool'); await d.press(d.button('Make folder')); await d.settle(60);
    assert.deepEqual(d.calls('POST', /folders$/)[0].body, { name: 'Notes tool', empty: true }); assert.equal(d.q('[data-trigger]').textContent, 'Notes tool');
  });
});

test('locked after a Diary read, or no answer: a sentence, and once more', async () => {
  const s = foldersServer({ refuse: { preview: { status: 403, body: { error: 'diary_tainted_external_refused' } } } });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]'); d.says(/Code is locked after a Diary read/); assert.equal(d.q('[data-bring-in]'), null);
    await d.press(d.button('Try again')); assert.ok(d.q('[data-bring-in]'));
  });
});

test('from a project’s page: first what would go in, then Code with it chosen; one that is there goes straight on', async () => {
  const s = foldersServer();
  await sheet({ s, page: 'garden' }, async (d) => {
    assert.equal(d.q('[data-work-in-code]').textContent, 'Work on this in Code'); await d.open(); assert.equal(d.at(), 'project'); assert.equal(d.q('[data-back]'), null);
    await d.press('[data-bring-in]'); await d.settle(80); assert.equal(d.w.location.hash, '#/code/new'); assert.equal(d.last(), s.folders[0].id);
  });
  await sheet({ s, page: 'garden' }, async (d) => { const before = s.calls.length; await d.press('[data-work-in-code]'); assert.equal(d.box(), null); assert.equal(d.w.location.hash, '#/code/new'); assert.equal(d.last(), s.folders[0].id); assert.equal(s.calls.slice(before).filter((c) => c.method !== 'GET').length, 0); });
});

test('closed on a project’s page while it is brought in: nobody is taken to another page', async () => {
  await sheet({ s: foldersServer({ job: 5 }), page: 'garden' }, async (d) => {
    await d.open(); await d.click(d.q('[data-bring-in]')); await d.settle(30); await d.press('[data-work-in-code]');
    await d.waitFor(() => d.s.folders.length === 1 && d.q('[data-work-in-code]').textContent === 'Work on this in Code', { what: 'the end' }); await d.settle(60);
    assert.equal(d.w.location.hash, '#/projects/garden');
  });
});

test('a project’s name becomes a folder’s; the same signs are refused as on the server', async () => {
  const { nameFrom, nameOk } = await server.ssrLoadModule('/src/v2/data/code-import.ts');
  assert.equal(nameFrom('  Beds / 2026\u202e\n'), 'Beds 2026'); assert.equal(nameFrom('x'.repeat(90)).length, 80);
  for (const bad of ['', ' a', 'a/b', 'a\u0007', 'a\u200bb', 'a\ufeff', 'x'.repeat(81)]) assert.equal(nameOk(bad), false, JSON.stringify(bad));
  for (const good of ['a', 'Größe 1', '🌱'.repeat(80)]) assert.equal(nameOk(good), true, good);
});

const UNSURE = (n) => Array.from({ length: n }, (_, i) => ({ name: `notes-${i + 1}.md`, size: 1000 + i }));
const ticks = (d) => d.qa('[data-mine]').map((l) => [l.dataset.mine, l.querySelector('input').checked]);
const tick = async (d, name) => { await d.click(d.q(`[data-mine="${name}"] input`)); };
test('files nobody knows the writer of: what a tick means stands before the first, none is ticked for him, there is no way to take all; each change is counted anew', async () => {
  const s = foldersServer({ preview: { garden: { unsure: UNSURE(3) } } });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]');
    assert.deepEqual(ticks(d), [['notes-1.md', false], ['notes-2.md', false], ['notes-3.md', false]]);
    const group = d.q('[data-unsure]'); assert.match(group.textContent, /stays on your own machines for good: no assistant outside, no internet\..*doesn’t know who wrote these files\. It may have been a chat that had read your Diary/);
    assert.ok([...group.querySelectorAll('p')].at(-1).compareDocumentPosition(d.q('[data-mine]')) & 4, 'before the first tick'); assert.equal(group.querySelector('button, input[type="search"]'), null);
    assert.doesNotMatch(group.textContent, /0000/, 'the fingerprint is not shown');
    await tick(d, 'notes-1.md'); await tick(d, 'notes-3.md'); await d.settle(80);
    assert.deepEqual(ticks(d).map((x) => x[1]), [true, false, true]); d.says(/44 files come in/); d.says(/Nobody can say where they come from1/);
    await tick(d, 'notes-1.md'); await d.settle(80); d.says(/43 files come in/);
    await d.press('[data-bring-in]'); await d.settle(100);
    const [made] = d.calls('POST', /folders$/); assert.deepEqual(made.body.mine.map((m) => m.name), ['notes-3.md']); assert.equal(made.body.mine[0].fingerprint.length, 64); assert.equal(d.chosen.length, 1);
    await d.open(); assert.ok(d.q('[data-own-folder] [data-home]'), 'the sign at its name');
  });
});
test('nothing goes in without the last choice being counted: the button waits for it', async () => {
  const s = foldersServer({ preview: { garden: { unsure: UNSURE(1) } } });
  await sheet({ s }, async (d) => {
    const { SETTLE } = await d.ssr('/src/v2/surfaces/CodeImport.tsx'); SETTLE.ms = 60;
    await d.open(); await d.press('[data-project="garden"]'); await tick(d, 'notes-1.md');
    assert.equal(d.q('[data-bring-in]').disabled, true); assert.deepEqual(ticks(d), [['notes-1.md', true]]); await d.settle(150); assert.equal(d.q('[data-bring-in]').disabled, false);
  });
});
test('with an assistant outside a tick makes it impossible, and that is said; without it he can go on', async () => {
  await sheet({ s: foldersServer({ goesTo: CLOUD, preview: { garden: { unsure: UNSURE(1) } } }) }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]'); assert.ok(d.q('[data-answer="approve"]'));
    await tick(d, 'notes-1.md'); await d.settle(80); assert.equal(d.q('[data-foot]'), null); d.says(/Without the ticks it can come in/); assert.deepEqual(ticks(d), [['notes-1.md', true]]);
    await tick(d, 'notes-1.md'); await d.settle(80); assert.ok(d.q('[data-answer="approve"]'));
  });
});
test('nothing goes in without his word: he is still asked; many files have a search and the rest on request', async () => {
  await sheet({ s: foldersServer({ preview: { garden: { allowed: false, code: 'empty', files: 0, bytes: 0, leftOut: [], unsure: UNSURE(30) } } }) }, async (d) => {
    await d.open(); await d.press('[data-project="garden"]'); d.says(/Nothing comes in yet/); assert.equal(ticks(d).length, 12); assert.equal(d.q('[data-mine-all]').textContent, 'Show all 30');
    await d.setValue(d.q('[data-unsure] input[type="search"]'), 'S-29'); assert.deepEqual(ticks(d), [['notes-29.md', false]]);
    await d.setValue(d.q('[data-unsure] input[type="search"]'), 'nope'); d.says(/No file has this in its name/);
    await d.setValue(d.q('[data-unsure] input[type="search"]'), ''); await d.press('[data-mine-all]'); assert.equal(ticks(d).length, 30);
    await tick(d, 'notes-30.md'); await d.settle(80); d.says(/1 file comes in/); assert.ok(d.q('[data-bring-in]'));
  });
});
test('an assistant outside is allowed only after the end of the words was in view, with the real times; Decline always works', async () => {
  await sheet({ s: foldersServer({ goesTo: CLOUD }) }, async (d) => {
    const { HOLD } = await d.ssr('/src/v2/components/use-seen.ts'); const { ARM } = await d.ssr('/src/v2/lib/answer-guard.ts');
    const was = [HOLD.ms, ARM.ms, globalThis.IntersectionObserver]; HOLD.ms = 150; ARM.ms = 500; const seers = [];
    globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe(el) { seers.push([this, el]); this.cb([{ target: el, isIntersecting: false }]); } unobserve() {} disconnect() {} };
    try {
      await d.open(); await d.press('[data-project="garden"]'); await d.settle(700);
      const allow = () => d.q('[data-answer="approve"]');
      assert.equal(allow().disabled, true); assert.ok(d.q('[data-question-more]'), 'and it says that it goes on'); assert.equal(d.q('[data-answer="deny"]').disabled, false);
      await d.act(async () => { for (const [o, el] of seers) if (el.hasAttribute('data-request-end') || el.hasAttribute('data-request-start')) o.cb([{ target: el, isIntersecting: true }]); }); await d.settle(400);
      assert.equal(allow().disabled, false); await d.click(allow()); await d.settle(60); assert.equal(d.calls('POST', /folders$/).length, 0, 'a press in the moment it came to life counts for nothing');
      await d.settle(600); await d.click(allow()); await d.settle(100); assert.equal(d.calls('POST', /folders$/)[0].body.cloudOk, true);
    } finally { [HOLD.ms, ARM.ms, globalThis.IntersectionObserver] = was; }
  });
});

test('a folder’s own files: the button only where that folder says that it can, with what stays out before it; when the server still says no, that is said', async () => {
  const none = { import: true, empty: true, refresh: false, rename: false, remove: false };
  await sheet({ s: foldersServer({ can: none, folders: [folder({}), folder({ id: 'f_2', name: 'Not now', can: { download: false } })] }) }, async (d) => { await d.open(); assert.equal(d.q('[data-more]'), null, 'an older server, or one that says no: nothing behind the dots'); });
  const s = foldersServer({ can: none, folders: [folder({ can: { download: true } })], zip: { leftOut: [{ reason: 'link', count: 1, names: ['photos/latest'] }] } });
  await sheet({ s }, async (d) => {
    await d.open(); await d.press('[data-more="f_1"]'); await d.settle(60);
    const box = d.q('[data-folder-files]'); assert.match(box.textContent, /^Download: 42 files, 17\d(\.\d)? ?kBNot in the download:A link to somewhere else: photos\/latestDownload$/i); assert.equal(d.calls('GET', /files$/).length, 0);
    s.refuse.zip = { status: 409, body: { error: 'Made-up words.', code: 'busy' } }; await d.press('[data-result-files]'); await d.settle(60); assert.match(d.q('[data-folder-files] [role="alert"]').textContent, /Something else is at work right now/);
    const names = []; const was = [URL.createObjectURL, URL.revokeObjectURL, d.w.HTMLAnchorElement.prototype.click]; URL.createObjectURL = () => 'blob:x'; URL.revokeObjectURL = () => undefined; d.w.HTMLAnchorElement.prototype.click = function () { names.push(this.download); };
    try { await d.press('[data-result-files]'); await d.settle(60); } finally { [URL.createObjectURL, URL.revokeObjectURL, d.w.HTMLAnchorElement.prototype.click] = was; }
    assert.deepEqual(names, ['Garden plan.zip']); assert.equal(d.q('[data-folder-files] [role="alert"]'), null);
  });
  const closed = foldersServer({ can: none, folders: [folder({ closed: 'protected', can: { download: true } })] });
  await sheet({ s: closed }, async (d) => { await d.open(); await d.press('[data-more="f_1"]'); assert.equal(d.q('[data-folder-files]'), null); });
});
test('an assistant outside is not allowed on the end of the words alone: their beginning must have been in view too', async () => {
  await sheet({ s: foldersServer({ goesTo: CLOUD }) }, async (d) => {
    const was = globalThis.IntersectionObserver; const seers = [];
    globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe(el) { seers.push([this, el]); this.cb([{ target: el, isIntersecting: el.hasAttribute('data-request-end') }]); } unobserve() {} disconnect() {} };
    try {
      await d.open(); await d.press('[data-project="garden"]'); await d.settle(60);
      const allow = () => d.q('[data-answer="approve"]'); assert.equal(allow().disabled, true); assert.equal(d.q('[data-question-more]').textContent, 'It begins further up');
      await d.act(async () => { for (const [o, el] of seers) if (el.hasAttribute('data-request-start')) o.cb([{ target: el, isIntersecting: true }]); }); await d.settle(60); assert.equal(allow().disabled, false);
    } finally { globalThis.IntersectionObserver = was; }
  });
});
