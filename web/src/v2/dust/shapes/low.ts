// The other place for tonight's moon, for him to choose (diary.ts has the small one beside the title; the one he doesn't take goes): large and very dim, rising over the
// lower edge of the page. A light behind a day of the calendar would seem to mark that day, so no grain of it stands where anything of the page is, nor close around it: it
// is seen in what the page leaves free, and on a page that leaves nothing free there is none.
import { claimed, clamp, mix, type Page } from '../dust-world';
import type { Shape } from '../shape';
import type { DiaryNumbers } from './diary';
import { moonAt, moonGrains, moonPlace, moonSky } from './moon';

const FACE = 0; // Grains.kind
const DIM = 0.5;
/** Its middle and its radius: a little more than half of it stands above the edge. */
export function lowMoon(page: Page): { x: number; y: number; r: number } {
  const wide = clamp((page.width - 393) / 607), r = Math.min(page.width * mix(0.36, 0.2, wide), page.height * 0.26);
  return { x: page.width * mix(0.7, 0.78, wide), y: page.height - r * 0.3, r };
}
let free: { page: Page; at: (x: number, y: number) => number } | null = null;

export const lowShape: Shape<DiaryNumbers> = {
  get count() { return moonGrains().n; },
  pulls: [],
  goals: () => [],
  scene: (page, _now, { time, south }, _seconds, day) => {
    if (free?.page !== page) free = { page, at: claimed(page) };
    const g = moonGrains(), s = { ...moonSky(page, moonAt(time), south > 0, day), ...lowMoon(page), dots: g.n }, { at } = free;
    return (i, out) => {
      moonPlace(g, i, s, out);
      out[2] = g.kind[i] !== FACE || out[1]! > page.height || at(out[0]!, out[1]!) > 0 ? 0 : out[2]! * DIM;
      out[3] = 0.9; out[4] = g.warm[i]!;
    };
  },
};
