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
/** The front's run as this process's manager sees it: `tuningActive()` is the front's last answered state, asked
 *  again (in the background) whenever it is read and that answer is over `intervalMs` old (false until the front
 *  answers, and when it cannot). No timer: since the front owns auto-tune by default, a standing poll would keep
 *  every process that builds the manager busy forever. `flushReload(model)` throws the runner's own sentence when
 *  the front could not have the router re-read the restored file. */
function createFrontAutotune({ client, intervalMs = 1000, log = (m) => console.warn(m) } = {}) {
  let running = false, started = false, polling = false, asked = -Infinity;
  const poll = async () => {
    if (polling) return;
    polling = true;
    try { const { status, body } = await client.autotune('state', {}, { timeoutMs: 2000 }); running = status === 200 && body?.running === true; }
    catch { running = false; }
    finally { polling = false; }
  };
  const refresh = () => { const now = Date.now(); if (now - asked < intervalMs) return; asked = now; void poll(); };
  return {
    start() { if (started) return; started = true; refresh(); },
    stop() { started = false; },
    poll,
    tuningActive: () => { if (started) refresh(); return running; },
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
