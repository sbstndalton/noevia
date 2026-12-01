'use strict';
// #3494: the client was sent only the first 300 characters of each tool result (about 200 after the compaction
// note), so a reply that cites a web search could not be checked against what the search returned. The client now
// gets up to TOOL_RESULT_CLIENT_CHARS of each result (the client's own limit, chat-interrupted-turn.cjs
// TOOL_RESULT_LIMIT), with a total per reply of TOOL_RESULT_CLIENT_TURN_CHARS so a long tool loop cannot grow the
// stream or the saved chat without bound. Once that total is spent, each further result keeps the old 300.
// The model's own copy is unchanged (reduceToolResult with TOOL_RESULT_CAP).

const TOOL_RESULT_CLIENT_CHARS = 4000;
const TOOL_RESULT_CLIENT_TURN_CHARS = 16000;
const TOOL_RESULT_CLIENT_FLOOR = 300;

/** The first `max` UTF-16 units of `text`, never ending on half of a surrogate pair. */
function headUnits(text, max) {
  if (text.length <= max) return text;
  let end = max;
  const last = text.charCodeAt(end - 1);
  if (last >= 0xd800 && last <= 0xdbff) end -= 1;
  return text.slice(0, end);
}

/** One reply's budget: returns a function that gives the client's text for one tool result. */
function createClientResultBudget({ perResult = TOOL_RESULT_CLIENT_CHARS, perTurn = TOOL_RESULT_CLIENT_TURN_CHARS,
  floor = TOOL_RESULT_CLIENT_FLOOR } = {}) {
  let left = perTurn;
  return (result) => {
    const text = String(result ?? '');
    const out = headUnits(text, Math.max(floor, Math.min(perResult, left)));
    left = Math.max(0, left - out.length);
    return out;
  };
}

module.exports = { createClientResultBudget, headUnits, TOOL_RESULT_CLIENT_CHARS, TOOL_RESULT_CLIENT_TURN_CHARS, TOOL_RESULT_CLIENT_FLOOR };
