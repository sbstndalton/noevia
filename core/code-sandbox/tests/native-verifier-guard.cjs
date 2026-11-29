'use strict';
// Two small guards for the isolated qualifier (qualify-native-verifier.cjs, #2834).

// A bounded text buffer for one stream of the owned client. Reaching the limit never throws from the data handler (an
// exception there is an uncaught exception: the process exits with no diagnostics and no teardown). It is recorded, and the
// qualifier's watch loop fails the case from inside its own try, so the diagnostics and the teardown still run.
function boundedText(limit) {
  const box = { text: '', exceeded: false, add(chunk) { if (box.exceeded) return; box.text += chunk; if (box.text.length >= limit) box.exceeded = true; } };
  return box;
}

// Run one teardown step. When the case has already failed (pending is that failure), a failing step is logged and the case's
// own failure stays the one that is reported; with no failure pending the step's error is the failure.
function teardown(step, pending, log = console.error) {
  try { step(); }
  catch (error) {
    if (!pending) throw error;
    log('Teardown failed after the case failure (kept the case failure): ' + (error && error.message));
  }
}

module.exports = { boundedText, teardown };
