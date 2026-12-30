// His tasks for Novie (server: rs/bins/noevia-server/src/novie_tab/tasks.rs, docs/novie-tab.md). The server keeps them and says how each stands; this
// page only asks and shows. Nothing of a task is written into the browser: his words, hers and the box live in this object and go with a sign-out.
import { useEffect, useSyncExternalStore } from 'react';
import { apiFetch } from '../../shared/api';
import { useFeature } from './features';
import { useHer } from './novie-mood';
import { tellNavTasks } from '../shell/nav-tasks';

export type TaskState = 'working' | 'needs_you' | 'ready' | 'checking' | 'failed' | 'stopped' | 'done';
export interface NovieTask {
  id: string; request: string; state: TaskState; why: string | null; question: string | null; choices: string[];
  /** The beginning of what she said; null when it stands in the talk only. */ result: string | null; cut: boolean;
  stopping: boolean; /** What he said last in it, after the first words. */ answer: string | null; changed: number;
}
export interface NovieTasksState { tasks: NovieTask[] | null; reached: boolean; /** Why the last press came to nothing, and where: a task's id, or `new` for the box. */ why: { at: string; code: string } | null; busy: string | null }

const BASE = '/api/novie-tab';
const STATES = new Set<unknown>(['working', 'needs_you', 'ready', 'checking', 'failed', 'stopped', 'done'] satisfies TaskState[]);
/** While she has one, and otherwise. A page in the background asks nothing. */
const SOON_MS = 2500, LATER_MS = 20_000;
const NONE: NovieTasksState = { tasks: null, reached: true, why: null, busy: null };

const words = (v: unknown): string | null => (typeof v === 'string' && v.trim() ? v : null);
export function taskOf(v: unknown): NovieTask | null {
  const t = v as Record<string, unknown> | null;
  if (!t || typeof t !== 'object' || typeof t.id !== 'string' || typeof t.request !== 'string' || !STATES.has(t.state)) return null;
  return { id: t.id, request: t.request, state: t.state as TaskState, why: words(t.why), question: words(t.question), choices: Array.isArray(t.choices) ? t.choices.filter((c): c is string => !!words(c)).slice(0, 3) : [],
    result: words(t.result), cut: t.cut === true, stopping: t.stopping === true, answer: words(t.answer), changed: typeof t.changed === 'number' ? t.changed : 0 };
}
export const withHer = (t: NovieTask): boolean => t.state === 'working' || t.state === 'checking' || (t.state === 'needs_you' && t.why === 'approval');

export class NovieTasks {
  private state = NONE;
  private readers = new Set<() => void>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  private asks = 0;
  /** What stands in a box and hasn't been taken: its words keep their number, so sending them again can't make a second task. */
  private numbers = new Map<string, { text: string; id: string }>();
  constructor(private readonly fetcher: typeof apiFetch = apiFetch) {}

  snapshot = (): NovieTasksState => this.state;
  subscribe = (fn: () => void): (() => void) => {
    this.readers.add(fn);
    if (this.readers.size === 1) { document.addEventListener('visibilitychange', this.back); void this.look(); }
    return () => { this.readers.delete(fn); if (!this.readers.size) { clearTimeout(this.timer); document.removeEventListener('visibilitychange', this.back); } };
  };
  private back = (): void => { if (document.visibilityState === 'visible') void this.look(); };
  private put(next: Partial<NovieTasksState>): void { this.state = { ...this.state, ...next }; for (const fn of [...this.readers]) fn(); }
  /** She was locked, or he has signed out. */
  clear(): void { this.asks += 1; clearTimeout(this.timer); this.numbers.clear(); if (this.state !== NONE) { this.state = NONE; for (const fn of [...this.readers]) fn(); } }

  async look(): Promise<void> {
    const ask = (this.asks += 1);
    clearTimeout(this.timer);
    if (document.visibilityState !== 'visible') return;
    try {
      const res = await this.fetcher(`${BASE}/tasks`);
      // An older answer must not take back what he has just done.
      if (ask !== this.asks) return;
      if (res.ok) {
        const said = await res.json() as { tasks?: unknown[]; reached?: unknown };
        if (ask !== this.asks) return;
        this.put({ tasks: (said.tasks ?? []).map(taskOf).filter((t) => t !== null), reached: said.reached !== false });
      } else if (res.status === 423 || res.status === 404) this.put({ tasks: null });
      else this.put({ reached: false });
    } catch { if (ask !== this.asks) return; this.put({ reached: false }); }
    if (this.readers.size) this.timer = setTimeout(() => void this.look(), !this.state.reached || this.state.tasks?.some(withHer) ? SOON_MS : LATER_MS);
  }

  private async say(at: string, path: string, body: Record<string, unknown>): Promise<boolean> {
    if (this.state.busy) return false;
    this.asks += 1;
    this.put({ busy: at, why: null });
    let code = 'lost';
    try {
      const res = await this.fetcher(`${BASE}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
      const said = await res.json().catch(() => null) as { task?: unknown; code?: unknown } | null;
      const task = res.ok ? taskOf(said?.task) : null;
      if (task) {
        this.put({ busy: null, tasks: [task, ...(this.state.tasks ?? []).filter((t) => t.id !== task.id)] });
        void this.look();
        return true;
      }
      if (typeof said?.code === 'string') code = said.code;
    } catch { /* it is `lost` */ }
    this.put({ busy: null, why: { at, code } });
    void this.look();
    return false;
  }
  private number(at: string, text: string): string {
    const kept = this.numbers.get(at);
    if (kept?.text === text) return kept.id;
    const id = crypto.randomUUID();
    this.numbers.set(at, { text, id });
    return id;
  }
  private async once(at: string, text: string, path: string, body: Record<string, unknown>): Promise<boolean> {
    const good = await this.say(at, path, { ...body, message_id: this.number(at, text) });
    if (good) this.numbers.delete(at);
    return good;
  }
  add(text: string): Promise<boolean> { return this.once('new', text, '/tasks', { text }); }
  answer(task: string, text: string): Promise<boolean> { return this.once(task, text, '/task', { do: 'answer', task, text }); }
  again(task: string): Promise<boolean> { return this.once(task, '', '/task', { do: 'again', task }); }
  stop(task: string): Promise<boolean> { return this.say(task, '/task', { do: 'stop', task }); }
  done(task: string): Promise<boolean> { return this.say(task, '/task', { do: 'done', task }); }
}

const store = new NovieTasks();
const nobody = () => () => undefined;
const none = () => NONE;
/** He has signed out, or another account is here. */
export const clearNovieTasks = (): void => store.clear();
/** Asks only while the server says that he has tasks here and she is unlocked in this browser. */
export function useNovieTasks(): [NovieTasksState, NovieTasks, boolean] {
  const { on } = useFeature('novieTasks'), { at } = useHer(), live = on && (at === 'open' || at === 'unreachable');
  const state = useSyncExternalStore(live ? store.subscribe : nobody, live ? store.snapshot : none, none);
  useEffect(() => { if (at === 'locked') store.clear(); }, [at]);
  return [state, store, on];
}

/** Keeps the number in the menu right on every page (shell/nav-tasks.ts). `trying`: he has switched the tasks on, on this device; otherwise nothing is asked. */
export function useNovieTasksInNav(trying: boolean): void {
  const { on, known } = useFeature('novieTasks'), { at } = useHer(), live = trying && on && (at === 'open' || at === 'unreachable');
  const { tasks } = useSyncExternalStore(live ? store.subscribe : nobody, live ? store.snapshot : none, none);
  const count = live && tasks ? tasks.filter((x) => x.state === 'needs_you').length : null;
  useEffect(() => { if (trying && known) tellNavTasks({ on, count }); }, [trying, known, on, count]);
  useEffect(() => (trying ? () => tellNavTasks(null) : undefined), [trying]);
}
