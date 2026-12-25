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
const APART = { state: 'apart', canTake: true, code: null };
async function done({ lies = APART, changes = LINES, inView = true, role = 'admin' } = {}, fn) {
  const s = foldersServer({ folders: [folder({ id: OWN, name: 'Garden plan' })] }); const c = codeServer(); s.changes = changes;
  s.tasks.push({ ...task({ id: 'o1', status: 'completed', result: { tools: 2 } }), in: OWN, lies });
  const routes = (rel, m, b) => { const r = s.taskRoutes(rel, m, b) ?? s.routes(rel, m, b); return r ? json(r.body, r.status) : c.routes(rel, m, b); };
  return openCode(server, { role, flags: { codeHarness: true }, hash: '#/code/task/o1', folder: OWN, routes, inView }, (d) => fn({ ...d, s, take: () => d.q('[data-result-take]'), files: () => d.q('[data-result-files]'), lies: () => d.q('[data-work-lies]')?.textContent }));
}
test('a server that says nothing about it, a task that changed nothing, and a member: no button', async () => {
  for (const o of [{ lies: undefined }, { lies: { state: 'none' } }, { lies: { state: 'something new', canTake: true } }]) await done(o, (d) => { assert.equal(d.take(), null, JSON.stringify(o)); assert.equal(d.files(), null); });
});
test('taken into the folder: exactly the version whose lines he saw; then it says so and the button is gone', async () => {
  await done({}, async (d) => {
    assert.match(d.lies(), /kept on its own copy/); assert.deepEqual([d.files().textContent, d.take().textContent], ['Download', 'Take into the folder']);
    await d.click(d.take()); await d.settle(150);
    assert.deepEqual(d.s.taken, [{ task: 'o1', head: 'b' }]); assert.equal(d.lies(), 'This work is in the folder. The next task starts with it.'); assert.equal(d.take(), null); assert.ok(d.files(), 'the files are still his');
  });
});
test('not before the end of the lines was in view, and never when some are missing or were not read', async () => {
  await done({ inView: false }, async (d) => {
    assert.equal(d.take().disabled, true); assert.ok(d.q('[data-question-more]')); assert.equal(d.files().disabled, false);
    await d.reveal(); await d.settle(60); assert.equal(d.take().disabled, false);
  });
  await done({ changes: { ...LINES, truncated: true } }, async (d) => { assert.equal(d.take(), null); assert.match(d.q('[data-code-result]').textContent, /Not all changed lines are shown here/); assert.ok(d.files()); });
  await done({ changes: { available: false, code: 'gone' } }, async (d) => { assert.equal(d.take(), null); assert.match(d.q('[data-code-result]').textContent, /could not be read/); });
});
test('the folder moved on, or he saw another version: said in words, and nothing is taken', async () => {
  await done({ lies: { state: 'apart', canTake: false, code: 'moved' } }, async (d) => { assert.equal(d.take(), null); assert.match(d.q('[data-code-result]').textContent, /The folder has changed since this task began/); });
  await done({}, async (d) => { d.s.changes = { ...LINES, headSha: 'c' }; await d.click(d.take()); await d.settle(120); assert.equal(d.s.taken.length, 0); assert.equal(count(d.requests, /o1\/changes$/), 2, 'the lines are read again'); assert.match(d.q('[data-code-result] [role="alert"]').textContent, /no longer the version you saw/); });
});
test('the files come as one zip under the folder’s name', async () => {
  await done({}, async (d) => {
    const saved = []; const was = [URL.createObjectURL, URL.revokeObjectURL]; URL.createObjectURL = (b) => { saved.push(b); return 'blob:x'; }; URL.revokeObjectURL = () => undefined;
    const names = []; const click = d.w.HTMLAnchorElement.prototype.click; d.w.HTMLAnchorElement.prototype.click = function () { names.push(this.download); };
    try { await d.click(d.files()); await d.settle(80); } finally { [URL.createObjectURL, URL.revokeObjectURL] = was; d.w.HTMLAnchorElement.prototype.click = click; }
    assert.equal(count(d.requests, /tasks\/o1\/files$/), 1); assert.equal(saved.length, 1); assert.deepEqual(names, ['Garden plan.zip']);
  });
});
