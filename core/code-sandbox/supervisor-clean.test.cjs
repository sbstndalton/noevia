'use strict';
// A clean start: a task that has the sandbox to itself and finds nothing of an earlier one.
// Made-up directories and process lists stand in for the container's own.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const net = require('node:net');
const { createSupervisor, scratchMounts, emptyDir, otherProcesses, CLEAN_LINE } = require('./supervisor.cjs');

const until = async (fn, what) => {
  const end = Date.now() + 5000;
  while (!fn()) {
    assert.ok(Date.now() < end, `timed out: ${what}`);
    await new Promise((r) => setTimeout(r, 10));
  }
};

async function sandbox(t, { script = 'cat', others = () => [], ...more } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-clean-'));
  const [work, tmp, house] = ['work', 'tmp', 'house'].map((d) => path.join(root, d));
  for (const d of [work, tmp, house]) fs.mkdirSync(d);
  const logs = [];
  const sup = createSupervisor({ command: '/bin/sh', args: ['-c', script], root, graceMs: 50, useReaper: false,
    log: (line) => logs.push(line), scratch: () => [tmp, house], others, onOrphanSweep: () => {}, cleanMs: 200, ...more });
  const { port } = await sup.listen(0, '127.0.0.1');
  t.after(async () => { await sup.close(); fs.rmSync(root, { recursive: true, force: true }); });
  const start = (extra = {}, rest = '') => {
    const socket = net.connect(port, '127.0.0.1');
    const c = { socket, data: '', closed: false };
    socket.setEncoding('utf8');
    socket.on('data', (d) => { c.data += d; });
    socket.on('error', () => {});
    socket.on('close', () => { c.closed = true; });
    socket.write(JSON.stringify({ noevia: 'start', cwd: work, env: { PATH: '/usr/bin:/bin' }, ...extra }) + '\n' + rest);
    return c;
  };
  return { sup, tmp, house, logs, start };
}

test('a clean start finds nothing of an earlier task, says so first, and leaves nothing behind', async (t) => {
  const s = await sandbox(t, { script: 'ls -A "$T" "$H"; echo mine > "$T/mine"; cat'.replaceAll('$T', '../tmp').replaceAll('$H', '../house') });
  fs.mkdirSync(path.join(s.tmp, 'locked', 'deep'), { recursive: true });
  fs.writeFileSync(path.join(s.tmp, 'locked', 'deep', 'left-over'), 'x');
  fs.chmodSync(path.join(s.tmp, 'locked'), 0);
  fs.writeFileSync(path.join(s.house, '.left-over'), 'x');
  const c = s.start({ clean: true });
  await until(() => c.data.startsWith(CLEAN_LINE) && c.data.includes('../house:'), 'the agent ran');
  assert.ok(!c.data.includes('left-over') && !c.data.includes('locked'), c.data);
  c.socket.write('hello\n');
  await until(() => c.data.includes('hello'), 'the stream goes on as always');
  await until(() => fs.existsSync(path.join(s.tmp, 'mine')), 'the task wrote');
  c.socket.destroy();
  await until(() => s.sup.live() === 0, 'released');
  assert.deepEqual([fs.readdirSync(s.tmp), fs.readdirSync(s.house)], [[], []]);
});

test('a clean start is alone: not beside a running task, and nobody joins it', async (t) => {
  const s = await sandbox(t, { script: 'echo ready; cat' });
  const first = s.start();
  await until(() => first.data.includes('ready'), 'an ordinary task runs');
  const refused = s.start({ clean: true });
  await until(() => refused.closed, 'refused beside another');
  assert.match(refused.data, /needs it to itself/);
  assert.ok(!refused.data.includes('ready') && !refused.data.includes(CLEAN_LINE));
  first.socket.destroy();
  await until(() => s.sup.live() === 0, 'released');
  const alone = s.start({ clean: true });
  await until(() => alone.data.includes('ready'), 'runs alone');
  for (const extra of [{}, { clean: true }]) {
    const second = s.start(extra);
    await until(() => second.closed, 'nobody joins');
    assert.match(second.data, /busy with one task/);
  }
  alone.socket.destroy();
  await until(() => s.sup.live() === 0, 'released');
  const after = s.start();
  await until(() => after.data.includes('ready'), 'ordinary tasks run again');
  assert.ok(!after.data.includes(CLEAN_LINE), 'an ordinary start is answered as before');
});

test('a process that will not end refuses the start, and the next one until a clean-up works', async (t) => {
  let left = [];
  const s = await sandbox(t, { script: 'echo ready; cat', others: () => left });
  const c = s.start({ clean: true });
  await until(() => c.data.includes('ready'), 'clean at first');
  left = [4242];
  c.socket.destroy();
  await until(() => s.sup.live() === 0, 'given up');
  for (const extra of [{ clean: true }, {}]) {
    const next = s.start(extra);
    await until(() => next.closed, 'refused');
    assert.match(next.data, /could not be cleaned/);
    assert.ok(!next.data.includes('ready'));
    await until(() => s.sup.live() === 0, 'released');
  }
  left = [];
  const ok = s.start({}, 'early\n');
  await until(() => ok.data.includes('early'), 'what was sent while it cleaned is kept');
  assert.ok(ok.data.startsWith('ready'));
});

test('a directory that cannot be emptied refuses the start; its name is not logged', async (t) => {
  const s = await sandbox(t, { script: 'echo ready', scratch: () => ['/nowhere/secret-name'] });
  const c = s.start({ clean: true });
  await until(() => c.closed, 'refused');
  assert.match(c.data, /could not be cleaned/);
  assert.ok(!c.data.includes('ready') && !(c.data + s.logs.join('\n')).includes('secret-name'));
});

test('nothing may be sent before a clean start is confirmed', async (t) => {
  const s = await sandbox(t, { script: 'echo ready; cat' });
  const c = s.start({ clean: true }, 'early\n');
  await until(() => c.closed, 'refused');
  assert.ok(!c.data.includes('ready') && !c.data.includes(CLEAN_LINE));
});

test('only scratch mounts are emptied, and /tmp and the home must be among them', () => {
  const mounts = (...dirs) => dirs.map(([dir, type]) => `36 35 0:42 / ${dir} rw,nosuid - ${type} none rw`).join('\n');
  const all = [['/', 'overlay'], ['/dev', 'tmpfs'], ['/tmp', 'tmpfs'], ['/h/a\\040b', 'tmpfs'], ['/dev/mqueue', 'mqueue'], ['/work', 'ext4']];
  const writable = (d) => d !== '/dev';
  assert.deepEqual(scratchMounts({ mountinfo: mounts(...all), home: '/h/a b', writable }), ['/tmp', '/h/a b', '/dev/mqueue']);
  assert.throws(() => scratchMounts({ mountinfo: mounts(...all), home: '/work', writable }));
  assert.throws(() => scratchMounts({ mountinfo: mounts(['/h/x', 'tmpfs']), home: '/h/x', writable }));
  assert.throws(() => scratchMounts({ mountinfo: mounts(...all), home: '', writable }));
});

test('emptying removes a link, not what it points to', (t) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-clean-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  for (const d of ['scratch', 'kept']) fs.mkdirSync(path.join(root, d));
  fs.writeFileSync(path.join(root, 'kept', 'file'), 'x');
  fs.symlinkSync(path.join(root, 'kept'), path.join(root, 'scratch', 'link'));
  emptyDir(path.join(root, 'scratch'));
  assert.deepEqual(fs.readdirSync(path.join(root, 'scratch')), []);
  assert.deepEqual(fs.readdirSync(path.join(root, 'kept')), ['file']);
});

test('every other process is seen', { skip: process.platform !== 'linux' }, async () => {
  const child = require('node:child_process').spawn('/bin/sleep', ['60'], { detached: true });
  try {
    await until(() => otherProcesses().includes(child.pid), 'the child is listed');
    assert.ok(!otherProcesses().includes(process.pid));
  } finally { child.kill('SIGKILL'); }
});

test('a process that is just ending is waited for, and helped along', async (t) => {
  let swept = 0;
  const gone = Date.now() + 150;
  const s = await sandbox(t, { script: 'echo ready', cleanMs: 3000, others: () => (Date.now() < gone ? [4242] : []), onOrphanSweep: () => { swept++; } });
  const c = s.start({ clean: true });
  await until(() => c.data.includes('ready') || c.closed, 'an answer');
  assert.ok(c.data.startsWith(CLEAN_LINE) && c.data.includes('ready'), c.data);
  assert.ok(Date.now() >= gone && swept > 0);
});
