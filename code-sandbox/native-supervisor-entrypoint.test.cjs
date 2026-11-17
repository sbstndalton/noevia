'use strict';
// Source-only selector checks. No Docker, network, installed harness or live service.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { test } = require('node:test');

const selectorSource = fs.readFileSync(path.join(__dirname, 'native-supervisor-entrypoint.sh'), 'utf8');
const dockerfile = fs.readFileSync(path.join(__dirname, 'Dockerfile'), 'utf8');
const image = Object.freeze({
  node: '/usr/local/bin/node',
  oldSupervisor: '/srv/supervisor.cjs',
  wasmLoader: '/srv/sandbox-bridge-wasm.cjs',
  nativeSupervisor: '/usr/local/libexec/noevia/code-sandbox-supervisor',
  sessionHelper: '/usr/local/libexec/noevia/code-sandbox-session-exec',
  opencode: '/usr/local/bin/opencode',
  harnessBridge: '/usr/local/libexec/noevia/harness-bridge/code-harness-bridge',
  imageCheck: '/usr/local/libexec/noevia/image-check/code-sandbox-image-check',
});

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sandbox-selector-'));
  const immutable = path.join(root, 'immutable');
  fs.mkdirSync(immutable);
  const files = Object.fromEntries(Object.keys(image).map((key) => [key, path.join(immutable, key)]));
  const events = path.join(root, 'events');
  fs.writeFileSync(files.node, [
    '#!/bin/sh',
    'if [ "$1" = "-e" ]; then',
    '  printf "preflight\\n" >> "$NOEVIA_TEST_EVENTS"',
    '  [ "$NOEVIA_TEST_PREFLIGHT_FAIL" = 1 ] && exit 9',
    '  exit 0',
    'fi',
    'printf "node:%s\\n" "$1" >> "$NOEVIA_TEST_EVENTS"',
    '[ "$NOEVIA_TEST_SHOW_HARNESS" = 1 ] && printf "harness:%s:%s\\n" "$CODE_HARNESS_COMMAND" "$CODE_HARNESS_ARGS" >> "$NOEVIA_TEST_EVENTS"',
    'exit 0',
  ].join('\n') + '\n', { mode: 0o555 });
  fs.writeFileSync(files.nativeSupervisor, [
    '#!/bin/sh',
    'printf "native:%s:%s\\n" "$CODE_HARNESS_COMMAND" "$SANDBOX_BRIDGE_IMPL" >> "$NOEVIA_TEST_EVENTS"',
    '[ "$NOEVIA_TEST_SHOW_HARNESS" = 1 ] && printf "args:%s\\n" "$CODE_HARNESS_ARGS" >> "$NOEVIA_TEST_EVENTS"',
    'exit 0',
  ].join('\n') + '\n', { mode: 0o555 });
  fs.writeFileSync(files.imageCheck, [
    '#!/bin/sh',
    'printf "native-preflight:%s:%s\\n" "$1" "$#" >> "$NOEVIA_TEST_EVENTS"',
    '[ "$NOEVIA_TEST_PREFLIGHT_FAIL" = 1 ] && exit 1',
    'exit 0',
  ].join('\n') + '\n', { mode: 0o555 });
  for (const key of ['sessionHelper', 'opencode', 'oldSupervisor', 'wasmLoader', 'harnessBridge']) {
    fs.writeFileSync(files[key], '#!/bin/sh\nexit 0\n', { mode: 0o555 });
  }
  let selector = selectorSource;
  for (const [key, productionPath] of Object.entries(image)) {
    selector = selector.replaceAll(productionPath, files[key]);
  }
  const script = path.join(immutable, 'selector.sh');
  fs.writeFileSync(script, selector, { mode: 0o555 });
  fs.chmodSync(immutable, 0o555);
  t.after(() => {
    fs.chmodSync(immutable, 0o755);
    fs.rmSync(root, { recursive: true, force: true });
  });
  return {
    root, immutable, files, events, script,
    remove(key) {
      fs.chmodSync(immutable, 0o755);
      fs.rmSync(files[key]);
      fs.chmodSync(immutable, 0o555);
    },
    run(override = {}) {
      fs.rmSync(events, { force: true });
      const result = spawnSync('/bin/sh', [script], {
        encoding: 'utf8',
        timeout: 3000,
        env: {
          PATH: '/usr/bin:/bin',
          NOEVIA_TEST_EVENTS: events,
          NOEVIA_TEST_PREFLIGHT_FAIL: '0',
          NOEVIA_TEST_SHOW_HARNESS: '0',
          CODE_HARNESS_COMMAND: 'opencode',
          SANDBOX_BRIDGE_IMPL: 'js',
          ...override,
        },
      });
      assert.equal(result.error, undefined);
      return { ...result, events: fs.existsSync(events) ? fs.readFileSync(events, 'utf8').trim().split('\n') : [] };
    },
  };
}

test('Docker source pins the native archive and leaves verifier on explicit Node command', () => {
  assert.match(dockerfile, /NATIVE_SUPERVISOR_RS_REF=120533acc5362a81a2c24483320534873d402f9d/);
  assert.match(dockerfile, /NATIVE_SUPERVISOR_RS_SHA256=18add3ce17a73666a3673ea16d94b5b4d88b81a204cad214ffd8a4e1cbe8026c/);
  assert.match(dockerfile, /sha256sum -c -/);
  assert.match(dockerfile, /cargo build --locked --release -p code-sandbox-supervisor --bins/);
  assert.match(dockerfile, /COPY --from=native-supervisor --chmod=0555 .*code-sandbox-supervisor/);
  assert.match(dockerfile, /COPY --from=native-supervisor --chmod=0555 .*code-sandbox-session-exec/);
  assert.match(dockerfile, /COPY --chmod=0555 native-supervisor-entrypoint\.sh \/srv\/native-supervisor-entrypoint\.sh/);
  // The JS verifier left the image (tests/oracles only); the bridge and supervisor stay.
  assert.match(dockerfile, /^COPY supervisor\.cjs pi-acp-bridge\.cjs \.\/$/m);
  assert.match(dockerfile, /CMD \["\/srv\/native-supervisor-entrypoint\.sh"\]/);
  assert.doesNotMatch(dockerfile, /^ENTRYPOINT\b/m);
  assert.match(dockerfile, /FROM node:22-bookworm-slim\s*$/m);
  assert.match(dockerfile, /ARG HARNESS_VERSION=1\.18\.31/);
  assert.match(dockerfile, /^USER node$/m);
  assert.match(dockerfile, /^EXPOSE 8030$/m);
});

test('default and explicit Node rollback exec the existing supervisor, even without native binaries', (t) => {
  const f = fixture(t);
  f.remove('nativeSupervisor');
  f.remove('sessionHelper');
  for (const mode of [undefined, 'node']) {
    const env = mode === undefined ? {} : { CODE_SANDBOX_SUPERVISOR_IMPL: mode };
    const run = f.run(env);
    assert.equal(run.status, 0, run.stderr);
    assert.deepEqual(run.events, ['node:' + f.files.oldSupervisor]);
  }
});

test('explicit Rust uses read-only fixed binaries, absolute harness, and pinned preflight', (t) => {
  const f = fixture(t);
  for (const key of ['node', 'nativeSupervisor', 'sessionHelper', 'opencode']) {
    assert.equal(fs.statSync(f.files[key]).mode & 0o222, 0);
  }
  assert.equal(fs.statSync(f.immutable).mode & 0o222, 0);
  const openCode = f.run({ CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' });
  assert.equal(openCode.status, 0, openCode.stderr);
  assert.deepEqual(openCode.events, ['preflight', 'native:' + f.files.opencode + ':rust']);
  const pi = f.run({ CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust', CODE_HARNESS_COMMAND: 'node' });
  assert.equal(pi.status, 0, pi.stderr);
  assert.deepEqual(pi.events, ['preflight', 'native:' + f.files.node + ':rust']);
});

test('unknown selector and unreviewed harness refuse without launching either supervisor', (t) => {
  const f = fixture(t);
  for (const env of [
    { CODE_SANDBOX_SUPERVISOR_IMPL: 'auto' },
    { CODE_SANDBOX_SUPERVISOR_IMPL: '' },
    { CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust', CODE_HARNESS_COMMAND: 'other' },
    { CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust', CODE_HARNESS_COMMAND: '/tmp/harness' },
  ]) {
    const run = f.run(env);
    assert.equal(run.status, 2);
    assert.deepEqual(run.events, []);
  }
});

test('missing native binary, helper, harness, or Rust bridge never falls back to Node', (t) => {
  const f = fixture(t);
  const rust = { CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' };
  for (const key of ['nativeSupervisor', 'sessionHelper', 'opencode']) {
    const original = fs.readFileSync(f.files[key]);
    f.remove(key);
    const run = f.run(rust);
    assert.equal(run.status, 2, key);
    assert.deepEqual(run.events, []);
    fs.chmodSync(f.immutable, 0o755);
    fs.writeFileSync(f.files[key], original, { mode: 0o555 });
    fs.chmodSync(f.immutable, 0o555);
  }
  const incompatible = f.run({ ...rust, SANDBOX_BRIDGE_IMPL: 'js' });
  assert.equal(incompatible.status, 2);
  assert.deepEqual(incompatible.events, []);
  const unknownBridge = f.run({ ...rust, SANDBOX_BRIDGE_IMPL: 'surprise' });
  assert.equal(unknownBridge.status, 2);
  assert.deepEqual(unknownBridge.events, []);
  const failedPreflight = f.run({ ...rust, NOEVIA_TEST_PREFLIGHT_FAIL: '1' });
  assert.equal(failedPreflight.status, 2);
  assert.deepEqual(failedPreflight.events, ['preflight']);
});

test('non-executable helper is refused before preflight or native start', (t) => {
  const f = fixture(t);
  fs.chmodSync(f.files.sessionHelper, 0o444);
  const run = f.run({ CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' });
  assert.equal(run.status, 2);
  assert.deepEqual(run.events, []);
});

test('symlinked helper is refused before preflight or native start', (t) => {
  const f = fixture(t);
  f.remove('sessionHelper');
  fs.chmodSync(f.immutable, 0o755);
  fs.symlinkSync(f.files.nativeSupervisor, f.files.sessionHelper);
  fs.chmodSync(f.immutable, 0o555);
  const run = f.run({ CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' });
  assert.equal(run.status, 2);
  assert.deepEqual(run.events, []);
});

// CODE_HARNESS_BRIDGE_IMPL (default js): the native pi bridge replaces node /srv/pi-acp-bridge.cjs.
const piBridge = { CODE_HARNESS_COMMAND: 'node', CODE_HARNESS_ARGS: '/srv/pi-acp-bridge.cjs', NOEVIA_TEST_SHOW_HARNESS: '1' };

test('Docker source builds the harness bridge only from its own pin, empty by default', () => {
  assert.match(dockerfile, /^ARG CODE_HARNESS_BRIDGE_RS_REF=$/m);
  assert.match(dockerfile, /^ARG CODE_HARNESS_BRIDGE_RS_SHA256=$/m);
  assert.match(dockerfile, /echo "\$CODE_HARNESS_BRIDGE_RS_SHA256  \/harness-bridge-rs\.tgz" \| sha256sum -c -/);
  assert.match(dockerfile, /cargo build --locked --release -p code-harness-bridge --bin code-harness-bridge/);
  assert.match(dockerfile, /^COPY --from=harness-bridge --chmod=0555 \/out\/ \/usr\/local\/libexec\/noevia\/harness-bridge\/$/m);
  assert.match(dockerfile, /^ {4}CODE_HARNESS_BRIDGE_IMPL=js \\$/m);
  // The supervisor's own build line and pin are untouched by the bridge.
  assert.match(dockerfile, /cargo build --locked --release -p code-sandbox-supervisor --bins \\$/m);
});

test('default and explicit js bridge leave the configured harness exactly as it was', (t) => {
  const f = fixture(t);
  f.remove('harnessBridge');
  for (const mode of [undefined, 'js']) {
    const bridge = mode === undefined ? {} : { CODE_HARNESS_BRIDGE_IMPL: mode };
    const node = f.run({ ...piBridge, ...bridge });
    assert.equal(node.status, 0, node.stderr);
    assert.deepEqual(node.events, ['node:' + f.files.oldSupervisor, 'harness:node:/srv/pi-acp-bridge.cjs']);
    const rust = f.run({ ...piBridge, ...bridge, CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' });
    assert.equal(rust.status, 0, rust.stderr);
    assert.deepEqual(rust.events, ['preflight', 'native:' + f.files.node + ':rust', 'args:/srv/pi-acp-bridge.cjs']);
  }
});

test('rust bridge swaps the JS bridge under either supervisor, with no arguments', (t) => {
  const f = fixture(t);
  assert.equal(fs.statSync(f.files.harnessBridge).mode & 0o222, 0);
  const node = f.run({ ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust' });
  assert.equal(node.status, 0, node.stderr);
  assert.deepEqual(node.events, ['node:' + f.files.oldSupervisor, 'harness:' + f.files.harnessBridge + ':']);
  const absolute = f.run({ ...piBridge, CODE_HARNESS_COMMAND: f.files.node, CODE_HARNESS_BRIDGE_IMPL: 'rust' });
  assert.equal(absolute.status, 0, absolute.stderr);
  assert.deepEqual(absolute.events, ['node:' + f.files.oldSupervisor, 'harness:' + f.files.harnessBridge + ':']);
  const rust = f.run({ ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' });
  assert.equal(rust.status, 0, rust.stderr);
  assert.deepEqual(rust.events, ['preflight', 'native:' + f.files.harnessBridge + ':rust', 'args:']);
});

test('rust bridge refuses anything but the image pi bridge, and never falls back to it', (t) => {
  const f = fixture(t);
  const refused = [
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'auto' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: '' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_HARNESS_COMMAND: 'opencode', CODE_HARNESS_ARGS: 'acp' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_HARNESS_COMMAND: 'opencode' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_HARNESS_ARGS: '/srv/other.cjs' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_HARNESS_ARGS: '/srv/pi-acp-bridge.cjs extra' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_HARNESS_ARGS: '' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_HARNESS_COMMAND: '/tmp/node' },
    { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust', CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'js' },
  ];
  for (const env of refused) {
    const run = f.run(env);
    assert.equal(run.status, 2, JSON.stringify(env));
    assert.deepEqual(run.events, [], JSON.stringify(env));
  }
});

test('the native supervisor takes the bridge path only when the selector chose it', (t) => {
  const f = fixture(t);
  for (const mode of [undefined, 'js']) {
    const bridge = mode === undefined ? {} : { CODE_HARNESS_BRIDGE_IMPL: mode };
    const run = f.run({ ...bridge, CODE_HARNESS_COMMAND: f.files.harnessBridge, CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' });
    assert.equal(run.status, 2);
    assert.deepEqual(run.events, []);
  }
});

test('missing, non-executable or symlinked bridge binary refuses before either supervisor starts', (t) => {
  const f = fixture(t);
  const node = { ...piBridge, CODE_HARNESS_BRIDGE_IMPL: 'rust' };
  const rust = { ...node, CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' };
  fs.chmodSync(f.files.harnessBridge, 0o444);
  for (const env of [node, rust]) {
    const run = f.run(env);
    assert.equal(run.status, 2);
    assert.deepEqual(run.events, []);
  }
  f.remove('harnessBridge');
  for (const env of [node, rust]) {
    const run = f.run(env);
    assert.equal(run.status, 2);
    assert.match(run.stderr, /native harness bridge is unavailable/);
    assert.deepEqual(run.events, []);
  }
  fs.chmodSync(f.immutable, 0o755);
  fs.symlinkSync(f.files.oldSupervisor, f.files.harnessBridge);
  fs.chmodSync(f.immutable, 0o555);
  for (const env of [node, rust]) {
    const run = f.run(env);
    assert.equal(run.status, 2);
    assert.deepEqual(run.events, []);
  }
});

test('Docker image checks have their own empty pin and run beside the Node checks only when built', () => {
  assert.match(dockerfile, /^ARG IMAGE_CHECK_RS_REF=$/m);
  assert.match(dockerfile, /^ARG IMAGE_CHECK_RS_SHA256=$/m);
  assert.match(dockerfile, /if \[ -z "\$IMAGE_CHECK_RS_REF\$IMAGE_CHECK_RS_SHA256" \]; then exit 0; fi/);
  assert.match(dockerfile, /cargo build --locked --release -p reviewed-source --bin code-sandbox-image-check/);
  assert.match(dockerfile, /COPY --from=image-check --chmod=0555 \/out\/ \/usr\/local\/libexec\/noevia\/image-check\//);
  assert.match(dockerfile, /--capabilities \| "\$check" capabilities/);
  // The Node capabilities check stays, unchanged, until the native one has run in a few image builds.
  assert.match(dockerfile, /--capabilities \| node -e '/);
});

test('Rust preflight runs the fixed native check instead of Node, and default stays Node', (t) => {
  const f = fixture(t);
  const rust = { CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' };
  for (const env of [{}, { SANDBOX_BRIDGE_PREFLIGHT_IMPL: 'node' }]) {
    const run = f.run({ ...rust, ...env });
    assert.equal(run.status, 0, run.stderr);
    assert.deepEqual(run.events, ['preflight', 'native:' + f.files.opencode + ':rust']);
  }
  const native = f.run({ ...rust, SANDBOX_BRIDGE_PREFLIGHT_IMPL: 'rust' });
  assert.equal(native.status, 0, native.stderr);
  assert.deepEqual(native.events, ['native-preflight:bridge-wasm:1', 'native:' + f.files.opencode + ':rust']);
  // The Node supervisor path never runs a preflight.
  const node = f.run({ SANDBOX_BRIDGE_PREFLIGHT_IMPL: 'rust' });
  assert.equal(node.status, 0, node.stderr);
  assert.deepEqual(node.events, ['node:' + f.files.oldSupervisor]);
});

test('Rust preflight failure, unknown value, or missing check never falls back to Node', (t) => {
  const f = fixture(t);
  const rust = { CODE_SANDBOX_SUPERVISOR_IMPL: 'rust', SANDBOX_BRIDGE_IMPL: 'rust' };
  const failed = f.run({ ...rust, SANDBOX_BRIDGE_PREFLIGHT_IMPL: 'rust', NOEVIA_TEST_PREFLIGHT_FAIL: '1' });
  assert.equal(failed.status, 2);
  assert.match(failed.stderr, /pinned sandbox bridge preflight failed/);
  assert.deepEqual(failed.events, ['native-preflight:bridge-wasm:1']);
  for (const value of ['', 'auto', 'js']) {
    const run = f.run({ ...rust, SANDBOX_BRIDGE_PREFLIGHT_IMPL: value });
    assert.equal(run.status, 2, value);
    assert.match(run.stderr, /unknown SANDBOX_BRIDGE_PREFLIGHT_IMPL/);
    assert.deepEqual(run.events, []);
  }
  fs.chmodSync(f.immutable, 0o755);
  fs.rmSync(f.files.imageCheck);
  fs.symlinkSync(f.files.opencode, f.files.imageCheck);
  fs.chmodSync(f.immutable, 0o555);
  const linked = f.run({ ...rust, SANDBOX_BRIDGE_PREFLIGHT_IMPL: 'rust' });
  assert.equal(linked.status, 2);
  assert.match(linked.stderr, /native image check is unavailable/);
  assert.deepEqual(linked.events, []);
  f.remove('imageCheck');
  const missing = f.run({ ...rust, SANDBOX_BRIDGE_PREFLIGHT_IMPL: 'rust' });
  assert.equal(missing.status, 2);
  assert.match(missing.stderr, /native image check is unavailable/);
  assert.deepEqual(missing.events, []);
});
