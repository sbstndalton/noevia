'use strict';
const srcPath = require('./src-path.cjs');
// sbstndalton/noevia#2478 (the setup wizard resumes at the first step the account has not passed, from its record) and
// #2580 (a second tab of a chat whose reply waits for an approval in the first one). Browser proof:
// qa/wizard-steps-2478.cjs and qa/approval-elsewhere-2580.cjs. Synthetic data only.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm'), ts = require('typescript');

function load(file, requireMap = {}) {
  const exports_ = {};
  const code = ts.transpileModule(fs.readFileSync(srcPath(file), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  vm.runInNewContext(code, { exports: exports_, require: (id) => { if (!(id in requireMap)) throw Error(`unexpected require ${id}`); return requireMap[id]; }, JSON, Object, Array, Error, Promise, encodeURIComponent });
  return exports_;
}
const J = (v) => JSON.parse(JSON.stringify(v));
const response = (status, body) => ({ ok: status >= 200 && status < 300, status, json: async () => body });

test('#2478 the record names the steps passed, in their own order; no field is none; no record is null', () => {
  const p = load('setup-progress.ts', { './api': { apiFetch() {} } });
  assert.deepEqual(J(p.recordedSteps({ setupDone: ['prefs', 'diary', 'account', 7, 'diary'] })), ['diary', 'prefs']);
  assert.deepEqual(J(p.recordedSteps({ sendKey: 'enter' })), []);
  assert.deepEqual(J(p.recordedSteps({ setupDone: 'diary' })), []);
  for (const bad of [null, undefined, 'x', 3, []]) assert.equal(p.recordedSteps(bad), null, String(bad));
  assert.deepEqual(J(p.withStep(['prefs'], 'diary')), ['diary', 'prefs']);
  assert.deepEqual(J(p.withStep(['diary'], 'diary')), ['diary']);
});

test('#2478 a resumed wizard opens at the first step this account sees and has not passed', () => {
  const p = load('setup-progress.ts', { './api': { apiFetch() {} } });
  const member = ['diary', 'prefs', 'passkey'], admin = ['provider', 'diary', 'backup', 'prefs', 'passkey'];
  // Diary left off and Continue pressed: past it.
  assert.equal(p.resumeAt(member, ['diary'], 'diary'), 'prefs');
  // Diary ticked but the storage choice never confirmed: nothing passed, so the Diary step again.
  assert.equal(p.resumeAt(member, [], 'prefs'), 'diary');
  assert.equal(p.resumeAt(admin, ['provider', 'diary'], 'provider'), 'backup');
  assert.equal(p.resumeAt(admin.filter((s) => s !== 'backup'), ['provider', 'diary'], 'provider'), 'prefs');
  assert.equal(p.resumeAt(member, ['diary', 'prefs'], 'diary'), 'passkey');
  // No readable record: #2474's guess.
  assert.equal(p.resumeAt(member, null, 'prefs'), 'prefs');
});

test('#2478 the steps are read from and written to the preferences record', async () => {
  const calls = [];
  let answer = response(200, { sendKey: 'enter', setupDone: ['diary'] });
  const p = load('setup-progress.ts', { './api': { apiFetch: async (url, init) => { calls.push([url, init?.method ?? 'GET', init?.body ?? null]); if (answer instanceof Error) throw answer; return answer; } }, './stop-approvals': { declinedOnStop: new Set() } });
  assert.deepEqual(J(await p.loadSetupSteps()), ['diary']);
  answer = response(500, { error: 'x' });
  assert.equal(await p.loadSetupSteps(), null);
  answer = Error('offline');
  assert.equal(await p.loadSetupSteps(), null);
  answer = response(200, {});
  await p.saveSetupSteps(['diary', 'prefs']);
  answer = response(400, { error: 'Unknown setup step.' });
  await assert.rejects(p.saveSetupSteps(['diary']));
  assert.deepEqual(calls.slice(0, 1), [['/api/account/preferences', 'GET', null]]);
  assert.deepEqual(calls[3], ['/api/account/preferences', 'PUT', '{"setupDone":["diary","prefs"]}']);
});

test('#2580 the open-question read: the account\'s own, malformed entries dropped, unreadable is null', async () => {
  let answer = response(200, { pending: [{ id: 'ap-1', kind: 'write', once: true, expiresInMs: 1000 }, { id: '', kind: 'write' }, { id: 'x', kind: 'other' }, null, { id: 'r-1', kind: 'route' }] });
  const urls = [];
  const o = load('open-approvals.ts', { './api': { apiFetch: async (url) => { urls.push(url); if (answer instanceof Error) throw answer; return answer; } }, './stop-approvals': { declinedOnStop: new Set() } });
  assert.deepEqual(J(await o.fetchOpenApprovals('qa chat/1')), [{ id: 'ap-1', kind: 'write' }, { id: 'r-1', kind: 'route' }]);
  assert.deepEqual(urls, ['/api/tool-approvals?chat=qa%20chat%2F1']);
  answer = response(404, { error: 'not found' });
  assert.equal(await o.fetchOpenApprovals('qa-chat'), null);
  answer = Error('offline');
  assert.equal(await o.fetchOpenApprovals('qa-chat'), null);
  for (const bad of [null, {}, { pending: 'x' }]) assert.deepEqual(J(o.parseOpenApprovals(bad)), []);
});

test('#2580 waiting starts with an open question and ends (with a fresh read) once none is open', () => {
  const o = load('open-approvals.ts', { './api': { apiFetch() {} }, './stop-approvals': { declinedOnStop: new Set() } });
  const open = [{ id: 'ap-1', kind: 'write' }];
  assert.deepEqual(J(o.nextElsewhere(false, open)), { waiting: true, reload: false });
  assert.deepEqual(J(o.nextElsewhere(true, open)), { waiting: true, reload: false });
  assert.deepEqual(J(o.nextElsewhere(true, [])), { waiting: false, reload: true });
  assert.deepEqual(J(o.nextElsewhere(false, [])), { waiting: false, reload: false });
  // An unreadable answer changes nothing.
  assert.deepEqual(J(o.nextElsewhere(true, null)), { waiting: true, reload: false });
  assert.deepEqual(J(o.nextElsewhere(false, null)), { waiting: false, reload: false });
});

test('#2580 the saved copy fills a bare blank reply; it never replaces a settled one or a diverged chat', () => {
  const tm = load('transcript-merge.ts');
  const user = { role: 'user', content: 'QA: save the synthetic page' };
  const blank = { role: 'assistant', content: '' };
  const written = { role: 'assistant', content: 'Saved the synthetic page.' };
  assert.equal(tm.savedCopyFillsReply([user, blank], [user, written]), true);
  assert.equal(tm.savedCopyFillsReply([user, blank], [user, written, { role: 'user', content: 'QA: next' }]), true);
  assert.equal(tm.savedCopyFillsReply([user, blank], [user, { role: 'assistant', content: '', paused: { reason: 'declined', applied: [], declined: ['space_page_save'] } }]), true, 'a declined write ends the reply too');
  assert.equal(tm.savedCopyFillsReply([user, blank], [user, blank]), false, 'still running there');
  assert.equal(tm.savedCopyFillsReply([user, { ...blank, stopped: true }], [user, written]), false, 'stopped here');
  assert.equal(tm.savedCopyFillsReply([user, { ...blank, failure: 'x' }], [user, written]), false, 'failed here');
  assert.equal(tm.savedCopyFillsReply([user, blank], [user, { role: 'assistant', content: '', failure: 'engine_busy' }]), true, 'a reply that failed there is finished too');
  assert.equal(tm.savedCopyFillsReply([user, { ...blank, paused: { reason: 'declined', applied: [], declined: ['x'] } }], [user, written]), false, 'declined here');
  assert.equal(tm.bareBlankReply(blank), true);
  assert.equal(tm.bareBlankReply(undefined), false);
  assert.equal(tm.bareBlankReply(user), false);
  assert.equal(tm.savedCopyFillsReply([user, { ...written }], [user, { role: 'assistant', content: 'Other text' }]), false, 'not blank');
  assert.equal(tm.savedCopyFillsReply([{ role: 'user', content: 'QA: other' }, blank], [user, written]), false, 'diverged');
  assert.equal(tm.savedCopyFillsReply([user, blank], [user]), false);
  assert.equal(tm.savedCopyFillsReply([], [user]), false);
  // The #1516 rule still refuses the same-length copy, which is why the blank stayed (the fill rule is the change).
  assert.equal(tm.savedCopyExtends([user, blank], [user, written]), false);
});
