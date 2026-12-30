import { useCallback, useLayoutEffect, useRef, type RefObject } from 'react';

/** Whether his words need more than one line beside the buttons. Then they get the whole width and the buttons stand below them (`data-tall` on the form, novie-chat.css). Always measured in the
 *  narrow place beside the buttons, whatever stands there now: in the wide one the same words can fit on one line again, and the box would jump to and fro with every letter. */
export function isTall(form: HTMLElement, box: HTMLTextAreaElement): boolean {
  if (box.value.includes('\n')) return true;
  if (!box.value) return false;
  const was = form.hasAttribute('data-tall'), at = box.scrollTop;
  form.removeAttribute('data-tall');
  const look = getComputedStyle(box), line = parseFloat(look.lineHeight) || 1.5 * (parseFloat(look.fontSize) || 16);
  const tall = box.scrollHeight - (parseFloat(look.paddingTop) || 0) - (parseFloat(look.paddingBottom) || 0) > 1.5 * line;
  if (was) { form.setAttribute('data-tall', ''); box.scrollTop = at; }
  return tall;
}

/** Where he writes at the end of his words, a box that got lower (the keyboard, a question of hers) still shows that end. Somewhere in the middle nothing is moved. */
export function keepsEnd(box: HTMLTextAreaElement, was: number): void {
  if (box.clientHeight < was && box.selectionStart === box.value.length && box.selectionEnd === box.value.length) box.scrollTop = box.scrollHeight;
}

/** Keeps `data-tall` right, before anything is painted: with every letter, and when the box gets another width or his letters another size. */
export function useTallBox(form: RefObject<HTMLFormElement | null>, box: RefObject<HTMLTextAreaElement | null>, ...changes: unknown[]): void {
  const look = useCallback(() => {
    const f = form.current, b = box.current;
    if (f && b) f.toggleAttribute('data-tall', isTall(f, b));
  }, [form, box]);
  useLayoutEffect(look, changes); // eslint-disable-line react-hooks/exhaustive-deps
  const wide = useRef(0);
  useLayoutEffect(() => {
    const f = form.current;
    if (!f || typeof ResizeObserver === 'undefined') return undefined;
    // Only another width counts: its own height changes with what is decided here.
    const watch = new ResizeObserver(() => { if (Math.abs(f.clientWidth - wide.current) < 1) return; wide.current = f.clientWidth; look(); });
    watch.observe(f);
    void document.fonts?.ready.then(look);
    const field = box.current;
    let high = field?.clientHeight ?? 0;
    const lower = field ? new ResizeObserver(() => { keepsEnd(field, high); high = field.clientHeight; }) : null;
    if (field) lower?.observe(field);
    return () => { watch.disconnect(); lower?.disconnect(); };
  }, [form, box, look]);
}
