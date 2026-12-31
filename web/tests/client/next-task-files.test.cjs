'use strict';
// Client tests for Tasks files & voice (row 10, PLAN-TASKS-FILES.md) against the stub contract.
// Fails without web/src/v2/next/tasks/files*. No network, made-up content only.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const tick = async (n = 25) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const settle = async (d, n = 40) => { await d.act(async () => { await tick(n); }); };

function makeFile(d, name, size, type = 'text/plain') {
  const bytes = new Uint8Array(Math.min(size, 64));
  const f = new d.w.File([bytes], name, { type });
  if (size > 64) Object.defineProperty(f, 'size', { value: size });
  return f;
}

test('contract parsing: off when missing/false, safe limits and talk file validation', async () => {
  await withDom(server, {}, async (d) => {
    const { parseTaskFilesCap, parseTalkFiles, isRefusedType, DEFAULT_MAX_BYTES, DEFAULT_MAX_FILES } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    assert.equal(parseTaskFilesCap(undefined), null);
    assert.equal(parseTaskFilesCap(null), null);
    assert.equal(parseTaskFilesCap(false), null);
    assert.equal(parseTaskFilesCap([]), null);

    const basic = parseTaskFilesCap(true);
    assert.deepEqual(basic, { maxCount: DEFAULT_MAX_FILES, maxBytes: DEFAULT_MAX_BYTES, accept: null });

    const capped = parseTaskFilesCap({ max_count: 3, max_bytes: 1024, accept: ['image/*', 'application/pdf'] });
    assert.deepEqual(capped, { maxCount: 3, maxBytes: 1024, accept: ['image/*', 'application/pdf'] });
    assert.equal(isRefusedType({ name: 'a.png', type: 'image/png' }, capped), false);
    assert.equal(isRefusedType({ name: 'a.pdf', type: 'application/pdf' }, capped), false);
    assert.equal(isRefusedType({ name: 'run.exe', type: 'application/x-msdownload' }, capped), true);

    const parsed = parseTalkFiles([
      { id: '00000000-0000-4000-8000-000000000001', name: '../notes.txt', size: 120 },
      'receipt.pdf',
      { name: 'no-id.txt' },
      { id: 'bad-id', name: 'bad-id-still-ok.txt', size: 10 },
      { id: '00000000-0000-4000-8000-000000000002', name: '   ', size: 10 },
      '',
    ]);
    assert.equal(parsed.length, 4);
    assert.equal(parsed[0].name, 'notes.txt');
    assert.equal(parsed[0].size, 120);
    assert.equal(parsed[0].key, '00000000-0000-4000-8000-000000000001');
    assert.equal(parsed[1].name, 'receipt.pdf');
    assert.equal(parsed[1].id, undefined);
    assert.equal(parsed[1].size, undefined);
    assert.equal(parsed[2].name, 'no-id.txt');
    assert.equal(parsed[2].id, undefined);
    assert.equal(parsed[3].name, 'bad-id-still-ok.txt');
    assert.equal(parsed[3].id, undefined);
  });
});

test('older server without files capability hides plus, chips and drop zone', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskFileBags, parseTaskFilesCap } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    const { createTaskFilesStub } = await d.ssr('/src/v2/next/tasks/files-stub.ts');
    const { TaskFilesBox } = await d.ssr('/src/v2/next/tasks/files.tsx');
    const stub = createTaskFilesStub({ files: false });
    const bags = new TaskFileBags(stub.fileDeps);
    bags.configure(parseTaskFilesCap(stub.tasksListPayload().files), true);

    await d.mount(d.React.createElement(TaskFilesBox, {
      spot: '',
      cap: null,
      bags,
      draft: '',
      placeholder: 'Add a task',
      onType: () => {},
      onSend: () => {},
    }));
    await settle(d);
    assert.equal(d.q('[data-task-files-on="0"]') !== null, true);
    assert.equal(d.q('[data-task-plus]'), null);
    assert.equal(d.q('[data-task-file-input]'), null);
    assert.equal(d.q('[data-task-speak]'), null);
    bags.add('', [makeFile(d, 'late.txt', 10)]);
    assert.equal(stub.log.uploads.length, 0);
    bags.close();
  });
});

test('files wait only in their spot, remove drops them, and clear() empties on lock', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskFileBags, parseTaskFilesCap } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    const { createTaskFilesStub } = await d.ssr('/src/v2/next/tasks/files-stub.ts');
    const stub = createTaskFilesStub();
    const bags = new TaskFileBags(stub.fileDeps);
    bags.configure(parseTaskFilesCap(stub.tasksListPayload().files), true);

    bags.add('task-a', [makeFile(d, 'plan.txt', 42)]);
    await tick(30);
    assert.equal(bags.filesOf('task-a').length, 1);
    assert.equal(bags.filesOf('task-b').length, 0);
    assert.equal(bags.filesOf('').length, 0);
    const idA = bags.filesOf('task-a')[0].id;
    assert.ok(idA);

    bags.add('task-b', [makeFile(d, 'photo.png', 20, 'image/png')]);
    await tick(30);
    bags.remove('task-a', bags.filesOf('task-a')[0].key);
    assert.equal(bags.filesOf('task-a').length, 0);
    assert.equal(bags.filesOf('task-b').length, 1);
    assert.deepEqual(stub.log.drops, [[idA]]);

    const idB = bags.filesOf('task-b')[0].id;
    bags.clear();
    assert.equal(bags.filesOf('task-b').length, 0);
    assert.deepEqual(stub.log.drops.at(-1), [idB]);
    bags.close();
  });
});

test('limits and refused kinds show clear words for empty, too_large, bad_type, too_many, no_folder', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskFileBags, parseTaskFilesCap } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    const { createTaskFilesStub } = await d.ssr('/src/v2/next/tasks/files-stub.ts');
    const { TaskFilesBox } = await d.ssr('/src/v2/next/tasks/files.tsx');
    const stub = createTaskFilesStub({ files: { max_count: 2, max_bytes: 1024 * 1024, accept: ['image/*', 'text/*'] } });
    const cap = parseTaskFilesCap(stub.tasksListPayload().files);
    const bags = new TaskFileBags(stub.fileDeps);
    bags.configure(cap, true);

    await d.mount(d.React.createElement(TaskFilesBox, {
      spot: 't1',
      cap,
      bags,
      draft: 'Check these',
      placeholder: 'Reply to this task',
      onType: () => {},
      onSend: () => {},
    }));

    await d.act(async () => {
      bags.add('t1', [
        makeFile(d, 'empty.txt', 0),
        makeFile(d, 'huge.txt', 5 * 1024 * 1024),
        makeFile(d, 'script.sh', 32, 'application/x-sh'),
      ]);
      await tick(40);
    });
    assert.ok(d.q('[data-task-files-too-many]'), 'overflow beyond max_count=2 reported');
    const states = bags.filesOf('t1').map((f) => f.why);
    assert.deepEqual(states, ['empty', 'too_large']);
    assert.match(d.w.document.body.textContent, /empty/i);
    assert.match(d.w.document.body.textContent, /Too large/i);
    assert.equal(d.q('[data-task-send]').disabled, true, 'cannot send with failed files');
    assert.equal(d.q('[data-task-file-retry]'), null, 'non-retryable errors offer no retry');

    bags.clear();
    await d.act(async () => {
      bags.add('t1', [makeFile(d, 'script.sh', 32, 'application/x-sh')]);
      await tick(30);
    });
    assert.equal(bags.filesOf('t1')[0].why, 'bad_type');
    assert.match(d.w.document.body.textContent, /Only pictures/i);

    bags.clear();
    stub.setRefuse('no_folder');
    await d.act(async () => {
      bags.add('t1', [makeFile(d, 'notes.txt', 20, 'text/plain')]);
      await tick(30);
    });
    assert.equal(bags.filesOf('t1')[0].why, 'no_folder');
    assert.match(d.w.document.body.textContent, /Only pictures/i);

    bags.clear();
    stub.setRefuse(null);
    const uploadsBeforePdf = stub.log.uploads.length;
    await d.act(async () => {
      bags.add('t1', [makeFile(d, 'receipt.pdf', 120, 'application/pdf')]);
      await tick(30);
    });
    assert.equal(bags.filesOf('t1')[0].why, 'pdf_not_yet');
    assert.equal(stub.log.uploads.length, uploadsBeforePdf, 'PDF refused before upload when omitted from accept');
    assert.match(d.w.document.body.textContent, /PDFs can’t go into a task yet/i);
    assert.equal(d.q('[data-task-file-retry]'), null, 'pdf_not_yet offers no retry');

    const stubPdf = createTaskFilesStub({
      files: { max_count: 10, max_bytes: 1024 * 1024, accept: ['image/png', 'text/plain', 'application/pdf'] },
      refuseCode: 'pdf_not_yet',
    });
    let pdfUploadCalls = 0;
    const bagsPdf = new TaskFileBags({
      ...stubPdf.fileDeps,
      upload: async (...args) => { pdfUploadCalls += 1; return stubPdf.fileDeps.upload(...args); },
    });
    bagsPdf.configure(parseTaskFilesCap(stubPdf.tasksListPayload().files), true);
    await d.act(async () => {
      bagsPdf.add('t1', [makeFile(d, 'receipt.pdf', 120, 'application/pdf')]);
      await tick(30);
    });
    assert.equal(pdfUploadCalls, 1, 'PDF with accept list reaches server so SERVER_CODES.pdf_not_yet is tested');
    assert.equal(bagsPdf.filesOf('t1')[0].why, 'pdf_not_yet');
    bagsPdf.close();

    const stubPdfAllowed = createTaskFilesStub({ files: { max_count: 10, max_bytes: 1024 * 1024, accept: ['image/png', 'text/plain', 'application/pdf'] } });
    const bagsPdfAllowed = new TaskFileBags(stubPdfAllowed.fileDeps);
    bagsPdfAllowed.configure(parseTaskFilesCap(stubPdfAllowed.tasksListPayload().files), true);
    await d.act(async () => {
      bagsPdfAllowed.add('t1', [makeFile(d, 'receipt.pdf', 120, 'application/pdf')]);
      await tick(30);
    });
    assert.equal(bagsPdfAllowed.filesOf('t1')[0].why, null);
    assert.ok(bagsPdfAllowed.filesOf('t1')[0].id, 'PDF uploads when accept names application/pdf');
    assert.equal(stubPdfAllowed.log.uploads.length, 1);
    bagsPdfAllowed.close();
    bags.close();
  });
});

test('voice lands spoken words in the box as text without sending automatically, and closes mic cleanly', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskFileBags, parseTaskFilesCap } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    const { createTaskFilesStub } = await d.ssr('/src/v2/next/tasks/files-stub.ts');
    const { TaskFilesBox } = await d.ssr('/src/v2/next/tasks/files.tsx');
    const stub = createTaskFilesStub({ heardText: 'Check the garden hose' });
    const cap = parseTaskFilesCap(stub.tasksListPayload().files);
    const bags = new TaskFileBags(stub.fileDeps);
    bags.configure(cap, true);

    let draft = '';
    const sent = [];
    const render = async () => {
      await d.mount(d.React.createElement(TaskFilesBox, {
        spot: '',
        cap,
        bags,
        draft,
        placeholder: 'Add a task',
        writeDown: stub.writeDown,
        hearDeps: stub.hearDeps,
        onType: (t) => { draft = t; },
        onSend: (payload) => sent.push(payload),
      }));
    };
    await render();
    assert.equal(stub.micOpen, false, 'never records before press');
    assert.equal(stub.log.hears, 0);

    await d.click(d.q('[data-task-speak="off"]'));
    await settle(d);
    assert.equal(stub.micOpen, true, 'mic opens on press');
    assert.ok(d.q('[data-task-hear-bar]'));

    await d.click(d.q('[data-task-speak="listening"]'));
    await settle(d);
    assert.equal(stub.micOpen, false, 'mic closes on second press');
    assert.equal(stub.log.hears, 1);
    assert.equal(draft, 'Check the garden hose');
    assert.equal(sent.length, 0, 'spoken words are NOT sent automatically');

    await render();
    await d.click(d.q('[data-task-send]'));
    await settle(d);
    assert.equal(sent.length, 1);
    assert.equal(sent[0].text, 'Check the garden hose');
    bags.close();
  });
});

test('all 9 languages have non-empty strings for every key', async () => {
  await withDom(server, {}, async (d) => {
    const { filesText } = await d.ssr('/src/v2/next/tasks/files-i18n.ts');
    const locales = ['en-GB', 'de-DE', 'es-ES', 'fr-FR', 'it-IT', 'nb-NO', 'nl-NL', 'pt-BR', 'sv-SE'];
    const fileKeys = ['files.add', 'files.tooLarge', 'files.badType', 'files.pdfNotYet', 'files.noFolder', 'files.retryGone', 'files.lineGone', 'files.needWords', 'box.send'];
    const voiceKeys = ['voice.talk', 'voice.stop', 'voice.cancel', 'voice.listening', 'voice.time'];
    for (const loc of locales) {
      for (const k of fileKeys) {
        const s = filesText(k, { max: 25, count: 10, name: 'x', percent: 50 }, loc);
        assert.ok(typeof s === 'string' && s.trim().length > 0, `${loc} ${k}`);
      }
      for (const k of voiceKeys) {
        const s = filesText(k, { time: '0:05', max: '2:00' }, loc);
        assert.ok(typeof s === 'string' && s.trim().length > 0, `${loc} ${k}`);
      }
    }
    assert.match(filesText('voice.talk', undefined, 'de-DE'), /Sprechen/);
  });
});

test('reply allows files without words; answer always requires words', async () => {
  await withDom(server, {}, async (d) => {
    const { TaskFileBags, parseTaskFilesCap } = await d.ssr('/src/v2/next/tasks/files-contract.ts');
    const { createTaskFilesStub } = await d.ssr('/src/v2/next/tasks/files-stub.ts');
    const { TaskFilesBox, TaskRetryFilesNote, TaskLineFilesNote } = await d.ssr('/src/v2/next/tasks/files.tsx');
    const stub = createTaskFilesStub();
    const cap = parseTaskFilesCap(stub.tasksListPayload().files);
    const bags = new TaskFileBags(stub.fileDeps);
    bags.configure(cap, true);

    await d.act(async () => {
      bags.add('t1', [makeFile(d, 'photo.png', 20, 'image/png')]);
      await tick(30);
    });

    await d.mount(d.React.createElement(TaskFilesBox, {
      spot: 't1', kind: 'reply', cap, bags, draft: '', placeholder: 'Reply', onType: () => {}, onSend: () => {},
    }));
    await settle(d);
    assert.equal(d.q('[data-task-send]').disabled, false, 'reply with ready file and empty text can send');

    await d.mount(d.React.createElement(TaskFilesBox, {
      spot: 't1', kind: 'answer', cap, bags, draft: '', placeholder: 'Answer', onType: () => {}, onSend: () => {},
    }));
    await settle(d);
    assert.equal(d.q('[data-task-send]').disabled, true, 'answer requires words even with ready file');
    assert.ok(d.q('[data-task-files-need-words]'));

    await d.mount(d.React.createElement('div', null, d.React.createElement(TaskRetryFilesNote), d.React.createElement(TaskLineFilesNote)));
    assert.ok(d.q('[data-task-files-retry-gone]'));
    assert.ok(d.q('[data-task-files-line-gone]'));
    bags.close();
  });
});
