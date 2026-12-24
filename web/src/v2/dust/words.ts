// Where words stand on the page: every text in the column, wherever it is and whatever shows it, so a new line needs no entry anywhere. Rectangles only; that there is a
// text is asked of the page, never what it says. While the page only scrolls, what has been measured once moves along and isn't measured again.
import type { Box } from './dust-world';

const SIGN = 'svg, img, video, canvas, input, textarea, pre'; // taken whole: a long piece of code has a ground of its own anyway
const MANY = 16;

/** In a long list, which runs down the page, the first part that isn't above `top` any more. */
function firstBelow(parts: HTMLCollection, top: number): number {
  let from = 0, to = parts.length;
  while (from < to) { const half = (from + to) >> 1; if (parts[half]!.getBoundingClientRect().bottom < top) from = half + 1; else to = half; }
  return from;
}

export interface Words {
  /** The lines in sight, from the column's top left corner. */
  find: (skip: readonly (Element | null)[]) => Box[];
  /** Something changed: measure again. */
  forget: () => void;
}

export function wordsOf(main: Element): Words {
  let known = new WeakMap<Element, { width: number; height: number; lines: DOMRect[]; left: number; top: number }>();
  const range = document.createRange();
  const texts = (el: Element, out: DOMRect[]) => {
    for (const node of el.childNodes) if (node.nodeType === Node.TEXT_NODE) { range.selectNode(node); out.push(...range.getClientRects()); }
  };
  // For a screen reader only: one point large, however long its text.
  const unseen = (r: DOMRect) => r.width === 1 && r.height === 1;
  return {
    forget: () => { known = new WeakMap(); },
    find: (skip) => {
      const all = main.getBoundingClientRect(), found: Box[] = [];
      const add = (r: DOMRect, x = 0, y = 0) => {
        if (r.width <= 1 || r.height <= 1 || r.bottom + y <= all.top || r.top + y >= all.bottom) return;
        found.push([Math.round(r.left + x - all.left), Math.round(r.top + y - all.top), Math.round(r.right + x - all.left), Math.round(r.bottom + y - all.top)]);
      };
      /** Everything in `el`, all of it. */
      const whole = (el: Element, r: DOMRect, out: DOMRect[]) => {
        if (skip.includes(el) || unseen(r)) return;
        if (el.matches(SIGN)) { out.push(r); return; }
        texts(el, out);
        for (const part of el.children) whole(part, part.getBoundingClientRect(), out);
      };
      const visit = (el: Element) => {
        if (skip.includes(el)) return;
        const r = el.getBoundingClientRect(), flat = !r.width || !r.height;
        if (!flat && (r.bottom < all.top || r.top > all.bottom)) return;
        // What is taller than half the page is gone through part by part, only as far as it is in sight.
        if (r.height > all.height / 2 && !el.matches(SIGN)) {
          const own: DOMRect[] = [];
          texts(el, own);
          for (const line of own) add(line);
          const parts = el.children, long = parts.length > MANY;
          for (let i = long ? firstBelow(parts, all.top) : 0; i < parts.length; i += 1) {
            if (long && parts[i]!.getBoundingClientRect().top > all.bottom) break;
            visit(parts[i]!);
          }
          return;
        }
        let it = known.get(el);
        // Without a size of its own nothing says where it went: only that there was nothing in it is remembered.
        if (!it || it.width !== r.width || it.height !== r.height || (flat && it.lines.length)) {
          it = { width: r.width, height: r.height, left: r.left, top: r.top, lines: [] };
          whole(el, r, it.lines);
          known.set(el, it);
        }
        for (const line of it.lines) add(line, r.left - it.left, r.top - it.top);
      };
      for (const part of main.children) visit(part);
      return found;
    },
  };
}
