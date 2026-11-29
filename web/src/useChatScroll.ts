import { useLayoutEffect, useRef, useState } from 'react';

/** How close to the bottom (in px) still counts as "at the bottom" for follow purposes — a
 *  reader who has scrolled up even slightly is deliberately reading something else. */
export const FOLLOW_THRESHOLD_PX = 48;

/** Pure: is this scroll position within the follow threshold of the bottom? Exported so the
 *  threshold itself has a test independent of any DOM or React wiring. */
export function isAtBottom(scrollHeight: number, clientHeight: number, scrollTop: number, threshold = FOLLOW_THRESHOLD_PX): boolean {
  return scrollHeight - clientHeight - scrollTop < threshold;
}

/** Pure follow-state transition (#387). A scroll position change caused by the reader decides
 *  the next state outright — away from the bottom turns follow off, back at the bottom turns it
 *  on. A change caused by the app's own "scroll to newest" write must never feed back into this
 *  decision, or the effect's own write would re-arm itself every time and the reader's scroll-up
 *  could never stick (which is exactly what the effect did before this fix, since writing
 *  `scrollTop` fires a native `scroll` event like any other). */
export function nextFollowState(current: boolean, atBottom: boolean, causedByUser: boolean): boolean {
  return causedByUser ? atBottom : current;
}

/** The bits of a DOM element the wheel/keyboard intent checks read (a real HTMLElement fits). */
export interface ScrollBox { scrollHeight: number; clientHeight: number; scrollTop: number; parentElement: ScrollBox | null }

/** Pure (#2906): does this wheel turn the reader away from the stream? An upward wheel does, at
 *  once, without waiting for `scrollTop` to move: the browser applies a wheel as a scroll animation,
 *  so for the first few ms the position still equals what this hook last wrote, and a streamed chunk
 *  landing then would pin to the bottom again and cancel the animation. Not counted: a wheel the
 *  scroller is not going to act on (nothing overflows) or one a nested scroller consumes first (a
 *  code block that can still scroll up; `scrollTop > 0` means it is a scroll container). */
export function wheelLeavesBottom(deltaY: number, scroller: ScrollBox, target: unknown): boolean {
  if (!(deltaY < 0)) return false;
  if (scroller.scrollHeight <= scroller.clientHeight) return false;
  for (let node = target as ScrollBox | null; node && node !== scroller; node = node.parentElement) {
    if (node.scrollTop > 0) return false;
  }
  return true;
}

const UP_KEYS = new Set(['ArrowUp', 'PageUp', 'Home']);
/** Pure (#2906): a navigation key that scrolls up (smoothly, like a wheel) when pressed on the scroller
 *  or something in it, unless it is typing in a text field or a shortcut with a modifier. */
export function keyLeavesBottom(e: { key: string; target: unknown; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean; shiftKey?: boolean }, scroller: ScrollBox): boolean {
  if (!UP_KEYS.has(e.key) || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return false;
  if (scroller.scrollHeight <= scroller.clientHeight) return false;
  const t = e.target as { tagName?: string; isContentEditable?: boolean } | null;
  if (t && (t.isContentEditable || (typeof t.tagName === 'string' && /^(INPUT|TEXTAREA|SELECT)$/i.test(t.tagName)))) return false;
  return true;
}

/** Follow new output only while the reader is at the bottom (#387: a scroll-up must stick until
 *  the reader returns to the bottom themselves, or calls `follow()` — sending a message already
 *  does). `atBottom` drives a "jump to latest" control in the caller; it always mirrors
 *  `following`, since the only way to be actively not-following is to not be at the bottom. */
export function useChatScroll(scope: string, update: unknown, active = true, layout?: unknown) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  // Set right before this hook's own writes to `scrollTop`, so the `scroll` event they fire is
  // not mistaken for reader input by `onScroll` (see `nextFollowState` above). Cleared by
  // whichever fires first: that `scroll` event, or the animation-frame fallback below, so a
  // write that (rarely) does not change `scrollTop` — nothing to scroll — can never leave this
  // stuck and swallow a real scroll-up.
  const programmatic = useRef(false);
  // #387 (reopened): the scrollTop this hook itself last set, so the auto-scroll effect below can
  // tell — synchronously, by direct comparison, before deciding whether to pin again — that the
  // reader moved it since. `null` until the first write.
  const lastWrittenScrollTop = useRef<number | null>(null);
  // #2906: the reader's wheel or key said "up" and the scroll that follows has not finished, or has not
  // started. While set, the position alone must not re-arm following (the first animation frames are
  // still inside the follow threshold). Cleared by a scroll that is downward or outside the threshold,
  // by `follow()` and by a scope change.
  const awayIntent = useRef(false);
  const lastSeenTop = useRef(0);
  const [atBottom, setAtBottom] = useState(true);

  const scrollToBottom = (el: HTMLDivElement) => {
    if (el.scrollTop !== el.scrollHeight) {
      programmatic.current = true;
      el.scrollTop = el.scrollHeight;
      requestAnimationFrame(() => { programmatic.current = false; });
    }
    lastWrittenScrollTop.current = el.scrollTop;
    lastSeenTop.current = el.scrollTop;
  };

  useLayoutEffect(() => { following.current = true; awayIntent.current = false; setAtBottom(true); lastWrittenScrollTop.current = null; }, [scope]);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    // A real wheel/touch/keyboard/scrollbar-drag scroll changes `el.scrollTop` immediately, as part
    // of the browser's own (synchronous, main-thread) handling of that input — well before it gets
    // around to dispatching the `scroll` DOM event `onScroll` below reads, which is coalesced to
    // roughly once per animation frame. A fast enough stream (an ordinary local model is comfortably
    // under 16ms/token) can commit another pin-to-bottom write here before that coalesced event for
    // the reader's own, perfectly real, scroll ever lands — silently overwriting a scroll-up that
    // never even got the chance to register as "caused by the user". Comparing the live value against
    // what this hook itself last wrote closes that race without waiting for the event at all, for
    // every input method there is, not just the ones with a dedicated JS event (a scrollbar drag has
    // none). It is the same `isAtBottom`/`nextFollowState` decision `onScroll` makes, just run here,
    // synchronously, first.
    if (active && !awayIntent.current && lastWrittenScrollTop.current !== null && el.scrollTop !== lastWrittenScrollTop.current) {
      const atBottomNow = isAtBottom(el.scrollHeight, el.clientHeight, el.scrollTop);
      following.current = nextFollowState(following.current, atBottomNow, true);
      setAtBottom(following.current);
    }
    if (active && following.current) scrollToBottom(el);
  }, [scope, update, active, layout]);

  const onScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const causedByUser = !programmatic.current;
    programmatic.current = false;
    const previousTop = lastSeenTop.current;
    lastSeenTop.current = el.scrollTop;
    if (causedByUser && awayIntent.current) {
      // #2906: still moving up from an upward wheel or key: an early frame inside the threshold is not a return.
      if (el.scrollTop < previousTop && isAtBottom(el.scrollHeight, el.clientHeight, el.scrollTop)) { lastWrittenScrollTop.current = el.scrollTop; return; }
      awayIntent.current = false;
    }
    const atBottomNow = isAtBottom(el.scrollHeight, el.clientHeight, el.scrollTop);
    following.current = nextFollowState(following.current, atBottomNow, causedByUser);
    if (causedByUser) {
      setAtBottom(following.current);
      // This position has now been accounted for, so the synchronous compare in the auto-scroll
      // effect above does not re-derive (and potentially re-litigate, against a since-grown
      // `scrollHeight`) a decision this handler already just made from the same scrollTop value.
      lastWrittenScrollTop.current = el.scrollTop;
    }
  };

  /** Re-enable follow and jump to the newest message: called on submit, and by a "jump to
   *  latest" control the caller renders while `atBottom` is false. */
  const follow = () => {
    following.current = true;
    awayIntent.current = false;
    setAtBottom(true);
    const el = scrollRef.current;
    if (el) scrollToBottom(el);
  };

  const leaveBottom = () => {
    awayIntent.current = true;
    following.current = false;
    setAtBottom(false);
  };
  /** #2906: put on the scroller as `onWheel`. An upward wheel turns following off immediately. */
  const onWheel = (e: { deltaY: number; target: unknown }) => {
    const el = scrollRef.current;
    if (!el) return;
    if (wheelLeavesBottom(e.deltaY, el, e.target)) leaveBottom();
    else if (e.deltaY > 0) awayIntent.current = false;
  };
  /** #2906: put on the scroller as `onKeyDown`; Arrow up, Page up and Home turn following off immediately. */
  const onKeyDown = (e: { key: string; target: unknown; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean; shiftKey?: boolean }) => {
    const el = scrollRef.current;
    if (el && keyLeavesBottom(e, el)) leaveBottom();
  };

  return { scrollRef, onScroll, onWheel, onKeyDown, follow, atBottom };
}
