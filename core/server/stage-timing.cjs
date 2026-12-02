'use strict';
// #3570: where a reply's time goes. One log line per turn with the milliseconds of each stage and nothing else:
// stage names (prepare, prefetch, round<n>, round<n>.first, tool.<name>, first, rounds.skipped) and whole numbers.
// No message, reply, argument or result text reaches it. Twin of noevia-rs crates/chat-turn stages.rs.

function createStages() {
  const items = [];
  return {
    add(name, ms) {
      const n = Number(ms);
      items.push([String(name), Number.isFinite(n) && n > 0 ? Math.round(n) : 0]);
    },
    /** `[stages] prepare=812 prefetch=6400 ...`, or null when nothing was timed. */
    line() {
      return items.length ? `[stages] ${items.map(([k, v]) => `${k}=${v}`).join(' ')}` : null;
    },
  };
}

module.exports = { createStages };
