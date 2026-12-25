import { useRef } from 'react';

const LAYER = '[role=dialog],[role=alertdialog],[role=menu]';

// The last element focused outside any dialog or menu: where focus goes back to when a dialog that code opened
// (no Radix trigger) closes, even if the dialog autofocused its own field or the opener was a menu item.
let lastOutsideFocus: HTMLElement | null = null;
if (typeof document !== 'undefined') {
  document.addEventListener('focusin', (e) => {
    const t = e.target;
    if (t instanceof HTMLElement && !t.closest(LAYER)) lastOutsideFocus = t;
  });
  // Radix menu triggers cancel the mouse focus on pointerdown, so a mouse-opened menu never produces a focusin on its
  // trigger: remember the pressed control itself, or a confirm opened from that menu has nowhere to hand focus back to.
  document.addEventListener('pointerdown', (e) => {
    const t = e.target instanceof Element ? e.target.closest<HTMLElement>('button,[role=button],a[href],[tabindex]') : null;
    if (t && !t.closest(LAYER) && !t.hasAttribute('disabled')) lastOutsideFocus = t;
  }, true);
}

const onBody = () => !document.activeElement || document.activeElement === document.body;

/** Whether the focus can go there and be seen: on the page, not switched off, not hidden, not covered by a window that is open. */
function canTake(el: HTMLElement): boolean {
  return el.isConnected && !el.matches(':disabled') && !el.closest('[hidden],[inert],[aria-hidden="true"]') && (el.checkVisibility?.({ visibilityProperty: true }) ?? true)
    && [...document.querySelectorAll(LAYER)].every((layer) => layer.getAttribute('data-state') === 'closed' || layer.contains(el));
}

/** The opener itself, or, when a route change drew it anew, its twin by accessible name. */
function standIn(el: HTMLElement | null): HTMLElement | null {
  if (!el) return null;
  if (el.isConnected) return canTake(el) ? el : null;
  const label = el.getAttribute('aria-label');
  return label ? [...document.querySelectorAll<HTMLElement>(`[aria-label="${CSS.escape(label)}"]`)].find((twin) => twin.tabIndex >= 0 && canTake(twin)) ?? null : null;
}

/**
 * What held the focus goes with what was removed (a project's card, once the project is deleted). When `removed` is off the page and no dialog is open any more, the
 * focus goes to `next`, unless he has already put it somewhere himself.
 */
export function focusAfterRemoval(removed: Element | null, next: () => HTMLElement | null | undefined): void {
  let frames = 90;
  const look = () => {
    if (removed?.isConnected || document.querySelector(LAYER)) { if (frames-- > 0) requestAnimationFrame(look); return; }
    if (onBody()) next()?.focus();
  };
  requestAnimationFrame(look);
}

type FocusEv = Event;
/** Radix Content props that hand focus back to the opener on close. Pass the caller's own handlers to chain them. */
export function useFocusReturn(onOpen?: (e: FocusEv) => void, onClose?: (e: FocusEv) => void) {
  const opener = useRef<HTMLElement | null>(null);
  return {
    onOpenAutoFocus: (e: FocusEv) => {
      const a = document.activeElement;
      opener.current = a instanceof HTMLElement && a !== document.body && !a.closest('[role=menu]') ? a : lastOutsideFocus;
      onOpen?.(e);
    },
    onCloseAutoFocus: (e: FocusEv) => {
      onClose?.(e);
      const back = opener.current;
      if (e.defaultPrevented || !(back ?? lastOutsideFocus)) return;
      e.preventDefault();
      // Looked at a frame later, as things stand then: he may have gone on, or another window may be open.
      requestAnimationFrame(() => { if (onBody()) (standIn(back) ?? standIn(lastOutsideFocus))?.focus(); });
    },
  };
}
