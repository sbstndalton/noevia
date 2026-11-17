'use strict';
// Answer text of one chat turn, folded from its stream events the way the web client reads them
// (noevia-web DiaryView: a delta appends, an `answer` event is the whole answer and replaces it).
// The Diary holds back the last 128 visible characters of a streamed answer, so a short answer
// arrives only as the final `answer` event with no delta before it (sbstndalton/noevia#2942).
// Used by the live QA turn reader (lq.cjs keeps a verbatim copy beside it).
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

module.exports = { answerText };
