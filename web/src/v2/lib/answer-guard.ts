// When a press on an answer counts (Security, Dec 24, 2026). A question can come up under a thumb that was about to send, and a button can slide under it: a press
// counts only on a button that has stood still in its place for a while. The clock starts again whenever a button that allows appears, moves or comes to life.
// Decline waits only when it appears: it must work also on a page that keeps moving. No DOM, so the rule can be tested by itself.

export type AnswerKind = 'decline' | 'once' | 'always';
/** Where a button stands, or null while it isn't there. */
export type Place = { x: number; y: number; w: number; h: number } | null;

/** How long, in milliseconds. The lasting answer waits twice as long: where it stands, another button may have stood a moment before. Tests shorten it. */
export const ARM = { ms: 500, always: 1000 };
/** Less than this is a rounded pixel, not a move. */
const STILL = 1.5;

export class AnswerGuard {
  private readonly stands = new Map<AnswerKind, { at: NonNullable<Place>; on: boolean; since: number }>();
  constructor(private readonly now: () => number = () => performance.now()) {}

  /** Another question: every button is a new one. */
  reset(): void { this.stands.clear(); }

  /** Tells where a button stands now and whether it can be pressed. Called often, and once more at the press itself, so that no move is missed. */
  see(kind: AnswerKind, at: Place, on = true): void {
    if (!at) { this.stands.delete(kind); return; }
    const was = this.stands.get(kind);
    const moved = !!was && [at.x - was.at.x, at.y - was.at.y, at.w - was.at.w, at.h - was.at.h].some((d) => Math.abs(d) > STILL);
    const anew = !was || (kind !== 'decline' && (moved || (on && !was.on)));
    // A slow slide counts too: the place is only taken over when the clock starts again.
    this.stands.set(kind, anew ? { at, on, since: this.now() } : { at: kind === 'decline' ? at : was.at, on, since: was.since });
  }

  /** Whether a press on it counts now. */
  counts(kind: AnswerKind): boolean {
    const it = this.stands.get(kind);
    return !!it && it.on && this.now() - it.since >= (kind === 'always' ? ARM.always : ARM.ms);
  }
}
