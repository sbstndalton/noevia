// Where the picture lies: behind the talk, from below what she is doing down, about two fifths of a phone and half of a computer. And how much of the talk's own top stays free
// for it: only what takes nothing from him.
const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
/** How high the picture may be; `free` is what lies between the top of the talk and the message box. */
export const pictureHeight = (width: number, height: number, free: number): number => Math.max(0, Math.round(Math.min(free, height <= 620 ? 170 : width < 768 ? clamp(height * 0.39, 190, 400) : clamp(height * 0.48, 240, 520))));
/** What stays free above the oldest words. Nothing while her question stands, on a low view (the keyboard too), or when large letters need it. `letter`: the size of the page's letters. */
export function freeTop({ width, height, free, letter, asks, low }: { width: number; height: number; free: number; letter: number; asks: boolean; low: boolean }): number {
  const want = Math.round(width < 768 ? clamp(height * 0.285, 140, 300) : clamp(height * 0.35, 190, 380));
  return asks || low || height <= 620 || letter > 20 || free - want < 12 * letter ? 0 : want;
}
