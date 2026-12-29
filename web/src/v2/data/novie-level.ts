// How much Novie thinks (novie-tab.ts; server: rs/bins/noevia-server/src/novie_tab.rs, `choices` and `choose`). Everything here is what her door said last: which levels
// there are, which one is set, where that counts. What he pressed is never shown as set. A door that says nothing of it, or nothing that can be read, has nothing to choose.

export interface Level {
  now: string; list: string[];
  /** This talk only, or her everywhere. */
  holds: 'talk' | 'everywhere';
  /** After a change she reads the whole talk again once. */
  rereads: boolean;
}
export interface LevelState {
  /** Null: not known, or nothing to choose. */
  set: Level | null;
  /** His choice is on its way. */
  busy: boolean;
  /** `refused`: another one is set than he chose. `unknown`: no answer came, and what is shown is what was set before. */
  why: 'refused' | 'unknown' | null;
}
export interface LevelDeps {
  ask: (method: 'GET' | 'POST', path: string, body?: unknown) => Promise<unknown>;
  /** The unlock is over. */
  locked: () => void;
  /** The talk he sees: a level belongs to it. */
  talk: () => string | null;
  /** Another one is open by now. */
  moved: () => void;
}

const NOTHING: LevelState = { set: null, busy: false, why: null };
const text = (v: unknown): v is string => typeof v === 'string' && v !== '';
export function readLevel(answer: unknown): Level | null {
  const t = (answer as { thinking?: Record<string, unknown> | null } | null)?.thinking;
  if (!t || !text(t.now) || !Array.isArray(t.list) || !t.list.every(text) || (t.holds !== 'talk' && t.holds !== 'everywhere')) return null;
  return { now: t.now, list: [...new Set(t.list as string[])], holds: t.holds, rereads: t.rereads === true };
}
const codeOf = (e: unknown): string => { const { code } = (e ?? {}) as { code?: unknown }; return typeof code === 'string' ? code : 'lost'; };

export class NovieLevel {
  private state = NOTHING;
  private readonly listeners = new Set<() => void>();
  private closed = false;
  /** What was asked for before something newer no longer counts. */
  private turn = 0;
  /** The talk and the number of his choices for which `set` was asked: her door counts them, also those from another page. */
  private known: string | null = null;
  private going: Promise<void> | null = null;
  /** Something was to be asked while a choice was on its way. */
  private missed = false;

  constructor(private readonly deps: LevelDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): LevelState => this.state;
  private put(next: Partial<LevelState>): void {
    if (this.closed) return;
    this.state = { ...this.state, ...next };
    for (const fn of [...this.listeners]) fn();
  }

  /** What `status` says. Without the number her door has nothing to choose. */
  told(choice: unknown, talk: string | null): void {
    if (typeof choice !== 'number') { this.forget(); return; }
    const now = `${talk ?? ''} ${choice}`;
    if (now === this.known) return;
    this.known = now;
    void this.look();
  }
  /** Locked, or a door without it. */
  forget(): void { this.turn += 1; this.known = null; if (this.state.set || this.state.why) this.put({ set: null, why: null }); }
  close(): void { this.turn += 1; this.closed = true; this.state = NOTHING; }

  /** Asks what is set and what there is. While a choice is on its way it waits for that: another talk can be open by then, or another device have chosen. */
  async look(): Promise<void> {
    if (this.state.busy) { this.missed = true; return; }
    if (this.closed || this.known === null) return;
    const turn = this.turn += 1;
    try {
      const set = readLevel(await this.deps.ask('GET', '/choices'));
      if (turn === this.turn) this.put({ set });
    } catch (e) {
      if (turn !== this.turn) return;
      if (codeOf(e) === 'locked') this.deps.locked();
      else if (codeOf(e) === 'bad_request') this.put({ set: null });
      else this.known = null; // the next look at her asks again
    }
  }

  /** His press, and only that. What is shown afterwards is what her door answers. */
  choose(id: string): Promise<void> {
    if (this.closed || this.state.busy || !this.state.set) return Promise.resolve();
    this.going = this.carry(id).finally(() => { this.going = null; });
    return this.going;
  }
  private async carry(id: string): Promise<void> {
    const turn = this.turn += 1, here = () => turn === this.turn, talk = this.deps.talk();
    this.put({ busy: true, why: null });
    try {
      let set: Level | null = null, answered = false;
      try { set = readLevel(await this.deps.ask('POST', '/choose', { thinking: id, ...(talk ? { chat: talk } : {}) })); answered = true; } catch (e) {
        if (codeOf(e) === 'locked') { this.deps.locked(); return; }
        if (codeOf(e) === 'other_chat') { if (here()) this.put({ why: 'refused' }); this.known = null; this.deps.moved(); return; }
      }
      // Refused, or nobody knows whether it got there: her door says what is set.
      if (!set && here()) { try { set = readLevel(await this.deps.ask('GET', '/choices')); answered = true; } catch (e) { if (codeOf(e) === 'locked') { this.deps.locked(); return; } } }
      if (!here()) return;
      if (!answered) { this.known = null; this.put({ why: 'unknown' }); } else this.put({ set, why: set && set.now !== id ? 'refused' : null });
    } finally { this.put({ busy: false }); if (this.missed) { this.missed = false; void this.look(); } }
  }
  /** What was said about his last choice is read: the menu opens anew. */
  read(): void { if (this.state.why && !this.state.busy) this.put({ why: null }); }
  /** Until his choice is with her door: what he sends right after it is meant for the new level. Null when nothing is on its way. */
  settled(): Promise<void> | null { return this.going; }
}
