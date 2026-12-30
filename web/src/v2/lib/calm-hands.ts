// Something that comes by itself above the page pushes it down. A press that is on its way then lands on what lies there now. So it waits until no finger is down, and half a second longer.
import { useEffect, useLayoutEffect, useState } from 'react';

/** `after`: since the last press. `most`: a finger that is held down, or whose going was never told, holds nothing back for longer. */
export const CALM_MS = { after: 500, most: 5000 };

let down = 0, left = -Infinity, watchers = 0;
const press = () => { down ||= Date.now(); };
const release = () => { if (down) { down = 0; left = Date.now(); } };
const mouse = (e: PointerEvent) => { if (e.pointerType !== 'touch') { if (e.type === 'pointerdown') press(); else release(); } };
/** With fingers the pointer is "cancelled" as soon as the page scrolls, and the finger is still there: here it is counted. */
const touch = (e: TouchEvent) => { if (e.touches.length) press(); else release(); };
const POINTER = ['pointerdown', 'pointerup', 'pointercancel'] as const, TOUCH = ['touchstart', 'touchend', 'touchcancel'] as const;
const how = { capture: true, passive: true };
function watch(): () => void {
  const w = window;
  if ((watchers += 1) === 1) { for (const e of POINTER) w.addEventListener(e, mouse, how); for (const e of TOUCH) w.addEventListener(e, touch, how); }
  return () => { if (!(watchers -= 1)) { for (const e of POINTER) w.removeEventListener(e, mouse, how); for (const e of TOUCH) w.removeEventListener(e, touch, how); down = 0; left = -Infinity; } };
}
/** How long until nobody's press can be meant for what stood there before. */
function until(): number {
  const now = Date.now();
  if (down) return Math.max(0, Math.min(100, down + CALM_MS.most - now));
  return Math.min(CALM_MS.after, Math.max(0, left + CALM_MS.after - now));
}

/** Whether it may be drawn. It goes at once, and it comes at once with another page (`place`): only on a page that stands there does it wait. */
export function useComesCalmly(there: boolean, place: string): boolean {
  const [was, setWas] = useState({ there, place });
  const now = !there || was.there || was.place !== place || until() === 0;
  useEffect(watch, []);
  useLayoutEffect(() => {
    if (was.there === there && was.place === place) return undefined;
    if (now) { setWas({ there, place }); return undefined; }
    let timer = 0;
    const look = () => { const ms = until(); if (ms) timer = window.setTimeout(look, ms); else setWas({ there, place }); };
    look();
    return () => window.clearTimeout(timer);
  }, [there, place, now, was]);
  return there && now;
}
