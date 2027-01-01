'use strict';
// Write into a running task, steps so far, and who helps (PLAN-TASKS-TELL-STEPS.md) in src/v2/data/novie-tasks.ts + src/v2/next/tasks/NextTasks.tsx.
// Made-up door only; no network.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const tick = async (n = 20) => { for (let i = 0; i < n; i += 1) await new Promise((r) => { setImmediate(r); }); };
const settle = async (d, n = 40) => { await d.act(async () => { await tick(n); }); };
const ID = '11111111-1111-4111-8111-111111111111';
const NOW = 1_767_120_180_000;
const ok = (v) => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } });
const refuse = (code, status = 409) => new Response(JSON.stringify({ event: 'error', code, retry_after: null }), { status, headers: { 'content-type': 'application/json' } });

function makeDoor({ task, onPost } = {}) {
  const state = { task, number: 1, unlocked: true };
  const posts = [];
  let seq = 0;
  const deps = {
    fetch: async (url, init) => {
      const p = url.replace('/api/novie-tab', '');
      if (p === '/status') {
        if (!state.unlocked) return ok({ unlocked: false });
        return ok({ unlocked: true, novie: 'awake', wakes: null, runs: [], waiting: [], approval: null, tasks: state.number });
      }
      if (p.startsWith('/history')) return ok({ messages: [], older: null });
      if (p === '/tasks') {
        const { talk, older, steps, helps, told, ...row } = state.task;
        return ok({ tasks: [{ ...row, can: { ...row.can, tell: undefined } }], needs_you: 0, number: state.number });
      }
      if (p.startsWith('/task?task=')) return ok({ task: state.task });
      if (p === '/task' && init?.method === 'POST') {
        const body = JSON.parse(init.body);
        posts.push(body);
        if (onPost) return onPost(body, state);
        return ok({ task: state.task });
      }
      if (p.startsWith('/task-write')) return ok({ arrived: true });
      return refuse('not_found', 404);
    },
    touch: async () => ({}),
    make: async () => ({}),
    uuid: () => `w-${++seq}`,
    tab: () => 't1',
    now: () => NOW,
    later: () => () => {},
    visible: () => true,
    tries: () => true,
    opening: { take: () => false, still: () => false },
  };
  return { state, posts, deps };
}

function baseTask(more = {}) {
  return {
    task: ID,
    title: 'Sort the seed packets',
    state: 'working',
    why: null,
    round: 1,
    question: null,
    choices: [],
    put_off: null,
    result: null,
    cut: false,
    kept: false,
    stopping: false,
    since: NOW - 3 * 60_000,
    updated: NOW,
    allowed: null,
    helpers: null,
    step: 'searching',
    talk: [{ message: 'm1', who: 'him', at: new Date(NOW - 3 * 60_000).toISOString(), text: 'Sort the seed packets', cut: false, along: null, made: [] }],
    older: null,
    can: { reply: false, stop: true, retry: false, done: false },
    ...more,
  };
}

async function mountTask(d, door, id = ID) {
  const { NovieTab } = await d.ssr('/src/v2/data/novie-tab.ts');
  const { NextTasks } = await d.ssr('/src/v2/next/tasks/NextTasks.tsx');
  const tab = new NovieTab('u1', door.deps);
  await d.act(async () => { await tab.open(); await tick(30); });
  await d.mount(d.React.createElement(NextTasks, { tab, id }));
  await settle(d, 50);
  return tab;
}

test('older server without steps/helps/told/can.tell renders none of them and keeps the later line', () => withDom(server, {}, async (d) => {
  const door = makeDoor({ task: baseTask() });
  const tab = await mountTask(d, door);
  assert.equal(d.q('[data-task-steps-section]'), null);
  assert.equal(d.q('[data-task-helps]'), null);
  assert.equal(d.q('[data-task-told]'), null);
  assert.equal(d.q('textarea'), null);
  assert.match(d.q('[data-task-later]')?.textContent ?? '', /once she is done/);
  tab.close();
}));

test('steps omit title/detail/unknown kinds silently, show active step on the open rail, expand with more notice, and say Worked for when finished', () => withDom(server, {}, async (d) => {
  const door = makeDoor({
    task: baseTask({
      steps: {
        more: true,
        list: [
          { kind: 'reading', state: 'done', since: NOW - 180_000, ended: NOW - 120_000, title: 'SECRET_TITLE', detail: 'SECRET_DETAIL' },
          { kind: 'diary_secret_kind', state: 'done', since: NOW - 110_000, ended: NOW - 100_000, title: 'NO_LEAK' },
          { kind: 'searching', state: 'started', since: NOW - 60_000, ended: null, detail: 'PRIVATE_DETAIL' },
        ],
      },
      helps: [],
      told: [],
    }),
  });
  const tab = await mountTask(d, door);
  const body = d.q('[data-next-task]').textContent;
  assert.doesNotMatch(body, /SECRET_TITLE|SECRET_DETAIL|NO_LEAK|PRIVATE_DETAIL|diary_secret_kind/);
  // The v67 rail starts open. Collapsing keeps the active step visible.
  const toggle = d.q('[data-task-steps-toggle]');
  assert.equal(toggle.getAttribute('aria-expanded'), 'true');
  assert.equal(d.q('[data-task-step="searching"] .nxt-step-state').textContent, 'Now');
  await d.click(toggle);
  await settle(d, 20);
  assert.equal(toggle.getAttribute('aria-expanded'), 'false');
  assert.match(toggle.textContent, /Working for 3\s+min/);
  assert.match(toggle.textContent, /Show steps/);
  assert.deepEqual(d.qa('[data-task-step]').map((el) => el.dataset.taskStep), ['searching']);
  // Expand: shows earlier-steps notice + only known steps (2, never 3).
  await d.click(toggle);
  await settle(d, 20);
  assert.equal(toggle.getAttribute('aria-expanded'), 'true');
  assert.match(toggle.textContent, /Hide steps/);
  assert.ok(d.q('[data-task-steps-more]'));
  assert.deepEqual(d.qa('[data-task-step]').map((el) => el.dataset.taskStep), ['reading', 'searching']);
  // Finished: keeps steps, says "Worked for 3 min" from task.since, and a `started` step no longer looks current (`is-now`).
  const keptSteps = door.state.task.steps;
  door.state.task = baseTask({ state: 'ready', step: null, since: NOW, updated: NOW, steps: keptSteps, helps: [], told: [] });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.match(d.q('[data-task-steps-toggle]').textContent, /Worked for 3\s+min/);
  assert.equal(d.q('[data-task-step="searching"]').classList.contains('is-now'), false, 'started step is not highlighted once task ends');
  // Y1: done 3 hours later with an unfinished step shows done count, never a duration from task.updated or a partial step time.
  door.state.task = baseTask({ state: 'done', step: null, since: NOW + 3 * 3600_000, updated: NOW + 3 * 3600_000, steps: keptSteps, helps: [], told: [] });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.doesNotMatch(d.q('[data-task-steps-toggle]').textContent, /Worked for|3\s*h/i, 'Y1: done with open step shows count, not duration');
  assert.match(d.q('[data-task-steps-toggle]').textContent, /1\s+step/i);
  // New round with steps: null drops old steps completely.
  door.state.task = baseTask({ state: 'working', round: 2, steps: null, helps: null, told: [] });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.equal(d.q('[data-task-steps-section]'), null, 'null in a new round drops old steps');
  tab.close();
}));

test('steps: null and helps: null keep prior lists without saying a reason, and show nothing when no prior list exists', () => withDom(server, {}, async (d) => {
  const door = makeDoor({ task: baseTask({ steps: null, helps: null, told: [] }) });
  const tab = await mountTask(d, door);
  assert.equal(d.q('[data-task-steps-section]'), null);
  assert.equal(d.q('[data-task-helps]'), null);
  // Populate steps + helps, then return null (private time or unreadable) -> prior lists stay silently.
  door.state.task = baseTask({
    steps: { more: false, list: [{ kind: 'writing', state: 'started', since: NOW - 30_000, ended: null }] },
    helps: [{ who: 'helper', count: 2, where: 'home', since: NOW - 20_000 }],
    told: [],
  });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.ok(d.q('[data-task-steps-section]'));
  assert.ok(d.q('[data-task-helps]'));
  door.state.task = baseTask({ steps: null, helps: null, told: [] });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.ok(d.q('[data-task-steps-section]'), 'keeps prior steps on null within same round');
  assert.ok(d.q('[data-task-helps]'), 'keeps prior helps on null while working');
  // Task ends with helps: null -> helpers disappear (never shown beside a finished/stopped task).
  door.state.task = baseTask({ state: 'stopped', step: null, steps: null, helps: null, told: [] });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.equal(d.q('[data-task-helps]'), null, 'helps: null after end shows no helpers');
  tab.close();
}));

test('helps show independently of steps (why: helpers) and omit place when where is null', () => withDom(server, {}, async (d) => {
  const door = makeDoor({
    task: baseTask({
      why: 'helpers',
      steps: null,
      helps: [
        { who: 'helper', count: 2, where: 'home', since: NOW - 20_000 },
        { who: 'helper', count: 1, where: null, since: NOW - 15_000 },
        { who: 'bigger_model', count: 1, where: 'cloud', since: NOW - 10_000 },
      ],
      told: [],
    }),
  });
  const tab = await mountTask(d, door);
  assert.equal(d.q('[data-task-steps-section]'), null);
  const rows = d.qa('[data-task-helps] > p');
  assert.equal(rows.length, 3);
  assert.match(rows[0].textContent, /2 helpers.*At home/);
  assert.equal(rows[1].querySelector('span'), null, 'where: null shows no place');
  assert.match(rows[1].textContent, /1 helper/);
  assert.match(rows[2].textContent, /Bigger model.*In the cloud/);
  tab.close();
}));

test('can.tell sends act:tell with write id, enforces 4 KB limit, handles moved_on, renders told states, and restores not_read words once', () => withDom(server, {}, async (d) => {
  const door = makeDoor({
    task: baseTask({ can: { reply: false, stop: true, retry: false, done: false, tell: true }, steps: null, helps: null, told: [] }),
    onPost: (body, state) => {
      if (body.text === 'moved') return refuse('moved_on', 409);
      state.task = { ...state.task, told: [...(state.task.told ?? []), { write: body.write, text: body.text, state: 'waits' }] };
      return ok({ task: state.task });
    },
  });
  const tab = await mountTask(d, door);
  assert.ok(d.q('[data-task-tell-hint]'));
  const box = d.q('textarea');
  // > 4 KB is refused client-side without sending.
  await d.setValue(box, 'a'.repeat(4097));
  assert.equal(d.q('[data-task-send]').disabled, true);
  assert.equal(door.posts.length, 0);
  // moved_on keeps words in the box.
  await d.setValue(box, 'moved');
  await d.click(d.q('[data-task-send]'));
  await settle(d, 40);
  assert.equal(d.q('[data-task-why]')?.dataset.taskWhy, 'moved_on');
  assert.equal(box.value, 'moved');
  // Normal send puts it into told as `waits`.
  await d.setValue(box, 'Focus on tomatoes first');
  await d.click(d.q('[data-task-send]'));
  await settle(d, 40);
  const tellPost = door.posts.at(-1);
  assert.equal(tellPost.act, 'tell');
  assert.equal(tellPost.task, ID);
  assert.equal(tellPost.text, 'Focus on tomatoes first');
  assert.ok(tellPost.write);
  assert.equal(d.q('[data-told-state]')?.dataset.toldState, 'waits');
  assert.match(d.q('[data-told-state]')?.textContent ?? '', /after this step/);
  // Browser storage keeps zero words of what he wrote.
  const stored = JSON.stringify({ ...d.w.sessionStorage, ...d.w.localStorage });
  assert.doesNotMatch(stored, /Focus on tomatoes/);
  // Transition through read / next / not_read; not_read puts words back into the box ONCE across polls.
  door.state.task = baseTask({
    can: { reply: false, stop: true, retry: false, done: false, tell: true },
    steps: null,
    helps: null,
    told: [
      { write: 't1', text: 'One', state: 'read' },
      { write: 't2', text: 'Two', state: 'next' },
      { write: 't3', text: 'Three back', state: 'not_read' },
    ],
  });
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.match(d.q('[data-told-write="t1"]').textContent, /has read this/);
  assert.match(d.q('[data-told-write="t2"]').textContent, /next message/);
  assert.match(d.q('[data-told-write="t3"]').textContent, /back in the box/);
  assert.equal(d.q('textarea').value, 'Three back');
  // Poll again: words are NOT duplicated in the box.
  door.state.number += 1;
  await d.act(async () => { await tab.open(); await tick(40); });
  assert.equal(d.q('textarea').value, 'Three back');
  // Lock clears steps, helps and told immediately.
  door.state.unlocked = false;
  await d.act(async () => { await tab.open(); await tick(20); });
  assert.deepEqual(tab.tasks.snapshot().tasks, {});
  tab.close();
}));
