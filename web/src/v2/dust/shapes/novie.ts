// Novie's page: the edge of the planet with her light behind it (dawn.ts). The light stands only for what her door has said and what is not too old to be true.
import type { Glow, Shape } from '../shape';
import { breath, dawnGrains, dawnOf, dawnPlace, dawnSky, type DawnState } from './dawn';

/** How she is, as a number: the page tells one of these (surfaces/NovieChat.tsx). */
export const MOODS = ['unknown', 'awake', 'answering', 'asleep'] as const satisfies readonly DawnState[];
export type NovieNumbers = { readonly mood: number; /** The hour where she lives. */ readonly hour: number };
const dawn = ({ mood, hour }: NovieNumbers) => dawnOf(MOODS[mood] ?? 'unknown', hour);

export const novieShape: Shape<NovieNumbers> = {
  get count() { return dawnGrains().n; },
  pulls: [4 / 3, 1.2, 2],
  goals: (facts, rests) => { const d = dawn(facts); return [d.at, d.light, d.breathes && !rests ? 1 : 0]; },
  // Without light nobody sees where it stands: it rises where she is, and doesn't wander there.
  atOnce: ([, light]) => (light! < 0.01 ? [0] : []),
  restless: (facts) => dawn(facts).breathes,
  scene: (page, [at, light, breathing], _facts, seconds) => {
    const g = dawnGrains(), s = dawnSky(page, at!, light!, breath(seconds) * breathing!);
    return (i, out) => { dawnPlace(g, i, s, out); out[3] = g.size[i]!; out[4] = g.warm[i]!; };
  },
  reach: (page) => { const s = dawnSky(page, 0, 1, 1); return [0, page.top, page.width, s.y + s.planet - Math.sqrt(s.planet ** 2 - s.half ** 2) + 8]; },
  // It doesn't breathe: under the grains that would be a pulse, and it is meant to be a haze.
  glow: (page, [at, light]): Glow => {
    const s = dawnSky(page, at!, light!), off = s.sun - s.x;
    return { x: s.sun, y: s.y + s.planet - Math.sqrt(s.planet * s.planet - off * off), wide: s.spread * 2.1, high: s.high * 5, strength: s.light, behind: { x: s.x, y: s.y + s.planet, r: s.planet } };
  },
};
