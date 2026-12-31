// One list decides: who somebody is and where they are goes in, what the bar, the menu and the header hold comes out, for a phone and a wide screen. Both looks use it:
// `today`, and `one`, the one navigation behind its switch (nav-look.ts). Pure, without imports that run, so its tests load this file by itself. Nothing is drawn or asked here.
import type { Home } from './novie-home';
import type { ModeIntent } from './mode-intent';
import type { RailMode } from './rail-mode';
import type { Surface } from './routes';

/** `next`: the next front end's (../front.ts): the one navigation with another bar and her menu. */
export type NavLook = 'today' | 'one' | 'next';
/** `novie`: the way into her own bar, `back`: out of it, `made`: what she made. Only in the next front end. */
export type PlaceId = ModeIntent | 'tasks' | 'screen' | 'make' | 'settings' | 'novie' | 'back' | 'made';

/** What this account has. Only what the server said; until then `novieKnown` and `agentsKnown` are false. */
export interface NavWho {
  novie: boolean;
  novieKnown: boolean;
  /** Something is at #/agents for them: Novie, or the older agents. */
  agents: boolean;
  agentsKnown: boolean;
  agentsFailed: boolean;
  code: boolean;
  diary: boolean;
  /** Novie's computer. */
  screen: boolean;
  /** Her door has tasks, and how many wait for an answer. Null: nobody knows, so nothing is said, not even 0. */
  tasks: boolean;
  count: number | null;
  /** Code tasks waiting for approval. Null: not known or not read yet. */
  codeCount?: number | null;
  /** Code tasks could not be read right now. */
  codeUnknown?: boolean;
  /** Whose app it was the last time. Only for where things stand while the server is asked. */
  last: Home;
}

export interface NavAt {
  wide: boolean;
  /** The page, or null while an app is open inside the shell. */
  page: Surface | null;
  /** The address behind the page (`#/agents/our-tasks/t1`: `our-tasks`, `t1`). */
  sub: readonly string[];
  app: string | null;
  /** The mode the page belongs to, and the one he was in before a page that belongs to none. */
  routed: ModeIntent | null;
  intent: ModeIntent | null;
  /** Novie isn't unlocked here, or nobody knows. */
  locked: boolean;
  /** The page is her talk, and it isn't open yet. */
  closed: boolean;
}

export interface NavPlace {
  id: PlaceId;
  lit: boolean;
  /** Her place while the server is asked: there, and empty. */
  kept?: true;
  count?: number;
  unknown?: true;
}

export interface Nav {
  /** Whose app it is, once that is known; `order` also while it isn't. */
  home: Home | null;
  order: Home;
  mode: ModeIntent;
  /** The phone's bar. Null: none on this page. Empty: its place is kept until the server has answered. */
  bar: NavPlace[] | null;
  /** The next front end has two bars: his everyday one, and Novie's own. Which of them follows from the address alone. */
  hers?: boolean;
  /** The button beside the bar. */
  round: NavPlace | null;
  menu: {
    /** Whether this page has the menu at all. */
    on: boolean;
    /** The wide screen's places: today's slim menu, or the first rows of the one that is always open. */
    first: NavPlace[];
    /** The next front end's second group at the side of a wide screen: Novie's own places. */
    second?: NavPlace[];
    /** Which list it shows. `hers`: her channels and what is hers. Null: none, because she is locked. */
    list: RailMode | 'hers' | null;
    /** The Diary's own pages, under its row. */
    diaryOpen: boolean;
    /** The plain rows at its foot. */
    foot: NavPlace[];
  };
  header: {
    /** The phone's menu button. */
    menu: boolean;
    /** What stands at the header's end on every page: Settings, or in Code the way back. */
    end: 'settings' | 'back' | null;
    /** Where that way back leads. */
    back: 'agent' | 'classic';
  };
}

/** The phone's order today. */
const ORDER: Record<Home, readonly ModeIntent[]> = {
  novie: ['diary', 'classic', 'agent', 'code'],
  agents: ['agent', 'classic', 'code', 'diary'],
  chat: ['diary', 'classic', 'code'],
};
/** The pages in Chat's menu. */
const CHATS: readonly (Surface | null)[] = ['chat', 'projects', 'assistants', 'make'];
/** Her tasks, and one of them (`#/agents/our-tasks/<id>`; `#/agents/tasks` is the older agents' list). */
export const TASKS_SUB = 'our-tasks';

export const homeOf = (who: NavWho): Home | null => (who.novie ? 'novie' : who.novieKnown && who.agentsKnown && !who.agentsFailed ? (who.agents ? 'agents' : 'chat') : null);

/** A page that belongs to no mode keeps the one he was in; a mode this account hasn't got is never the current one. */
export function modeOf(who: NavWho, at: Pick<NavAt, 'routed' | 'intent'>): ModeIntent {
  const routed = at.routed === 'code' && !who.code ? null : at.routed;
  const kept = (at.intent === 'agent' && !who.agents) || (at.intent === 'code' && !who.code) ? 'classic' : at.intent;
  return routed ?? kept ?? 'classic';
}

export function navigation(look: NavLook, who: NavWho, at: NavAt): Nav {
  const home = homeOf(who);
  const base = { home, order: home ?? who.last, mode: modeOf(who, at) };
  return look === 'next' ? next(who, at, base) : look === 'one' ? one(who, at, base) : today(who, at, base);
}

type Base = Pick<Nav, 'home' | 'order' | 'mode'>;

function today(who: NavWho, at: NavAt, base: Base): Nav {
  const { order, mode } = base;
  const has: Record<ModeIntent, boolean> = { agent: who.agents, classic: true, code: who.code, diary: who.diary };
  // Her place is kept, empty, until the server has said that she is there.
  const keeps = order === 'novie' && !who.novie;
  const settings = at.page === 'settings';
  // Make and Assistants belong to no mode, but on a phone each sits in one tab's menu: that tab is where you are.
  const tab: ModeIntent = at.page === 'make' && who.agents && !who.novie ? 'agent' : at.page === 'assistants' || at.page === 'make' ? 'classic' : mode;
  const tabs = ORDER[order].filter((id) => has[id] || (keeps && id === 'agent'))
    .map((id): NavPlace => (keeps && id === 'agent' ? { id, lit: false, kept: true } : { id, lit: !settings && tab === id }));
  const here: PlaceId = settings ? 'settings' : at.page === 'make' ? 'make' : mode;
  const first: PlaceId[] = [
    ...((who.agents || at.page === 'agents') && !keeps ? ['agent' as const] : []),
    'classic',
    ...(who.code ? ['code' as const] : []),
    ...(who.diary || mode === 'diary' ? ['diary' as const] : []),
    'make', 'settings',
  ];
  const rows = first.map((id): NavPlace => ({ id, lit: here === id }));
  // Until the server says whether Agents is on for this person its place is kept, so the others do not move.
  if ((!who.agentsKnown || keeps) && !first.includes('agent')) rows.unshift({ id: 'agent', lit: false, kept: true });
  const list: RailMode = LIST[at.wide ? mode : tab];
  const on = at.wide ? at.page !== 'make' && !at.closed : !settings && !at.closed;
  return {
    ...base,
    bar: at.wide ? null : [...tabs, { id: 'settings', lit: settings }],
    round: null,
    menu: { on, first: at.wide ? rows : [], list, diaryOpen: list === 'diary', foot: [] },
    header: { menu: !at.wide && on, end: null, back: 'classic' },
  };
}
const LIST: Record<ModeIntent, RailMode> = { agent: 'agents', classic: 'chat', code: 'code', diary: 'diary' };

function one(who: NavWho, at: NavAt, base: Base): Nav {
  const hers = who.novie;
  const back = hers ? 'agent' : 'classic';
  // Whose bar it is isn't known: nothing stands in it, and its place is kept.
  if (!who.novieKnown) return { ...base, bar: at.wide ? null : [], round: null, menu: { on: false, first: [], list: null, diaryOpen: false, foot: [] }, header: { menu: false, end: at.page === 'settings' ? null : 'settings', back } };
  const inCode = at.page === 'code' && who.code;
  const ofTasks = at.page === 'agents' && at.sub[0] === TASKS_SUB;
  const lit: Partial<Record<PlaceId, boolean>> = {
    agent: at.page === 'agents' && !ofTasks && (hers ? !at.sub[0] : true), tasks: ofTasks, screen: at.app === 'novie-computer', classic: CHATS.includes(at.page),
    code: inCode, diary: at.page === 'diary', make: at.page === 'make', settings: at.page === 'settings',
  };
  const place = (id: PlaceId): NavPlace => ({
    id,
    lit: !!lit[id],
    ...(id === 'tasks' && !at.locked && who.count ? { count: who.count }
      : id === 'code' && who.codeCount ? { count: who.codeCount }
      : id === 'code' && who.codeUnknown ? { unknown: true as const } : {}),
  });
  const bar: PlaceId[] = hers ? ['agent', ...(who.tasks ? ['tasks' as const] : []), ...(who.screen ? ['screen' as const] : [])] : ['classic', ...(who.diary ? ['diary' as const] : [])];
  // One place alone is no choice: then there is no bar, and the menu has the place.
  const enough = bar.length + (who.code ? 1 : 0) > 1;
  const barHere = !at.wide && enough && !inCode && !(ofTasks && at.sub[1]);
  const first: PlaceId[] = !at.wide ? [] : inCode ? [back] : [...bar, ...(who.code ? ['code' as const] : [])];
  // Everything else this account has. None of today's pages is without a way there.
  const rest: PlaceId[] = inCode ? (at.wide ? [] : ['settings'])
    : hers ? [...(enough || at.wide ? [] : ['agent' as const]), ...(who.diary ? ['diary' as const] : []), 'classic', ...(who.code && !at.wide ? ['code' as const] : [])]
      : [...(enough || at.wide ? [] : ['classic' as const]), ...(who.agents ? ['agent' as const] : [])];
  const list: Nav['menu']['list'] = inCode ? 'code' : CHATS.includes(at.page) ? 'chat' : hers ? (at.locked ? null : 'hers') : at.page === 'agents' && who.agents ? 'agents' : at.page === 'diary' ? 'diary' : 'chat';
  return {
    ...base,
    bar: barHere ? bar.map(place) : null,
    round: barHere && who.code ? place('code') : null,
    menu: { on: true, first: first.map(place), list, diaryOpen: at.page === 'diary', foot: rest.map(place) },
    header: { menu: !at.wide, end: inCode && !at.wide ? 'back' : at.page === 'settings' ? null : 'settings', back },
  };
}

/** Whether an address is one of Novie's own places: the talk with her, a channel, her tasks, what she made, her screen and her place. `parts`: what stands after `#/agents`. */
export const isHers = (page: Surface | null, parts: readonly string[], app: string | null): boolean =>
  app === 'novie-computer' || app === 'novies-place' || (page === 'agents' && (!parts[0] || parts[0] === TASKS_SUB || parts[0] === 'channels' || (parts[0] === 'more' && parts[1] === 'made')));

/** The next front end (the owner, 30 Dec): two bars of five equal places. Every day the Diary, the chat with a model, Novie, Tasks and Code; at one of her places Novie's own: the way back, what she
 *  made, the talk with her, her tasks and her screen. So the talk stands where her sign was, and Tasks stays under the finger. Her sign and the everyday Tasks only lead to her: they are never lit.
 *  Everything else is in the menu behind the logo (next/HerMenu.tsx). A wide screen has both as two groups at its side. The header's end holds nothing. */
function next(who: NavWho, at: NavAt, base: Base): Nav {
  const from = one(who, at, base);
  const header: Nav['header'] = { menu: !at.wide, end: null, back: from.header.back };
  const menu: Nav['menu'] = { on: true, first: [], list: who.novie && at.locked ? null : 'hers', diaryOpen: false, foot: [] };
  // Whose app it is isn't known: the bar's place is kept, and the menu still has the way to Settings.
  if (!who.novieKnown) return { ...from, bar: at.wide ? null : [], round: null, menu, header };
  const lit: Partial<Record<PlaceId, boolean>> = {
    diary: at.page === 'diary', classic: at.page === 'chat', code: who.code && (at.page === 'code' || (at.page === 'agents' && at.sub[0] === 'more' && at.sub[1] === 'code')),
    agent: at.page === 'agents' && (!at.sub[0] || at.sub[0] === 'channels'), tasks: at.page === 'agents' && at.sub[0] === TASKS_SUB, made: at.page === 'agents' && at.sub[0] === 'more' && at.sub[1] === 'made', screen: at.app === 'novie-computer',
  };
  const place = (id: PlaceId): NavPlace => ({
    id,
    lit: !!lit[id],
    ...(id === 'tasks' && !at.locked && who.count ? { count: who.count }
      : id === 'code' && who.codeCount ? { count: who.codeCount }
      : id === 'code' && who.codeUnknown ? { unknown: true as const } : {}),
  });
  const day = (leads: boolean): NavPlace[] => [...(who.diary ? ['diary' as const] : []), 'classic' as const, ...(leads && who.novie ? ['novie' as const, 'tasks' as const] : []), ...(who.code ? ['code' as const] : [])].map(place);
  const own: NavPlace[] = who.novie ? (['made', 'agent', 'tasks', 'screen'] as const).map(place) : [];
  const hers = who.novie && isHers(at.page, at.sub, at.app);
  return { ...from, hers, bar: at.wide ? null : hers ? [place('back'), ...own] : day(true), round: null, menu: { ...menu, ...(at.wide ? { first: day(false), second: own } : {}) }, header };
}
