import { useRef } from 'react';

// Where the focus goes when a window (a dialog, a question) that code opened closes again: to where he was when it opened. That can be inside another window: Settings and the phone's menu are
// windows themselves. Only an entry of a small menu is never such a place: it is gone by then, and its button stands for it.
const MENU = '[role=menu]', WINDOW = '[role=dialog],[role=alertdialog]', TYPES = 'input, textarea, select, [contenteditable]:not([contenteditable="false"])';
/** What waits for his answer: while it is there nothing on the page may move because of the focus. */
const ASKS = '[data-approval="open"],[data-novie-ask],[data-question],[data-answers]';
/** A button that answers a question: with the guard (use-armed.ts), or without it (an assistant's run). */
const ANSWERS = '[data-armed],[data-answers]';
/** Where he was last, and where he was last outside every window. */
let last: HTMLElement | null = null, lastOutside: HTMLElement | null = null;
const wasAt = (el: HTMLElement) => { if (el.closest(MENU)) return; last = el; if (!el.closest(WINDOW)) lastOutside = el; };
if (typeof document !== 'undefined') {
  document.addEventListener('focusin', (e) => { if (e.target instanceof HTMLElement) wasAt(e.target); });
  // Radix menu triggers cancel the mouse focus on pointerdown, and Safari gives a pressed button none at all: remember the pressed control itself, or a question opened by it has nowhere to
  // hand the focus back to.
  document.addEventListener('pointerdown', (e) => {
    const t = e.target instanceof Element ? e.target.closest<HTMLElement>('button,[role=button],a[href],[tabindex]') : null;
    if (t && !t.hasAttribute('disabled')) wasAt(t);
  }, true);
}

/** Whether all of it is in view: in the window, and in everything that scrolls around it. */
function inView(el: HTMLElement): boolean {
  const r = el.getBoundingClientRect();
  if (r.top < 0 || r.left < 0 || r.bottom > window.innerHeight || r.right > window.innerWidth) return false;
  for (let p = el.parentElement; p; p = p.parentElement) {
    if (!/(auto|scroll|hidden|clip)/.test(getComputedStyle(p).overflowY)) continue;
    const b = p.getBoundingClientRect();
    if (r.top < b.top - 1 || r.bottom > b.bottom + 1) return false;
  }
  return true;
}
/** Puts the focus there, and says whether it took it: nothing hidden, switched off or behind an open window does. The page is only moved for a place that is out of view, and never while a question waits
 *  or with `still`. */
function take(el: HTMLElement | null | undefined, still = false): boolean {
  if (!el?.isConnected || el.closest('[hidden],[inert],[aria-hidden="true"]')) return false;
  el.focus({ preventScroll: still || inView(el) || !!document.querySelector(ASKS) });
  return document.activeElement === el;
}
/** The opener may have been re-created by a route change; its twin has the same accessible name. The one in the same window first.
 *  Never a button that answers a question: the same words may stand on a new one by now, and a key would answer that. */
function twinOf(el: HTMLElement, win: Element | null): HTMLElement[] {
  const label = el.getAttribute('aria-label');
  if (el.isConnected || !label) return [];
  const all = [...document.querySelectorAll<HTMLElement>(`[aria-label="${CSS.escape(label)}"]`)].filter((x) => !x.matches(ANSWERS) && !x.closest(ASKS));
  return [...all.filter((x) => win?.contains(x)), ...all.filter((x) => !win?.contains(x))];
}
/** Somebody knows a better place for the time after something was removed (focusAfterRemoval): the page itself doesn't take the focus then. And what it took last, only lent. */
let betterPlace = 0;
let lentTo: HTMLElement | null = null;
/** The page itself, when nothing of where he was is left: its heading, or its main part. Tab goes on from there, not from the top of everything.
 *  He never was there, so the page stays where he has it. */
function takePage(): boolean {
  if (betterPlace > 0) return false;
  const main = document.querySelector<HTMLElement>('main');
  for (const el of [main?.querySelector<HTMLElement>('h1, h2'), main]) {
    if (!el) continue;
    const lent = !el.hasAttribute('tabindex');
    if (lent) el.tabIndex = -1;
    if (take(el, true)) { lentTo = el; if (lent) el.addEventListener('blur', () => el.removeAttribute('tabindex'), { once: true }); return true; }
    if (lent) el.removeAttribute('tabindex');
  }
  return false;
}
interface Place { el: HTMLElement | null; win: HTMLElement | null; outside: HTMLElement | null }
const giveBack = ({ el, win, outside }: Place): boolean => take(el) || (!!el && twinOf(el, win).some((x) => take(x))) || take(win) || (outside !== el && take(outside)) || takePage();

/** Where he is now, as a window opens. */
function placeNow(): Place {
  const a = document.activeElement instanceof HTMLElement && document.activeElement !== document.body && !document.activeElement.closest(MENU) ? document.activeElement : null;
  // While he writes he is where he writes, whatever he pressed (a button that leaves him the keyboard). Otherwise the newest counts: with a finger that is the button he pressed.
  let el = a?.matches(TYPES) ? a : last?.isConnected ? last : a ?? last;
  const win = el?.closest<HTMLElement>(WINDOW) ?? null;
  // Back in a text field of a window, a finger would bring the keyboard up.
  if (win && el?.matches(TYPES) && window.matchMedia?.('(pointer: coarse)').matches) el = last && last !== el && !last.matches(TYPES) && win.contains(last) ? last : win;
  return { el, win, outside: lastOutside };
}

/**
 * What held the focus goes with what was removed (a project's card, once the project is deleted). When `removed` is off the page and no dialog is open any more, the
 * focus goes to `next`, unless he has already put it somewhere himself.
 */
export function focusAfterRemoval(removed: Element | null, next: () => HTMLElement | null | undefined): void {
  let frames = 90;
  betterPlace += 1;
  const look = () => {
    if (removed?.isConnected || document.querySelector('[role=dialog],[role=alertdialog],[role=menu]')) { if (frames-- > 0) requestAnimationFrame(look); else betterPlace -= 1; return; }
    betterPlace -= 1;
    const at = document.activeElement;
    if (at && at !== document.body && at !== lentTo) return;
    const to = next();
    if (to) to.focus(); else takePage();
  };
  requestAnimationFrame(look);
}

type FocusEv = Event;
/** Radix Content props that hand focus back to the opener on close. Pass the caller's own handlers to chain them. */
export function useFocusReturn(onOpen?: (e: FocusEv) => void, onClose?: (e: FocusEv) => void) {
  const from = useRef<Place | null>(null);
  return {
    onOpenAutoFocus: (e: FocusEv) => {
      from.current = placeNow();
      onOpen?.(e);
    },
    onCloseAutoFocus: (e: FocusEv) => {
      onClose?.(e);
      if (e.defaultPrevented) return;
      const back = from.current ?? { el: null, win: null, outside: lastOutside }, closed = e.target instanceof Node ? e.target : null;
      /** He has gone on by himself, for example into a message he is writing: he stays there. The window around the opener takes the focus by itself for a moment; that is not he. */
      const wentOn = () => { const at = document.activeElement; return !!at && at !== document.body && at !== back.win && !closed?.contains(at); };
      e.preventDefault();
      if (wentOn()) return;
      requestAnimationFrame(() => { if (!wentOn()) giveBack(back); });
    },
  };
}
