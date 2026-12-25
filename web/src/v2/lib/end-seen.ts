import { useEffect, useState, type RefObject } from 'react';

// "Its end was in view" is true of what stands on the screen now, never once and for all. A new question, more text, a turn of the phone, its keyboard, another
// height of the row of buttons: each time the end has to be in view again, right then. What fits comes on again by itself. Only scrolling takes nothing back: who
// has read to the end may look up again.

/** So long a press does nothing after the button has come on or moved: a finger that was on its way meant something else. */
export const DEAD = { ms: 500 };

/** The end stands in the part of the talk he sees, above the row that lies over its foot, and not under a keyboard. */
function endInView(end: Element, row: Element, view: Element | null): boolean {
  const e = end.getBoundingClientRect(), r = row.getBoundingClientRect(), v = view?.getBoundingClientRect();
  // A phone's keyboard can lie over the page before the page gets its new height. His own zoom hides nothing for good.
  const seen = window.visualViewport, shown = seen && seen.scale <= 1.01 ? seen : null;
  const top = Math.max(v?.top ?? 0, shown?.offsetTop ?? 0);
  const bottom = Math.min(v?.bottom ?? window.innerHeight, shown ? shown.offsetTop + shown.height : window.innerHeight);
  return e.bottom <= r.top + 2 && e.top >= top - 1 && e.bottom <= bottom + 1;
}

/** `asked`: all of what is asked, so that other words are another question. `seen`: its end was in view, and nothing has changed its place since but he himself.
 *  `open`: that is so for half a second. Without a way to tell it stays false. */
export function useEndSeen(asked: string, end: RefObject<HTMLElement | null>, foot: RefObject<HTMLElement | null>, scroller?: RefObject<HTMLElement | null>): { seen: boolean; open: boolean } {
  const [seen, setSeen] = useState('');
  const [open, setOpen] = useState('');
  useEffect(() => {
    const mark = end.current, row = foot.current, view = scroller?.current ?? null;
    if (!mark || !row || typeof IntersectionObserver === 'undefined') return undefined;
    let is = false, under = -1, look: IntersectionObserver | null = null, timer: number | undefined;
    const now = (yes: boolean) => {
      is = yes;
      window.clearTimeout(timer);
      setSeen(yes ? asked : '');
      setOpen('');
      if (yes) timer = window.setTimeout(() => setOpen(asked), DEAD.ms);
    };
    const scrolled = () => { if (!is && endInView(mark, row, view)) now(true); };
    const watch = () => {
      const height = Math.ceil(row.getBoundingClientRect().height);
      if (height === under) return;
      under = height;
      look?.disconnect();
      look = new IntersectionObserver((found) => { if (found[found.length - 1]?.isIntersecting) scrolled(); }, { root: view, rootMargin: `0px 0px -${under}px 0px` });
      look.observe(mark);
    };
    const changed = () => { now(endInView(mark, row, view)); watch(); };
    watch();
    const sizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(changed);
    sizes?.observe(row, { box: 'border-box' });
    // The question itself, for larger letters or more of them, and the talk around it.
    for (const el of [mark.parentElement, view]) if (el) sizes?.observe(el);
    view?.addEventListener('scroll', scrolled, { passive: true });
    window.visualViewport?.addEventListener('resize', changed);
    return () => {
      window.clearTimeout(timer);
      look?.disconnect(); sizes?.disconnect();
      view?.removeEventListener('scroll', scrolled);
      window.visualViewport?.removeEventListener('resize', changed);
    };
  }, [asked, end, foot, scroller]);
  return { seen: seen === asked, open: open === asked };
}
