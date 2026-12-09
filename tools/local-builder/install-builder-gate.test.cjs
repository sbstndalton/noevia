'use strict';

const { execFileSync } = require('node:child_process');
const { join } = require('node:path');
const { test } = require('node:test');

test('gate installer checks, applies, refuses a collision and rolls back inside a fake root', () => {
  execFileSync('bash', [join(__dirname, 'install-builder-gate.test.sh'),
    join(__dirname, 'install-builder-gate.sh')], { stdio: ['ignore', 'pipe', 'pipe'] });
});
