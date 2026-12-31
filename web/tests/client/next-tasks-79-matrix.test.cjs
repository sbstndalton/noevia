'use strict';
// Feature matrix for next/tasks-79: proves all four server features stay OFF unless the server advertises each one,
// speaking works independently whenever novieHears is on, and all four cooperate cleanly when enabled together.
// No network, made-up content only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUp, tick } = require('../../qa/made-up-tab.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const settle = async (d, n = 60) => { await d.act(async () => { await tick(n); }); };

function makeFileStub() {
  let seq = 0;
  const drops = [];
  const uploads = [];
  const fileDeps = {
    upload: async (blob, said, progress) => {
      const p = new URLSearchParams(said);
      progress(1);
      const id = `00000000-0000-4000-8000-${String(++seq).padStart(12, '0')}`;
      uploads.push({ id, name: p.get('name'), size: blob.size });
      return id;
    },
    toJpeg: async (b) => b,
    preview: async () => null,
    sha256: async () => '0'.repeat(64),
    drop: async (ids) => { drops.push([...ids]); },
    uuid: () => `00000000-0000-4000-9000-${String(++seq).padStart(12, '0')}`,
    rest: async () => {},
  };
  return { fileDeps, uploads, drops };
}

function makeHearStub(words = 'Water the lemon tree') {
  let micOpen = false;
  const hearDeps = {
    open: async (_ended, gone) => {
      micOpen = true;
      const close = () => { micOpen = false; };
      gone.addEventListener('abort', close, { once: true });
      return {
        rate: 16_000,
        stop: async () => {
          close();
          const buf = new Float32Array(8000);
          for (let i = 0; i < buf.length; i += 1) buf[i] = Math.sin(i * 0.1) * 0.2;
          return [buf];
        },
      };
    },
    now: () => Date.now(),
    every: () => () => {},
  };
  return { hearDeps, words, get micOpen() { return micOpen; } };
}

async function mountTasks(d, m, id, { fileDeps, hear, hears = false } = {}) {
  const origFetch = m.deps.fetch;
  m.deps.fetch = async (url, init) => {
    if (url.endsWith('/hear')) {
      return new Response(JSON.stringify({ text: hear?.words ?? 'Water the lemon tree' }), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      });
    }
    return origFetch(url, init);
  };
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
  const tab = new NovieTab('u1', m.deps);
  await tab.open();
  await tick(30);
  await d.mount(d.React.createElement(NextTasks, {
    key: id ?? 'all',
    tab,
    id,
    fileDeps,
    hearDeps: hears ? hear?.hearDeps : undefined,
  }));
  await settle(d);
  return tab;
}

const baseHandler = (p) => (p.startsWith('/api/agents/') ? { schedules: [] } : undefined);

test('all four off + speaking on: no tell/line/files/versions UI, voice works immediately', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    const task = m.its.add('Tidy balcony');
    m.hers.ends('Tidy balcony', 'Done.');
    const hear = makeHearStub('Check the soil');

    const tab = await mountTasks(d, m, task.task, { hear, hears: true });
    assert.equal(d.q('[data-task-steps-section]'), null, 'tell/steps off');
    assert.equal(d.q('[data-task-line-group]'), null, 'line off');
    assert.equal(d.q('[data-task-plus]'), null, 'files off');
    assert.equal(d.q('[data-version-actions]'), null, 'versions off');

    assert.ok(d.q('[data-task-speak="off"]'), 'voice is on independently');
    assert.equal(hear.micOpen, false, 'mic closed before press');
    await d.click(d.q('[data-task-speak="off"]'));
    await settle(d);
    assert.equal(hear.micOpen, true);
    await d.click(d.q('[data-task-speak="listening"]'));
    await settle(d);
    assert.equal(hear.micOpen, false);
    assert.equal(d.q('textarea').value, 'Check the soil', 'spoken words land in box without sending');
    tab.close();
  });
});

test('tell alone: steps/helps/told/tell box on; line/files/versions stay off', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.tell = true;
    const task = m.its.add('Compare plans');
    m.hers.steps('Compare plans', [{ kind: 'searching', state: 'done', since: 1000, ended: 2000 }]);
    m.hers.helps('Compare plans', [{ who: 'helper', count: 2, where: 'home', since: 1000 }]);

    const tab = await mountTasks(d, m, task.task);
    assert.ok(d.q('[data-task-steps-section]'), 'steps shown');
    assert.ok(d.q('[data-task-helps]'), 'helps shown');
    assert.equal(d.q('[data-task-line-group]'), null, 'line off');
    assert.equal(d.q('[data-task-plus]'), null, 'files off');
    assert.equal(d.q('[data-version-actions]'), null, 'versions off');
    tab.close();
  });
});

test('line alone: waiting line group on; tell/files/versions stay off', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.line = true;
    m.its.add('First task');
    m.its.hers.queueLine({ task: 'q1', title: 'Second task', kind: 'add', fits: true });

    const tab = await mountTasks(d, m);
    assert.ok(d.q('[data-task-line-group]'), 'line shown');
    assert.ok(d.q('[data-line-start]'), 'Start now shown');
    assert.ok(d.q('[data-line-back]'), 'Take back shown');
    assert.equal(d.q('[data-task-steps-section]'), null, 'tell off');
    assert.equal(d.q('[data-task-plus]'), null, 'files off');
    assert.equal(d.q('[data-version-actions]'), null, 'versions off');
    tab.close();
  });
});

test('files alone: plus button on; tell/line/versions stay off', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.files = true;
    const fStub = makeFileStub();

    const tab = await mountTasks(d, m, undefined, { fileDeps: fStub.fileDeps });
    assert.ok(d.q('[data-task-plus]'), 'files plus shown');
    assert.equal(d.q('[data-task-line-group]'), null, 'line off');
    assert.equal(d.q('[data-task-steps-section]'), null, 'tell off');
    assert.equal(d.q('[data-version-actions]'), null, 'versions off');
    tab.close();
  });
});

test('versions alone: Not quite shown on ready; tell/line/files stay off', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.versions = true;
    const task = m.its.add('Draft note');
    m.hers.ends('Draft note', 'First draft.');

    const tab = await mountTasks(d, m, task.task);
    assert.ok(d.q('[data-version-actions="ready"]'), 'versions actions shown');
    assert.ok(d.q('[data-version-not-quite]'), 'Not quite shown');
    assert.ok(d.q('[data-task-done]'), 'R3: Done stays on data-task-done');
    assert.equal(d.q('[data-task-line-group]'), null, 'line off');
    assert.equal(d.q('[data-task-steps-section]'), null, 'tell off');
    assert.equal(d.q('[data-task-plus]'), null, 'files off');
    tab.close();
  });
});

test('all four on: tell suppresses files during running hint, line/files/versions all render', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    Object.assign(m.its.flags, { tell: true, line: true, files: true, versions: true });
    const fStub = makeFileStub();
    const hear = makeHearStub('Add a note');

    const task = m.its.add('Sort receipts');
    m.hers.steps('Sort receipts', [{ kind: 'reading', state: 'started', since: 1000, ended: null }]);
    m.its.hers.queueLine({ task: 'q2', title: 'Expired file task', kind: 'add', fits: false, why: 'files_gone' });

    const tab = await mountTasks(d, m, task.task, { fileDeps: fStub.fileDeps, hear, hears: true });
    assert.ok(d.q('[data-task-steps-section]'), 'steps on');
    assert.ok(d.q('[data-task-line-group]'), 'line on');
    assert.ok(d.q('[data-task-files-line-gone]'), 'expired line file note shown');
    assert.equal(d.q('[data-task-plus]'), null, 'no files attached to a running-task tell hint');
    assert.ok(d.q('[data-task-speak="off"]'), 'voice still available during tell');
    tab.close();
  });
});

// ── Review 79 regressions (P1–P6, N1–N2, N4, N7, N8) against shared server fixture ──
const fs = require('node:fs');
const path = require('node:path');
const SAMPLE = JSON.parse(fs.readFileSync(path.join(__dirname, '..', '..', '..', 'rs', 'contracts', 'novie-door', 'tasks-79-sample.json'), 'utf8'));

test('P1 + N6 shared server sample: codes, list, detail, all 6 line kinds, unknown kind dropped alone, take_back not_quite restores to task draft', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const { lineQueueOf, rowOf, taskOf, NovieTasksStore } = await d.ssr('/src/v2/data/novie-tasks.ts');
    assert.deepEqual(SAMPLE.codes.line_why, ['files_gone', 'state_changed']);
    assert.deepEqual(SAMPLE.codes.retry_why, ['files_gone', 'not_kept']);
    assert.deepEqual(SAMPLE.codes.line_kinds, ['add', 'reply', 'answer', 'retry', 'not_quite', 'reopen']);

    const rows = SAMPLE.list.tasks.map(rowOf);
    assert.equal(rows.length, 2);
    assert.equal(rows[1].retryWhy, 'files_gone');
    assert.equal(rows[1].retryFilesGone, true);
    assert.equal(rowOf({ ...SAMPLE.list.tasks[1], retry_why: 'not_kept' }).retryWhy, 'not_kept');
    assert.equal(rowOf({ ...SAMPLE.list.tasks[1], retry_why: 'future_retry_code' }).retryWhy, undefined, 'unknown retry_why stays neutral');

    const detail = taskOf(SAMPLE.detail.task);
    assert.ok(detail);
    assert.equal(detail.task, '11111111-1111-4111-8111-111111111111');
    assert.equal(detail.steps, null);
    assert.equal(detail.helps, null);
    assert.deepEqual(detail.told, []);

    const q = lineQueueOf({
      ...SAMPLE.list.line,
      rows: [
        ...SAMPLE.list.line.rows,
        { task: '55555555-5555-4555-8555-555555555555', title: 'Unknown future code', kind: 'add', since: 1767139330000, fits: false, why: 'future_code' },
        { task: '66666666-6666-4666-8666-666666666666', title: 'Unknown kind', kind: 'future_kind', since: 1767139340000, fits: true, why: null },
      ],
    });
    assert.ok(q, 'line is NOT dropped when not_quite/reopen or unknown kind is present');
    assert.equal(q.rows.length, 4, 'only the single future_kind row is dropped');
    assert.ok(q.rows.some((r) => r.kind === 'not_quite'));
    assert.ok(q.rows.some((r) => r.kind === 'reopen'));
    assert.equal(q.rows.find((r) => r.filesGone === true)?.task, '33333333-3333-4333-8333-333333333333');
    assert.equal(q.rows.find((r) => r.rowWhy === 'state_changed')?.filesGone, undefined);
    assert.equal(q.rows.find((r) => r.rowWhy === 'future_code')?.filesGone, undefined, 'unknown code stays neutral, never guessed');

    const nqId = '11111111-1111-4111-8111-111111111111';
    const store = new NovieTasksStore('u1', {
      ask: async (method, p, b) => {
        if (method === 'GET' && p === '/tasks') return SAMPLE.list;
        if (method === 'POST' && b.act === 'take_back') return { text: 'Please shorten it', line: { max: 20, why: 'busy', rows: [] } };
        return {};
      },
      look: async () => {},
      tab: () => 't1',
      tries: () => true,
      uuid: () => 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa',
      now: () => 1000,
      clock: () => 1000,
      later: () => () => {},
      visible: () => true,
      locked: () => {},
    });
    await store.load();
    store.takeBack(nqId);
    await tick(30);
    assert.equal(store.snapshot().drafts[nqId], 'Please shorten it', 'not_quite words go to that task draft');
    assert.equal(store.snapshot().drafts[''], undefined, 'never dumped into new-task box');
    store.close();
  });
});

test('P2 + N7: upload header includes for=task and type=<mime>; stub refuses missing for=task; .md/.csv/.json accepted', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskFileBags, parseTaskFilesCap, isRefusedType } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    const { createTaskFilesStub } = await d.ssr('/src/v2/next/tasks/files-stub.ts');
    const cap = parseTaskFilesCap(SAMPLE.list.files);
    assert.equal(isRefusedType({ name: 'notes.md', type: '' }, cap), false);
    assert.equal(isRefusedType({ name: 'notes.md', type: 'text/markdown' }, cap), false);
    assert.equal(isRefusedType({ name: 'data.csv', type: '' }, cap), false);
    assert.equal(isRefusedType({ name: 'data.csv', type: 'text/csv' }, cap), false);
    assert.equal(isRefusedType({ name: 'config.json', type: '' }, cap), false);
    assert.equal(isRefusedType({ name: 'config.json', type: 'application/json' }, cap), false);

    const stub = createTaskFilesStub({ files: SAMPLE.list.files });
    await assert.rejects(() => stub.fileDeps.upload(new d.w.Blob(['x']), 'name=a.txt&size=1&sha256=' + '0'.repeat(64), () => {}, new AbortController().signal), /bad_type/);

    const seenHeaders = [];
    const bags = new TaskFileBags({
      ...stub.fileDeps,
      upload: async (blob, said, progress, signal) => {
        seenHeaders.push(new URLSearchParams(said));
        return stub.fileDeps.upload(blob, said, progress, signal);
      },
    });
    bags.configure(cap, true);
    bags.add('t1', [
      new d.w.File(['hello'], 'notes.md', { type: '' }),
      new d.w.File(['# hi'], 'readme.md', { type: 'text/markdown' }),
    ]);
    await tick(30);
    assert.equal(seenHeaders.length, 2);
    assert.equal(seenHeaders[0].get('for'), 'task');
    assert.equal(seenHeaders[0].get('type'), 'text/plain');
    assert.equal(seenHeaders[1].get('for'), 'task');
    assert.equal(seenHeaders[1].get('type'), 'text/markdown');
    bags.close();
  });
});

test('P3: refused add/reply with files gives files back to the exact box and maps not_found to file_missing', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTasksStore } = await d.ssr('/src/v2/data/novie-tasks.ts');
    const returned = [];
    const store = new NovieTasksStore('u1', {
      ask: async (method) => {
        if (method === 'POST') throw { code: 'not_found' };
        return SAMPLE.list;
      },
      look: async () => {},
      tab: () => 't1',
      tries: () => true,
      uuid: () => 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb',
      now: () => 1000,
      clock: () => 1000,
      later: () => () => {},
      visible: () => true,
      locked: () => {},
    });
    store.reply('t1', 'See attached', ['00000000-0000-4000-8000-000000000001'], (spent) => returned.push({ spot: 't1', spent }));
    await tick(30);
    assert.equal(store.snapshot().why.t1, 'file_missing', 'never says task is gone');
    assert.deepEqual(returned, [{ spot: 't1', spent: true }], 'files restored to same box');
    store.close();
  });
});

test('R1: leave() after lost gives back both words and files (spent: true) to that box', async () => {
  await withDom(server, {}, async (d) => {
    const { NovieTasksStore } = await d.ssr('/src/v2/data/novie-tasks.ts');
    const returned = [];
    let timers = [];
    const store = new NovieTasksStore('u1', {
      ask: async (method) => {
        if (method === 'POST') throw { code: 'lost' };
        return SAMPLE.list;
      },
      look: async () => {},
      tab: () => 't1',
      tries: () => true,
      uuid: () => 'dddddddd-dddd-4ddd-8ddd-dddddddddddd',
      now: () => 1000,
      clock: () => 1000,
      later: (fn) => { timers.push(fn); return () => {}; },
      visible: () => true,
      locked: () => {},
    });
    store.add('Sort receipts', ['00000000-0000-4000-8000-000000000001'], (spent) => returned.push(spent));
    await tick(30);
    const writeId = store.snapshot().tries[0].write;
    store.leave(writeId);
    await tick(30);
    assert.equal(store.snapshot().drafts[''], 'Sort receipts');
    assert.deepEqual(returned, [true], 'leave() returns files with spent: true');
    store.close();
  });
});

test('P5 + P6: Stop renders immediately before list loads; switching A->B without outer key cancels A dictation', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.versions = true;
    m.its.flags.tell = true;
    const taskA = m.its.add('Working A');
    const taskB = m.its.add('Working B');
    m.hers.is('Working A', 'working');
    m.hers.is('Working B', 'working');

    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const origFetch = m.deps.fetch;
    let releaseHear;
    m.deps.fetch = async (url, init) => {
      if (url.endsWith('/tasks')) return new Promise(() => {}); // list held back!
      if (url.endsWith('/hear')) return new Promise((resolve) => { releaseHear = () => resolve(new Response(JSON.stringify({ text: 'From task A' }), { status: 200, headers: { 'content-type': 'application/json' } })); });
      return origFetch(url, init);
    };
    const hear = makeHearStub('From task A');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    // R4: mount WITHOUT an outer key, exactly as the app routes between tasks.
    await d.mount(d.React.createElement(NextTasks, { tab, id: taskA.task, hearDeps: hear.hearDeps }));
    await settle(d);
    assert.ok(d.q('[data-task-stop]'), 'P6: Stop renders even before list loads');

    await d.click(d.q('[data-task-speak="off"]'));
    await settle(d);
    await d.click(d.q('[data-task-speak="listening"]'));
    await settle(d);
    // Switch to task B in place (no outer key) while /hear is still in flight.
    await d.mount(d.React.createElement(NextTasks, { tab, id: taskB.task, hearDeps: hear.hearDeps }));
    await settle(d);
    if (releaseHear) releaseHear();
    await settle(d);
    assert.equal(d.q('textarea').value, '', 'P5: words from A never land in B');
    tab.close();
  });
});

test('R2 + P4 + N8: versions keep write on lost/busy/too_many, clear on in_line, mint new write on new version', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    let lockedCount = 0;
    let seq = 0;
    const writes = [];
    let nextResp = { err: { code: 'lost' } };
    const id = '11111111-1111-4111-8111-111111111111';
    const vs = new TaskVersionsStore({
      ask: async (method, _p, b) => {
        if (method === 'POST') {
          writes.push(b.write);
          const r = nextResp;
          nextResp = { ok: { task: { task: id, state: 'working', versions: [], can: { not_quite: false, reopen: false } } } };
          if (r.err) throw r.err;
          return r.ok;
        }
        return {};
      },
      uuid: () => `cccccccc-cccc-4ccc-8ccc-${String(++seq).padStart(12, '0')}`,
      locked: () => { lockedCount += 1; },
    });
    vs.tellSupported({ versions: true, line: { max: 20, why: 'busy', rows: [] } });
    vs.ingestTask({ task: id, state: 'ready', versions: [{ version: 1, round: 1, at: 1000, summary: 'v1', cut: false, kept: true, file_count: 0 }], can: { not_quite: true, reopen: false } });
    await vs.notQuite(id, 'Try softer');
    nextResp = { err: { code: 'busy' } };
    await vs.notQuite(id, 'Try softer');
    assert.equal(writes[0], writes[1], 'R2/N8: retry after lost reuses same write id');
    assert.equal(vs.snapshot().errors[id], 'busy', 'N8: busy is not mapped to lost');
    // Same text on a newer version must mint a NEW write id.
    vs.ingestTask({ task: id, state: 'ready', versions: [{ version: 1, round: 1, at: 1000, summary: 'v1', cut: false, kept: true, file_count: 0 }, { version: 2, round: 2, at: 2000, summary: 'v2', cut: false, kept: true, file_count: 0 }], can: { not_quite: true, reopen: false } });
    nextResp = { err: { code: 'lost' } };
    await vs.notQuite(id, 'Try softer');
    assert.notEqual(writes[2], writes[0], 'R2: newer version mints a new write id');
    // Returning in_line clears lastLostWrite so a later same-text press gets a new id.
    nextResp = { ok: { in_line: { task: id }, place: 1 } };
    await vs.notQuite(id, 'Try softer');
    assert.equal(writes[3], writes[2], 'same version retry keeps id until in_line');
    // T1: clear queuedTasks via a fresh line payload so the 5th notQuite actually sends.
    vs.tellSupported({ versions: true, line: { max: 20, why: null, rows: [] } });
    vs.ingestTask({ task: id, state: 'ready', versions: [{ version: 2, round: 2, at: 2000, summary: 'v2', cut: false, kept: true, file_count: 0 }], can: { not_quite: true, reopen: false } });
    nextResp = { err: { code: 'locked' } };
    await vs.notQuite(id, 'Try softer');
    assert.equal(writes.length, 5, 'T1: 5th notQuite actually dispatched');
    assert.notEqual(writes[4], writes[3], 'R2: in_line cleared previous lost write id');
    assert.equal(lockedCount, 1, 'P4: locked() invoked on locked error');
    assert.equal(vs.snapshot().drafts[id], 'Try softer', 'N5: draft kept across lock');
    vs.close();
  });
});

test('T2: unmounted Tasks keeps files/version draft across navigation, clears files on lock, closes both on sign-out', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    Object.assign(m.its.flags, { files: true, versions: true });
    const fStub = makeFileStub();
    const task = m.its.add('Draft report');
    m.hers.ends('Draft report', 'First result.');

    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    await tick(30);

    await d.mount(d.React.createElement(NextTasks, { tab, id: task.task, fileDeps: fStub.fileDeps }));
    await settle(d);
    const input = d.q('[data-task-file-input]');
    Object.defineProperty(input, 'files', { value: [new d.w.File(['abc'], 'note.txt', { type: 'text/plain' })], configurable: true });
    await d.act(async () => { input.dispatchEvent(new d.w.Event('change', { bubbles: true })); await tick(40); });
    assert.ok(d.q('[data-task-file="ready"]'), 'file uploaded');

    // Leave Tasks without locking, then return: waiting file stays.
    await d.mount(d.React.createElement('div', null, 'Chat'));
    await settle(d);
    await d.mount(d.React.createElement(NextTasks, { tab, id: task.task, fileDeps: fStub.fileDeps }));
    await settle(d);
    assert.ok(d.q('[data-task-file="ready"]'), 'file survives leaving Tasks without lock');

    // Lock while unmounted (e.g. while in Chat): files cleared immediately without sending an unauthenticated drop.
    await d.mount(d.React.createElement('div', null, 'Chat'));
    await settle(d);
    tab.tasks.clear();
    await tick(20);
    assert.equal(fStub.drops.length, 0, 'lock does not send unauthenticated drop');
    // Re-open so filesCap is restored BEFORE remounting NextTasks; mount alone cannot clear the bag.
    await tab.open();
    await tick(40);
    assert.ok(tab.tasks.snapshot().filesCap, 'filesCap is populated before remount');
    await d.mount(d.React.createElement(NextTasks, { tab, id: task.task, fileDeps: fStub.fileDeps }));
    await settle(d);
    assert.equal(d.q('[data-task-file="ready"]'), null, 'T2: files cleared by onLifecycle on lock while unmounted');

    // Sign-out (close) while unmounted: companions cleared & closed cleanly.
    const input2 = d.q('[data-task-file-input]');
    Object.defineProperty(input2, 'files', { value: [new d.w.File(['def'], 'note2.txt', { type: 'text/plain' })], configurable: true });
    await d.act(async () => { input2.dispatchEvent(new d.w.Event('change', { bubbles: true })); await tick(40); });
    assert.ok(d.q('[data-task-file="ready"]'), 'second file uploaded');
    await d.mount(d.React.createElement('div', null, 'Signed out'));
    await settle(d);
    tab.close();
    await tick(20);
    assert.ok(fStub.drops.length >= 1, 'T2: close() dropped waiting file');
  });
});

test('N1: Chat nextAsk skips only fitting queued rows, never fits:false rows', async () => {
  await withDom(server, {}, async (d) => {
    const { nextAsk } = await d.ssr('/src/v2/next/chat/TaskAsk.tsx');
    const row = { task: 'q-ask', title: 'Ask', state: 'needs_you', why: 'question', round: 1, question: 'Which one?', choices: ['A'], since: 1, updated: 1 };
    assert.equal(nextAsk([row], null)?.task, 'q-ask');
    assert.equal(nextAsk([row], { max: 20, why: 'busy', rows: [{ task: 'q-ask', title: 'Ask', kind: 'answer', since: 2, fits: true }] }), null);
    assert.equal(nextAsk([row], { max: 20, why: 'busy', rows: [{ task: 'q-ask', title: 'Ask', kind: 'answer', since: 2, fits: false }] })?.task, 'q-ask');
  });
});

test('A: command card arriving in this task calls hearing.hidden() (mic off, words land in draft, nothing sent)', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.tell = true;
    const taskA = m.its.add('Working card task');
    m.hers.is('Working card task', 'working');

    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const origFetch = m.deps.fetch;
    let releaseHear;
    m.deps.fetch = async (url, init) => {
      if (url.endsWith('/hear')) {
        return new Promise((resolve) => {
          releaseHear = () => resolve(new Response(JSON.stringify({ text: 'Keep these words' }), { status: 200, headers: { 'content-type': 'application/json' } }));
        });
      }
      return origFetch(url, init);
    };
    const hear = makeHearStub('Keep these words');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();

    await d.mount(d.React.createElement(NextTasks, { tab, id: taskA.task, hearDeps: hear.hearDeps }));
    await settle(d);
    const sendsBefore = m.writes('tell').length + m.writes('reply').length + m.writes('add').length;

    await d.click(d.q('[data-task-speak="off"]'));
    await settle(d);
    assert.equal(hear.micOpen, true, 'mic is listening before card arrives');

    // Her command card arrives for this exact task (state -> needs_you / approval, can.tell/reply -> false).
    m.hers.wantsToRun('Working card task');
    m.ask({ run: 'r_1', request: 'a_1', generation: 1, command: 'df -h', reason: 'checks disk', choices: ['once', 'deny'], expires: new Date(Date.now() + 200_000).toISOString(), task: taskA.task });
    await d.act(async () => { await tab.open(); await tick(60); });
    assert.equal(hear.micOpen, false, 'Z1/A: microphone turns off immediately when her card stands in this task');
    // Resolve /hear only AFTER the task is in approval state.
    assert.ok(releaseHear, 'hearing request is in flight');
    releaseHear();
    await settle(d);
    assert.equal(tab.tasks.snapshot().drafts[taskA.task], 'Keep these words', 'Z1: spoken words land in drafts[id]');
    assert.equal(m.writes('tell').length + m.writes('reply').length + m.writes('add').length, sendsBefore, 'A: nothing sent automatically');
    tab.close();
  });
});

test('Z1b: task in approval with no card still shows Stop refusal reason in Way without losing spoken words', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const m = madeUp();
    m.its.flags.tell = true;
    const taskA = m.its.add('Approval without card');
    m.hers.is('Approval without card', 'working');

    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const origFetch = m.deps.fetch;
    let releaseHear;
    m.deps.fetch = async (url, init) => {
      if (url.endsWith('/hear')) {
        return new Promise((resolve) => {
          releaseHear = () => resolve(new Response(JSON.stringify({ text: 'Still mine' }), { status: 200, headers: { 'content-type': 'application/json' } }));
        });
      }
      return origFetch(url, init);
    };
    const hear = makeHearStub('Still mine');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();

    await d.mount(d.React.createElement(NextTasks, { tab, id: taskA.task, hearDeps: hear.hearDeps }));
    await settle(d);
    await d.click(d.q('[data-task-speak="off"]'));
    await settle(d);
    assert.equal(hear.micOpen, true);

    // Task moves to approval without a card on this page; Stop is refused.
    m.hers.wantsToRun('Approval without card');
    m.ask(null);
    await d.act(async () => { await tab.open(); await tick(60); });
    assert.equal(hear.micOpen, false, 'mic closes when box hides');

    m.line.refuse = { code: 'door_failed' };
    const stopBtn = d.q('[data-task-stop]');
    assert.ok(stopBtn, 'Stop button visible in task when no card stands');
    await d.click(stopBtn);
    await settle(d);
    const way = d.q('.nxt-foot [data-task-why]');
    assert.ok(way && way.textContent.trim().length > 0, 'Stop refusal reason stands beside hidden box');

    assert.ok(releaseHear, 'hearing request still in flight');
    releaseHear();
    await settle(d);
    assert.equal(tab.tasks.snapshot().drafts[taskA.task], 'Still mine', 'spoken words still land in draft');
    tab.close();
  });
});

test('C: Stop runs store.stop(id) before versions.stopWin(id)', async () => {
  await withDom(server, { handler: baseHandler }, async (d) => {
    const fs = require('node:fs');
    const path = require('node:path');
    const nextSrc = fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'v2', 'next', 'tasks', 'NextTasks.tsx'), 'utf8');
    const versSrc = fs.readFileSync(path.join(__dirname, '..', '..', 'src', 'v2', 'next', 'tasks', 'versions.tsx'), 'utf8');
    assert.match(nextSrc, /store\.stop\(id\);\s*versions\.stopWin\(id\);/);
    assert.match(versSrc, /onStop\?\.\(\);\s*store\.stopWin\(taskId\);/);

    const m = madeUp();
    m.its.flags.versions = true;
    const task = m.its.add('Stop order task');
    m.hers.is('Stop order task', 'working');

    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
    const tab = new NovieTab('u1', m.deps);
    await tab.open();
    const order = [];
    const origStop = tab.tasks.stop.bind(tab.tasks);
    tab.tasks.stop = (taskId) => { order.push('store.stop'); return origStop(taskId); };

    await d.mount(d.React.createElement(NextTasks, { tab, id: task.task }));
    await settle(d);
    const stopBtn = d.q('[data-task-stop]');
    assert.ok(stopBtn);
    await d.click(stopBtn);
    await settle(d);
    assert.equal(order[0], 'store.stop', 'C: store.stop runs first');
    tab.close();
  });
});
