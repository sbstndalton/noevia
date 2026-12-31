// The colour of the dust that lies behind words. The words come first: a dot right behind a letter must leave it as readable as it has to be, in every theme and in
// colours somebody picked. Where the page's middle grey can't do that, the quieter grey is tried, and where none can, there is no dot behind words at all.
// Inlines WCAG 2.x luminance/contrast and sRGB mix so the core package has zero app/theme imports.
import { MOTION } from './engine';

const HEX6 = /^#?([0-9a-f]{6})$/i;

function parseHex(value: string): [number, number, number] | null {
  const m = HEX6.exec(value.trim());
  if (!m) return null;
  const n = parseInt(m[1]!, 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function toHex([r, g, b]: [number, number, number]): string {
  return '#' + [r, g, b].map((v) => Math.round(Math.max(0, Math.min(255, v))).toString(16).padStart(2, '0')).join('');
}

export function luminance(hex: string): number {
  const rgb = parseHex(hex) ?? [0, 0, 0];
  const c = rgb.map((v) => v / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!;
}

export function contrast(a: string, b: string): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

export function mix(a: string, b: string, weightA: number): string {
  const [x, y] = [parseHex(a) ?? [0, 0, 0], parseHex(b) ?? [0, 0, 0]];
  return toHex([0, 1, 2].map((i) => x[i]! * weightA + y[i]! * (1 - weightA)) as [number, number, number]);
}

export interface Ground { bg: string; text: string; muted: string; subtle: string; accent: string; danger: string }
/** The colours of words that stand on the bare page, and what each needs. */
const WORDS = { text: 7, muted: 4.5, subtle: 4.5, accent: 4.5, danger: 4.5 } as const;

/** The words that a dot of this colour would make too hard to read, with their contrast. */
export function tooLow(g: Ground, dust: string): [string, number][] {
  const behind = mix(dust, g.bg, MOTION.dim);
  return Object.entries(WORDS).map(([word, need]) => [word, contrast(g[word as keyof typeof WORDS], behind), need] as const).filter(([, got, need]) => got < need).map(([word, got]) => [word, got]);
}
export const dustColour = (g: Ground): string | null => [g.muted, g.subtle].find((c) => !tooLow(g, c).length) ?? null;
