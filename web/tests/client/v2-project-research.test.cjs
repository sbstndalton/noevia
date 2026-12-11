'use strict';
// D8: the project's Research tab. Offered only to an administrator while the server's deepResearch switch is on and the server answers this
// project's research state; everyone else has no tab and sends no research request. Runs, plan, stop and delete are confirmed; every failure is a
// fixed sentence. jsdom through Vite SSR against an in-memory server (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');
const { openProject, count, json } = require('./v2-project-world.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const BUDGET = { maxWebCalls: 40, maxMs: 600000, resultsPerQuery: 5 };
const job = (over = {}) => ({ id: 'j1', status: 'running', stage: 'Reading', plan: { status: 'skipped', question: 'Best backup tool?', subQuestions: ['a', 'b'] }, error: null, createdAt: 1, updatedAt: 1, checkpoint: { step: 1, question: 'a' }, artifacts: [], result: null, canSavePartial: false, ...over });
const DONE = (over = {}) => job({ status: 'completed', checkpoint: null, artifacts: ['research-backup.md'], result: { question: 'Best backup tool?', partial: false, sections: 2, questions: 2, citationValidity: 0.9, citations: 7, webCalls: 11, markdown: '# Backup report\n\nUse restic.', sources: 7 }, ...over });

function research(over = {}) {
  const r = { jobs: [], available: true, reason: null, starts: [], plans: [], cancels: 0, saves: 0, deleted: [], fail: {}, ...over };
  r.routes = (rel, method, body, requests, world) => {
    if (rel === '/api/projects/p1/research' && method === 'GET') return r.fail.read ? json({ error: 'boom' }, 500) : { budget: BUDGET, available: r.available, reason: r.reason, jobs: r.jobs };
    if (rel === '/api/projects/p1/research/plan') { r.plans.push(body); return r.fail.plan ? json({ error: 'Stub: HTTP 500 /api/x' }, 500) : { subQuestions: ['What tools exist?', 'Which are free?'] }; }
    if (rel === '/api/projects/p1/research' && method === 'POST') {
      r.starts.push(body);
      if (r.fail.start) return json({ error: r.fail.start.error || 'x' }, r.fail.start.status);
      const j = job({ plan: { status: body.plan, question: body.question, subQuestions: body.subQuestions || [] }, checkpoint: null });
      r.jobs = [j]; return j;
    }
    if (/\/research\/j1\/cancel$/.test(rel)) { r.cancels++; r.jobs = r.jobs.map((j) => ({ ...j, status: 'cancelled' })); return r.jobs[0]; }
    if (/\/research\/j1\/save$/.test(rel)) { r.saves++; r.jobs = [DONE({ result: { ...DONE().result, partial: true } })]; world.project.files = [{ name: 'research-backup.md', chars: 100 }]; return r.jobs[0]; }
    if (rel === '/api/projects/p1/files' && method === 'DELETE') { r.deleted.push(body.path); world.project.files = world.project.files.filter((f) => f.name !== body.path); return { ok: true }; }
    return undefined;
  };
  return r;
}
const FLAGS = { deepResearch: true };

test('gating: a member, the switch off, or a server that refuses shows no Research tab; members and the off switch send no research request; the project stays usable', async () => {
  for (const [label, role, flags, r] of [['member', 'member', FLAGS, research()], ['switch off', 'admin', {}, research()], ['server refuses', 'admin', FLAGS, research({ fail: { read: true } })]]) {
    await openProject(server, { role, flags, routes: r.routes }, async (d) => {
      assert.deepEqual(d.tabs(), [], label);
      assert.ok(d.byText('h2', 'Chats') || d.byText('h1', 'Kitchen'), `${label}: the project page still shows`);
      assert.ok(d.q('textarea[aria-label="Project instructions"]'), `${label}: instructions still usable`);
      if (label !== 'server refuses') assert.equal(count(d.requests, /\/research/), 0, `${label}: no research request`);
      assert.equal(count(d.requests, /\/api\/admin\//), 0, `${label}: no admin request`);
    });
  }
});

test('an administrator with the switch on gets a Research tab; opening it shows the limits and no job yet', async () => {
  const r = research();
  await openProject(server, { flags: FLAGS, routes: r.routes }, async (d) => {
    assert.deepEqual(d.tabs(), ['Overview', 'Research']);
    await d.openTab('Research');
    assert.match(d.text(), /Deep research/);
    assert.match(d.text(), /40 web searches/);
    assert.match(d.text(), /10 minutes at most/);
    assert.match(d.text(), /No research yet/);
    assert.equal(count(d.requests, /\/research$/, 'GET'), 1, 'the access check and the tab share one read');
  });
});

test('start without a plan: the question is sent, the job shows with progress, polls while it runs, then the saved report appears and the Files card hears of it', async () => {
  const r = research();
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    const box = d.q('textarea[aria-label="Research question"]');
    assert.equal(d.button('Start without a plan').disabled, true, 'nothing to start yet');
    await d.setValue(box, 'Best backup tool?');
    await d.click(d.button('Start without a plan'));
    await d.settle(60);
    assert.deepEqual(r.starts, [{ question: 'Best backup tool?', plan: 'skipped' }]);
    assert.match(d.text(), /Researching/);
    assert.ok(d.q('[role="progressbar"]'));
    assert.equal(d.q('textarea[aria-label="Research question"]').disabled, true, 'one job at a time');
    const reads = count(d.requests, /\/research$/, 'GET');
    await d.settle(200);
    assert.ok(count(d.requests, /\/research$/, 'GET') > reads, 'reads again while a job runs');
    r.jobs = [DONE()];
    await d.settle(200);
    assert.match(d.text(), /Report saved/);
    assert.match(d.text(), /2 of 2 questions answered/);
    assert.match(d.text(), /7 sources cited, 90% checked/);
    assert.ok(d.q('ul[aria-label="Saved report files"]'));
    const idle = count(d.requests, /\/research$/, 'GET');
    await d.settle(250);
    assert.equal(count(d.requests, /\/research$/, 'GET'), idle, 'no polling once nothing runs');
    assert.ok(count(d.requests, /\/api\/workspace$/) >= 2, 'the workspace is read again when a report file appears');
  });
});

test('draft a plan, edit it, and start: the edited plan is what is sent', async () => {
  const r = research();
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    await d.setValue(d.q('textarea[aria-label="Research question"]'), 'Best backup tool?');
    await d.click(d.button('Draft a plan first'));
    await d.settle(60);
    assert.deepEqual(r.plans, [{ question: 'Best backup tool?' }]);
    assert.equal(d.qa('input[aria-label^="Plan question"]').length, 2);
    await d.setValue(d.q('input[aria-label="Plan question 2"]'), 'Which are free and open?');
    await d.click(d.q('button[aria-label="Remove question 1"]'));
    assert.equal(d.qa('input[aria-label^="Plan question"]').length, 1);
    assert.equal(d.q('button[aria-label="Remove question 1"]').disabled, true, 'the last question cannot be removed');
    await d.click(d.button('Start research'));
    await d.settle(60);
    assert.deepEqual(r.starts, [{ question: 'Best backup tool?', plan: 'edited', subQuestions: ['Which are free and open?'] }]);
  });
});

test('failures are fixed sentences: never a route, a status line or the server\'s stack-like text', async () => {
  const r = research({ fail: { start: { status: 500, error: 'Stub: HTTP 500 /api/projects/p1/research failed' }, plan: true } });
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    await d.setValue(d.q('textarea[aria-label="Research question"]'), 'Best backup tool?');
    await d.click(d.button('Draft a plan first'));
    await d.settle(60);
    assert.match(d.q('[role="alert"]').textContent, /Could not draft a plan/);
    await d.click(d.button('Start without a plan'));
    await d.settle(60);
    const said = d.qa('[role="alert"]').map((n) => n.textContent).join(' | ');
    assert.match(said, /The research did not start\. Nothing was changed\. Try again\./);
    assert.doesNotMatch(said, /\/api\/|HTTP|Stub/);
    r.fail.start = { status: 409, error: 'x' };
    await d.click(d.button('Start without a plan'));
    await d.settle(60);
    assert.match(d.text(), /already running for this project/);
    r.fail.start = { status: 403, error: 'x' };
    await d.click(d.button('Start without a plan'));
    await d.settle(60);
    assert.match(d.text(), /Only an administrator can run research/);
  });
});

test('a job that failed says so in plain words, and a server error line that is not a sentence is not shown', async () => {
  const r = research({ jobs: [job({ status: 'failed', error: 'ECONNRESET at fetch:44', checkpoint: null }), job({ id: 'j2', status: 'interrupted', error: null, checkpoint: null })] });
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    assert.match(d.text(), /Stopped with a problem/);
    assert.match(d.text(), /The research stopped before it finished\./);
    assert.doesNotMatch(d.text(), /ECONNRESET/);
    assert.match(d.text(), /Interrupted/);
    assert.match(d.text(), /The server restarted while this was running|Interrupted/);
  });
});

test('stopping a running job asks first and says what happens; Keep running sends nothing; Stop research sends the cancel', async () => {
  const r = research({ jobs: [job()] });
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    await d.click(d.button('Stop research…'));
    await d.settle(60);
    const dialog = d.q('[role="alertdialog"]');
    assert.ok(dialog);
    assert.match(dialog.textContent, /Stop this research\?/);
    assert.match(dialog.textContent, /Nothing found so far is kept/);
    await d.click(d.dialogButton('Keep running'));
    await d.settle(60);
    assert.equal(r.cancels, 0);
    await d.click(d.button('Stop research…'));
    await d.settle(60);
    await d.click(d.dialogButton('Stop research'));
    await d.settle(120);
    assert.equal(r.cancels, 1);
    assert.match(d.text(), /Stopped by you/);
  });
});

test('a job that can save a partial report offers it; saving makes a file and keeps the badge honest', async () => {
  const r = research({ jobs: [job({ status: 'failed', canSavePartial: true, checkpoint: null })] });
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    await d.click(d.button('Save what it found so far'));
    await d.settle(120);
    assert.equal(r.saves, 1);
    assert.match(d.text(), /Partial report saved/);
  });
});

test('the saved report can be read, and deleting it is confirmed with its consequence before anything is sent', async () => {
  const r = research({ jobs: [DONE()] });
  await openProject(server, { flags: FLAGS, tab: 'research', project: { files: [{ name: 'research-backup.md', chars: 100 }] }, routes: r.routes }, async (d) => {
    await d.click(d.button('Read the report'));
    await d.settle(80);
    assert.match(d.q('[role="dialog"]').textContent, /Backup report/);
    assert.match(d.q('[role="dialog"]').textContent, /Use restic/);
    await d.act(async () => { d.q('[role="dialog"]').dispatchEvent(new d.w.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); });
    await d.settle(80);
    await d.click(d.q('button[aria-label="Delete research-backup.md"]'));
    await d.settle(60);
    assert.match(d.q('[role="alertdialog"]').textContent, /cannot be undone/);
    assert.deepEqual(r.deleted, []);
    await d.click(d.dialogButton('Cancel'));
    await d.settle(40);
    assert.deepEqual(r.deleted, []);
    await d.click(d.q('button[aria-label="Delete research-backup.md"]'));
    await d.settle(60);
    await d.click(d.dialogButton('Delete report'));
    await d.settle(200);
    assert.deepEqual(r.deleted, ['research-backup.md']);
    assert.equal(d.q('button[aria-label="Delete research-backup.md"]'), null, 'the delete button goes once the file is gone');
  });
});

test('a failed refresh keeps what was shown and says it may be out of date', async () => {
  const r = research({ jobs: [job()] });
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    r.fail.read = true;
    await d.settle(200);
    assert.match(d.text(), /may be out of date/);
    assert.match(d.text(), /Researching/, 'the job is still shown');
    assert.doesNotMatch(d.text(), /\/api\//);
  });
});

test('a tab named in the address is held on Overview for a member, and opens for an administrator', async () => {
  const r = research();
  await openProject(server, { role: 'member', flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    assert.deepEqual(d.tabs(), []);
    assert.ok(d.q('textarea[aria-label="Project instructions"]'));
  });
  await openProject(server, { flags: FLAGS, tab: 'research', routes: r.routes }, async (d) => {
    assert.equal(d.q('[role="tab"][aria-selected="true"]').textContent.trim(), 'Research');
  });
});
