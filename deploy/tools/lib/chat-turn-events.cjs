'use strict';
// Answer text of one chat turn, folded from its stream events the way the web client reads them
// (noevia-web DiaryView: a delta appends, an `answer` event is the whole answer and replaces it).
// The Diary holds back the last 128 visible characters of a streamed answer, so a short answer
// arrives only as the final `answer` event with no delta before it (sbstndalton/noevia#2942).
// Used by the live QA turn reader (lq.cjs keeps a verbatim copy beside it); `turnOk` is the one success
// predicate for every harness that judges a turn.
const TEXT_TYPES = /token|delta|content|text/, CONTENT_TYPES = /token|delta|content/;

// The text after `ev`, or null when `ev` carries no answer text.
function answerText(ev, text) {
  if (!ev || typeof ev.type !== 'string') return null;
  if (ev.type === 'answer') return typeof ev.text === 'string' ? ev.text : null;
  let next = text, carried = false;
  if (typeof ev.text === 'string' && TEXT_TYPES.test(ev.type)) { next += ev.text; carried = true; }
  if (typeof ev.content === 'string' && CONTENT_TYPES.test(ev.type)) { next += ev.content; carried = true; }
  return carried ? next : null;
}

// Answer texts that are a failure notice, not an answer: the Diary's and the web chat's own wording for a
// model that was not reached, did not answer in time, hit the answer cap or returned nothing.
const FAILURE_TEXTS = [/nothing was saved/i, /^Couldn['’]t reach the (local )?model/i, /^The (local )?model did not answer in time/i,
  /^The model returned no final answer/i, /^The model stream failed/i];

// Why a finished turn (the reader's result: st, done, err, error, types, text) is not a success, or null when it
// is one. A success is HTTP 200, a `done` event, no transport error, no `error` event anywhere in the stream
// (text followed by an error or a timeout is a failure even when `done` arrived) and a non-empty answer that is
// not one of the known failure notices.
function turnFailure(turn) {
  if (!turn || typeof turn !== 'object') return 'no result';
  if (turn.st !== 200) return turn.err ? 'transport: ' + turn.err : 'status ' + turn.st;
  if (turn.err) return 'transport: ' + turn.err;
  if (turn.error || (Array.isArray(turn.types) && turn.types.includes('error'))) return 'error event';
  if (!turn.done) return 'no done event';
  const text = typeof turn.text === 'string' ? turn.text.trim() : '';
  if (!text) return 'empty answer';
  if (FAILURE_TEXTS.some(re => re.test(text))) return 'failure notice as the answer';
  return null;
}
const turnOk = turn => turnFailure(turn) === null;

module.exports = { answerText, turnFailure, turnOk };
