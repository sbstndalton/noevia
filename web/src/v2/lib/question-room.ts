import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';

// Her question stands right above the message box, one surface with it. What it may take of the height is worked out here, and a gate of its own stands beside the rule that he has read it
// (components/use-seen.ts, components/use-armed.ts, neither of which knows of it). The gate can only keep "Allow" off, never switch it on.

/** `normal`: at most half of what he sees. `alone`: the message box waits. `typing`: he writes, so the box stays, one line high, and the question may take more than half. `compact`: he writes and
 *  not even three lines of what she asks would fit; its name, a way to read it and "Deny" stand there. `low`: also alone it has no room for three lines above its answers (very large letters, a phone on its
 *  side): everything scrolls together, and only "Deny" stays where it is. So there is always a way to its end. */
export type Room = 'normal' | 'alone' | 'typing' | 'compact' | 'low';
/** What keeps "Allow" off although he has read it: too little room, something over it, or he has zoomed in, and then nobody knows which part of the page he sees. */
export type Shut = 'room' | 'covered' | 'zoom' | null;

/** A line of the talk stays in view above it. */
const TALK = 40;
export interface Heights { /** From the top of the talk to the lower edge of the box. */ free: number; /** What he sees of the page, without the keyboard. */ sees: number; /** The row with the answers and what is said there. */ answers: number; /** All of what is to be read. */ text: number; /** One line of it. */ line: number; /** The box with one line in it. */ box: number }
/** From heights alone and never from what stands there now, or one choice would undo the other. */
export function roomFor(h: Heights, writes: boolean): { room: Room; most: number } {
  const need = Math.min(h.text, 3 * h.line + 24) + h.answers, half = Math.floor(h.sees / 2);
  if (half >= need && h.free - h.box - TALK >= need) return { room: 'normal', most: Math.min(half, h.free - h.box - TALK) };
  if (!writes) return { room: h.free >= need ? 'alone' : 'low', most: h.free };
  const rest = h.free - h.box;
  return { room: rest >= need ? 'typing' : 'compact', most: Math.max(0, rest) };
}

/** The room, with what is kept free for the lines below the text. What he sees whole at once needs no line that leads on, and what a press said takes nothing back once he has read it: none is kept for them then. */
export function roomWith(h: Omit<Heights, 'answers'>, row: { row: number; leads: number; says: number }, writes: boolean): { room: Room; most: number; reads: number } {
  const short = row.row, first = roomFor({ ...h, answers: short }, writes);
  if (first.room !== 'low' && first.room !== 'compact' && first.most - short >= h.text) return { ...first, reads: first.most - short };
  const long = short + row.says + row.leads, then = roomFor({ ...h, answers: long }, writes);
  return { ...then, reads: Math.max(h.line, then.most - long) };
}

const zoomed = (): boolean => (window.visualViewport?.scale ?? 1) > 1.01;
const px = (v: string): number => parseFloat(v) || 0;
/** The lines that come and go above the answers: the way to what he hasn't read, and why a press did nothing. */
const LINES = ['.nt-more', '.nt-why'];
/** How high the row with the answers gets with both of them. That much is kept free from the beginning: if one took its room from the text, that would be less room to read in, and what he has read would be forgotten. */
function rowOf(foot: HTMLElement | null): { row: number; lines: number[] } {
  if (!foot) return { row: 0, lines: [0, 0] };
  const gap = px(getComputedStyle(foot).rowGap), high = (e: HTMLElement | null) => (e?.textContent ? e.offsetHeight + gap : 0), lines = LINES.map((q) => high(foot.querySelector<HTMLElement>(q))), letters = px(getComputedStyle(foot).fontSize) || 14;
  // On a phone on its side both stand in one line.
  if (getComputedStyle(foot).flexDirection === 'row') { const one = Math.max(...lines); return { row: foot.offsetHeight - one, lines: [Math.max(one, 36, letters * 1.5) + (one ? 0 : gap), 0] }; }
  return { row: foot.offsetHeight - lines[0]! - lines[1]!, lines: [Math.max(lines[0]!, Math.max(36, letters * 1.5) + gap), Math.max(lines[1]!, letters * 1.5 + gap)] };
}

/** Whether something that is no part of the question is drawn over what he reads. The lines that are said below that count too, down to the answers: one that comes in there because of what lies over it
 *  must not move the text out from under it, and be gone again. */
function covered(card: HTMLElement, text: HTMLElement, all: boolean): boolean {
  if (!document.elementFromPoint) return false;
  const c = card.getBoundingClientRect(), r = all ? c : text.getBoundingClientRect(), acts = all ? null : card.querySelector('.nt-acts')?.getBoundingClientRect(), top = Math.max(c.top, r.top) + 2, bottom = Math.min(c.bottom, acts ? acts.top : r.bottom) - 2;
  if (r.width < 1 || bottom <= top) return false;
  const rows = Math.min(40, Math.max(2, Math.ceil((bottom - top) / 16)));
  for (let i = 0; i <= rows; i += 1) for (const x of [0.05, 0.5, 0.95]) { const hit = document.elementFromPoint(r.left + r.width * x, top + ((bottom - top) * i) / rows); if (hit && !card.contains(hit) && !hit.contains(card)) return true; }
  return false;
}

/** Gives the question its room, and says what keeps "Allow" off. `times` counts how often what he had read is to be read anew: the gate has shut or opened, or he sees
 *  less of the page than before (the keyboard, a turned phone). More room takes nothing back. */
export function useQuestionRoom(card: RefObject<HTMLElement | null>, on: boolean): { room: Room; shut: Shut; times: number } {
  const [says, setSays] = useState<{ room: Room; shut: Shut; times: number }>({ room: 'normal', shut: null, times: 0 });
  const now = useRef(says);
  /** As high as they have been in this layout. Lines come and go in both, and from what stands there at this moment one choice would undo the other, for ever. */
  const kept = useRef({ how: '', row: 0, lines: [0, 0], frame: 0, text: 0, box: 0, sees: 0, free: 0 });
  /** It has never to go to and fro: if ever it does, it stays as it is for a moment, and "Allow" with it off. */
  const turns = useRef({ since: 0, times: 0 });
  const look = useRef(() => undefined as void);
  look.current = () => {
    const el = card.current, text = el?.querySelector<HTMLElement>('[data-approval-reads]'), foot = el?.parentElement, talk = foot?.parentElement?.querySelector<HTMLElement>('.nt-scroll'), form = foot?.querySelector<HTMLElement>('.nt-box .composer');
    if (!on || !el || !text || !foot || !talk) return;
    const tell = (room: Room, shut: Shut, less = false) => { const was = now.current; if (less || was.room !== room || was.shut !== shut) { now.current = { room, shut, times: was.times + (less || !shut !== !was.shut ? 1 : 0) }; setSays(now.current); } };
    // Not drawn, so there is nothing to measure.
    if (!el.getClientRects().length) { tell('normal', zoomed() ? 'zoom' : null); return; }
    const answers = el.querySelector<HTMLElement>('.nt-foot'), box = foot.querySelector<HTMLElement>('.nt-box'), field = form?.querySelector('textarea'), look = getComputedStyle(el);
    const sees = window.visualViewport ? window.visualViewport.height * window.visualViewport.scale : window.innerHeight, free = Math.min(foot.getBoundingClientRect().bottom, foot.parentElement!.getBoundingClientRect().bottom) - talk.getBoundingClientRect().top /* a foot that runs out of the page has no more room for that */
      - px(getComputedStyle(talk).paddingTop) - px(getComputedStyle(talk).paddingBottom) /* that much the talk keeps in any case */, line = px(getComputedStyle(text).lineHeight) || 20;
    // Another width or other letters: measured from the beginning, with everything standing there.
    const how = `${window.innerWidth} ${window.innerHeight <= 480} ${line} ${document.documentElement.hasAttribute('data-short-viewport')}`, was = kept.current, anew = was.how !== how;
    if (anew) delete el.dataset.room;
    const high = kept.current = { how, ...((r) => ({ row: Math.max(anew ? 0 : was.row, r.row), lines: r.lines.map((h, i) => Math.max(anew ? 0 : was.lines[i]!, h)) }))(rowOf(answers)),
      frame: Math.max(anew ? 0 : was.frame, el.offsetHeight - el.clientHeight + px(look.paddingTop) + px(look.paddingBottom) + px(look.rowGap)), text: Math.max(anew ? 0 : was.text, text.scrollHeight), box: anew ? 0 : was.box, sees, free };
    // The box as it would be with one line, whatever it holds now; hidden it is as high as it was.
    if (form && box && form.offsetHeight) high.box = Math.max(high.box, box.offsetHeight - (field ? field.offsetHeight - Math.max(44, 20 + (px(getComputedStyle(field).lineHeight) || 24)) : 0));
    const { room, most, reads: cap } = roomWith({ free, sees, text: high.text, line, box: high.box || 60 }, { row: high.row + high.frame, leads: high.lines[0]!, says: high.lines[1]! }, !!field && document.activeElement === field);
    if (now.current.room !== room) {
      const t = turns.current, at = performance.now();
      turns.current = at - t.since > 1000 ? { since: at, times: 1 } : { ...t, times: t.times + 1 };
      if (turns.current.times > 6) { if (!now.current.shut) tell(now.current.room, 'room'); return; }
    }
    if (el.dataset.room !== room) el.dataset.room = room;
    for (const [name, high] of [['--ask-most', room === 'compact' && box ? Math.max(0, free - box.offsetHeight) : most], ['--reads-most', cap]] as const) { const v = `${Math.floor(high)}px`; if (el.style.getPropertyValue(name) !== v) el.style.setProperty(name, v); }
    const reads = room === 'low' ? el.clientHeight - (el.querySelector<HTMLElement>('[data-novie-deny]')?.offsetHeight ?? 0) - 8 : text.clientHeight + 1;
    const shut: Shut = zoomed() ? 'zoom' : room === 'compact' || reads < Math.min(text.scrollHeight, (room === 'low' ? 1.5 : 2) * line) ? 'room' : covered(el, text, room === 'low') ? 'covered' : null;
    tell(room, shut, !!was.how && (was.sees - sees > 2 || was.free - free > 2));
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
