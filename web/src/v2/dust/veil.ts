// Puts the grains on the canvas. While only the words above them move (he scrolls), they are not drawn again one by one: two finished pictures, one bright and one as dim as
// it is under words, are laid over each other through a small mask of where the words stand.
import { STEPS, TINTS, type Colors } from './dust-colors';
import { CELL, type Claimed, type Page } from './dust-world';

/** The grains where they are now, before words dim them; without light one isn't there. */
export interface Spots { n: number; x: Float32Array; y: Float32Array; light: Float32Array; size: Float32Array; tint: Uint8Array }
export const spots = (n: number): Spots => ({ n, x: new Float32Array(n), y: new Float32Array(n), light: new Float32Array(n), size: new Float32Array(n), tint: new Uint8Array(n) });

const starts = new Uint16Array(STEPS * TINTS + 1);
let order = new Uint16Array(0), bucket = new Uint16Array(0);
/** `light` says how bright grain `i` is at last. */
export function paint(pen: CanvasRenderingContext2D, g: Spots, colors: Colors, ratio: number, light: (i: number) => number) {
  if (order.length < g.n) { order = new Uint16Array(g.n); bucket = new Uint16Array(g.n); }
  starts.fill(0);
  for (let i = 0; i < g.n; i += 1) {
    bucket[i] = 0;
    if (!(g.light[i]! > 0)) continue;
    const level = Math.min(STEPS - 1, Math.floor(light(i) * STEPS));
    if (level < 1) continue;
    const b = level * TINTS + g.tint[i]!;
    bucket[i] = b; starts[b + 1]! += 1;
  }
  // Colour by colour: changing the pen is what costs.
  for (let b = 1; b < starts.length; b += 1) starts[b]! += starts[b - 1]!;
  const next = starts.slice();
  for (let i = 0; i < g.n; i += 1) if (bucket[i]) order[next[bucket[i]!]!++] = i;
  const least = ratio < 1.5 ? 0.8 : 0;
  for (let b = TINTS; b < starts.length - 1; b += 1) {
    if (starts[b] === starts[b + 1]) continue;
    pen.fillStyle = colors.paint[b]!;
    for (let k = starts[b]!; k < starts[b + 1]!; k += 1) { const i = order[k]!, z = Math.max(least, g.size[i]!); pen.fillRect(g.x[i]!, g.y[i]!, z, z); }
  }
}

const MOST = 4_000_000; // points of the screen: 16 MB a picture
/** Points of the screen, so nothing is blurred when they are laid. */
interface Pictures { left: number; top: number; width: number; height: number; bright: HTMLCanvasElement; dim: HTMLCanvasElement }

export interface Veil {
  /** Lays the two pictures over each other, and `behind` them whatever light there is; false when that can't be done, and every grain has to be drawn. */
  lay: (pen: CanvasRenderingContext2D, g: Spots, colors: Colors, ratio: number, page: Page, words: Claimed, under: number, behind: () => void) => boolean;
  /** The grains are no longer where they were. */
  drop: () => void;
}
export function createVeil(): Veil {
  let pictures: Pictures | null = null, never = false;
  let mask: { sheet: HTMLCanvasElement; pen: CanvasRenderingContext2D; dots: ImageData } | null = null;
  const sheet = (width: number, height: number) => { const c = document.createElement('canvas'); c.width = width; c.height = height; return c; };
  const make = (g: Spots, colors: Colors, ratio: number, page: Page, under: number): Pictures | null => {
    // Only grains brighter than they may be under words ever change; around them everything stays as it is.
    let [l, t, r, b] = [page.width, page.height, 0, 0];
    for (let i = 0; i < g.n; i += 1) if (g.light[i]! > under) { const x = g.x[i]!, y = g.y[i]!; if (x < l) l = x; if (x > r) r = x; if (y < t) t = y; if (y > b) b = y; }
    if (r < l) [l, t, r, b] = [0, 0, 0, 0];
    const left = Math.max(0, Math.floor((l - 3) * ratio)), top = Math.max(0, Math.floor((t - 3) * ratio)), width = Math.min(Math.round(page.width * ratio), Math.ceil((r + 6) * ratio)) - left, height = Math.min(Math.round(page.height * ratio), Math.ceil((b + 6) * ratio)) - top;
    if (width * height > MOST) return null;
    const one = (light: (i: number) => number) => {
      const c = sheet(width, height), pen = c.getContext('2d');
      pen?.setTransform(ratio, 0, 0, ratio, -left, -top);
      if (pen) paint(pen, g, colors, ratio, light);
      return pen && c;
    };
    const bright = one((i) => g.light[i]!), dim = bright && one((i) => Math.min(g.light[i]!, under));
    return bright && dim ? { left, top, width, height, bright, dim } : null;
  };
  const veil: Veil = {
    drop: () => { if (pictures) for (const c of [pictures.bright, pictures.dim]) { c.width = 0; c.height = 0; } pictures = null; never = false; },
    lay: (pen, g, colors, ratio, page, words, under, behind) => {
      if (never || typeof pen.drawImage !== 'function') return false;
      pictures ??= make(g, colors, ratio, page, under);
      if (!pictures) { never = true; return false; }
      if (mask?.sheet.width !== words.across || mask.sheet.height !== words.down) {
        const s = sheet(words.across, words.down), p = s.getContext('2d');
        if (!p) return false;
        mask = { sheet: s, pen: p, dots: p.createImageData(words.across, words.down) };
      }
      for (let i = 0; i < words.much.length; i += 1) mask.dots.data[i * 4 + 3] = words.much[i]! * 255;
      mask.pen.putImageData(mask.dots, 0, 0);
      const { left, top, width, height, bright, dim } = pictures;
      pen.save();
      pen.setTransform(1, 0, 0, 1, 0, 0);
      pen.beginPath();
      pen.rect(left, top, width, height);
      pen.clip();
      pen.clearRect(left, top, width, height);
      pen.drawImage(bright, left, top);
      pen.globalCompositeOperation = 'destination-out';
      pen.drawImage(mask.sheet, 0, 0, words.across * CELL * ratio, words.down * CELL * ratio);
      pen.globalCompositeOperation = 'destination-over';
      pen.drawImage(dim, left, top);
      pen.setTransform(ratio, 0, 0, ratio, 0, 0);
      behind();
      pen.restore();
      return true;
    },
  };
  return veil;
}
