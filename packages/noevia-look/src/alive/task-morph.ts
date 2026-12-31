// FLIP morph helpers for opening a task out of its row (and closing back)
// and opening a Made tile out of its grid slot, using prototype v62 numbers:
// - Task row <-> open title: 340 ms cubic-bezier(0.16, 1, 0.3, 1), clamped scale, max 420 px
// - Made tile -> open preview: 420 ms cubic-bezier(0.16, 1, 0.3, 1), transformOrigin 0 0
// Never runs under reduced motion, never touches an Allow card or armed button, and expires
// after 1200 ms so stale clicks never invent movement later.
import type { RectBox } from './glide';
import { ALIVE, hasApprovalGuard } from './motion';

export const MORPH_MAX_AGE_MS = 1200;

export interface PendingMorph {
  id: string;
  rect: RectBox;
  at: number;
  kind: 'task' | 'shot';
}

/** Extracts the decoded task ID from `#/agents/our-tasks/<id>`, or null on the list/other routes. */
export function taskIdFromHash(hash: string): string | null {
  const clean = hash.replace(/^#\/?/, '').split(/[?#]/, 1)[0] ?? '';
  const parts = clean.split('/');
  if (parts[0] !== 'agents' || parts[1] !== 'our-tasks' || !parts[2]) return null;
  try {
    return decodeURIComponent(parts[2]);
  } catch {
    return parts[2];
  }
}

/** Records the source rect of a clicked task row or Made tile (returns null if invalid/guarded). */
export function captureMorph(
  id: string,
  el: Element | null | undefined,
  kind: 'task' | 'shot',
  now: number,
): PendingMorph | null {
  if (!id || !el || hasApprovalGuard(el)) return null;
  const r = el.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return null;
  return {
    id,
    rect: { left: r.left, top: r.top, width: r.width, height: r.height },
    at: now,
    kind,
  };
}

/**
 * Plays a FLIP transform from `pending.rect` into `target`'s current layout box.
 * Returns true if an animation started, false if skipped (stale, reduced, guarded, tiny, or too far).
 */
export function applyMorph(
  target: HTMLElement | null | undefined,
  pending: PendingMorph | null | undefined,
  now: number,
  reduced: boolean,
): boolean {
  if (!target || !pending || reduced || hasApprovalGuard(target)) return false;
  if (now - pending.at > MORPH_MAX_AGE_MS || now < pending.at) return false;
  if (typeof target.animate !== 'function') return false;

  const r = target.getBoundingClientRect();
  if (r.width <= 0 || r.height <= 0) return false;

  const dx = pending.rect.left - r.left;
  const dy = pending.rect.top - r.top;
  const isShot = pending.kind === 'shot';
  const rawScale = isShot
    ? pending.rect.width / r.width
    : pending.rect.height / r.height;
  const scale = isShot
    ? Math.max(0.25, Math.min(2.5, rawScale))
    : Math.max(0.65, Math.min(1.4, rawScale));

  if (Math.abs(dx) + Math.abs(dy) < ALIVE.glideMinPx && Math.abs(scale - 1) < 0.02) return false;
  if (!isShot && Math.hypot(dx, dy) > ALIVE.glideMaxPx) return false;

  const duration = isShot ? ALIVE.shotGlideMs : ALIVE.glideMs;
  const anim = target.animate(
    [
      {
        transformOrigin: '0 0',
        transform: `translate(${dx}px, ${dy}px) scale(${scale})`,
      },
      {
        transformOrigin: '0 0',
        transform: 'none',
      },
    ],
    { duration, easing: ALIVE.easeSpring },
  );

  if (isShot) {
    target.dataset.nxAliveShot = '1';
    anim.onfinish = () => { delete target.dataset.nxAliveShot; };
    anim.oncancel = () => { delete target.dataset.nxAliveShot; };
  }
  return true;
}
