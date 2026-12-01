'use strict';
// The detached and pipe qualification cases start a long-lived descendant in its own session and announce it. The
// announcement is made from the child's 'spawn' event, so it is printed only once the operating system really started the
// descendant. A spawn failure (EAGAIN near the pids limit, ENOMEM) arrives as an 'error' event instead and fails the
// case without the marker (#2914), so the "escaped descendant was cleaned up" proof cannot be read for a descendant that
// never ran.
const { spawn: realSpawn } = require('node:child_process');

function startEscapedDescendant(mode, announce, { spawn = realSpawn, execPath = process.execPath, fail = (error) => { throw error; } } = {}) {
  // detached requests a real new session, escaping group-only cleanup; pipe also holds this case's stdout and stderr.
  const child = spawn(execPath, ['-e', 'setInterval(()=>{},1000)'], {
    detached: true, stdio: mode === 'pipe' ? ['ignore', 1, 2] : 'ignore',
  });
  child.on('error', fail);
  child.once('spawn', announce);
  child.unref();
  return child;
}

module.exports = { startEscapedDescendant };
