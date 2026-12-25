'use strict';
// noevia#2275: why a start failed, for the log. Only the step (our own words), error codes and class names of the
// chain of causes, an HTTP status, a `why` our own code set, and the place in our own code. Never a message: it can
// carry an address, a path or a secret.
const CODE = /^[A-Z][A-Z0-9_]{1,63}$/;
const NAME = /^[A-Z][A-Za-z]{0,39}$/;
const WHY = /^[a-z0-9][a-z0-9 :_-]{0,59}$/i;
const MAX_CAUSES = 4;

function read(value, key) { try { return value?.[key]; } catch { return undefined; } }
const matching = (value, pattern) => (typeof value === 'string' && pattern.test(value) ? value : null);

function label(err) {
  return matching(read(err, 'code'), CODE) || matching(read(read(err, 'constructor'), 'name'), NAME) || 'unknown';
}

/** `index.cjs:1541`: the first frame in a .cjs file. The message, which stands above the frames, is cut off first. */
function place(err) {
  const stack = read(err, 'stack'), message = read(err, 'message');
  if (typeof stack !== 'string' || typeof message !== 'string') return null;
  const at = message ? stack.indexOf(message) : 0;
  if (at < 0) return null;
  const frame = /^\s+at .*?([A-Za-z0-9_.-]{1,60}\.cjs):(\d{1,6}):\d{1,6}\)?$/m.exec(stack.slice(at + message.length));
  return frame ? `${frame[1]}:${frame[2]}` : null;
}

/** One line for the log. */
function startupFault(step, err) {
  const chain = [];
  for (let e = err; chain.length < MAX_CAUSES && (chain.length === 0 || (e !== null && typeof e === 'object')); e = read(e, 'cause')) chain.push(label(e));
  const status = read(err, 'status'), why = matching(read(err, 'why'), WHY), at = place(err);
  return [`step=${step}`, `cause=${chain.join('<')}`, Number.isInteger(status) ? `status=${status}` : '', why ? `why=${why}` : '', at ? `at=${at}` : '']
    .filter(Boolean).join(' ');
}

/** For a `catch`: notes the first step that failed and passes the error on. */
function createSteps(first) {
  let step = first, failed = null;
  return {
    now(name) { step = name; },
    failing: (name) => (err) => { failed ??= name; throw err; },
    fault: (err) => startupFault(failed ?? step, err),
  };
}

module.exports = { startupFault, createSteps };
