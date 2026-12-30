// Tasks: what she works on that he can come back to (server: rs/bins/noevia-server/src/novie_tab/tasks.rs; format: section 27 of her door). Her door works out everything there is
// to say of one, the count included, and Hermes shows the same. So this object holds only the door's last word, and forgets it on a lock. Of its own it has two things, both his:
// words he hasn't sent, and a write that is under way, with the id it was made with, so that a broken line can't make it count twice. Both live in this page's memory. The browser
// keeps no word of a task: only the id and the kind of a write under way, so that after a reload her door can be asked whether it arrived.
import { useSyncExternalStore } from 'react';
import { keepTasks, keptTasks, leftTasks } from '../../shared/novie-hints';
import { madeOf, type Made } from './novie-made';
import { goPath } from '../shell/routes';

/** `checking`: a round was cut off and nobody has seen how it ended, so it is neither working nor done. `unknown`: a word of a later door. Then nothing is said of how it stands, and no button is offered. */
export type TaskState = 'needs_you' | 'working' | 'checking' | 'waiting' | 'done' | 'resting' | 'stopped' | 'declined' | 'failed' | 'ready' | 'offered' | 'unknown';
export type TaskWhose = 'him' | 'her' | 'both' | 'unknown';
export interface TaskRow {
  task: string; title: string; whose: TaskWhose; origin: string; state: TaskState;
  /** When this state began, on the server's clock; for `working` this round. */ since: string; updated: string;
  line: string | null; closing: string | null; question: string | null; reason: string | null;
  /** The question is the program's own sentence and no words of hers: a step had already done something before it was cut off. */ fixed?: 'repeat';
  /** The next round starts a step over. */ again: boolean; /** Stop is taken, and the round hasn't ended yet. */ stopping: boolean;
  made: number; picture: { made: string; name: string; type: string; size: number } | null;
  /** The newest result or failure, and the newest one he has opened. */ outcome: number; opened: number;
  can: { reply: boolean; stop: boolean; retry: boolean; done: boolean };
  from: { chat: string; message: string | null } | null;
}
export interface TaskStep { step: string; words: string; state: 'todo' | 'now' | 'done' | 'skipped' | 'failed' | 'unknown'; detail: string | null; since: string | null; ended: string | null }
export type TaskEvent = 'started' | 'stopped' | 'done' | 'declined' | 'rested' | 'retried' | 'unknown';
export interface TaskEntry {
  entry: string; who: 'him' | 'her'; at: string; kind: 'reply' | 'line' | 'question' | 'answer' | 'result' | 'event' | 'unknown'; text: string | null;
  event?: TaskEvent; choices?: string[]; answer?: string | null; fixed?: 'repeat'; /** His, by name. */ files?: string[]; made?: Made[];
}
export interface Task extends TaskRow { promise: string | null; steps: TaskStep[]; record: TaskEntry[]; files: Made[]; older: string | null; /** Somebody was faster: who, and when. */ settled?: { question: string; by: 'him' | 'her'; at: string } }
export interface Attention { needs_you: number; ready_unopened: number; failed_unopened: number; questions_outside: number }

/** THE count: badge, head, menu and list all read this one, and nothing is added to it. Null: nobody knows. Then there is no number, and never a 0. */
export const countOf = (a: Attention | null | undefined): number | null => (a ? a.needs_you + a.ready_unopened + a.failed_unopened + a.questions_outside : null);

export type TaskGroup = 'needs_you' | 'ready' | 'failed' | 'working' | 'checking' | 'waiting' | 'offered' | 'unknown' | 'resting' | 'done';
const GROUPS: TaskGroup[] = ['needs_you', 'ready', 'failed', 'working', 'checking', 'waiting', 'offered', 'unknown', 'resting', 'done'];
/** Folded until he opens them. */
export const FOLDED: ReadonlySet<TaskGroup> = new Set<TaskGroup>(['resting', 'done']);
/** Also a word that isn't in the list has its place: a task is never left out. */
export const groupOf = (state: TaskState): TaskGroup => (state === 'stopped' || state === 'declined' ? 'resting' : GROUPS.includes(state) ? state : 'unknown');
/** The groups that have something in them. Inside a group the order is the door's. */
export function groupTasks(rows: readonly TaskRow[]): { group: TaskGroup; rows: TaskRow[] }[] {
  return GROUPS.map((group) => ({ group, rows: rows.filter((r) => groupOf(r.state) === group) })).filter((g) => g.rows.length > 0);
}
/** Why a task that waits hasn't begun, as far as her door says it: another one has the place, she sleeps, she is away, or she is busy. Nothing of that: it is her turn next. */
export type Waits = 'place' | 'asleep' | 'away' | 'busy' | 'soon';
/** Null: nobody can say, because the list isn't here or another one waits, too. */
export function whyWaits(task: string, rows: readonly TaskRow[] | null, her: { mood: string; live: unknown; doing: { kind: string } | null }): Waits | null {
  if (!rows) return null;
  if (rows.some((r) => r.state === 'working' && r.task !== task)) return 'place';
  // One is being checked, and nobody knows when that is settled.
  if (rows.some((r) => r.state === 'checking' && r.task !== task)) return null;
  if (her.mood === 'asleep' || her.mood === 'away') return her.mood;
  if (her.live || her.doing) return 'busy';
  return rows.some((r) => r.state === 'waiting' && r.task !== task) ? null : 'soon';
}
const CLOSES = new Set<unknown>(['stopped', 'done', 'declined', 'rested'] satisfies TaskEvent[]);
/** Her door leaves a question that a Stop or a Done has closed without an answer, and doesn't mark it: what came after it in the record says that it is over. */
export function closed(record: readonly TaskEntry[], question: TaskEntry): boolean {
  const at = record.indexOf(question);
  return question.answer !== null || record.some((e, i) => i > at && (e.kind === 'result' || (e.kind === 'event' && CLOSES.has(e.event))));
}
/** The question that waits for him, the first of them. */
export function asksNow(t: Task): TaskEntry | undefined {
  if (t.state !== 'needs_you') return undefined;
  const open = t.record.filter((e) => e.kind === 'question' && e.answer === null);
  // Her door names the one it is about. Only when it can't be found does the record decide.
  return (t.question ? open.filter((e) => e.text === t.question).at(-1) : undefined) ?? open.find((e) => !closed(t.record, e));
}
/** What stands under the title: the next concrete thing. Null: she hasn't said one, and nothing is made up. */
export const nextOf = (r: TaskRow): string | null => (r.state === 'needs_you' ? r.question ?? r.line : r.state === 'done' ? r.closing : r.reason ?? r.line);
/** Looks through everything a row says. */
export function findTasks(rows: readonly TaskRow[], words: string, locale?: string, question: (r: TaskRow) => string | null = (r) => r.question): TaskRow[] {
  const low = (s: string) => s.normalize('NFC').toLocaleLowerCase(locale), all = low(words).split(/\s+/).filter(Boolean);
  return all.length ? rows.filter((r) => { const text = low([r.title, r.line, question(r), r.closing, r.reason].filter(Boolean).join('\n')); return all.every((w) => text.includes(w)); }) : [...rows];
}

/** A task named above an answer of hers. */
export interface NamedTask { task: string; title: string }
/** A question or a result of a task, back in the talk it began in. Only the server's own field makes one, never the words of a message. */
export type TaskBack = { task: string; turn: number; kind: 'question'; question: string; choices: string[]; answer: string | null; fixed?: 'repeat' } | { task: string; turn: number; kind: 'result'; outcome: number };
const ID = /^k_[a-z0-9]{10}$/;
const isId = (v: unknown): v is string => typeof v === 'string' && ID.test(v);
export function namedOf(raw: unknown): { tasks?: NamedTask[] } {
  const tasks = (Array.isArray(raw) ? raw as Partial<NamedTask>[] : []).filter((x): x is NamedTask => isId(x?.task) && typeof x.title === 'string' && !!x.title.trim()).slice(0, 4).map(({ task, title }) => ({ task, title }));
  return tasks.length ? { tasks } : {};
}
export function backOf(raw: unknown): { back?: TaskBack } {
  const b = raw as Partial<Record<string, unknown>> | null | undefined;
  if (!b || !isId(b.task) || !Number.isSafeInteger(b.turn)) return {};
  const { task } = b, turn = b.turn as number;
  if (b.kind === 'result' && Number.isSafeInteger(b.outcome)) return { back: { task, turn, kind: 'result', outcome: b.outcome as number } };
  if (b.kind !== 'question' || typeof b.question !== 'string' || !Array.isArray(b.choices) || b.choices.length > 4 || !b.choices.every((c) => typeof c === 'string')) return {};
  return { back: { task, turn, kind: 'question', question: b.question, choices: b.choices as string[], answer: typeof b.answer === 'string' ? b.answer : null, ...(b.fixed === 'repeat' ? { fixed: 'repeat' as const } : {}) } };
}
/** What the program's fixed question says was done, kind by kind (FORMAT, 27). Only these: anything else is shown as it came. */
const DID = { 'sent a message': 'message', 'run a command': 'command', 'changed a file': 'file', 'given you a file': 'given', 'changed one of your lists': 'list', 'changed a memory': 'memory', 'changed a schedule': 'schedule', 'asked a helper to do something': 'helper', 'used a web page': 'web', 'used the computer': 'computer', 'used another tool': 'tool' } as const;
export type Did = (typeof DID)[keyof typeof DID];
export function didOf(question: string): Did[] | null {
  const said = /^This step had already (.+) before it stopped\. Do it again\?$/.exec(question)?.[1]?.split(/, | and /).map((x) => (Object.hasOwn(DID, x) ? DID[x as keyof typeof DID] : null));
  return said?.every((x) => x !== null) ? said : null;
}
/** One card for each question and each outcome of a task, however often the page gets it. */
export const backKey = (b: TaskBack): string => `${b.task} ${b.kind === 'question' ? b.question : b.outcome}`;
export function onceEach<T>(lines: readonly T[], backIn: (line: T) => TaskBack | undefined): T[] {
  const seen = new Set<string>();
  return lines.filter((l) => { const back = backIn(l), key = back && backKey(back); if (!key) return true; if (seen.has(key)) return false; seen.add(key); return true; });
}

/** Why something didn't work. `lost`: nobody knows whether it arrived. */
export type TaskWhy = 'lost' | 'stop' | 'settled' | 'moved_on' | 'gone' | 'too_large' | 'too_many' | 'wrong' | 'locked';
export type TaskAct = 'add' | 'reply' | 'answer' | 'retry' | 'done' | 'stop' | 'opened';
/** One write that is under way. It keeps its id until the door has said what became of it. */
export interface TaskTry { write: string; act: TaskAct; task: string | null; body: Record<string, unknown>; /** When he pressed. */ at: number; /** `lost`: it was tried for a while, and nobody knows. */ how: 'going' | 'lost'; /** When that was the last time: nobody could say whether it had arrived. From then on a refusal that comes before her door looks at the id says nothing about it. */ unsure?: number }
/** A write of the page before this one: its words are gone with that page. `asking`: nobody here knows yet whether it arrived; `unknown`: it was asked, and nobody can say just now. */
export interface Left { write: string; act: TaskAct; how: 'asking' | 'unknown' | 'arrived' | 'not' }
/** What is his alone: words he hasn't sent, what is under way, and what a reload has left open. */
export type Mine = Pick<TasksState, 'drafts' | 'tries' | 'left'>;
export interface TasksState {
  /** Her door has tasks at all. */
  on: boolean;
  /** Her door has said that it has none to keep. Neither of the two: it hasn't said yet. */
  none: boolean;
  list: { rows: TaskRow[]; attention: Attention; number: number; older: string | null; /** When it was so, on the server's clock. */ at: number } | null;
  /** The last look got no answer: what is here is the last that was known. */
  lost: boolean; /** She can be reached, and only her tasks can't be loaded: her store, or an answer that broke off. */ unloaded: boolean;
  loadingOlder: boolean;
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
  /** The talk that is open, and the way to a message in it. */
  talk: { open: () => string | null; goTo: (line: string) => void };
  /** Asks how she is; what it says of tasks comes back through `told`. */
  look: () => Promise<void>;
  /** This tab's name. */ tab: () => string;
  /** Whether he tries tasks at all on this device. Without it nothing of them is fetched. */ tries: () => boolean;
  uuid: () => string; now: () => number; clock: () => number;
  /** Tells the shell what the bar and the menu may know: whether her door has tasks, and the one count. Null: this account is gone from here. */
  shell?: (said: { on: boolean; count: number | null } | null) => void;
  later: (fn: () => void, ms: number) => () => void; visible: () => boolean; locked: () => void;
}

const LOOK_MS = 4000;
/** So long a request may take. After it nobody knows, and the same one goes out again. */
const ANSWER_MS = 45_000, STOP_MS = 20_000;
/** A request of the page before may still be on its way for as long as our server waits for her door (35 s, a Stop twice that). Before that is over "not there" is no answer. */
const LEFT_MS = 75_000;
const ACTS = new Set<unknown>(['add', 'reply', 'answer', 'retry', 'done', 'stop'] satisfies TaskAct[]);
/** After these nobody knows whether it arrived: the same write goes out again. */
const UNKNOWN = new Set(['lost', 'away', 'door_failed', 'update']);
const WAITS = [1500, 4000, 10_000, 30_000];
/** A press of long ago would stop or start something he has forgotten about. His own words wait longer. */
const PRESS_MS = 60_000, WORDS_MS = 600_000;
const START: TasksState = { on: false, none: false, list: null, lost: false, unloaded: false, loadingOlder: false, tasks: {}, tries: [], left: [], drafts: {}, why: {} };
/** She is only busy: the server and her door say when to come again, and nothing has been looked at. Without that it is the limit of 50. */
const busyNow = (e: unknown): boolean => { const { code, retryAfter } = (e ?? {}) as { code?: unknown; retryAfter?: unknown }; return code === 'busy' || (code === 'too_many' && typeof retryAfter === 'number'); };
const codeOf = (e: unknown): string => { const code = (e as { code?: unknown } | null)?.code; return typeof code === 'string' ? code : 'lost'; };
const WHY: Record<string, TaskWhy> = { moved_on: 'moved_on', not_found: 'gone', too_large: 'too_large', too_many: 'too_many', locked: 'locked' };
const without = <T>(all: Record<string, T>, name: string): Record<string, T> => { const { [name]: _, ...rest } = all; return rest; };

/** What a page break of a pasted document and its like would do: her door refuses such words, and he couldn't see why. Line breaks and everything that can be seen stay. */
export const sendable = (text: string): string => text.replace(/\r\n?|[\f\v\u0085]/g, '\n').replace(/[^\P{Cc}\n\t]|\p{Cs}/gu, '');

type RawEntry = Omit<TaskEntry, 'files' | 'made'> & { files?: unknown };
type RawTask = Omit<Task, 'files' | 'record'> & { files?: unknown; record: RawEntry[]; event?: unknown; repeated?: unknown };
const EVENTS = new Set<unknown>(['started', 'stopped', 'done', 'declined', 'rested', 'retried'] satisfies TaskEvent[]);
/** The server has checked every field; here only files get the names and kinds the page knows. */
function taskOf(raw: RawTask): Task {
  const { event: _, repeated: __, files, record, ...rest } = raw;
  return {
    ...rest, files: madeOf(files, 20).made ?? [],
    record: record.map(({ files: under, ...e }) => {
      const list = Array.isArray(under) ? under as { name?: unknown; made?: unknown }[] : [], names = list.filter((f) => f?.made === undefined && typeof f?.name === 'string').map((f) => f.name as string);
      // Her door says an event by its word; the server puts that into `event`.
      return { ...e, ...(e.kind === 'event' && !e.event ? { event: EVENTS.has(e.text) ? e.text as TaskEvent : 'unknown' as const } : {}), ...madeOf(under), ...(names.length ? { files: names } : {}) };
    }),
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

  private readonly born: number;
  constructor(readonly userId: string, private readonly deps: TasksDeps, mine: Mine | null = null) {
    const { drafts, tries, left } = mine ?? { drafts: {}, tries: [], left: this.kept() };
    this.born = deps.now();
    // Whoever had it before is gone, and with them what became of it: nobody here knows.
    // A Stop never goes out again by itself: of that it is only asked whether it arrived.
    const stops = tries.filter((x) => x.act === 'stop').map(({ write, act }): Left => ({ write, act, how: 'asking' }));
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
    const { on, lost, list } = this.state, said = { on: on || this.had, count: on && !lost ? countOf(list?.attention) : null }, now = JSON.stringify(said);
    if (now !== this.shellHas) { this.shellHas = now; this.deps.shell?.(said); }
  }

  // ── His own part: unsent words, and what is under way ─────────────────────────────────────

  private kept(said = keptTasks(this.userId, this.deps.tab())): Left[] {
    try {
      const open = JSON.parse(said || '[]') as Partial<Left>[];
      return (Array.isArray(open) ? open : []).filter((x) => typeof x?.write === 'string' && ACTS.has(x.act)).map((x) => ({ write: x.write!, act: x.act!, how: x.how === 'not' ? 'not' : 'asking' }));
    } catch { return []; /* nothing that can be read */ }
  }
  /** No word, no title, no choice and no task: a random id, what kind of write it was, and whether he has still to hear that it didn't arrive. */
  private keep(): void {
    const { tries, left } = this.state;
    const open = [...left.filter((x) => x.how !== 'arrived').map(({ write, act, how }) => ({ write, act, ...(how === 'not' ? { how } : {}) })), ...tries.filter((x) => x.act !== 'opened').map(({ write, act }) => ({ write, act }))];
    keepTasks(this.userId, this.deps.tab(), open.length ? JSON.stringify(open) : null);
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
        const all = (await leftTasks(this.userId, this.deps.tab(), () => !this.closed)).flatMap((x) => this.kept(x)), known = new Set([...this.state.left, ...this.state.tries].map((x) => x.write)), more = all.filter((x) => !known.has(x.write));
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
      const { tasks: rows, attention, number, older } = await this.deps.ask<{ tasks: TaskRow[]; attention: Attention; number: number; older: string | null }>('GET', '/tasks');
      if (this.closed || mine !== this.turn) return;
      this.set({ list: { rows, attention, number, older, at: this.deps.clock() }, lost: false, unloaded: false, why: rows.reduce((why, r) => this.stopped(r, why), this.state.why) });
      for (const id of this.open.keys()) if (!this.isFresh(id)) void this.read(id);
    } catch (e) { if (!this.closed && mine === this.turn) this.failed(codeOf(e)); } finally { if (mine === this.turn) this.loading = null; }
  }
  /** She has just answered how she is, and only this didn't come. Should she be gone since, the next look says so (`unreachable`). */
  private failed(code: string): void { if (code === 'locked') this.deps.locked(); else this.set({ lost: true, unloaded: true }); }
  /** What is here of this task is as new as its row. */
  private isFresh(id: string): boolean {
    const row = this.state.list?.rows.find((r) => r.task === id), one = this.state.tasks[id];
    return one?.how === 'here' && !!row && !!one.it && one.it.updated === row.updated && one.it.state === row.state && one.it.outcome === row.outcome && one.it.opened === row.opened && row.state !== 'working';
  }

  async loadOlder(): Promise<void> {
    const { list, loadingOlder } = this.state, turn = this.turn;
    if (!list?.older || loadingOlder) return;
    this.set({ loadingOlder: true });
    try {
      const more = await this.deps.ask<{ tasks: TaskRow[]; older: string | null }>('GET', `/tasks?before=${encodeURIComponent(list.older)}`);
      // Only behind the very list it was asked for.
      if (!this.closed && turn === this.turn) { const there = new Set(list.rows.map((r) => r.task)); this.set({ list: { ...list, rows: [...list.rows, ...more.tasks.filter((r) => !there.has(r.task))], older: more.older } }); }
    } catch (e) { if (!this.closed && codeOf(e) === 'locked') this.deps.locked(); } finally { if (!this.closed) this.set({ loadingOlder: false }); }
  }

  /** One task, whole. */
  async read(id: string): Promise<void> {
    if (!ID.test(id)) { this.set({ tasks: { ...this.state.tasks, [id]: { it: null, how: 'gone', loadingOlder: false } } }); return; }
    const mine = (this.turns.get(id) ?? 0) + 1;
    this.turns.set(id, mine);
    const was = this.state.tasks[id];
    if (!was) this.set({ tasks: { ...this.state.tasks, [id]: { it: null, how: 'loading', loadingOlder: false } } });
    try {
      const it = taskOf(await this.deps.ask<RawTask>('GET', `/task?task=${id}`));
      if (!this.closed && this.turns.get(id) === mine) this.put(it);
    } catch (e) {
      if (this.closed || this.turns.get(id) !== mine) return;
      const code = codeOf(e);
      if (code === 'locked') { this.deps.locked(); return; }
      this.set({ tasks: { ...this.state.tasks, [id]: { it: code === 'not_found' ? null : this.state.tasks[id]?.it ?? null, how: code === 'not_found' ? 'gone' : 'lost', loadingOlder: false } } });
    }
  }
  /** "She may still be working on this" goes as soon as her door says otherwise: a Stop that seemed lost has got through, or the task has ended. */
  private stopped(r: TaskRow, why: TasksState['why']): TasksState['why'] { return why[r.task] === 'stop' && (r.stopping || !['working', 'checking', 'waiting', 'needs_you'].includes(r.state)) ? without(why, r.task) : why; }
  /** The door's word on one task. Earlier lines that he has fetched stay in front of it while they join. */
  private put(it: Task): void {
    const was = this.state.tasks[it.task]?.it, first = it.record[0]?.entry, joins = was && first ? was.record.findIndex((e) => e.entry === first) : -1;
    const whole = was && joins > 0 ? { ...it, record: [...was.record.slice(0, joins), ...it.record], older: was.older } : it;
    const { list } = this.state;
    this.set({
      tasks: { ...this.state.tasks, [it.task]: { it: whole, how: 'here', loadingOlder: false } }, why: this.stopped(it, this.state.why),
      ...(list ? { list: { ...list, rows: list.rows.map((r) => (r.task === it.task ? rowOf(it) : r)) } } : {}),
    });
  }
  async readOlder(id: string): Promise<void> {
    const one = this.state.tasks[id];
    if (!one?.it?.older || one.loadingOlder) return;
    const { older } = one.it, loading = (loadingOlder: boolean) => { const now = this.state.tasks[id]; if (now) this.set({ tasks: { ...this.state.tasks, [id]: { ...now, loadingOlder } } }); };
    loading(true);
    try {
      const more = taskOf(await this.deps.ask<RawTask>('GET', `/task?task=${id}&before=${encodeURIComponent(older)}`)), now = this.state.tasks[id];
      if (!this.closed && now?.it?.older === older) this.set({ tasks: { ...this.state.tasks, [id]: { ...now, it: { ...now.it, record: [...more.record, ...now.it.record], older: more.older } } } });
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
  add(text: string, chat: string | null): void { this.words('add', null, text, chat ? { chat } : {}); }
  reply(task: string, text: string): void { this.words('reply', task, text); }
  /** By a button: `choice` is its place among them. In his words: `text`. */
  answer(task: string, question: string, said: { choice: number } | { text: string }): void { if ('text' in said) this.words('answer', task, said.text, { question }); else this.begin('answer', task, { question, choice: said.choice }); }
  retry(task: string): void { this.begin('retry', task, {}); }
  done(task: string): void { this.begin('done', task, {}); }
  stop(task: string): void { this.begin('stop', task, {}); }
  /** A result or a failure stood before him. Once for each, and never while the page is hidden. */
  opened(task: string, outcome: number): void {
    const it = this.state.tasks[task]?.it;
    if (!it || outcome <= it.opened || outcome > it.outcome || !this.deps.visible() || this.state.tries.some((x) => x.act === 'opened' && x.task === task && x.how === 'going' && Number(x.body.outcome) >= outcome)) return;
    this.begin('opened', task, { outcome });
  }
  private words(act: TaskAct, task: string | null, typed: string, more: Record<string, unknown> = {}): void {
    // Before the first try: later it would be another text under the same write.
    const text = sendable(typed);
    if (!text.trim() || this.busy(act, task)) return;
    this.set({ drafts: without(this.state.drafts, task ?? '') });
    this.begin(act, task, { ...more, text });
  }
  private begin(act: TaskAct, task: string | null, fields: Record<string, unknown>): void {
    if (this.closed || (act !== 'opened' && this.busy(act, task))) return;
    // The id is made and kept before the first try: whatever happens to that, the next one is the same write.
    const it: TaskTry = { write: this.deps.uuid(), act, task, body: { ...(task ? { task } : {}), ...fields }, at: this.deps.now(), how: 'going' };
    this.set({ tries: [...this.state.tries.filter((x) => typeof x.body.text === 'string' || !(x.act === act && x.task === task)), it], why: without(this.state.why, task ?? '') });
    this.keep();
    void this.go(it.write);
  }
  /** The same write once more, after nobody could say what became of it. */
  again(write: string): void {
    const it = this.state.tries.find((x) => x.write === write);
    if (!it) return;
    this.swap({ ...it, at: this.deps.now(), how: 'going' });
    void this.go(write);
  }
  /** He leaves it: his words are in the box again. If it did arrive after all, it shows by itself. */
  leave(write: string): void {
    const it = this.state.tries.find((x) => x.write === write);
    this.drop(write);
    if (it) this.giveBack(it);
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
    const refused = (why: TaskWhy) => { this.drop(write); if (act !== 'opened') this.set({ why: { ...this.state.why, [name]: why } }); this.giveBack(it); };
    if (this.deps.now() - it.at > long) {
      // That he has seen something is told again when he sees it. For the rest: she was only ever busy, or nobody knows.
      if (act === 'opened') this.drop(write); else if (it.unsure) this.swap({ ...it, how: 'lost' }); else refused('wrong');
      return;
    }
    try {
      const said = await this.within(this.deps.ask<RawTask | { stopping: true }>('POST', '/task', { act, write, ...body }), act === 'stop' ? STOP_MS : ANSWER_MS);
      if (!there()) return;
      // Somebody was faster: what he said didn't count, and he hears that.
      if (act === 'answer' && 'task' in said && said.settled) refused('settled'); else this.drop(write);
      if ('task' in said) { this.turns.set(said.task, (this.turns.get(said.task) ?? 0) + 1); this.put(taskOf(said)); }
      void this.load();
    } catch (e) {
      if (!there()) return;
      const code = codeOf(e), unknown = UNKNOWN.has(code);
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
      // It did not count.
      refused((code === 'too_many' && act !== 'add') || (code === 'not_found' && act === 'add') ? 'wrong' : WHY[code] ?? 'wrong');
      if (code === 'locked') { this.deps.locked(); return; }
      void this.load();
      if (task) void this.read(task);
    }
  }

  /** The way back to the message a task began with, when that is in the talk that is open. Another talk isn't opened for it: that would change it on every device. */
  wayBack(id: string): (() => void) | null {
    const from = this.state.tasks[id]?.it?.from, line = from?.message;
    return line && from?.chat === this.deps.talk.open() ? () => { this.deps.talk.goTo(line); goPath('agents'); } : null;
  }

  /** A lock: nothing her door has said stays. His own unsent words do, as in the talk. */
  clear(): void {
    this.turn += 1;
    this.loading = null;
    this.told = null;
    for (const id of this.turns.keys()) this.turns.set(id, this.turns.get(id)! + 1);
    for (const stop of this.waits.values()) stop();
    this.waits.clear();
    this.set({ ...START, drafts: this.state.drafts, tries: this.state.tries, left: this.state.left });
  }
  /** Another account, a sign-out: his words go, too. */
  close(): void { this.clear(); this.closed = true; this.stopLooking?.(); this.stopLooking = null; keepTasks(this.userId, this.deps.tab(), null); this.set(START); this.deps.shell?.(null); }
}
/** A whole task as its row in the list. */
const rowOf = ({ promise: _a, steps: _b, record: _c, files: _d, older: _e, settled: _f, ...row }: Task): TaskRow => row;

let active: NovieTasksStore | null = null;
const readers = new Set<() => void>();
/** The one of the talk that is open in this tab, for the head of a task's page. */
export function setActiveTasks(store: NovieTasksStore | null): void { if (active !== store) { active = store; for (const fn of [...readers]) fn(); } }
const NONE = () => () => undefined;
export const useTasksOf = (store: NovieTasksStore): TasksState => useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
export function useNovieTasks(): { store: NovieTasksStore | null; state: TasksState } {
  const store = useSyncExternalStore((fn) => { readers.add(fn); return () => { readers.delete(fn); }; }, () => active, () => null);
  return { store, state: useSyncExternalStore(store?.subscribe ?? NONE, store?.snapshot ?? (() => START), () => START) };
}
