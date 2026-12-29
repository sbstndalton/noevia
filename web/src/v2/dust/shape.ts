// What a page's background has to say to be drawn (dust-engine.ts draws it). Numbers in, places out. A shape knows no canvas, no colour, no clock and no word; the same
// numbers always give the same picture.
import type { Box, Page } from './dust-world';

/** Writes where grain `i` lies: x, y (points on the page), light (0 to 1, 0 is not there), size (points), tint (0 to 1, how much of the theme's colour). */
export type Place = (i: number, out: Float32Array) => void;
/** A soft light under the grains, one gradient: its middle, how far it reaches to the sides and up, how strong it is (0 to 1), and the ball it stands behind. */
export interface Glow { x: number; y: number; wide: number; high: number; strength: number; behind: { x: number; y: number; r: number } }
/** The numbers a page tells; nothing else fits in here. */
export type Numbers = Readonly<Record<string, number>>;

export interface Shape<F extends Numbers = Numbers> {
  /** How many grains it uses, at most as many as there are (`GRAINS`). Grain `i` here is grain `i` of every other shape: it travels from its place there to its place here. */
  readonly count: number;
  /** What moves softly when the numbers change, each about 0 to 1, and how hard each is pulled (4 divided by the seconds it should take). Always as many as `pulls`. */
  readonly pulls: readonly number[];
  /** `rests`: what would go on by itself has done so long enough, and comes to rest. */
  goals(facts: F, rests?: boolean): readonly number[];
  /** Which of the goals are taken without a way, because nobody can see them now. */
  atOnce?(now: readonly number[]): readonly number[];
  /** Whether it moves by itself, without a number changing. Asked again after each change; only for something that really goes on. */
  restless?(facts: F): boolean;
  /** One picture: `now` is where the `goals` are at this moment, `seconds` runs only while it is restless. */
  scene(page: Page, now: readonly number[], facts: F, seconds: number, day: boolean): Place;
  /** The part of the page it is in, if that is only a part: lines anywhere else are nothing to it. */
  reach?(page: Page): Box;
  /** Only drawn at night: by day there is no light to show. */
  glow?(page: Page, now: readonly number[]): Glow;
}
