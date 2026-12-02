'use strict';
// #3570: after the gate's search/extract prefetch has run, the model answers from its result instead of choosing more
// search rounds. Twin of noevia-rs crates/chat-turn native/mod.rs (the #797 rule). Pure; chat.cjs owns the loop.
//
// - Only when the prefetched gate tool is a search or extract tool (any other read is followed by what the person
//   asked next and keeps every round).
// - A usable result, no write or action tool offered: no tools at all, the model answers (the final-answer path).
// - A usable result, a write tool offered: the search and extract tools are taken away and two tool rounds are kept,
//   so a read-then-act turn still gets its action round.
// - An empty or failed prefetch, no write tool offered: ONE model-chosen tool round, then the answer. With writes
//   offered the turn keeps today's rounds.
// - NOEVIA_ANSWER_FROM_PREFETCH=0|off|false turns the whole rule off.

const MAX_TOOL_ROUNDS = 3;

/** A tool whose name says it searches or extracts (the same rule as the "Searching" status). */
function searchesOrExtracts(name) {
  return /search|extract/i.test(String(name || ''));
}

function enabled(env = process.env) {
  return !/^(0|off|false)$/i.test(String(env.NOEVIA_ANSWER_FROM_PREFETCH ?? '').trim());
}

/** What the turn does after the gate's prefetch. `skipped` is the number of model rounds the rule really removed
 *  (3 when the model answers at once, 1 when two are kept, 2 when one is kept), for the stage line. */
function plan({ tool, prefetched, empty, writesOffered, env }) {
  const none = { finalPass: false, toolRounds: MAX_TOOL_ROUNDS, dropSearchTools: false, skipped: 0 };
  if (!enabled(env) || !searchesOrExtracts(tool)) return none;
  if (prefetched && !empty) {
    return writesOffered
      ? { finalPass: false, toolRounds: 2, dropSearchTools: true, skipped: MAX_TOOL_ROUNDS - 2 }
      : { finalPass: true, toolRounds: MAX_TOOL_ROUNDS, dropSearchTools: false, skipped: MAX_TOOL_ROUNDS };
  }
  return writesOffered ? none : { finalPass: false, toolRounds: 1, dropSearchTools: false, skipped: MAX_TOOL_ROUNDS - 1 };
}

module.exports = { MAX_TOOL_ROUNDS, searchesOrExtracts, enabled, plan };
