import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';

// One rule for "its end was in view", for every question that allows only after it was read. The browser says when the end comes near; what it can't say is looked at
// here, again and again for as long as the question waits, so that nothing measured before a turn of the phone, a bigger text or a growing box is ever used:
// - a phone's keyboard lies over the page, and the browser counts what is under it as in view;
// - something drawn over the text (a row that stays at the bottom, a floating button) hides it.

/** How long the end must stand still in view, and be drawn there: a page that is being rearranged (turned, following an answer, going back to its place) has it there for a
 *  moment, sometimes without ever showing it. Tests shorten it to nothing. */
export const HOLD = { ms: 150 };
const LOOK = 100;
/** Where the last line is touched to see what lies there: along its width, and up its height. */
const ACROSS = [0.05, 0.25, 0.5, 0.75, 0.95];
const UP = [2, 12, 22];

/** What is drawn at this place and comes after the end, if anything. What is asked about comes before its end; what follows it and still lies up here covers it. */
function overIt(end: HTMLElement, x: number, y: number): Element | null {
  const hit = document.elementFromPoint?.(x, y);
  return hit && !hit.contains(end) && end.compareDocumentPosition(hit) & Node.DOCUMENT_POSITION_FOLLOWING ? hit : null;
}
/** Whether the end stands in the part of the page he sees, with most of the last line, and nothing is drawn over that. */
export function endIsFree(end: HTMLElement): boolean {
  const r = end.getBoundingClientRect();
  const vv = window.visualViewport;
  // His own zoom hides nothing for good: the height is taken back to the page's, so that only a keyboard counts.
  const zoomed = !!vv && vv.scale > 1.01;
  const top = vv && !zoomed ? vv.offsetTop : 0;
  const bottom = top + (vv ? vv.height * (zoomed ? vv.scale : 1) : window.innerHeight);
  if (r.top < top - 1 || r.bottom > bottom + 1) return false;
  // Something without a height shows nothing, and the browser itself says that the end is not in view.
  const b = scrollerOf(end)?.getBoundingClientRect();
  if (b && b.height > 0 && r.top - b.top < UP[1]) return false;
  const over = (x: number, y: number): boolean => y > top && !!overIt(end, x, y);
  return !ACROSS.some((a) => UP.some((up) => over(r.left + r.width * a, r.top - up)));
}
/** Where that begins which lies over the last line: the whole of it, not only the part that was touched. */
function lidOver(end: HTMLElement): number | null {
  const r = end.getBoundingClientRect(), tops: number[] = [];
  for (const a of ACROSS) for (const up of UP) {
    let lid = overIt(end, r.left + r.width * a, r.top - up);
    while (lid?.parentElement && !lid.parentElement.contains(end)) lid = lid.parentElement;
    if (lid) tops.push(lid.getBoundingClientRect().top);
  }
  return tops.length ? Math.min(...tops) : null;
}

/** Where on the page the end is tried, from the middle outwards. */
const PLACES = [0.5, 0.35, 0.65, 0.2, 0.8];
const roomGiven = new Set<HTMLElement>();
function scrollerOf(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p; p = p.parentElement) if (/(auto|scroll)/.test(getComputedStyle(p).overflowY)) return p;
  return null;
}

/** "It goes on below": brings the end to where nothing lies over it. What lies there may be the answers themselves, in a row that stays at the bottom: then the end comes
 *  right above them, and they stay where they are. If a notice covers it wherever the page can be scrolled to, the page gets room below for as long as the question waits. That
 *  is an empty block after everything (tokens.css) and no padding: a row that stays at the bottom stands above the padding, and would go out of sight with "Decline" in it.
 *  Where there is no place for the end at all, nothing is moved for it: he can still decline, and allow once the keyboard is gone. */
export function showEnd(end: HTMLElement | null): void {
  if (!end) return;
  end.scrollIntoView({ block: 'center' });
  if (endIsFree(end)) return;
  const box = scrollerOf(end);
  if (!box) return;
  const to = (y: number): boolean => {
    box.scrollTop += end.getBoundingClientRect().bottom - y;
    const b = box.getBoundingClientRect(), r = end.getBoundingClientRect();
    return r.top >= b.top && r.bottom <= b.bottom && endIsFree(end);
  };
  const tried = () => PLACES.some((at) => { const b = box.getBoundingClientRect(); return to(b.top + b.height * at); });
  const lid = lidOver(end);
  if (lid !== null && to(lid)) return;
  if (tried()) return;
  // More than is needed: the line that led here goes away afterwards, and the text must not slide back under the notice.
  box.style.setProperty('--question-room', `${Math.round(box.clientHeight * 1.2)}px`);
  box.dataset.questionRoom = '';
  roomGiven.add(box);
  if (tried()) return;
  takeRoomBack();
  end.scrollIntoView({ block: 'center' });
}
function takeRoomBack(): void {
  for (const box of roomGiven) { box.style.removeProperty('--question-room'); delete box.dataset.questionRoom; }
  roomGiven.clear();
}

/** What the text, the page and its scroller measure. Scrolling changes nothing here. */
interface Shape { text: number; wide: number; page: [number, number, number]; box: number }
function shapeOf(end: HTMLElement): Shape {
  const r = end.getBoundingClientRect();
  const around = (end.parentElement ?? end).getBoundingClientRect();
  const vv = window.visualViewport;
  return { text: r.top - around.top, wide: around.width, page: [window.innerWidth, window.innerHeight, vv ? vv.height * vv.scale : 0], box: scrollerOf(end)?.clientHeight ?? 0 };
}
/** A rounded pixel, or what his zoom leaves over, is no change. */
const differs = (a: number, b: number): boolean => Math.abs(a - b) > Math.max(2, 0.01 * Math.abs(b));
/** Whether something came in between: the text grew or runs differently, the phone was turned, the keyboard came or went, or something took room from the talk. More room
 *  for the talk is no such thing: the line "It goes on below" goes away when the end was seen. */
const changed = (was: Shape, now: Shape): boolean => Math.abs(now.text - was.text) > 2 || differs(now.wide, was.wide) || now.page.some((x, i) => differs(x, was.page[i])) || was.box - now.box > 2;

/** Every word from the start of the text to its end. */
function wordsBefore(end: HTMLElement): string {
  if (!end.parentElement) return '';
  let words = '';
  for (let n = end.parentElement.firstChild; n && n !== end; n = n.nextSibling) if (n.nodeType !== Node.COMMENT_NODE) words += n.textContent;
  return words;
}

type Seen = 'unknown' | 'below' | 'seen';
/** Whether he has the end of the question `id` before him: not known in the first moment, then `below` or `seen`. Without a way to tell it stays `below`.
 *  Scrolling up again takes nothing back. But "seen" never sticks (Security, Dec 25, 2026): with another question, other words under the same `id`, a text that grew, or a page that changed its shape, the
 *  end must be in view once more. What fits is seen by itself, without any scrolling. `moved`: the end is another element now. */
export function useSeen(id: string, end: RefObject<HTMLElement | null>, moved = false): Seen {
  const [says, setSays] = useState<{ id: string; at: Seen }>({ id: '', at: 'unknown' });
  const check = useRef(() => undefined as void);
  useLayoutEffect(() => {
    const el = end.current;
    let at: Seen = 'unknown';
    const say = (next: Seen) => { at = next; setSays((was) => (was.id === id && was.at === next ? was : { id, at: next })); };
    say('unknown');
    check.current = () => undefined;
    if (!id || !el) return undefined;
    if (typeof IntersectionObserver === 'undefined') { say('below'); return undefined; }
    let near: boolean | null = null;
    /** Since when it stands still in view, where, and whether two frames were drawn with it. */
    let since: number | null = null;
    let where = 0;
    let drawn = false;
    let frame = 0;
    const start = () => {
      since = performance.now(); where = el.getBoundingClientRect().top; drawn = false;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => { frame = requestAnimationFrame(() => { drawn = true; }); });
    };
    let shape = shapeOf(el);
    const look = () => {
      const now = shapeOf(el);
      if (changed(shape, now)) { since = null; if (at === 'seen') say('unknown'); }
      shape = at === 'seen' ? { ...shape, box: Math.max(shape.box, now.box) } : now;
      if (near === null || at === 'seen') return;
      if (!near || !endIsFree(el)) { since = null; say('below'); return; }
      if (since === null || Math.abs(el.getBoundingClientRect().top - where) > 1) start();
      // Not said to be below meanwhile: what fits would flash "It goes on below".
      if (HOLD.ms === 0 || (drawn && performance.now() - since! >= HOLD.ms)) say('seen');
    };
    // Other words under the same question (a card that is updated, a streamed text), however long they are: read by nobody yet.
    let words = wordsBefore(el);
    const read = () => {
      const now = wordsBefore(el);
      if (now !== words) { words = now; since = null; if (at === 'seen') say('unknown'); }
      look();
    };
    check.current = read;
    const written = typeof MutationObserver === 'undefined' || !el.parentElement ? null : new MutationObserver(read);
    if (el.parentElement) written?.observe(el.parentElement, { subtree: true, childList: true, characterData: true });
    const observer = new IntersectionObserver((found) => { near = !!found[found.length - 1]?.isIntersecting; look(); });
    observer.observe(el);
    // Also there and back again between two looks.
    const scrolled = (e: Event) => { if (e.target instanceof Node && e.target.contains(el)) since = null; };
    document.addEventListener('scroll', scrolled, { capture: true, passive: true });
    const timer = window.setInterval(look, LOOK);
    window.addEventListener('resize', look);
    window.visualViewport?.addEventListener('resize', look);
    return () => { observer.disconnect(); written?.disconnect(); window.clearInterval(timer); cancelAnimationFrame(frame); document.removeEventListener('scroll', scrolled, true); window.removeEventListener('resize', look); window.visualViewport?.removeEventListener('resize', look); };
  }, [id, end, moved]);
  // Whatever is drawn anew may be longer: looked at before he sees it.
  useLayoutEffect(() => check.current());
  useEffect(() => takeRoomBack, [id]);
  return says.id === id && id ? says.at : 'unknown';
}
