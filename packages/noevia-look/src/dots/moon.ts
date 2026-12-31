// Tonight's moon phase and lighting for a baked list of dot places.
// Worked out on the device from the date: nothing fetched, no DOM, no drawing.
import type { Dot } from './pictures';

const TAU = Math.PI * 2;
const DEG = Math.PI / 180;
const DAY_MS = 86400000;
const J1970 = 2440587.5;
const J2000 = 2451545;
const RADIUS = 0.95;

/** 0 new, 0.5 full, 1 new again. Mean places with the six largest terms (Meeus), good to about a percent of the lit part. Invalid dates give null. */
export function moonPhase(date: Date): number | null {
  if (!(date instanceof Date)) return null;
  const ms = date.getTime();
  if (!Number.isFinite(ms)) return null;
  const T = (ms / DAY_MS + J1970 - J2000) / 36525;
  const sin = (x: number) => Math.sin(x * DEG);
  const D = 297.8501921 + 445267.1114034 * T;
  const M = 357.5291092 + 35999.0502909 * T;
  const m = 134.9633964 + 477198.8675055 * T;
  const d =
    D +
    6.289 * sin(m) -
    2.1 * sin(M) +
    1.274 * sin(2 * D - m) +
    0.658 * sin(2 * D) +
    0.214 * sin(2 * m) +
    0.11 * sin(D);
  return (((d / 360) % 1) + 1) % 1;
}

/** Gives each baked moon place its brightness and size for `phase`. The dark side keeps its dots, fainter, never under 12 %. */
export function litMoon(places: readonly Dot[], phase: number): Dot[] {
  const f = TAU * phase;
  const sf = Math.sin(f);
  const cf = Math.cos(f);
  return places.map((q) => {
    const x = q.u / RADIUS;
    const y = q.v / RADIUS;
    const z = Math.sqrt(Math.max(0, 1 - x * x - y * y));
    const lit = x * sf - z * cf;
    if (lit > 0) {
      return { u: q.u, v: q.v, s: q.s, a: Math.max(0.17, q.a * Math.min(1, 0.22 + lit * 2.6)) };
    }
    return { u: q.u, v: q.v, s: 1.3, a: 0.13 };
  });
}
