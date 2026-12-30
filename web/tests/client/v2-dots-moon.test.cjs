'use strict';
// The moon module (src/v2/lib/dots/moon.ts): phase from date with no network or DOM, null on invalid dates, smooth across a whole year, and northern-sky lighting that keeps every dark-side dot at or above 12 %.
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer } = require('./v2-dom-harness.cjs');

let server, moon;
test.before(async () => {
  server = await startServer();
  moon = await server.ssrLoadModule('/src/v2/lib/dots/moon.ts');
});
test.after(async () => {
  await server.close();
});

const R = 0.95;
/** Evenly spaced sample disc inside radius R; half-cell offsets keep left and right symmetric with no points on x = 0. */
function sampleDisc(n = 20) {
  const out = [];
  for (let iy = 0; iy < n; iy++) {
    const v = ((iy + 0.5) / n - 0.5) * 2 * R;
    for (let ix = 0; ix < n; ix++) {
      const u = ((ix + 0.5) / n - 0.5) * 2 * R;
      if (u * u + v * v < R * R) out.push({ u, v, s: 1.8, a: 0.8 });
    }
  }
  return out;
}

const circularDist = (a, b) => {
  const d = Math.abs(a - b) % 1;
  return d > 0.5 ? 1 - d : d;
};

// Published times, to the minute: NASA Goddard, "Phases of the Moon", Universal Time.
const NEW_MOONS = [
  '2000-01-06T18:14:00Z', // 2000-01-06 18:14 UTC
  '2017-08-21T18:30:00Z', // 2017-08-21 18:30 UTC (total solar eclipse)
  '2024-04-08T18:21:00Z', // 2024-04-08 18:21 UTC (total solar eclipse)
  '2025-03-29T10:58:00Z', // 2025-03-29 10:58 UTC (partial solar eclipse)
];
const FULL_MOONS = [
  '2000-01-21T04:40:00Z', // 2000-01-21 04:40 UTC (total lunar eclipse)
  '2020-10-01T21:05:00Z', // 2020-10-01 21:05 UTC
  '2022-05-16T04:14:00Z', // 2022-05-16 04:14 UTC (total lunar eclipse)
  '2024-10-17T11:26:00Z', // 2024-10-17 11:26 UTC
  '2025-03-14T06:55:00Z', // 2025-03-14 06:55 UTC (total lunar eclipse)
];

/** Which quarter it is says which side is lit: a moon that ran backwards would pass the two lists above. */
const QUARTERS = [['2026-12-17T05:43:00Z', 0.25], ['2026-12-30T18:59:00Z', 0.75], ['2026-06-21T21:55:00Z', 0.25], ['2026-06-08T10:00:00Z', 0.75]];

test('known new and full moons across several years fall near 0 and 0.5', () => {
  for (const iso of NEW_MOONS) {
    const p = moon.moonPhase(new Date(iso));
    assert.equal(typeof p, 'number', iso);
    assert.ok(p >= 0 && p < 1, `${iso}: ${p}`);
    assert.ok(circularDist(p, 0) < 0.015, `${iso}: phase ${p}`);
  }
  for (const iso of FULL_MOONS) {
    const p = moon.moonPhase(new Date(iso));
    assert.equal(typeof p, 'number', iso);
    assert.ok(p >= 0 && p < 1, `${iso}: ${p}`);
    assert.ok(circularDist(p, 0.5) < 0.015, `${iso}: phase ${p}`);
  }
});

test('known quarters: the first is 0.25 and lit on the right, the last is 0.75 and lit on the left', () => {
  const edge = [{ u: 0.9, v: 0, s: 1.8, a: 0.8 }, { u: -0.9, v: 0, s: 1.8, a: 0.8 }];
  for (const [iso, quarter] of QUARTERS) {
    const p = moon.moonPhase(new Date(iso)), [right, left] = moon.litMoon(edge, p);
    assert.ok(circularDist(p, quarter) < 0.015, `${iso}: phase ${p}`);
    assert.ok(quarter === 0.25 ? right.a > left.a : left.a > right.a, `${iso}: ${right.a} right, ${left.a} left`);
  }
});

test('the light fades towards the line between day and night, a sea stays darker than the land beside it, and dark dots are small', () => {
  const at = (u, a = 0.8) => ({ u, v: 0, s: 1.8, a }), [line, near, far, sea, dark] = moon.litMoon([at(0.01), at(0.1), at(0.8), at(0.8, 0.4), at(-0.5)], 0.25);
  assert.ok(line.a < near.a && near.a < far.a, `${line.a}, ${near.a}, ${far.a}`);
  assert.deepEqual([far.a, sea.a, far.s, dark.a, dark.s], [0.8, 0.4, 1.8, 0.13, 1.3]);
});

test('an invalid date gives null, never a made-up phase', () => {
  assert.equal(moon.moonPhase(new Date(NaN)), null);
  assert.equal(moon.moonPhase(new Date('not a date')), null);
  assert.equal(moon.moonPhase(new Date(Infinity)), null);
  assert.equal(moon.moonPhase(null), null);
  assert.equal(moon.moonPhase(undefined), null);
});

test('a whole year in steps of an hour moves forward and never jumps by more than the moon can move', () => {
  const start = Date.UTC(2025, 0, 1, 0, 0, 0);
  const hours = 365 * 24;
  let prev = moon.moonPhase(new Date(start));
  assert.ok(prev >= 0 && prev < 1);
  for (let h = 1; h <= hours; h++) {
    const cur = moon.moonPhase(new Date(start + h * 3600000));
    assert.ok(cur >= 0 && cur < 1, `hour ${h}: ${cur}`);
    const step = (((cur - prev) % 1) + 1) % 1;
    // Mean synodic rate is ~0.00141/hr; elliptical motion stays well below 0.0025/hr.
    assert.ok(step > 0 && step < 0.0025, `hour ${h}: step ${step}`);
    prev = cur;
  }
});

test('the lit fraction is within 2 % of exact at the quarters, new, and full', () => {
  const disc = sampleDisc(24);
  const litFraction = (phase) => moon.litMoon(disc, phase).filter((d) => d.a > 0.13).length / disc.length;
  for (const [label, phase] of [['new', 0], ['first quarter', 0.25], ['full', 0.5], ['last quarter', 0.75]]) {
    const exact = (1 - Math.cos(2 * Math.PI * phase)) / 2;
    const got = litFraction(phase);
    assert.ok(Math.abs(got - exact) <= 0.02, `${label}: got ${got}, exact ${exact}`);
  }
});

test('in the northern sky the right side is lit while waxing and the left side while waning', () => {
  const disc = sampleDisc(20);
  const isLit = (d) => d.a > 0.13;
  const waxing = moon.litMoon(disc, 0.25);
  assert.ok(waxing.filter((d) => d.u > 0).every(isLit), 'waxing right side lit');
  assert.ok(waxing.filter((d) => d.u < 0).every((d) => !isLit(d)), 'waxing left side dark');
  const waning = moon.litMoon(disc, 0.75);
  assert.ok(waning.filter((d) => d.u < 0).every(isLit), 'waning left side lit');
  assert.ok(waning.filter((d) => d.u > 0).every((d) => !isLit(d)), 'waning right side dark');
});

test('the count of places stays the same, input is untouched, and no dot is fainter than 12 %', () => {
  const disc = sampleDisc(16);
  const copy = disc.map((d) => ({ ...d }));
  for (const phase of [0, 0.125, 0.25, 0.5, 0.75, 0.99]) {
    const out = moon.litMoon(disc, phase);
    assert.equal(out.length, disc.length);
    out.forEach((d, i) => {
      assert.equal(d.u, disc[i].u);
      assert.equal(d.v, disc[i].v);
      assert.ok(d.a >= 0.12, `phase ${phase}, dot ${i}: ${d.a}`);
      assert.ok(Number.isFinite(d.s) && d.s > 0);
    });
  }
  assert.deepEqual(disc, copy);
});
