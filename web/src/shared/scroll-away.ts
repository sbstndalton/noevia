// #177 (port of noevia#2906): leaving "follow the stream" on an upward wheel or key, before the scroll moves.
//
// A wheel or navigation key is applied by the browser as a scroll animation, so for its first few ms
// scrollTop still equals what the app last wrote. A streamed chunk landing in that window used to pin the
// view to the bottom again, which cancels the animation. These are the pure decisions; the chat surface
// keeps the refs and the DOM.

/** The bits of an element these checks read (a real HTMLElement fits). */
export interface ScrollBox { scrollHeight: number; clientHeight: number; scrollTop: number; parentElement?: ScrollBox | null }

/** How close to the end still counts as "at the end" (px). */
export const END_THRESHOLD = 80;

export const isNearEnd = (box: Pick<ScrollBox, 'scrollHeight' | 'clientHeight' | 'scrollTop'>, threshold = END_THRESHOLD): boolean =>
  box.scrollHeight - box.scrollTop - box.clientHeight < threshold;

/** Is the way up still open to the transcript itself: it overflows, and no nested scroller under `target` (a code block
 *  that can still scroll up; `scrollTop > 0` means it is a scroll container) takes the movement first. */
function scrollsTranscriptUp(scroller: ScrollBox, target: unknown): boolean {
  if (scroller.scrollHeight <= scroller.clientHeight) return false;
  for (let node = target as ScrollBox | null | undefined; node && node !== scroller; node = node.parentElement) {
    if (node.scrollTop > 0) return false;
  }
  return true;
}

/** Does this wheel turn the reader away from the stream? An upward wheel does, at once. Not counted: a wheel the
 *  scroller will not act on (nothing overflows), one a nested scroller consumes first, or a Ctrl-wheel (pinch-zoom and
 *  browser zoom arrive as a wheel with `ctrlKey` and scroll nothing). */
export function wheelLeavesEnd(deltaY: number, scroller: ScrollBox, target: unknown, ctrlKey = false): boolean {
  if (!(deltaY < 0) || ctrlKey) return false;
  return scrollsTranscriptUp(scroller, target);
}

/** How far a finger must travel down the screen before it counts as dragging the content up (px). */
export const TOUCH_SLOP = 4;

/** A touch has no wheel event, so a slow upward drag (finger moving DOWN the screen, content scrolling UP) is judged from
 *  where the finger started and where it is now, by the same overflow and nested-scroller rules as the wheel. */
export function touchLeavesEnd(startY: number, currentY: number, scroller: ScrollBox, target: unknown): boolean {
  if (!(currentY - startY > TOUCH_SLOP)) return false;
  return scrollsTranscriptUp(scroller, target);
}

const UP_KEYS = new Set(['ArrowUp', 'PageUp', 'Home']);

export interface KeyLike { key: string; target: unknown; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean; shiftKey?: boolean }

/** A navigation key that scrolls up (smoothly, like a wheel) when pressed on the scroller or something in it, unless it is
 *  typing in a text field or a shortcut with a modifier. */
export function keyLeavesEnd(e: KeyLike, scroller: ScrollBox): boolean {
  if (!UP_KEYS.has(e.key) || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return false;
  if (scroller.scrollHeight <= scroller.clientHeight) return false;
  const t = e.target as { tagName?: string; isContentEditable?: boolean } | null;
  if (t && (t.isContentEditable || (typeof t.tagName === 'string' && /^(INPUT|TEXTAREA|SELECT)$/i.test(t.tagName)))) return false;
  return true;
}

export interface ScrollOutcome {
  /** Keep the "the reader scrolled away" flag. */
  away: boolean;
  /** Whether the view counts as at the end; `null` means leave the follow state as it is. */
  end: boolean | null;
}

/** What a scroll event means. While the away flag is set, a scroll that is still moving up and is still inside the
 *  threshold (the first frames of the wheel animation) is not a return to the end; any other scroll ends the flag. */
export function reconcileScroll(away: boolean, previousTop: number, box: Pick<ScrollBox, 'scrollHeight' | 'clientHeight' | 'scrollTop'>): ScrollOutcome {
  const near = isNearEnd(box);
  if (away && box.scrollTop < previousTop && near) return { away: true, end: null };
  return { away: false, end: near };
}
