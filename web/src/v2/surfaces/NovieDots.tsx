// The moving background of Novie's page (lib/dots, components/ui/moving-background.tsx): which picture, where it lies behind the talk, and where words stand over it. Loaded only when
// it is switched on.
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { MovingBackground, type MovingBackgroundRef } from '../components/ui/moving-background';
import type { NovieState, NovieTab } from '../data/novie-tab';
import { isNext } from '../front';
import { collectGlass } from '../lib/dots/glass';
import { freeTop, pictureHeight, sky as skyHeight, start as wordStart } from '../lib/dots/room';
import { useTaskLights } from '../lib/dots/task-lights';
import { useDrawnPicture } from '../lib/dots/draw-hook';
import { isPrivateTime } from '../lib/dots/draw-client';
import { useAgentOutline } from '../lib/dots/agent-outline-hook';
import { useShown } from '../lib/dots/shown';
import { pictureOf, type Behind } from '../lib/dots/steps';
import { measure, Words } from '../lib/dots/words';
import { isDiaryLocation } from '../next/chat/task-offer';

/** Room comes back only after so much quiet, never under his finger. */
const QUIET_MS = 2000;
/** And never while the talk still scrolls. */
const GOES_ON_MS = 300;
/** The talk fades over so many px at its top (tokens.css). */
const FADE = 24;
/** Where his finger moves no dots: whatever can be pressed or has a ground of its own. */
const NOT_THE_GROUND = 'button, a, input, textarea, select, summary, label, pre, [role="button"], [data-novie-ask], .msg-u, .nt-told, .nt-new-key, .nt-made, .nt-thing-card, .nt-picture, .nt-foot-run, .nt-bar';
/** A touch this short that goes no further than this is a tap. */
const TAP = { ms: 300, px: 8 };
/** The room her page keeps for what she is doing (.nt-sky). In the next face that stands in the header, and the picture begins right under it. */
const ROOM = 40;

/** Pulse only for a newly appended last line while already open and without an open approval card. */
export interface LinePulseSnap { at: NovieState['at']; len: number; lastKey: string | null; card: boolean }
export function shouldPulseLine(prev: LinePulseSnap | null, next: LinePulseSnap): boolean {
  if (!prev) return false;
  if (prev.at !== 'open' || next.at !== 'open') return false;
  if (next.card) return false;
  if (next.len <= prev.len) return false;
  if (!next.lastKey || next.lastKey === prev.lastKey) return false;
  return true;
}

export function NovieDots({ state, tab, asks }: { state: NovieState; tab: NovieTab; /** Her question, as long as it can be answered. */ asks: string | null }) {
  const nextFace = isNext(), STEP = nextFace ? 0 : ROOM;
  const lights = useTaskLights();
  const inDiary = isDiaryLocation();
  const doing = tab.doing();
  const away = tab.awayUntil();
  const sure = tab.sure();
  const privateRound = doing?.kind === 'own' || doing?.kind === 'night';
  const awayNow = !!away || state.mood === 'away';
  const asleepNow = state.mood === 'asleep' || !!state.live?.asleepUntil;
  const stopping = !!state.live?.stopping;
  const privacyBlocked = inDiary || state.at !== 'open' || privateRound || asleepNow || isPrivateTime(state, tab) || awayNow || stopping;
  // On /next apply private/sleep/Stop/Diary suppression BEFORE pictureOf, told, and useShown so suppressed steps never enter or retain an earlier action picture.
  const suppressAction = nextFace && privacyBlocked;
  const hidden = !nextFace || privacyBlocked;
  const now = suppressAction
    ? { picture: 'planet' as const, works: false }
    : pictureOf(state, { doing, away, sure: tab.sure(), tasks: lights });
  const told = useRef<Behind['picture']>(nextFace ? 'planet' : 'rest');
  if (suppressAction) told.current = 'planet';
  else if (now) told.current = now.picture;
  const shown = useShown(now ?? { picture: told.current, works: false }, suppressAction);
  const liveWorking = !!state.live && !!state.live.run && state.live.began !== false && !state.live.stopping && !state.live.lost && !state.live.asleepUntil;
  const elsewhereWorking = state.mood === 'awake' && doing?.kind === 'elsewhere';
  const novieWorking = liveWorking || elsewhereWorking;
  const outlineBlocked = hidden || !sure || !novieWorking || !!asks || !!state.card || !!state.live?.lost;
  const drawnPic = useDrawnPicture(state, tab, asks);
  const outline = useAgentOutline('novie', outlineBlocked, privacyBlocked);
  const drawn = hidden ? null : (outline ?? drawnPic);
  const it = useRef<MovingBackgroundRef>(null), had = useRef<number | null>(null), timer = useRef(0), touches = useRef(false), went = useRef(-Infinity), stands = useRef(false);
  /** Whether he was at the end of the talk before the newest thing came; and the free top is to go, but he is reading right below it. */
  const atEnd = useRef(true), owed = useRef(false);
  /** Which words stand at the top of the view while the free top goes or comes: how far they are below its end, less than nothing where he sees some of it. `at`: where the talk stands
   *  for that; where it stands elsewhere, he has moved it since. `due`: the page still has to be put there. */
  const reads = useRef<{ words: number; at: number; due: boolean } | null>(null);
  /** Where her question was last, and the room above it (tokens.css). */
  const stood = useRef<{ y: number; room: number } | null>(null);
  const talk = useRef<HTMLElement | null>(null), [words] = useState(() => new Words(() => talk.current?.scrollTop ?? 0));
  stands.current = !!state.card;
  const look = useRef(() => {
    const g = it.current?.ground(), scroll = g?.el.querySelector<HTMLElement>('.nt-scroll'), box = [...(g?.el.querySelectorAll('.nt-box, .nt-foot-run') ?? [])].reverse().find((e) => e.getClientRects().length);
    if (!g || !scroll) return;
    talk.current = scroll; g.el.toggleAttribute('data-dots-on', true);
    const { innerWidth: width, innerHeight: height } = window, edge = scroll.getBoundingClientRect().top - g.y, sky = g.el.querySelector('.nt-sky')?.getBoundingClientRect(),
      // Below the place of a step, whether one stands there or not: the picture doesn't move when that comes and goes.
      top = sky?.width && !nextFace ? Math.max(sky.top - g.y + STEP, edge) : edge, floor = box ? Math.min(g.height, box.getBoundingClientRect().top - g.y) : g.height, free = floor - top;
    const low = document.documentElement.hasAttribute('data-short-viewport');
    const letter = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const want = nextFace ? (stands.current || low || letter > 20 ? 0 : wordStart(width, height)) : freeTop({ width, height, free, letter, asks: stands.current, low });
    const put = (h: number) => {
      // What is really there: the talk has a small room of its own at its top, and the free top stands instead of it.
      const col = scroll.querySelector('.nt-col'), above = () => (col ? parseFloat(getComputedStyle(col).paddingTop) || 0 : 0);
      const was = above(), first = had.current === null, before = reads.current, words = before && Math.abs(scroll.scrollTop - before.at) < 1 ? before.words : scroll.scrollTop - was;
      had.current = h; if (h) h += Math.round(sky?.width ? STEP : 0);
      g.el.style.setProperty('--dots-top', `${h}px`); g.el.toggleAttribute('data-dots-top', h > 0);
      const is = above(), to = Math.max(0, words + is);
      reads.current = first || atEnd.current ? null : { words, at: to, due: true };
      // For two frames: the page puts his place right by itself meanwhile, more than once.
      const mine = reads.current; if (mine) requestAnimationFrame(() => { requestAnimationFrame(() => { mine.due = false; mine.at = scroll.scrollTop; }); });
      // It comes back by itself, two seconds later: nobody else puts the talk right then, at its end neither.
      if (!first && is > was) { const same = Math.abs(scroll.scrollTop - to) < 1; scroll.scrollTop = to; if (same) scroll.dispatchEvent(new Event('scroll')); }
    };
    window.clearTimeout(timer.current);
    // Her question comes while he reads at the very top: the words stay under his finger, and the free top goes once it is out of view. Everywhere else its going moves nothing.
    owed.current = had.current !== null && want < had.current && stands.current && !low && !atEnd.current && scroll.scrollTop < had.current + STEP;
    if (had.current === null || (want < had.current && !owed.current)) put(want);
    else if (want > had.current) timer.current = window.setTimeout(() => { if (!touches.current && performance.now() - went.current > GOES_ON_MS) put(want); look.current(); }, QUIET_MS); // a swipe goes on by itself after his finger has left
    const sr = scroll.getBoundingClientRect();
    it.current?.place({
      ...(nextFace ? { x: sr.left - g.x, width: sr.width } : {}),
      top,
      height: nextFace ? (low || letter > 20 ? 0 : skyHeight(width, height)) : pictureHeight(width, height, free),
      floor: nextFace && g.whole ? g.height : floor,
      edge,
    });
  });
  // Today's page has her question in the talk; in the next face it stands above the box, and there is nothing to hold here.
  const standing = (): { y: number; room: number } | null => {
    const g = it.current?.ground(), ask = talk.current?.querySelector('[data-novie-ask]');
    return g && ask ? { y: ask.getBoundingClientRect().top - g.y, room: parseFloat(getComputedStyle(talk.current!).paddingTop) || 0 } : null;
  };
  // Send a small plain white wave through the dots when a new last line arrives while open and no card asks.
  const seenLines = useRef<LinePulseSnap | null>(null);
  const lastLine = state.lines.at(-1);
  const lastKey = lastLine ? `${lastLine.kind}:${lastLine.id}` : null;
  useEffect(() => {
    const snap: LinePulseSnap = { at: state.at, len: state.lines.length, lastKey, card: !!state.card };
    if (nextFace && shouldPulseLine(seenLines.current, snap)) it.current?.pulse();
    seenLines.current = snap;
  }, [nextFace, state.at, state.lines.length, lastKey, state.card]);
  // Before her question is drawn for the first time, and before the talk below goes to it (its effects run after this one): it stands where it would without a picture.
  useLayoutEffect(() => { look.current(); if (stands.current) it.current?.finger(null); }, [state.card?.request]);
  useEffect(() => {
    const g = it.current?.ground(), scroll = g?.el.querySelector<HTMLElement>('.nt-scroll');
    if (!g || !scroll || typeof ResizeObserver === 'undefined') return undefined;
    const { el } = g;
    let asked = 0, glassAsked = 0, from = 0;
    const glassSoon = () => { if (!nextFace) return; glassAsked ||= requestAnimationFrame(() => { glassAsked = 0; const at = it.current?.ground(); if (!at) return; it.current?.through(collectGlass(at.root, at.x, at.y, at.y, at.y + at.height)); }); };
    // Once for each frame at most, and only what stands elsewhere than before is drawn again.
    const ends = () => { atEnd.current = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 48; const now = standing(); if (!now || !stood.current || now.room === stood.current.room) stood.current = now; }, again = () => { asked ||= requestAnimationFrame(() => { asked = 0; ends(); const at = it.current?.ground(); if (!at) return; from = scroll.scrollTop; if (nextFace) it.current?.through(collectGlass(at.root, at.x, at.y, at.y, at.y + at.height)); if (measure(words, el, scroll, at.x, at.y, at.root)) it.current?.over(); }); };
    const both = () => { look.current(); again(); };
    // The keyboard takes the room above her question away or gives it back. Without the dots the edge of the talk moves then, and the question with it; here the edge stays, and the
    // page holds the question where it was: it goes the same way, once the page has done that. The page's own observer comes first, because this one is made a frame later.
    const follows = () => {
      const was = stood.current, now = standing();
      if (was && now && was.room !== now.room && !atEnd.current && Math.abs(now.y - was.y) < 1) {
        scroll.scrollTop += was.room - now.room;
        // Never so far down that "Deny" is under the edge.
        const row = scroll.querySelector('[data-novie-ask] .nt-foot'), cut = row ? row.getBoundingClientRect().bottom - scroll.getBoundingClientRect().bottom : 0;
        if (now.room > was.room && cut > 0) scroll.scrollTop += Math.min(cut, now.room - was.room);
      }
      stood.current = standing();
    };
    // The free top has gone or come: the same words at the same height again, as far as there is room above them. After the page's own way to hold his place, which can't know of it.
    const holds = () => { const r = reads.current; if (r?.due && Math.abs(scroll.scrollTop - r.at) >= 1) scroll.scrollTop = r.at; };
    let sizes: ResizeObserver | null = null;
    const changes = new MutationObserver(again);
    const first = requestAnimationFrame(() => {
      sizes = new ResizeObserver(() => { holds(); follows(); both(); holds(); });
      for (const e of [el, ...el.querySelectorAll('.nt-sky, .nt-scroll, .nt-col, .nt-foot-run')]) sizes.observe(e, { box: e.matches('.nt-col, .nt-scroll') ? 'border-box' : 'content-box' }); // the free top is a padding of the talk
    });
    changes.observe(el, { subtree: true, childList: true, characterData: true });
    // On /next the phone sheet and desktop side bar live on g.root outside .nt: watch g.root for glass changes without re-measuring talk words.
    const glassChanges = g.root !== el ? new MutationObserver(glassSoon) : null;
    glassChanges?.observe(g.root, { subtree: true, childList: true, attributes: true, attributeFilter: ['data-sky-glass', 'data-sky-sheet', 'data-open'] });
    const scrolls = () => { went.current = performance.now(); it.current?.over(); ends(); glassSoon(); if (owed.current) look.current(); if (Math.abs(scroll.scrollTop - from) > scroll.clientHeight / 2) again(); };
    // His finger moves the dots where there is nothing but ground. The page only listens: nothing is held back, no press is made of it, and scrolling and zooming go on as ever.
    // Never while her question stands, in the fade at the top, or while he writes with the keyboard open.
    const writes = () => document.documentElement.hasAttribute('data-short-viewport') && !!document.activeElement?.matches('input, textarea, [contenteditable="true"]');
    const ground = (x: number, y: number): boolean => { if (stands.current || writes() || y < scroll.getBoundingClientRect().top + FADE) return false; const on = document.elementFromPoint(x, y); return !!on && el.contains(on) && !on.closest(NOT_THE_GROUND); };
    let began: { x: number; y: number; at: number } | null = null;
    // The page is asked once for each frame, however many places the browser tells.
    let next: { x: number; y: number } | null = null, soon = 0, free = false, looked = 0;
    const moves = (x: number, y: number) => { next = { x, y }; soon ||= requestAnimationFrame(() => { soon = 0; const p = next, now = performance.now(); next = null; if (!p) return; /* While the talk scrolls, less often: to ask makes the page work. */ if (now - went.current > 200 || now - looked > 120) { free = ground(p.x, p.y); looked = now; } it.current?.finger(free && !stands.current ? p : null); }); };
    const ups = (x: number, y: number, at: number) => { const f = began; began = null; next = null; it.current?.finger(null); if (f && at - f.at < TAP.ms && Math.hypot(x - f.x, y - f.y) < TAP.px && ground(x, y)) it.current?.finger({ x, y, tap: true }); };
    const touched = (e: TouchEvent) => {
      touches.current = e.touches.length > 0; // a stroke that scrolls ends the pointer (`pointercancel`), but not the finger that rests there
      const one = e.touches.length === 1 ? e.touches[0] : null, last = e.changedTouches[0];
      if (e.type === 'touchend' && !e.touches.length && last) { ups(last.clientX, last.clientY, e.timeStamp); return; }
      if (!one || e.type === 'touchcancel') { began = null; next = null; it.current?.finger(null); return; } // two fingers zoom
      if (e.type === 'touchstart') began = { x: one.clientX, y: one.clientY, at: e.timeStamp };
      moves(one.clientX, one.clientY);
    };
    const mouse = (e: PointerEvent) => {
      if (e.pointerType !== 'mouse') return;
      if (e.type === 'pointerdown') began = { x: e.clientX, y: e.clientY, at: e.timeStamp };
      if (e.type === 'pointerup') ups(e.clientX, e.clientY, e.timeStamp); else if (e.type === 'pointerleave') { next = null; it.current?.finger(null); } else moves(e.clientX, e.clientY);
    };
    const TOUCH = ['touchstart', 'touchmove', 'touchend', 'touchcancel'] as const, MOUSE = ['pointerdown', 'pointermove', 'pointerup', 'pointerleave'] as const;
    for (const n of TOUCH) el.addEventListener(n, touched, { passive: true }); for (const n of MOUSE) el.addEventListener(n, mouse, { passive: true });
    const down = () => { touches.current = true; }, up = () => { touches.current = false; };
    scroll.addEventListener('scroll', scrolls, { passive: true });
    window.addEventListener('pointerdown', down, true); for (const e of ['pointerup', 'pointercancel']) window.addEventListener(e, up, true);
    window.addEventListener('resize', both); void document.fonts?.ready.then(again);
    again();
    return () => {
      cancelAnimationFrame(first); cancelAnimationFrame(soon); sizes?.disconnect(); changes.disconnect(); glassChanges?.disconnect(); if (asked) cancelAnimationFrame(asked); if (glassAsked) cancelAnimationFrame(glassAsked); window.clearTimeout(timer.current); el.style.removeProperty('--dots-top'); el.removeAttribute('data-dots-top'); el.removeAttribute('data-dots-on');
      for (const n of TOUCH) el.removeEventListener(n, touched); for (const n of MOUSE) el.removeEventListener(n, mouse);
      scroll.removeEventListener('scroll', scrolls); window.removeEventListener('pointerdown', down, true); for (const e of ['pointerup', 'pointercancel']) window.removeEventListener(e, up, true); window.removeEventListener('resize', both);
    };
  }, [words]);
  const basePic = suppressAction ? 'planet' : shown.picture;
  return <MovingBackground ref={it} picture={drawn ?? basePic} works={drawn ? !!drawn.move : privacyBlocked ? false : shown.works} calm={drawn ? false : !!shown.between} asks={asks} words={words} tasks={nextFace && !hidden ? lights.tasks : undefined} done={nextFace && !hidden ? lights.done : undefined} concept={nextFace} glow={nextFace ? 1 : 0} />;
}
