// NOT USED, and kept on purpose: he liked this moon. It rests since Dec 29, 2026, because the dust now stands in a band of sky above the words (dust-world.ts, Page) and the
// message box is outside of it. Perhaps it comes back as a small drawing of its own at the box. Its tests go on (tests/client/v2-dust-seat.test.cjs).
//
// The moon takes a seat: when a talk has rested for ten minutes while its page is open, the moon goes back behind the planet, comes out on the other side and sits down
// on the writing box. With the next message it gets up and goes home the same way (drawing: hub design/glow-2026-12-24, round3/whimsy-2.png).
import { chatPlace, clamp, mix, type Grains, type Sky } from '../dust-world';
import { calm, type Calm } from './whimsy';

export const RESTED_MS = 10 * 60_000;

/** Times are this device's clock, in milliseconds. */
export interface Talk extends Calm {
  readonly messages: number;
  /** When the newest message came or went. */
  readonly last: number;
  /** When this chat was opened on this page: an old talk doesn't greet him with a moon that already sits. */
  readonly opened: number;
  /** 1 while an answer is being written: that isn't rest, however long it takes. */
  readonly writing: number;
}

/** Whether the moon sits now, and when to look again. */
export function seatAt(now: number, t: Talk): { sits: boolean; next: number | null } {
  if (!calm(t) || t.writing !== 0 || t.messages < 1) return { sits: false, next: null };
  const from = Math.max(t.last, t.opened) + RESTED_MS;
  return now >= from ? { sits: true, next: null } : { sits: false, next: from };
}

/** The writing box as it stands now, a long draft included. */
export interface Bench { readonly left: number; readonly right: number; readonly top: number }

const MOON = 1; // Grains.kind
const SMALL = 0.101; // the moon's radius, in the planet's
/** Where its middle is when it sits: near the left end, past the round corner, its edge on the box's. */
export const seatOn = (box: Bench, s: Sky): [x: number, y: number] => [box.left + clamp((box.right - box.left) * 0.163, 32, 96), box.top - s.r * SMALL];

// The moon's own path, as chatPlace draws it (the test holds the two together).
const COS = Math.cos(-0.34), SIN = Math.sin(-0.34), LONG = 1.784, FLAT = 0.405;
const onPath = (turn: number, s: Sky): [x: number, y: number] => {
  const x = Math.cos(turn) * s.r * LONG, y = Math.sin(turn) * s.r * FLAT;
  return [s.x + x * COS - y * SIN, s.y + x * SIN + y * COS];
};
const LEFT = Math.PI; // the end of the path where it leaves it
const curve = (a: number, b: number, c: number, d: number, k: number) => mix(mix(mix(a, b, k), mix(b, c, k), k), mix(mix(b, c, k), mix(c, d, k), k), k);

/** The moon's middle on the way from its path (0) to its seat (1), and whether it is on the part behind the planet. Never before the planet, and down onto the box
 *  from above. */
export function moonOnWay(k: number, box: Bench, s: Sky): { x: number; y: number; behind: boolean } {
  const home = 5.45 + s.rise * 0.8, [sx, sy] = seatOn(box, s), [lx, ly] = onPath(LEFT, s);
  const far = Math.hypot(sx - lx, sy - ly), round = (home - LEFT) * s.r * 1.2, leaves = round / (round + far);
  if (k < leaves) { const [x, y] = onPath(mix(home, LEFT, k / leaves), s); return { x, y, behind: true }; }
  const j = (k - leaves) / (1 - leaves), pull = far * 0.3, above = Math.max(pull, s.r * SMALL * 4);
  // It leaves the path in the direction it was going, and arrives straight from above.
  return { x: curve(lx, lx - SIN * pull, sx, sx, j), y: curve(ly, ly + COS * pull, sy - above, sy, j), behind: false };
}

/** Where grain `i` lies while the moon is `k` of the way to its seat: written to `out` as x, y, light. Everything but the moon stays where chatPlace puts it. */
export function seatPlace(g: Grains, i: number, s: Sky, k: number, box: Bench, out: Float32Array): void {
  if (g.kind[i] !== MOON || k <= 0) { chatPlace(g, i, s, out); return; }
  const at = moonOnWay(Math.min(1, k), box, s), x = at.x + g.a[i]! * s.r * SMALL, y = at.y + g.b[i]! * s.r * SMALL;
  out[0] = x; out[1] = y;
  // Behind the planet or behind the box it can't be seen.
  const hidden = (at.behind && Math.hypot(x - s.x, y - s.y) < s.r) || (y > box.top && x > box.left && x < box.right);
  out[2] = hidden ? 0 : g.light[i]!;
}
