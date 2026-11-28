'use strict';
// #3242: read_project_file (and the in-app MCP project_read_file, which delegates to it) honours `offset` for a
// plain text: a text over the cap is read in parts, each cut part names the next offset, and an offset outside
// the text is refused.
const test = require('node:test');
const assert = require('node:assert/strict');
const { createToolboxes, TOOL_RESULT_CAP } = require('./toolboxes.cjs');
const { createInternalTools } = require('./mcp-internal-tools.cjs');

const body = Array.from({ length: 26451 }, (_, i) => String.fromCharCode(97 + (i % 26))).join('');
const project = { id: 'qa-3242', name: 'QA', files: [{ name: 'QA-long.txt', content: body }, { name: 'QA-short.md', content: 'QA short text' }] };
const toolboxes = createToolboxes({ documentSources: { notice: () => '', readPages: () => { throw Error('qa: no pages'); } }, workspace: () => ({ dir: '/qa-nonexistent' }), getProject: () => project });
const read = async (args) => {
  const outcome = {};
  const text = await toolboxes.executeToolCall(project, 'read_project_file', JSON.stringify(args), null, undefined, outcome);
  return { text, failed: outcome.failed === true };
};

test('#3242 a plain text over the cap is read past it with offset', async () => {
  assert.equal(TOOL_RESULT_CAP, 8000);
  const first = await read({ name: 'QA-long.txt' });
  assert.equal(first.text, `File "QA-long.txt" (26451 chars):\n\n${body.slice(0, 8000)}\n…[truncated]\nContinue with offset 8000`);
  assert.equal(first.failed, false);
  assert.equal((await read({ name: 'QA-long.txt', offset: 0 })).text, first.text);
  assert.equal((await read({ name: 'QA-long.txt', offset: null })).text, first.text);
  const second = await read({ name: 'QA-long.txt', offset: 12000 });
  assert.equal(second.text, `File "QA-long.txt" (26451 chars, from offset 12000):\n\n${body.slice(12000, 20000)}\n…[truncated]\nContinue with offset 20000`);
  const last = await read({ name: 'QA-long.txt', offset: 20000 });
  assert.equal(last.text, `File "QA-long.txt" (26451 chars, from offset 20000):\n\n${body.slice(20000)}`);
  // Following the offsets reads the whole text exactly once.
  let joined = '', offset = 0;
  for (;;) {
    const { text } = await read({ name: 'QA-long.txt', offset });
    const part = text.slice(text.indexOf(':\n\n') + 3).replace(/\n…\[truncated\]\nContinue with offset \d+$/, '');
    joined += part;
    const next = /Continue with offset (\d+)$/.exec(text);
    if (!next) break;
    offset = Number(next[1]);
  }
  assert.equal(joined, body);
  // A text that fits reads as before.
  assert.equal((await read({ name: 'QA-short.md' })).text, 'File "QA-short.md" (13 chars):\n\nQA short text');
  assert.equal((await read({ name: 'QA-short.md', offset: 13 })).text, 'File "QA-short.md" (13 chars, from offset 13):\n\n');
});

test('#3242 an offset outside the text or not a whole number is refused', async () => {
  for (const offset of [99999, 26452, -1, 1.5, '3', true, 1e21]) {
    const r = await read({ name: 'QA-long.txt', offset });
    assert.equal(r.failed, true, String(offset));
    assert.equal(r.text, 'ERROR: Invalid offset for "QA-long.txt": use a whole number of characters from 0 to 26451.');
  }
});

test('#3242 the in-app project_read_file continues a long text with offset', async () => {
  const tools = createInternalTools({ cap: 8000, getProject: () => project,
    readProjectFile: (p, a) => toolboxes.executeToolCall(p, 'read_project_file', JSON.stringify(a), null) });
  const text = await tools.project_read_file.handler({ name: 'QA-long.txt', offset: 12000 }, { projectId: 'qa-3242' });
  assert.equal(text, (await read({ name: 'QA-long.txt', offset: 12000 })).text);
  assert.notEqual(text, (await read({ name: 'QA-long.txt' })).text, 'not the first 8000 characters again');
});
