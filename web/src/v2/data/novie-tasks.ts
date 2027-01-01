// His tasks for Novie (server: rs/bins/noevia-server/src/novie_tab/tasks.rs, docs/novie-tab.md "Her tasks"). The server keeps them and says how each stands; this object holds its last
// word, and forgets it on a lock. Of its own it has two things, both his: words he hasn't sent, and a write that is under way, with the id it was made with, so that a broken line can't
// make it count twice. Both live in this page's memory. The browser keeps no word of a task: only the id, the kind and the time of a write under way, so that after a reload the server
// can be asked whether it arrived.
import { useSyncExternalStore } from 'react';
import { keepTasks, keptTasks, leftTasks, trimTasks, type KeptTask } from '../../shared/novie-hints';
import { madeOf, type Made } from './novie-made';
import { isScreenCardShown } from './novie-screen-card';
import { clearAgentOutline, clearAllAgentOutlines, pushOutlineFromRow } from '../lib/dots/agent-outline';
import { isDiaryLocation } from '../next/chat/task-offer';
import { parseTalkFiles, parseTaskFilesCap, type TalkFile, type TaskFilesCap } from '../next/tasks/files-contract';

/** `waiting`: she has it and hasn't begun. `put_off`: she put it off with her own reason (in memory only). `checking`: nobody saw how it went on, and her door is being asked. `unclear`: it was asked, and nobody can say. `unknown`: a word of a later server. Then nothing is said of how it
 *  stands, and no button is offered. */
export type TaskState = 'needs_you' | 'waiting' | 'working' | 'checking' | 'ready' | 'put_off' | 'failed' | 'stopped' | 'unclear' | 'done' | 'unknown';
export interface TaskRow {
  task: string; /** His own first words. */ title: string; state: TaskState; why: string | null; /** Which message of his it stands at: her question belongs to it. */ round: number;
  question: string | null; choices: string[]; /** Her reason when she put the task off (memory only on the server). */ putOff: string | null; /** The beginning of what she said. Null: it stands in the talk of the task only. */ result: string | null; cut: boolean;
  /** Her words are written down here, too. `false` once the Diary may have been touched. */ kept: boolean;
  /** Stop is taken, and she hasn't ended yet. */ stopping: boolean; /** When this state began, and the last change, on the server's clock. */ since: number; updated: number; /** When he last allowed a command in it, since his last message. Null: he hasn't, or an older server. */ allowed: number | null;
  /** What his Stop did to the helpers she had sent, once her door has said it: `left` null means that nobody can say whether one still works, never that none does. Null as a whole: nothing is known of helpers. */ helpers: { /** Null: nobody can say. */ ended: number | null; left: number | null } | null;
  /** The kind of step she is at right now, for its picture. Null: at none, or nobody knows. */ step: TaskStep | null;
  /** Fixed server code when `can.retry` is false on a non-ready finished task (`files_gone` | `not_kept`). */
  retryWhy?: 'files_gone' | 'not_kept';
  /** True when `can.retry` is false because her door no longer has the files from that message. */
  retryFilesGone?: boolean;
  can: { reply: boolean; stop: boolean; retry: boolean; done: boolean; tell?: boolean; not_quite?: boolean; reopen?: boolean };
}
export type StepState = 'started' | 'done' | 'failed';
export interface TaskStepEntry { kind: TaskStep; state: StepState; since: number; ended: number | null }
export interface TaskSteps { more: boolean; list: TaskStepEntry[] }
export type HelpWho = 'helper' | 'bigger_model';
export type HelpWhere = 'home' | 'cloud' | null;
export interface TaskHelp { who: HelpWho; count: number; where: HelpWhere; since: number }
export type ToldState = 'waits' | 'read' | 'next' | 'not_read';
export interface TaskTold { write: string; text: string; state: ToldState }
/** One message of the task's own talk. `along`: what was sent before and after his words, letter for letter. `files`: names alone or objects from her door. */
export interface TaskLine { id: string; who: 'him' | 'novie'; at: string; text: string; cut: boolean; along: [string, string] | null; made: Made[]; files?: TalkFile[] }
/** `talk` is null when it couldn't be read just now. `screenShown` is true only when the server forwarded {"screen":{"shown":true}} for this task. `steps`/`helps` are `undefined` on an older server, `null` when nothing new is known (incl. private time). */
export interface Task extends TaskRow { talk: TaskLine[] | null; older: string | null; screenShown?: boolean; steps?: TaskSteps | null; helps?: TaskHelp[] | null; told?: TaskTold[] }

export type TaskGroup = 'needs_you' | 'ready' | 'working' | 'waiting' | 'put_off' | 'failed' | 'unknown' | 'done';
const GROUPS: TaskGroup[] = ['needs_you', 'ready', 'working', 'waiting', 'put_off', 'failed', 'unknown', 'done'];
/** Folded until he opens it. */
export const FOLDED: ReadonlySet<TaskGroup> = new Set<TaskGroup>(['done']);
const IN: Record<TaskState, TaskGroup> = { needs_you: 'needs_you', ready: 'ready', waiting: 'waiting', put_off: 'put_off', working: 'working', checking: 'working', failed: 'failed', stopped: 'failed', unclear: 'failed', done: 'done', unknown: 'unknown' };
/** Also a word that isn't in the list has its place: a task is never left out. */
export const groupOf = (state: TaskState): TaskGroup => (Object.hasOwn(IN, state) ? IN[state] : 'unknown');
/** The groups that have something in them. Inside a group the order is the server's. */
export function groupTasks(rows: readonly TaskRow[]): { group: TaskGroup; rows: TaskRow[] }[] {
  return GROUPS.map((group) => ({ group, rows: rows.filter((r) => groupOf(r.state) === group) })).filter((g) => g.rows.length > 0);
}
/** At most so many choices become buttons (`BUTTONS` in tasks.rs). With one more none does: then her words stand there as she wrote them, never the first three as if they were all. */
export const BUTTONS = 3;
export const asText = (r: TaskRow): boolean => r.choices.length > BUTTONS;
/** She waits for his answer to a question of hers. A command she wants to run is something else, with a card of its own. */
export const asksNow = (r: TaskRow): boolean => r.state === 'needs_you' && r.why !== 'approval';
export const asksToRun = (r: TaskRow): boolean => r.state === 'needs_you' && r.why === 'approval';
/** Looks through everything a row says. */
export function findTasks(rows: readonly TaskRow[], words: string, locale?: string): TaskRow[] {
  const low = (s: string) => s.normalize('NFC').toLocaleLowerCase(locale), all = low(words).split(/\s+/).filter(Boolean);
  return all.length ? rows.filter((r) => { const text = low([r.title, r.question, r.putOff, r.result].filter(Boolean).join('\n')); return all.every((w) => text.includes(w)); }) : [...rows];
}
const ID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;

/** Why something didn't work. `lost`: nobody knows whether it arrived. */
export type TaskWhy = 'lost' | 'stop' | 'moved_on' | 'gone' | 'too_large' | 'one_at_a_time' | 'line_full' | 'not_kept' | 'bad_type' | 'pdf_not_yet' | 'file_broken' | 'file_missing' | 'wrong' | 'locked';
export type TaskAct = 'add' | 'reply' | 'answer' | 'retry' | 'done' | 'stop' | 'tell' | 'move' | 'take_back' | 'start';
/** Why the first item in the waiting line does not start yet. `asleep` and `her_time` both map to `later`, so the page never distinguishes them. */
export type LineWhy = 'busy' | 'later' | 'away' | 'failed' | 'unknown';
export type LineKind = 'add' | 'reply' | 'answer' | 'retry' | 'not_quite' | 'reopen';
export interface LineRow { task: string; title: string; kind: LineKind; since: number; fits: boolean; filesGone?: boolean; rowWhy?: string }
export interface TaskLineQueue { max: number; why: LineWhy | null; rows: LineRow[] }
/** One write that is under way. It keeps its id until the door has said what became of it. */
export interface TaskTry { write: string; act: TaskAct; task: string | null; body: Record<string, unknown>; /** When he pressed. */ at: number; /** `lost`: it was tried for a while, and nobody knows. */ how: 'going' | 'lost'; /** When that was the last time: nobody could say whether it had arrived. From then on a refusal that comes before her door looks at the id says nothing about it. */ unsure?: number }
/** A write of the page before this one: its words are gone with that page. `asking`: nobody here knows yet whether it arrived; `unknown`: it was asked, and nobody can say just now. */
export interface Left { write: string; act: TaskAct; /** When he pressed. */ at: number; how: 'asking' | 'unknown' | 'arrived' | 'not' }
/** What is his alone: words he hasn't sent, what is under way, and what a reload has left open. */
export type Mine = Pick<TasksState, 'drafts' | 'tries' | 'left'>;
export interface TasksState {
  /** Her door has tasks at all. */
  on: boolean;
  /** Her door has said that it has none to keep. Neither of the two: it hasn't said yet. */
  none: boolean;
  list: { rows: TaskRow[]; /** THE count, for the menu and the head: how many wait for his answer. */ needs: number; number: number; /** When it was so, on the server's clock. */ at: number } | null;
  /** The waiting line from `GET /tasks`, or null on an older server that doesn't send it. */
  line: TaskLineQueue | null;
  /** Task file upload capability from `GET /tasks` (`files`), or null when the server doesn't advertise it. */
  filesCap: TaskFilesCap | null;
  /** Result versions capability from `GET /tasks` (`versions: true`). */
  versionsOn: boolean;
  /** Last raw `GET /tasks` payload (in memory only, for `TaskVersionsStore`). */
  rawList: unknown;
  /** Last raw `GET /task` payload per task id (in memory only, for `TaskVersionsStore`). */
  rawTasks: Record<string, unknown>;
  /** The last look got no answer: what is here is the last that was known. */
  lost: boolean; /** She can be reached, and only her tasks can't be loaded: her store, or an answer that broke off. */ unloaded: boolean;
  tasks: Record<string, { it: Task | null; how: 'loading' | 'here' | 'gone' | 'lost'; loadingOlder: boolean }>;
  tries: TaskTry[]; /** What the page before had under way. */ left: Left[];
  /** His unsent words: `''` for a new task, else by the task. */
  drafts: Record<string, string>;
  /** What became of the last thing he did, by the same names. */
  why: Record<string, TaskWhy>;
}
export interface TasksDeps {
  /** Throws something with a `code`. */
  ask: <T>(method: 'GET' | 'POST', path: string, body?: unknown) => Promise<T>;
  /** Asks how she is; what it says of tasks comes back through `told`. */
  look: () => Promise<void>;
  /** This tab's name. */ tab: () => string;
  /** Whether he tries tasks at all on this device. Without it nothing of them is fetched. */ tries: () => boolean;
  uuid: () => string; now: () => number; clock: () => number;
  /** Stop at a task: pressed, refused, or nobody knows what became of it. */
  stops?: (task: string, how: 'pressed' | 'refused' | 'unknown') => void;
  /** Tells the shell what the bar and the menu may know: whether her door has tasks, and the one count. Null: this account is gone from here. */
  shell?: (said: { on: boolean; count: number | null } | null) => void;
  later: (fn: () => void, ms: number) => () => void; visible: () => boolean; locked: () => void;
}

const LOOK_MS = 4000;
/** So long a request may take. After it nobody knows, and the same one goes out again. */
const ANSWER_MS = 45_000, STOP_MS = 20_000;
/** A request of the page before may still be on its way for as long as our server waits for her door (35 s, a Stop twice that). Before that is over "not there" is no answer. */
const LEFT_MS = 75_000;
const ACTS = new Set<unknown>(['add', 'reply', 'answer', 'retry', 'done', 'stop', 'tell', 'move', 'take_back', 'start'] satisfies TaskAct[]);
/** After these nobody knows whether it arrived: the same write goes out again. */
const UNKNOWN = new Set(['lost', 'away', 'door_failed', 'update']);
const WAITS = [1500, 4000, 10_000, 30_000];
/** A press of long ago would stop or start something he has forgotten about. His own words wait longer. */
const PRESS_MS = 60_000, WORDS_MS = 600_000;
const START: TasksState = { on: false, none: false, list: null, line: null, filesCap: null, versionsOn: false, rawList: null, rawTasks: {}, lost: false, unloaded: false, tasks: {}, tries: [], left: [], drafts: {}, why: {} };
/** She is only busy: the server and her door say when to come again, and nothing has been looked at. Without that it is the limit of 50. */
const busyNow = (e: unknown): boolean => { const { code, retryAfter } = (e ?? {}) as { code?: unknown; retryAfter?: unknown }; return code === 'busy' || (code === 'too_many' && typeof retryAfter === 'number'); };
const codeOf = (e: unknown): string => { const code = (e as { code?: unknown } | null)?.code; return typeof code === 'string' ? code : 'lost'; };
const WHY: Record<string, TaskWhy> = { moved_on: 'moved_on', not_found: 'gone', too_large: 'too_large', locked: 'locked', one_at_a_time: 'one_at_a_time', line_full: 'line_full', not_kept: 'not_kept', bad_type: 'bad_type', pdf_not_yet: 'pdf_not_yet', file_broken: 'file_broken' };
const without = <T>(all: Record<string, T>, name: string): Record<string, T> => { const { [name]: _, ...rest } = all; return rest; };

/** What a page break of a pasted document and its like would do: her door refuses such words, and he couldn't see why. Line breaks and everything that can be seen stay. */
export const sendable = (text: string): string => text.replace(/\r\n?|[\f\v\u0085]/g, '\n').replace(/[^\P{Cc}\n\t]|\p{Cs}/gu, '');

const word = (v: unknown): string | null => (typeof v === 'string' && v.trim() ? v : null);
const STEPS = ['planning', 'memory', 'reading', 'looking', 'listening', 'searching', 'browsing', 'writing', 'drawing', 'terminal', 'screen', 'helping', 'asking', 'thinking', 'shortening'] as const;
/** Kinds of steps this page has a word for. Any other is none. */
export type TaskStep = (typeof STEPS)[number];
const whole = (v: unknown): number | null => (typeof v === 'number' && Number.isInteger(v) && v >= 0 ? v : null);
function helpersOf(raw: unknown): TaskRow['helpers'] {
  const h = raw as Record<string, unknown> | null;
  return h && typeof h === 'object' && 'left' in h ? { ended: whole(h.ended), left: whole(h.left) } : null;
}
const STEP_STATES = new Set<unknown>(['started', 'done', 'failed'] satisfies StepState[]);
const HELP_WHO = new Set<unknown>(['helper', 'bigger_model'] satisfies HelpWho[]);
const TOLD_STATES = new Set<unknown>(['waits', 'read', 'next', 'not_read'] satisfies ToldState[]);
const timeOf = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : null);
/** Steps without words: only known kind, state and times are read; any title, detail or unknown kind is dropped silently. `null` keeps the prior list with no reason. */
export function stepsOf(raw: unknown): TaskSteps | null | undefined {
  if (raw === null) return null;
  const s = raw as Record<string, unknown> | undefined;
  if (!s || typeof s !== 'object' || !Array.isArray(s.list)) return undefined;
  const list: TaskStepEntry[] = [];
  for (const item of s.list) {
    const e = item as Record<string, unknown> | null;
    if (!e || typeof e !== 'object') continue;
    const since = timeOf(e.since);
    if (!STEPS.includes(e.kind as TaskStep) || !STEP_STATES.has(e.state) || since === null) continue;
    const ended = e.ended === null || e.ended === undefined ? null : timeOf(e.ended);
    list.push({ kind: e.kind as TaskStep, state: e.state as StepState, since, ended });
  }
  return { more: s.more === true, list };
}
export function helpsOf(raw: unknown): TaskHelp[] | null | undefined {
  if (raw === null) return null;
  if (!Array.isArray(raw)) return undefined;
  const out: TaskHelp[] = [];
  for (const item of raw) {
    const h = item as Record<string, unknown> | null;
    if (!h || typeof h !== 'object') continue;
    const since = timeOf(h.since), count = whole(h.count);
    if (!HELP_WHO.has(h.who) || count === null || count < 1 || since === null) continue;
    const where: HelpWhere = h.where === 'home' || h.where === 'cloud' ? h.where : null;
    out.push({ who: h.who as HelpWho, count, where, since });
  }
  return out;
}
export function toldOf(raw: unknown): TaskTold[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const out: TaskTold[] = [];
  for (const item of raw) {
    const x = item as Record<string, unknown> | null;
    if (!x || typeof x !== 'object' || typeof x.write !== 'string' || !x.write || typeof x.text !== 'string' || !TOLD_STATES.has(x.state)) continue;
    out.push({ write: x.write, text: x.text, state: x.state as ToldState });
  }
  return out;
}
/** What the server says of a task. A state this page doesn't know is one it says so of, never a task that isn't there. */
export function rowOf(raw: unknown): TaskRow | null {
  const r = raw as Record<string, unknown> | null, can = (r?.can ?? {}) as Record<string, unknown>;
  if (!r || typeof r !== 'object' || typeof r.task !== 'string' || !ID.test(r.task) || typeof r.title !== 'string') return null;
  const state = typeof r.state === 'string' && Object.hasOwn(IN, r.state) ? r.state as TaskState : 'unknown', may = (x: unknown) => state !== 'unknown' && x === true, time = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) ? x : 0);
  return {
    task: r.task, title: r.title, state, why: word(r.why), round: typeof r.round === 'number' ? r.round : 0, question: word(r.question), choices: Array.isArray(r.choices) ? r.choices.filter((c): c is string => word(c) !== null).slice(0, 8) : [], putOff: word(r.put_off),
    result: word(r.result), cut: r.cut === true, kept: r.kept === true, stopping: r.stopping === true, since: time(r.since), updated: time(r.updated), allowed: time(r.allowed) || null, helpers: helpersOf(r.helpers), step: state === 'working' && STEPS.includes(r.step as TaskStep) ? r.step as TaskStep : null,
    ...(r.retry_why === 'files_gone' || r.files_gone === true ? { retryWhy: 'files_gone' as const, retryFilesGone: true } : r.retry_why === 'not_kept' ? { retryWhy: 'not_kept' as const } : {}),
    can: { reply: may(can.reply), stop: may(can.stop), retry: may(can.retry), done: may(can.done), ...(can.tell === undefined ? {} : { tell: may(can.tell) }), ...(can.not_quite === undefined ? {} : { not_quite: may(can.not_quite) }), ...(can.reopen === undefined ? {} : { reopen: may(can.reopen) }) },
  };
}
function lineOf(raw: unknown): TaskLine | null {
  const l = raw as Record<string, unknown> | null, along = l?.along;
  if (!l || typeof l.message !== 'string' || typeof l.text !== 'string' || typeof l.at !== 'string' || (l.who !== 'him' && l.who !== 'novie')) return null;
  const files = parseTalkFiles(l.files);
  return { id: l.message, who: l.who, at: l.at, text: l.text, cut: l.cut === true, along: Array.isArray(along) && along.length === 2 && along.every((x) => typeof x === 'string') ? along as [string, string] : null, made: l.who === 'novie' ? madeOf(l.made).made ?? [] : [], ...(files.length ? { files } : {}) };
}
const LINE_KINDS = new Set<unknown>(['add', 'reply', 'answer', 'retry', 'not_quite', 'reopen'] satisfies LineKind[]);
const LINE_WHY_MAP: Record<string, LineWhy> = { busy: 'busy', later: 'later', asleep: 'later', her_time: 'later', away: 'away', failed: 'failed', unknown: 'unknown' };
export function lineRowOf(raw: unknown): LineRow | null {
  const r = raw as Record<string, unknown> | null;
  if (!r || typeof r !== 'object' || typeof r.task !== 'string' || !r.task || typeof r.title !== 'string' || !LINE_KINDS.has(r.kind)) return null;
  const rowWhy = typeof r.why === 'string' && r.why.trim() ? r.why.trim() : undefined;
  return { task: r.task, title: r.title, kind: r.kind as LineKind, since: typeof r.since === 'number' && Number.isFinite(r.since) ? r.since : 0, fits: r.fits !== false, ...(r.fits === false && rowWhy ? { rowWhy } : {}), ...(r.fits === false && rowWhy === 'files_gone' ? { filesGone: true } : {}) };
}
export function lineQueueOf(raw: unknown): TaskLineQueue | null {
  const l = raw as Record<string, unknown> | null;
  if (!l || typeof l !== 'object' || !Array.isArray(l.rows)) return null;
  // P1: an unknown kind drops only its own row, never the whole waiting line.
  const rows = l.rows.map(lineRowOf).filter((r): r is LineRow => r !== null);
  const max = typeof l.max === 'number' && Number.isInteger(l.max) && l.max > 0 ? l.max : 20;
  const why = l.why === null || l.why === undefined ? null : typeof l.why === 'string' && Object.hasOwn(LINE_WHY_MAP, l.why) ? LINE_WHY_MAP[l.why]! : 'unknown';
  return { max, why, rows };
}
export function taskOf(raw: unknown): Task | null {
  const row = rowOf(raw), r = raw as { talk?: unknown; older?: unknown; screen?: unknown; steps?: unknown; helps?: unknown; told?: unknown };
  if (!row) return null;
  const steps = 'steps' in r ? stepsOf(r.steps) : undefined;
  const helps = 'helps' in r ? helpsOf(r.helps) : undefined;
  const told = 'told' in r ? toldOf(r.told) : undefined;
  return {
    ...row,
    talk: Array.isArray(r.talk) ? r.talk.map(lineOf).filter((l) => l !== null) : null,
    older: word(r.older),
    screenShown: isScreenCardShown(r.screen),
    ...(steps !== undefined ? { steps } : {}),
    ...(helps !== undefined ? { helps } : {}),
    ...(told !== undefined ? { told } : {}),
  };
}

export class NovieTasksStore {
  private state: TasksState;
  private readonly listeners = new Set<() => void>();
  private closed = false;
  /** The newest number her door has said, and the one asking for the list that counts. */
  private told: number | null = null;
  private turn = 0;
  /** The number for which the list is being asked right now: every look would otherwise start again. */
  private loading: number | null = null;
  private readonly turns = new Map<string, number>();
  private watching = 0;
  private readonly open = new Map<string, number>();
  private stopLooking: (() => void) | null = null;
  private readonly waits = new Map<string, () => void>();
  private readonly returnedTold = new Set<string>();
  private readonly takeBackKind = new Map<string, LineKind>();
  private readonly refuseFiles = new Map<string, (spent: boolean) => void>();
  private readonly lifecycleListeners = new Set<(kind: 'clear' | 'close') => void>();
  /** Lets companion stores (waiting file bags, version drafts) clear on lock and close on sign-out even while Tasks is unmounted. */
  onLifecycle(fn: (kind: 'clear' | 'close') => void): () => void {
    this.lifecycleListeners.add(fn);
    return () => { this.lifecycleListeners.delete(fn); };
  }

  private readonly born: number;
  constructor(readonly userId: string, private readonly deps: TasksDeps, mine: Mine | null = null) {
    const { drafts, tries, left } = mine ?? { drafts: {}, tries: [], left: this.kept() };
    this.born = deps.now();
    // Whoever had it before is gone, and with them what became of it: nobody here knows.
    // A Stop never goes out again by itself: of that it is only asked whether it arrived.
    const stops = tries.filter((x) => x.act === 'stop').map(({ write, act, at }): Left => ({ write, act, at, how: 'asking' }));
    this.state = { ...START, drafts, tries: tries.filter((x) => x.act !== 'stop').map((x) => ({ ...x, unsure: this.born })), left: [...left, ...stops] };
    if (mine) this.keep();
  }

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): TasksState => this.state;
  private set(next: Partial<TasksState>): void { this.state = { ...this.state, ...next }; this.tellShell(); for (const fn of [...this.listeners]) fn(); }

  /** Her door has tasks, as it said last: a lock takes the number away, and not their place. Null: it hasn't said yet, and then the shell is told nothing. */
  private had: boolean | null = null;
  private shellHas = '';
  private tellShell(): void {
    if (this.closed || this.had === null) return;
    const { on, lost, list } = this.state, said = { on: on || this.had, count: on && !lost ? list?.needs ?? null : null }, now = JSON.stringify(said);
    if (now !== this.shellHas) { this.shellHas = now; this.deps.shell?.(said); }
  }

  // ── His own part: unsent words, and what is under way ─────────────────────────────────────

  private kept(said = keptTasks(this.userId, this.deps.tab(), this.deps.now())): Left[] {
    return said.filter((x) => ACTS.has(x.act)).map(({ write, act, at, how }) => ({ write, act: act as TaskAct, at, how: how === 'not' ? 'not' : 'asking' }));
  }
  /** No word, no title, no choice and no task: a random id, what kind of write it was, when, and whether he has still to hear that it didn't arrive. */
  private keep(): void {
    const { tries, left } = this.state;
    const open: KeptTask[] = [...left.filter((x) => x.how !== 'arrived').map(({ write, act, at, how }) => ({ write, act, at, ...(how === 'not' ? { how } : {}) })), ...tries.map(({ write, act, at }) => ({ write, act, at }))];
    keepTasks(this.userId, this.deps.tab(), open, this.deps.now());
  }
  /** For the time between a session that has run out and his signing in again, in the same page. */
  unsent(): Mine | null { const { drafts, tries, left } = this.state; return Object.keys(drafts).length || tries.length || left.length ? { drafts, tries, left } : null; }
  private askingLeft = false;
  /** What a shut app or a closed tab has left was looked for. */
  private lookedBack = false;
  /** Whether what the page before had under way has arrived. It is only asked, never sent again. */
  private async askLeft(): Promise<void> {
    if (this.askingLeft || (this.lookedBack && !this.state.left.length)) return;
    this.askingLeft = true;
    try {
      if (!this.lookedBack) {
        this.lookedBack = true;
        const all = this.kept(await leftTasks(this.userId, this.deps.tab(), () => !this.closed, this.deps.now())), known = new Set([...this.state.left, ...this.state.tries].map((x) => x.write)), more = all.filter((x) => !known.has(x.write));
        if (this.closed) return;
        if (more.length) { this.set({ left: [...this.state.left, ...more] }); this.keep(); }
      }
      const now = (write: string, how: Left['how']) => this.set({ left: this.state.left.map((x) => (x.write === write ? { ...x, how } : x)) });
      for (const { write } of this.state.left.filter((x) => x.how === 'asking' || x.how === 'unknown')) {
        // Only a question that went out when nothing could be on its way any more can say "not there".
        const late = this.deps.now() - this.born > LEFT_MS;
        let arrived: unknown;
        try { ({ arrived } = await this.within(this.deps.ask<{ arrived: boolean }>('GET', `/task-write?write=${encodeURIComponent(write)}`), ANSWER_MS)); } catch (e) { if (this.closed || codeOf(e) === 'locked') return; now(write, 'unknown'); if (UNKNOWN.has(codeOf(e))) return; continue; }
        if (this.closed) return;
        const how = arrived === true ? 'arrived' as const : arrived === false && late ? 'not' as const : 'asking' as const;
        now(write, how);
        if (how === 'asking') continue;
        this.keep();
        if (how === 'arrived') void this.load();
      }
    } finally { this.askingLeft = false; }
  }
  /** Whether her door has this write. Null: nobody can say. */
  private async arrived(write: string): Promise<boolean | null> {
    try { const { arrived } = await this.within(this.deps.ask<{ arrived: boolean }>('GET', `/task-write?write=${encodeURIComponent(write)}`), ANSWER_MS); return typeof arrived === 'boolean' ? arrived : null; } catch { return null; }
  }
  /** He has read what became of this one. */
  readLeft(write: string): void { this.set({ left: this.state.left.filter((x) => x.write !== write) }); this.keep(); }
  /** An answer, or nothing for too long. */
  private within<T>(ask: Promise<T>, ms: number): Promise<T> {
    return new Promise((done, no) => {
      const stop = this.deps.later(() => no({ code: 'lost' }), ms);
      ask.then((v) => { stop(); done(v); }, (e: unknown) => { stop(); no(e); });
    });
  }
  type(task: string, words: string): void { this.set({ drafts: words ? { ...this.state.drafts, [task]: words } : without(this.state.drafts, task), why: without(this.state.why, task) }); }

  // ── What her door says ────────────────────────────────────────────────────────────────────

  /** With every look at her: her door's number for all of them. Not there: a door without tasks, and then nothing of them is anywhere. */
  tell(number: unknown): void {
    if (this.closed) return;
    if (!Number.isSafeInteger(number)) {
      this.told = null;
      // That alone doesn't say that there are none: her store may be unreadable just now. So it is asked, until that is clear.
      // Only for somebody who looks at them, or who had some: the talk alone asks nothing.
      if (this.state.none) this.tellShell(); else if (this.state.on || this.looking) void this.askNone();
      return;
    }
    this.had = true;
    trimTasks(this.userId, this.deps.now());
    const first = !this.state.on;
    this.told = number as number;
    if (first) { this.set({ on: true, none: false }); for (const { write, act } of this.state.tries) if (act !== 'stop') void this.go(write); }
    if (!this.deps.tries()) { if (this.state.list) { this.turn += 1; this.set({ list: null, lost: false, unloaded: false, tasks: {} }); } return; }
    void this.askLeft();
    // One that didn't come is asked for again with every look.
    for (const id of this.open.keys()) if (this.state.tasks[id]?.how === 'lost') void this.read(id);
    if ((this.state.lost || this.state.list?.number !== this.told) && this.loading !== this.told) void this.load();
  }
  private looking = 0;
  /** His tasks' page is open, whatever there is to show on it. */
  looks(): () => void { this.looking += 1; void this.deps.look(); return () => { this.looking -= 1; }; }
  private askingNone = false;
  private async askNone(): Promise<void> {
    if (this.askingNone) return;
    this.askingNone = true;
    try { await this.within(this.deps.ask('GET', '/tasks'), ANSWER_MS); } catch (e) {
      const code = codeOf(e);
      if (this.closed || this.told !== null) return;
      if (code === 'locked') this.deps.locked();
      // A door that doesn't know the word, or whose program for tasks is switched off. Everything else is no answer about them.
      else if (code === 'bad_request') { this.had = false; this.turn += 1; this.set({ on: false, none: true, list: null, lost: false, unloaded: false, tasks: {} }); } else this.failed(code);
    } finally { this.askingNone = false; }
  }
  /** Her page or her door can't be reached: what is here is old from now on. */
  unreachable(): void { if ((this.state.on && !this.state.lost) || this.state.unloaded) this.set({ lost: true, unloaded: false }); }

  async load(): Promise<void> {
    if (!this.deps.tries()) return;
    const mine = this.turn += 1;
    this.loading = this.told;
    try {
      const said = await this.deps.ask<{ tasks?: unknown[]; needs_you?: unknown; number?: unknown; line?: unknown; files?: unknown; versions?: unknown }>('GET', '/tasks'), rows = Array.isArray(said.tasks) ? said.tasks.map(rowOf).filter((r) => r !== null) : null;
      if (this.closed || mine !== this.turn) return;
      // Half a list is none.
      if (!rows || rows.length !== said.tasks!.length || typeof said.needs_you !== 'number' || typeof said.number !== 'number') throw { code: 'door_failed' }; // eslint-disable-line @typescript-eslint/only-throw-error
      const diary = isDiaryLocation();
      if (diary) clearAllAgentOutlines();
      else {
        for (let i = 0; i < rows.length; i += 1) {
          const row = rows[i]!;
          pushOutlineFromRow(row.task, said.tasks![i], { blocked: row.state !== 'working' || row.stopping });
        }
      }
      const line = 'line' in said ? lineQueueOf(said.line) : null;
      const filesCap = 'files' in said ? parseTaskFilesCap(said.files) : null;
      const versionsOn = said.versions === true;
      this.set({ list: { rows, needs: said.needs_you, number: said.number, at: this.deps.clock() }, line, filesCap, versionsOn, rawList: said, lost: false, unloaded: false, why: rows.reduce((why, r) => this.stopped(r, why), this.state.why) });
      for (const id of this.open.keys()) if (!this.isFresh(id)) void this.read(id);
    } catch (e) { if (!this.closed && mine === this.turn) this.failed(codeOf(e)); } finally { if (mine === this.turn) this.loading = null; }
  }
  /** She has just answered how she is, and only this didn't come. Should she be gone since, the next look says so (`unreachable`). */
  private failed(code: string): void { if (code === 'locked') this.deps.locked(); else this.set({ lost: true, unloaded: true }); }
  /** What is here of this task is as new as its row. */
  private isFresh(id: string): boolean {
    const row = this.state.list?.rows.find((r) => r.task === id), one = this.state.tasks[id];
    return one?.how === 'here' && !!row && !!one.it?.talk && one.it.updated === row.updated && one.it.state === row.state && row.state !== 'working' && row.state !== 'waiting' && !one.it.screenShown;
  }

  /** One task, whole. */
  async read(id: string): Promise<void> {
    if (!ID.test(id)) { this.set({ tasks: { ...this.state.tasks, [id]: { it: null, how: 'gone', loadingOlder: false } } }); return; }
    const mine = (this.turns.get(id) ?? 0) + 1;
    this.turns.set(id, mine);
    const was = this.state.tasks[id];
    if (!was) this.set({ tasks: { ...this.state.tasks, [id]: { it: null, how: 'loading', loadingOlder: false } } });
    try {
      const raw = (await this.deps.ask<{ task?: unknown }>('GET', `/task?task=${id}`)).task;
      const it = taskOf(raw);
      if (!it) throw { code: 'door_failed' }; // eslint-disable-line @typescript-eslint/only-throw-error
      // Without its talk this time, what is here of that is old: it stays, that is said, and the next look asks again (`tell`).
      if (!this.closed && this.turns.get(id) === mine) {
        pushOutlineFromRow(id, raw, { blocked: isDiaryLocation() || it.state !== 'working' || it.stopping });
        const hasVersions = !!(raw && typeof raw === 'object' && Array.isArray((raw as Record<string, unknown>).versions));
        this.set({ rawTasks: { ...this.state.rawTasks, [id]: raw }, ...(hasVersions && !this.state.versionsOn ? { versionsOn: true } : {}) });
        this.put(it, !it.talk && this.state.tasks[id]?.it?.talk ? 'lost' : 'here');
      }
    } catch (e) {
      if (this.closed || this.turns.get(id) !== mine) return;
      const code = codeOf(e);
      if (code === 'locked') { clearAllAgentOutlines(); this.deps.locked(); return; }
      clearAgentOutline(id);
      const was = this.state.tasks[id]?.it ?? null;
      this.set({ tasks: { ...this.state.tasks, [id]: { it: code === 'not_found' || !was ? null : { ...was, screenShown: false }, how: code === 'not_found' ? 'gone' : 'lost', loadingOlder: false } } });
    }
  }
  /** "She may still be working on this" goes as soon as her door says otherwise: a Stop that seemed lost has got through, or the task has ended. */
  private stopped(r: TaskRow, why: TasksState['why']): TasksState['why'] { return why[r.task] === 'stop' && (r.stopping || !['waiting', 'working', 'checking', 'needs_you'].includes(r.state)) ? without(why, r.task) : why; }
  /** The server's word on one task. An answer to a press has no talk: what is here of it stays. Earlier messages that he has fetched stay in front of it while they join. */
  private put(it: Task, how: 'here' | 'lost' = 'here'): void {
    const was = this.state.tasks[it.task]?.it, had = was?.talk ?? null, first = it.talk?.[0]?.id, joins = had && first ? had.findIndex((l) => l.id === first) : -1;
    const sameRound = was?.round === it.round;
    // `steps: null` keeps the prior list silently within the same round; a new round drops prior steps, helps, and told.
    // `helps` are never kept once the task is no longer working.
    const steps = it.steps === null || it.steps === undefined ? (sameRound ? was?.steps : undefined) : it.steps;
    const helps = it.state !== 'working'
      ? (it.helps === null ? undefined : it.helps)
      : it.helps === null || it.helps === undefined
        ? (sameRound ? was?.helps : undefined)
        : it.helps;
    const told = it.told === undefined ? (sameRound ? was?.told : undefined) : it.told;
    const whole: Task = {
      ...(!it.talk ? { ...it, talk: had, older: was?.older ?? null } : had && was && joins > 0 ? { ...it, talk: [...had.slice(0, joins), ...it.talk], older: was.older } : it),
      ...(steps !== undefined ? { steps } : {}),
      ...(helps !== undefined ? { helps } : {}),
      ...(told !== undefined ? { told } : {}),
    };
    let drafts = this.state.drafts;
    for (const x of it.told ?? []) {
      if (x.state === 'not_read' && x.text && !this.returnedTold.has(x.write)) {
        this.returnedTold.add(x.write);
        const since = drafts[it.task];
        drafts = { ...drafts, [it.task]: since ? `${x.text}\n\n${since}` : x.text };
      }
    }
    const { list } = this.state;
    this.set({
      drafts,
      tasks: { ...this.state.tasks, [it.task]: { it: whole, how, loadingOlder: false } }, why: this.stopped(it, this.state.why),
      ...(list ? { list: { ...list, rows: list.rows.map((r) => (r.task === it.task ? rowIn(it) : r)) } } : {}),
    });
  }
  /** Earlier messages of its talk. */
  async readOlder(id: string): Promise<void> {
    const one = this.state.tasks[id];
    if (!one?.it?.older || one.loadingOlder) return;
    const { older } = one.it, loading = (loadingOlder: boolean) => { const now = this.state.tasks[id]; if (now) this.set({ tasks: { ...this.state.tasks, [id]: { ...now, loadingOlder } } }); };
    loading(true);
    try {
      const more = taskOf((await this.deps.ask<{ task?: unknown }>('GET', `/task?task=${id}&before=${encodeURIComponent(older)}`)).task), now = this.state.tasks[id];
      if (!this.closed && more?.talk && now?.it?.older === older) this.set({ tasks: { ...this.state.tasks, [id]: { ...now, it: { ...now.it, talk: [...more.talk, ...(now.it.talk ?? [])], older: more.older } } } });
    } catch (e) { if (!this.closed && codeOf(e) === 'locked') this.deps.locked(); } finally { if (!this.closed) loading(false); }
  }

  /** He looks at the list, or at one task: it is kept as new as her door says, also while she answers him in the talk. */
  watch(id?: string): () => void {
    this.watching += 1;
    if (id) { this.open.set(id, (this.open.get(id) ?? 0) + 1); void this.read(id); }
    if (this.watching === 1) this.lookOn();
    void this.deps.look();
    return () => {
      this.watching -= 1;
      if (id) { const n = (this.open.get(id) ?? 1) - 1; if (n) this.open.set(id, n); else this.open.delete(id); }
      if (!this.watching) { this.stopLooking?.(); this.stopLooking = null; }
    };
  }
  private lookOn(): void {
    this.stopLooking = this.deps.later(() => {
      if (this.closed || !this.watching) return;
      void (this.deps.visible() ? this.deps.look() : Promise.resolve()).finally(() => { if (this.watching && !this.closed) this.lookOn(); });
    }, LOOK_MS);
  }

  // ── What he does ──────────────────────────────────────────────────────────────────────────

  /** Whether this is under way already: a second press is the same press. */
  busy(act: TaskAct, task: string | null = null): boolean { return this.state.tries.some((x) => x.act === act && x.task === task && x.how === 'going'); }
  /** He has pressed Stop, or her door has taken one: she hasn't ended yet. */
  stopping(task: string): boolean { return this.busy('stop', task) || !!this.state.tasks[task]?.it?.stopping || !!this.state.list?.rows.some((r) => r.task === task && r.stopping); }
  add(text: string, files?: string[], onRefuseFiles?: (spent: boolean) => void): void { this.words('add', null, text, { ...(this.state.line ? { line: true } : {}), ...(files?.length ? { files } : {}) }, false, onRefuseFiles); }
  reply(task: string, text: string, files?: string[], onRefuseFiles?: (spent: boolean) => void): void { this.words('reply', task, text, { ...(this.state.line ? { line: true } : {}), ...(files?.length ? { files } : {}) }, !!files?.length, onRefuseFiles); }
  tellTask(task: string, text: string): void { this.words('tell', task, text); }
  /** Authenticated pass-through for companion task stores (e.g. `TaskVersionsStore`). */
  ask<T>(method: 'GET' | 'POST', path: string, body?: unknown): Promise<T> { return this.deps.ask<T>(method, path, body); }
  uuid(): string { return this.deps.uuid(); }
  now(): number { return this.deps.now(); }
  locked(): void { this.deps.locked(); }
  /** By a button: `choice` is its place among them. In his words: `text`. */
  answer(task: string, question: number, said: { choice: number } | { text: string; files?: string[]; onRefuseFiles?: (spent: boolean) => void }): void { const line = this.state.line ? { line: true } : {}; if ('text' in said) this.words('answer', task, said.text, { question, ...line, ...(said.files?.length ? { files: said.files } : {}) }, false, said.onRefuseFiles); else this.begin('answer', task, { question, choice: said.choice, ...line }); }
  retry(task: string): void { this.begin('retry', task, this.state.line ? { line: true } : {}); }
  done(task: string): void { this.begin('done', task, {}); }
  stop(task: string): void { this.begin('stop', task, {}); }
  moveUp(task: string): void {
    const rows = this.state.line?.rows ?? [];
    const idx = rows.findIndex((r) => r.task === task);
    if (idx <= 0) return;
    this.begin('move', task, { before: rows[idx - 1]!.task });
  }
  takeBack(task: string): void {
    const kind = this.state.line?.rows.find((r) => r.task === task)?.kind ?? 'add';
    const write = this.begin('take_back', task, {});
    if (write) this.takeBackKind.set(write, kind);
  }
  startNow(task: string): void { this.begin('start', task, { line: true }); }
  private words(act: TaskAct, task: string | null, typed: string, more: Record<string, unknown> = {}, allowEmpty = false, onRefuseFiles?: (spent: boolean) => void): void {
    // Before the first try: later it would be another text under the same write.
    const text = sendable(typed);
    if ((!allowEmpty && !text.trim()) || this.busy(act, task)) return;
    this.set({ drafts: without(this.state.drafts, task ?? '') });
    const write = this.begin(act, task, { ...more, text });
    if (write && onRefuseFiles) this.refuseFiles.set(write, onRefuseFiles);
  }
  private begin(act: TaskAct, task: string | null, fields: Record<string, unknown>): string | null {
    if (this.closed || this.busy(act, task)) return null;
    // The id is made and kept before the first try: whatever happens to that, the next one is the same write.
    const it: TaskTry = { write: this.deps.uuid(), act, task, body: { ...(task ? { task } : {}), ...fields }, at: this.deps.now(), how: 'going' };
    this.set({ tries: [...this.state.tries.filter((x) => typeof x.body.text === 'string' || !(x.act === act && x.task === task)), it], why: without(this.state.why, task ?? '') });
    this.keep();
    if (act === 'stop' && task) this.deps.stops?.(task, 'pressed');
    void this.go(it.write);
    return it.write;
  }
  /** The same write once more, after nobody could say what became of it. */
  again(write: string): void {
    const it = this.state.tries.find((x) => x.write === write);
    if (!it) return;
    this.swap({ ...it, at: this.deps.now(), how: 'going' });
    void this.go(write);
  }
  /** He leaves it: his words and files are in the box again. If it did arrive after all, it shows by itself. */
  leave(write: string): void {
    const it = this.state.tries.find((x) => x.write === write);
    const giveBackFiles = this.refuseFiles.get(write);
    this.refuseFiles.delete(write);
    this.drop(write);
    if (it) this.giveBack(it);
    giveBackFiles?.(true);
    void this.load();
  }
  /** His words are his again, in front of anything he has typed since. */
  private giveBack({ task, body: { text } }: TaskTry): void {
    const name = task ?? '', since = this.state.drafts[name];
    if (typeof text === 'string') { this.set({ drafts: { ...this.state.drafts, [name]: since ? `${text}\n\n${since}` : text } }); }
  }
  private drop(write: string): void { this.waits.get(write)?.(); this.waits.delete(write); this.set({ tries: this.state.tries.filter((x) => x.write !== write) }); this.keep(); }
  private swap(it: TaskTry): void { this.set({ tries: this.state.tries.map((x) => (x.write === it.write ? it : x)) }); this.keep(); }

  /** The try as it is now, at each step: over a lock and an unlock two of these can run for one write. */
  private async go(write: string, tried = 0): Promise<void> {
    const now = () => (this.closed ? undefined : this.state.tries.find((x) => x.write === write)), there = () => !!now(), it = now();
    if (!it) return;
    const { act, task, body } = it, name = task ?? '', long = typeof body.text === 'string' ? WORDS_MS : PRESS_MS;
    if (it.how === 'lost') return;
    const refused = (why: TaskWhy, spentFiles = false) => {
      const giveBackFiles = this.refuseFiles.get(write);
      this.refuseFiles.delete(write);
      this.drop(write);
      this.set({ why: { ...this.state.why, [name]: why } });
      this.giveBack(it);
      giveBackFiles?.(spentFiles);
      if (act === 'stop' && task) this.deps.stops?.(task, why === 'stop' ? 'unknown' : 'refused');
    };
    if (this.deps.now() - it.at > long) {
      // She was only ever busy, or nobody knows.
      if (it.unsure) this.swap({ ...it, how: 'lost' }); else refused('wrong');
      return;
    }
    try {
      const said = await this.within(this.deps.ask<{ task?: unknown; stopping?: true; line?: unknown; in_line?: unknown; text?: unknown }>('POST', '/task', { act, write, ...body }), act === 'stop' ? STOP_MS : ANSWER_MS), its = taskOf(said.task);
      if (!there()) return;
      const backKind = act === 'take_back' ? (this.takeBackKind.get(write) ?? this.state.line?.rows.find((r) => r.task === task)?.kind ?? 'add') : null;
      this.takeBackKind.delete(write);
      this.refuseFiles.delete(write);
      this.drop(write);
      if ('line' in said) { const nextLine = lineQueueOf(said.line); if (nextLine) this.set({ line: nextLine }); }
      if (act === 'take_back' && typeof said.text === 'string' && said.text && backKind !== 'retry') {
        // P1: every taken-back kind except `add` belongs to that task's own draft box.
        const box = backKind === 'add' ? '' : (task ?? '');
        const since = this.state.drafts[box];
        this.set({ drafts: { ...this.state.drafts, [box]: since ? `${said.text}\n\n${since}` : said.text } });
      }
      if (its) {
        pushOutlineFromRow(its.task, said.task, { blocked: isDiaryLocation() || its.state !== 'working' || its.stopping });
        this.turns.set(its.task, (this.turns.get(its.task) ?? 0) + 1);
        this.put(its);
        if (this.open.has(its.task)) void this.read(its.task);
      }
      void this.load();
    } catch (e) {
      if (!there()) return;
      const code = codeOf(e), unknown = UNKNOWN.has(code);
      // `take_back` with `not_found` or `moved_on`: she already has it, or it was taken back on another device — reload quietly, never claim taken back.
      if (act === 'take_back' && (code === 'not_found' || code === 'moved_on')) { this.takeBackKind.delete(write); this.drop(write); void this.load(); return; }
      // He hears at once that a Stop didn't get through, and presses again if he still wants it. It never goes out by itself, at a moment he has long forgotten it.
      if (act === 'stop' && (unknown || busyNow(e))) { refused('stop'); void this.load(); if (task) void this.read(task); return; }
      if (unknown) this.swap({ ...now()!, unsure: this.deps.now() });
      // Her door has answered, and nobody can read it: most likely it is done. How it stands is asked before anything is said of it.
      if (code === 'door_failed' && !tried) { void this.load(); if (task) void this.read(task); }
      if (unknown || busyNow(e)) { this.waits.set(write, this.deps.later(() => { this.waits.delete(write); void this.go(write, tried + 1); }, WAITS[Math.min(tried, WAITS.length - 1)]!)); return; }
      // Locked before her door looked at the id: an earlier try may have counted. It stays, with its id, and goes out again once he has unlocked her (`tell`).
      if (code === 'locked' && now()!.unsure) { this.deps.locked(); return; }
      // Not this one, that is. An earlier one may have counted, or still be on its way: his words come back only when her door has been asked, and nothing can be on its way any more.
      const last = now()!.unsure;
      if (last !== undefined) {
        const has = await this.arrived(write);
        if (!there()) return;
        if (has === true) { this.drop(write); void this.load(); if (task) void this.read(task); return; }
        if (has === null || this.deps.now() - last <= LEFT_MS) { this.waits.set(write, this.deps.later(() => { this.waits.delete(write); void this.go(write, tried + 1); }, WAITS[Math.min(tried, WAITS.length - 1)]!)); return; }
      }
      // It did not count. P2/P3: `not_found` on a write that carried files means a file is missing, never that the task is gone.
      const hadFiles = Array.isArray(body.files) && body.files.length > 0;
      const whyCode: TaskWhy = code === 'not_found' && hadFiles
        ? 'file_missing'
        : code === 'not_found' && act === 'add'
          ? 'wrong'
          : WHY[code] ?? 'wrong';
      refused(whyCode, whyCode === 'file_missing' || whyCode === 'file_broken');
      if (code === 'locked') { this.deps.locked(); return; }
      void this.load();
      if (task) void this.read(task);
    }
  }

  /** A lock: nothing her door has said stays. His own unsent words do, as in the talk. */
  clear(): void {
    this.turn += 1;
    this.loading = null;
    this.told = null;
    for (const id of this.turns.keys()) this.turns.set(id, this.turns.get(id)! + 1);
    for (const stop of this.waits.values()) stop();
    this.waits.clear();
    // N4: keep `returnedTold` across a lock so unread told text isn't put back into the draft twice.
    this.takeBackKind.clear();
    this.refuseFiles.clear();
    clearAllAgentOutlines();
    for (const fn of [...this.lifecycleListeners]) fn('clear');
    this.set({ ...START, drafts: this.state.drafts, tries: this.state.tries, left: this.state.left });
  }
  /** Another account, a sign-out: his words go, too. */
  close(): void {
    this.returnedTold.clear();
    clearAllAgentOutlines();
    for (const fn of [...this.lifecycleListeners]) fn('close');
    this.lifecycleListeners.clear();
    this.clear();
    this.closed = true;
    this.stopLooking?.();
    this.stopLooking = null;
    keepTasks(this.userId, this.deps.tab(), [], 0);
    this.set(START);
    this.deps.shell?.(null);
  }
}
/** A whole task as its row in the list. */
const rowIn = ({ talk: _a, older: _b, steps: _c, helps: _d, told: _e, ...row }: Task): TaskRow => row;

export const useTasksOf = (store: NovieTasksStore): TasksState => useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
