// Chat: a small planet that has risen as far as the talk has messages (dust-world.ts).
import { chatPlace, grains, GRAINS, riseOf, sky } from '../dust-world';
import type { Shape } from '../shape';

export const chatShape: Shape<{ messages: number }> = {
  count: GRAINS,
  pulls: [4 / 3],
  goals: ({ messages }) => [riseOf(messages)],
  scene: (page, [rise], _facts, _seconds, day) => {
    const g = grains(day), s = sky(page, rise!);
    return (i, out) => { chatPlace(g, i, s, out); out[3] = g.size[i]!; out[4] = g.warm[i]!; };
  },
};
