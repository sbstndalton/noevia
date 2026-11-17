'use strict';
const assert = require('node:assert/strict');
const { answerText } = require('./lib/chat-turn-events.cjs');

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
console.log('chat turn events: ok');
