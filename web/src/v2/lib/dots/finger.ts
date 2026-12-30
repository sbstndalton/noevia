// Passive finger and mouse listener for background dots on pages using Sky.
// Moves dots only on bare ground, never blocks scrolling or zooming, and sends a ring on a short tap.
const NOT_THE_GROUND = 'button, a, input, textarea, select, summary, label, pre, [role="button"], [data-novie-ask], [data-sky-solid]';
const TAP = { ms: 300, px: 8 } as const;

export interface FingerPoint { x: number; y: number; tap?: boolean }

export function listenFinger(
  el: HTMLElement,
  blocked: () => boolean,
  onFinger: (at: FingerPoint | null) => void,
  onScrolledAt?: () => number,
): () => void {
  const isGround = (x: number, y: number): boolean => {
    if (blocked()) return false;
    if (document.documentElement.hasAttribute('data-short-viewport') && document.activeElement?.matches('input, textarea, [contenteditable="true"]')) return false;
    const on = document.elementFromPoint(x, y);
    return !!on && el.contains(on) && !on.closest(NOT_THE_GROUND);
  };
  let began: { x: number; y: number; at: number } | null = null;
  let next: { x: number; y: number } | null = null;
  let soon = 0, free = false, looked = 0;

  const moves = (x: number, y: number) => {
    next = { x, y };
    soon ||= requestAnimationFrame(() => {
      soon = 0;
      const p = next, now = performance.now();
      next = null;
      if (!p) return;
      const went = onScrolledAt ? onScrolledAt() : -Infinity;
      if (now - went > 200 || now - looked > 120) {
        free = isGround(p.x, p.y);
        looked = now;
      }
      onFinger(free && !blocked() ? p : null);
    });
  };
  const ups = (x: number, y: number, at: number) => {
    const f = began;
    began = null;
    next = null;
    onFinger(null);
    if (f && at - f.at < TAP.ms && Math.hypot(x - f.x, y - f.y) < TAP.px && isGround(x, y)) {
      onFinger({ x, y, tap: true });
    }
  };
  const touched = (e: TouchEvent) => {
    const one = e.touches.length === 1 ? e.touches[0] : null;
    const last = e.changedTouches[0];
    if (e.type === 'touchend' && !e.touches.length && last) {
      ups(last.clientX, last.clientY, e.timeStamp);
      return;
    }
    if (!one || e.type === 'touchcancel') {
      began = null;
      next = null;
      onFinger(null);
      return;
    }
    if (e.type === 'touchstart') began = { x: one.clientX, y: one.clientY, at: e.timeStamp };
    moves(one.clientX, one.clientY);
  };
  const mouse = (e: PointerEvent) => {
    if (e.pointerType !== 'mouse') return;
    if (e.type === 'pointerdown') began = { x: e.clientX, y: e.clientY, at: e.timeStamp };
    if (e.type === 'pointerup') ups(e.clientX, e.clientY, e.timeStamp);
    else if (e.type === 'pointerleave') { next = null; onFinger(null); }
    else moves(e.clientX, e.clientY);
  };
  const TOUCH = ['touchstart', 'touchmove', 'touchend', 'touchcancel'] as const;
  const MOUSE = ['pointerdown', 'pointermove', 'pointerup', 'pointerleave'] as const;
  for (const n of TOUCH) el.addEventListener(n, touched, { passive: true });
  for (const n of MOUSE) el.addEventListener(n, mouse, { passive: true });
  return () => {
    cancelAnimationFrame(soon);
    for (const n of TOUCH) el.removeEventListener(n, touched);
    for (const n of MOUSE) el.removeEventListener(n, mouse);
  };
}
