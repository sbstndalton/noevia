'use strict';
// Test helpers for the polling tests: count the timers and listeners a screen leaves behind (used with v2-dom-harness.cjs).

/** Records every timer the page sets through window.setTimeout and which are still pending (set, not fired, not cleared). */
function watchTimers(w) {
  const set = w.setTimeout.bind(w);
  const clear = w.clearTimeout.bind(w);
  const rec = { delays: [], pending: new Set() };
  w.setTimeout = (fn, ms, ...args) => {
    const id = set((...a) => { rec.pending.delete(id); return fn(...a); }, ms, ...args);
    rec.delays.push(ms); rec.pending.add(id);
    return id;
  };
  w.clearTimeout = (id) => { rec.pending.delete(id); clear(id); };
  return rec;
}
/** Counts the visibilitychange listeners added to the document and not yet removed. */
function watchListeners(doc) {
  const add = doc.addEventListener.bind(doc);
  const remove = doc.removeEventListener.bind(doc);
  const live = new Set();
  doc.addEventListener = (type, fn, ...rest) => { if (type === 'visibilitychange') live.add(fn); return add(type, fn, ...rest); };
  doc.removeEventListener = (type, fn, ...rest) => { if (type === 'visibilitychange') live.delete(fn); return remove(type, fn, ...rest); };
  return live;
}

module.exports = { watchTimers, watchListeners };
