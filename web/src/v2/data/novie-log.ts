// Her live log (server: rs/bins/noevia-server/src/novie_tab/log.rs, FORMAT.md section 17): what she does, one line a turn, newest first. `status` carries a number that differs whenever
// something changed; then what is here is asked for again, from the first line down. Everything is in memory only and gone with the unlock.
// - Private wins at once and for good: the old words of such a line go from here too, and an answer that was on its way longer never brings them back.
// - The page never makes a subject itself, and says that something runs only while her door says so.
import { useSyncExternalStore } from 'react';

export type LogKind = 'heartbeat' | 'chat' | 'helper' | 'job' | 'private';
export const LOG_KINDS: readonly LogKind[] = ['heartbeat', 'chat', 'helper', 'job', 'private'];
export interface LogEntry { entry: string; kind: LogKind; at: string; /** Not while it runs. */ seconds?: number; end?: 'done' | 'stopped' | 'failed'; /** Her own words, or the name of a job. */ line?: string }
export type Running = Record<LogKind, number>;
interface LogPage { running: Running; entries: LogEntry[]; older: string | null }

export interface NovieLogState {
  /** Her door has a log. */
  able: boolean;
  open: boolean;
  /** How many run by kind, as of the last answer; null: there was none yet. While `lost`, nobody knows whether it still holds. */
  running: Running | null;
  rows: LogEntry[];
  /** What to ask for the lines before these. */
  older: string | null;
  loadingOlder: boolean;
  /** More than this page holds. */
  full: boolean;
  /** The last asking got no answer. */
  lost: boolean;
  /** When the last answer came, on this device's clock. */
  seenAt: number | null;
}
export interface LogDeps {
  page: (before: string | null) => Promise<unknown>;
  /** Asks how she is, and only takes the number of it. */
  status: () => Promise<{ unlocked: boolean; log?: unknown }>;
  now: () => number;
  later: (fn: () => void, ms: number) => () => void;
  visible: () => boolean;
  /** Her door wants a touch first. */
  locked: () => void;
  isLocked: (why: unknown) => boolean;
}

/** While it is open. */
const OPEN_MS = 5000;
export const MOST_ROWS = 500;
const START: NovieLogState = { able: false, open: false, running: null, rows: [], older: null, loadingOlder: false, full: false, lost: false, seenAt: null };
const NONE: Running = { heartbeat: 0, chat: 0, helper: 0, job: 0, private: 0 };

const ENTRY = /^e_[a-z0-9]{10}$/, ENDS = new Set<unknown>(['done', 'stopped', 'failed']), KINDS = new Set<unknown>(LOG_KINDS);
const whole = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0;
/** The server has checked it; what this page can't use is no answer all the same, and of private time never more than its length is taken over. */
export function readLog(raw: unknown): LogPage | null {
  const page = raw as Partial<LogPage> | null;
  if (!page || typeof page !== 'object' || !Array.isArray(page.entries) || page.entries.length > 100 || !page.running || !(page.older === null || typeof page.older === 'string')) return null;
  const running = { ...NONE };
  for (const kind of LOG_KINDS) { const n = page.running[kind]; if (!whole(n)) return null; running[kind] = n; }
  const entries: LogEntry[] = [], seen = new Set<string>();
  for (const e of page.entries as Partial<LogEntry>[]) {
    if (typeof e?.entry !== 'string' || !ENTRY.test(e.entry) || seen.has(e.entry) || !KINDS.has(e.kind) || typeof e.at !== 'string' || Number.isNaN(Date.parse(e.at))) return null;
    seen.add(e.entry);
    entries.push({ entry: e.entry, kind: e.kind!, at: e.at, ...(whole(e.seconds) ? { seconds: e.seconds } : {}), ...(e.kind !== 'private' && ENDS.has(e.end) ? { end: e.end } : {}), ...(e.kind !== 'private' && typeof e.line === 'string' && e.line.trim() ? { line: e.line } : {}) });
  }
  return { running, entries, older: page.older };
}
const isOver = (e: LogEntry): boolean => e.seconds !== undefined || e.end !== undefined;
/** Which of the lines run: without a length and an end, and no more of a kind than her door says. (Private time that was cut off has neither, too.) */
export function runsNow(rows: readonly LogEntry[], running: Running | null): Set<string> {
  const left = { ...(running ?? NONE) }, found = new Set<string>();
  for (const e of rows) if (!isOver(e) && left[e.kind] > 0) { left[e.kind] -= 1; found.add(e.entry); }
  return found;
}
export const countOf = (running: Running): number => LOG_KINDS.reduce((sum, k) => sum + running[k], 0);

export class NovieLog {
  private state = START;
  private readonly listeners = new Set<() => void>();
  /** The number of the last answer that is joined here, and of the last status. */
  private have: number | null = null;
  private want: number | null = null;
  private toldAt = -Infinity;
  /** Counts up at every lock: an answer from before says nothing any more. */
  private round = 0;
  private readonly privates = new Set<string>();
  private timer: (() => void) | null = null;
  constructor(private readonly deps: LogDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): NovieLogState => this.state;
  private set(more: Partial<NovieLogState>): void { this.state = { ...this.state, ...more }; for (const fn of [...this.listeners]) fn(); }

  show(): void {
    if (!this.state.able || this.state.open) return;
    this.set({ open: true });
    if (this.want !== this.have || this.state.lost) void this.ask();
    this.again();
  }
  shut(): void { this.timer?.(); this.timer = null; if (this.state.open) this.set({ open: false }); }
  /** The lock or a sign-out. Nothing of it stays. */
  clear(): void {
    this.round += 1;
    this.timer?.(); this.timer = null;
    this.line = Promise.resolve(); this.have = null; this.want = null; this.toldAt = -Infinity;
    this.privates.clear();
    if (this.state !== START) this.set(START);
  }

  /** From every `status`: another number (also a lower one, after a restart) says that something changed. */
  told(number: unknown): void {
    if (!whole(number)) { if (this.state.able) this.clear(); return; }
    this.toldAt = this.deps.now();
    this.want = number;
    if (!this.state.able) this.set({ able: true });
    if (this.want !== this.have || this.state.lost) void this.ask();
  }
  /** A `status` got no answer: what is here stays, but nobody knows any more what runs. */
  unknown(): void { if (this.state.able && !this.state.lost) this.set({ lost: true }); }

  private again(): void {
    this.timer?.();
    this.timer = this.state.open ? this.deps.later(() => { this.timer = null; void this.look().finally(() => { if (this.state.open && !this.timer) this.again(); }); }, OPEN_MS) : null;
  }
  /** While she answers, the page itself doesn't ask for a `status`: then this does, for as long as the log is open, or now and then for the number on its button. */
  private async look(): Promise<void> {
    if (!this.deps.visible() || this.deps.now() - this.toldAt < OPEN_MS - 500) return;
    const { round } = this;
    try {
      const status = await this.deps.status();
      if (round !== this.round) return;
      if (!status.unlocked) { this.deps.locked(); return; }
      this.told(status.log);
    } catch (e) { if (round !== this.round) return; if (this.deps.isLocked(e)) this.deps.locked(); else this.unknown(); }
  }
  async glance(every: number): Promise<void> { if (this.state.able && !this.state.open && this.deps.now() - this.toldAt >= every) await this.look(); }

  /** One asking after the other, so that no answer overtakes a newer one. A lock begins a new line: nobody waits for what was asked before it. */
  private line: Promise<void> = Promise.resolve();
  private run(job: (over: () => boolean) => Promise<void>): Promise<void> {
    const { round } = this, over = () => round !== this.round;
    this.line = this.line.then(() => (over() ? undefined : job(over))).catch((e: unknown) => { if (over()) return; if (this.deps.isLocked(e)) this.deps.locked(); else this.unknown(); });
    return this.line;
  }
  private ask(): Promise<void> {
    // What was asked for meanwhile may have been read already.
    return this.run((over) => (this.want === this.have && !this.state.lost ? Promise.resolve() : this.readAgain(over)));
  }
  private async get(before: string | null): Promise<LogPage> {
    const page = readLog(await this.deps.page(before));
    if (!page) throw new Error('not a log');
    return page;
  }
  /** Something changed: everything that is held is read again, page after page, as far down as it goes. Nothing is kept because it was there before: her door may have taken a line
   *  back (a talk that turned out to be the Diary's), and then it no longer names it. While the log is closed the first page is enough, and the others go. */
  private async readAgain(over: () => boolean): Promise<void> {
    // Something may change while the answers are on their way: then once more, but not for ever.
    for (let n = 0; n < 3; n += 1) {
      const number = this.want, held = this.state.rows, last = this.state.open ? held[held.length - 1] : undefined, most = Math.min(MOST_ROWS, held.length + 100);
      let read: LogEntry[] = [], page = await this.get(null), mark: string | null = null;
      const { running } = page;
      for (;;) {
        if (over()) return;
        const ids = new Set(read.map((e) => e.entry));
        read = [...read, ...page.entries.filter((e) => !ids.has(e.entry)).map(this.quiet)];
        // As far as the last line that was held, or past where it stood.
        const done = page.older === null || last === undefined || read.length >= most || read.some((e) => e.entry === last.entry) || Date.parse(read[read.length - 1]?.at ?? '') < Date.parse(last.at);
        if (done) {
          // No further down than he had it: of the last page only what was held, or every new line would bring another hundred. The way on begins at the mark this page was asked with.
          const end = last === undefined || mark === null ? read.length : read.map((e) => e.entry === last.entry || Date.parse(e.at) > Date.parse(last.at)).lastIndexOf(true) + 1;
          this.hold(read.slice(0, end), end < read.length ? mark : page.older);
          break;
        }
        // A page that brings nothing new would be asked for without end.
        if (page.entries.length && page.entries.every((e) => ids.has(e.entry))) throw new Error('the same page twice');
        // What this answer reaches is as it says, at once. What lies further down waits for the next one.
        this.set({ rows: [...read, ...this.below(read)] });
        const more = await this.get(page.older);
        // Nothing behind a mark that was given a moment ago: the line it names has been taken back meanwhile. From the top again.
        if (!more.entries.length) { read = []; break; }
        mark = page.older; page = more;
      }
      if (over()) return;
      if (!read.length && page.entries.length) { if (n === 2) throw new Error('it changes all the time'); continue; }
      this.have = number;
      this.set({ running, lost: false, seenAt: this.deps.now() });
      if (this.want === this.have) return;
    }
  }
  /** The lines held that lie further down than what has been read. */
  private below(read: readonly LogEntry[]): LogEntry[] {
    const ids = new Set(read.map((e) => e.entry)), held = this.state.rows, end = Date.parse(read[read.length - 1]?.at ?? '');
    return held.slice(held.map((e) => ids.has(e.entry)).lastIndexOf(true) + 1).filter((e) => Date.parse(e.at) <= end);
  }
  /** A line that was private once stays so, whatever an answer from before says. */
  private readonly quiet = (e: LogEntry): LogEntry => {
    if (e.kind === 'private') this.privates.add(e.entry);
    else if (this.privates.has(e.entry)) return { entry: e.entry, kind: 'private', at: e.at, ...(e.seconds !== undefined ? { seconds: e.seconds } : {}) };
    return e;
  };
  private hold(rows: LogEntry[], older: string | null): void {
    const full = rows.length > MOST_ROWS || (rows.length === MOST_ROWS && older !== null);
    this.set({ rows: rows.slice(0, MOST_ROWS), older: full ? null : older, full });
  }

  async loadOlder(): Promise<void> {
    if (!this.state.older || this.state.loadingOlder) return;
    const { round } = this;
    this.set({ loadingOlder: true });
    await this.run(async (over) => {
      // Something changed while the answer was on its way: it may hold words that are private by now, and is asked for anew.
      for (let tries = 0; tries < 3; tries += 1) {
        const from = this.state.older, number = this.want;
        if (!from) return;
        const page = await this.get(from);
        if (over()) return;
        if (number !== this.want) continue;
        // An empty answer doesn't say that nothing is older: her door no longer keeps the line it was asked from. What is held is read again, and then asked from there.
        if (!page.entries.length) { await this.readAgain(over); if (over()) return; continue; }
        const ids = new Set(this.state.rows.map((e) => e.entry));
        this.hold([...this.state.rows, ...page.entries.filter((e) => !ids.has(e.entry)).map(this.quiet)], page.older);
        return;
      }
    });
    if (round === this.round) this.set({ loadingOlder: false });
  }
}

export const useNovieLog = (log: NovieLog): NovieLogState => useSyncExternalStore(log.subscribe, log.snapshot, log.snapshot);
