'use strict';
// sbstndalton/noevia#2691: the saved place says when its chat was an empty new chat, so the next tab to restore it can claim it at
// once. The flag follows the chat, not the place: it stays through rewrites of the same chat and goes when the chat or the flag changes.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), vm = require('node:vm');
const ts = require('typescript');

const { safeStorageModule } = require('./src-path.cjs');
function load() {
  const store = new Map();
  const localStorage = { getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) };
  const exports_ = {};
  vm.runInNewContext(ts.transpileModule(fs.readFileSync(path.join(__dirname, '../../src/shared/last-view.ts'), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText, { exports: exports_, require: () => safeStorageModule({ localStorage }), localStorage, JSON, Object });
  return exports_;
}
const chat = (chatId) => ({ user: 'u1', view: { kind: 'chat', chatId, projectId: null }, settings: null });

test('a fresh mark is read back for that chat only', () => {
  const v = load();
  v.writeLastPlace(chat('c-1'));
  assert.equal(v.readLastPlace().fresh, undefined);
  v.markLastPlaceFresh('c-2', true);
  assert.equal(v.readLastPlace().fresh, undefined, 'another chat id marks nothing');
  v.markLastPlaceFresh('c-1', true);
  assert.equal(v.readLastPlace().fresh, true);
});

test('the mark survives a rewrite of the same chat and goes when the chat changes or is unmarked', () => {
  const v = load();
  v.writeLastPlace(chat('c-1')); v.markLastPlaceFresh('c-1', true);
  v.writeLastPlace({ ...chat('c-1'), settings: 'appearance' });
  assert.equal(v.readLastPlace().fresh, true, 'a rewrite on load keeps it');
  v.markLastPlaceFresh('c-1', false);
  assert.equal(v.readLastPlace().fresh, undefined);
  v.markLastPlaceFresh('c-1', true);
  v.writeLastPlace(chat('c-2'));
  assert.equal(v.readLastPlace().fresh, undefined, 'another chat does not inherit it');
});

test('a place that is not a chat never carries the mark', () => {
  const v = load();
  v.writeLastPlace({ user: 'u1', view: { kind: 'projects' }, settings: null, fresh: true });
  assert.equal(v.readLastPlace().fresh, undefined);
  v.writeLastPlace(chat('c-1')); v.markLastPlaceFresh('c-1', true);
  v.writeLastPlace({ user: 'u1', view: { kind: 'projects' }, settings: null });
  assert.equal(v.readLastPlace().fresh, undefined);
});
