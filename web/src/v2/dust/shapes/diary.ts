// The Diary: tonight's real moon over the horizon (moon.ts), and nothing else. It knows the time and which half of the earth he is on, never anything of the Diary.
import type { Shape } from '../shape';
import { moonAt, moonGrains, moonPlace, moonSky } from './moon';

export type DiaryNumbers = { readonly time: number; readonly south: number };

export const diaryShape: Shape<DiaryNumbers> = {
  // Asked for only once the Diary is opened: the dots take a moment to make.
  get count() { return moonGrains().n; },
  pulls: [],
  goals: () => [],
  scene: (page, _now, { time, south }, _seconds, day) => {
    const g = moonGrains(), s = moonSky(page, moonAt(time), south > 0, day);
    return (i, out) => { moonPlace(g, i, s, out); out[3] = g.size[i]!; out[4] = g.warm[i]!; };
  },
};
