'use strict';
// Client unit + DOM tests for piece G (rev 2): result versions, "Not quite", and reopening a done task.
// Runs against the made-up contract stub (web/qa/made-up-versions.cjs); fails without next/tasks/versions*.
const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const { startServer, withDom } = require('./v2-dom-harness.cjs');
const { madeUpVersions, MAX_BYTES } = require('../../qa/made-up-versions.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const makeAsk = (stub) => async (method, urlPath, body) => {
  const [pathname, rawQuery = ''] = urlPath.split('?');
  const query = Object.fromEntries(new URLSearchParams(rawQuery));
  const [status, data] = stub.handle(method, pathname, query, body);
  if (status >= 400) {
    const err = new Error(data.code);
    err.code = data.code;
    throw err;
  }
  return data;
};

const settle = async (d) => {
  await d.act(async () => {
    await new Promise((r) => setTimeout(r, 25));
  });
};

test('older server without versions flag hides all version UI, Not quite, and Open again', async () => {
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    stub.state.versionsOn = false;
    const task = stub.addTask('Balcony planter plan');
    stub.finishVersion(task.task, 'First result text');

    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const { TaskVersionsSection, TaskVersionActions } = await d.ssr('/src/v2/next/tasks/versions.tsx');

    const store = new TaskVersionsStore({ ask: makeAsk(stub), uuid: () => crypto.randomUUID(), locked: () => {} });
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);

    assert.equal(store.snapshot().supported, false);
    await d.mount(d.React.createElement('div', null,
      d.React.createElement(TaskVersionsSection, { taskId: task.task, taskTitle: task.title, state: 'ready', store }),
      d.React.createElement(TaskVersionActions, { taskId: task.task, state: 'ready', store, onDone: () => {} }),
    ));
    await settle(d);
    assert.equal(d.q('[data-task-versions]'), null);
    assert.equal(d.q('[data-version-not-quite]'), null);
    assert.equal(d.q('[data-version-reopen]'), null);
  });
});

test('pre-feature task with version_count 0 shows no versions and never "version 1 of 0"', async () => {
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    const task = stub.addTask('Pre-feature task');
    // No finishVersion called -> versions: [], version_count: 0, state: 'ready'.
    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const { TaskVersionsSection } = await d.ssr('/src/v2/next/tasks/versions.tsx');

    const store = new TaskVersionsStore({ ask: makeAsk(stub), uuid: () => crypto.randomUUID(), locked: () => {} });
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);

    await d.mount(d.React.createElement(TaskVersionsSection, { taskId: task.task, taskTitle: task.title, state: 'ready', store }));
    await settle(d);
    assert.equal(d.q('[data-task-versions]'), null);
    assert.doesNotMatch(d.w.document.body.textContent, /1 of 0|Version 0/);
  });
});

test('never shows unstored versions, rejects invalid entries, and keeps versions oldest-first', async () => {
  const { parseVersionsOfTask } = await server.ssrLoadModule('/src/v2/next/tasks/versions-model.ts');
  const taskId = crypto.randomUUID();
  const parsed = parseVersionsOfTask({
    task: taskId,
    state: 'ready',
    versions: [
      { version: 2, round: 2, at: 2000, summary: 'Second', cut: false, kept: false, file_count: 0 },
      { version: 0, round: 0, at: 500, summary: 'Invalid zero' },
      { version: -1, round: 1, at: 600, summary: 'Invalid negative' },
      { version: 1, round: 1, at: 1000, summary: null, cut: false, kept: false, file_count: 2 },
      { version: 1, round: 1, at: 1000, summary: 'Duplicate' },
      { version: 3, round: 3, at: NaN, summary: 'Bad timestamp' },
    ],
  });
  assert.deepEqual(parsed.map((v) => [v.version, v.summary, v.fileCount]), [[1, null, 2], [2, 'Second', 0]]);
  assert.equal(parseVersionsOfTask({ task: taskId, state: 'ready' }), null, 'missing key means older server');
});

test('null summary shows version number and time; missing files show count only without names', async () => {
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    const task = stub.addTask('Poster layout');
    // Simulate post-restart null summary and 2 stored files where door only returns 1.
    stub.finishVersion(task.task, 'Version one body', {
      summary: null,
      fileCount: 2,
      files: [{ made: 'file_1', name: 'draft-1.html', type: 'text/html', size: 2048 }],
    });
    stub.find(task.task).round = 2;
    stub.finishVersion(task.task, 'Version two body', {
      summary: null,
      files: [{ made: 'file_3', name: 'draft-2.html', type: 'text/html', size: 3000 }],
    });

    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const { TaskVersionsSection } = await d.ssr('/src/v2/next/tasks/versions.tsx');

    const openedFiles = [];
    const savedFiles = [];
    const store = new TaskVersionsStore({ ask: makeAsk(stub), uuid: () => crypto.randomUUID(), locked: () => {} });
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);

    // Unstored version 99 must not even be requested.
    const beforeAsked = stub.state.asked.length;
    await store.openVersion(task.task, 99);
    assert.equal(stub.state.asked.length, beforeAsked);

    await d.mount(d.React.createElement(TaskVersionsSection, {
      taskId: task.task,
      taskTitle: task.title,
      state: 'ready',
      store,
      onOpenFile: (f) => openedFiles.push(f.made),
      onSaveFile: (f) => savedFiles.push(f.made),
    }));
    await settle(d);

    assert.match(d.q('[data-version-card="2"]').textContent, /Version 2 · /);
    assert.match(d.q('[data-version-open="1"]').textContent, /Version 1 · /);

    await d.click(d.q('[data-version-open="1"]'));
    await settle(d);
    assert.match(d.q('[data-version-label]').textContent, /Version 1, the earlier one/);
    assert.equal(d.q('[data-version-text]').textContent, 'Version one body');
    assert.ok(d.q('[data-version-not-kept]'));
    assert.equal(d.q('[data-version-files-missing]').dataset.versionFilesMissing, '1');
    assert.match(d.q('[data-version-files-missing]').textContent, /1 file is no longer available/);

    await d.click(d.q('[data-version-file-open="file_1"]'));
    await d.click(d.q('[data-version-file-save="file_1"]'));
    assert.deepEqual(openedFiles, ['file_1']);
    assert.deepEqual(savedFiles, ['file_1']);

    // Gone reply shows honest gone notice without text or files.
    await d.click(d.q('[data-version-close]'));
    await settle(d);
    stub.find(task.task).versions[0].gone = true;
    await d.click(d.q('[data-version-open="1"]'));
    await settle(d);
    assert.ok(d.q('[data-version-gone]'));
    assert.equal(d.q('[data-version-text]'), null);
    assert.equal(d.q('[data-version-files]'), null);
  });
});

test('Not quite and Open again require text, keep earlier versions, never mark done, and support line: true', async () => {
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    const task = stub.addTask('Dinner menu');
    stub.finishVersion(task.task, 'Soup and bread');

    let doneCalls = 0;
    let updatedTask = null;
    let queuedInfo = null;
    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const { TaskVersionsSection, TaskVersionActions } = await d.ssr('/src/v2/next/tasks/versions.tsx');

    const store = new TaskVersionsStore({
      ask: makeAsk(stub),
      uuid: () => crypto.randomUUID(),
      locked: () => {},
      onTaskUpdated: (raw) => { updatedTask = raw; },
      onQueued: (_id, q) => { queuedInfo = q; },
    });
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);

    const mountView = async (state) => {
      await d.mount(d.React.createElement('div', null,
        d.React.createElement(TaskVersionsSection, { taskId: task.task, taskTitle: task.title, state, store }),
        d.React.createElement(TaskVersionActions, { taskId: task.task, state, store, onDone: () => { doneCalls += 1; } }),
      ));
      await settle(d);
    };

    await mountView('ready');
    // First click on Not quite opens the required words box without sending anything.
    await d.click(d.q('[data-version-not-quite]'));
    await settle(d);
    assert.equal(stub.state.acts.length, 0);
    assert.ok(d.q('[data-version-note]'));

    // Blank submission rejected client-side.
    await d.setValue(d.q('[data-version-note]'), '   \n  ');
    await d.click(d.q('[data-version-send]'));
    await settle(d);
    assert.equal(stub.state.acts.length, 0);
    assert.equal(d.q('[data-version-error]').dataset.versionError, 'text_required');

    // Valid words send not_quite and keep prior version.
    await d.setValue(d.q('[data-version-note]'), 'Use roasted vegetables');
    await d.click(d.q('[data-version-send]'));
    await settle(d);
    assert.equal(doneCalls, 0);
    assert.equal(stub.state.acts[0].act, 'not_quite');
    assert.equal(stub.state.acts[0].text, 'Use roasted vegetables');
    assert.equal(stub.state.acts[0].line, undefined);
    assert.equal(updatedTask.state, 'waiting');
    assert.equal(updatedTask.version_count, 1);

    await mountView('waiting');
    assert.match(d.q('[data-version-card="1"]').textContent, /The version before/);

    // Finish v2, explicitly press Done, then reopen with waiting line enabled.
    stub.finishVersion(task.task, 'Pasta and salad');
    stub.state.lineOn = true;
    stub.state.otherBusy = true;
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);
    await mountView('ready');
    await d.click(d.q('[data-version-done]'));
    assert.equal(doneCalls, 1);

    await makeAsk(stub)('POST', '/task', { act: 'done', write: crypto.randomUUID(), task: task.task });
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);
    await mountView('done');

    const { GAP } = await server.ssrLoadModule('/src/v2/lib/question-room.ts');
    await new Promise((r) => setTimeout(r, GAP.ms + 80));
    await d.click(d.q('[data-version-reopen]'));
    await settle(d);
    await d.setValue(d.q('[data-version-note]'), 'Add dessert ideas');
    await d.click(d.q('[data-version-send]'));
    await settle(d);

    const reopenAct = stub.state.acts.find((a) => a.act === 'reopen');
    assert.equal(reopenAct.line, true);
    assert.equal(reopenAct.text, 'Add dessert ideas');
    assert.equal(queuedInfo.place, 1);
    assert.ok(d.q('[data-version-queued]'));
    assert.equal(d.q('[data-version-reopen]'), null, 'blocked while queued in line');
    assert.equal(doneCalls, 1);
  });
});

test('Stop always wins and adds no version', async () => {
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    const task = stub.addTask('Garden shed list');
    stub.finishVersion(task.task, 'Wood and nails');

    let stopCalls = 0;
    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const { TaskVersionActions } = await d.ssr('/src/v2/next/tasks/versions.tsx');

    const store = new TaskVersionsStore({ ask: makeAsk(stub), uuid: () => crypto.randomUUID(), locked: () => {} });
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);
    await store.notQuite(task.task, 'Include paint');

    await d.mount(d.React.createElement(TaskVersionActions, {
      taskId: task.task,
      state: 'waiting',
      store,
      onStop: () => { stopCalls += 1; },
    }));
    await settle(d);
    await d.click(d.q('[data-version-stop]'));
    await settle(d);

    assert.equal(stopCalls, 1);
    await makeAsk(stub)('POST', '/task', { act: 'stop', write: crypto.randomUUID(), task: task.task });
    assert.equal(stub.find(task.task).state, 'stopped');
    assert.equal(stub.find(task.task).versions.length, 1);
  });
});

test('refusals keep his words in draft; locked wipes memory; nothing enters browser storage', async () => {
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    const task = stub.addTask('Trip checklist');
    stub.finishVersion(task.task, 'Passport and charger');

    let lockedCalls = 0;
    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const store = new TaskVersionsStore({
      ask: makeAsk(stub),
      uuid: () => crypto.randomUUID(),
      locked: () => { lockedCalls += 1; },
    });
    store.tellSupported(await makeAsk(stub)('GET', '/tasks'));
    store.ingestTask((await makeAsk(stub)('GET', `/task?task=${task.task}`)).task);

    stub.state.otherBusy = true;
    assert.equal(await store.notQuite(task.task, 'Remember rain jacket'), false);
    assert.equal(store.snapshot().errors[task.task], 'one_at_a_time');
    assert.equal(store.snapshot().drafts[task.task], 'Remember rain jacket');
    stub.state.otherBusy = false;

    stub.state.notKept = true;
    assert.equal(await store.notQuite(task.task, 'Remember rain jacket'), false);
    assert.equal(store.snapshot().errors[task.task], 'not_kept');
    assert.equal(store.snapshot().drafts[task.task], 'Remember rain jacket');
    stub.state.notKept = false;

    const before = stub.state.acts.length;
    assert.equal(await store.notQuite(task.task, 'x'.repeat(MAX_BYTES + 1)), false);
    assert.equal(store.snapshot().errors[task.task], 'too_large');
    assert.equal(stub.state.acts.length, before);

    stub.state.open = false;
    assert.equal(await store.notQuite(task.task, 'Final tweak'), false);
    assert.equal(lockedCalls, 1);
    assert.equal(store.snapshot().supported, false);
    assert.deepEqual(store.snapshot().byTask, {});
    assert.equal(store.snapshot().viewing, null);

    assert.equal(d.w.localStorage.length, 0);
    assert.equal(d.w.sessionStorage.length, 0);
  });
});

test('all 9 locales have every key and matching placeholders', async () => {
  const { VERSION_TABLES, EN_GB_VERSIONS } = await server.ssrLoadModule('/src/v2/next/tasks/versions-i18n.ts');
  const expectedKeys = Object.keys(EN_GB_VERSIONS).sort();
  const placeholders = (str) => [...str.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

  assert.deepEqual(Object.keys(VERSION_TABLES).sort(), [
    'de-DE', 'en-GB', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE',
  ]);
  for (const [locale, table] of Object.entries(VERSION_TABLES)) {
    assert.deepEqual(Object.keys(table).sort(), expectedKeys, `${locale} key parity`);
    for (const key of expectedKeys) {
      assert.ok(table[key].trim().length > 0, `${locale} ${key} non-empty`);
      assert.deepEqual(placeholders(table[key]), placeholders(EN_GB_VERSIONS[key]), `${locale} ${key} placeholders`);
    }
  }
});

test('D: Open again uses useTooSoon so a double tap on Done never opens or sends reopen', async () => {
  const { GAP } = await server.ssrLoadModule('/src/v2/lib/question-room.ts');
  await withDom(server, {}, async (d) => {
    const stub = madeUpVersions();
    const task = stub.addTask('Shelf plan');
    stub.finishVersion(task.task, 'First result');
    const ask = makeAsk(stub);
    const { TaskVersionsStore } = await d.ssr('/src/v2/next/tasks/versions-model.ts');
    const { TaskVersionActions } = await d.ssr('/src/v2/next/tasks/versions.tsx');
    const store = new TaskVersionsStore({ ask, uuid: () => crypto.randomUUID(), locked: () => {} });
    store.tellSupported(await ask('GET', '/tasks'));
    store.ingestTask((await ask('GET', `/task?task=${task.task}`)).task);

    await d.mount(d.React.createElement(TaskVersionActions, {
      taskId: task.task,
      state: 'ready',
      store,
      onDone: () => {},
    }));
    await settle(d);
    assert.ok(d.q('[data-version-not-quite]'));

    // Simulate task turning done right after Done is pressed.
    await ask('POST', '/task', { act: 'done', write: crypto.randomUUID(), task: task.task });
    store.ingestTask((await ask('GET', `/task?task=${task.task}`)).task);
    await d.mount(d.React.createElement(TaskVersionActions, {
      taskId: task.task,
      state: 'done',
      store,
    }));
    await d.act(async () => { await new Promise((r) => setTimeout(r, 15)); });
    const reopen = d.q('[data-version-reopen]');
    assert.ok(reopen, 'Open again button rendered on done');
    assert.equal(reopen.disabled, true, 'D: Open again is disabled right after appearing (useTooSoon)');
    await d.click(reopen);
    await d.act(async () => { await new Promise((r) => setTimeout(r, 15)); });
    assert.equal(d.q('[data-version-note]'), null, 'D: double tap on Done never opens reopen note box');
    assert.equal(stub.state.acts.filter((a) => a.act === 'reopen').length, 0, 'D: never sends reopen');

    await new Promise((r) => setTimeout(r, GAP.ms + 80));
    await settle(d);
    assert.equal(d.q('[data-version-reopen]').disabled, false, 'Open again enables after GAP.ms');
    await d.click(d.q('[data-version-reopen]'));
    await settle(d);
    assert.ok(d.q('[data-version-note]'), 'note box opens after GAP.ms');
    store.close();
  });
});
