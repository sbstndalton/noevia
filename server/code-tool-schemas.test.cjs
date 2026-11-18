'use strict';
const skipWasm = !require('node:fs').existsSync(process.env.DAV_PARSE_WASM || require('./dav-parse-wasm.cjs').DEFAULT_WASM) && process.env.DAV_PARSE_WASM_REQUIRED !== '1' && 'dav-parse.wasm not built';
// Guards a wrong test signature (options passed twice makes node:test take the second object as the body, so the body never runs and the
// test reports ok): when the module is there, every guarded body must have run.
let ran = 0;
// The Executor guard (#704): per-action schemas at the ACP boundary, the structured violation the
// agent gets back, the three-strike block, and that nothing changes with the flag off.
// Synthetic repositories and a scripted agent only; no model, no network.
const test = require('node:test'), assert = require('node:assert/strict');
const withoutReason = (o) => { const { _meta, ...rest } = o || {}; return rest; };
const reasonOf = (o) => o?._meta?.noevia?.reason;
const { ACTIONS } = require('./code-actions.cjs');
const {
  MAX_VIOLATIONS, ACP_KINDS, checkToolCall, checkFsCall, createExecutorGuard, executorGuardFlag, useExecutorGuard,
} = require('./code-tool-schemas.cjs');

const ROOT = '/work/tree';

// ── The schemas, on their own ────────────────────────────────────────────────────────────────

test('well-formed calls from the harnesses noevia runs pass every schema', { skip: skipWasm }, () => {
  ran++;
  const ok = [
    // OpenCode, measured in experiments/acp-spike (removed in #846; git history at cc1bc4a9): an edit names `filepath` + `diff` and a location.
    { toolCallId: 'c1', kind: 'edit', title: `${ROOT}/median.js`, locations: [{ path: `${ROOT}/median.js` }], rawInput: { filepath: `${ROOT}/median.js`, diff: '@@' } },
    { toolCallId: 'c2', kind: 'execute', title: 'node test.js', rawInput: { command: 'node test.js', cwd: ROOT } },
    // pi bridge: bash as `execute`, write as `edit` with `path`, grep as `search`.
    { toolCallId: 'pi-bash', kind: 'execute', title: 'ls', rawInput: { command: 'ls -la' } },
    { toolCallId: 'pi-write', kind: 'edit', title: 'write', rawInput: { path: 'src/x.js', content: 'x'.repeat(100000) }, locations: [{ path: 'src/x.js' }] },
    { toolCallId: 'pi-grep', kind: 'search', title: 'grep', rawInput: { pattern: 'TODO', path: '.' } },
    { toolCallId: 'r', kind: 'read', rawInput: { filePath: `${ROOT}/a.txt` }, locations: [{ path: `${ROOT}/a.txt`, line: 3 }] },
    { kind: 'think', title: 'Thinking' },
    { kind: 'fetch', rawInput: { url: 'https://registry.npmjs.org/x' } },
    { kind: 'execute', rawInput: { command: ['npm', 'test'] } },
    { kind: 'other', title: 'todowrite', rawInput: { todos: [{ content: 'x' }] } },
    { toolCallId: 'only-id' },
  ];
  for (const call of ok) assert.equal(checkToolCall(call), null, JSON.stringify(call).slice(0, 80));
});

test('each malformed call names the argument that is wrong, with a hint for its kind', { skip: skipWasm }, () => {
  ran++;
  const bad = [
    [{ kind: 'execute', rawInput: {} }, '$.rawInput.command', /Missing command/],
    [{ kind: 'execute' }, '$.rawInput.command', /Missing command/],
    [{ kind: 'execute', rawInput: { command: 42 } }, '$.rawInput.command', /expected string \| array/],
    [{ kind: 'execute', rawInput: { command: 'ls', cwd: '' } }, '$.rawInput.cwd', /Empty path/],
    [{ kind: 'execute', rawInput: 'rm -rf /' }, '$.rawInput', /expected object/],
    [{ kind: 'edit', title: 'Edit', rawInput: { content: 'x' } }, '$.locations', /names no file/],
    [{ kind: 'edit', locations: [{ path: 'src/a\nb.js' }] }, '$.locations[0].path', /control character/],
    [{ kind: 'edit', locations: [{ line: 1 }] }, '$.locations[0]', /Missing required property path/],
    [{ kind: 'edit', locations: 'a.txt' }, '$.locations', /expected array/],
    [{ kind: 'delete', rawInput: { path: '' } }, '$.rawInput.path', /Empty path/],
    [{ kind: 'move', rawInput: { path: 'a\0b' } }, '$.rawInput.path', /NUL/],
    [{ kind: 'read', locations: [{ path: 'a\u001b[2Jb' }] }, '$.locations[0].path', /control character/],
    [{ kind: 'fetch', rawInput: { url: 42 } }, '$.rawInput.url', /expected string/],
    [{ kind: 'fetch', rawInput: {} }, '$.rawInput.url', /Missing URL/],
    [{ kind: 'launch_missiles', rawInput: { command: 'ls' } }, '$.kind', /Unknown tool kind/],
    [{ kind: 'think', toolCallId: 7 }, '$.toolCallId', /expected string/],
    [{ kind: 'other', rawInput: { path: ['a', 'b'] } }, '$.rawInput.path', /expected string/],
    [{ kind: 'execute', rawInput: { command: 'x'.repeat(64 * 1024 + 1) } }, '$.rawInput.command', /maxLength/],
  ];
  for (const [call, at, message] of bad) {
    const found = checkToolCall(call);
    assert.ok(found, JSON.stringify(call));
    assert.equal(found.path, at, JSON.stringify(call));
    assert.match(found.message, message, JSON.stringify(call));
    assert.ok(found.hint, 'a hint the agent can act on');
  }
  assert.ok(ACP_KINDS.includes('switch_mode') && ACP_KINDS.length === 10);
});

test('where a call points is never a strike: reads, writes, commands and fetches anywhere pass the shape check', { skip: skipWasm }, () => {
  ran++;
  // The policy behind the guard owns these: decide() refuses a write/move/delete outside the
  // workspace, a read or command elsewhere goes to the card (#113), and fs/* is checked on use.
  const elsewhere = [
    { kind: 'read', locations: [{ path: '../../outside.txt' }] },
    { kind: 'other', title: 'read outside the workspace', locations: [{ path: '/home/agent/.ssh/id_rsa' }], rawInput: { path: '/home/agent/.ssh/id_rsa', noeviaOutsideWorkspace: true } },
    { kind: 'edit', locations: [{ path: '/etc/passwd' }] },
    { kind: 'delete', rawInput: { path: '/etc/passwd' } },
    { kind: 'execute', rawInput: { command: 'ls', cwd: '/etc' } },
    { kind: 'fetch', rawInput: { url: 'file:///etc/passwd' } },
  ];
  for (const call of elsewhere) assert.equal(checkToolCall(call), null, JSON.stringify(call));
  assert.equal(checkFsCall('fs/read_text_file', { path: '/etc/shadow' }), null);
  assert.equal(checkFsCall('fs/write_text_file', { path: '../escape.txt', content: 'x' }), null);
});

test('fs/read_text_file and fs/write_text_file params have their own schemas', { skip: skipWasm }, () => {
  ran++;
  const opts = { maxBytes: 16 };
  assert.equal(checkFsCall('fs/read_text_file', { sessionId: 's', path: `${ROOT}/a.txt`, line: 2, limit: 1 }, opts), null);
  assert.equal(checkFsCall('fs/write_text_file', { sessionId: 's', path: 'b.txt', content: 'hello' }, opts), null);
  const cases = [
    ['fs/read_text_file', {}, '$', /Missing required property path/],
    ['fs/read_text_file', null, '$', /expected object/],
    ['fs/read_text_file', { path: 5 }, '$.path', /expected string/],
    ['fs/read_text_file', { path: '' }, '$.path', /Empty path/],
    ['fs/read_text_file', { path: 'a\u0000.txt' }, '$.path', /control character/],
    ['fs/read_text_file', { path: 'a.txt', line: 0 }, '$.line', /1 or more/],
    ['fs/read_text_file', { path: 'a.txt', limit: 2.5 }, '$.limit', /integer/],
    ['fs/write_text_file', { path: 'b.txt' }, '$', /Missing required property content/],
    ['fs/write_text_file', { path: 'b.txt', content: { text: 'x' } }, '$.content', /expected string/],
    ['fs/write_text_file', { path: 'b.txt', content: 'x'.repeat(17) }, '$.content', /larger than 16 bytes/],
    ['fs/write_text_file', { path: 'a\tb.txt', content: 'x' }, '$.path', /control character/],
  ];
  for (const [method, params, at, message] of cases) {
    const found = checkFsCall(method, params, opts);
    assert.ok(found, `${method} ${JSON.stringify(params)}`);
    assert.equal(found.path, at, `${method} ${JSON.stringify(params)}`);
    assert.match(found.message, message);
  }
});

test('the guard counts shape violations, gives each its structured correction, and blocks at the limit', { skip: skipWasm }, () => {
  ran++;
  const events = [], logs = [];
  let halted = 0;
  const guard = createExecutorGuard({ event: (type, data) => events.push({ type, data }), log: (e) => logs.push(e), onBlocked: () => halted++ });
  assert.equal(guard.permission({ kind: 'execute', rawInput: { command: 'ls' } }), null, 'a good call passes and is not counted');
  assert.equal(guard.readTextFile({ path: '/etc/hosts' }), null, 'a read elsewhere is not a strike');
  const v1 = guard.permission({ kind: 'execute', rawInput: {} }, ACTIONS.EXECUTE);
  assert.deepEqual(v1.violation, { message: 'Missing command at $.rawInput.command', path: '$.rawInput.command' });
  assert.equal(v1.type, 'schema_violation_correction', 'the Laya correction shape');
  assert.equal(v1.tool, 'session/request_permission');
  assert.deepEqual([v1.count, v1.limit, v1.blocked], [1, MAX_VIOLATIONS, false]);
  const decided = events.find((e) => e.type === 'approval.decided');
  assert.equal(decided.data.decision, 'denied');
  assert.equal(decided.data.automatic, true);
  assert.equal(decided.data.action, ACTIONS.EXECUTE);
  assert.match(decided.data.reason, /violation 1 of 3\). Correct the arguments and call the tool again. Missing command at \$\.rawInput\.command\. Send the shell command/);
  assert.deepEqual(decided.data.violation, v1);

  const second = guard.readTextFile({ path: 5 });
  assert.equal(second.code, -32602, 'an fs call has no reject outcome: it is an Invalid-params error');
  assert.equal(second.data.noeviaViolation.count, 2);
  assert.deepEqual(JSON.parse(second.message.split('\n')[1]).noeviaViolation, second.data.noeviaViolation, 'the message carries the same structure');
  const third = guard.writeTextFile({ path: 'x' });
  assert.equal(third.data.noeviaViolation.blocked, true);
  assert.match(third.message, /stopped the task/);
  assert.equal(guard.blocked, true);
  assert.equal(halted, 1);
  const step = events.filter((e) => e.type.startsWith('step.'));
  assert.deepEqual(step.map((e) => e.type), ['step.started', 'step.completed']);
  assert.equal(step[1].data.blocked, true);

  // Once blocked, even a good call is refused, and nothing more is counted or halted.
  const after = guard.permission({ kind: 'execute', rawInput: { command: 'ls' } });
  assert.equal(after.blocked, true);
  assert.equal(guard.violations, 3);
  assert.equal(halted, 1);
  const blocked = guard.blockedError();
  assert.equal(blocked.result.blocked, true);
  assert.equal(blocked.result.reason, 'executor_guard');
  assert.equal(blocked.result.violations.length, 3);
  assert.ok(logs.every((e) => !('content' in e)), 'the log never carries file content');
});

test('the deployment flag is off until installed, and off whenever its check misbehaves', { skip: skipWasm }, () => {
  ran++;
  assert.equal(executorGuardFlag.enabled(), false);
  try {
    useExecutorGuard(() => true); assert.equal(executorGuardFlag.enabled(), true);
    useExecutorGuard(() => 'yes'); assert.equal(executorGuardFlag.enabled(), false);
    useExecutorGuard(() => { throw Error('no store'); }); assert.equal(executorGuardFlag.enabled(), false);
    assert.throws(() => useExecutorGuard(true), TypeError);
  } finally { useExecutorGuard(() => false); }
});

// Removed with the Node Code executor (the Rust front's crates replay these): the createCodeHarness scripted-agent and over-ACP guard tests (11 tests).

test.after(() => { if (!skipWasm) assert.equal(ran, 6, 'a wasm-guarded test body did not run'); });
