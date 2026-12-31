// FLIP layout glide for Tasks rows, headings, shots, and arriving list items.
// Ported from the prototype's keep() and glide() using the exact same numbers:
// - 340 ms cubic-bezier(.16,1,.3,1) for rows/headings/actions that move position
// - 420 ms cubic-bezier(.16,1,.3,1) for .nx-shot / [data-shot] cards that resize/move
// - 200 ms with 40 + i*30 ms stagger, -6 px vertical settle for newly arriving items
// Skips anything under reduced motion or touching an Allow/permission card.
import { ALIVE, hasApprovalGuard, isReducedMotion } from './motion';

export interface RectBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

const KEYED_SELECTOR = '.nxt-row[data-task], .nx-row[data-task], #next-search-results .nx-row[data-next-search-hit], .nxt-h2, .nx-heading, .nx-shot, [data-shot]';

export function keyOf(el: Element): string {
  const shot = el.getAttribute('data-shot');
  if (shot) return `shot:${shot}`;
  const task = el.getAttribute('data-task');
  if (task) return `task:${task}`;
  const searchHit = el.getAttribute('data-next-search-hit');
  if (searchHit) return `search:${searchHit}`;
  return `${el.className}:${(el.textContent ?? '').trim().slice(0, 32)}`;
}

export function keyedElements(root: Element): Array<[string, HTMLElement]> {
  const out: Array<[string, HTMLElement]> = [];
  const list = root.querySelectorAll<HTMLElement>(KEYED_SELECTOR);
  for (const el of list) {
    if (hasApprovalGuard(el)) continue;
    out.push([keyOf(el), el]);
  }
  return out;
}

/** How far what it lies in is scrolled: where he has scrolled in between, nothing has moved. */
const scrolledBy = (el: Element): number => el.closest('.nxt-scroll')?.scrollTop ?? 0;

export function snapshotBoxes(root: Element): Map<string, RectBox> {
  const map = new Map<string, RectBox>();
  for (const [key, el] of keyedElements(root)) {
    const r = el.getBoundingClientRect();
    if (r.width > 0 && r.height > 0) {
      map.set(key, { left: r.left, top: r.top + scrolledBy(el), width: r.width, height: r.height });
    }
  }
  return map;
}

export interface GlideStats {
  moved: number;
  arrived: number;
  skipped: number;
}

/**
 * Animates elements from their previous snapshot to their current layout positions.
 * Newly arriving items fade in with a subtle -6 px rise (skipped during full page moves).
 * Returns counts for deterministic testing.
 */
export function glideTo(
  root: Element,
  before: ReadonlyMap<string, RectBox>,
  pageMoved = false,
  reduced = isReducedMotion(),
): GlideStats {
  const stats: GlideStats = { moved: 0, arrived: 0, skipped: 0 };
  if (reduced || before.size === 0) return stats;
  const items = keyedElements(root);
  let arrivalIndex = 0;

  for (const [key, el] of items) {
    if (hasApprovalGuard(el) || typeof el.animate !== 'function') {
      stats.skipped += 1;
      continue;
    }
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) continue;
    const prev = before.get(key);
    const isShot = key.startsWith('shot:');

    if (prev) {
      if (pageMoved && !isShot) continue;
      const dx = prev.left - r.left;
      const dy = prev.top - (r.top + scrolledBy(el));
      const scale = isShot && r.width > 0 ? prev.width / r.width : 1;
      if (Math.abs(dx) + Math.abs(dy) < ALIVE.glideMinPx && Math.abs(scale - 1) < 0.01) continue;
      if (!isShot && Math.hypot(dx, dy) > ALIVE.glideMaxPx) continue;
      const anim = el.animate(
        [
          { transformOrigin: '0 0', transform: `translate(${dx}px, ${dy}px)${isShot ? ` scale(${scale})` : ''}` },
          { transformOrigin: '0 0', transform: 'none' },
        ],
        { duration: isShot ? ALIVE.shotGlideMs : ALIVE.glideMs, easing: ALIVE.easeSpring },
      );
      if (isShot) {
        el.dataset.nxAliveShot = '1';
        anim.onfinish = () => { delete el.dataset.nxAliveShot; };
        anim.oncancel = () => { delete el.dataset.nxAliveShot; };
      }
      stats.moved += 1;
    } else if (!pageMoved && !isShot) {
      // Newly arrived row or heading: subtle fade + -6 px settle, staggered.
      const delay = ALIVE.arriveDelayMs + Math.min(arrivalIndex, 6) * ALIVE.arriveStaggerMs;
      arrivalIndex += 1;
      el.animate(
        [
          { opacity: 0, transform: `translateY(${-ALIVE.arriveMaxY}px)` },
          { opacity: 1, transform: 'none' },
        ],
        { duration: ALIVE.arriveMs, delay, easing: ALIVE.easeSpring, fill: 'backwards' },
      );
      stats.arrived += 1;
    }
  }
  return stats;
}
