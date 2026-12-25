'use strict';
// #4581, #4638, #4639: one chat open in two tabs. Every order of up to three actions (send, the reply ends, regenerate, switch an answer or a version, edit and
// re-run, the same text twice, a save held back, refused or with its answer lost, a task that does not start) is played with the page's real send and save code, and a share of the orders of four.
// Nothing the person wrote or got may be missing, stand twice or stand under another question. TWO_TABS_ALL=1 plays all orders of four (minutes).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const { SRC } = require('./src-path.cjs');
const { play, orders, inWords } = require('./two-tabs-orders.cjs');

const compiled = new Map();
function compile(file) {
  if (!compiled.has(file)) {
    const options = { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX, esModuleInterop: true };
    const code = ts.transpileModule(fs.readFileSync(file, 'utf8'), { fileName: file, compilerOptions: options }).outputText;
    compiled.set(file, code.replace(/import\.meta\.env/g, '({})').replace(/import\.meta\.glob\([^)]*\)/g, '({})'));
  }
  return compiled.get(file);
}
const storage = () => { const m = new Map(); return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => { m.set(k, String(v)); }, removeItem: (k) => { m.delete(k); }, key: (i) => [...m.keys()][i] ?? null, get length() { return m.size; } }; };

/** A browser tab: its own copy of every module, its own session storage and its own requests; the local storage and the clock are shared. */
function openTab(name, net, localStorage) {
  const loaded = new Map();
  const window = Object.assign(new EventTarget(), { location: { reload() {} } });
  const document = Object.assign(new EventTarget(), { cookie: '', visibilityState: 'visible', hidden: false });
  const own = { window, document, localStorage, sessionStorage: storage(), Date: class extends Date { static now() { return net.now(); } },
    fetch: (url, init) => { net.calls += 1; return net.handler(net.tabs.find((t) => t.name === name), String(url), init); } };
  own.globalThis = new Proxy(globalThis, { get: (g, key) => (key in own ? own[key] : g[key]), has: (g, key) => key in own || key in g });
  const load = (file) => {
    if (loaded.has(file)) return loaded.get(file).exports;
    const module = { exports: {} };
    loaded.set(file, module);
    const get = (id) => {
      if (!id.startsWith('.')) return /^react/.test(id) ? react : require(id);
      const base = path.resolve(path.dirname(file), id);
      const found = [base, `${base}.ts`, `${base}.tsx`, path.join(base, 'index.ts'), path.join(base, 'index.tsx')].find((p) => fs.existsSync(p) && fs.statSync(p).isFile());
      if (!found) throw new Error(`${file} asks for ${id}`);
      if (/\.json$/.test(found)) return JSON.parse(fs.readFileSync(found, 'utf8'));
      return /\.css$/.test(found) ? {} : load(found);
    };
    new Function('module', 'exports', 'require', ...Object.keys(own), compile(file))(module, module.exports, get, ...Object.values(own));
    return module.exports;
  };
  const src = (p) => load(path.join(SRC, p));
  const { rerunBase, editBase } = src('shared/applied-writes.ts');
  return { streams: src('v2/data/chat-streams.ts'), variants: src('shared/transcript-variants.ts'), regen: { rerunBase, editBase, planRegenerate: src('shared/regenerate.ts').planRegenerate }, remember: src('v2/data/server-copy.ts').rememberServerCopy };
}
// Nothing is drawn here; the modules only name their hooks.
const react = new Proxy({}, { get: (_, key) => (key === '__esModule' ? true : key === 'default' ? react : () => ({})) });

const net = { calls: 0, now: () => Date.now(), tabs: [], handler: null };
const shared = storage();
const tabs = [openTab('a', net, shared), openTab('b', net, shared)];
const ACTIONS = 'SOERAVDXHFLT';
const all = process.env.TWO_TABS_ALL === '1';

for (const [what, setup] of [
  ['the page saves its replies', {}],
  ['the server keeps the replies', { kept: true }],
  ['the same with a server that knows a message by its text alone', { kept: true, byText: true }],
  ['messages from before they had a time', { dated: false }],
  ['the same, and the server keeps the replies', { dated: false, kept: true, byText: true }],
  ['the first question is archived meanwhile', { archived: 2, kept: true }],
  ['the archive ends between a question and its answer', { archived: 3 }],
  ['every message has the same mark', { twins: true }],
  ['the same, and the server keeps the replies', { twins: true, kept: true }],
  ['each save moves the oldest messages to the archive', { limit: 5 }],
]) {
  test(`two tabs, every order: ${what}`, { timeout: all ? 900_000 : 110_000 }, async () => {
    let played = 0, skipped = 0;
    const faults = [];
    for (const order of orders(4, ACTIONS)) {
      if (order.length === 4 && !all && skipped++ % 100) continue;
      const result = await play(tabs, net, order, setup);
      if (!result) continue;
      played += 1;
      if (result.problems.length) faults.push(`${inWords(order)} (${order.join(',')}): ${result.problems.join('; ')}`);
    }
    assert.ok(played > 1500, `only ${played} orders were played`);
    assert.deepEqual(faults.slice(0, 10), [], `${faults.length} of ${played} orders`);
  });
}

test('the check itself sees a lost, a doubled and a misplaced message', async () => {
  const { check } = require('./two-tabs-orders.cjs');
  const q = (content, more) => ({ role: 'user', content, ...more }), a = (content) => ({ role: 'assistant', content });
  const written = [{ text: 'one', answers: ['x'] }, { text: 'two', answers: ['y'] }];
  assert.deepEqual(check(written, [q('one'), a('x'), q('two'), a('y')]), []);
  assert.deepEqual(check(written, [q('one'), a('x'), q('two', { answers: [{ content: 'y' }], answer: 0 }), a('y')]), []);
  for (const list of [[q('one'), a('x')], [q('one'), a('x'), q('two'), a('y'), q('two')], [q('one'), a('y'), q('two'), a('x')], [q('one'), q('two'), a('y')], [q('one'), a('x'), a('y'), q('two')]]) assert.notDeepEqual(check(written, list), []);
});
