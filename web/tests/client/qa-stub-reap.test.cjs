'use strict';
// The browser QA stub server must never be left running: a stop signal ends it, a killed start script cannot orphan it, and the runner ends every script's
// process group when it is stopped or finishes (a stub left on the build host made chat_turn_nodeoff fail on the build host).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const net = require('node:net');
const path = require('node:path');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..', '..');
const STUB = path.join(ROOT, 'qa', 'v2-stub-server.cjs');
const RUNNER = path.join(ROOT, 'scripts', 'qa-ci', 'run.cjs');

const freePort = () => new Promise((res, rej) => { const s = net.createServer(); s.once('error', rej); s.listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => res(port)); }); });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const alive = (pid) => {
  try { process.kill(pid, 0); } catch { return false; }
  try { return !/^\d+ \(.*\) Z/.test(fs.readFileSync(`/proc/${pid}/stat`, 'utf8')); } catch { return true; } // a zombie has already ended
};
async function waitFor(fn, ms, what) {
  const end = Date.now() + ms;
  for (;;) { const v = await fn(); if (v) return v; if (Date.now() > end) throw new Error(`timed out waiting for ${what}`); await sleep(50); }
}
const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'qa-stub-reap-'));
const withDist = (dir) => { const d = path.join(dir, 'dist'); fs.mkdirSync(d); fs.writeFileSync(path.join(d, 'index.html'), '<!doctype html>'); return d; };
// What a QA script does: start the stub, say so once it answers, then either finish (leaving the stub running) or stay busy (HANG=1).
const stubSource = `const { spawn } = require('node:child_process');
const fs = require('node:fs');
fs.writeFileSync(process.env.PID_FILE + '.script', String(process.pid)); // first, so a test can end this script even if the stub never starts
const c = spawn(process.execPath, [process.env.STUB, process.env.STUB_PORT], { stdio: ['ignore', 'pipe', 'ignore'] });
c.stdout.on('data', (d) => {
  if (!String(d).includes('v2 stub on') || fs.existsSync(process.env.PID_FILE)) return;
  fs.writeFileSync(process.env.PID_FILE, String(c.pid));
  console.log('PASS: started a stub');
  c.stdout.destroy(); c.unref();
  if (process.env.HANG !== '1') process.exit(0);
});
if (process.env.HANG === '1') setInterval(() => {}, 1000);
`;
const pidOf = (file) => () => { try { return Number(fs.readFileSync(file, 'utf8')) || 0; } catch { return 0; } };
// Never a pid of 0, 1 or less: kill(0) would take the test's own process group with it.
const killQuietly = (pid) => { if (pid > 1) { try { process.kill(pid, 'SIGKILL'); } catch { /* gone */ } } };
// The runner starts every script as the leader of a group of its own; ending that group ends the script and any stub it started, even one whose pid was never written down.
const killGroup = (pid) => { if (pid > 1) { try { process.kill(-pid, 'SIGKILL'); } catch { /* gone */ } } };

test('the stub server ends on a stop signal', async () => {
  const dir = tmp();
  const port = await freePort();
  const child = spawn(process.execPath, [STUB, String(port)], { env: { ...process.env, QA_DIST: withDist(dir) }, stdio: ['ignore', 'pipe', 'ignore'] });
  let up = false;
  child.stdout.on('data', (d) => { if (String(d).includes('v2 stub on')) up = true; });
  try {
    await waitFor(() => up, 15000, 'the stub to start');
    child.kill('SIGTERM');
    await waitFor(() => !alive(child.pid), 5000, 'the stub to end after SIGTERM');
  } finally { killQuietly(child.pid); fs.rmSync(dir, { recursive: true, force: true }); }
});

test('a stub whose start script was killed ends by itself', async () => {
  const dir = tmp();
  const pidFile = path.join(dir, 'stub.pid');
  const parentJs = path.join(dir, 'parent.cjs');
  fs.writeFileSync(parentJs, stubSource);
  const port = await freePort();
  const parent = spawn(process.execPath, [parentJs], { env: { ...process.env, QA_DIST: withDist(dir), STUB, STUB_PORT: String(port), PID_FILE: pidFile, HANG: '1' }, stdio: 'ignore' });
  let stub = 0;
  try {
    stub = await waitFor(pidOf(pidFile), 10000, 'the start script to start the stub');
    assert.ok(alive(stub), 'the stub is running while its start script is');
    parent.kill('SIGKILL'); // no chance to close anything
    await waitFor(() => !alive(stub), 8000, 'the orphaned stub to end');
  } finally { killQuietly(parent.pid); if (stub) killQuietly(stub); fs.rmSync(dir, { recursive: true, force: true }); }
});

// A tree like the repo's: qa/ with one script that starts a stub and ignores it, run through the real runner.
function runnerTree() {
  const dir = tmp();
  fs.mkdirSync(path.join(dir, 'qa'));
  fs.copyFileSync(STUB, path.join(dir, 'qa', 'v2-stub-server.cjs'));
  const pidFile = path.join(dir, 'stub.pid');
  return { dir, pidFile, dist: withDist(dir), write: (name) => fs.writeFileSync(path.join(dir, 'qa', name), stubSource) };
}
const runnerEnv = (t, port, script, hang) => ({ ...process.env, HANG: hang ? '1' : '0', QA_APP_ROOT: t.dir, QA_DIST: t.dist, PLAYWRIGHT_MODULE: 'x', QA_CHROME_PATH: 'x', QA_SCRIPTS: script, QA_SHOTS_ROOT: path.join(t.dir, 'shots'), QA_STUB_KEEP: '1', STUB, STUB_PORT: String(port), PID_FILE: t.pidFile });

test('after a run, no stub is left (the script never stopped it)', async () => {
  const t = runnerTree();
  t.write('leaky.cjs'); // prints PASS and exits, the stub still running
  const port = await freePort();
  const runner = spawn(process.execPath, [RUNNER], { env: runnerEnv(t, port, 'leaky.cjs'), stdio: 'ignore' });
  let stub = 0;
  try {
    stub = await waitFor(pidOf(t.pidFile), 15000, 'the script to start its stub');
    await waitFor(() => runner.exitCode !== null, 20000, 'the runner to finish');
    assert.equal(runner.exitCode, 0);
    await waitFor(() => !alive(stub), 5000, 'the stub the script left running to be gone when the run is over');
  } finally { runner.kill('SIGKILL'); if (stub) killQuietly(stub); killGroup(scriptPid(t)()); fs.rmSync(t.dir, { recursive: true, force: true }); }
});

const scriptPid = (t) => pidOf(t.pidFile + '.script');

test('stopping the runner (SIGTERM, a job time limit) ends the scripts and their stubs', async () => {
  const t = runnerTree();
  t.write('hangs.cjs'); // still running when the runner is stopped
  const port = await freePort();
  const runner = spawn(process.execPath, [RUNNER], { env: runnerEnv(t, port, 'hangs.cjs', true), stdio: 'ignore' });
  let stub = 0, script = 0;
  try {
    stub = await waitFor(pidOf(t.pidFile), 15000, 'the script to start its stub');
    script = scriptPid(t)();
    assert.ok(alive(stub) && alive(script));
    runner.kill('SIGTERM');
    await waitFor(() => runner.exitCode !== null || runner.signalCode !== null, 8000, 'the runner to stop');
    await waitFor(() => !alive(stub), 8000, 'the stub to end with the runner');
    await waitFor(() => !alive(script), 8000, 'the script to end with the runner');
  } finally { runner.kill('SIGKILL'); if (stub) killQuietly(stub); killGroup(script || scriptPid(t)()); fs.rmSync(t.dir, { recursive: true, force: true }); }
});

test('a runner that is killed outright (SIGKILL) still ends its stubs', async () => {
  const t = runnerTree();
  t.write('hangs.cjs');
  const port = await freePort();
  const env = runnerEnv(t, port, 'hangs.cjs', true);
  delete env.QA_STUB_KEEP; // the real setting: the stub watches its runner
  const runner = spawn(process.execPath, [RUNNER], { env, stdio: 'ignore' });
  let stub = 0, script = 0;
  try {
    stub = await waitFor(pidOf(t.pidFile), 15000, 'the script to start its stub');
    script = scriptPid(t)();
    runner.kill('SIGKILL'); // runs no handler: only the stub watching the runner can end the stub
    await waitFor(() => !alive(stub), 8000, 'the stub to end after the runner was killed');
  } finally { runner.kill('SIGKILL'); if (stub) killQuietly(stub); killGroup(script || scriptPid(t)()); fs.rmSync(t.dir, { recursive: true, force: true }); }
});
