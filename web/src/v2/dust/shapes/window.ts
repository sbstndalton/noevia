// Somebody else is still up: from midnight to five one tiny window is lit on the dark side of the planet (drawing: hub design/glow-2026-12-24, round3/whimsy-2.png).
// It stays in its place all night, turns up in another one the next, and rises with the planet.
import type { Sky } from '../dust-world';
import { calm, type Calm } from './whimsy';

const UNTIL = 5; // o'clock, on his own clock
/** Pale like the dust, not amber: that is the colour of a question to him. Points, and the tint as in Grains. */
export const WINDOW = { light: 1, size: 1.6, warm: 0 };

/** Where on the planet, in its radii from the middle. */
export interface Lit { readonly a: number; readonly b: number }
const part = (x: number) => x - Math.floor(x);

/** The window of the night that began on this date. Two steps that never fall into a pattern, so it is always well away from last night's. All of it lies on the side
 *  without light, and high enough to stand above the writing box when the planet has hardly risen. */
export function placeOn(year: number, month: number, date: number): Lit {
  const night = Date.UTC(year, month, date) / 86_400_000;
  return { a: 0.4 + 0.34 * part(night * 0.6180339887), b: -0.5 + 0.28 * part(night * 0.7548776662) };
}

/** The window now, if one is lit, and when to look again. By day the dust is ink and the dark side is the drawn one: a light can't be shown there, so there is none. */
export function windowAt(now: number, facts: Calm, day: boolean): { lit: Lit | null; next: number | null } {
  if (day || !calm(facts)) return { lit: null, next: null };
  const t = new Date(now), [year, month, date] = [t.getFullYear(), t.getMonth(), t.getDate()] as const;
  const open = t.getHours() < UNTIL;
  return { lit: open ? placeOn(year, month, date) : null, next: (open ? new Date(year, month, date, UNTIL) : new Date(year, month, date + 1)).getTime() };
}

/** Written to `out` as x, y, light, like chatPlace. */
export function windowPlace(lit: Lit | null, s: Sky, out: Float32Array): void {
  out[0] = s.x + (lit?.a ?? 0) * s.r; out[1] = s.y + (lit?.b ?? 0) * s.r; out[2] = lit ? WINDOW.light : 0;
}
