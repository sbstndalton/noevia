'use strict';
// One list decides what the bar, the menu and the header hold (src/v2/shell/nav-list.ts), for today's look and for the one navigation behind its switch.
// The file is loaded by itself: no page, no server.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { navigation } = require(path.join(__dirname, '../../src/v2/shell/nav-list.ts'));

const WHO = { novie: false, novieKnown: true, agents: false, agentsKnown: true, agentsFailed: false, code: false, diary: true, screen: false, tasks: false, count: null, last: 'agents' };
const AT = { wide: false, page: 'chat', sub: [], app: null, routed: 'classic', intent: null, locked: false, closed: false };
const HER = { novie: true, agents: true, last: 'novie' };
/** The four kinds of person. */
const FOUR = { nobody: {}, code: { code: true }, novie: { ...HER, screen: true, tasks: true, count: 2 }, both: { ...HER, screen: true, tasks: true, count: 2, code: true } };
const ROUTED = { chat: 'classic', projects: 'classic', agents: 'agent', code: 'code', diary: 'diary' };
const see = (look, who, at = {}) => navigation(look, { ...WHO, ...who }, { ...AT, routed: at.app ? 'agent' : ROUTED[at.page ?? 'chat'] ?? null, ...at });
const ids = (list) => list && list.map((p) => (p.kept ? `(${p.id})` : p.id));
const lit = (nav) => [...(nav.bar ?? []), ...(nav.round ? [nav.round] : []), ...nav.menu.first, ...nav.menu.foot].filter((p) => p.lit).map((p) => p.id);

/** Every mix of what an account may have, and every place it can be at. */
function* everything() {
  const yes = [false, true];
  for (const novie of yes) for (const novieKnown of novie ? [true] : yes) for (const agents of novie ? [true] : yes) for (const agentsKnown of yes) for (const agentsFailed of yes)
    for (const code of yes) for (const diary of yes) for (const last of ['novie', 'agents', 'chat']) for (const more of yes) {
      const who = { ...WHO, novie, novieKnown, agents, agentsKnown, agentsFailed, code, diary, last, screen: more && novie, tasks: more && novie, count: more ? 3 : null };
      for (const wide of yes) for (const page of ['chat', 'projects', 'agents', 'code', 'diary', 'make', 'assistants', 'settings', 'engine', 'waiting', null]) for (const intent of [null, 'agent', 'classic', 'code', 'diary'])
        for (const locked of novie ? yes : [true]) yield [who, { ...AT, wide, page, app: page ? null : 'hermes', routed: page ? ROUTED[page] ?? null : 'agent', intent, locked, closed: locked && novie && page === 'agents' }];
    }
}

/** The rules as they stood in AppShell before this list, word for word. */
function asItWas(who, at) {
  const AGENT_MODE = 'agent', CLASSIC_MODE = 'classic', CODE_MODE = 'code', DIARY_MODE = 'diary';
  const TAB_ORDER = { novie: [DIARY_MODE, CLASSIC_MODE, AGENT_MODE, CODE_MODE], agents: [AGENT_MODE, CLASSIC_MODE, CODE_MODE, DIARY_MODE], chat: [DIARY_MODE, CLASSIC_MODE, CODE_MODE] };
  const RAIL = { agent: 'agents', classic: 'chat', code: 'code', diary: 'diary' };
  const novie = { on: who.novie, known: who.novieKnown }, canOpenAgent = who.agents, agentsProbed = who.agentsKnown, canOpenCode = who.code;
  const surface = at.page ?? 'chat', navSurface = at.page, routedMode = at.routed, modeIntent = at.intent, onSettings = at.page === 'settings', herClosed = at.closed;
  const visible = { agent: canOpenAgent, classic: true, code: who.code, diary: who.diary };
  const home = novie.on ? 'novie' : novie.known && agentsProbed && !who.agentsFailed ? (canOpenAgent ? 'agents' : 'chat') : null;
  const order = home ?? who.last;
  const keepsPlace = order === 'novie' && !novie.on;
  const routed = routedMode === CODE_MODE && !canOpenCode ? null : routedMode;
  const kept = (modeIntent === AGENT_MODE && !canOpenAgent) || (modeIntent === CODE_MODE && !canOpenCode) ? CLASSIC_MODE : modeIntent;
  const switchMode = routed ?? kept ?? CLASSIC_MODE;
  const switchModes = [...((canOpenAgent || surface === 'agents') && !keepsPlace ? [AGENT_MODE] : []), CLASSIC_MODE, ...(visible.code ? [CODE_MODE] : []), ...(visible.diary || switchMode === DIARY_MODE ? [DIARY_MODE] : [])];
  const railMode = RAIL[switchMode];
  const phoneRail = navSurface === 'make' && canOpenAgent && !novie.on ? 'agents' : navSurface === 'assistants' || navSurface === 'make' ? 'chat' : railMode;
  const tabs = TAB_ORDER[order].filter((m) => visible[m] || (keepsPlace && m === AGENT_MODE)).map((m) => (keepsPlace && m === AGENT_MODE ? '(agent)' : `${m}${!onSettings && phoneRail === RAIL[m] ? '*' : ''}`));
  const pending = !agentsProbed || keepsPlace;
  return {
    home, order,
    bar: at.wide ? null : [...tabs, `settings${onSettings ? '*' : ''}`],
    slim: at.wide ? [...(pending && !switchModes.includes(AGENT_MODE) ? ['(agent)'] : []), ...switchModes, 'make', 'settings'] : [],
    menu: at.wide ? navSurface !== 'make' && !herClosed : !onSettings && !herClosed,
    list: at.wide ? railMode : phoneRail,
    current: surface === 'settings' ? 'settings' : navSurface === 'make' ? 'make' : switchMode,
  };
}

test('today\'s look is what it was, for everybody, everywhere, known and not yet known', () => {
  let n = 0;
  for (const [who, at] of everything()) {
    const nav = navigation('today', who, at), was = asItWas(who, at), { home, order } = nav;
    const now = {
      home, order, bar: nav.bar && nav.bar.map((p) => (p.kept ? `(${p.id})` : `${p.id}${p.lit ? '*' : ''}`)), slim: ids(nav.menu.first), menu: nav.menu.on, list: nav.menu.list,
      current: at.page === 'settings' || at.page === 'make' ? at.page : nav.mode,
    };
    assert.deepEqual(now, was, JSON.stringify({ who, at }));
    assert.deepEqual([nav.round, nav.menu.foot, nav.header.end], [null, [], null], 'nothing of the new look');
    n += 1;
  }
  assert.ok(n > 50_000, `${n} cases`);
});

test('the one navigation on a phone: the four kinds of person', () => {
  const want = {
    nobody: { bar: ['classic', 'diary'], round: null, list: 'chat', foot: [] },
    code: { bar: ['classic', 'diary'], round: 'code', list: 'chat', foot: [] },
    novie: { bar: ['agent', 'tasks', 'screen'], round: null, list: 'hers', foot: ['diary', 'classic'] },
    both: { bar: ['agent', 'tasks', 'screen'], round: 'code', list: 'hers', foot: ['diary', 'classic', 'code'] },
  };
  for (const [kind, who] of Object.entries(FOUR)) {
    const nav = see('one', who, { page: who.novie ? 'agents' : 'chat' });
    assert.deepEqual({ bar: ids(nav.bar), round: nav.round?.id ?? null, list: nav.menu.list, foot: ids(nav.menu.foot) }, want[kind], kind);
    assert.deepEqual([nav.menu.on, nav.header.menu, nav.header.end, nav.menu.first], [true, true, 'settings', []], kind);
    assert.deepEqual(lit(nav), [who.novie ? 'agent' : 'classic'], kind);
  }
});

test('the one navigation on a wide screen: no bar, its places are the first rows of the menu', () => {
  const want = { nobody: [['classic', 'diary'], []], code: [['classic', 'diary', 'code'], []], novie: [['agent', 'tasks', 'screen'], ['diary', 'classic']], both: [['agent', 'tasks', 'screen', 'code'], ['diary', 'classic']] };
  for (const [kind, who] of Object.entries(FOUR)) {
    const nav = see('one', who, { wide: true, page: who.novie ? 'agents' : 'chat' });
    assert.deepEqual([ids(nav.menu.first), ids(nav.menu.foot)], want[kind], kind);
    assert.deepEqual([nav.bar, nav.round, nav.header.menu, nav.header.end, nav.menu.on], [null, null, false, 'settings', true], kind);
  }
});

test('not known yet: her bar\'s place is kept empty and nothing is named, on both widths', () => {
  for (const wide of [false, true]) {
    const nav = see('one', { novieKnown: false, agentsKnown: false, last: 'novie', diary: true, code: true }, { wide });
    assert.deepEqual([nav.bar, nav.round, nav.menu.on, nav.menu.first, nav.menu.foot, nav.menu.list], [wide ? null : [], null, false, [], [], null]);
  }
});

test('the bar stays on the Diary, on Chat and on Settings, with nothing in it lit; Code has its own navigation and one way back to her', () => {
  for (const page of ['diary', 'chat', 'projects', 'settings', 'engine', 'waiting']) {
    const nav = see('one', FOUR.both, { page });
    assert.deepEqual([ids(nav.bar), nav.bar.filter((p) => p.lit), nav.round.id], [['agent', 'tasks', 'screen'], [], 'code'], page);
  }
  for (const sub of [[], ['new'], ['p1', 't1']]) {
    const phone = see('one', FOUR.both, { page: 'code', sub });
    assert.deepEqual([phone.bar, phone.round, phone.menu.list, phone.header.end, phone.header.back, ids(phone.menu.foot)], [null, null, 'code', 'back', 'agent', ['settings']], sub.join('/'));
    const wide = see('one', FOUR.both, { page: 'code', sub, wide: true });
    assert.deepEqual([ids(wide.menu.first), wide.menu.list, wide.menu.foot, wide.header.end], [['agent'], 'code', [], 'settings'], sub.join('/'));
  }
  assert.equal(see('one', FOUR.code, { page: 'code' }).header.back, 'classic', 'without her the way back leads to Chat');
  assert.deepEqual(ids(see('one', FOUR.novie, { page: 'code' }).bar), ['agent', 'tasks', 'screen'], 'an address of Code without Code is only a page that says so');
});

test('tasks: the place, the number, and no bar on a task\'s page; the older agents\' tasks are not hers', () => {
  const list = see('one', FOUR.both, { page: 'agents', sub: ['our-tasks'] });
  assert.deepEqual([lit(list), list.bar.find((p) => p.id === 'tasks').count], [['tasks'], 2]);
  const one = see('one', FOUR.both, { page: 'agents', sub: ['our-tasks', 't1'] });
  assert.deepEqual([one.bar, one.round], [null, null]);
  assert.deepEqual(lit(see('one', FOUR.both, { page: 'agents', sub: ['tasks'] })), []);
  assert.deepEqual(ids(see('one', { ...FOUR.both, tasks: false }, { page: 'agents' }).bar), ['agent', 'screen'], 'no tasks at her door, no place');
  assert.deepEqual(lit(see('one', FOUR.both, { page: null, app: 'novie-computer' })), ['screen']);
});

test('no number that nobody knows, and none at all while she is locked; the menu opens then too, without a list', () => {
  for (const count of [null, 0]) for (const place of see('one', { ...FOUR.both, count }, { page: 'agents' }).bar) assert.equal('count' in place, false, String(count));
  for (const page of ['agents', 'diary', 'settings']) for (const wide of [false, true]) {
    const nav = see('one', FOUR.both, { page, wide, locked: true, closed: page === 'agents' });
    for (const place of [...(nav.bar ?? []), ...nav.menu.first]) assert.equal('count' in place, false, page);
    assert.deepEqual([nav.menu.on, nav.menu.list], [true, null], page);
    assert.ok(ids(nav.menu.foot).includes('diary'), `${page}: the Diary is within reach`);
  }
});

test('one place alone is no choice: no bar, and the menu has it', () => {
  const alone = see('one', { ...HER, diary: true }, { page: 'diary' });
  assert.deepEqual([alone.bar, ids(alone.menu.foot)], [null, ['agent', 'diary', 'classic']]);
  assert.deepEqual([see('one', { diary: false }).bar, ids(see('one', { diary: false }).menu.foot)], [null, ['classic']]);
});

test('everybody, everywhere: nothing they have is without a way there, nothing they haven\'t is offered, at most one place is lit', () => {
  for (const [who, at] of everything()) {
    if (!who.novieKnown) continue;
    const nav = navigation('one', who, at), say = JSON.stringify({ who, at });
    const shown = [...(nav.bar ?? []), ...(nav.round ? [nav.round] : []), ...nav.menu.first, ...nav.menu.foot].map((p) => p.id);
    const has = { agent: who.agents, classic: true, code: who.code, diary: who.diary, tasks: who.tasks, screen: who.screen };
    for (const [id, had] of Object.entries(has)) if (!had) assert.ok(!shown.includes(id), `${id} is offered: ${say}`);
    // In Code there is one way out, and from there everything.
    if (at.page === 'code' && who.code) { assert.ok(shown.includes(nav.header.back) || nav.header.end === 'back', say); continue; }
    for (const [id, had] of Object.entries(has)) if (had) assert.ok(shown.includes(id), `${id} has no way there: ${say}`);
    assert.ok(nav.header.end === 'settings' || at.page === 'settings', say);
    const on = [...new Set(lit(nav))];
    assert.ok(on.length <= 1, `${on}: ${say}`);
  }
});
