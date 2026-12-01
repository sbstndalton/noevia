'use strict';
// D10: the project's Browser tab. Offered only to an administrator while the server's browserExecutor switch is on and the server answers this
// project's browser state; the proxy (egress) state is told in plain words, an approval has two answers and a stale one is refused before it is sent.
// jsdom through Vite SSR against an in-memory server (not a real browser).
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');
const { openProject, count, json } = require('./v2-project-world.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const APPROVAL = { id: 'ap1', action: 'submit', reason: 'The page wants to send the order form.', origin: 'https://shop.example.com', element: { tag: 'button', type: 'submit', role: 'button', name: 'Order', text: 'Place order' }, url: null, typed: '••••', file: null, screenshotOmitted: true };
const task = (over = {}) => ({ id: 'b1', status: 'running', stage: 'x', error: null, createdAt: 1, updatedAt: 1, domains: ['shop.example.com'], capabilities: [], steps: [], approval: null, result: null, ...over });

function browser(over = {}) {
  const b = { network: true, networkState: 'ready', tasks: [], starts: [], decisions: [], cancels: 0, fail: {}, ...over };
  b.routes = (rel, method, body) => {
    if (rel === '/api/projects/p1/browser' && method === 'GET') return b.fail.read ? json({ error: 'boom' }, 500) : { capabilities: [], network: b.network, networkState: b.networkState, tasks: b.tasks };
    if (rel === '/api/projects/p1/browser' && method === 'POST') {
      b.starts.push(body);
      if (b.fail.start) return json({ error: 'Stub: HTTP 500 /api/projects/p1/browser' }, b.fail.start);
      b.tasks = [task({ domains: body.domains })]; return { taskId: 'b1', domains: body.domains };
    }
    if (/\/browser\/b1\/approve$/.test(rel)) {
      b.decisions.push(body);
      if (b.fail.decide) return json({ error: 'x' }, b.fail.decide);
      b.tasks = [task({ status: 'running' })]; return { ok: true };
    }
    if (/\/browser\/b1\/cancel$/.test(rel)) { b.cancels++; b.tasks = [task({ status: 'cancelled' })]; return b.tasks[0]; }
    return undefined;
  };
  return b;
}
const FLAGS = { browserExecutor: true };

test('gating: a member, the switch off, or a server that refuses shows no Browser tab and a member or off switch sends no browser request', async () => {
  for (const [label, role, flags, b] of [['member', 'member', FLAGS, browser()], ['switch off', 'admin', {}, browser()], ['server refuses', 'admin', FLAGS, browser({ fail: { read: true } })]]) {
    await openProject(server, { role, flags, routes: b.routes }, async (d) => {
      assert.deepEqual(d.tabs(), [], label);
      assert.ok(d.q('textarea[aria-label="Project instructions"]'), `${label}: project still usable`);
      if (label !== 'server refuses') assert.equal(count(d.requests, /\/browser/), 0, label);
      assert.equal(count(d.requests, /\/api\/admin\//), 0);
    });
  }
});

test('an administrator with the switch on gets a Browser tab; Open is off until a site is typed; the sites are sent as a clean list', async () => {
  const b = browser();
  await openProject(server, { flags: FLAGS, routes: b.routes }, async (d) => {
    assert.deepEqual(d.tabs(), ['Overview', 'Browser']);
    await d.openTab('Browser');
    assert.match(d.text(), /private web browser/);
    assert.equal(d.button('Open a browser task').disabled, true);
    await d.setValue(d.q('input[aria-label="Sites it may reach"]'), 'shop.example.com, docs.example.com  shop.example.com   docs2.example.com');
    await d.click(d.button('Open a browser task'));
    await d.settle(80);
    assert.deepEqual(b.starts, [{ domains: ['shop.example.com', 'docs.example.com', 'docs2.example.com'] }]);
    assert.match(d.text(), /shop\.example\.com|docs2\.example\.com/);
    assert.match(d.text(), /Running/);
    assert.equal(d.q('input[aria-label="Sites it may reach"]').disabled, true, 'one task at a time');
  });
});

test('proxy not ready: the reason is in plain words, Open stays off, and only the not-set-up case names the technical setting', async () => {
  for (const [state, expect, technical, advice] of [['unconfigured', /network proxy is not available/, true, false], ['unavailable', /not answering right now/, false, true]]) {
    const b = browser({ network: false, networkState: state });
    await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
      assert.match(d.q('[role="status"]').textContent, expect);
      assert.equal(!!d.byText('code', 'CODE_EGRESS_PORT'), technical, state);
      assert.equal(!!d.q('[data-note="egress-still-down"]'), advice, state);
      await d.setValue(d.q('input[aria-label="Sites it may reach"]'), 'a.example.com');
      assert.equal(d.button('Open a browser task').disabled, true, 'cannot open without the proxy');
    });
  }
});

test('a failed start is a fixed sentence, never the route or status text', async () => {
  const b = browser({ fail: { start: 500 } });
  await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
    await d.setValue(d.q('input[aria-label="Sites it may reach"]'), 'a.example.com');
    await d.click(d.button('Open a browser task'));
    await d.settle(80);
    const said = d.q('[role="alert"]').textContent;
    assert.match(said, /did not open\. Nothing was changed/);
    assert.doesNotMatch(said, /\/api\/|HTTP|Stub/);
  });
});

test('an approval shows what the browser would do, has two answers, and Allow once sends the shown card\'s id', async () => {
  const b = browser({ tasks: [task({ status: 'waiting_approval', approval: APPROVAL })] });
  await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
    const card = d.q('[role="group"][aria-label="The browser is asking permission"]');
    assert.ok(card);
    assert.match(card.textContent, /Send a form — https:\/\/shop\.example\.com/);
    assert.match(card.textContent, /send the order form/);
    assert.match(card.textContent, /Place order/);
    assert.match(card.textContent, /No picture of the page was kept/);
    assert.deepEqual(d.qa('[role="group"][aria-label="The browser is asking permission"] button').map((x) => x.textContent), ['Allow once', 'Decline']);
    assert.equal(d.byText('button', 'Allow for this task'), undefined, 'no standing answer');
    await d.click(d.button('Allow once'));
    await d.settle(100);
    assert.deepEqual(b.decisions, [{ decision: 'approve', approvalId: 'ap1' }]);
    assert.equal(d.q('[role="group"][aria-label="The browser is asking permission"]'), null);
  });
});

test('a failed answer says so, and the message stays while the task is re-read', async () => {
  const b = browser({ tasks: [task({ status: 'waiting_approval', approval: APPROVAL })], fail: { decide: 500 } });
  await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
    await d.click(d.button('Allow once'));
    await d.settle(200);
    assert.match(d.q('[role="alert"]').textContent, /Your answer did not go through\. Try again\./);
    assert.ok(d.q('[role="group"][aria-label="The browser is asking permission"]'), 'the question is still there to answer again');
  });
});

test('a refused answer (the card is gone, 409) shows the question the task is on now', async () => {
  const b = browser({ tasks: [task({ status: 'waiting_approval', approval: APPROVAL })], fail: { decide: 409 } });
  await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
    b.tasks = [task({ status: 'waiting_approval', approval: { ...APPROVAL, id: 'ap2', action: 'navigate', origin: 'https://other.example.com', reason: 'It wants to open another site.' } })];
    await d.click(d.button('Allow once'));
    await d.settle(200);
    assert.match(d.q('[role="group"][aria-label="The browser is asking permission"]').textContent, /Go to a page — https:\/\/other\.example\.com/);
    assert.equal(b.decisions.length, 1, 'only the answer that was refused was sent');
  });
});

test('stopping a task is confirmed first, with what happens to a step that is waiting', async () => {
  const b = browser({ tasks: [task()] });
  await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
    await d.click(d.button('Stop this task…'));
    await d.settle(60);
    const dialog = d.q('[role="alertdialog"]');
    assert.match(dialog.textContent, /closes right away/);
    assert.match(dialog.textContent, /refused, not carried out/);
    await d.click(d.dialogButton('Keep it open'));
    await d.settle(40);
    assert.equal(b.cancels, 0);
    await d.click(d.button('Stop this task…'));
    await d.settle(60);
    await d.click(d.dialogButton('Stop task'));
    await d.settle(100);
    assert.equal(b.cancels, 1);
    assert.match(d.text(), /Stopped by you/);
  });
});

test('polling: reads again while a task runs, not when nothing runs; an unreadable task record is said plainly', async () => {
  const b = browser({ tasks: [task()] });
  await openProject(server, { flags: FLAGS, tab: 'browser', routes: b.routes }, async (d) => {
    const reads = count(d.requests, /\/browser$/, 'GET');
    await d.settle(200);
    assert.ok(count(d.requests, /\/browser$/, 'GET') > reads);
    b.tasks = [{ id: 'bx', status: 'unreadable' }];
    await d.settle(200);
    assert.match(d.text(), /record can't be read/);
    const idle = count(d.requests, /\/browser$/, 'GET');
    await d.settle(250);
    assert.equal(count(d.requests, /\/browser$/, 'GET'), idle, 'idle once nothing is active');
  });
});
