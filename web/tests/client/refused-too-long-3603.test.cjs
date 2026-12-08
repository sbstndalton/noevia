'use strict';
// #3603: a message core refuses as too long for the model is shown with that refusal, but it is not context: the next
// turn does not send it again and the chat's memory meter does not count it, also after a reload. Synthetic only.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

const REFUSAL = 'This message is too long for the loaded model: it is about 200,012 tokens, and synthetic-32k has a 32,768-token context, of which about 19,660 tokens can hold the conversation (the rest is kept for the reply). Shorten or split the message, or choose a model with more context. No inference call was made.';
const HUGE = 'lorem ipsum '.repeat(50000);

async function load(names) {
  const { createServer } = require('./vite-ssr-server.cjs');
  const server = await createServer({ configFile: false, root: path.resolve(__dirname, '../..'), server: { middlewareMode: true }, appType: 'custom', plugins: [(await import('@vitejs/plugin-react')).default()] });
  global.window = { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }), addEventListener() {}, removeEventListener() {} };
  global.document = { documentElement: { dataset: {}, lang: '' } };
  global.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  Object.defineProperty(global, 'navigator', { value: { language: 'en-GB', languages: ['en-GB'] }, configurable: true, writable: true });
  try {
    const out = [];
    for (const n of names) out.push(await server.ssrLoadModule(n));
    return out;
  } finally {
    delete global.window; delete global.document; delete global.localStorage; delete global.navigator;
    await server.close();
  }
}
let loaded;
const mods = () => (loaded ??= load(['/src/shared/applied-writes.ts', '/src/shared/transcript-variants.ts', '/src/v2/lib/context-model.ts', '/src/shared/failure-copy.ts']));

const user = (id, content) => ({ id, role: 'user', content });
const reply = (id, content, extra = {}) => ({ id, role: 'assistant', content, ...extra });
const refused = (id) => reply(id, '', { error: true, failure: REFUSAL });
const meter = (historyCount) => ({ model: 'synthetic-32k', limit: 32768, limitSource: 'test', used: 400, reserve: 8192, safety: 4916, threshold: 19660, parts: [], historyCount, compactedAt: null, covered: 0 });

test('#3603: the refusal reaches the reply as its failure, in the server\'s words', async () => {
  const [, , , copy] = await mods();
  const failed = copy.failedReply(reply('r', ''), copy.failureCopy(Object.assign(new Error(REFUSAL), { code: 'message_too_long' }), (k) => k));
  assert.equal(failed.error, true);
  assert.equal(failed.failure, REFUSAL);
});

test('#3603: the next turn does not send the refused message again', async () => {
  const [writes] = await mods();
  const history = writes.modelHistory([user('1', 'Name a synthetic harbour.'), reply('2', 'Quay Seven.'), user('3', HUGE), refused('4')]);
  assert.deepEqual(history, [{ role: 'user', content: 'Name a synthetic harbour.' }, { role: 'assistant', content: 'Quay Seven.' }]);
});

test('#3603: a turn that failed for another reason keeps its question', async () => {
  const [writes] = await mods();
  const history = writes.modelHistory([user('1', 'Synthetic question'), reply('2', '', { error: true, failure: 'The model stream failed.' })]);
  assert.deepEqual(history, [{ role: 'user', content: 'Synthetic question' }]);
});

test('#3603: after a save and a reload the refused message is still left out and the refusal still shows', async () => {
  const [writes, variants] = await mods();
  const saved = variants.entriesFor([user('1', HUGE), refused('2')]);
  const back = saved.map((h, i) => variants.messageFromEntry(h, `m${i}`));
  assert.equal(back[1].error, true);
  assert.equal(back[1].failure, REFUSAL);
  assert.deepEqual(writes.modelHistory(back), []);
});

test('#3603: the memory meter does not count the refused message', async () => {
  const [, , model] = await mods();
  // The server keeps the last good reading: the two messages of the first exchange.
  const view = model.meterView([user('1', 'Hi'), reply('2', 'Hello.'), user('3', HUGE), refused('4')], meter(2), false);
  assert.ok(view.percent < 5, `percent ${view.percent}`);
  assert.equal(view.level, 'ok');
  // The next exchange, as the server measures it (it dropped the refused message too).
  const after = model.meterView([user('1', HUGE), refused('2'), user('3', 'HARBOR FOG?'), reply('4', 'HARBOR FOG')], meter(1), false);
  assert.ok(after.percent < 5, `percent ${after.percent}`);
});
