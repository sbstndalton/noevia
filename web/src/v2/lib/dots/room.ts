// How high the picture's box may be. The words come first: what the talk needs, and a question of hers with both its answers, is never made smaller for a picture.
export const STRIP = 112;
const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
/** Where there is room for all: about a quarter of a phone, a third of a computer. */
export const fullHeight = (width: number, height: number): number => (height <= 620 ? STRIP : Math.round(width < 768 ? clamp(height * 0.27, 132, 270) : clamp(height * 0.34, 170, 330)));

/** `free`: what the picture and the talk have together. `ask`: how high her question is, 0 for none. `letter`: the size of the page's letters. `low`: the keyboard is open.
 *  The whole picture, a strip, or nothing: then only the words say what she does, and there is no yellow star either. */
export function pictureHeight({ free, ask, letter, full, low }: { free: number; ask: number; letter: number; full: number; low: boolean }): number {
  const needs = Math.max(12 * letter, ask ? ask + 48 : 0);
  return (low ? [STRIP] : [full, STRIP]).find((h) => free - h >= needs) ?? 0;
}
