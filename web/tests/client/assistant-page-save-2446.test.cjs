const srcPath = require('./src-path.cjs');
// #2446 slice 4b: an assistant's `space_page_save`. The card for it shows the title, the destination and the whole draft with
// "Approve & save" and "Decline" (no "Allow for this chat"); a finished save renders a chip that opens the page. Synthetic data only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

const load = (file) => {
  const exports = {};
  vm.runInNewContext(ts.transpileModule(fs.readFileSync(srcPath(file), 'utf8'), { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText, { exports, require: () => ({}) });
  return exports;
};


async function withSsr(run) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({
    configFile: false, root: path.resolve(__dirname, '../..'), server: { middlewareMode: true }, appType: 'custom',
    plugins: [(await import('@vitejs/plugin-react')).default()],
  });
  global.window = { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }), addEventListener() {}, removeEventListener() {} };
  global.document = { documentElement: { dataset: {} } };
  global.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  global.navigator = { language: 'en-GB', languages: ['en-GB'] };
  try { await run(server); } finally {
    delete global.window; delete global.document; delete global.localStorage; delete global.navigator;
    await server.close();
  }
}


const SPACE = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa';
const PAGE = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb';

test('the pending call keeps `once` only when the server sent exactly true', () => {
  const { pendingToolCall } = load('tool-call-state.ts');
  assert.equal(pendingToolCall({ name: 'space_page_save', args: '{}', id: 'a1', once: true }).once, true);
  for (const once of [undefined, false, 'true', 1, null]) assert.equal('once' in pendingToolCall({ name: 'w', args: '{}', id: 'a2', once }), false, JSON.stringify(once));
});

test('every shipped locale words the card', () => {
  const dir = path.join(__dirname, '../../src/shared/i18n/assistants');
  const keys = ['pageSave.titleLabel', 'pageSave.draftLabel', 'pageSave.ask', 'pageSave.notGranted', 'pageSave.approve', 'pageSave.decline', 'pageSave.group', 'pageSave.checking', 'pageSave.unverified', 'pageSave.askTwin'];
  for (const file of fs.readdirSync(dir).filter((f) => /^[a-z]{2}-[A-Z]{2}\.ts$/.test(f) && f !== 'en-US.ts')) {
    const text = fs.readFileSync(path.join(dir, file), 'utf8');
    for (const key of keys) assert.ok(text.includes(`'${key}':`), `${file} lacks ${key}`);
  }
});
