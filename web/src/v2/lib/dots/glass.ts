// Collects frosted glass rectangles on the page so dots behind them draw soft instead of grey.
// Her question card ([data-novie-ask]) is never glass: nothing shines through it.
import type { GlassBox } from './engine';

export function collectGlass(root: Element, ox: number, oy: number, clipTop = 0, clipBottom = Infinity): GlassBox[] {
  const out: GlassBox[] = [];
  const els = root.querySelectorAll('[data-sky-glass]');
  for (const el of els) {
    if (el.closest('[data-novie-ask]')) continue;
    // The phone's sheet lies over everything, wherever it is on its way just now: nothing else is glass then, and nothing has to be measured again when it stands.
    if (el.getAttribute('data-sky-sheet') !== null) return [{ x: -10, y: -10, w: 1e5, h: 1e5, sheet: true }];
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) continue;
    const top = Math.max(r.top, clipTop);
    const bottom = Math.min(r.bottom, clipBottom);
    if (bottom <= top) continue;
    const thick = el.getAttribute('data-sky-glass') === 'thick';
    out.push({
      x: r.left - ox,
      y: top - oy,
      w: r.width,
      h: bottom - top,
      ...(thick ? { thick: true } : {}),
    });
  }
  return out;
}
