// Chat: a small planet that has risen over the horizon as far as the talk has messages (dust-world.ts). After midnight a window is lit on its dark side (window.ts).
import { chatPlace, grains, GRAINS, riseOf, sky } from '../dust-world';
import type { Shape } from '../shape';
import { WINDOW, windowPlace } from './window';

export type ChatNumbers = {
  readonly messages: number;
  /** 1 while the window is lit, and where on the planet it is. */
  readonly lit: number; readonly litA: number; readonly litB: number;
};

export const chatShape: Shape<ChatNumbers> = {
  count: GRAINS,
  pulls: [4 / 3],
  goals: ({ messages }) => [riseOf(messages)],
  scene: (page, [rise], { lit, litA, litB }, _seconds, day) => {
    const g = grains(day), s = sky(page, rise!), window = lit ? { a: litA, b: litB } : null;
    return (i, out) => {
      // The one grain more than the planet has.
      if (i >= g.n) { windowPlace(window, s, out); if (out[1]! > page.foot) out[2] = 0; out[3] = WINDOW.size; out[4] = WINDOW.warm; return; }
      chatPlace(g, i, s, out); out[3] = g.size[i]!; out[4] = g.warm[i]!;
    };
  },
};
