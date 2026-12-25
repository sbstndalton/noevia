import { useEffect, useState, type RefObject } from 'react';

// One rule for "its end was in view", for every question that allows only after it was read. The browser says when the end comes near; what it can't say is looked at
// here, again and again until it was seen, so that nothing measured before a turn of the phone, a bigger text or a growing box is ever used:
// - a phone's keyboard lies over the page, and the browser counts what is under it as in view;
// - something drawn over the text (a row that stays at the bottom, a floating button) hides it.

/** How long the end must stay in view: a page that is just being rearranged shows it for a moment. Tests shorten it. */
export const HOLD = { ms: 150 };
const LOOK = 100;
/** Where the last line is touched to see what lies there: along its width, and up its height. */
const ACROSS = [0.05, 0.25, 0.5, 0.75, 0.95];
const UP = [2, 12, 22];

/** Whether the end stands in the part of the page he sees, and nothing that comes after it is drawn over the last line. */
export function endIsFree(end: HTMLElement): boolean {
  const r = end.getBoundingClientRect();
  const vv = window.visualViewport;
  // His own zoom hides nothing for good: the height is taken back to the page's, so that only a keyboard counts.
  const zoomed = !!vv && vv.scale > 1.01;
  const top = vv && !zoomed ? vv.offsetTop : 0;
  const bottom = top + (vv ? vv.height * (zoomed ? vv.scale : 1) : window.innerHeight);
  if (r.top < top - 1 || r.bottom > bottom + 1) return false;
  const over = (x: number, y: number): boolean => {
    const hit = y > top ? document.elementFromPoint?.(x, y) : null;
    // What is asked about comes before its end; what follows it and still lies up here covers it.
    return !!hit && !hit.contains(end) && !!(end.compareDocumentPosition(hit) & Node.DOCUMENT_POSITION_FOLLOWING);
  };
  return !ACROSS.some((a) => UP.some((up) => over(r.left + r.width * a, r.top - up)));
}

/** Where on the page the end is tried, from the middle outwards. */
const PLACES = [0.5, 0.35, 0.65, 0.2, 0.8];
const roomGiven = new Map<HTMLElement, string>();
function scrollerOf(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p; p = p.parentElement) if (/(auto|scroll)/.test(getComputedStyle(p).overflowY)) return p;
  return null;
}

/** "It goes on below": brings the end to where nothing lies over it. If a notice covers it wherever the page can be scrolled to, the page gets room below for as long as
 *  the question waits, so that he is never kept from an answer. */
export function showEnd(end: HTMLElement | null): void {
  if (!end) return;
  end.scrollIntoView({ block: 'center' });
  if (endIsFree(end)) return;
  const box = scrollerOf(end);
  if (!box) return;
  const tried = () => PLACES.some((at) => {
    const b = box.getBoundingClientRect();
    box.scrollTop += end.getBoundingClientRect().top - (b.top + b.height * at);
    const r = end.getBoundingClientRect();
    return r.top >= b.top && r.bottom <= b.bottom && endIsFree(end);
  });
  if (tried()) return;
  if (!roomGiven.has(box)) roomGiven.set(box, box.style.paddingBottom);
  // More than is needed: the line that led here goes away afterwards, and the text must not slide back under the notice.
  box.style.paddingBottom = `${Math.round(box.clientHeight * 1.2)}px`;
  tried();
}
function takeRoomBack(): void {
  for (const [box, was] of roomGiven) box.style.paddingBottom = was;
  roomGiven.clear();
}

/** Whether the end of the action `id` has been in view, wherever it stands and scrolls: not known in the first moment, then `below` or `seen`. Without a way to tell it
 *  stays `below`. An action that got longer is another one: give it another `id`. `moved`: the end is another element now. */
export function useSeen(id: string, end: RefObject<HTMLElement | null>, moved = false): 'unknown' | 'below' | 'seen' {
  const [seen, setSeen] = useState('');
  const [below, setBelow] = useState('');
  useEffect(() => {
    const el = end.current;
    if (!id || seen === id || !el) return undefined;
    if (typeof IntersectionObserver === 'undefined') { setBelow(id); return undefined; }
    let near: boolean | null = null;
    let since: number | null = null;
    const look = () => {
      if (near === null) return;
      if (!near || !endIsFree(el)) { since = null; setBelow(id); return; }
      since ??= performance.now();
      // Not said to be below meanwhile: what fits would flash "It goes on below".
      if (performance.now() - since >= HOLD.ms) setSeen(id);
    };
    const observer = new IntersectionObserver((found) => { near = !!found[found.length - 1]?.isIntersecting; look(); });
    observer.observe(el);
    const timer = window.setInterval(look, LOOK);
    return () => { observer.disconnect(); window.clearInterval(timer); };
  }, [id, seen, end, moved]);
  useEffect(() => takeRoomBack, [id]);
  return id && seen === id ? 'seen' : below === id ? 'below' : 'unknown';
}
