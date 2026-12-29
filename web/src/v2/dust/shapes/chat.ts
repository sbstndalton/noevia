// Chat: a small planet that has risen as far as the talk has messages (dust-world.ts). After midnight a window is lit on its dark side (window.ts), and when the talk
// rests for ten minutes its moon sits down on the writing box (seat.ts).
import { grains, GRAINS, riseOf, sky } from '../dust-world';
import type { Shape } from '../shape';
import { seatPlace } from './seat';
import { WINDOW, windowPlace } from './window';

export type ChatNumbers = {
  readonly messages: number;
  /** 1 while the moon has a seat. */
  readonly sits: number;
  /** 1 while the window is lit, and where on the planet it is. */
  readonly lit: number; readonly litA: number; readonly litB: number;
};

export const chatShape: Shape<ChatNumbers> = {
  count: GRAINS,
  pulls: [4 / 3, 1.6],
  goals: ({ messages, sits }) => [riseOf(messages), sits],
  scene: (page, [rise, seat], { lit, litA, litB }, _seconds, day) => {
    const g = grains(day), s = sky(page, rise!), box = page.box, window = lit ? { a: litA, b: litB } : null;
    return (i, out) => {
      // The one grain more than the planet has.
      if (i >= g.n) { windowPlace(window, s, out); out[3] = WINDOW.size; out[4] = WINDOW.warm; return; }
      seatPlace(g, i, s, box ? seat! : 0, box ?? { left: 0, right: 0, top: 0 }, out); out[3] = g.size[i]!; out[4] = g.warm[i]!;
    };
  },
};
