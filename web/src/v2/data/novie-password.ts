// A password for Novie's page, for where no passkey works, and the list of what is open (server: rs/bins/noevia-server/src/novie_tab/password.rs, docs/novie-tab.md). It
// belongs to the talk (novie-tab.ts), which hands it the way to the server and what `status` says.
//
// What he types is in this object and in the box it stands in, nowhere else: not in what the page draws from, in no storage, no address. It stays when the phone is turned, and is
// gone when he leaves the page, when she locks, and as soon as it was used. Her door keeps it, counts the tries and sets the pauses. This page shows what it says and no more:
// "wrong" is the same whether another password is set or none.
import { safeLocal } from '../../shared/safe-storage';
import type { Code } from './novie-tab';

/** Why her door, or our server for `noevia`, doesn't take a password. */
export type Weak = 'short' | 'long' | 'common' | 'noevia' | 'any';
export interface PasswordWhy { code: Code | 'differ'; weak: Weak | null }
/** One open session, as her door says it. `name` and `from` are what a device or the server called it. */
export interface Session { session: string; with: 'passkey' | 'password'; here: boolean; opened: string; last: string; name: string | null; from: string | null; new: boolean }
export type Box = 'open' | 'first' | 'second';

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
  listWhy: Code | 'still' | 'more' | null;
  /** Her door takes "That was me" for the sessions that are named. Without it the answer counts for every new device there is. */
  names: boolean;
  /** What is being closed: a session, or `all`. */
  closing: string | null;
}

export interface PasswordDeps {
  ask: <T>(path: '/password' | '/sessions', body: Record<string, unknown>) => Promise<T>;
  /** Looks at her again, whole: she is open now. */
  opened: () => Promise<boolean>;
  /** Looks what `status` says now. */
  look: () => Promise<void>;
  locked: () => void;
  /** Shows "What opens Novie", where a password is set. */
  show: () => void;
  name: () => string;
  now: () => number;
  /** The server's clock. */
  clock: () => number;
}

export const LEAST = 12, MOST_SIGNS = 200;
const DEVICE = 'noevia.v2.novieTab.device', UNTIL = 'noevia.v2.novieTab.passwordUntil.';
const A_DAY = 86_400_000;
const START: PasswordState = { can: null, asked: false, busy: false, why: null, ends: 0, ended: false, set: null, with: null, form: false, signs: 0, easy: null, said: null, list: null, listWhy: null, names: false, closing: null };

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
/** What this session may close: with the password, only what the password has opened. */
export const mayClose = (state: Pick<PasswordState, 'with'>, s: Session): boolean => state.with === 'passkey' || s.with === 'password';

export class NoviePassword {
  private state = START;
  private readonly listeners = new Set<() => void>();
  private closed = false;
  /** What he types. Not in the state, so that nothing that is drawn or compared holds it. */
  private words: Record<Box, string> = { open: '', first: '', second: '' };
  /** She was open on this page. */
  private open = false;
  private session: string | null = null;
  /** The number of new devices her door had counted when the list was fetched last. */
  private signins = 0;
  private leaving = false;
  private looking = false;

  constructor(private readonly userId: string, private readonly deps: PasswordDeps) {}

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
  private wipe(): void { this.words = { open: '', first: '', second: '' }; }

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
  close(): void { this.wipe(); this.set(START); this.closed = true; safeLocal.remove(UNTIL + this.userId); }

  /** She is locked. Asked for again and again while the page is locked: only the first time after she was open is it news. */
  locked(): void {
    const until = Date.parse(safeLocal.get(UNTIL + this.userId) ?? ''), late = this.deps.clock() - until;
    const ended = late >= 0 && late < A_DAY;
    // Closed before its time, on whatever device: nobody says why, so nothing is said.
    if (!ended && !Number.isNaN(until)) safeLocal.remove(UNTIL + this.userId);
    if (this.open) {
      this.open = false;
      this.session = null;
      this.signins = 0;
      this.wipe();
      this.set({ ...START, can: this.state.can, ended });
    } else if (ended !== this.state.ended) this.set({ ended });
  }

  // ── Opening her ───────────────────────────────────────────────────────────────────────────

  /** Asks once whether her door knows passwords. An older one doesn't, and then there is no box. */
  async look(): Promise<void> {
    if (this.state.can !== null || this.looking || this.closed) return;
    this.looking = true;
    try { const { can } = await this.deps.ask<{ can?: boolean }>('/password', { step: 'can' }); this.set({ can: can === true }); } catch { /* nobody knows: nothing is offered, and it is asked again */ }
    this.looking = false;
  }
  show = (asked = true): void => { if (!asked) this.words.open = ''; this.set({ asked, why: null }); };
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
  private failed(e: unknown): void {
    const { code, retryAfter, weak } = this.whyOf(e);
    // Counted from the answer, so it is never shorter here than there.
    this.set({ busy: false, why: { code, weak }, ends: retryAfter ? this.deps.now() + retryAfter * 1000 : 0 });
  }
  private whyOf(e: unknown): { code: Code; retryAfter: number | null; weak: Weak | null } {
    const r = e as { code?: unknown; retryAfter?: number | null; weak?: string | null } | null, code = typeof r?.code === 'string' ? r.code as Code : 'lost';
    return { code, retryAfter: r?.retryAfter ?? null, weak: code !== 'weak' ? null : r?.weak === 'short' || r?.weak === 'long' || r?.weak === 'common' || r?.weak === 'noevia' ? r.weak : 'any' };
  }

  // ── She is open ───────────────────────────────────────────────────────────────────────────

  /** What `status` says, with an unlock. */
  told(s: { password?: unknown; with?: unknown; session?: unknown; signins?: unknown; until?: unknown }): void {
    if (this.closed) return;
    const set = (s.password as { set?: unknown } | null | undefined)?.set, how = s.with === 'passkey' || s.with === 'password' ? s.with : null;
    const names = (s.password as { seen_names?: unknown } | null | undefined)?.seen_names === true;
    const first = !this.open, was = { with: this.state.with, session: this.session };
    this.open = true;
    this.words.open = '';
    if (typeof set !== 'boolean' || !how) { if (first || this.state.set !== null) { this.wipe(); this.set({ ...START, can: this.state.can }); } safeLocal.remove(UNTIL + this.userId); return; }
    this.session = text(s.session);
    if (how === 'password' && typeof s.until === 'string') safeLocal.set(UNTIL + this.userId, s.until); else safeLocal.remove(UNTIL + this.userId);
    // Opened with something less by now, in another tab: what only a passkey may do goes.
    const less = this.state.form && how !== 'passkey';
    if (less) this.wipe();
    if (first || less || set !== this.state.set || how !== this.state.with || names !== this.state.names) this.set({ ...(first ? { asked: false, busy: false, why: null, ends: 0, ended: false } : {}), ...(less ? { form: false, signs: 0, easy: null } : {}), can: true, set, with: how, names });
    // He has changed from the password to his passkey on this page: the session before that is nobody's any more.
    if (how === 'passkey' && was.with === 'password' && was.session && was.session !== this.session) { void this.step({ step: 'close', session: was.session }).catch(() => undefined); }
    const signins = typeof s.signins === 'number' ? s.signins : 0;
    if (signins !== this.signins) void this.fetch(signins);
  }
  /** The Diary has a lock of its own, and a password doesn't open that. An older door knows only passkeys. */
  mayDiary(): boolean { return this.open && this.state.with !== 'password'; }

  /** Devices that have opened her with the password for the first time, until he has said that he knows them. Not this one. */
  news(): Session[] { return this.state.list?.filter((s) => s.new && !s.here) ?? []; }

  private async step(body: Record<string, unknown>): Promise<Session[]> {
    const list = sessionsOf((await this.deps.ask<{ list?: unknown }>('/sessions', body)).list);
    if (!list) throw { code: 'door_failed' };
    this.set({ list, listWhy: null });
    return list;
  }
  private async fetch(signins = this.signins): Promise<void> {
    try { await this.step({ step: 'list' }); this.signins = signins; } catch (e) {
      const { code } = this.whyOf(e);
      if (code === 'locked') { this.deps.locked(); return; }
      // An old list would say that something is open, or closed, which nobody knows now.
      this.set({ list: null, listWhy: code });
    }
  }
  /** What is open now. */
  list = (): Promise<void> => (this.state.set === null || this.state.closing || this.closed ? Promise.resolve() : this.fetch());

  /** Ends one or several, each at her door. Only what her list no longer has is closed. */
  private async end(which: string, bodies: Record<string, unknown>[]): Promise<boolean> {
    if (this.state.closing) return false;
    this.set({ closing: which, listWhy: null, said: null });
    let good = true;
    try {
      let list: Session[] = [];
      for (const body of bodies) {
        list = await this.step(body);
        if (body.session && list.some((s) => s.session === body.session)) { good = false; this.set({ listWhy: 'still' }); }
      }
      this.set({ closing: null });
      if (!list.some((s) => s.here)) this.deps.locked();
    } catch (e) {
      good = false;
      this.set({ closing: null });
      const { code } = this.whyOf(e);
      if (code === 'locked') { this.deps.locked(); return false; }
      // Over already, or nobody knows: her list says which.
      await this.fetch();
      if (code !== 'not_found' && code !== 'lost') this.set({ listWhy: code });
    }
    return good;
  }
  async shut(session: string): Promise<void> { await this.end(session, [{ step: 'close', session }]); }
  async shutOthers(): Promise<void> {
    const others = this.state.list?.filter((s) => !s.here && mayClose(this.state, s)) ?? [];
    if (others.length) await this.end('others', others.map(({ session }) => ({ step: 'close', session })));
  }
  async shutAll(): Promise<void> { await this.end('all', [{ step: 'close_all' }]); }
  /** "That wasn't me": it is closed and the password is gone, and he sets a new one. */
  async notMe(session: string): Promise<void> {
    if (!(await this.end(session, [{ step: 'not_me', session }]))) return;
    await this.deps.look().catch(() => undefined);
    // Only when her door says so itself.
    if (this.state.set === false && this.state.with === 'passkey') { this.set({ said: 'closed', form: true, why: null }); this.deps.show(); }
  }
  /** "That was me", on all his devices, for the ones he had before him. A door that takes no names clears the mark of every new device there is: so the list is fetched once more
   *  right before, and when somebody stands in it who wasn't shown, he is shown and nothing is said for him. */
  async known(shown: string[]): Promise<void> {
    if (this.state.closing) return;
    if (this.state.names) { await this.end('known', [{ step: 'seen', sessions: shown }]); return; }
    this.set({ closing: 'known', listWhy: null, said: null });
    await this.fetch();
    this.set({ closing: null });
    if (!this.state.list) return; // nobody can say who is there: nothing is said either
    if (this.news().some((s) => !shown.includes(s.session))) { this.set({ listWhy: 'more' }); return; }
    if (this.news().length) await this.end('known', [{ step: 'seen' }]);
  }

  // ── Setting it ────────────────────────────────────────────────────────────────────────────

  change = (form = true): void => { this.wipe(); this.set({ form: form && this.state.with === 'passkey', signs: 0, easy: null, why: null, said: null }); };
  async save(): Promise<void> {
    if (this.state.busy || this.state.with !== 'passkey' || this.paused()) return;
    const [first, second] = [this.words.first.normalize('NFC'), this.words.second.normalize('NFC')], signs = [...first].length;
    const weak = signs < LEAST ? 'short' : signs > MOST_SIGNS ? 'long' : null;
    if (weak) { this.set({ why: { code: 'weak', weak } }); return; }
    if (first !== second) { this.set({ why: { code: 'differ', weak: null } }); return; }
    this.set({ busy: true, why: null, said: null });
    await this.keeps({ step: 'set', password: first }, true);
  }
  async remove(): Promise<void> {
    if (this.state.busy || this.state.with !== 'passkey') return;
    this.set({ busy: true, why: null, said: null });
    await this.keeps({ step: 'remove' }, false);
  }
  private async keeps(body: Record<string, unknown>, want: boolean): Promise<void> {
    try {
      const { set } = await this.deps.ask<{ set?: unknown }>('/password', body);
      if (set !== want) throw { code: 'door_failed' };
      this.wipe();
      this.set({ busy: false, form: false, signs: 0, easy: null, set, said: want ? 'set' : 'removed' });
      await this.fetch(); // what the old one had opened is closed
    } catch (e) {
      this.failed(e);
      const { code } = this.whyOf(e);
      if (code === 'locked') this.deps.locked(); else if (code === 'lost' || code === 'need_passkey') await this.deps.look().catch(() => undefined);
    }
  }
}
