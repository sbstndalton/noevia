'use strict';
// #3491 (live QA): a new chat with no sources and one ~45K-token message on a 32K-context model was refused with
// "Context is still too full after compaction. Reduce attached sources or start a new chat." Nothing was compacted
// (a fresh chat has no older messages) and there were no sources: the message itself was larger than the model's
// context. The refusal now says so, with the sizes, and gives no advice about sources. Synthetic messages only.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const ctx = require('./chat-context.cjs');

const tmp = (t) => { const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'context-3491-')); t.after(() => fs.rmSync(dir, { recursive: true, force: true })); return dir; };
const SYSTEM = { role: 'system', content: 'Synthetic instructions for a QA chat.' };
const TOOLS = [{ type: 'function', function: { name: 'synthetic_time', description: 'Synthetic tool.', parameters: { type: 'object', properties: {} } } }];
const noSummary = async () => { throw new Error('no summary is asked for'); };

test('#3491: a fresh chat whose one message is larger than the model context names the message, not sources', async (t) => {
  const huge = { role: 'user', content: 'QA public-domain filler sentence about a synthetic estate. '.repeat(3200) };
  const refused = await ctx.prepare({ dir: tmp(t), id: 'qa-3491', messages: [SYSTEM, huge], tools: TOOLS, limit: 32768,
    limitSource: 'test', model: 'synthetic-32k', summarize: noSummary }).then(() => null, (e) => e.message);
  assert.ok(refused, 'the turn is refused');
  assert.match(refused, /^This message is too long for the loaded model/);
  assert.match(refused, /synthetic-32k/);
  assert.match(refused, /32,768-token context/);
  const own = Number(/about ([\d,]+) tokens/.exec(refused)[1].replace(/,/g, ''));
  assert.equal(own, ctx.tokens(huge), 'the message size it names is the message estimate');
  assert.match(refused, /Shorten or split the message/);
  assert.doesNotMatch(refused, /sources|compaction/i, 'no advice about sources that do not exist');
  assert.match(refused, /No inference call was made\.$/);
});

test('#3491: the same message after earlier turns is still named (the latest user message alone does not fit)', async (t) => {
  const huge = { role: 'user', content: 'QA filler. '.repeat(16000) };
  const messages = [SYSTEM, { role: 'user', content: 'QA hello' }, { role: 'assistant', content: 'QA hi' }, huge];
  const refused = await ctx.prepare({ dir: tmp(t), id: 'qa-3491b', messages, tools: TOOLS, limit: 32768, model: 'synthetic-32k',
    summarize: async () => 'QA summary.' }).then(() => null, (e) => e.message);
  assert.match(String(refused), /This message is too long|alone .* will not fit/, String(refused));
  assert.doesNotMatch(String(refused), /Reduce attached sources/);
});

test('#3491: when the sources, not the message, fill a fresh chat, the old advice about sources stays', async (t) => {
  const sources = { role: 'system', content: 'Synthetic attached source paragraph. '.repeat(4000) };
  const refused = await ctx.prepare({ dir: tmp(t), id: 'qa-3491c', messages: [sources, { role: 'user', content: 'QA summarise the source' }],
    tools: TOOLS, limit: 32768, model: 'synthetic-32k', summarize: noSummary }).then(() => null, (e) => e.message);
  assert.match(String(refused), /Reduce attached sources/);
  assert.doesNotMatch(String(refused), /This message is too long/);
});

test('#3491: a message that fits is not refused', async (t) => {
  const out = await ctx.prepare({ dir: tmp(t), id: 'qa-3491d', messages: [SYSTEM, { role: 'user', content: 'QA filler. '.repeat(3000) }],
    tools: TOOLS, limit: 32768, model: 'synthetic-32k', summarize: noSummary });
  assert.ok(out.meter.used <= out.meter.threshold);
});

test('#3491: when the sources and the message are both over the limit, the message is named and so are the sources', async (t) => {
  const sources = { role: 'system', content: 'Synthetic attached source paragraph. '.repeat(9000) };
  const huge = { role: 'user', content: 'QA filler. '.repeat(16000) };
  const refused = await ctx.prepare({ dir: tmp(t), id: 'qa-3491e', messages: [sources, huge], tools: TOOLS, limit: 32768,
    model: 'synthetic-32k', summarize: noSummary }).then(() => null, (e) => e.message);
  assert.match(String(refused), /^This message is too long for the loaded model/);
  assert.match(refused, /reduce the attached sources too/);
  assert.match(refused, /No inference call was made\.$/);
});
