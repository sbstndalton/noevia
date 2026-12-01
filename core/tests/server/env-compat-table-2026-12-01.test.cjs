'use strict';
// The 2026-12-01 rename (phase 1): one table of old -> new setting names, in four places. Each start applies it the same
// way: a new name that is set wins, an old name alone still works, and one line names (never a value) what is still old.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { RENAMED, apply, stillOld, startupLine } = require('../../server/env-compat.cjs');

const repo = path.join(__dirname, '..', '..', '..');
const rsTable = path.join(repo, 'rs', 'crates', 'env-compat', 'src', 'lib.rs');
const shell = path.join(repo, 'build', 'web-supervisor.sh');

test('the table: sorted, unique, every new name a NOEVIA_ name without an old word', () => {
  const olds = RENAMED.map(([o]) => o);
  assert.deepEqual(olds, [...new Set(olds)].sort());
  for (const [o, n] of RENAMED) {
    assert.match(n, /^NOEVIA_/);
    assert.doesNotMatch(n, /COWORK|LAYA/);
    assert.notEqual(o, n);
  }
});

test('old only, new only, both (the new one wins unless blank), and unrelated names untouched', () => {
  const env = { COWORK_DAV_PORT: '8040', NOEVIA_DAV_PORT: '8041', NOEVIA_DECISION_URL: 'http://10.0.0.5:8040',
    LAYA_API_KEY: 'syn-old', NOEVIA_SYSTEM_ONE_ALLOWED_HOSTS: '', LAYA_ALLOWED_HOSTS: 'syn-host', OTHER: 'x' };
  const line = apply(env);
  assert.equal(env.COWORK_DAV_PORT, '8041');
  assert.equal(env.COWORK_DECISION_URL, 'http://10.0.0.5:8040');
  assert.equal(env.LAYA_API_KEY, 'syn-old');
  assert.equal(env.LAYA_ALLOWED_HOSTS, 'syn-host', 'a blank new name never hides the old value');
  assert.equal(env.NOEVIA_SYSTEM_ONE_API_KEY, undefined);
  assert.equal(env.OTHER, 'x');
  assert.equal(line, startupLine('noevia', ['LAYA_ALLOWED_HOSTS', 'LAYA_API_KEY']));
  assert.match(line, /LAYA_API_KEY \(new name NOEVIA_SYSTEM_ONE_API_KEY\)/);
  assert.doesNotMatch(line, /syn-old|8040|COWORK_DAV_PORT/);
  assert.equal(apply({ OTHER: 'x' }), null);
  assert.deepEqual(stillOld({ COWORK_PORT: '1' }), ['COWORK_PORT']);
});

test('the Rust crate and the shell supervisor carry the same table', () => {
  const pairs = RENAMED.map(([o, n]) => `${o}=${n}`);
  const rs = fs.readFileSync(rsTable, 'utf8').split('pub const RENAMED')[1].split('];')[0];
  assert.deepEqual([...rs.matchAll(/\("([A-Z0-9_]+)", "([A-Z0-9_]+)"\)/g)].map((m) => `${m[1]}=${m[2]}`), pairs);
  const sh = fs.readFileSync(shell, 'utf8').split('NOEVIA_RENAMED="')[1].split('"')[0];
  assert.deepEqual(sh.trim().split(/\s+/), pairs);
});

test('the shell supervisor applies it the same way (new wins, old alone works, names only)', () => {
  const sh = fs.readFileSync(shell, 'utf8');
  const block = sh.slice(sh.indexOf('NOEVIA_RENAMED="'), sh.indexOf('\napply_env_renames\n') + '\napply_env_renames\n'.length);
  const r = spawnSync('bash', ['-c', `set -uo pipefail\n${block}\necho "$COWORK_DAV_PORT|$COWORK_DECISION_URL|$LAYA_API_KEY|\${NOEVIA_SYSTEM_ONE_API_KEY-unset}"`], {
    env: { PATH: process.env.PATH, COWORK_DAV_PORT: '8040', NOEVIA_DAV_PORT: '8041', NOEVIA_DECISION_URL: 'http://10.0.0.5:8040', LAYA_API_KEY: 'syn-old' },
    encoding: 'utf8',
  });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout.trim(), '8041|http://10.0.0.5:8040|syn-old|unset');
  assert.match(r.stderr, /LAYA_API_KEY \(new name NOEVIA_SYSTEM_ONE_API_KEY\)/);
  assert.doesNotMatch(r.stderr, /syn-old|8040|COWORK_DAV_PORT/);
});

test('the shell supervisor treats a blank new name as unset (review of #3525)', () => {
  const sh = fs.readFileSync(shell, 'utf8');
  const block = sh.slice(sh.indexOf('NOEVIA_RENAMED="'), sh.indexOf('\napply_env_renames\n') + '\napply_env_renames\n'.length);
  const r = spawnSync('bash', ['-c', `set -uo pipefail\n${block}\necho "$LAYA_API_KEY|$COWORK_DAV_PORT"`], {
    env: { PATH: process.env.PATH, LAYA_API_KEY: 'syn-old', NOEVIA_SYSTEM_ONE_API_KEY: '  ', COWORK_DAV_PORT: '8040', NOEVIA_DAV_PORT: '' },
    encoding: 'utf8',
  });
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.stdout.trim(), 'syn-old|8040');
  assert.match(r.stderr, /LAYA_API_KEY \(new name NOEVIA_SYSTEM_ONE_API_KEY\)/);
  assert.doesNotMatch(r.stderr, /syn-old/);
});

test('the system-one service reads its keep-warm setting under the table name', () => {
  const py = fs.readFileSync(path.join(repo, 'services', 'laya', 'server.py'), 'utf8');
  assert.ok(RENAMED.some(([o, n]) => o === 'LAYA_KEEP_WARM_S' && n === 'NOEVIA_SYSTEM_ONE_KEEP_WARM_S'));
  assert.match(py, /NOEVIA_SYSTEM_ONE_KEEP_WARM_S/);
});
