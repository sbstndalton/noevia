import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';

// Her question stands right above the message box, one surface with it. What it may take of the height is worked out here, and a gate of its own stands beside the rule that he has read it
// (components/use-seen.ts, components/use-armed.ts, neither of which knows of it). The gate can only keep "Allow" off, never switch it on.

/** `normal`: at most half of what he sees. `alone`: the message box waits. `typing`: he writes, so the box stays, one line high, and the question may take more than half. `compact`: he writes and
 *  not even three lines of what she asks would fit; its name, a way to read it and "Deny" stand there. */
export type Room = 'normal' | 'alone' | 'typing' | 'compact';
/** What keeps "Allow" off although he has read it: too little room, something over it, or he has zoomed in, and then nobody knows which part of the page he sees. */
export type Shut = 'room' | 'covered' | 'zoom' | null;

/** A line of the talk stays in view above it. */
const TALK = 40;
export interface Heights { /** From the top of the talk to the lower edge of the box. */ free: number; /** What he sees of the page, without the keyboard. */ sees: number; /** The row with the answers and what is said there. */ answers: number; /** All of what is to be read. */ text: number; /** One line of it. */ line: number; /** The box with one line in it. */ box: number }
/** From heights alone and never from what stands there now, or one choice would undo the other. */
export function roomFor(h: Heights, writes: boolean): { room: Room; most: number } {
  const need = Math.min(h.text, 3 * h.line + 24) + h.answers, half = Math.floor(h.sees / 2);
  if (half >= need && h.free - h.box - TALK >= need) return { room: 'normal', most: Math.min(half, h.free - h.box - TALK) };
  if (!writes) return { room: 'alone', most: h.free };
  const rest = h.free - h.box;
  return { room: rest >= need ? 'typing' : 'compact', most: Math.max(0, rest) };
}

const zoomed = (): boolean => (window.visualViewport?.scale ?? 1) > 1.01;
/** Whether something that is no part of the question is drawn over what he reads. */
function covered(card: HTMLElement, text: HTMLElement): boolean {
  const r = text.getBoundingClientRect();
  if (r.width < 1 || r.height < 1 || !document.elementFromPoint) return false;
  return [0.05, 0.5, 0.95].some((x) => [0.1, 0.5, 0.9].some((y) => { const hit = document.elementFromPoint(r.left + r.width * x, r.top + r.height * y); return !!hit && !card.contains(hit) && !hit.contains(card); }));
}

/** Gives the question its room, and says what keeps "Allow" off. `times` counts how often the gate has shut: what he had read before that is to be read anew. */
export function useQuestionRoom(card: RefObject<HTMLElement | null>, on: boolean): { room: Room; shut: Shut; times: number } {
  const [says, setSays] = useState<{ room: Room; shut: Shut; times: number }>({ room: 'normal', shut: null, times: 0 });
  const now = useRef(says);
  const look = useRef(() => undefined as void);
  look.current = () => {
    const el = card.current, text = el?.querySelector<HTMLElement>('[data-approval-reads]'), foot = el?.parentElement, talk = foot?.parentElement?.querySelector<HTMLElement>('.nt-scroll'), form = foot?.querySelector<HTMLElement>('.nt-box .composer');
    if (!on || !el || !text || !foot || !talk) return;
    const tell = (room: Room, shut: Shut) => { const was = now.current; if (was.room !== room || was.shut !== shut) { now.current = { room, shut, times: was.times + (shut && !was.shut ? 1 : 0) }; setSays(now.current); } };
    // Not drawn, so there is nothing to measure.
    if (!el.getClientRects().length) { tell('normal', zoomed() ? 'zoom' : null); return; }
    const answers = el.querySelector<HTMLElement>('.nt-foot'), box = foot.querySelector<HTMLElement>('.nt-box'), field = form?.querySelector('textarea'), look = getComputedStyle(el), sees = window.visualViewport ? window.visualViewport.height * window.visualViewport.scale : window.innerHeight;
    // The box as it would be with one line, whatever it holds now; hidden it is as high as it was.
    if (form && box && form.offsetHeight) el.dataset.box = String(box.offsetHeight - (field ? field.offsetHeight - 44 : 0));
    const { room, most } = roomFor({ free: foot.getBoundingClientRect().bottom - talk.getBoundingClientRect().top, sees, answers: (answers?.offsetHeight ?? 0) + el.offsetHeight - el.clientHeight + (parseFloat(look.paddingTop) || 0) + (parseFloat(look.paddingBottom) || 0), text: text.scrollHeight, line: parseFloat(getComputedStyle(text).lineHeight) || 20, box: Number(el.dataset.box ?? 60) }, !!field && document.activeElement === field);
    if (el.dataset.room !== room) el.dataset.room = room;
    const height = `${Math.round(most)}px`;
    if (el.style.getPropertyValue('--ask-most') !== height) el.style.setProperty('--ask-most', height);
    const shut: Shut = zoomed() ? 'zoom' : room === 'compact' || text.clientHeight + 1 < Math.min(text.scrollHeight, 2 * (parseFloat(getComputedStyle(text).lineHeight) || 20)) ? 'room' : covered(el, text) ? 'covered' : null;
    tell(room, shut);
  };
  useLayoutEffect(() => look.current());
  useEffect(() => {
    if (!on) return undefined;
    const go = () => look.current(), timer = window.setInterval(go, 100), view = window.visualViewport;
    window.addEventListener('resize', go); document.addEventListener('focusin', go); document.addEventListener('focusout', go); view?.addEventListener('resize', go); view?.addEventListener('scroll', go);
    return () => { window.clearInterval(timer); window.removeEventListener('resize', go); document.removeEventListener('focusin', go); document.removeEventListener('focusout', go); view?.removeEventListener('resize', go); view?.removeEventListener('scroll', go); };
  }, [on]);
  return says;
}

/** Between two questions there is a moment without any, so that a press that was meant for the one before can't answer the next. Longer than a double tap. */
export const GAP = { ms: 700 };
/** The question to show: the present one; but after another one, answered or not, only when that has been gone for a moment. `key` says which one it is. */
export function useOneAtATime<T>(card: T | null, key: (c: T) => string): T | null {
  const which = card ? key(card) : '', stood = useRef(''), gone = useRef(-Infinity), [, again] = useState(0);
  if (stood.current && stood.current !== which) { gone.current = performance.now(); stood.current = ''; }
  const left = GAP.ms - (performance.now() - gone.current), may = !!which && (stood.current === which || left <= 0);
  if (may) stood.current = which;
  useEffect(() => {
    if (!which || may) return undefined;
    const timer = window.setTimeout(() => again((n) => n + 1), Math.max(0, left) + 1);
    return () => window.clearTimeout(timer);
  });
  return may ? card : null;
}
