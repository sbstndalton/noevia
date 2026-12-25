// The Diary: tonight's real moon (moon.ts), and nothing else. It knows the time and which half of the earth he is on, never anything of the Diary. It stands in the empty
// place beside the title and nowhere else: behind a day of the calendar it would seem to mark that day. Without the place there is no moon.
import { mix } from '../dust-world';
import type { Shape } from '../shape';
import { moonAt, moonGrains, moonPlace, moonSky } from './moon';

export type DiaryNumbers = { readonly time: number; readonly south: number };
const FACE = 0; // Grains.kind. The loose dust around the moon stays away: single dots are what the calendar marks a written day with.
const FREE = 8;

export const diaryShape: Shape<DiaryNumbers> = {
  // Asked for only once the Diary is opened: the dots take a moment to make.
  get count() { return moonGrains().n; },
  pulls: [],
  goals: () => [],
  scene: (page, _now, { time, south }, _seconds, day) => {
    if (!page.place) return (_i, out) => { out[2] = 0; };
    const [left, top, right, bottom] = page.place, r = Math.max(1, Math.min(right - left, bottom - top) / 2 - FREE);
    const g = moonGrains(), s = { ...moonSky(page, moonAt(time), south > 0, day), r, x: mix(left, right, 0.5), y: mix(top, bottom, 0.5), dots: Math.round(2100 * (r / 31) ** 2) };
    return (i, out) => { moonPlace(g, i, s, out); if (g.kind[i] !== FACE) out[2] = 0; out[3] = g.size[i]!; out[4] = g.warm[i]!; };
  },
};
