// Her recovery code: made with one touch of his passkey, said by her door once, and shown once, for him to keep on paper (surfaces/RecoveryCode.tsx). It opens her when no passkey works and the
// password is forgotten, so whoever reads it is in.
//
// It is held here while it is shown and nowhere else: not in the state that is drawn from and compared, in no store, address or log. Whatever takes him away from it ends it. Then only the
// fact is kept that he hasn't said that he has it, in this browser, so that the page can tell him plainly; never the code.
import { safeLocal } from '../../shared/safe-storage';
import type { Code } from './novie-tab';

export interface RecoveryState {
  /** Whether her door has one. Null: locked, opened with the password, or a door that doesn't know them. */
  has: boolean | null;
  /** The code stands there now. */
  shown: boolean;
  /** One was shown in this browser, and he has left it without a word. */
  left: boolean;
  /** The answer with the code didn't come: the old one may be over, and nobody has seen the new one. */
  lost: boolean;
  busy: boolean;
  why: Code | null;
}
export interface RecoveryDeps {
  ask: <T>(path: '/password', body: Record<string, unknown>) => Promise<T>;
  touch: (begin: () => Promise<{ challenge_id: string; options: unknown }>) => Promise<{ challenge_id: string; credential: unknown }>;
  locked: () => void;
}
const LEFT = 'noevia.v2.novieTab.recoveryLeft.';
/** After these her door may have made it all the same. */
const UNKNOWN = new Set<Code>(['lost', 'away', 'door_failed', 'update']);

export class Recovery {
  private state: RecoveryState;
  private readonly listeners = new Set<() => void>();
  private held = '';
  /** Rises when she locks: an answer to what was asked before that is shown to nobody. */
  private turn = 0;
  constructor(private readonly userId: string, private readonly deps: RecoveryDeps) {
    this.state = { has: null, shown: false, left: safeLocal.get(LEFT + userId) === '1', lost: false, busy: false, why: null };
  }
  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): RecoveryState => this.state;
  private set(next: Partial<RecoveryState>): void { this.state = { ...this.state, ...next }; for (const fn of [...this.listeners]) fn(); }
  private remember(left: boolean): void { if (left) safeLocal.set(LEFT + this.userId, '1'); else safeLocal.remove(LEFT + this.userId); }

  /** What `status` says, with an unlock. */
  told(s: { password?: unknown; with?: unknown }): void {
    const said = (s.password as { recovery?: unknown } | null | undefined)?.recovery, has = s.with === 'passkey' && typeof said === 'boolean' ? said : null;
    if (has !== this.state.has) this.set({ has });
  }
  /** The code, while it is shown. */
  code = (): string => this.held;

  /** One touch for exactly this. The old one is over as soon as her door has made it. */
  async make(): Promise<void> {
    if (this.state.busy || this.state.has === null) return;
    const { turn } = this;
    this.leave();
    this.set({ busy: true, why: null, lost: false });
    let asked = false;
    try {
      const touch = await this.deps.touch(() => this.deps.ask('/password', { step: 'code_begin' }));
      if (turn !== this.turn) return;
      asked = true;
      const { code } = await this.deps.ask<{ code?: unknown }>('/password', { step: 'code', ...touch });
      if (typeof code !== 'string' || !code) throw { code: 'door_failed' };
      this.remember(true); // until he says that he has it
      if (turn !== this.turn) { this.set({ busy: false, left: true }); return; } // she has locked meanwhile: nobody has seen it
      this.held = code;
      this.set({ busy: false, shown: true, left: false, has: true });
    } catch (e) {
      const why = typeof (e as { code?: unknown } | null)?.code === 'string' ? (e as { code: Code }).code : 'lost', lost = asked && UNKNOWN.has(why);
      this.set({ busy: false, why: lost ? null : why, lost });
      if (why === 'locked' && turn === this.turn) this.deps.locked();
    }
  }
  /** "I have written it down." */
  written = (): void => { this.held = ''; this.remember(false); this.set({ shown: false, left: false, lost: false, why: null }); };
  /** The window was closed, another page, the browser puts this one away: it isn't shown again. */
  leave = (): void => { if (!this.state.shown) return; this.held = ''; this.set({ shown: false, left: true }); };
  locked(): void { this.turn += 1; this.leave(); this.set({ has: null, busy: false, why: null, lost: false }); }
  /** A sign-out. What was left stays known in this browser, for this account. */
  close(): void { this.turn += 1; this.held = ''; this.set({ has: null, shown: false, busy: false }); }
}
