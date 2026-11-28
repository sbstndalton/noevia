'use strict';
const test = require('node:test'), assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const { createDecisionLog, summarize } = require('./decision-log.cjs');

test('appends text-free lines, rotates at the bound, and never throws', (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-dlog-')); t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const log = createDecisionLog({ dir, maxBytes: 300, now: () => new Date('2026-09-22T08:00:00Z'), echo: null });
  for (let i = 0; i < 10; i++) log('route', { selected: 'smart', options: 3, margin: 0.3, ms: 500, fellBack: null });
  const current = fs.readFileSync(path.join(dir, 'system-one-decisions.jsonl'), 'utf8').trim().split('\n');
  assert.ok(fs.existsSync(path.join(dir, 'system-one-decisions.jsonl.1')), 'rotated');
  assert.ok(fs.statSync(path.join(dir, 'system-one-decisions.jsonl')).size <= 300);
  assert.deepEqual(JSON.parse(current[0]), { at: '2026-09-22T08:00:00.000Z', kind: 'route', selected: 'smart', options: 3, margin: 0.3, ms: 500, fellBack: null });
  assert.equal(fs.statSync(path.join(dir, 'system-one-decisions.jsonl')).mode & 0o777, 0o600);
  createDecisionLog({ dir: path.join(dir, 'missing', 'deeper'), echo: null })('route', {}); // unwritable: silently skipped
});

test('summary counts selections, fallbacks and margin buckets', () => {
  const s = summarize([
    JSON.stringify({ kind: 'route', selected: 'fast', margin: 0.02, fellBack: null }),
    JSON.stringify({ kind: 'route', selected: 'legacy', margin: null, fellBack: 'deadline' }),
    JSON.stringify({ kind: 'route', selected: 'code', margin: 0.5, fellBack: null }),
    JSON.stringify({ kind: 'supervise', action: 'verify', fellBack: null }), 'not json']);
  assert.deepEqual(s.route.selected, { fast: 1, legacy: 1, code: 1 });
  assert.deepEqual(s.route.fellBack, { deadline: 1 });
  assert.deepEqual(s.route.margin, { '<0.05': 1, '0.05-0.2': 0, '>=0.2': 1 });
  assert.deepEqual(s.supervise, { n: 1, action: { verify: 1 }, fellBack: {}, cause: {} });
});

// #3102: the front (noevia-server) and Core append to and rotate the same file. Writers in separate
// processes, released together right at the cap: exactly one rotation, every record kept once, whole lines.
const WORKER = `
const { createDecisionLog } = require(process.argv[1]);
const [dir, id, n, maxBytes, startAt] = process.argv.slice(2);
const log = createDecisionLog({ dir, maxBytes: Number(maxBytes), echo: null });
while (Date.now() < Number(startAt)) { /* start together */ }
for (let i = 0; i < Number(n); i++) log('route', { w: Number(id), i, pad: 'x'.repeat(40) });
`;

function readRecords(dir) {
  const file = path.join(dir, 'system-one-decisions.jsonl');
  const read = (f) => { try { return fs.readFileSync(f, 'utf8'); } catch { return ''; } };
  return { backup: read(`${file}.1`), current: read(file) };
}

test('concurrent writers in several processes rotate once at the cap and keep every record (#3102)', async (t) => {
  const { spawn } = require('node:child_process');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-dlog-race-')); t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const workers = 8, each = 60;
  const lineBytes = Buffer.byteLength(JSON.stringify({ at: new Date().toISOString(), kind: 'route', w: 0, i: 10, pad: 'x'.repeat(40) }) + '\n');
  const maxBytes = Math.floor(workers * each * lineBytes * 0.7); // total ≈ 1.4 × cap: exactly one rotation
  // Start just under the cap so the first writes of every process race the rotation.
  fs.writeFileSync(path.join(dir, 'system-one-decisions.jsonl'), '', { mode: 0o600 });
  const startAt = Date.now() + 400;
  await Promise.all(Array.from({ length: workers }, (_, id) => new Promise((resolve, reject) => {
    const c = spawn(process.execPath, ['-e', WORKER, path.join(__dirname, 'decision-log.cjs'), dir, String(id), String(each), String(maxBytes), String(startAt)], { stdio: 'inherit' });
    c.on('error', reject); c.on('exit', (code) => (code === 0 ? resolve() : reject(new Error(`worker ${id} exited ${code}`))));
  })));
  const { backup, current } = readRecords(dir);
  assert.ok(backup.length > 0, 'rotated once');
  assert.ok(Buffer.byteLength(backup) <= maxBytes && Buffer.byteLength(current) <= maxBytes, 'each file within the cap');
  const seen = new Map();
  for (const raw of (backup + current).split('\n').filter(Boolean)) {
    const e = JSON.parse(raw); // a torn or interleaved line would throw here
    const key = `${e.w}:${e.i}`; seen.set(key, (seen.get(key) || 0) + 1);
  }
  for (let w = 0; w < workers; w++) for (let i = 0; i < each; i++) assert.equal(seen.get(`${w}:${i}`), 1, `record ${w}:${i} kept once`);
  assert.equal(seen.size, workers * each);
  assert.ok(!fs.existsSync(path.join(dir, 'system-one-decisions.jsonl.lock')), 'lock released');
});

test('a held lock blocks the rotation but never the line; a stale lock is broken (#3102)', (t) => {
  const { LOCK_STALE_MS } = require('./decision-log.cjs');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'noevia-dlog-lock-')); t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, 'system-one-decisions.jsonl'), lock = `${file}.lock`;
  fs.writeFileSync(file, 'y'.repeat(290) + '\n');
  fs.writeFileSync(lock, '1'); // another live writer holds it
  createDecisionLog({ dir, maxBytes: 300, echo: null, lockWaitMs: 20 })('route', { selected: 'fast' });
  assert.ok(!fs.existsSync(`${file}.1`), 'no rotation without the lock');
  assert.match(fs.readFileSync(file, 'utf8'), /"selected":"fast"/, 'the line is still kept');
  assert.ok(fs.existsSync(lock), "another writer's lock is left alone");
  const old = (Date.now() - LOCK_STALE_MS - 1000) / 1000; fs.utimesSync(lock, old, old); // its writer died
  createDecisionLog({ dir, maxBytes: 300, echo: null, lockWaitMs: 20 })('route', { selected: 'smart' });
  assert.ok(fs.existsSync(`${file}.1`), 'rotated once the stale lock was broken');
  assert.match(fs.readFileSync(file, 'utf8'), /"selected":"smart"/);
  assert.ok(!fs.existsSync(lock), 'released');
});
