'use strict';
const assert = require('node:assert/strict');
const { answerText, turnFailure, turnOk } = require('./lib/chat-turn-events.cjs');

const fold = events => events.reduce((text, ev) => answerText(ev, text) ?? text, '');
const SHORT = 'Synthetic short answer.';

// sbstndalton/noevia#2942: a short Diary answer arrives as one `answer` event and no delta.
assert.equal(fold([{ type: 'status', text: 'Thinking…' }, { type: 'answer', text: SHORT },
  { type: 'status', text: 'Saving diary entry…' }, { type: 'diary', decision: 'logged', xid: 'qa' }, { type: 'done' }]), SHORT);
// Deltas then the final answer: the answer replaces the deltas (it is not counted twice).
assert.equal(fold([{ type: 'delta', text: 'Synthetic ' }, { type: 'delta', text: 'long' }, { type: 'answer', text: 'Synthetic long answer.' }]), 'Synthetic long answer.');
// Deltas alone (plain chat turns) still add up, by `text` or `content`.
assert.equal(fold([{ type: 'delta', text: 'a' }, { type: 'token', content: 'b' }, { type: 'content_delta', content: 'c' }, { type: 'text', text: 'd' }]), 'abcd');
// Status, error and other events never count as answer text; neither does an answer without text.
assert.equal(fold([{ type: 'status', text: 'x' }, { type: 'error', text: 'y' }, { type: 'meta', content: 'z' }, { type: 'answer' }, { text: 'no type' }, null]), '');
assert.equal(answerText({ type: 'status', text: 'x' }, 'kept'), null);
// An empty final answer empties the text, as in the web client.
assert.equal(fold([{ type: 'delta', text: 'partial' }, { type: 'answer', text: '' }]), '');
// First-token detection: the first event that carries text, the answer-only case included.
assert.equal([{ type: 'status', text: 's' }, { type: 'answer', text: SHORT }].findIndex(ev => answerText(ev, '') !== null), 1);

// The success predicate. A plain finished turn is a success.
const good = { st: 200, done: true, types: ['status', 'answer', 'diary', 'done'], text: SHORT };
assert.equal(turnFailure(good), null); assert.equal(turnOk(good), true);
// Text followed by an error event is a failure even when `done` arrived (reader's `error` field or the types alone).
assert.equal(turnFailure({ ...good, types: ['delta', 'error', 'done'], error: '{"type":"error","code":"modelFailed"}' }), 'error event');
assert.equal(turnFailure({ ...good, types: ['delta', 'error', 'done'] }), 'error event');
// A timeout or dropped stream after text: transport error, with or without `done`.
assert.equal(turnFailure({ ...good, err: 'This operation was aborted' }), 'transport: This operation was aborted');
assert.equal(turnFailure({ ...good, done: false, types: ['delta'] }), 'no done event');
// The part-C failure of job 0140: the model was not reached. As an error event, and as answer text.
assert.equal(turnFailure({ st: 200, done: false, types: ['status', 'error'], text: '', error: '{"type":"error","code":"modelFailed","saved":false}' }), 'error event');
for (const notice of ["Couldn't reach the local model — nothing was saved. You can resend.", 'Couldn’t reach the model.',
  'The local model did not answer in time — nothing was saved. You can resend.', 'The model returned no final answer — nothing was saved. You can resend.',
  'The model stream failed. Check the backend before retrying.', '  The answer hit the cap; nothing was saved. You can resend.'])
  assert.equal(turnFailure({ ...good, text: notice }), 'failure notice as the answer', notice);
// An answer that only mentions a model is still an answer.
assert.equal(turnOk({ ...good, text: 'You wrote that you could not reach the model shop before it closed.' }), true);
// Not 200, no result, empty or blank answer.
assert.equal(turnFailure({ st: 503, body: 'x' }), 'status 503');
assert.equal(turnFailure({ err: 'fetch failed' }), 'transport: fetch failed');
assert.equal(turnFailure(null), 'no result');
assert.equal(turnFailure({ ...good, text: '  \n' }), 'empty answer');
assert.equal(turnFailure({ ...good, text: undefined }), 'empty answer');
console.log('chat turn events: ok');
