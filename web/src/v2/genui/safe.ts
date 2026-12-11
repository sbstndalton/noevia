// Small safe helpers for the card renderer. No imports, so a test can load this file on its own.

/** A map from an id to a value that has NO prototype: looking up "constructor", "toString" or "__proto__" finds nothing unless it was stored. */
export type Dict<T> = Record<string, T>;

export function dict<T>(entries: Iterable<readonly [string, T]> = []): Dict<T> {
  const d = Object.create(null) as Dict<T>;
  for (const [k, v] of entries) d[k] = v;
  return d;
}

/** A copy of `d` with `k` set to `v` (the copy has no prototype either). */
export function withKey<T>(d: Dict<T>, k: string, v: T): Dict<T> {
  const n = dict<T>();
  for (const key of Object.keys(d)) n[key] = d[key];
  n[k] = v;
  return n;
}

/** The biggest absolute number a card may hold (the validator refuses more). */
export const MAX_ABS = 1e15;

/** A finite number within ±MAX_ABS, or `fallback` for NaN, infinities and non-numbers. */
export function finiteOr(n: unknown, fallback = 0): number {
  return typeof n === 'number' && Number.isFinite(n) ? Math.max(-MAX_ABS, Math.min(MAX_ABS, n)) : fallback;
}

/** The low and high end of a chart's value axis. Always finite, and `hi` is always above `lo`. */
export function chartRange(values: readonly number[]): { lo: number; hi: number } {
  const v = values.map((x) => finiteOr(x));
  const lo = v.reduce((a, b) => Math.min(a, b), 0);
  const hi = v.reduce((a, b) => Math.max(a, b), 0);
  return { lo, hi: hi > lo ? hi : lo + 1 };
}

/** The vertical position of value `v` on a chart axis from `lo` to `hi`, drawn from `top` down over `height`. Always finite. */
export function scaleY(v: number, lo: number, hi: number, top: number, height: number): number {
  const span = hi - lo;
  const r = span > 0 ? (finiteOr(v) - lo) / span : 0;
  return top + height * (1 - Math.min(1, Math.max(0, r)));
}
