'use strict';
// Parity row E6 (docs/qa/v2-parity-matrix-2026-11-29.md): the Diary as Markdown files in v2: a tree read one folder at a time, open /
// edit / save with the version it read (a stale version is a conflict and nothing is replaced), new file, rename or move, Trash with
// Restore, wikilinks and the linked-notes lists, import and export. Pure rules in src/v2/lib/diary-files-model.ts; the screen is jsdom
// through Vite SSR against an in-memory Diary (not a real browser: no real layout, focus rings, downloads or file chooser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { world } = require('./v2-diary-world.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const model = () => server.ssrLoadModule('/src/v2/lib/diary-files-model.ts');

const LEAK = /\/api\/|HTTP \d|\bboom\b|diaryUnavailable|storageLoginRejected|TypeError/;

async function open(d, hash = '#/diary/files') {
  (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
  d.w.sessionStorage.clear();
  const { DiarySurface } = await d.ssr('/src/v2/surfaces/Diary.tsx');
  await d.mount(d.React.createElement(DiarySurface));
  await d.settle(120);
}
const button = (d, text) => d.qa('button').find((b) => b.textContent.trim() === text);
const row = (d, name) => d.qa('nav[aria-label="Diary files"] button').find((b) => b.textContent.trim() === name);
const inDialog = (d, text) => d.qa('[role=alertdialog] button, [role=dialog] button').find((b) => b.textContent.trim() === text);
const editor = (d) => d.q('textarea[aria-label="Markdown text"]');
const reads = (d, p) => d.requests.filter((r) => r.url === `/api/diary/files?path=${encodeURIComponent(p)}`).length;
const puts = (d) => d.requests.filter((r) => r.url === '/api/diary/file' && r.method === 'PUT');
const posts = (d, action) => d.requests.filter((r) => r.url === '/api/diary/workspace-trash' && r.method === 'POST' && (!action || r.body.action === action));
async function openFile(d, ...names) { for (const n of names) { await d.click(row(d, n)); await d.settle(120); } }

// ── 1. Pure rules ──────────────────────────────────────────────────────────────────────────

test('a typed name becomes a safe Markdown path inside the folder, and a bad one says what to change', async () => {
  const m = await model();
  assert.deepEqual(m.checkNewPath('', 'Garden plan'), { ok: true, path: 'Garden plan.md' });
  assert.deepEqual(m.checkNewPath('Notes', 'Trip'), { ok: true, path: 'Notes/Trip.md' });
  assert.deepEqual(m.checkNewPath('Notes', 'Plans/Trip.MD'), { ok: true, path: 'Notes/Plans/Trip.MD' });
  assert.deepEqual(m.checkNewPath('Notes', '/Top level'), { ok: true, path: 'Top level.md' }, 'a leading slash starts from the top');
  for (const [bad, why] of [['', /Type a name/], ['.hidden', /start with a dot/], ['a\\b', /backslashes/], ['a//b', /needs a name/], ['x'.repeat(600), /too long/], ['bad\u0001name', /backslashes|Use letters/], ['.md', /needs a name/]]) {
    const r = m.checkNewPath('', bad);
    assert.equal(r.ok, false, JSON.stringify(bad));
    assert.match(r.message, why);
  }
  assert.equal(m.newFileText('Notes/Garden plan.md'), '# Garden plan\n\n');
});

test('folders sort first; dirty ignores trailing space; drafts are kept per account and path and never throw', async () => {
  const m = await model();
  assert.deepEqual(m.sortRows([{ path: 'b.md', name: 'b.md', isDir: false }, { path: 'Z', name: 'Z', isDir: true }, { path: 'a.md', name: 'a.md', isDir: false }, { path: 'A', name: 'A', isDir: true }]).map((r) => r.name), ['A', 'Z', 'a.md', 'b.md']);
  assert.equal(m.isFileDirty('Hi\n', 'Hi'), false);
  assert.equal(m.isFileDirty(null, ''), false, 'a file that does not exist yet and an empty box is not unsaved');
  assert.equal(m.isFileDirty(null, 'x'), true);
  assert.equal(m.isFileDirty('a', 'a b'), true);
  const data = new Map();
  const store = { getItem: (k) => (data.has(k) ? data.get(k) : null), setItem: (k, v) => data.set(k, v), removeItem: (k) => data.delete(k), key: (i) => [...data.keys()][i] ?? null, get length() { return data.size; } };
  m.writeFileDraft(store, 'u1', 'Notes/A.md', { text: 'x', version: 'v2' });
  m.writeFileDraft(store, 'u2', 'Notes/B.md', { text: 'y', version: null });
  assert.deepEqual(m.readFileDraft(store, 'u1', 'Notes/A.md'), { text: 'x', version: 'v2' });
  assert.deepEqual(m.listFileDraftPaths(store, 'u1'), ['Notes/A.md'], 'another account’s draft is not listed');
  m.writeFileDraft(store, 'u1', 'Notes/A.md', null);
  assert.deepEqual(m.listFileDraftPaths(store, 'u1'), []);
  assert.doesNotThrow(() => m.writeFileDraft({ setItem() { throw new Error('full'); }, removeItem() { throw new Error('off'); } }, 'u1', 'x.md', { text: 'x', version: null }));
});

test('save failures say file, not day or entry, and a conflict is still a conflict', async () => {
  const m = await model();
  const { saveFailure } = await server.ssrLoadModule('/src/v2/lib/diary-model.ts');
  const conflict = m.fileSaveFailure(saveFailure(Object.assign(new Error('x'), { status: 409 })));
  assert.equal(conflict.kind, 'conflict');
  assert.match(conflict.message, /This file was changed somewhere else/);
  const unsure = m.fileSaveFailure(saveFailure(Object.assign(new Error('x'), { code: 'diaryUnavailable', write: true })));
  assert.equal(unsure.kind, 'unsure');
  assert.match(unsure.message, /Reload this file to check/);
  assert.match(m.fileSaveFailure(saveFailure(new TypeError('Failed to fetch'))).message, /^Could not save this file\./);
  assert.match(m.moveConsequence('A.md', 'B.md'), /copied to “B\.md”.*old file goes to Trash.*restore it/);
});

test('linked notes: links out come from the text, links in from the scan, and both ways is both', async () => {
  const m = await model();
  const text = 'See [[Garden plan]] and [Ideas](../Notes/Ideas.md) and ![[figure.png]].';
  const out = m.linkedNotes({ path: 'Entries/2026-11-20.md', text, backlinks: [] });
  assert.deepEqual(out.out.sort(), ['Garden plan.md', 'Notes/Ideas.md'].sort());
  const both = m.linkedNotes({ path: 'Entries/2026-11-20.md', text, backlinks: ['Garden plan.md', 'Notes/Other.md'] });
  assert.deepEqual(both.both, ['Garden plan.md']);
  assert.deepEqual(both.in, ['Notes/Other.md']);
  const known = new Set(['Garden plan.md']);
  assert.equal(m.resolveWikiLink({ from: 'x.md', target: 'Garden plan', known, listing: false }), 'Garden plan.md');
  assert.equal(m.resolveWikiLink({ from: 'x.md', target: 'Nope', known, listing: false }), undefined, 'a link to nothing is plain text');
  assert.equal(m.resolveWikiLink({ from: 'x.md', target: '', known, listing: false }), undefined);
});

// ── 2. The screen ──────────────────────────────────────────────────────────────────────────

test('the tree shows folders first and reads a folder only when it is opened', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    const names = d.qa('nav[aria-label="Diary files"] ul[aria-label="Folders and files"] > li > button').map((b) => b.textContent.trim());
    assert.deepEqual(names, ['Entries', 'Notes', 'Garden plan.md']);
    assert.equal(reads(d, 'Notes'), 0, 'a folder nobody opened is not read');
    await d.click(row(d, 'Notes'));
    await d.settle(100);
    assert.equal(reads(d, 'Notes'), 1);
    assert.ok(row(d, 'Ideas.md') && row(d, 'Reading list.md'));
    assert.equal(row(d, 'Notes').getAttribute('aria-expanded'), 'true');
    assert.equal(d.requests.filter((r) => r.url.startsWith('/api/admin/')).length, 0, 'a member never asks an administrator route');
  });
});

test('a long folder shows a hundred rows and then more on request', async () => {
  const w = world();
  for (let i = 1; i <= 150; i++) w.st.files[`Archive/n${String(i).padStart(3, '0')}.md`] = { content: `# n${i}\n`, version: 'v1' };
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await d.click(row(d, 'Archive'));
    await d.settle(100);
    const inArchive = () => d.qa('nav[aria-label="Diary files"] button').filter((b) => /^n\d{3}\.md$/.test(b.textContent.trim())).length;
    assert.equal(inArchive(), 100);
    await d.click(button(d, 'Show 50 more (50 not shown)'));
    assert.equal(inArchive(), 150);
  });
});

test('open, edit and save: the save carries the version it read, and the saved state shows', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    assert.match(editor(d).value, /Plant beans/);
    assert.equal(button(d, 'Save file').disabled, true, 'nothing to save yet');
    await d.setValue(editor(d), '# Garden plan\n\nPlant beans and peas.\n');
    assert.match(d.text(), /Not saved yet\./);
    assert.ok(d.w.sessionStorage.getItem('noevia.v2.diary.filedraft:u1:Garden plan.md'), 'the unsaved text is kept in this tab');
    await d.click(button(d, 'Save file'));
    await d.settle(100);
    assert.deepEqual(puts(d).map((r) => [r.body.path, r.body.version]), [['Garden plan.md', 'v1']]);
    assert.match(d.text(), /Saved\./);
    assert.equal(d.w.sessionStorage.getItem('noevia.v2.diary.filedraft:u1:Garden plan.md'), null, 'saved: no draft left');
    assert.equal(w.st.files['Garden plan.md'].content, '# Garden plan\n\nPlant beans and peas.\n');
  });
});

test('conflict: a file changed elsewhere is not overwritten; use the saved one or keep mine, each asks first', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.setValue(editor(d), 'My version of the plan.\n');
    w.st.counter += 1; w.st.files['Garden plan.md'] = { content: 'Someone else changed it.\n', version: `v${w.st.counter}` };
    await d.click(button(d, 'Save file'));
    await d.settle(120);
    assert.match(d.q('[role=alert]').textContent, /This file was changed somewhere else/);
    assert.equal(w.st.files['Garden plan.md'].content, 'Someone else changed it.\n', 'nothing was replaced');
    assert.equal(editor(d).value, 'My version of the plan.\n', 'the text is still in the box');
    assert.match(d.text(), /What is saved now/);
    assert.equal(button(d, 'Save file').disabled, true, 'saving is held until the person chooses');
    // Keep mine: asks first, then writes with the version it just read.
    await d.click(button(d, 'Keep mine and replace it'));
    assert.match(d.q('[role=alertdialog]').textContent, /replaced by the text in the box\. It cannot be brought back/);
    await d.click(inDialog(d, 'Keep editing'));
    assert.equal(puts(d).length, 1, 'cancel changes nothing');
    await d.click(button(d, 'Keep mine and replace it'));
    await d.click(inDialog(d, 'Replace it'));
    await d.settle(120);
    assert.equal(w.st.files['Garden plan.md'].content, 'My version of the plan.\n');
    assert.equal(puts(d).length, 2);
  });
});

test('conflict: Use the saved version replaces the box only after asking', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.setValue(editor(d), 'Mine.\n');
    w.st.counter += 1; w.st.files['Garden plan.md'] = { content: 'Theirs.\n', version: `v${w.st.counter}` };
    await d.click(button(d, 'Save file'));
    await d.settle(120);
    await d.click(button(d, 'Use the saved version'));
    assert.match(d.q('[role=alertdialog]').textContent, /Your text in the box is replaced/);
    assert.equal(editor(d).value, 'Mine.\n', 'not yet');
    await d.click(inDialog(d, 'Use saved version'));
    await d.settle(60);
    assert.equal(editor(d).value, 'Theirs.\n');
    assert.equal(puts(d).length, 1);
  });
});

test('a failed save keeps the text and says so in plain words', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.setValue(editor(d), 'Changed.\n');
    w.st.failNextWrite = 'unavailable';
    await d.click(button(d, 'Save file'));
    await d.settle(100);
    const alert = d.q('[role=alert]').textContent;
    assert.match(alert, /your last change may not have been saved\. Your text is still here/, 'a write that timed out may have landed: it says so and offers a reload');
    assert.doesNotMatch(alert, LEAK);
    assert.equal(editor(d).value, 'Changed.\n');
    await d.click(button(d, 'Save file'));
    await d.settle(100);
    assert.equal(w.st.files['Garden plan.md'].content, 'Changed.\n', 'trying again works');
  });
});

test('unsaved text is never lost: leaving a file asks first, and the text comes back on return', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.setValue(editor(d), 'Half written.\n');
    await d.click(row(d, 'Notes'));
    await d.settle(100);
    await d.click(row(d, 'Ideas.md'));
    assert.match(d.q('[role=alertdialog]').textContent, /Your unsaved text stays in this tab/);
    await d.click(inDialog(d, 'Keep editing'));
    assert.equal(editor(d).value, 'Half written.\n', 'still here');
    await d.click(row(d, 'Ideas.md'));
    await d.click(inDialog(d, 'Leave it for now'));
    await d.settle(120);
    assert.match(editor(d).value, /idea|Ideas/i);
    assert.match(d.text(), /You also have unsaved text in: Garden plan\.md/);
    await d.click(row(d, 'Garden plan.md'));
    await d.settle(120);
    assert.equal(editor(d).value, 'Half written.\n');
    assert.match(d.text(), /Your unsaved text from earlier is back/);
  });
});

test('a new file is made once, never over an existing one', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await d.click(button(d, 'New file'));
    const input = d.q('#diary-new-name');
    await d.setValue(input, '.secret');
    assert.match(d.q('[role=dialog]').textContent, /A name cannot start with a dot/);
    assert.equal(button(d, 'Make the file').disabled, true);
    await d.setValue(input, 'Garden plan');
    await d.click(button(d, 'Make the file'));
    await d.settle(100);
    assert.match(d.q('[role=dialog] [role=alert]').textContent, /A file with that name already exists/);
    assert.equal(puts(d).length, 0, 'nothing was written over it');
    await d.setValue(input, 'Plans/Trip');
    assert.match(d.q('[role=dialog]').textContent, /It will be saved as “Plans\/Trip\.md”/);
    await d.click(button(d, 'Make the file'));
    await d.settle(150);
    assert.deepEqual(puts(d).map((r) => [r.body.path, r.body.version, r.body.content]), [['Plans/Trip.md', null, '# Trip\n\n']]);
    assert.ok(row(d, 'Plans'), 'the new folder shows in the tree');
    assert.match(editor(d).value, /# Trip/, 'and the file is open');
  });
});

test('Move to Trash asks with the consequence, then moves it; Trash lists it and Restore brings it back', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.click(button(d, 'Move to Trash'));
    assert.match(d.q('[role=alertdialog]').textContent, /You can restore it from Trash while nothing else is at its original name/);
    await d.click(inDialog(d, 'Keep the file'));
    assert.equal(posts(d).length, 0, 'cancel moves nothing');
    await d.click(button(d, 'Move to Trash'));
    await d.click(inDialog(d, 'Move to Trash'));
    await d.settle(150);
    const sent = posts(d, 'trash');
    assert.equal(sent.length, 1);
    assert.deepEqual([sent[0].body.path, sent[0].body.version], ['Garden plan.md', 'v1']);
    assert.ok(sent[0].body.id, 'the move carries an id so a retry cannot move two things');
    assert.equal(row(d, 'Garden plan.md'), undefined, 'gone from the tree');
    assert.match(d.text(), /Moved “Garden plan\.md” to Trash/);
    await d.click(button(d, 'Trash'));
    await d.settle(100);
    assert.match(d.q('[role=dialog]').textContent, /Garden plan\.md/);
    await d.click(d.qa('[role=dialog] button').find((b) => b.getAttribute('aria-label') === 'Restore Garden plan.md'));
    await d.settle(150);
    assert.equal(posts(d, 'restore').length, 1);
    assert.ok(w.st.files['Garden plan.md'], 'the file is back');
    assert.match(d.q('[role=dialog]').textContent, /Restored “Garden plan\.md”/);
  });
});

test('Trash and Rename say what is wrong when the Diary is not in Noevia’s own storage', async () => {
  const w = world({ storage: { mode: 'legacy', backup: 'not_configured', lastBackedUp: null } });
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    assert.equal(button(d, 'Move to Trash').disabled, true);
    assert.equal(button(d, 'Rename or move').disabled, true);
    assert.match(d.text(), /Renaming and deleting work once your Diary is saved in Noevia’s own storage/);
    await d.click(button(d, 'Trash'));
    await d.settle(60);
    assert.match(d.q('[role=dialog]').textContent, /Trash works once your Diary is saved in Noevia’s own storage/);
    assert.equal(w.requests, undefined);
    assert.equal(d.requests.filter((r) => r.url.startsWith('/api/diary/workspace-trash')).length, 0, 'no Trash request is made');
  });
});

test('a failed move to Trash shows a fixed sentence, never the server’s words', async () => {
  const w = world({ trashFails: true });
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.click(button(d, 'Move to Trash'));
    await d.click(inDialog(d, 'Move to Trash'));
    await d.settle(120);
    const alert = d.q('[role=alert]').textContent;
    assert.match(alert, /Could not move this file to Trash\. Nothing was changed/);
    assert.doesNotMatch(alert, LEAK);
    assert.ok(w.st.files['Garden plan.md'], 'the file is still there');
  });
});

test('rename copies to the new name, then moves the old file to Trash; it never writes over a name that is taken', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.click(button(d, 'Rename or move'));
    const input = d.q('#diary-move-to');
    await d.setValue(input, 'Notes/Ideas');
    await d.click(d.qa('[role=dialog] button').find((b) => b.textContent.trim() === 'Rename'));
    await d.settle(100);
    assert.match(d.q('[role=dialog] [role=alert]').textContent, /already exists/);
    assert.equal(puts(d).length, 0);
    await d.setValue(input, 'Plans/Veg garden');
    assert.match(d.q('[role=dialog]').textContent, /“Garden plan\.md” is copied to “Plans\/Veg garden\.md”, and the old file goes to Trash/);
    await d.click(d.qa('[role=dialog] button').find((b) => b.textContent.trim() === 'Rename'));
    await d.settle(200);
    assert.deepEqual(puts(d).map((r) => [r.body.path, r.body.version]), [['Plans/Veg garden.md', null]], 'copy first, as a new file');
    assert.equal(posts(d, 'trash')[0].body.path, 'Garden plan.md', 'then the old one to Trash');
    assert.ok(w.st.files['Plans/Veg garden.md'] && !w.st.files['Garden plan.md']);
    assert.match(d.text(), /Renamed to “Plans\/Veg garden\.md”\. The old file “Garden plan\.md” is in Trash/);
    assert.match(editor(d).value, /Plant beans/, 'the new file is open');
  });
});

test('if the old file cannot go to Trash after the copy, nothing is lost and the person is told both exist', async () => {
  const w = world({ trashFails: true });
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    await d.click(button(d, 'Rename or move'));
    await d.setValue(d.q('#diary-move-to'), 'Moved plan');
    await d.click(d.qa('[role=dialog] button').find((b) => b.textContent.trim() === 'Rename'));
    await d.settle(200);
    assert.ok(w.st.files['Moved plan.md'] && w.st.files['Garden plan.md'], 'both exist');
    assert.match(d.q('[role=alert]').textContent, /Both exist now/);
  });
});

test('wikilinks: a [[link]] in the preview opens the note it names; a link to nothing is plain text', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Entries', '2026-11-20.md');
    await d.click(button(d, 'Preview'));
    await d.settle(60);
    const link = d.qa('[role=group][aria-label="View"] ~ div a, [role=group][aria-label="View"] ~ div button').find((n) => /Garden plan/.test(n.textContent));
    assert.ok(link, 'the [[Garden plan]] link is a link');
    await d.click(link);
    await d.settle(150);
    assert.match(editor(d).value, /# Garden plan/);
  });
});

test('linked notes: shows where the open note links to, and finds the notes that link here on request', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await openFile(d, 'Garden plan.md');
    const panel = () => d.q('section[aria-label="Linked notes"]').textContent;
    assert.match(panel(), /This note links to/);
    assert.match(panel(), /2026-11-20/, 'its [[link]] to the entry');
    assert.doesNotMatch(panel(), /Linked from/, 'nothing scanned yet');
    await d.click(button(d, 'Find notes that link here'));
    await d.settle(400);
    assert.match(panel(), /Linked from|Links both ways/);
    assert.match(panel(), /Ideas/, 'Notes/Ideas links here');
    assert.match(panel(), /Look again/);
  });
});

test('export downloads a ZIP; a failure says a fixed sentence', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    d.w.URL.createObjectURL = () => 'blob:x'; d.w.URL.revokeObjectURL = () => {};
    global.URL.createObjectURL = () => 'blob:x'; global.URL.revokeObjectURL = () => {};
    d.w.HTMLAnchorElement.prototype.click = function () { d.w.__downloaded = this.download; };
    await d.click(button(d, 'Import or export'));
    await d.click(button(d, 'Download a ZIP'));
    await d.settle(150);
    assert.equal(d.requests.filter((r) => r.url === '/api/diary/workspace-export').length, 1);
    assert.equal(d.w.__downloaded, 'noevia-diary.zip');
    assert.match(d.q('[role=dialog]').textContent, /The download is ready/);
    w.st.exportFails = true;
    await d.click(button(d, 'Download a ZIP'));
    await d.settle(150);
    const alert = d.q('[role=dialog] [role=alert]').textContent;
    assert.match(alert, /Could not export your Diary\. Nothing was changed/);
    assert.doesNotMatch(alert, LEAK);
  });
});

test('import: the ZIP is looked at first, a taken folder name blocks it, and applying asks first', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    await d.click(button(d, 'Import or export'));
    const pick = d.q('#diary-zip');
    const file = new d.w.File(['PK-synthetic'], 'diary.zip', { type: 'application/zip' });
    Object.defineProperty(pick, 'files', { value: [file], configurable: true });
    await d.act(async () => { pick.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
    assert.equal(button(d, 'Check the ZIP').disabled, true, 'a folder name is needed first');
    await d.setValue(d.q('#diary-zip-name'), 'Old notes');
    await d.click(button(d, 'Check the ZIP'));
    await d.settle(150);
    assert.deepEqual(w.st.importZipCalls.map((c) => c.action), ['preview'], 'looking adds nothing');
    assert.match(d.q('[role=dialog]').textContent, /Imports\/Old notes/);
    assert.match(d.q('[role=dialog]').textContent, /2 files · 1 folder · 640 bytes/);
    await d.click(button(d, 'Import into the new folder'));
    assert.match(d.q('[role=alertdialog]').textContent, /Nothing already in your Diary is changed/);
    await d.click(inDialog(d, 'Not now'));
    assert.deepEqual(w.st.importZipCalls.map((c) => c.action), ['preview'], 'cancel imports nothing');
    await d.click(button(d, 'Import into the new folder'));
    await d.click(inDialog(d, 'Import'));
    await d.settle(150);
    assert.deepEqual(w.st.importZipCalls.map((c) => c.action), ['preview', 'apply']);
    assert.equal(w.st.importZipCalls[1].fingerprint, 'zfp', 'the import carries the fingerprint it looked at');
    assert.match(d.q('[role=dialog]').textContent, /Imported 2 files into “Imports\/Old notes”/);
  });
});

test('import and file reads that fail show fixed plain sentences', async () => {
  const w = world({ importZipFails: true, listFails: true });
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    const alert0 = d.qa('[role=alert]').map((n) => n.textContent).join(' ');
    assert.match(alert0, /Could not read this folder right now/);
    assert.doesNotMatch(alert0, LEAK);
    await d.click(button(d, 'Import or export'));
    const pick = d.q('#diary-zip');
    Object.defineProperty(pick, 'files', { value: [new d.w.File(['x'], 'a.zip')], configurable: true });
    await d.act(async () => { pick.dispatchEvent(new d.w.Event('change', { bubbles: true })); });
    await d.setValue(d.q('#diary-zip-name'), 'X');
    await d.click(button(d, 'Check the ZIP'));
    await d.settle(120);
    const alert = d.q('[role=dialog] [role=alert]').textContent;
    assert.match(alert, /Could not check that ZIP\. Nothing was imported/);
    assert.doesNotMatch(alert, LEAK);
  });
});

test('coming back to the window reads the folders again (nothing polls)', async () => {
  const w = world();
  await withDom(server, { role: 'member', hash: '#/diary/files', handler: w.handler }, async (d) => {
    await open(d);
    const before = reads(d, '');
    await d.settle(400);
    assert.equal(reads(d, ''), before, 'no timer re-reads');
    w.st.files['New outside.md'] = { content: 'x', version: 'v1' };
    await d.act(async () => { d.w.dispatchEvent(new d.w.Event('focus')); });
    await d.settle(100);
    assert.ok(reads(d, '') > before);
    assert.ok(row(d, 'New outside.md'), 'a file made elsewhere shows up');
  });
});

test('the file screens hold no classic links, no polling timers and no logging of file text', async () => {
  const fs = require('node:fs');
  const path = require('node:path');
  const dir = path.join(__dirname, '..', '..', 'src', 'v2', 'surfaces');
  for (const f of ['DiaryFiles.tsx', 'DiaryFileEditor.tsx', 'DiaryTrash.tsx', 'DiaryTransfer.tsx', 'DiaryLinks.tsx', 'DiaryStorage.tsx']) {
    const src = fs.readFileSync(path.join(dir, f), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
    assert.doesNotMatch(src, /console\.(log|info|warn|error|debug)/, `${f} logs`);
    assert.doesNotMatch(src, /href="\/(diary|settings)/, `${f} links to a classic page`);
    assert.doesNotMatch(src, /setInterval/, `${f} polls on a timer`);
  }
});

test('a link to another Diary file is styled as a link in v2 (the class classic styled is not loaded in v2)', async () => {
  const fs = require('node:fs');
  const css = fs.readFileSync(require('node:path').join(__dirname, '..', '..', 'src', 'v2', 'markdown.css'), 'utf8');
  assert.match(css, /\.markdown-preview \.diary-markdown-link\b/);
  assert.match(css, /\.markdown-preview \.diary-markdown-link-missing\b/);
});
