import { useEffect, useLayoutEffect, useRef, type KeyboardEvent, type MouseEvent, type PointerEvent } from 'react';
import { AnswerGuard, pressedAgo, type AnswerKind } from '../lib/answer-guard';

/** A press on an answer leaves the focus where he is writing: or a phone's keyboard goes, the page moves with it, and the button isn't under his finger any more. Only `mousedown` moves
 *  the focus, also after a touch; the touch itself stays as it is, so that a finger can scroll from here. */
export function keepWriting(e: { preventDefault: () => void }) {
  const at = document.activeElement;
  if (at?.matches('textarea, input:not([type="button"], [type="submit"], [type="checkbox"], [type="radio"], [type="range"]), [contenteditable]:not([contenteditable="false"])')) e.preventDefault();
}

/** What a button that answers a permission question needs, so that only a press meant for it counts (lib/answer-guard.ts). `question`: which one it answers; another
 *  one in the same place makes it a new button. A key held down allows nothing. `onMissed`: a press that didn't count, so that somebody tells him. */
export function useArmed(kind: AnswerKind, question: string, onAnswer: ((e: MouseEvent<HTMLButtonElement>) => void) | undefined, onMissed?: () => void) {
  const button = useRef<HTMLButtonElement>(null);
  const guard = useRef<AnswerGuard | null>(null);
  guard.current ??= new AnswerGuard(kind);
  /** Whether the finger that is down came down on a button that counted. */
  const began = useRef<boolean | null>(null);
  const look = () => {
    const b = button.current;
    const r = b?.getBoundingClientRect();
    // Behind a window he can't press it: its time begins when that is gone, or the second tap of the one that closed it would count.
    guard.current!.see(r ? { x: r.x, y: r.y, w: r.width, h: r.height } : null, !!b && !b.disabled && !b.closest('[aria-hidden="true"], [inert]'));
  };
  // "No" doesn't ask how old the press is: whatever a browser's clock says, one of the two answers always works.
  const ago = (e: { timeStamp: number }) => (kind === 'decline' ? 0 : pressedAgo(e.timeStamp, window.performance.now(), Date.now()));
  useLayoutEffect(() => { guard.current!.reset(); began.current = null; }, [question]);
  useLayoutEffect(look);
  useEffect(() => {
    const timer = window.setInterval(look, 100);
    return () => window.clearInterval(timer);
  }, []);
  return {
    ref: button,
    // His own press must not move it either, or it would undo itself: tokens.css lets no button with this mark shrink.
    'data-armed': '',
    // Nor may his finger: a sheet (vaul) goes along with it as soon as it slips a pixel or two downwards, and the button in it with the sheet.
    'data-vaul-no-drag': '',
    onMouseDown: keepWriting,
    onPointerDown: (e: PointerEvent) => { look(); began.current = guard.current!.counts(ago(e)); },
    onKeyDown: (e: KeyboardEvent) => { if (e.repeat && kind !== 'decline' && (e.key === 'Enter' || e.key === ' ')) e.preventDefault(); },
    onClick: (e: MouseEvent<HTMLButtonElement>) => {
      look();
      const down = began.current;
      began.current = null;
      // A finger that came down too early doesn't count, however late it is lifted. A key has no such beginning (detail 0).
      if (guard.current!.counts(ago(e)) && !(e.detail > 0 && down === false)) onAnswer?.(e); else onMissed?.();
    },
  };
}
