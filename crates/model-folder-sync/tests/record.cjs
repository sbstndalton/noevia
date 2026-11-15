'use strict';
// Records noevia-core's server/model-folder-sync.cjs over scripted hosts: hand scenarios plus seeded ones.
// Each case keeps its scenario (the input tests/common/mod.rs reads too) and what Node did: every run()
// report as JSON.stringify prints it, the report of a scan started during a registration, the host calls
// in order, the log lines and the state file after the last scan.
//
// Two named differences (crate docs, noevia#2841 items 3 and 4) are applied here, so the replay compares like
// with like: a 404 that is not the manager's own "no such file" answer (no `missing: true`) reaches Node as a
// 503 (the Rust port retries it; Node would remember it for good), and a scan whose lease is lost after the
// held write is rewritten into the Rust shape from the batch Node wrote: the report gains the models set up
// and the files that failed, and the log says both before the failure line Node printed.
//
//   NOEVIA_CORE_CHECKOUT=<core checkout> node crates/model-folder-sync/tests/record.cjs \
//     > crates/model-folder-sync/tests/fixtures/node-folder-sync.v1.json
const fs = require('node:fs'), os = require('node:os'), path = require('node:path'), crypto = require('node:crypto');

const PINNED = 'bc22799ecf808bd92053f1c79afcbf199321618444e4ec55bb9e3bd53c1266d9';
const core = process.env.NOEVIA_CORE_CHECKOUT;
if (!core) { console.error('NOEVIA_CORE_CHECKOUT is required'); process.exit(2); }
const file = path.join(core, 'server', 'model-folder-sync.cjs');
const sha = crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
if (sha !== PINNED) { console.error(`model-folder-sync.cjs is ${sha}, the recorder is pinned to ${PINNED}`); process.exit(2); }
const { createFolderSync } = require(file);

async function play(scenario) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'folder-sync-rec-'));
  const stateFile = path.join(dir, 'model-folder-sync.json');
  try {
    if (typeof scenario.state === 'string') fs.writeFileSync(stateFile, scenario.state);
    const q = (k) => [...(scenario[k] || [])];
    const busyQ = q('busy'), listQ = q('list'), holdQ = q('hold'), reloadQ = q('reload');
    const registerQ = Object.fromEntries(Object.entries(scenario.register || {}).map(([k, v]) => [k, [...v]]));
    const calls = [], logs = [];
    let clock = 1000, reentry = null, sync, lost = null, scanFailed = [];
    const nextReload = () => (reloadQ.length ? reloadQ.shift() : true);
    const nodeStatus = (f) => (f.status === 404 && f.missing !== true ? 503 : f.status);
    const fault = (f) => Object.assign(Error(f.message ?? ''), f.status == null ? {} : { status: nodeStatus(f) });
    const writePresets = async (write, reloadIf) => {
      calls.push('write:begin');
      scanFailed = [];
      const h = holdQ.length ? holdQ.shift() : 'ok';
      if (h === 'refused') { calls.push('write:refused'); throw Object.assign(Error('busy'), { status: 409, holdRefused: true }); }
      if (h && typeof h === 'object' && 'fail' in h) { calls.push('write:failed'); throw Error(h.fail); }
      const written = await write();
      if (h && typeof h === 'object' && 'lost' in h) {
        calls.push('write:lost');
        lost = { added: [...written], failed: [...scanFailed] };
        throw Object.assign(Error(h.lost), { coverageLost: true });
      }
      const asked = reloadIf(written);
      calls.push(`write:end:${asked}`);
      if (!asked) return { written, reload: null };
      calls.push('reload');
      return { written, reload: { ok: nextReload() === true } };
    };
    sync = createFolderSync({
      stateFile,
      listUnregistered: async () => {
        calls.push('list');
        const v = listQ.length ? listQ.shift() : { ok: [] };
        if (v.fail) throw fault(v.fail);
        // Named difference (noevia#2841 item 2): the Rust port registers a stem listed twice once; Node is
        // handed the de-duplicated listing, so the second register (409, remembered) is not recorded.
        return [...new Set(v.ok)];
      },
      register: async (stem) => {
        calls.push(`register:${stem}`);
        if (scenario.reenterAt === stem && reentry === null) reentry = JSON.stringify(await sync.run());
        const list = registerQ[stem] || [];
        const v = list.length ? list.shift() : 'ok';
        if (v === 'ok') return;
        if (![400, 409, 404].includes(nodeStatus(v))) scanFailed.push(`${stem} (${v.message || 'error'})`);
        throw fault(v);
      },
      reloadPresets: async () => {
        calls.push('reload');
        const r = nextReload();
        if (r === null) throw Error('reload failed');
        return { ok: r };
      },
      writePresets: scenario.held ? writePresets : null,
      busy: () => {
        calls.push('busy');
        const v = busyQ.length ? busyQ.shift() : false;
        if (typeof v !== 'boolean') throw Error('no manager');
        return v;
      },
      log: (line) => logs.push(line),
      now: () => clock++,
      setTimer: () => { throw Error('no timers in the recorder'); },
      clearTimer: () => {},
    });
    const reports = [];
    for (let i = 0; i < (scenario.runs || 1); i++) {
      lost = null;
      const report = await sync.run();
      if (!lost) { reports.push(JSON.stringify(report)); continue; }
      // Named difference (noevia#2841 item 4): what the lost write did, then Node's own failure line.
      const failure = logs.pop(), n = lost.added.length;
      if (n) logs.push(`[models] set up ${n} new model${n === 1 ? '' : 's'} from the models folder: ${lost.added.join(', ')}. The engine will offer them after its next reload.`);
      if (lost.failed.length) logs.push(`[models] could not set up: ${lost.failed.join(', ')}`);
      logs.push(failure);
      reports.push(JSON.stringify({ added: lost.added, failed: lost.failed, error: report.error }));
    }
    let stateAfter = null;
    try { stateAfter = fs.readFileSync(stateFile, 'utf8'); } catch { /* none */ }
    return { reports, reentry, calls, logs, stateAfter };
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

const refuse = (status, message) => ({ status, message });
// The manager's own 404 for a name no model file matches (the only permanent 404).
const gone = () => ({ status: 404, message: 'model manager HTTP 404', missing: true });
const hand = [
  ['two new files, then nothing', { list: [{ ok: ['qa-a', 'qa-b'] }, { ok: [] }], runs: 2 }],
  ['refused once, never again', { list: [{ ok: ['qa-head'] }, { ok: ['qa-head'] }], register: { 'qa-head': [refuse(400, 'draft heads are not registered on their own')] }, runs: 2 }],
  ['transient then ok, reload not ok', { list: [{ ok: ['qa-later'] }, { ok: ['qa-later'] }], register: { 'qa-later': [refuse(502, 'model manager unreachable')] }, reload: [false], runs: 2 }],
  ['reload throws', { list: [{ ok: ['qa-a'] }], reload: [null] }],
  ['no status, no message', { list: [{ ok: ['qa-x'] }], register: { 'qa-x': [refuse(null, '')] } }],
  ['scan offline', { list: [{ fail: { message: 'offline' } }] }],
  ['scan fails with an empty message', { list: [{ fail: { status: 503, message: '' } }] }],
  ['#872 busy, then busy mid-scan, then free', { busy: [true, false, false, true, false, false, false], list: [{ ok: ['qa-a', 'qa-b'] }, { ok: ['qa-a', 'qa-b'] }], runs: 3 }],
  ['busy throws', { busy: ['throw'], list: [{ ok: ['qa-x'] }] }],
  ['#2276 refused hold defers', { held: true, list: [{ ok: ['qa-later'] }], hold: ['refused'] }],
  ['#2276 one hold for the batch', { held: true, list: [{ ok: ['qa-one', 'qa-two'] }, { ok: ['qa-one', 'qa-two'] }], hold: ['refused', 'ok'], runs: 2 }],
  ['held, nothing set up, no reload', { held: true, list: [{ ok: ['qa-bad'] }], register: { 'qa-bad': [refuse(409, 'taken')] } }],
  ['held, hold fails', { held: true, list: [{ ok: ['qa-a'] }], hold: [{ fail: 'engine unavailable' }] }],
  ['held, hold fails without a message', { held: true, list: [{ ok: ['qa-a'] }], hold: [{ fail: '' }] }],
  ['held, lease lost after the write', { held: true, list: [{ ok: ['qa-a', 'qa-b'] }], register: { 'qa-b': [gone()] }, hold: [{ lost: 'The maintenance lease was lost, so this change stopped.' }] }],
  ['held, lease lost with a failure and two set up', { held: true, list: [{ ok: ['qa-a', 'qa-b', 'qa-c'] }, { ok: ['qa-c'] }], register: { 'qa-c': [refuse(500, 'boom')] }, hold: [{ lost: 'lost' }], runs: 2 }],
  ['held, lease lost without a message, nothing set up', { held: true, list: [{ ok: ['qa-a'] }], register: { 'qa-a': [refuse(409, 'taken')] }, hold: [{ lost: '' }] }],
  ['404 without the manager answer is retried', { list: [{ ok: ['qa-new'] }, { ok: ['qa-new'] }, { ok: ['qa-new'] }], register: { 'qa-new': [refuse(404, 'model manager HTTP 404'), gone()] }, runs: 3 }],
  ['held 404 without the manager answer', { held: true, list: [{ ok: ['qa-a', 'qa-b'] }], register: { 'qa-a': [refuse(404, '')] } }],
  ['held, empty list takes no hold', { held: true, list: [{ ok: [] }] }],
  ['held, reload not ok', { held: true, list: [{ ok: ['qa-a'] }], reload: [false] }],
  ['scan during a scan', { list: [{ ok: ['qa-a'] }], reenterAt: 'qa-a' }],
  ['duplicate stem in one listing', { list: [{ ok: ['qa-a', 'qa-a'] }], register: { 'qa-a': ['ok', refuse(409, 'taken')] } }],
  ['state file seeds the list', { state: '{"skip":["qa-b"]}', list: [{ ok: ['qa-a', 'qa-b'] }] }],
  ['state file skip is a string', { state: '{"skip":"qa"}', list: [{ ok: ['q', 'qa'] }], register: { qa: [refuse(400, 'no')] } }],
  ['state file unreadable', { state: '{', list: [{ ok: ['qa-a'] }] }],
  ['state file null', { state: 'null', list: [{ ok: ['qa-a'] }] }],
  ['state file skip not iterable', { state: '{"skip":7}', list: [{ ok: ['qa-a'] }] }],
  ['state file duplicates', { state: '{"skip":["qa-a","qa-a"]}', list: [{ ok: ['qa-a', 'qa-c'] }], register: { 'qa-c': [refuse(400, 'no')] } }],
  ['state file keeps the last 500', { state: JSON.stringify({ skip: Array.from({ length: 500 }, (_, i) => `qa-old-${i}`) }), list: [{ ok: ['qa-new'] }], register: { 'qa-new': [refuse(400, 'no')] } }],
  ['names that need escaping', { list: [{ ok: ['qa "q"', 'qa ü\\x', 'qa line'] }], register: { 'qa "q"': [refuse(409, 'a "quoted" no')] } }],
  ['one model, singular', { list: [{ ok: ['qa-only'] }] }],
];

// mulberry32
function rng(seed) { return () => { seed |= 0; seed = (seed + 0x6D2B79F5) | 0; let t = Math.imul(seed ^ (seed >>> 15), 1 | seed); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
const STEMS = ['qa-a', 'qa-b', 'qa-c', 'qa-d', 'qa ü'];
const OUTCOMES = ['ok', 'ok', 'ok', refuse(400, 'no'), refuse(409, 'taken'), refuse(404, 'gone'), gone(), refuse(500, 'boom'), refuse(null, ''), refuse(502, 'model manager unreachable')];
const LIST_FAILS = [{ status: 503, message: 'model manager HTTP 503' }, { message: 'model manager HTTP unreachable' }, { message: '' }];
const HOLDS = ['ok', 'ok', 'refused', { fail: 'engine unavailable' }, { fail: '' }, { lost: 'The maintenance lease was lost, so this change stopped.' }];
const STATES = ['{"skip":["qa-b"]}', '{"skip":"qa"}', 'garbage', '{"skip":["qa-a","qa-a"]}', '{"skip":[]}'];
function seeded(seed) {
  const r = rng(seed), pick = (a) => a[Math.floor(r() * a.length)], n = (k) => Math.floor(r() * (k + 1));
  const runs = 1 + n(2), held = r() < 0.5;
  const list = Array.from({ length: runs }, () => r() < 0.85
    ? { ok: Array.from({ length: n(4) }, () => pick(STEMS)) }
    : { fail: pick(LIST_FAILS) });
  const register = {};
  for (const s of STEMS) if (r() < 0.6) register[s] = Array.from({ length: n(3) }, () => pick(OUTCOMES));
  const s = { held, runs, list, register,
    busy: Array.from({ length: n(6) }, () => pick([false, false, false, true, 'throw'])),
    hold: Array.from({ length: n(2) }, () => pick(HOLDS)),
    reload: Array.from({ length: n(3) }, () => pick([true, false, null])) };
  if (r() < 0.25) s.state = pick(STATES);
  if (r() < 0.1) s.reenterAt = pick(STEMS);
  return s;
}

(async () => {
  const cases = [];
  for (const [name, scenario] of hand) cases.push({ name, scenario, out: await play(scenario) });
  for (let i = 1; i <= 300; i++) { const scenario = seeded(i); cases.push({ name: `seeded ${i}`, scenario, out: await play(scenario) }); }
  process.stdout.write(JSON.stringify({ version: 1, source: { file: 'server/model-folder-sync.cjs', sha256: PINNED }, cases }, null, 1) + '\n');
})().catch((e) => { console.error(e); process.exit(1); });
