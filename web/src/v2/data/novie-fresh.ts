// "Type it fresh": where one touch of a passkey answers for one thing, her password (or the recovery code) can be typed for exactly that thing (surfaces/FreshPassword.tsx).
// Nothing is remembered: every press goes out with the word in the same request, and the word is gone from here the moment it does. So there is no "typed a moment ago" that
// could be used for something else. Her door checks it, counts the tries and sets the pauses; this file only waits as long as the door says.
import { MOST_SIGNS } from './novie-password';
import type { Code } from './novie-tab';

/** What the word is for. `open`: her lock screen, which has a box of its own for the password. A lasting key is let in only by a passkey or the recovery code, never by the password. */
export type FreshFor = 'open' | 'once' | 'diary' | 'forget' | 'known' | 'computer' | 'key';
export type FreshKind = 'password' | 'code';
export const takesPassword = (what: FreshFor): boolean => what !== 'key' && what !== 'open';

export interface FreshState {
  /** The box that is there: what for, which one of those (a question, a day), and what is typed into it. One at a time on the whole page. */
  at: { what: FreshFor; of: string; kind: FreshKind } | null;
  busy: boolean;
  /** `long`: it can't be any password of hers. */
  why: Code | 'long' | null;
}
export interface FreshDeps {
  /** Until when her door looks at no try, on this device's clock. One for all places: her door counts them together. */
  ends: () => number;
  pause: (seconds: number | null) => void;
  now: () => number;
  later: (fn: () => void, ms: number) => () => void;
  /** Looks at her again: after a broken line only she knows what became of it. */
  look: () => Promise<void>;
  locked: () => void;
}
/** So long a box may stand with nothing typed into it. */
export const UNUSED_MS = 120_000;
/** After these nobody here knows whether it was done. */
const UNKNOWN = new Set<Code>(['lost', 'away', 'door_failed', 'update']);
const START: FreshState = { at: null, busy: false, why: null };

export class Fresh {
  private state = START;
  private readonly listeners = new Set<() => void>();
  /** What he types. Not in the state, so that nothing that is drawn or compared holds it. */
  private word = '';
  /** Rises when the box goes: an answer to what was sent from it says nothing to the next one. */
  private turn = 0;
  private stop: (() => void) | null = null;
  constructor(private readonly deps: FreshDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): FreshState => this.state;
  private set(next: Partial<FreshState>): void { this.state = { ...this.state, ...next }; this.tell(); }
  private tell(): void { for (const fn of [...this.listeners]) fn(); }

  open(what: FreshFor, of: string, kind: FreshKind = 'password'): void {
    if (kind === 'password' && !takesPassword(what)) return;
    this.close();
    this.set({ at: { what, of, kind } });
    this.waits();
  }
  /** Cancelled, another page, a lock, a sign-out, or it is done. */
  close = (): void => {
    this.word = '';
    this.turn += 1;
    this.stop?.();
    this.stop = null;
    if (this.state !== START) { this.state = START; this.tell(); }
  };
  /** Its place is drawn for this one now. A box that was for another one goes, with what was typed. */
  only(what: FreshFor, of: string): void { const { at } = this.state; if (at?.what === what && at.of !== of) this.close(); }
  /** She is locked, and says so again with every look: only the box for opening her stays. */
  locked(): void { if (this.state.at?.what !== 'open') this.close(); }
  /** Its place is no longer there. */
  left(what: FreshFor): void { if (this.state.at?.what === what) this.close(); }
  private waits(): void { this.stop?.(); this.stop = this.deps.later(this.close, UNUSED_MS); }

  typed = (): string => this.word;
  type = (_box: 'fresh', word: string): void => {
    if (!this.state.at || this.state.busy) return;
    this.word = word;
    this.waits();
    if (this.state.why) this.set({ why: null });
  };
  /** Her door never pauses the recovery code: nobody can guess it, and nobody can lock him out of it. */
  paused(): boolean { return this.state.at?.kind !== 'code' && this.deps.ends() > this.deps.now(); }

  /** Sends it with the one thing it is for. True only when `send` has come back, and that it does only when her door has said that it is done. */
  async enter(send: (word: string, kind: FreshKind) => Promise<void>): Promise<boolean> {
    const { at, busy } = this.state, word = this.word.normalize('NFC');
    if (!at || busy || !word || this.paused()) return false;
    if ([...word].length > MOST_SIGNS) { this.set({ why: 'long' }); return false; }
    const { turn } = this;
    this.word = ''; // whatever becomes of it, it is typed anew
    this.stop?.();
    this.set({ busy: true, why: null });
    try {
      await send(word, at.kind);
      if (at.kind === 'code') this.deps.pause(null); // with it her door forgets the wrong tries
      if (turn === this.turn) this.close();
      return true;
    } catch (e) {
      const r = e as { code?: unknown; retryAfter?: number | null } | null, code = typeof r?.code === 'string' ? r.code as Code : 'lost';
      if (at.kind === 'password' && (code === 'wrong' || code === 'too_many')) this.deps.pause(r?.retryAfter ?? null); // it counts for every place, also when this box has gone
      if (turn !== this.turn) return false;
      if (code === 'locked') { this.close(); this.deps.locked(); return false; }
      this.set({ busy: false, why: UNKNOWN.has(code) ? 'lost' : code });
      this.waits();
      // It isn't sent again by itself: her page looks what became of it.
      if (UNKNOWN.has(code)) await this.deps.look().catch(() => undefined);
      return false;
    }
  }
}
