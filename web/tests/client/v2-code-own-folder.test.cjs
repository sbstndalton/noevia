'use strict';
// A task in a folder of his own (GET /api/code/folders): it is started, read, answered and stopped at /api/code/tasks, has a page address without a project, and is in every
// list a project's task is in. Made-up server: qa/code-folders-stub.cjs. jsdom through Vite SSR, not a real browser: qa/v2-code-import.cjs looks at sizes.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, json } = require('./v2-dom-harness.cjs');
const { openCode, openProject, count } = require('./v2-project-world.cjs');
const { task, APPROVAL, LINES, codeServer } = require('./v2-code-fixtures.cjs');
const { foldersServer, folder } = require('../../qa/code-folders-stub.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const OWN = 'f_00000000000000000000000000000001';
const world = (over = {}) => foldersServer({ projects: { p1: 'Kitchen' }, folders: [folder({ id: OWN, name: 'Garden plan' }), { id: 'api', name: 'api', kind: 'server' }], ...over });
const mine = (over = {}) => ({ ...task({ id: 'o1', ...over }), in: OWN });
/** Code's page at `hash` over both servers: the project's (codeServer) and his folders'. */
async function code({ s = world(), c = codeServer(), hash = '#/code/new', folder: last = OWN, active = false, ...rest } = {}, fn) {
  const routes = (rel, method, body) => { const r = s.taskRoutes(rel, method, body) ?? s.routes(rel, method, body); return r ? json(r.body, r.status) : c.routes(rel, method, body); };
  return openCode(server, { flags: { codeHarness: true }, hash, folder: last, routes, active, ...rest }, (d) => fn({ ...d, s, c,
    write: (words) => d.setValue(d.q('[data-code-box] textarea'), words), send: async () => { await d.click(d.q('[data-code-box] button[type="submit"]')); await d.settle(150); },
    asked: (re, method = 'GET') => count(d.requests, re, method), page: () => d.q('[data-code-page]').textContent }));
}

test('a start goes to the folder’s own address, and the task has a page without a project', async () => {
  await code({}, async (d) => {
    assert.equal(d.q('.code-where').textContent, 'Garden plan'); await d.open('may'); assert.equal(d.q('[data-under]'), null, 'it is listed under no project'); await d.shut('may');
    await d.write('Sort the beds'); await d.send();
    assert.deepEqual(d.s.starts, [{ folder: OWN, prompt: 'Sort the beds', capabilities: ['read_repository', 'edit_file'], domains: [], harness: 'pi' }]);
    assert.equal(d.c.starts.length, 0, 'nothing went to the project');
    const id = d.s.tasks[0].id; assert.equal(d.w.location.hash, `#/code/task/${id}`);
    await d.settle(150);
    assert.equal(d.q('[data-task-id]').dataset.taskId, id); assert.match(d.page(), /Sort the beds/);
    assert.equal(d.q('[data-code-box] textarea').value, '', 'the words are sent');
    assert.match(d.q('[data-code-box] textarea').placeholder, /in Garden plan$/, 'the folder by its name');
    assert.doesNotMatch(d.page(), /f_0/);
  });
});

test('opened by its address alone, as after a reload or on another device, it is read, answered and stopped there', async () => {
  const s = world(); s.tasks.push(mine({ status: 'waiting_approval', approval: APPROVAL }));
  await code({ s, hash: '#/code/task/o1', folder: 'api' }, async (d) => {
    assert.equal(d.question().title, 'Run this command?'); assert.equal(d.asked(/\/api\/projects\/p1\/code\/o1/), 0);
    await d.click(d.button('Allow once')); await d.settle(120);
    assert.deepEqual(s.decisions, [{ task: 'o1', decision: 'approve', approvalId: 'a1' }]); assert.equal(d.question(), null);
    assert.match(d.q('[data-code-box] textarea').placeholder, /in Garden plan$/, 'the next task is meant for the same folder');
    assert.match(d.q('.code-box-busy').textContent, /A task is working\. A task in one of your own folders runs on its own\./);
    await d.click(d.button('Stop this task…')); await d.settle(60); await d.click(d.dialogButton('Stop task')); await d.settle(120);
    assert.deepEqual(s.cancels, ['o1']); assert.equal(d.q('[data-task-id]').dataset.status, 'cancelled');
    assert.equal(d.c.decisions.length + d.c.cancels, 0);
  });
});

test('an answer is bound to the card on the screen', async () => {
  const s = world(); s.tasks.push(mine({ status: 'waiting_approval', approval: APPROVAL }));
  await code({ s, hash: '#/code/task/o1' }, async (d) => {
    // The server is at the next question already, the page is not yet.
    const allow = d.button('Allow once'); s.tasks[0].approval = { ...APPROVAL, id: 'a2', command: 'npm publish' };
    await d.click(allow); await d.settle(150);
    assert.equal(s.decisions.length, 0, 'the first card’s yes never counts for the second'); assert.match(d.page(), /npm publish/);
  });
});

test('its changes are read there too, and where the work lies is said', async () => {
  const s = world({}); s.changes = LINES; s.tasks.push(mine({ status: 'completed', result: { tools: 2 } }));
  await code({ s, hash: '#/code/task/o1' }, async (d) => {
    assert.equal(d.asked(/\/api\/code\/tasks\/o1\/changes$/), 1); assert.match(d.page(), /a\.js/);
    assert.equal(d.q('[data-work-lies]').textContent, 'This work is kept on its own copy. The next task starts without it.', 'he can’t put it together by hand there');
  });
});

test('gone, closed, or no answer: each says what it is, and nothing of a closed folder stays', async () => {
  await code({ hash: '#/code/task/nope' }, async (d) => { assert.match(d.page(), /This task isn't there any more/); assert.equal(d.q('[data-code-box]'), null); });
  const s = world(); s.tasks.push(mine({ status: 'running' }));
  await code({ s, hash: '#/code/task/o1' }, async (d) => {
    assert.match(d.page(), /Looking at the code/);
    s.folders[0].closed = 'protected'; await d.settle(150);
    assert.ok(d.q('[data-code-closed]')); assert.doesNotMatch(d.page(), /Looking at the code/); assert.equal(d.q('[data-code-box]'), null);
  });
  const off = world(); off.tasks.push(mine()); const answers = off.taskRoutes; let broken = true;
  off.taskRoutes = (rel, ...rest) => (broken && /tasks\/o1$/.test(rel) ? { status: 500, body: { error: 'x' } } : answers(rel, ...rest));
  await code({ s: off, hash: '#/code/task/o1' }, async (d) => {
    assert.match(d.page(), /Could not load/); broken = false; await d.click(d.button('Try again')); await d.settle(150); assert.equal(d.q('[data-task-id]').dataset.taskId, 'o1');
  });
});

test('every refusal of a start has its own sentence, and the words stay in the box', async () => {
  for (const [status, codeOf, re] of [[409, 'local_only', /stays on your own machines/], [409, 'cloud_needs_yes', /You haven’t said yes/], [409, 'busy_elsewhere', /can’t run side by side/], [409, 'busy', /already working in this folder/], [409, 'protected', /is protected now/], [404, 'gone', /folder isn’t there any more/], [503, 'unavailable', /can’t be reached right now/]]) {
    await code({ s: world({ refuse: { start: { status, body: { error: 'Made-up words of the server.', code: codeOf } } } }) }, async (d) => {
      await d.write('Sort the beds'); await d.send();
      assert.match(d.q('.code-problem').textContent, re, codeOf); assert.doesNotMatch(d.page(), /Made-up/);
      assert.equal(d.q('[data-code-box] textarea').value, 'Sort the beds'); assert.equal(d.w.location.hash, '#/code/new');
    });
  }
  // A project's own address says it without a code.
  const c = codeServer({ fail: { start: { status: 409, error: 'The Code sandbox is busy with another task. Try again when it has finished.' } } });
  await code({ c, folder: 'api', hash: '#/code/p1' }, async (d) => { await d.write('x'); await d.send(); assert.match(d.q('.code-problem').textContent, /can’t run side by side/); });
});

test('no Planner is offered in a folder of his own, also when it was chosen before', async () => {
  await code({ seed: (d) => d.w.localStorage.setItem('noevia.v2.codeChoices.u1.p1', JSON.stringify({ preparation: 'planner' })) }, async (d) => {
    await d.open('may'); assert.equal(d.q('[data-prepares]'), null); await d.shut('may');
    await d.write('x'); await d.send(); assert.equal(d.s.starts.length, 1); assert.ok(!('promptPreparation' in d.s.starts[0]) && !('approvePlan' in d.s.starts[0]));
  });
});

test('a folder of his own that is not known is never replaced by one of the server’s', async () => {
  const c = codeServer({ repositories: [{ id: 'api' }] });
  await code({ c, s: world({ folders: [] }) }, async (d) => {
    assert.equal(d.q('.code-where').textContent, 'Choose a folder'); await d.write('x'); await d.send();
    assert.equal(d.c.starts.length + d.s.starts.length, 0); assert.ok(d.q('[data-choice-sheet]'), 'he is asked for one');
  });
  await code({ c, s: world(), folder: '' }, async (d) => assert.equal(d.q('.code-where').textContent, 'api', 'the only one there is, for whoever never chose'));
});

test('a task that failed there is tried again there, with one press', async () => {
  await code({}, async (d) => {
    await d.write('Sort the beds'); await d.send(); await d.settle(80);
    Object.assign(d.s.tasks[0], { status: 'failed', error: 'The engine was busy with something else. Try again in a moment.' }); await d.settle(150);
    await d.click(d.q('[data-again="start"] button')); await d.settle(200);
    assert.equal(d.s.starts.length, 2); assert.deepEqual(d.s.starts[1], d.s.starts[0]); assert.equal(d.c.starts.length, 0); assert.equal(d.w.location.hash, `#/code/task/${d.s.tasks[1].id}`);
  });
});

test('the list has it: its folder, the project that came from, its own page; and it is found under that project', async () => {
  const { withDom } = require('./v2-dom-harness.cjs');
  const s = world({ folders: [folder({ id: OWN, name: 'Garden plan', project: { id: 'p1', name: 'Kitchen' } }), folder({ id: 'f_2', name: 'Notes tool', kind: 'empty', project: null })] });
  s.tasks.push(mine({ status: 'waiting_approval', approval: APPROVAL, task: 'Sort the beds' }), { ...task({ id: 'o2', status: 'completed', task: 'Write a note' }), in: 'f_2' }, { ...task({ id: 'o3', status: 'completed', task: 'Old one' }), in: 'f_gone' });
  s.rows = [{ id: 'k', projectId: 'p1', projectName: 'Kitchen', title: 'Bake', status: 'completed', stage: null, updatedAt: 5, approvalAction: null }];
  const handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: [], freeChats: [], chats: [], folders: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true }, features: [] };
    const r = s.taskRoutes(rel, method, body) ?? s.routes(rel, method, body); return r && json(r.body, r.status);
  };
  await withDom(server, { hash: '#/code/task/o1', handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache(); d.w.localStorage.removeItem('noevia.v2.codeOnly');
    const { CodeList } = await d.ssr('/src/v2/shell/CodeList.tsx'); const { useCodeTasksFeed } = await d.ssr('/src/v2/data/code-tasks.ts');
    const E = d.React.createElement; const Host = () => { useCodeTasksFeed(true); return E(CodeList, { surface: 'code' }); };
    await d.mount(E(Host)); await d.settle(200);
    const row = (id) => d.q(`.code-row[data-task-id="${id}"]`);
    const words = (id) => [...row(id).querySelectorAll('.code-row-words > span')].map((x) => x.textContent);
    assert.deepEqual(words('o1'), ['Sort the beds', 'Garden plan · Kitchen']); assert.deepEqual(words('o2'), ['Write a note', 'Notes tool'], 'one name, once'); assert.equal(words('o3')[1], '', 'its folder is gone');
    assert.equal(row('o1').getAttribute('aria-current'), 'page');
    await d.click(d.q('[data-code-only]')); await d.settle(60);
    assert.deepEqual(d.qa('[data-only]').map((b) => b.textContent), ['All projects', 'Kitchen', 'Notes tool']);
    await d.click(d.q('[data-only="p1"]')); await d.settle(60); assert.ok(row('o1') && row('k')); assert.equal(row('o2'), null);
    await d.click(d.q('[data-code-only]')); await d.settle(60); await d.click(d.q('[data-only="f_2"]')); await d.settle(60);
    assert.equal(row('o1'), null); assert.match(d.q('[data-waits-elsewhere]').textContent, /1/);
    const { lastFolder } = await d.ssr('/src/v2/data/code-folder.ts'); assert.equal(lastFolder('u1'), 'f_2', 'a new task follows it');
    await d.click(row('o2')); assert.equal(d.w.location.hash, '#/code/task/o2');
  });
});

test('what waits for him leads to that page and says the folder; a row without a project and without a word about it is no row', async () => {
  const w = await server.ssrLoadModule('/src/v2/lib/waiting-model.ts'); const { parseActiveTasks } = await server.ssrLoadModule('/src/shared/code/active-tasks.ts');
  const row = { id: 'o1', projectId: null, projectName: null, folder: { id: OWN, name: 'Garden plan' }, title: 'Sort the beds', status: 'waiting_approval', stage: null, updatedAt: 1, approvalAction: 'edit_file' };
  const { tasks } = parseActiveTasks({ tasks: [row, { ...row, id: 'x', projectId: undefined }, { ...row, id: 'y', projectId: 5 }, null] });
  assert.deepEqual(tasks.map((x) => x.id), ['o1']);
  assert.deepEqual(w.codeWaits(tasks).map((x) => [x.hash, x.where]), [['#/code/task/o1', 'Garden plan']]);
});

test('a project’s page counts the tasks of its folder in Code too', async () => {
  const s = world({ folders: [folder({ id: OWN, name: 'Kitchen', project: { id: 'p1', name: 'Kitchen' } })] }); s.tasks.push(mine({ status: 'completed' }));
  const c = codeServer({ tasks: [task({ status: 'completed' })] });
  await openProject(server, { flags: { codeHarness: true }, routes: (rel, method, body) => { const r = s.taskRoutes(rel, method, body) ?? s.routes(rel, method, body); return r ? json(r.body, r.status) : c.routes(rel, method, body); } }, async (d) => {
    await d.settle(150); assert.equal(d.q('[data-project-code]').textContent, '2 code tasks');
    assert.equal(d.q('[data-work-in-code]').textContent, 'Work on this in Code'); await d.click(d.q('[data-work-in-code]')); await d.settle(60);
    assert.equal(d.w.location.hash, '#/code/new'); assert.equal((await d.ssr('/src/v2/data/code-folder.ts')).lastFolder('u1'), OWN);
  });
});

const FIRST = { id: 'a'.repeat(64), name: 'Example Cloud' }; const OTHER = { id: 'b'.repeat(64), name: 'Other Cloud' };
const yeses = (d) => d.s.calls.filter((c) => c.method === 'POST' && /assistant$/.test(c.path)).map((c) => c.body);
const box = (d) => d.q('[data-code-box] textarea');

test('another assistant outside: he is asked before he writes, with its name; a yes starts nothing by itself', async () => {
  await code({ s: world({ assistant: FIRST }) }, async (d) => {
    assert.match(d.question().title, /^Example Cloud would see the files in this folder\. Allow it for this folder\?$/); assert.match(d.question().detail, /Example Cloud runs outside your machines/);
    assert.deepEqual(d.question().answers, ['Decline', 'Allow']); assert.equal(box(d), null, 'one thing at a time');
    await d.click(d.button('Allow')); await d.settle(120);
    assert.deepEqual(yeses(d), [{ assistant: FIRST.id, cloudOk: true }]); assert.equal(d.question(), null); assert.equal(d.s.starts.length, 0);
    await d.write('Sort the beds'); await d.send(); assert.equal(d.s.starts.length, 1); assert.match(d.w.location.hash, /#\/code\/task\//);
  });
});

test('with words in the box he is asked when he presses Start, and after the yes the start goes on with them', async () => {
  const seed = (d) => { d.w.localStorage.setItem('noevia:chat-drafts-owner', 'u1'); d.w.localStorage.setItem('noevia:chat-drafts', JSON.stringify({ 'code-new': { text: 'Sort the beds', updatedAt: Date.now() } })); };
  await code({ s: world({ assistant: FIRST }), seed }, async (d) => {
    assert.equal(d.question(), null); assert.equal(box(d).value, 'Sort the beds');
    await d.send(); assert.ok(d.question()); assert.equal(d.s.starts.length, 0, 'nothing starts before the yes');
    await d.click(d.button('Allow')); await d.settle(200);
    assert.deepEqual(d.s.starts.map((x) => x.prompt), ['Sort the beds']); assert.match(d.w.location.hash, /#\/code\/task\//);
  });
});

test('a no starts nothing and loses no word; he is asked again only when he presses Start', async () => {
  await code({ s: world({ assistant: FIRST }) }, async (d) => {
    await d.click(d.button('Decline')); await d.settle(60); assert.equal(d.question(), null);
    await d.write('Sort the beds'); await d.send(); assert.ok(d.question());
    await d.click(d.button('Decline')); await d.settle(60);
    assert.equal(box(d).value, 'Sort the beds'); assert.equal(d.s.starts.length + yeses(d).length, 0);
  });
});

test('the assistant changes on the way: at the start he is asked then, and a yes to one is none to another', async () => {
  await code({}, async (d) => {
    await d.write('Sort the beds'); d.s.assistant = FIRST; await d.send(); await d.settle(100);
    assert.match(d.question().title, /Example Cloud/); assert.equal(d.s.tasks.length, 0); assert.equal(d.q('.code-problem'), null, 'the question says it, and nothing else');
    d.s.assistant = OTHER; await d.click(d.button('Allow')); await d.settle(150);
    assert.equal(d.s.agreed, null); assert.equal(d.s.tasks.length, 0); assert.match(d.question().title, /Other Cloud/); assert.match(d.page(), /Something changed in the meantime/);
    await d.click(d.button('Allow')); await d.settle(200);
    assert.equal(d.s.agreed, OTHER.id); assert.deepEqual(d.s.tasks.map((x) => x.task), ['Sort the beds']);
  });
});

test('work that stays here is offered no yes, and an older server neither', async () => {
  await code({ s: world({ assistant: { ...FIRST, allowed: false } }) }, async (d) => {
    assert.equal(d.question(), null); await d.write('x'); await d.send(); assert.equal(d.question(), null); assert.match(d.q('.code-problem').textContent, /stays on your own machines/);
  });
});

test('a folder that stays on his machines has its sign wherever it is named, and what would leave them cannot be allowed there', async () => {
  const s = world(); s.folders[0].staysHome = true; s.tasks.push(mine({ status: 'completed', result: { tools: 1 } }));
  const c = codeServer({ defaultCapabilities: ['read_repository', 'edit_file', 'git_push'] });
  await code({ s, c }, async (d) => {
    assert.ok(d.q('.code-where [data-home]')); await d.open('may');
    for (const a of ['network', 'install_dependency', 'git_push']) { const b = d.q(`[data-may="${a}"]`); assert.equal(b.disabled, true, a); assert.match(b.textContent, /not in this folder/); }
    await d.shut('may'); await d.write('x'); await d.send(); assert.deepEqual(s.starts[0].capabilities, ['read_repository', 'edit_file']);
    await d.goTo('#/code/task/o1'); assert.ok(d.q('[data-code-folder] [data-home]'));
  });
  await code({ s: world() }, async (d) => assert.equal(d.q('[data-home]'), null));
});

const asleep = (over = {}) => mine({ status: 'waiting_approval', holds: false, approval: { ...APPROVAL, asleep: true }, ...over });
test('a question that sleeps says so, and holds nothing: the next task is started beside it', async () => {
  const s = world(); s.tasks.push(asleep());
  await code({ s, hash: '#/code/task/o1' }, async (d) => assert.ok(d.q('[data-asleep]')));
  await code({ s, active: true }, async (d) => { assert.equal(d.q('.code-box-busy'), null, 'nothing to wait for'); await d.write('Sort the beds'); await d.send(); assert.equal(s.starts.length, 1); });
  const h = world(); h.tasks.push(asleep({ holds: true }));
  await code({ s: h, active: true }, async (d) => { await d.write('Sort the beds'); await d.send(); assert.equal(h.starts.length, 0, 'its program still stands behind it'); assert.match(d.q('.code-box-busy').textContent, /runs on its own/); });
});

test('an answer that wakes a task is refused like a start: each reason has its sentence, and the question stays', async () => {
  for (const [status, codeOf, re] of [[409, 'local_only', /stays on your own machines.*still waits/], [409, 'cloud_needs_yes', /needs your yes for this folder first.*still waits/], [409, 'busy_elsewhere', /can’t run side by side.*still waits/], [409, 'busy', /working in this folder.*still waits/], [409, 'not_whole', /doesn’t show all/], [409, 'work_missing', /can’t be taken up again.*still waits/], [503, 'unavailable', /still waits; try again/]]) {
    const s = world({ refuse: { approve: { status, body: { error: 'Made-up words of the server.', code: codeOf } } } }); s.tasks.push(asleep());
    await code({ s, hash: '#/code/task/o1' }, async (d) => {
      await d.click(d.button('Allow once')); await d.settle(150);
      assert.match(d.q('.code-problem').textContent, re, codeOf); assert.doesNotMatch(d.page(), /Made-up|of this project/); assert.equal(d.question()?.title, 'Run this command?', `${codeOf}: the question waits on`); assert.equal(s.decisions.length, 0);
      await d.click(d.button('Allow once')); await d.settle(150); assert.equal(s.decisions.length, 1, 'and is answered later'); assert.equal(d.q('.code-problem'), null);
    });
  }
});

test('answered elsewhere, or ended: the question goes; closed: nothing of the folder stays, and the reason is said once', async () => {
  for (const [codeOf, status, re] of [['answered', 'running', /already answered/], ['ended', 'cancelled', /has ended/]]) {
    const s = world({ refuse: { approve: { status: 409, body: { error: 'x', code: codeOf } } } }); s.tasks.push(asleep());
    await code({ s, hash: '#/code/task/o1' }, async (d) => { const allow = d.button('Allow once'); Object.assign(s.tasks[0], { status, approval: null }); await d.click(allow); await d.settle(150); assert.equal(d.question(), null, codeOf); assert.match(d.q('.code-problem').textContent, re); });
  }
  const s = world(); s.tasks.push(asleep());
  await code({ s, hash: '#/code/task/o1' }, async (d) => {
    const allow = d.button('Allow once'); s.folders[0].closed = 'protected'; await d.click(allow); await d.settle(150);
    assert.ok(d.q('[data-code-closed]')); assert.equal(d.question(), null); assert.equal((d.page().match(/is protected now/g) ?? []).length, 1);
  });
});

test('the assistant is another one when he answers: it is asked in the question’s place, and his answer goes on after the yes', async () => {
  const fresh = (over) => { const s = world({ assistant: { id: 'x2', name: 'Cloud Coder' }, ...over }); s.tasks.push(asleep()); return s; };
  const yes = fresh();
  await code({ s: yes, hash: '#/code/task/o1' }, async (d) => {
    assert.equal(d.question().title, 'Run this command?'); await d.click(d.button('Allow once')); await d.settle(200);
    assert.match(d.question().title, /Cloud Coder/); assert.equal(yes.decisions.length, 0);
    await d.click(d.button('Allow')); await d.settle(250);
    assert.equal(yes.agreed, 'x2'); assert.deepEqual(yes.decisions, [{ task: 'o1', decision: 'approve', approvalId: 'a1' }]); assert.equal(yes.starts.length, 0);
  });
  const nay = fresh();
  await code({ s: nay, hash: '#/code/task/o1' }, async (d) => {
    await d.click(d.button('Allow once')); await d.settle(200); await d.click(d.button('Decline')); await d.settle(150);
    assert.equal(nay.agreed, null); assert.equal(nay.decisions.length, 0); assert.equal(d.question().title, 'Run this command?'); assert.match(d.q('.code-problem').textContent, /needs your yes/);
    await d.click(d.button('Allow once')); await d.settle(200); assert.match(d.question().title, /Cloud Coder/, 'asked again when he answers again');
    // Meanwhile it is another question: his answer to the first counts for nothing there.
    Object.assign(nay.tasks[0], { approval: { ...APPROVAL, id: 'a2', command: 'npm publish', asleep: true } }); await d.settle(250); assert.equal(d.question().title, 'Run this command?'); assert.match(d.page(), /npm publish/); assert.equal(nay.decisions.length, 0);
  });
});
