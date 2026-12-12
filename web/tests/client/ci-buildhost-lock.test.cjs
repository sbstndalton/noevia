'use strict';
// qa/ci-buildhost.sh lays out and installs every run into the same directory on the build host; two runs at once deleted node_modules
// under each other (2026-12-02). The remote part must take one lock before it touches that directory, and hold it.
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), path = require('node:path');
const src = fs.readFileSync(path.join(__dirname, '../../qa/ci-buildhost.sh'), 'utf8');
const remote = src.slice(src.indexOf("<<'REMOTE_EOF'"), src.indexOf('\nREMOTE_EOF'));

test('the remote stage takes the shared-directory lock before stage 1 touches it', () => {
  const lock = remote.search(/exec 9>"\$H\/locks\/noevia-web-ci\.lock"/);
  const wait = remote.search(/flock -w \d+ 9/);
  const stage1 = remote.indexOf('# --- Stage 1');
  assert.ok(lock > 0, 'opens the lock file on fd 9 (held until the script exits)');
  assert.ok(remote.search(/flock -n 9/) > lock && wait > lock, 'tries, then waits with a timeout');
  assert.ok(stage1 > wait, 'before the layout step');
});
