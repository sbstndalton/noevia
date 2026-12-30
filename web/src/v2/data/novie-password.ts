// A password for Novie's page, for where no passkey works, and the list of what is open (server: rs/bins/noevia-server/src/novie_tab/password.rs, docs/novie-tab.md). It
// belongs to the talk (novie-tab.ts), which hands it the way to the server and what `status` says.
//
// What he types is in this object and in the box it stands in, nowhere else: not in what the page draws from, in no storage, no address. It stays when the phone is turned, and is
// gone when he leaves the page, when she locks, and as soon as it was used. Her door keeps it, counts the tries and sets the pauses. This page shows what it says and no more:
// "wrong" is the same whether another password is set or none.
import { safeLocal } from '../../shared/safe-storage';
import type { Code } from './novie-tab';

/** Why her door, or our server for `noevia`, doesn't take a password. */
export type Weak = 'short' | 'long' | 'common' | 'leaked' | 'noevia' | 'any';
export interface PasswordWhy { code: Code | 'differ' | 'unproven'; weak: Weak | null }
/** One open session, as her door says it. `name` and `from` are what a device or the server called it. */
export interface Session { session: string; with: 'passkey' | 'password'; here: boolean; opened: string; last: string; name: string | null; from: string | null; new: boolean }
/** One opening with the password, kept by her door past its end. `ended` and `how` are null while it is open; `said` until he has answered for it. */
export interface Opening { session: string; opened: string; ended: string | null; how: string | null; said: 'me' | 'not_me' | null; name: string | null; from: string | null; new: boolean }
export type Box = 'open' | 'first' | 'second' | 'old';

export interface PasswordState {
  /** Her door knows passwords. Null: not asked yet, or nobody could say. */
  can: boolean | null;
  /** The box on the lock screen is there. */
  asked: boolean;
  busy: boolean;
  why: PasswordWhy | null;
  /** On this device's clock: until then her door doesn't look at another try. */
  ends: number;
  /** He had opened her with the password, and its time was over. */
  ended: boolean;
  /** Whether one is set. Null: locked, or an older door. Then nothing of this is offered. */
  set: boolean | null;
  with: 'passkey' | 'password' | null;
  /** The box for a new one is there. */
  form: boolean;
  /** How long what he types for it is, and what is easy to guess about it. */
  signs: number;
  easy: 'repeats' | 'row' | null;
  /** What her door has confirmed last. */
  said: 'set' | 'removed' | 'closed' | null;
  /** What is open, as her door said it last. Null: not known. */
  list: Session[] | null;
  listWhy: Code | 'still' | 'more' | 'through' | 'some' | null;
  /** "That wasn't me" has closed the device. Whether the password is gone too, `status` hasn't said yet (`unknown`), or it says that it still works. */
  unsure: 'unknown' | 'works' | null;
  /** Her door takes "That was me" for the sessions that are named. Without it the answer counts for every new device there is. */
  names: boolean;
  /** Every opening with the password, the newest first. Null: her door doesn't keep them, or nobody knows yet. */
  openings: Opening[] | null;
  /** Older ones that nobody had answered for and that her door had no room for, since he last read that here. */
  dropped: number;
  /** All that her door has ever had no room for. It stands where what is open stands, always: there is a gap in what he can know. */
  droppedInAll: number;
  /** Her door knows the recovery code. Null: nobody has said yet. */
  codes: boolean | null;
  /** Her door lets the password be changed with the old one typed again, without a passkey. */
  changes: boolean;
  /** What he types beside a new one on a page that no passkey has opened: the password of now, or the recovery code. */
  proof: 'old' | 'recovery';
  /** He has just set a new one on a page that the old one had opened. */
  changed: boolean;
  /** He has just taken the password away on a page that it had opened. */
  removed: boolean;
  /** So many times in a row the list was asked for and didn't come, or couldn't be read. */
  unread: number;
  /** New devices that have opened her with the password, that he hasn't answered for in this browser, and that don't stand in the list as new: her door only counts them. */
  gone: number;
  /** What is being closed: a session, or `all`. */
  closing: string | null;
}

export interface PasswordDeps {
  ask: <T>(path: '/password' | '/sessions', body: Record<string, unknown>) => Promise<T>;
  /** Looks at her again, whole: she is open now. */
  opened: () => Promise<boolean>;
  /** Looks what `status` says now, also that she is locked. */
  look: () => Promise<void>;
  locked: () => void;
  /** Shows "What opens Novie", where a password is set. */
  show: () => void;
  name: () => string;
  now: () => number;
  /** The server's clock. */
  clock: () => number;
}

/** What became of his press. It stands until he presses again, also when a newer list has come: only then has he had time to read it. */
const OF_A_PRESS = new Set<unknown>(['through', 'still', 'more', 'some']);
export const LEAST = 12, MOST_SIGNS = 200;
const DEVICE = 'noevia.v2.novieTab.device', UNTIL = 'noevia.v2.novieTab.passwordUntil.', ANSWERED = 'noevia.v2.novieTab.signins.', HIDDEN = 'noevia.v2.novieTab.openings.';
/** How often the openings are fetched beside the looks at her when her door doesn't count them in `status`: nothing there says that a device it knows already was here. */
const EVERY = 60_000;
/** So many her door takes at once. */
const AT_ONCE = 50;
const A_DAY = 86_400_000;
const START: PasswordState = { codes: null, changes: false, proof: 'old', changed: false, can: null, asked: false, busy: false, why: null, ends: 0, ended: false, set: null, with: null, form: false, signs: 0, easy: null, said: null, list: null, listWhy: null, names: false, openings: null, dropped: 0, droppedInAll: 0, removed: false, unread: 0, gone: 0, unsure: null, closing: null };

/** So that her door knows a new device from one it has seen. It opens nothing and says nothing about him. */
export function deviceId(): string {
  const kept = safeLocal.get(DEVICE);
  if (kept && /^d_[A-Za-z0-9_-]{22}$/.test(kept)) return kept;
  const made = `d_${btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16)))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')}`;
  safeLocal.set(DEVICE, made);
  return made;
}
/** A hint while he types. What is really too easy, her door decides. */
export function easyToGuess(word: string): PasswordState['easy'] {
  const low = word.toLowerCase();
  if (low.length >= 4 && /^(.{1,4})\1+.{0,3}$/su.test(low)) return 'repeats';
  const rows = ['01234567890123456789', 'abcdefghijklmnopqrstuvwxyz', 'qwertyuiopasdfghjklzxcvbnm', 'qwertzuiopasdfghjklyxcvbnm'];
  return low.length >= 4 && rows.some((r) => r.includes(low) || [...r].reverse().join('').includes(low)) ? 'row' : null;
}
/** In this browser: how many of the new devices he has answered for, the highest count her door has said, and which of those he has answered for can still stand in the list as new. */
interface Answered { count: number; high: number; ids: string[]; /** How many there had been when her door began to keep the openings: only those are left to the count. */ base?: number }
function answeredOf(raw: string | null): Answered {
  try {
    const { count, high, ids, base } = JSON.parse(raw ?? '') as Partial<Answered>;
    if (Number.isInteger(count) && Number.isInteger(high) && Array.isArray(ids)) return { count: count!, high: high!, ids: ids.filter((id) => typeof id === 'string'), ...(Number.isInteger(base) ? { base } : {}) };
  } catch { /* nothing yet */ }
  return { count: 0, high: 0, ids: [] };
}
/** In this browser: its own openings, which are no news here; those he has read on a page that can't answer (one that a passkey has opened still asks for them); how many dropped ones he has read of. `n` rises when he has answered, so
 *  that another tab of this browser hears of it. */
interface Hidden { own: string[]; read: string[]; dropped: number; n: number }
function hiddenOf(raw: string | null): Hidden {
  try {
    const { own, read, dropped, n } = JSON.parse(raw ?? '') as Partial<Hidden>, words = (v: unknown[]) => v.filter((id): id is string => typeof id === 'string');
    if (Array.isArray(own) && Array.isArray(read) && Number.isInteger(dropped) && Number.isInteger(n)) return { own: words(own), read: words(read), dropped: dropped!, n: n! };
  } catch { /* nothing yet */ }
  return { own: [], read: [], dropped: 0, n: 0 };
}
const text = (v: unknown): string | null => (typeof v === 'string' && v.trim() ? v : null);
function sessionsOf(raw: unknown): Session[] | null {
  if (!Array.isArray(raw)) return null;
  const list = (raw as Record<string, unknown>[]).map((s): Session | null => {
    const session = text(s?.session), opened = text(s?.opened), last = text(s?.last);
    if (!session || !opened || !last || (s.with !== 'password' && s.with !== 'passkey')) return null;
    return { session, opened, last, with: s.with, here: s.here === true, name: text(s.name), from: text(s.from), new: s.new === true };
  });
  // One that can't be read would be one he doesn't see: then nobody can say what is open.
  return list.every((s) => s !== null) ? list : null;
}
/** As with the sessions: one that can't be read could be the one he has to see, so then there are none at all. `undefined`: her door doesn't keep them. */
function openingsOf(raw: unknown): Opening[] | null | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw)) return null;
  const all = (raw as Record<string, unknown>[]).map((o): Opening | null => {
    const session = text(o?.session), opened = text(o?.opened), { said } = o ?? {};
    if (!session || !opened || (said !== null && said !== 'me' && said !== 'not_me')) return null;
    return { session, opened, ended: text(o.ended), how: text(o.how), said, name: text(o.name), from: text(o.from), new: o.new === true };
  });
  return all.every((o) => o !== null) ? all : null;
}
/** What this session may close: with the password, only what the password has opened. */
export const mayClose = (state: Pick<PasswordState, 'with'>, s: Session): boolean => state.with === 'passkey' || s.with === 'password';

export class NoviePassword {
  private state = START;
  private readonly listeners = new Set<() => void>();
  private closed = false;
  /** What he types. Not in the state, so that nothing that is drawn or compared holds it. */
  private words: Record<Box, string> = { open: '', first: '', second: '', old: '' };
  /** She was open on this page. */
  private open = false;
  private session: string | null = null;
  /** The number of new devices her door had counted when the list was fetched last. */
  private signins = 0;
  private leaving = false;
  private looking = false;
  /** The list couldn't be fetched: the next look at her tries again. */
  private stale = false;
  /** Rises when she locks: what was asked before that says nothing any more. */
  private turn = 0;
  /** Requests for the list, by their number, and the newest that was answered. */
  private asked = 0;
  private heard = 0;
  /** The new devices of the last list there was. They stand there also while nobody can say what is open: a notice goes only when her door has said so. */
  private last: Session[] = [];
  /** Closed with "That wasn't me", and nobody has said yet that the password is gone. Written down only then: after a reload before that, the count tells of them again. */
  private judged: string[] = [];
  /** What the shown number of new devices reaches up to in her door's count. */
  private upTo = 0;

  private fetchedAt = -Infinity;
  /** How many openings her door had counted when the list was fetched last. */
  private counted = -1;
  /** What her door said last of the ones it had no room for. */
  private droppedThere = 0;

  constructor(private readonly userId: string, private readonly deps: PasswordDeps) {
    if (typeof window !== 'undefined') window.addEventListener('storage', this.elsewhere);
  }
  /** Another tab of this browser has counted or answered: this page's list is older than that. */
  private readonly elsewhere = (e: StorageEvent): void => { if (e.key === ANSWERED + this.userId || e.key === HIDDEN + this.userId) void this.list(); };

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): PasswordState => this.state;
  private set(next: Partial<PasswordState>): void {
    if (this.closed) return;
    this.state = { ...this.state, ...next };
    for (const fn of [...this.listeners]) fn();
  }

  // ── What he types ─────────────────────────────────────────────────────────────────────────

  typed(box: Box): string { return this.words[box]; }
  type(box: Box, word: string): void {
    this.words[box] = word;
    if (box === 'first') this.set({ signs: [...word].length, easy: easyToGuess(word) });
    if (this.state.why) this.set({ why: null });
  }
  private wipe(): void { this.words = { open: '', first: '', second: '', old: '' }; }

  /** Her page is there. Turning the phone can build it anew: then what he has typed stays. */
  here(): void { this.leaving = false; }
  /** Her page has gone. */
  left(): void {
    this.leaving = true;
    setTimeout(() => { if (this.leaving) this.away(); }, 0);
  }
  /** He has left it for good, or the browser puts the page away. */
  away = (): void => { this.wipe(); this.set({ asked: false, form: false, signs: 0, easy: null, why: null, said: null }); };

  /** A sign-out, another account. */
  close(): void { this.turn += 1; this.last = []; this.judged = []; if (typeof window !== 'undefined') window.removeEventListener('storage', this.elsewhere); this.wipe(); this.set(START); this.closed = true; safeLocal.remove(UNTIL + this.userId); }

  /** She is locked. Asked for again and again while the page is locked: only the first time after she was open is it news. */
  locked(): void {
    const until = Date.parse(safeLocal.get(UNTIL + this.userId) ?? ''), late = this.deps.clock() - until;
    const ended = late >= 0 && late < A_DAY;
    // Closed before its time, on whatever device: nobody says why, so nothing is said.
    if (!ended && !Number.isNaN(until)) safeLocal.remove(UNTIL + this.userId);
    if (this.open) {
      this.open = false;
      this.session = null;
      this.turn += 1;
      this.last = [];
      this.judged = [];
      this.stale = false;
      this.fetchedAt = -Infinity;
      this.counted = -1;
      this.signins = 0;
      this.wipe();
      this.set({ ...START, can: this.state.can, codes: this.state.codes, ended });
    } else if (ended !== this.state.ended) this.set({ ended });
  }

  // ── Opening her ───────────────────────────────────────────────────────────────────────────

  /** Asks once whether her door knows passwords. An older one doesn't, and then there is no box. */
  async look(): Promise<void> {
    if ((this.state.can !== null && (!this.state.can || this.state.codes !== null)) || this.looking || this.closed) return;
    this.looking = true;
    try {
      if (this.state.can === null) { const { can } = await this.deps.ask<{ can?: boolean }>('/password', { step: 'can' }); this.set({ can: can === true }); }
      // A door that answers this at all takes the recovery code, also when it can do nothing else of it just now.
      if (this.state.can) { const { does } = await this.deps.ask<{ does?: unknown }>('/password', { step: 'does' }); this.set({ codes: Array.isArray(does) }); }
    } catch { /* nobody knows: nothing is offered, and it is asked again */ }
    this.looking = false;
  }
  show = (asked = true): void => { if (!asked) this.words.open = ''; this.set({ asked, why: null }); };
  /** Her door counts the tries of every place together, so its pause holds here too (data/novie-fresh.ts). */
  waits = (seconds: number | null): void => { this.set({ ends: seconds ? this.deps.now() + seconds * 1000 : 0 }); };
  /** Her door takes no try just now. */
  paused(): boolean { return this.state.ends > this.deps.now(); }

  async enter(): Promise<void> {
    const password = this.words.open.normalize('NFC');
    if (!password || this.state.busy || this.paused()) return;
    if ([...password].length > MOST_SIGNS) { this.set({ why: { code: 'weak', weak: 'long' } }); return; }
    this.set({ busy: true, why: null });
    try {
      await this.deps.ask('/password', { step: 'open', password, device: deviceId(), name: (this.deps.name() || 'Browser').slice(0, 60) });
      this.wipe();
      const open = await this.deps.opened();
      // Taken, and still locked: the browser has not kept it.
      this.set({ busy: false, asked: !open, why: open ? null : { code: 'door_failed', weak: null } });
    } catch (e) { this.failed(e); }
  }
  /** The recovery code opens her as the password does. */
  openWith = async (recovery: string): Promise<void> => {
    await this.deps.ask('/password', { step: 'open', recovery, device: deviceId(), name: (this.deps.name() || 'Browser').slice(0, 60) });
    if (!await this.deps.opened()) throw { code: 'door_failed' }; // taken, and still locked: the browser has not kept it
  };
  private failed(e: unknown): void {
    const { code, retryAfter, weak } = this.whyOf(e);
    // Counted from the answer, so it is never shorter here than there.
    this.set({ busy: false, why: { code, weak }, ends: retryAfter ? this.deps.now() + retryAfter * 1000 : 0 });
  }
  private whyOf(e: unknown): { code: Code; retryAfter: number | null; weak: Weak | null } {
    const r = e as { code?: unknown; retryAfter?: number | null; weak?: string | null } | null, code = typeof r?.code === 'string' ? r.code as Code : 'lost';
    return { code, retryAfter: r?.retryAfter ?? null, weak: code !== 'weak' ? null : r?.weak === 'short' || r?.weak === 'long' || r?.weak === 'common' || r?.weak === 'leaked' || r?.weak === 'noevia' ? r.weak : 'any' };
  }

  // ── She is open ───────────────────────────────────────────────────────────────────────────

  /** What `status` says, with an unlock. */
  told(s: { password?: unknown; with?: unknown; session?: unknown; signins?: unknown; until?: unknown }): void {
    if (this.closed) return;
    const set = (s.password as { set?: unknown } | null | undefined)?.set, how = s.with === 'passkey' || s.with === 'password' ? s.with : null;
    const names = (s.password as { seen_names?: unknown } | null | undefined)?.seen_names === true, ever = (s.password as { opened?: unknown } | null | undefined)?.opened;
    const does = (s.password as { does?: unknown } | null | undefined)?.does, codes = Array.isArray(does), changes = codes && does.includes('change');
    const count = Number.isInteger(ever) ? ever as number : null;
    const first = !this.open, was = { with: this.state.with, session: this.session };
    this.open = true;
    this.words.open = '';
    if (typeof set !== 'boolean' || !how) { if (first || this.state.set !== null) { this.wipe(); this.set({ ...START, can: this.state.can }); } safeLocal.remove(UNTIL + this.userId); return; }
    this.session = text(s.session);
    if (how === 'password' && this.session) this.hide('own', [this.session]); // this very browser: no news here
    if (how === 'password' && typeof s.until === 'string') safeLocal.set(UNTIL + this.userId, s.until); else safeLocal.remove(UNTIL + this.userId);
    // Opened with something less by now, in another tab: what only a passkey may do goes.
    const less = this.state.form && how !== 'passkey' && !codes;
    if (less) this.wipe();
    if (first || less || set !== this.state.set || how !== this.state.with || names !== this.state.names || codes !== this.state.codes || changes !== this.state.changes) this.set({ codes, changes, proof: changes ? this.state.proof : 'recovery', ...(first ? { asked: false, busy: false, why: null, ends: 0, ended: false, removed: false, changed: false } : {}), ...(less ? { form: false, signs: 0, easy: null } : {}), can: true, set, with: how, names });
    // He has changed from the password to his passkey on this page: the session before that is nobody's any more.
    if (how === 'passkey' && was.with === 'password' && was.session && was.session !== this.session) { void this.step({ step: 'close', session: was.session }).catch(() => undefined); }
    const signins = typeof s.signins === 'number' ? s.signins : 0;
    // Her door counts from the start again (its file is a new one): then nobody has answered for any of these.
    if (signins < this.answered().high) this.answer({ count: 0, high: signins, ids: [] });
    // Her door's number rises with an opening. That one has ended, or that he has answered for it elsewhere, it doesn't say: so while something stands in the notice it is asked for by the clock too.
    // While something is being closed its own answer brings the list; one that was asked for beside it could be older and come later.
    if (this.state.closing) this.stale = true; else if (signins !== this.signins || this.stale || (names && (count === null ? this.deps.now() - this.fetchedAt >= EVERY : count !== this.counted)) || (names && this.waiting().length > 0 && this.deps.now() - this.fetchedAt >= EVERY)) void this.fetch(signins, count ?? this.counted);
    if (this.state.unsure) this.settle();
  }
  /** The Diary has a lock of its own, and a password doesn't open that. An older door knows only passkeys. */
  mayDiary(): boolean { return this.open && this.state.with !== 'password'; }

  /** Devices that have opened her with the password for the first time, until he has said that he knows them. Not this one. */
  news(): Session[] { return this.state.openings ? [] : this.fresh(); }
  /** Openings nobody has answered for, open or over. Not this browser's own, nor what he has read here on a page that can't answer. */
  waiting(): Opening[] {
    const { own, read } = this.hidden(), here = this.state.with === 'passkey' ? own : [...own, ...read];
    return this.state.openings?.filter((o) => !o.said && !here.includes(o.session)) ?? [];
  }
  private hidden(): Hidden { return hiddenOf(safeLocal.get(HIDDEN + this.userId)); }
  private hide(where: 'own' | 'read', sessions: string[], more: Partial<Hidden> = {}): void {
    const was = this.hidden(), fresh = sessions.filter((id) => !was[where].includes(id));
    if (fresh.length || Object.keys(more).length) safeLocal.set(HIDDEN + this.userId, JSON.stringify({ ...was, ...more, [where]: [...was[where], ...fresh].slice(-200) }));
  }
  /** He has answered for some, or read them: also how many were dropped until now. The other tabs hear of it. */
  private answeredHere(sessions: string[]): void { this.hide('read', sessions, { dropped: this.droppedThere, n: this.hidden().n + 1 }); this.set({ dropped: 0 }); }
  /** "OK, I know" on a page that the password has opened: that is no answer, and only this browser stops telling. */
  readHere(shown: string[]): void { this.answeredHere(shown); }

  private fresh(): Session[] { return this.state.list ? this.state.list.filter((s) => s.new && !s.here) : this.last; }

  // Her door counts each new device and never forgets that, but says nothing of one that isn't open any more. So whoever came and left at once is known by the count alone. Each
  // browser of his keeps for how many he has answered in it; what is left over is told until he says that he has read it, never less by itself.
  private answered(): Answered { return answeredOf(safeLocal.get(ANSWERED + this.userId)); }
  private answer(next: Answered): void { safeLocal.set(ANSWERED + this.userId, JSON.stringify(next)); }
  private answeredFor(sessions: string[]): void {
    if (this.state.openings) { this.answeredHere([]); this.tally(); return; } // her door keeps his answers
    const { count, high, ids } = this.answered(), fresh = sessions.filter((id) => !ids.includes(id));
    if (fresh.length) this.answer({ count: count + fresh.length, high, ids: [...ids, ...fresh].slice(-50) });
    this.tally();
  }
  /** Her door keeps the openings by now. The count is left with those that were there before it did. */
  private before(sure: boolean): void {
    let was = this.answered();
    if (was.base === undefined) {
      if (!sure) return;
      was = { ...was, high: Math.max(was.high, this.signins), base: Math.max(0, this.signins - this.state.openings!.filter((o) => o.new).length) };
      this.answer(was);
    }
    if (this.signins > was.high) { was = { ...was, high: this.signins }; this.answer(was); }
    const gone = Math.max(0, was.base! - was.count);
    this.upTo = was.count + gone;
    if (gone !== this.state.gone) this.set({ gone });
  }
  /** `sure`: the number and the list belong together. */
  private tally(sure = false): void {
    const { list } = this.state;
    if (!list) return; // what was left over stays
    if (this.state.openings) { this.before(sure); return; }
    const was = this.answered(), high = Math.max(was.high, this.signins), waits = list.filter((s) => s.new && !was.ids.includes(s.session)).length;
    if (high !== was.high) this.answer({ ...was, high });
    const gone = Math.max(0, this.signins - was.count - waits - this.judged.length);
    this.upTo = was.count + gone;
    if (gone !== this.state.gone) this.set({ gone });
  }
  /** He has read that they were there. Up to where this page has shown them, and never added to: another tab of this browser may have said the same already. */
  read(): void { const was = this.answered(); this.answer({ ...was, count: Math.max(was.count, this.upTo) }); this.tally(); }

  private async step(body: Record<string, unknown>): Promise<Session[]> {
    const { turn } = this, n = this.asked += 1;
    const got = await this.deps.ask<{ list?: unknown; openings?: unknown; openings_dropped?: unknown }>('/sessions', body), list = sessionsOf(got.list), openings = openingsOf(got.openings);
    if (turn !== this.turn) throw { code: 'not_now' };
    if (!list || openings === null) throw { code: 'door_failed' };
    if (n < this.heard) return list; // a newer one has been answered: this one could bring back what is closed
    this.heard = n;
    this.last = list.filter((s) => s.new && !s.here);
    this.droppedThere = openings && Number.isInteger(got.openings_dropped) ? got.openings_dropped as number : 0;
    this.set({ openings: openings ?? null, dropped: Math.max(0, this.droppedThere - this.hidden().dropped), droppedInAll: this.droppedThere });
    this.set({ list, listWhy: OF_A_PRESS.has(this.state.listWhy) ? this.state.listWhy : null });
    if (this.state.unread) this.set({ unread: 0 });
    // This very device is new to her door, and no news to him.
    if (!openings) this.answeredFor(list.filter((s) => s.here && s.new).map((s) => s.session));
    return list;
  }
  private async fetch(signins = this.signins, count = this.counted): Promise<void> {
    const { turn } = this, n = this.asked + 1;
    try {
      await this.step({ step: 'list' });
      this.signins = signins;
      this.counted = count;
      this.stale = false;
      this.fetchedAt = this.deps.now();
      this.tally(true);
    } catch (e) {
      if (turn !== this.turn || n < this.heard) return;
      const { code } = this.whyOf(e);
      this.stale = true;
      if (code === 'locked') { this.deps.locked(); return; }
      // An old list would say that something is open, or closed, which nobody knows now.
      this.set({ list: null, listWhy: OF_A_PRESS.has(this.state.listWhy) ? this.state.listWhy : code });
      this.set({ unread: this.state.unread + 1 });
    }
  }
  /** What is open now. */
  list = (): Promise<void> => (this.state.set === null || this.state.closing || this.closed ? Promise.resolve() : this.fetch());

  /** "Try again" beside it. */
  again = (): Promise<void> => { this.set({ listWhy: null }); return this.list(); };

  /** Ends one or several, each at her door, or says "That was me". True only when her door has said that it is so: in its answer or, when that didn't come, in its list. */
  private async end(which: string, bodies: Record<string, unknown>[]): Promise<boolean> {
    if (this.state.closing) return false;
    const { turn } = this;
    this.set({ closing: which, listWhy: null, said: null });
    let why: PasswordState['listWhy'] = null, done = 0;
    for (const body of bodies) {
      const named = body.sessions as string[] | undefined;
      /** Her record of it says more than the list: whether she has his answer, also for one that is over. */
      const unsaid = () => !!this.state.openings?.some((o) => (body.step === 'seen' ? !!named?.includes(o.session) && !o.said : body.step === 'not_me' && o.session === body.session && o.said !== 'not_me'));
      const undone = (list: Session[]) => (this.state.openings ? unsaid() : false) || list.some((s) => (body.step === 'seen' ? s.new && !s.here && (!named || named.includes(s.session)) : body.session ? s.session === body.session : s.here));
      try {
        if (undone(await this.step(body)) && body.step !== 'seen') why = 'still';
      } catch (e) {
        if (turn !== this.turn) return false;
        const { code } = this.whyOf(e);
        if (code === 'locked') { this.set({ closing: null }); this.deps.locked(); return false; }
        await this.fetch();
        if (turn !== this.turn) return false;
        const { list } = this.state, unknown = code === 'lost' || code === 'away' || code === 'door_failed' || code === 'update';
        if (!list) why = 'through'; else if (undone(list)) why = unknown ? 'through' : code === 'not_found' ? 'still' : code;
      }
      if (turn !== this.turn) return false;
      if (why) { if (done) why = which === 'known' ? 'away' : 'some'; break; } // the ones before it are closed
      done += 1;
    }
    this.set({ closing: null, ...(why ? { listWhy: why } : {}) });
    if (!why && this.state.list && !this.state.list.some((s) => s.here)) this.deps.locked();
    return !why;
  }
  async shut(session: string): Promise<void> { await this.end(session, [{ step: 'close', session }]); }
  /** The same from the notice: he has judged that one. */
  async shutNew(session: string): Promise<void> { if (await this.end(session, [{ step: 'close', session }])) this.answeredFor([session]); }
  async shutOthers(): Promise<void> {
    const others = this.state.list?.filter((s) => !s.here && mayClose(this.state, s)) ?? [];
    if (others.length) await this.end('others', others.map(({ session }) => ({ step: 'close', session })));
  }
  async shutAll(): Promise<void> { await this.end('all', [{ step: 'close_all' }]); }
  /** "That wasn't me": it is closed and the password is gone, and he sets a new one. Until `status` has said that it is gone, the page says that it doesn't know. */
  async notMe(session: string): Promise<void> {
    if (!(await this.end(session, [{ step: 'not_me', session }])) || !this.open) return;
    this.judged.push(session);
    this.tally();
    this.set({ unsure: 'unknown' });
    await this.check();
  }
  /** Whether the password is gone. */
  check = async (): Promise<void> => { await this.deps.look().catch(() => undefined); };
  /** The password with which they came opens nothing any more. */
  private sure(): void { const { judged } = this; this.judged = []; this.answeredFor(judged); this.set({ unsure: null }); }
  private settle(): void {
    if (this.state.with !== 'passkey') return;
    if (this.state.set) { this.set({ unsure: 'works' }); return; }
    this.sure();
    this.set({ said: 'closed', form: true, why: null });
    this.deps.show();
  }
  /** "That was me", on all his devices, for the ones he had before him. A door that takes no names clears the mark of every new device there is: so the list is fetched once more
   *  right before, and when somebody stands in it who wasn't shown, he is shown and nothing is said for him. */
  async known(shown: string[]): Promise<void> {
    if (this.state.closing) return;
    if (this.state.names) {
      const parts = Array.from({ length: Math.ceil(shown.length / AT_ONCE) }, (_, i) => ({ step: 'seen', sessions: shown.slice(i * AT_ONCE, (i + 1) * AT_ONCE) }));
      if (await this.end('known', parts)) this.answeredFor(shown);
      return;
    }
    const { turn } = this;
    this.set({ closing: 'known', listWhy: null, said: null });
    await this.fetch();
    if (turn !== this.turn) return;
    this.set({ closing: null });
    if (!this.state.list) { this.set({ listWhy: 'through' }); return; } // nobody can say who is there: nothing is said either
    if (this.news().some((s) => !shown.includes(s.session))) { this.set({ listWhy: 'more' }); return; }
    if (!this.news().length || await this.end('known', [{ step: 'seen' }])) this.answeredFor(shown);
  }

  // ── Setting it ────────────────────────────────────────────────────────────────────────────

  /** With a passkey, with the old one typed again where her door takes that, or with the recovery code. */
  mayChange(): boolean { return this.state.with === 'passkey' || (this.state.with === 'password' && this.state.codes === true); }
  /** The other of the two that he can type beside it. */
  prove = (proof: 'old' | 'recovery'): void => { this.words.old = ''; this.set({ proof, why: null }); };
  change = (form = true): void => { this.wipe(); this.set({ proof: this.state.changes ? 'old' : 'recovery', form: form && this.mayChange(), signs: 0, easy: null, why: null, said: null }); };
  async save(): Promise<void> {
    const { proof } = this.state, typed = this.state.with !== 'passkey', old = this.words.old.normalize('NFC');
    // Her door never pauses the recovery code.
    if (this.state.busy || !this.mayChange() || (this.paused() && !(typed && proof === 'recovery'))) return;
    const [first, second] = [this.words.first.normalize('NFC'), this.words.second.normalize('NFC')], signs = [...first].length;
    const weak = signs < LEAST ? 'short' : signs > MOST_SIGNS ? 'long' : null;
    if (weak) { this.set({ why: { code: 'weak', weak } }); return; }
    if (first !== second) { this.set({ why: { code: 'differ', weak: null } }); return; }
    if (typed && !old) { this.set({ why: { code: 'unproven', weak: null } }); return; }
    this.set({ busy: true, why: null, said: null });
    if (typed) this.words.old = ''; // it goes along once; whatever becomes of it, it is typed anew
    await this.keeps({ step: 'set', password: first, ...(typed ? { [proof]: old } : {}) }, true);
  }
  /** It only makes less open, so a page that the password has opened may do it too, where her door says so. */
  mayRemove(): boolean { return this.state.with === 'passkey' || (this.state.with === 'password' && this.state.names); }
  async remove(): Promise<void> {
    if (this.state.busy || !this.mayRemove()) return;
    this.set({ busy: true, why: null, said: null });
    await this.keeps({ step: 'remove' }, false);
  }
  private async keeps(body: Record<string, unknown>, want: boolean): Promise<void> {
    const { turn } = this;
    try {
      const { set } = await this.deps.ask<{ set?: unknown }>('/password', body);
      if (turn !== this.turn) return;
      if (set !== want) throw { code: 'door_failed' };
      this.wipe();
      // Everything the password had opened is closed, and this page is one of them.
      if (this.state.with === 'password') { this.deps.locked(); this.set(want ? { changed: true } : { removed: true }); return; }
      this.set({ busy: false, form: false, signs: 0, easy: null, set, said: want ? 'set' : 'removed' });
      this.sure();
      await this.fetch(); // what the old one had opened is closed
    } catch (e) {
      if (turn !== this.turn) return;
      this.failed(e);
      const { code } = this.whyOf(e);
      if (code === 'locked') { this.deps.locked(); return; }
      if (code !== 'lost' && code !== 'need_passkey') return;
      await this.deps.look().catch(() => undefined);
      // It was removed, and only the answer got lost. (Whether a new one was taken, nobody can see.)
      if (turn === this.turn && !want && this.state.set === false) { this.sure(); this.set({ why: null, said: 'removed' }); }
    }
  }
}
