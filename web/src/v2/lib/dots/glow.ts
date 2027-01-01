// The soft glow behind the picture, drawn once on its own canvas under the dots.
// Dark gradient steps this faint would band on OLED screens, so triangular noise breaks up every pixel.

/** Canonical dark-mode glow peak (Paper light mode is strictly 0). */
export const GLOW_PEAK = 0.115;

export interface GlowSpec {
  W: number;
  cx: number;
  cy: number;
  R: number;
  accent: string;
  /** Peak strength (0 = off, 0.115 = subtle dark-mode peak; Paper light mode is strictly 0). */
  peak: number;
}

const parseHex = (col: string): [number, number, number] | null => {
  const m = /^#([0-9a-fA-F]{2})([0-9a-fA-F]{2})([0-9a-fA-F]{2})$/.exec(col.trim());
  return m ? [parseInt(m[1]!, 16), parseInt(m[2]!, 16), parseInt(m[3]!, 16)] : null;
};

/** Draws a cosine^1.2 ellipse (2.5 R by 1.85 R) around (cx, cy) with dither noise. Returns the drawn height. */
export function drawGlow(canvas: HTMLCanvasElement, spec: GlowSpec, random: () => number = Math.random): number {
  const W = Math.round(spec.W);
  const H = Math.max(0, Math.round(spec.cy + spec.R * 1.85 + 2));
  canvas.width = W;
  canvas.height = H;
  canvas.style.width = `${W}px`;
  canvas.style.height = `${H}px`;
  const isLight = typeof document !== 'undefined' && document.documentElement?.getAttribute?.('data-theme') === 'light';
  const peak = isLight || !Number.isFinite(spec.peak) ? 0 : Math.min(spec.peak, GLOW_PEAK);
  const g = canvas.getContext('2d');
  if (peak <= 0 || W <= 0 || H <= 0 || spec.R <= 0) {
    g?.clearRect?.(0, 0, W, H);
    return 0;
  }
  const rgb = parseHex(spec.accent);
  if (!g || !g.createImageData || !rgb) return 0;
  const im = g.createImageData(W, H);
  const d = im.data;
  const rx = spec.R * 2.5;
  const ry = spec.R * 1.85;
  const [r0, g0, b0] = rgb;
  for (let y = 0, k = 0; y < H; y++) {
    const dy = (y - spec.cy) / ry;
    for (let x = 0; x < W; x++, k += 4) {
      const r = Math.hypot((x - spec.cx) / rx, dy);
      if (r >= 1) continue;
      const v = peak * Math.pow(0.5 + 0.5 * Math.cos(Math.PI * r), 1.2);
      if (v <= 0) continue;
      const n = random() + random() - 1;
      d[k] = r0;
      d[k + 1] = g0;
      d[k + 2] = b0;
      d[k + 3] = Math.max(0, Math.min(255, v * 255 + n + 0.5));
    }
  }
  g.clearRect(0, 0, W, H);
  g.putImageData(im, 0, 0);
  return H;
}
