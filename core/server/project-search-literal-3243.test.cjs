'use strict';
// #3243: project_search answered "Nothing matched" for text that is present. A small file (at most
// DIRECT_INJECT_MAX characters) is stored whole for direct injection and never embedded, so the vector search
// cannot find its text, and an exact phrase can score under the search's floor. The project's texts are now also
// searched word for word.
const test = require('node:test');
const assert = require('node:assert/strict');
const { createInternalTools } = require('./mcp-internal-tools.cjs');

const project = { id: 'qa-3243', files: [
  { name: 'QA-small.md', content: 'Our quarterly BUDGET is 12k.' },
  { name: 'QA-long.md', content: `${'x'.repeat(1000)} The Budget line ${'y'.repeat(1000)}` },
  { name: 'QA-other.md', content: 'nothing here' },
] };
const tools = (hits, ragAvailable = true) => createInternalTools({ cap: 8000, getProject: () => project, ragAvailable: () => ragAvailable,
  search: async () => hits.map((h) => ({ score: 0.5, ...h })) });
const search = (query, hits = [], rag = true) => tools(hits, rag).project_search.handler({ query }, { projectId: 'qa-3243', userId: 'qa-user' });

test('#3243 text in a never-embedded small file is found even when the index has no hit', async () => {
  assert.equal(await search('budget'), `[from QA-small.md] Our quarterly BUDGET is 12k.\n\n[from QA-long.md] …${'x'.repeat(295)} The Budget line ${'y'.repeat(294)}…`);
  assert.equal(await search('quarterly budget'), '[from QA-small.md] Our quarterly BUDGET is 12k.');
});

test('#3243 word-for-word excerpts come first; a hit repeating one is dropped, the rest kept', async () => {
  const hits = [{ file: 'QA-small.md', body: 'Our quarterly BUDGET is 12k.' }, { file: 'QA-other.md', body: 'a semantic neighbour' }, { file: 'QA-gone.md', body: 'quarterly budget, stale' }];
  assert.equal(await search('quarterly budget', hits), '[from QA-small.md] Our quarterly BUDGET is 12k.\n\n[from QA-other.md] a semantic neighbour');
  assert.equal(await search('spending plan', [{ file: 'QA-other.md', body: 'semantic only' }]), '[from QA-other.md] semantic only');
  assert.equal(await search('absent phrase', [{ file: 'QA-gone.md', body: 'stale' }]), 'Nothing in this project matched "absent phrase".');
});

test('#3243 without an index the texts are still searched word for word', async () => {
  assert.equal(await search('quarterly budget', [], false), '[from QA-small.md] Our quarterly BUDGET is 12k.');
  assert.match(await search('absent phrase', [], false), /^Retrieval is not available on this deployment/);
});
