'use strict';
// sbstndalton/noevia#2516 (Rust port R6): who runs model auto-tune. AUTOTUNE_RUNNER_IMPL=rust (the web container's
// variable, read by this process and by the Rust front alike) hands the job, its state file
// native-autotune-<hash>.json, its private calibrator and its boot recovery to the front (noevia-rs
// crates/autotune-runner); unset (the default) runs auto-tune through the autoengine planner in the front
// (noevia-rs autoengine_tune.rs). This process has no auto-tuner of its own any more (llamacpp-full-autotune.cjs is
// deleted): POST /api/models/autotune and every auto-tune read are the front's. `node` is only the rollback value
// of an older front. The release assembly pairs AUTOTUNE_RUNNER_OWNER with the front's capability
// (`rust-autotune-runner`) before the variable may be set.
const IMPL_ENV = 'AUTOTUNE_RUNNER_IMPL';
const AUTOTUNE_RUNNER_OWNER = 'noevia-autotune-runner-rust/1';
const frontOwnsRunner = (env = process.env) => env?.[IMPL_ENV] !== 'node';

const NOT_REREAD = 'The model server has not re-read the restored settings yet. Try again shortly.';
/** The front's run as this process's manager sees it: `tuningActive()` returns the front's last answered state
 *  synchronously and triggers a background refresh when that answer is over `intervalMs` old (false until the front
 *  answers, and when it cannot). `tuningActiveFresh()` awaits an in-flight or stale refresh up to `freshTimeoutMs`
 *  so admission/pause checks after an idle period never see an unbounded stale `false` (#3123). No timer: since the
 *  front owns auto-tune by default, a standing poll would keep every process that builds the manager busy forever.
 *  `flushReload(model)` throws the runner's own sentence when the front could not have the router re-read the
 *  restored file. */
function createFrontAutotune({ client, intervalMs = 1000, freshTimeoutMs = 500, log = (m) => console.warn(m) } = {}) {
  let running = false, started = false, inFlight = null, asked = -Infinity;
  const poll = () => {
    if (inFlight) return inFlight;
    asked = Date.now();
    inFlight = (async () => {
      try { const { status, body } = await client.autotune('state', {}, { timeoutMs: 2000 }); running = status === 200 && body?.running === true; }
      catch { running = false; }
      finally { asked = Date.now(); inFlight = null; }
      return running;
    })();
    return inFlight;
  };
  const refresh = () => { const now = Date.now(); if (now - asked < intervalMs) return null; return poll(); };
  const tuningActiveFresh = async ({ timeoutMs = freshTimeoutMs } = {}) => {
    if (!started) return running;
    const pending = inFlight || refresh();
    if (!pending) return running;
    let timer;
    try {
      await Promise.race([
        pending,
        new Promise((resolve) => { timer = setTimeout(resolve, timeoutMs); }),
      ]);
    } finally { clearTimeout(timer); }
    return running;
  };
  return {
    start() { if (started) return; started = true; void refresh(); },
    stop() { started = false; },
    poll,
    tuningActive: () => { if (started) void refresh(); return running; },
    tuningActiveFresh,
    async flushReload(model = null) {
      let answer;
      try { answer = await client.autotune('flush', model ? { model } : {}, { timeoutMs: 125000 }); }
      catch { log('[autotune] the front did not answer the re-read'); throw Object.assign(new Error(NOT_REREAD), { publicMessage: NOT_REREAD }); }
      if (answer.status === 200 && answer.body?.flushed === true) return;
      // A front without these routes runs no auto-tune, so nothing can be owed (Node's flush is then a no-op).
      if (answer.status === 404) return;
      const message = typeof answer.body?.error === 'string' && answer.body.error ? answer.body.error : NOT_REREAD;
      throw Object.assign(new Error(message), { publicMessage: message });
    },
  };
}
module.exports = { IMPL_ENV, AUTOTUNE_RUNNER_OWNER, frontOwnsRunner, createFrontAutotune };
