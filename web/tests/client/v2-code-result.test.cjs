'use strict';
// What he can do with a finished task's work: "Download" and "Take into the folder" (surfaces/CodeResult.tsx). Made-up server: qa/code-folders-stub.cjs.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, json } = require('./v2-dom-harness.cjs');
const { openCode, count } = require('./v2-project-world.cjs');
const { task, LINES, codeServer } = require('./v2-code-fixtures.cjs');
const { foldersServer, folder } = require('../../qa/code-folders-stub.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const OWN = 'f_00000000000000000000000000000001';
// Never `equal` with an element: when that fails, the whole page is written out, and the memory goes with it.
const APART = { state: 'apart', canTake: true, code: null, head: 'b' };
async function done({ lies = APART, changes = LINES, over = {}, task: made = {}, inView = true, role = 'admin' } = {}, fn) {
  const s = foldersServer({ folders: [folder({ id: OWN, name: 'Garden plan' })] }); const c = codeServer(); s.changes = changes; Object.assign(s, over);
  s.tasks.push({ ...task({ id: 'o1', status: 'completed', result: { tools: 2 }, ...made }), in: OWN, lies });
  const routes = (rel, m, b) => { const r = s.taskRoutes(rel, m, b) ?? s.routes(rel, m, b); return r ? json(r.body, r.status) : c.routes(rel, m, b); };
  return openCode(server, { role, flags: { codeHarness: true }, hash: '#/code/task/o1', folder: OWN, routes, inView }, (d) => fn({ ...d, s, take: () => d.q('[data-result-take]'), files: () => d.q('[data-result-files]'), lies: () => d.q('[data-work-lies]')?.textContent }));
}
test('a server that says nothing about it, a task that changed nothing, and a member: no button', async () => {
  for (const o of [{ lies: null }, { lies: { state: 'none' } }, { lies: { state: 'something new', canTake: true } }]) await done(o, (d) => { assert.ok(!d.take(), JSON.stringify(o)); assert.ok(!d.files()); });
});
test('taken into the folder: exactly the version whose lines he saw; then it says so and the button is gone', async () => {
  await done({}, async (d) => {
    assert.match(d.lies(), /kept on its own copy/); assert.equal(d.files().textContent, 'Download'); assert.match(d.q('[data-result-size]').textContent, /^Download: 1 file, 1\.8 ?kB$/i); assert.equal(d.take().textContent, 'Take into the folder');
    await d.click(d.take()); await d.settle(150);
    assert.deepEqual(d.s.taken, [{ task: 'o1', head: 'b' }]); assert.equal(d.lies(), 'This work is in the folder. The next task starts with it.'); assert.ok(!d.take()); assert.ok(d.files(), 'the files are still his');
  });
});
test('not before the end of the lines was in view, and never when some are missing or were not read', async () => {
  await done({ inView: false }, async (d) => {
    assert.equal(d.take().disabled, true); assert.ok(d.q('[data-question-more]')); assert.equal(d.files().disabled, false);
    await d.reveal(); await d.settle(60); assert.equal(d.take().disabled, false);
  });
  await done({ changes: { ...LINES, truncated: true } }, async (d) => { assert.ok(!d.take()); assert.match(d.q('[data-code-result]').textContent, /Not all changed lines are shown here/); assert.ok(d.files()); });
  await done({ changes: { available: false, code: 'gone' } }, async (d) => { assert.ok(!d.take()); assert.match(d.q('[data-code-result]').textContent, /could not be read/); });
});
test('the folder moved on, or he saw another version: said in words, and nothing is taken', async () => {
  await done({ lies: { state: 'apart', canTake: false, code: 'moved' } }, async (d) => { assert.ok(!d.take()); assert.match(d.q('[data-code-result]').textContent, /The folder has changed since this task began/); });
  await done({}, async (d) => { d.s.tasks[0].lies = { ...APART, head: 'c' }; await d.click(d.take()); await d.settle(120); assert.equal(d.s.taken.length, 0); assert.equal(count(d.requests, /o1\/changes$/), 2, 'the lines are read again'); assert.match(d.q('[data-code-result] [role="alert"]').textContent, /no longer the version you saw/); });
});
test('the files come as one zip under the folder’s name', async () => {
  await done({}, async (d) => {
    const saved = []; const was = [URL.createObjectURL, URL.revokeObjectURL]; URL.createObjectURL = (b) => { saved.push(b); return 'blob:x'; }; URL.revokeObjectURL = () => undefined;
    const names = []; const click = d.w.HTMLAnchorElement.prototype.click; d.w.HTMLAnchorElement.prototype.click = function () { names.push(this.download); };
    try { await d.click(d.files()); await d.settle(80); } finally { [URL.createObjectURL, URL.revokeObjectURL] = was; d.w.HTMLAnchorElement.prototype.click = click; }
    assert.equal(count(d.requests, /tasks\/o1\/files$/), 1); assert.equal(saved.length, 1); assert.deepEqual(names, ['Garden plan.zip']);
  });
});

test('what is not in the download is said before he presses; one that is too large has no button', async () => {
  await done({ over: { about: { leftOut: [{ reason: 'link', count: 1, names: ['bin/x'] }, { reason: 'git', count: 5, names: ['.gitattributes', 'a/.gitignore', 'b/.gitignore', 'c/.gitignore'] }], deleted: { count: 1, names: ['old.md'] } } } }, async (d) => {
    const about = d.q('[data-result-about]'); assert.match(about.textContent, /^Not in the download:A link to somewhere else: bin\/xBelongs to git itself: \.gitattributes, a\/\.gitignore, b\/\.gitignore and 2 moreDeleted by the task: old\.md$/);
    assert.ok(about.compareDocumentPosition(d.files()) & 4, 'before the button'); assert.equal(count(d.requests, /files$/), 0);
  });
  await done({ over: { about: { allowed: false, code: 'too_large' } } }, async (d) => { assert.ok(!d.files()); assert.match(d.q('[data-code-result]').textContent, /too large to download here/); assert.ok(d.take(), 'taking it in is another matter'); });
});
const patch = (name, n) => `diff --git a/${name} b/${name}\n@@ -0,0 +1,${n} @@\n${Array.from({ length: n }, (_, i) => `+${name} ${i + 1}`).join('\n')}`;
const CUT = { available: true, baseSha: 'a', headSha: 'b', truncated: true, files: [{ path: 'one.md', patch: patch('one.md', 2), truncated: false }, { path: 'two.md', patch: patch('two.md', 3), truncated: true }] };
const PIECES = [['one.md', 2], ['two.md', 9], ['three.md', 4]].map(([path, n]) => ({ path, patch: patch(path, n) }));
test('the lines that were cut off come in pieces, files that were not listed too; only then can the work be taken', async () => {
  await done({ changes: CUT, over: { pieces: PIECES } }, async (d) => {
    assert.ok(!d.take()); await d.click(d.q('[data-result-rest]')); await d.settle(300);
    const lines = d.qa('[data-changes] .code-text').map((x) => x.textContent); assert.equal(lines.length, 15); assert.deepEqual([lines[10], lines.at(-1)], ['two.md 9', 'three.md 4']);
    assert.ok(!d.q('[data-result-rest]')); await d.click(d.take()); await d.settle(120); assert.equal(d.s.taken.length, 1);
  });
});
test('a rest that can’t be read whole gives no button: another version, a piece missing, or too long for a page', async () => {
  const { MOST, readWhole } = await server.ssrLoadModule('/src/v2/data/code-whole.ts');
  for (const [over, re] of [[{ pieces: PIECES.slice(0, 1) }, /could not be read/], [{ pieces: [PIECES[0], { ...PIECES[1], path: 'other.md' }, PIECES[2]] }, /no longer the version/]]) {
    await done({ changes: CUT, over }, async (d) => { await d.click(d.q('[data-result-rest]')); await d.settle(200); assert.ok(!d.take()); assert.match(d.q('[data-code-result] [role="alert"]').textContent, re); });
  }
  const was = MOST.chars; MOST.chars = 60;
  try { await done({ changes: CUT, over: { pieces: PIECES } }, async (d) => { await d.click(d.q('[data-result-rest]')); await d.settle(200); assert.ok(!d.take()); assert.match(d.q('[data-code-result] [role="alert"]').textContent, /too long to show here/); }); } finally { MOST.chars = was; }
  assert.equal(typeof readWhole, 'function');
});
const PNG = { path: 'p.png', patch: 'diff --git a/p.png b/p.png\nBinary files a/p.png and b/p.png differ', truncated: false };
const WITH = { ...LINES, files: [PNG, ...LINES.files] };
test('a file that is no text: its name and sizes, and that this is all there is to see; the button wakes only once each was in view', async () => {
  const pieces = [{ ...PNG, binary: { before: 1200, after: 1340 } }];
  await done({ changes: WITH, over: { pieces, step: 1000 } }, async (d) => {
    await d.settle(150); assert.match(d.q('[data-must-see="p.png"]').textContent, /^p\.png ?Changed: 1\.2 ?kB before, 1\.3 ?kB now\. It is no text, so only its name and size are shown here\./i);
    assert.equal(d.take().disabled, false); await d.click(d.take()); await d.settle(200); assert.equal(d.s.taken.length, 1);
    assert.doesNotMatch(d.q('[data-changes]').textContent, /\+0/, 'also once it is taken in: nothing is counted where there are no lines');
  });
  // The end was in view, the picture above it not.
  await done({ changes: WITH, inView: false, over: { pieces, step: 1000 } }, async (d) => {
    await d.settle(150); await d.reveal(); await d.settle(200); assert.equal(d.take().disabled, true); assert.equal(d.q('[data-result-files-unseen]').textContent, 'Look at the files without lines first');
  });
  await done({ changes: WITH, over: { pieces: [PNG], step: 1000 } }, async (d) => { await d.settle(150); assert.ok(!d.take(), 'without its sizes it is not all here'); assert.ok(d.q('[data-result-rest]')); });
});
test('a task that failed or was stopped: the same, and it says that it didn’t finish; work that could not be put away has a sentence and no button', async () => {
  for (const status of ['failed', 'cancelled']) await done({ task: { status, result: null } }, async (d) => {
    const told = d.q('[data-result-unfinished]'); assert.match(told.textContent, /didn’t finish/); assert.ok(told.compareDocumentPosition(d.q('[data-work-lies]')) & 4, 'before anything else about the work'); assert.ok(told.compareDocumentPosition(d.take()) & 4, 'above the button'); await d.click(d.take()); await d.settle(120); assert.equal(d.s.taken.length, 1);
  });
  await done({}, async (d) => assert.ok(!d.q('[data-result-unfinished]')));
  await done({ task: { status: 'failed', result: null }, lies: { ...APART, canTake: false, code: 'not_released' } }, async (d) => { assert.ok(!d.take()); assert.match(d.q('[data-code-result]').textContent, /could be put away cleanly, so it can’t be taken in/); });
});

test('the end of the lines alone is not enough: their beginning must have been in view too', async () => {
  await done({ inView: false }, async (d) => {
    // Everything held back anew, then only the end is let in.
    const was = globalThis.IntersectionObserver; const seers = [];
    globalThis.IntersectionObserver = class { constructor(cb) { this.cb = cb; } observe(el) { seers.push([this, el]); this.cb([{ target: el, isIntersecting: el.hasAttribute('data-action-end') }]); } unobserve() {} disconnect() {} };
    try {
      d.s.tasks.push({ ...d.s.tasks[0], id: 'o2' }); await d.goTo('#/code/task/o2'); await d.settle(150);
      assert.equal(d.take().disabled, true); assert.equal(d.q('[data-question-more]').textContent, 'Read all the changed lines first', 'true from wherever he stands');
      let led = ''; d.w.HTMLElement.prototype.scrollIntoView = function () { led = this.hasAttribute('data-request-start') ? 'beginning' : 'end'; }; await d.click(d.q('[data-question-more]')); assert.equal(led, 'beginning');
      await d.act(async () => { for (const [o, el] of seers) if (el.hasAttribute('data-request-start')) o.cb([{ target: el, isIntersecting: true }]); }); await d.settle(60); assert.equal(d.take().disabled, false);
    } finally { globalThis.IntersectionObserver = was; }
  });
});

test('a file the task deleted is said to be, on the change itself: also an empty one, and only by git’s own words', async () => {
  const gone = { path: 'old.md', patch: 'diff --git a/old.md b/old.md\ndeleted file mode 100644\nindex 1..0\n--- a/old.md\n+++ /dev/null\n@@ -1 +0,0 @@\n-Beans', truncated: false };
  const empty = { path: 'empty.md', patch: 'diff --git a/empty.md b/empty.md\ndeleted file mode 100644\nindex e69de29..0000000', truncated: false };
  const says = { path: 'says.md', patch: 'diff --git a/says.md b/says.md\n@@ -1 +1 @@\n-a\n+deleted file mode 100644', truncated: false };
  await done({ changes: { ...LINES, files: [gone, empty, says] } }, async (d) => {
    const told = d.qa('[data-changes] > section').map((x) => [x.querySelector('.code-head > span').textContent, !!x.querySelector('[data-file-gone]')]); assert.deepEqual(told, [['old.md', true], ['empty.md', true], ['says.md', false]]);
    assert.match(d.q('[data-file-gone]').textContent, /deletes it there too/); assert.doesNotMatch(d.q('[data-changes]').textContent, /No line changed/);
    await d.click(d.take()); await d.settle(200); assert.equal(d.q('[data-file-gone]').textContent, 'The task deleted this file. It’s gone from the folder too.', 'taken in: said as it is now');
  });
});

test('the way to the lines: from under them to the beginning, the next time to the end, never round in a circle', async () => {
  await done({ inView: false }, async (d) => {
    // Both marks lie above what he sees.
    const rect = d.w.HTMLElement.prototype.getBoundingClientRect; d.w.HTMLElement.prototype.getBoundingClientRect = function () { const y = this.hasAttribute('data-action-end') || this.hasAttribute('data-request-start') ? -50 : 0; return { x: 0, y, top: y, bottom: y, left: 0, right: 0, width: 0, height: 0 }; };
    const led = []; d.w.HTMLElement.prototype.scrollIntoView = function () { led.push(this.hasAttribute('data-request-start') ? 'beginning' : 'end'); };
    try { await d.settle(150); for (let i = 0; i < 2; i++) { await d.click(d.q('[data-question-more]')); await d.settle(60); } } finally { d.w.HTMLElement.prototype.getBoundingClientRect = rect; }
    assert.deepEqual(led, ['beginning', 'end']);
  });
});
