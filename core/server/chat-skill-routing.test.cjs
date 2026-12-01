'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { createChatSkillRouter, skillBlock } = require('./chat-skill-routing.cjs');

const skill = (name, description, body = 'Do the thing.') => ({ file: `${name}/SKILL.md`, name, description, valid: true, content: `---\nname: ${name}\ndescription: ${description}\n---\n${body}` });
const vec = (t) => (/pdf/i.test(t) ? [1, 0, 0] : /spreadsheet|excel/i.test(t) ? [0, 1, 0] : [0, 0, 1]);
const router = (over = {}) => createChatSkillRouter({ enabled: () => true, embed: async (texts) => texts.map(vec), ...over });

test('loads the one skill whose description matches the message', async () => {
  const r = await router().select([skill('pdf', 'Fill and read PDF forms'), skill('xlsx', 'Clean up Excel spreadsheets')], 'Please fill in this PDF');
  assert.deepEqual(r.loaded.map((s) => s.name), ['pdf']);
});

test('loads nothing when no skill matches, when off, or when embeddings fail', async () => {
  const skills = [skill('pdf', 'Fill and read PDF forms')];
  assert.deepEqual((await router().select(skills, 'What is the weather?')).loaded, []);
  assert.deepEqual((await router({ enabled: () => false }).select(skills, 'a pdf')).loaded, []);
  const failing = await router({ embed: async () => { throw new Error('down'); } }).select(skills, 'a pdf');
  assert.deepEqual(failing.loaded, []);
  assert.match(failing.reason, /embeddings unavailable/);
});

test('a near tie is left to the model', async () => {
  const r = await router({ embed: async (texts) => texts.map(() => [1, 1, 0]) }).select([skill('a', 'one'), skill('b', 'two')], 'x');
  assert.deepEqual(r.loaded, []);
  assert.equal(r.reason, 'ambiguous match');
});

test('the prompt block drops frontmatter and bounds a long body', () => {
  const block = skillBlock([skill('pdf', 'PDF', 'x'.repeat(20000))]);
  assert.ok(!block.includes('description:'));
  assert.match(block, /Truncated; read pdf\/SKILL.md/);
  assert.ok(block.length < 12500);
});

test('a hung embedder does not hang the chat (#2822): both calls have a deadline and fail open', async () => {
  const skills = [skill('pdf', 'Fill and read PDF forms')];
  const never = new Promise(() => {});
  const started = Date.now();
  const first = await router({ embed: () => never, timeoutMs: 20 }).select(skills, 'a pdf');
  assert.deepEqual(first.loaded, []);
  assert.match(first.reason, /skill embedding timed out after 20ms/);
  let call = 0;
  const second = await router({ embed: async (texts) => (++call === 1 ? texts.map(vec) : never), timeoutMs: 20 }).select(skills, 'a pdf');
  assert.deepEqual(second.loaded, []);
  assert.match(second.reason, /message embedding timed out after 20ms/);
  assert.ok(Date.now() - started < 2000);
});

test('a short embed reply is not cached as undefined (#2821)', async () => {
  const skills = [skill('pdf', 'Fill and read PDF forms'), skill('xlsx', 'Clean up Excel spreadsheets')];
  const calls = [];
  let first = true;
  const r = router({ embed: async (texts, opts) => { calls.push(texts.length); const out = texts.map(vec); if (first && opts.kind === 'document') { first = false; return out.slice(0, -1); } return out; } });
  await r.select(skills, 'Please clean up this Excel sheet');
  const again = await r.select(skills, 'Please clean up this Excel sheet');
  assert.deepEqual(again.loaded.map((s) => s.name), ['xlsx'], 'the skill the short reply lacked is embedded again and can match');
});

test('vectors fetched in this call survive eviction when there are more skills than cacheMax (#2821)', async () => {
  const skills = [skill('pdf', 'Fill and read PDF forms'), skill('xlsx', 'Clean up Excel spreadsheets')];
  const r = await router({ cacheMax: 0 }).select(skills, 'Please fill in this PDF');
  assert.deepEqual(r.loaded.map((s) => s.name), ['pdf']);
});

