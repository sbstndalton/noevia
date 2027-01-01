'use strict';
// Focused client tests for Working-Before-Pretty final pure-UI accessibility fixes:
// - UI-B14: Zero empty [role="alert"] nodes rendered across /next routes and NovieChat/NovieComputer error slots;
//           role="alert" appears when an actual error message is present.
// - UI-B17: Phone #/settings (onList), phone #/code (list, !project, task), and #/agents/more/code (T3 ready)
//           each expose a single non-empty <h1> without duplicating headings on desktop.
if (!globalThis.DOMRect) {
  globalThis.DOMRect = class {
    constructor(x = 0, y = 0, w = 0, h = 0) {
      Object.assign(this, { x, y, width: w, height: h, top: y, left: x, right: x + w, bottom: y + h });
    }
  };
}
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { startServer, withDom, json } = require('./v2-dom-harness.cjs');

const WEB_ROOT = path.resolve(__dirname, '..', '..');
const read = (...parts) => fs.readFileSync(path.join(WEB_ROOT, ...parts), 'utf8');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const soon = (ms = 4 * 3600000) => new Date(Date.now() + ms).toISOString();
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status });

function emptyAlerts(d) {
  return [...d.qa('[role="alert"]')].filter((el) => !(el.textContent || '').trim());
}

function makeTabDeps(state = {}) {
  const she = { unlocked: false, can: false, set: false, ...state };
  return {
    she,
    deps: {
      fetch: async (url, init = {}) => {
        const p = url.replace('/api/novie-tab', '');
        const body = init.body ? JSON.parse(init.body) : undefined;
        const step = `${p}${body?.step ? ` ${body.step}` : ''}`;
        const ok = (v) => (v instanceof Response ? v : new Response(JSON.stringify(v), { status: 200 }));
        if (p === '/status') {
          return ok(she.unlocked ? { unlocked: true, until: soon(), novie: 'awake', wakes: null, runs: [], waiting: [], approval: null } : { unlocked: false });
        }
        if (p.startsWith('/history')) return ok({ messages: [], older: null });
        if (step === '/unlock begin') return ok({ challenge_id: 'c_0', options: {} });
        if (step === '/unlock answer') { she.unlocked = true; return ok({ until: soon() }); }
        if (p === '/key can') return ok({ can: false });
        if (p === '/password can') return refuse('bad_request', 400);
        return refuse('not_found');
      },
      touch: async () => {
        if (she.noTouch) throw Object.assign(new Error('no'), { name: she.noTouch });
        return { id: 'k' };
      },
      make: async () => { throw new Error('no'); },
      uuid: () => 'id',
      tab: () => 't1',
      now: () => Date.now(),
      visible: () => true,
      later: () => () => {},
      opening: { take: () => false, still: () => false },
    },
  };
}

test('UI-B14: Locked.tsx emits zero empty role="alert" when idle and sets role="alert" when unlock fails', async () => {
  const m = makeTabDeps({ noTouch: 'NotAllowedError' });
  await withDom(server, { role: 'admin', hash: '#/agents' }, async (d) => {
    d.w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
    d.w.PublicKeyCredential = function PublicKeyCredential() {};
    const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
    const { WhileLocked } = await d.ssr('/src/v2/next/chat/Locked.tsx');
    const tab = new NovieTab('u1', m.deps);

    await d.mount(d.React.createElement(WhileLocked, { tab }, d.React.createElement('p', { 'data-hers': '' }, 'unlocked')));
    await d.waitFor(() => !d.q('[data-nx-checking]'), { what: 'locked view settled' });
    await d.settle(40);

    const idleWhy = d.q('.nx-lock-why');
    assert.ok(idleWhy, 'reserved error slot stays in DOM for layout stability');
    assert.equal(idleWhy.textContent, '');
    assert.equal(idleWhy.getAttribute('role'), null, 'empty .nx-lock-why must not carry role="alert"');
    assert.equal(emptyAlerts(d).length, 0, 'zero empty [role="alert"] nodes on locked screen');

    await d.click(d.q('[data-novie-unlock]'));
    await d.waitFor(() => (d.q('.nx-lock-why')?.textContent || '').trim().length > 0, { what: 'unlock error message' });

    const errWhy = d.q('.nx-lock-why');
    assert.equal(errWhy.getAttribute('role'), 'alert', 'non-empty .nx-lock-why must carry role="alert"');
    assert.equal(emptyAlerts(d).length, 0, 'still zero empty [role="alert"] nodes after error');
  });
});

test('UI-B14: Schedules.tsx emits zero empty role="alert" when idle and sets role="alert" on schedule error', async () => {
  let failCreate = false;
  await withDom(server, {
    role: 'admin',
    hash: '#/agents/our-tasks',
    handler: (rel, method) => {
      if (rel === '/api/agents/schedules' && method === 'GET') {
        return { schedules: [{ id: 's1', title: 'Morning brief', description: 'Every day', kind: 'brief', enabled: true, rule: '0 8 * * *', timezone: 'UTC' }] };
      }
      if (rel === '/api/agents/briefing/run' && method === 'POST') {
        return failCreate ? json({ error: 'Schedule could not start.' }, 500) : { ok: true };
      }
      return undefined;
    },
  }, async (d) => {
    d.w.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
    const { Schedules } = await d.ssr('/src/v2/next/tasks/Schedules.tsx');
    await d.mount(d.React.createElement(Schedules, { here: () => {} }));
    await d.waitFor(() => d.q('[data-schedule="s1"]'), { what: 'schedule row' });

    assert.equal(emptyAlerts(d).length, 0, 'zero empty [role="alert"] nodes on Schedules when idle');

    failCreate = true;
    await d.click(d.q('[data-schedule-now]'));
    await d.waitFor(() => d.qa('[role="alert"]').some((el) => el.textContent.trim().length > 0), { what: 'schedule error alert' });
    assert.equal(emptyAlerts(d).length, 0, 'zero empty [role="alert"] nodes on Schedules after error');
  });
});

test('UI-B14: source contracts prevent unconditional empty role="alert" in NextTasks, files, Schedules, Locked, NovieChat, NovieComputer, channels, made, and earlier', () => {
  const locked = read('src', 'v2', 'next', 'chat', 'Locked.tsx');
  assert.match(locked, /role=\{whyText \? 'alert' : undefined\} className="nx-lock-why"/);

  const nextTasks = read('src', 'v2', 'next', 'tasks', 'NextTasks.tsx');
  assert.match(nextTasks, /role=\{hearWhy \? 'alert' : undefined\} className="nxtf-note" data-task-hear-why=/);

  const files = read('src', 'v2', 'next', 'tasks', 'files.tsx');
  assert.match(files, /role=\{hearWhy \? 'alert' : undefined\} className="nxtf-note" data-task-hear-why=/);

  const schedules = read('src', 'v2', 'next', 'tasks', 'Schedules.tsx');
  assert.match(schedules, /<p role=\{why \? 'alert' : undefined\}>\{why\}<\/p>/);

  const novieChat = read('src', 'v2', 'surfaces', 'NovieChat.tsx');
  assert.match(novieChat, /role=\{whyText \? 'alert' : undefined\} className="nt-why"/);
  assert.match(novieChat, /role=\{stop\.why \? 'alert' : undefined\} className="nt-reason empty:sr-only" data-novie-stop-why=""/);
  assert.match(novieChat, /role=\{note \? 'alert' : undefined\} className="nt-note" data-novie-note=/);
  assert.match(novieChat, /role=\{why \? 'alert' : undefined\} className="nt-note" data-novie-hear-why=/);
  assert.match(novieChat, /role=\{state\.leftOut \? 'alert' : undefined\} className="nt-note" data-novie-left-out=/);

  const novieComputer = read('src', 'v2', 'surfaces', 'NovieComputer.tsx');
  assert.match(novieComputer, /\{mine && <span role="alert">\{t\('shell\.novieComputer\.notSent'\)\}<\/span>\}/);

  const novieTasks = read('src', 'v2', 'surfaces', 'NovieTasks.tsx');
  assert.match(novieTasks, /role=\{why \? 'alert' : undefined\} className="nt-note" data-task-why=/);

  const channels = read('src', 'v2', 'next', 'menu', 'channels', 'index.tsx');
  assert.match(channels, /\{agentsFailed && \(\s*<EmptyHonest[\s\S]*?role="alert"/);
  assert.match(channels, /\{channelState\.loaded && channelState\.error && \(\s*<EmptyHonest[\s\S]*?role="alert"/);

  const made = read('src', 'v2', 'next', 'menu', 'made', 'index.tsx');
  assert.match(made, /\{agentsFailed && \(\s*<EmptyHonest[\s\S]*?role="alert"/);
  assert.match(made, /\{!agentsOff && !agentsFailed && !outputsState\.loading && outputsState\.error && \(\s*<EmptyHonest[\s\S]*?role="alert"/);

  const allSheMade = read('src', 'v2', 'next', 'menu', 'made', 'AllSheMade.tsx');
  assert.match(allSheMade, /function Unknown[\s\S]*?<EmptyHonest[\s\S]*?role="alert"/);

  const earlier = read('src', 'v2', 'next', 'menu', 'earlier', 'index.tsx');
  assert.match(earlier, /\{error && rows\.length === 0 && \(\s*<EmptyHonest[\s\S]*?role="alert"/);
});

async function mountShell({ phone = false, hash = '#/chat', role = 'admin', routes = () => undefined } = {}, fn) {
  const project = { id: 'p1', name: 'Kitchen', goal: '', instructions: '', memories: [], files: [], chats: [], createdAt: 1, updatedAt: 1 };
  const row = { id: 'a', projectId: 'p1', projectName: 'Kitchen', title: 'Task a', status: 'running', stage: null, updatedAt: Date.now() - 60_000, approvalAction: null };
  const handler = (rel, method, body) => {
    const own = routes(rel, method, body);
    if (own !== undefined) return own;
    if (rel === '/api/workspace') return { chats: [], freeChats: [], projects: [project], folders: [] };
    if (rel === '/api/features') return { flags: { codeHarness: true }, features: [] };
    if (rel === '/api/code/tasks') return { tasks: [row], total: 1 };
    if (rel === '/api/code/active') return { tasks: [row], total: 1 };
    return undefined;
  };
  return withDom(server, { role, hash, handler }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: phone && q === '(max-width: 767px)', addEventListener() {}, removeEventListener() {} });
    (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();
    const { setModeIntent } = await d.ssr('/src/v2/shell/mode-intent.ts');
    setModeIntent('classic');
    const { AppShell } = await d.ssr('/src/v2/shell/AppShell.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { ActiveTasksProvider } = await d.ssr('/src/v2/data/active-tasks.tsx');
    const { AgentsAvailabilityProvider } = await d.ssr('/src/v2/data/agents-availability.tsx');
    const { UnfinishedProvider } = await d.ssr('/src/v2/lib/unfinished.tsx');
    const E = d.React.createElement;
    await d.mount(E(UnfinishedProvider, null, E(WorkspaceProvider, null, E(ActiveTasksProvider, null, E(AgentsAvailabilityProvider, null, E(AppShell))))));
    await d.settle(350);
    return fn(d);
  });
}

test('UI-B17: phone #/code list exposes exactly one non-empty h1', async () => {
  await mountShell({ phone: true, hash: '#/code' }, async (d) => {
    await d.waitFor(() => d.q('main [data-code-page="list"]'), { what: 'phone code list' });
    const h1s = d.qa('h1');
    assert.equal(h1s.length, 1, 'phone #/code should have exactly one h1');
    assert.ok(h1s[0].textContent.trim().length > 0, 'phone #/code h1 must be non-empty');
    assert.equal(h1s[0].textContent.trim(), 'Code');
  });
});

test('UI-B17: phone #/settings list (onList) exposes exactly one non-empty h1 without duplicating desktop h1', async () => {
  await mountShell({ phone: true, hash: '#/settings' }, async (d) => {
    await d.waitFor(() => d.q('[data-settings-page] .snav-list'), { what: 'phone settings list' });
    const h1s = d.qa('[data-settings-page] h1');
    assert.equal(h1s.length, 1, `phone #/settings list should have exactly one h1 in [data-settings-page], saw: ${h1s.map((x) => x.outerHTML).join(' | ')}`);
    assert.ok(h1s[0].textContent.trim().length > 0, 'phone #/settings h1 must be non-empty');
    assert.equal(h1s[0].textContent.trim(), 'Settings');
    // Background pages kept in the DOM with `hidden` (AppShell settingsIsPage) or behind modal are excluded.
    const scope = d.q('[data-settings-modal]') || d.w.document;
    const scopedH1s = [...scope.querySelectorAll('h1')].filter((el) => !el.closest('[hidden]'));
    assert.equal(scopedH1s.length, 1, `active settings scope should have exactly one h1, saw: ${scopedH1s.map((x) => x.outerHTML).join(' | ')}`);
  });

  await mountShell({ phone: false, hash: '#/settings' }, async (d) => {
    await d.waitFor(() => d.q('[data-settings-page] h1'), { what: 'desktop settings heading' });
    const h1s = d.qa('[data-settings-page] h1');
    assert.equal(h1s.length, 1, 'desktop #/settings must still have exactly one h1');
    assert.equal(h1s[0].textContent.trim(), 'Providers');
  });
});

test('UI-B17: NextCodePage ready branch and Code.tsx fallback/mobile branches include sr-only h1', () => {
  const nextCode = read('src', 'v2', 'next', 'menu', 'code', 'index.tsx');
  assert.match(nextCode, /if \(t3\.status === 'ready'\)[\s\S]*?<h1 className="sr-only">\{t\('nextMenu\.code\.title'\)\}<\/h1>/);

  const code = read('src', 'v2', 'surfaces', 'Code.tsx');
  assert.match(code, /if \(listOnly\)[\s\S]*?<h1 className="sr-only">\{t\('shell\.nav\.code'\)\}<\/h1>/);
  assert.match(code, /if \(!project\)[\s\S]*?<h1 className="sr-only">\{t\('shell\.nav\.code'\)\}<\/h1>/);
  assert.match(code, /\{head \?\? <h1 className="sr-only" dir="auto">\{title\}<\/h1>\}/);
});
