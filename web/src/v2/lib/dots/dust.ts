// The colour of the dust that lies behind words. The words come first: a dot right behind a letter must leave it as readable as it has to be, in every theme and in
// colours somebody picked. Where the page's middle grey can't do that, the quieter grey is tried, and where none can, there is no dust behind words at all.
import { contrast, mix } from '../../shell/theme';
import { MOTION } from './engine';

export interface Ground { bg: string; text: string; muted: string; subtle: string; accent: string; danger: string }
/** The colours of words that stand on the bare page, and what each needs. */
const WORDS = { text: 7, muted: 4.5, subtle: 4.5, accent: 4.5, danger: 4.5 } as const;

/** The words that a dot of this colour would make too hard to read, with their contrast. */
export function tooLow(g: Ground, dust: string): [string, number][] {
  const behind = mix(dust, g.bg, MOTION.dim);
  return Object.entries(WORDS).map(([word, need]) => [word, contrast(g[word as keyof typeof WORDS], behind), need] as const).filter(([, got, need]) => got < need).map(([word, got]) => [word, got]);
}
export const dustColour = (g: Ground): string | null => [g.muted, g.subtle].find((c) => !tooLow(g, c).length) ?? null;
