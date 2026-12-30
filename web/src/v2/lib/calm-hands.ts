// Something that comes by itself above the page pushes it down. A press that is on its way then lands on what lies there now. So it waits until no finger is down, and half a second longer.
import { useEffect, useLayoutEffect, useRef, useState } from 'react';

/** `after`: since the last press. `most`: counted from the moment it wants to come, so that somebody who goes on tapping still sees it. From then on it only stays out of the press itself: it
 *  comes `soon` after the finger is up (its click comes a moment later than its going), or after `more`, whatever the hands do. */
export const CALM_MS = { after: 500, most: 5000, soon: 100, more: 1000 };
/** Not the time of day: that can be set. */
const clock = (): number => performance.now();

let down = false, left = -Infinity, watchers = 0;
const press = () => { down = true; };
const release = () => { if (down) { down = false; left = clock(); } };
const mouse = (e: PointerEvent) => { if (e.pointerType !== 'touch') { if (e.type === 'pointerdown') press(); else release(); } };
/** With fingers the pointer is "cancelled" as soon as the page scrolls, and the finger is still there: here it is counted. */
const touch = (e: TouchEvent) => { if (e.touches.length) press(); else release(); };
const POINTER = ['pointerdown', 'pointerup', 'pointercancel'] as const, TOUCH = ['touchstart', 'touchend', 'touchcancel'] as const;
const how = { capture: true, passive: true };
function watch(): () => void {
  const w = window;
  if ((watchers += 1) === 1) { for (const e of POINTER) w.addEventListener(e, mouse, how); for (const e of TOUCH) w.addEventListener(e, touch, how); }
  return () => { if (!(watchers -= 1)) { for (const e of POINTER) w.removeEventListener(e, mouse, how); for (const e of TOUCH) w.removeEventListener(e, touch, how); down = false; left = -Infinity; } };
}
/** Whether it may come now. `since`: when it first wanted to. */
function mayCome(since: number): boolean {
  const now = clock(), waited = now - since;
  if (waited >= CALM_MS.most + CALM_MS.more) return true;
  return !down && now - left >= (waited >= CALM_MS.most ? CALM_MS.soon : CALM_MS.after);
}

/** Whether it may be drawn. It goes at once, and it comes at once with another page (`place`): only on a page that stands there does it wait. */
export function useComesCalmly(there: boolean, place: string): boolean {
  const [was, setWas] = useState({ there, place }), since = useRef<number | null>(null);
  const now = !there || was.there || was.place !== place || mayCome(since.current ?? clock());
  useEffect(watch, []);
  useLayoutEffect(() => {
    if (now) { since.current = null; if (was.there !== there || was.place !== place) setWas({ there, place }); return undefined; }
    since.current ??= clock();
    const looks = window.setInterval(() => { if (mayCome(since.current ?? clock())) setWas({ there, place }); }, 50);
    return () => window.clearInterval(looks);
  }, [there, place, now, was]);
  return there && now;
}
