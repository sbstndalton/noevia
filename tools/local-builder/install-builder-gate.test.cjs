'use strict';

const { execFileSync } = require('node:child_process');
const { join } = require('node:path');
const { test } = require('node:test');

for (const scenario of ['inputs', 'preview', 'partial', 'replaced', 'mode', 'owner', 'membership', 'lock', 'socket']) {
  test('installer fixture: ' + scenario, () => {
    execFileSync('bash', [join(__dirname, 'install-builder-gate.test.sh'),
      join(__dirname, 'install-builder-gate.sh'), scenario], { stdio: ['ignore', 'pipe', 'pipe'] });
  });
}
