// sbstndalton/noevia#2617: refining a sidebar query must not list the Spaces again each time. Same transpile-and-run technique as
// space-page-search-2601.test.cjs, with stub calls.
'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path'), ts = require('typescript');

const code = ts.transpileModule(fs.readFileSync(path.join(__dirname, '../../src/shared/space-page-search.ts'), 'utf8'),
  { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } }).outputText;
const mod = {};
new Function('exports', 'require', code)(mod, (m) => { if (m === './spaces-api') return { listSpaces() {}, listPages() {} }; throw new Error('unexpected import ' + m); });
const { createPageSearchSession, SPACE_LIST_KEEP_MS } = mod;

const spaces = { revision: 1, spaces: [{ id: 's0', name: 'QA space 0', createdAt: 0, updatedAt: 0 }] };
const stub = (overrides = {}) => {
  const calls = { spaces: 0, pages: [] };
  return {
    calls,
    api: {
      listSpaces: async () => { calls.spaces++; return spaces; },
      listPages: async (id, opts) => { calls.pages.push([id, opts.q]); return { pages: [], truncated: false }; },
      ...overrides,
    },
  };
};

test('two queries in one search list the Spaces once and ask the pages each time', async () => {
  const { api, calls } = stub();
  const session = createPageSearchSession(api);
  await session.search('qa');
  await session.search('qa p');
  assert.equal(calls.spaces, 1);
  assert.deepEqual(calls.pages, [['s0', 'qa'], ['s0', 'qa p']]);
});

test('closing the search, or a minute passing, lists the Spaces again', async () => {
  let t = 1_000;
  const { api, calls } = stub();
  const session = createPageSearchSession(api, () => t);
  await session.search('qa');
  session.clear();
  await session.search('qa');
  assert.equal(calls.spaces, 2);
  t += SPACE_LIST_KEEP_MS - 1;
  await session.search('qa');
  assert.equal(calls.spaces, 2, 'kept for a minute');
  t += 1;
  await session.search('qa');
  assert.equal(calls.spaces, 3);
});

test('a failed Space list is not kept: the next query asks again', async () => {
  let n = 0;
  const { api, calls } = stub({ listSpaces: async () => { n++; if (n === 1) throw new Error('down'); return spaces; } });
  const session = createPageSearchSession(api);
  await assert.rejects(session.search('qa'));
  await new Promise((r) => setImmediate(r));
  const result = await session.search('qa');
  assert.equal(n, 2);
  assert.deepEqual(result, { hits: [], spaces: [{ spaceId: 's0', name: 'QA space 0' }], incomplete: false });
  assert.equal(calls.pages.length, 1);
});

test('an aborted query stops waiting but does not drop the shared list for the next one', async () => {
  let release; const gate = new Promise((r) => { release = r; });
  const { api, calls } = stub({ listSpaces: async () => { calls.spaces++; await gate; return spaces; } });
  const session = createPageSearchSession(api);
  const first = new AbortController();
  const pending = session.search('q', first.signal);
  first.abort();
  await assert.rejects(pending, { name: 'AbortError' });
  const second = session.search('qa');
  release();
  await second;
  assert.equal(calls.spaces, 1);
});
