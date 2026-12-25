import { useCallback, useLayoutEffect, useRef, useState, type RefObject } from 'react';

// "Its end was in view" is true of what stands on the screen now, never once and for all. Another question, more text, a turn of the phone, its keyboard, another
// height of the row of buttons: after any change it is no again, and yes only when the end has stood in view, uncovered and still, for a moment. Never decided while
// the page is being rearranged: turned on its side, the end lay in view before the talk had gone back to what he was reading, and nobody ever saw it.
// What fits is seen by itself. Only scrolling takes nothing back: who has read to the end may look up again. The same rule as components/use-seen.ts, for a talk with a
// row of buttons over its foot.

/** How long the end must stand still in view. */
export const HOLD = { ms: 150 };
/** So long a press does nothing after the button has come on or moved: a finger that was on its way meant something else. */
export const DEAD = { ms: 500 };
const LOOK = 50;
/** Where the last line is touched to see whether something lies over it: along its width, and up its height. */
const ACROSS = [0.05, 0.25, 0.5, 0.75, 0.95], UP = [2, 12, 22];

/** Where the end stands, if it is in the part of the talk he sees, above the row that lies over its foot, not under a keyboard and not covered; otherwise null. */
function placeInView(end: Element, row: Element, view: Element | null): string | null {
  const e = end.getBoundingClientRect(), r = row.getBoundingClientRect(), v = view?.getBoundingClientRect();
  // A phone's keyboard can lie over the page before the page gets its new height. His own zoom hides nothing for good.
  const seen = window.visualViewport, shown = seen && seen.scale <= 1.01 ? seen : null;
  const top = Math.max(v?.top ?? 0, shown?.offsetTop ?? 0);
  const bottom = Math.min(v?.bottom ?? window.innerHeight, shown ? shown.offsetTop + shown.height : window.innerHeight);
  if (e.bottom > r.top + 2 || e.top < top - 1 || e.bottom > bottom + 1) return null;
  const covered = (x: number, y: number): boolean => {
    const hit = y > top ? document.elementFromPoint?.(x, y) : null;
    // What is asked about comes before its end; what follows it and still lies up here covers it.
    return !!hit && !hit.contains(end) && !!(end.compareDocumentPosition(hit) & Node.DOCUMENT_POSITION_FOLLOWING);
  };
  if (ACROSS.some((a) => UP.some((up) => covered(e.left + e.width * a, e.top - up)))) return null;
  return [e.top, r.top, r.height, top, bottom].map(Math.round).join(' ');
}

type At = 'unknown' | 'below' | 'seen';
/** `asked`: all of what is asked, so that other words are another question. `below`: its end is known not to be in view, so the page says that it goes on. `open`: it was
 *  seen, and half a second has gone by. `allows` says the same at the very moment of a press. Without a way to tell it stays `below`. */
export function useEndSeen(asked: string, end: RefObject<HTMLElement | null>, foot: RefObject<HTMLElement | null>, scroller?: RefObject<HTMLElement | null>): { below: boolean; open: boolean; allows: () => boolean } {
  const [says, setSays] = useState<{ asked: string; at: At; open: boolean }>({ asked: '', at: 'unknown', open: false });
  const now = useRef('');
  useLayoutEffect(() => {
    const mark = end.current, row = foot.current, view = scroller?.current ?? null;
    let at: At = 'unknown', near: boolean | null = null, since = 0, place: string | null = null, dead: number | undefined;
    const say = (next: At) => {
      if (at === next) return;
      at = next;
      now.current = '';
      window.clearTimeout(dead);
      setSays({ asked, at, open: false });
      if (at === 'seen') dead = window.setTimeout(() => { now.current = asked; setSays({ asked, at: 'seen', open: true }); }, DEAD.ms);
    };
    now.current = '';
    if (!mark || !row) return undefined;
    if (typeof IntersectionObserver === 'undefined') { say('below'); return undefined; }
    const look = () => {
      if (at === 'seen' || near === null) return;
      const is = near ? placeInView(mark, row, view) : null;
      if (is === null) { place = null; say('below'); return; }
      if (is !== place) { place = is; since = performance.now(); return; }
      // Until then it isn't said to be below: what fits would flash "It goes on below".
      if (performance.now() - since >= HOLD.ms) say('seen');
    };
    const changed = () => { place = null; if (at === 'seen') say('unknown'); };
    // An iPhone can move what he sees of the page and say only that. His own zoom is no such thing.
    const panned = () => { if ((window.visualViewport?.scale ?? 1) <= 1.01) changed(); };
    const watch = new IntersectionObserver((found) => { near = !!found[found.length - 1]?.isIntersecting; look(); }, { root: view });
    watch.observe(mark);
    const timer = window.setInterval(look, LOOK);
    const sizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(changed);
    sizes?.observe(row, { box: 'border-box' });
    // The question itself, the talk around it, and all that stands in the talk: something above it that is ready late moves it too.
    for (const el of [mark.parentElement, view, view?.firstElementChild]) if (el) sizes?.observe(el);
    window.addEventListener('resize', changed);
    window.visualViewport?.addEventListener('resize', changed);
    window.visualViewport?.addEventListener('scroll', panned);
    return () => {
      now.current = '';
      window.clearTimeout(dead); window.clearInterval(timer);
      watch.disconnect(); sizes?.disconnect();
      window.removeEventListener('resize', changed);
      window.visualViewport?.removeEventListener('resize', changed);
      window.visualViewport?.removeEventListener('scroll', panned);
    };
  }, [asked, end, foot, scroller]);
  const allows = useCallback(() => now.current === asked, [asked]);
  const mine = says.asked === asked;
  return { below: mine && says.at === 'below', open: mine && says.open, allows };
}
