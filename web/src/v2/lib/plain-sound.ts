// Sound as the listening service takes it, and in no other form: 16 kHz, one channel, 16 bit, little-endian, no header (docs/novie-tab.md). The page makes it from
// the microphone's raw samples, so no program on a server ever has to read a sound format that came from a browser.

export const RATE = 16_000;
/** Two minutes. The page stops listening then; the server refuses more. */
export const LONGEST_S = 120;
export const LONGEST_BYTES = LONGEST_S * RATE * 2;
const LONGEST_SAMPLES = LONGEST_BYTES / 2;

/** Zero crossings of the filter on each side, and how much of the band below 8 kHz it keeps. Speech needs no more. */
const CROSSINGS = 12;
const KEPT = 0.92;
/** Bounded LRU cache of polyphase FIR weight tables keyed by rounded source sample rate. */
const MAX_CACHED_RATES = 8;
/** Cap polyphase table count so drifted USB/Bluetooth rates (e.g. 44101 Hz) never allocate 16,000 phase tables. */
const MAX_PHASES = 512;

const IS_LITTLE_ENDIAN = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;

const gcd = (a: number, b: number): number => (b ? gcd(b, a % b) : a);

interface FilterTable {
  half: number;
  taps: number;
  phases: number;
  exact: boolean;
  /** Contiguous `[phase * taps + k]` weights for cache-friendly resampling. */
  weights: Float32Array;
}

const filterCache = new Map<number, FilterTable>();

function buildSincRow(weights: Float32Array, rowOffset: number, taps: number, half: number, cut: number, offset: number): void {
  let sum = 0;
  for (let k = 0; k < taps; k += 1) {
    const x = k - half + 1 - offset;
    const near = Math.abs(x) < 1e-9 ? cut : Math.sin(Math.PI * cut * x) / (Math.PI * x);
    const window = 0.5 + 0.5 * Math.cos((Math.PI * x) / (half + 1));
    const w = near * window;
    weights[rowOffset + k] = w;
    sum += w;
  }
  const inv = 1 / sum;
  for (let k = 0; k < taps; k += 1) weights[rowOffset + k] = weights[rowOffset + k]! * inv;
}

function filterHalfFor(from: number): number {
  const cut = Math.min(1, RATE / from) * KEPT;
  return Math.ceil(CROSSINGS / cut);
}

function getFilterTable(from: number): FilterTable {
  const cached = filterCache.get(from);
  if (cached) {
    filterCache.delete(from);
    filterCache.set(from, cached);
    return cached;
  }
  const cut = Math.min(1, RATE / from) * KEPT;
  const half = Math.ceil(CROSSINGS / cut);
  const taps = 2 * half;
  const exactPhases = RATE / gcd(from, RATE);
  let table: FilterTable;
  if (exactPhases <= MAX_PHASES) {
    const weights = new Float32Array(exactPhases * taps);
    for (let phase = 0; phase < exactPhases; phase += 1) {
      const offset = ((phase * from) % RATE) / RATE;
      buildSincRow(weights, phase * taps, taps, half, cut, offset);
    }
    table = { half, taps, phases: exactPhases, exact: true, weights };
  } else {
    // Store MAX_PHASES + 1 rows spanning offset [0, 1] inclusive so linear phase interpolation never wraps or allocates thousands of tables.
    const rows = MAX_PHASES + 1;
    const weights = new Float32Array(rows * taps);
    for (let phase = 0; phase < rows; phase += 1) {
      buildSincRow(weights, phase * taps, taps, half, cut, phase / MAX_PHASES);
    }
    table = { half, taps, phases: MAX_PHASES, exact: false, weights };
  }
  if (filterCache.size >= MAX_CACHED_RATES) {
    const oldest = filterCache.keys().next().value;
    if (oldest !== undefined) filterCache.delete(oldest);
  }
  filterCache.set(from, table);
  return table;
}

function dotEdge(samples: Float32Array, first: number, weights: Float32Array, rowOffset: number, taps: number): number {
  const len = samples.length;
  let value = 0;
  for (let k = 0; k < taps; k += 1) {
    const idx = first + k;
    if (idx >= 0 && idx < len) value += samples[idx]! * weights[rowOffset + k]!;
  }
  return value;
}

function dotInterior(samples: Float32Array, first: number, weights: Float32Array, rowOffset: number, taps: number): number {
  let v0 = 0, v1 = 0, v2 = 0, v3 = 0;
  let k = 0;
  const limit = taps - 3;
  for (; k < limit; k += 4) {
    const s = first + k;
    const w = rowOffset + k;
    v0 += samples[s]! * weights[w]!;
    v1 += samples[s + 1]! * weights[w + 1]!;
    v2 += samples[s + 2]! * weights[w + 2]!;
    v3 += samples[s + 3]! * weights[w + 3]!;
  }
  let value = (v0 + v1) + (v2 + v3);
  for (; k < taps; k += 1) value += samples[first + k]! * weights[rowOffset + k]!;
  return value;
}

function dotInterp(samples: Float32Array, first: number, table: FilterTable, frac: number, edge: boolean): number {
  const { taps, phases, weights } = table;
  const scaled = frac * phases;
  const p0 = Math.floor(scaled);
  const t = scaled - p0;
  const u = 1 - t;
  const row0 = p0 * taps;
  const row1 = (p0 + 1) * taps;
  let value = 0;
  if (edge) {
    const len = samples.length;
    for (let k = 0; k < taps; k += 1) {
      const idx = first + k;
      if (idx >= 0 && idx < len) value += samples[idx]! * (u * weights[row0 + k]! + t * weights[row1 + k]!);
    }
    return value;
  }
  for (let k = 0; k < taps; k += 1) {
    value += samples[first + k]! * (u * weights[row0 + k]! + t * weights[row1 + k]!);
  }
  return value;
}

/**
 * The samples at 16 kHz. What lies above 8 kHz is filtered out first (a windowed sinc); without that it would come back as a hiss among the words. The rates of
 * real devices (48000, 44100, 24000) reuse cached polyphase tables; drifted non-standard rates interpolate within a bounded 512-phase table.
 */
export function resample(samples: Float32Array, rate: number): Float32Array {
  const from = Math.round(rate);
  if (from === RATE) return samples;
  const step = from / RATE;
  const outLen = Math.floor(samples.length / step);
  if (outLen <= 0) return new Float32Array(0);
  const table = getFilterTable(from);
  const { half, taps, phases, exact, weights } = table;
  const out = new Float32Array(outLen);

  let nLo = 0;
  while (nLo < outLen && Math.floor((nLo * from) / RATE) - half + 1 < 0) nLo += 1;
  let nHi = outLen;
  while (nHi > nLo && Math.floor(((nHi - 1) * from) / RATE) - half + 1 + taps > samples.length) nHi -= 1;

  if (exact) {
    for (let n = 0; n < nLo; n += 1) {
      const first = Math.floor((n * from) / RATE) - half + 1;
      out[n] = dotEdge(samples, first, weights, (n % phases) * taps, taps);
    }
    for (let n = nLo; n < nHi; n += 1) {
      const first = Math.floor((n * from) / RATE) - half + 1;
      out[n] = dotInterior(samples, first, weights, (n % phases) * taps, taps);
    }
    for (let n = nHi; n < outLen; n += 1) {
      const first = Math.floor((n * from) / RATE) - half + 1;
      out[n] = dotEdge(samples, first, weights, (n % phases) * taps, taps);
    }
  } else {
    for (let n = 0; n < nLo; n += 1) {
      const exactPos = (n * from) / RATE;
      const base = Math.floor(exactPos);
      out[n] = dotInterp(samples, base - half + 1, table, exactPos - base, true);
    }
    for (let n = nLo; n < nHi; n += 1) {
      const exactPos = (n * from) / RATE;
      const base = Math.floor(exactPos);
      out[n] = dotInterp(samples, base - half + 1, table, exactPos - base, false);
    }
    for (let n = nHi; n < outLen; n += 1) {
      const exactPos = (n * from) / RATE;
      const base = Math.floor(exactPos);
      out[n] = dotInterp(samples, base - half + 1, table, exactPos - base, true);
    }
  }
  return out;
}

/** The pieces from the audio thread as the service takes them, two minutes at most. */
export function plainSound(pieces: readonly Float32Array[], rate: number): Uint8Array<ArrayBuffer> {
  const from = Math.round(rate);
  const maxInput = from === RATE ? LONGEST_SAMPLES : Math.ceil(LONGEST_S * from) + filterHalfFor(from) + 1;
  let total = 0;
  for (const piece of pieces) {
    total += piece.length;
    if (total >= maxInput) { total = maxInput; break; }
  }
  let whole: Float32Array;
  if (pieces.length === 1 && pieces[0]!.length <= total) {
    whole = pieces[0]!;
  } else {
    whole = new Float32Array(total);
    let at = 0;
    for (const piece of pieces) {
      const left = total - at;
      if (left <= 0) break;
      if (piece.length <= left) {
        whole.set(piece, at);
        at += piece.length;
      } else {
        whole.set(piece.subarray(0, left), at);
        at += left;
        break;
      }
    }
  }
  const sound = resample(whole, rate);
  const count = Math.min(sound.length, LONGEST_SAMPLES);
  const bytes = new Uint8Array(count * 2);
  if (IS_LITTLE_ENDIAN) {
    const pcm = new Int16Array(bytes.buffer);
    for (let i = 0; i < count; i += 1) {
      const s = sound[i]!;
      const v = s < -1 ? -1 : s > 1 ? 1 : s;
      pcm[i] = Math.round(v < 0 ? v * 0x8000 : v * 0x7fff);
    }
  } else {
    const view = new DataView(bytes.buffer);
    for (let i = 0; i < count; i += 1) {
      const s = sound[i]!;
      const v = s < -1 ? -1 : s > 1 ? 1 : s;
      view.setInt16(i * 2, Math.round(v < 0 ? v * 0x8000 : v * 0x7fff), true);
    }
  }
  return bytes;
}
