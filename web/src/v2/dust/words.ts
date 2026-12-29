// Words that reach into the band of sky, whatever shows them, so a new line needs no entry anywhere. Rectangles only; that there is a text is asked of the page, never what it
// says. Everything outside the band is passed over by its rectangle alone.
import type { Box } from './dust-world';

const SIGN = 'svg, img, video, canvas, input, textarea, pre'; // taken whole: a long piece of code has a ground of its own anyway
const MANY = 16;

/** In a long list, which runs down the page, the first part that isn't above `top` any more. */
function firstBelow(parts: HTMLCollection, top: number): number {
  let from = 0, to = parts.length;
  while (from < to) { const half = (from + to) >> 1; if (parts[half]!.getBoundingClientRect().bottom < top) from = half + 1; else to = half; }
  return from;
}

/** The lines of `main` in `all` (the band), from its top left corner. */
export function wordsIn(main: Element, all: DOMRect, skip: readonly (Element | null)[]): Box[] {
  const found: Box[] = [], range = document.createRange();
  const add = (r: DOMRect) => {
    if (r.width <= 1 || r.height <= 1 || r.bottom <= all.top || r.top >= all.bottom) return;
    found.push([Math.round(r.left - all.left), Math.round(r.top - all.top), Math.round(r.right - all.left), Math.round(r.bottom - all.top)]);
  };
  const visit = (el: Element) => {
    if (skip.includes(el)) return;
    const r = el.getBoundingClientRect();
    // For a screen reader only: one point large, however long its text. What has no size of its own may still hold something that has.
    if (r.width === 1 && r.height === 1) return;
    if (r.width && r.height && (r.bottom < all.top || r.top > all.bottom)) return;
    if (el.matches(SIGN)) { add(r); return; }
    for (const node of el.childNodes) if (node.nodeType === Node.TEXT_NODE) { range.selectNode(node); for (const line of range.getClientRects()) add(line); }
    const parts = el.children, long = parts.length > MANY;
    for (let i = long ? firstBelow(parts, all.top) : 0; i < parts.length; i += 1) {
      if (long && parts[i]!.getBoundingClientRect().top > all.bottom) break;
      visit(parts[i]!);
    }
  };
  for (const part of main.children) visit(part);
  return found;
}
