// Where the picture lies: from below what she is doing down to where the talk begins when it is at its top, behind everything. And how much of the talk's own top stays free for it: only
// what takes nothing from him.
const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
/** A good quarter of a phone, a third of a computer. */
export const share = (width: number, height: number): number => Math.round(width < 768 ? clamp(height * 0.285, 140, 300) : clamp(height * 0.35, 190, 380));
/** How high the picture's place is; `free` is what lies between the top of the talk and the message box. It is the same whether the talk leaves its top free just now or not, so the
 *  picture never changes its size for that. */
export const pictureHeight = (width: number, height: number, free: number): number => Math.max(0, Math.round(Math.min(free, height <= 620 ? 170 : share(width, height))));
/** What stays free above the oldest words. Nothing while her question stands, on a low view (the keyboard too), or when large letters need it. `letter`: the size of the page's letters. */
export function freeTop({ width, height, free, letter, asks, low }: { width: number; height: number; free: number; letter: number; asks: boolean; low: boolean }): number {
  const want = share(width, height);
  return asks || low || height <= 620 || letter > 20 || free - want < 12 * letter ? 0 : want;
}
