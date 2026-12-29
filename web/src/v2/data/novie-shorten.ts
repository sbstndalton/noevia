// Shortening the talk with Novie (server: novie_tab.rs, `shorten`): her own program sums up the older part, and she goes on with that and the newest lines. He keeps seeing all of it. It can take
// minutes, goes on without this page, and nothing ends it. `status` says whether it is offered and whether it is under way, also when another page of his began it.

export type ShortWhy = 'busy' | 'away' | 'nothing' | 'failed';
export interface ShortState {
  can: boolean;
  running: boolean;
  /** How the last one ended. `over`: it ended without this page hearing how. */
  said: 'done' | 'nothing' | 'over' | null;
  why: ShortWhy | null;
}
export interface ShortDeps {
  /** Her line, to its end. An error throws with its `code`. */
  line: (path: string, body: unknown, tell: (e: Record<string, unknown>) => void) => Promise<void>;
  /** Why nothing may begin now. */
  busy: () => boolean;
  /** Asks her door how things stand. */
  look: () => Promise<void>;
  locked: () => void;
}
const NOTHING: ShortState = { can: false, running: false, said: null, why: null };

export class NovieShorten {
  private state = NOTHING;
  private readonly listeners = new Set<() => void>();
  private turn = 0;
  private own = false;
  constructor(private readonly deps: ShortDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): ShortState => this.state;
  private put(next: Partial<ShortState>): void {
    const to = { ...this.state, ...next };
    if ((Object.keys(to) as (keyof ShortState)[]).every((k) => to[k] === this.state[k])) return;
    this.state = to;
    for (const fn of [...this.listeners]) fn();
  }

  /** What `status` says. While this page reads the line itself, the line knows better. */
  told(can: unknown, running: unknown): void {
    if (this.own) return;
    const now = running === true;
    this.put({ can: can === true, running: now, ...(this.state.running && !now ? { said: 'over', why: null } : {}) });
  }
  /** Locked, or another talk. */
  forget(): void { this.turn += 1; this.own = false; this.put(NOTHING); }
  /** He has read how it ended. */
  read(): void { this.put({ said: null, why: null }); }

  /** His second press. */
  async go(): Promise<void> {
    if (this.state.running || !this.state.can) return;
    if (this.deps.busy()) { this.put({ why: 'busy', said: null }); return; }
    const turn = this.turn, here = () => turn === this.turn;
    this.own = true;
    this.put({ running: true, said: null, why: null });
    let said: ShortState['said'] = null, code: string | null = null;
    try { await this.deps.line('/shorten', {}, (e) => { if (e.event === 'shortened') said = e.result === 'done' ? 'done' : 'nothing'; }); } catch (e) { const c = (e as { code?: unknown } | null)?.code; code = typeof c === 'string' ? c : 'lost'; }
    if (!here()) return;
    this.own = false;
    if (said) this.put({ running: false, said });
    else if (code === 'locked') { this.deps.locked(); return; }
    // The line broke, or nobody knows: it may go on, and `status` says so.
    else if (code !== null && code !== 'lost' && code !== 'update' && code !== 'unknown_outcome') this.put({ running: false, why: code === 'busy' || code === 'away' || code === 'nothing' ? code : 'failed' });
    await this.deps.look();
  }
}
