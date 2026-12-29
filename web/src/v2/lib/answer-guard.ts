// When a press on an answer counts (Security, Dec 24, 2026). A question can come up under a thumb that was about to send, and a button can slide under it: a press
// counts only on a button that has stood still in its place for a while. The clock starts again whenever a button that allows appears, moves or comes to life.
// Decline waits only when it appears: it must work also on a page that keeps moving. No DOM, so the rule can be tested by itself.

export type AnswerKind = 'decline' | 'once' | 'always';
/** Where a button stands, or null while it isn't there. */
export type Place = { x: number; y: number; w: number; h: number } | null;

/** How long, in milliseconds. Tests shorten it. */
export const ARM = { ms: 500 };
/** The lasting answer waits twice as long: where it stands, another button may have stood a moment before. */
const waits = (kind: AnswerKind): number => (kind === 'always' ? 2 * ARM.ms : ARM.ms);
/** Less than this is a rounded pixel, not a move. */
const STILL = 1.5;

/** How long ago a press was made, by its own time: a page that hangs hears it late. A browser may count that time from 1970 instead of from the opening of the page. One that says nothing
 *  usable is taken as just now, as if it had said nothing: a wrong clock must not make a button deaf for good. */
export function pressedAgo(stamp: number, now: number, wall: number): number {
  const usable = (ago: number) => ago >= -5 && ago < 60_000;
  if (!(stamp > 0)) return 0;
  return Math.max(0, usable(now - stamp) ? now - stamp : usable(wall - stamp) ? wall - stamp : 0);
}

export class AnswerGuard {
  private at: Place = null;
  private on = false;
  private since = 0;
  constructor(private readonly kind: AnswerKind, private readonly now: () => number = () => performance.now()) {}

  /** Another question: the button is a new one. */
  reset(): void { this.at = null; }

  /** Tells where the button stands now and whether it can be pressed. Called often, and once more at the press itself, so that no move is missed. */
  see(at: Place, on = true): void {
    const was = this.at;
    if (!at) { this.at = null; return; }
    const moved = !!was && [at.x - was.x, at.y - was.y, at.w - was.w, at.h - was.h].some((d) => Math.abs(d) > STILL);
    // A slow slide counts too: the place is only taken over when the clock starts again.
    if (!was || (this.kind !== 'decline' && (moved || (on && !this.on)))) { this.at = at; this.since = this.now(); }
    this.on = on;
  }

  /** Whether a press counts that was made so many milliseconds ago. */
  counts(ago = 0): boolean { return !!this.at && this.on && this.now() - ago - this.since >= waits(this.kind); }
}
