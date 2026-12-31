// Collects frosted glass rectangles on the page so dots behind them draw soft instead of grey.
// Approval/question cards ([data-novie-ask] by default) are never glass: nothing shines through them.
import type { GlassBox } from './engine';

export interface GlassSelectors {
  /** Selector matching frosted glass elements. */
  glass?: string;
  /** Ancestor selector excluded from glass softening (e.g. approval/question cards). */
  exclude?: string;
  /** Attribute marking a full-viewport sheet overlay. */
  sheetAttr?: string;
  /** Attribute checked against `thickValue` for heavier frost softening. */
  thickAttr?: string;
  /** Attribute value enabling thick frost softening. */
  thickValue?: string;
}

const DEFAULTS: Required<GlassSelectors> = {
  glass: '[data-sky-glass]',
  exclude: '[data-novie-ask]',
  sheetAttr: 'data-sky-sheet',
  thickAttr: 'data-sky-glass',
  thickValue: 'thick',
};

export function collectGlass(
  root: Element,
  ox: number,
  oy: number,
  clipTop = 0,
  clipBottom = Infinity,
  selectors?: GlassSelectors,
): GlassBox[] {
  const cfg = selectors ? { ...DEFAULTS, ...selectors } : DEFAULTS;
  const out: GlassBox[] = [];
  const els = root.querySelectorAll(cfg.glass);
  for (const el of els) {
    if (cfg.exclude && el.closest(cfg.exclude)) continue;
    // A full-screen sheet lies over everything: nothing else is glass then.
    if (cfg.sheetAttr && el.getAttribute(cfg.sheetAttr) !== null) return [{ x: -10, y: -10, w: 1e5, h: 1e5, sheet: true }];
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) continue;
    const top = Math.max(r.top, clipTop);
    const bottom = Math.min(r.bottom, clipBottom);
    if (bottom <= top) continue;
    const thick = cfg.thickAttr ? el.getAttribute(cfg.thickAttr) === cfg.thickValue : false;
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
