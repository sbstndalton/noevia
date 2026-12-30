// The moving background of Novie's page (lib/dots, components/ui/moving-background.tsx): which picture, where it lies behind the talk, and where words stand over it. Loaded only when
// it is switched on.
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { MovingBackground, type MovingBackgroundRef } from '../components/ui/moving-background';
import type { NovieState, NovieTab } from '../data/novie-tab';
import { freeTop, pictureHeight } from '../lib/dots/room';
import { pictureOf, type Behind } from '../lib/dots/steps';
import { measure, Words } from '../lib/dots/words';

/** So long a step is shown at least: quick ones don't flicker. */
const SHOWN_MS = 1200;
/** Room comes back only after so much quiet, never under his finger. */
const QUIET_MS = 2000;
/** The room her page keeps for what she is doing (.nt-sky). */
const STEP = 40;

function useShown(now: Behind): Behind {
  const [picture, setPicture] = useState(now.picture), since = useRef(performance.now());
  useEffect(() => {
    if (picture === now.picture) return undefined;
    const turn = () => { since.current = performance.now(); setPicture(now.picture); }, left = SHOWN_MS - (performance.now() - since.current);
    if (left <= 0) { turn(); return undefined; }
    const timer = window.setTimeout(turn, left);
    return () => window.clearTimeout(timer);
  }, [now.picture, picture]);
  // What has stopped stands still at once, also while its picture is still there.
  return { picture, works: now.works };
}

export function NovieDots({ state, tab, asks }: { state: NovieState; tab: NovieTab; /** Her question, as long as it can be answered. */ asks: string | null }) {
  const shown = useShown(pictureOf(state, { doing: tab.doing(), away: tab.awayUntil(), sure: tab.sure() }));
  const it = useRef<MovingBackgroundRef>(null), had = useRef<number | null>(null), timer = useRef(0), touches = useRef(false), stands = useRef(false);
  /** Whether he was at the end of the talk before the newest thing came; and the free top is to go, but he is reading right below it. */
  const atEnd = useRef(true), owed = useRef(false);
  /** Where her question was last, and the room above it (tokens.css). */
  const stood = useRef<{ y: number; room: number } | null>(null);
  const talk = useRef<HTMLElement | null>(null), [words] = useState(() => new Words(() => talk.current?.scrollTop ?? 0));
  stands.current = !!state.card;
  const look = useRef(() => {
    const g = it.current?.ground(), scroll = g?.el.querySelector<HTMLElement>('.nt-scroll'), box = g?.el.querySelector('.nt-box');
    if (!g || !scroll) return;
    talk.current = scroll; g.el.toggleAttribute('data-dots-on', true);
    const { innerWidth: width, innerHeight: height } = window, edge = scroll.getBoundingClientRect().top - g.y, sky = g.el.querySelector('.nt-sky')?.getBoundingClientRect(),
      // Below the place of a step, whether one stands there or not: the picture doesn't move when that comes and goes.
      top = sky?.width ? Math.max(sky.top - g.y + STEP, edge) : edge, floor = box?.getClientRects().length ? box.getBoundingClientRect().top - g.y : g.height, free = floor - top;
    const low = document.documentElement.hasAttribute('data-short-viewport');
    const want = freeTop({ width, height, free, letter: parseFloat(getComputedStyle(document.documentElement).fontSize) || 16, asks: stands.current, low });
    const put = (h: number) => { had.current = h; if (h) h += Math.round(sky?.width ? STEP : 0); g.el.style.setProperty('--dots-top', `${h}px`); g.el.toggleAttribute('data-dots-top', h > 0); };
    window.clearTimeout(timer.current);
    // Her question comes while he reads at the very top: the words stay under his finger, and the free top goes once it is out of view. Everywhere else its going moves nothing.
    owed.current = had.current !== null && want < had.current && stands.current && !low && !atEnd.current && scroll.scrollTop < had.current + STEP;
    if (had.current === null || (want < had.current && !owed.current)) put(want);
    else if (want > had.current) timer.current = window.setTimeout(() => { if (!touches.current) put(want); look.current(); }, QUIET_MS);
    it.current?.place({ top, height: pictureHeight(width, height, free), floor, edge });
  });
  const standing = (): { y: number; room: number } | null => {
    const g = it.current?.ground(), ask = talk.current?.querySelector('[data-novie-ask]');
    return g && ask ? { y: ask.getBoundingClientRect().top - g.y, room: parseFloat(getComputedStyle(talk.current!).paddingTop) || 0 } : null;
  };
  // Before her question is drawn for the first time, and before the talk below goes to it (its effects run after this one): it stands where it would without a picture.
  useLayoutEffect(() => { look.current(); }, [state.card?.request]);
  useEffect(() => {
    const g = it.current?.ground(), scroll = g?.el.querySelector<HTMLElement>('.nt-scroll');
    if (!g || !scroll || typeof ResizeObserver === 'undefined') return undefined;
    const { el } = g;
    let asked = 0, from = 0;
    // Once for each frame at most, and only what stands elsewhere than before is drawn again.
    const ends = () => { atEnd.current = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 48; const now = standing(); if (!now || !stood.current || now.room === stood.current.room) stood.current = now; }, again = () => { asked ||= requestAnimationFrame(() => { asked = 0; ends(); const at = it.current?.ground(); if (!at) return; from = scroll.scrollTop; if (measure(words, el, scroll, at.x, at.y)) it.current?.over(); }); };
    const both = () => { look.current(); again(); };
    // The keyboard takes the room above her question away or gives it back. Without the dots the edge of the talk moves then, and the question with it; here the edge stays, and the
    // page holds the question where it was: it goes the same way, once the page has done that. The page's own observer comes first, because this one is made a frame later.
    const follows = () => {
      const was = stood.current, now = standing();
      if (was && now && was.room !== now.room && !atEnd.current && Math.abs(now.y - was.y) < 1) scroll.scrollTop += was.room - now.room;
      stood.current = standing();
    };
    let sizes: ResizeObserver | null = null;
    const changes = new MutationObserver(again);
    const first = requestAnimationFrame(() => {
      sizes = new ResizeObserver(() => { follows(); both(); });
      for (const e of [el, ...el.querySelectorAll('.nt-sky, .nt-scroll, .nt-col, .nt-foot-run')]) sizes.observe(e);
    });
    changes.observe(el, { subtree: true, childList: true, characterData: true });
    const scrolls = () => { it.current?.over(); ends(); if (owed.current) look.current(); if (Math.abs(scroll.scrollTop - from) > scroll.clientHeight / 2) again(); };
    const down = () => { touches.current = true; }, up = () => { touches.current = false; };
    scroll.addEventListener('scroll', scrolls, { passive: true });
    window.addEventListener('pointerdown', down, true); for (const e of ['pointerup', 'pointercancel']) window.addEventListener(e, up, true);
    window.addEventListener('resize', both); void document.fonts?.ready.then(again);
    again();
    return () => {
      cancelAnimationFrame(first); sizes?.disconnect(); changes.disconnect(); if (asked) cancelAnimationFrame(asked); window.clearTimeout(timer.current); el.style.removeProperty('--dots-top'); el.removeAttribute('data-dots-top'); el.removeAttribute('data-dots-on');
      scroll.removeEventListener('scroll', scrolls); window.removeEventListener('pointerdown', down, true); for (const e of ['pointerup', 'pointercancel']) window.removeEventListener(e, up, true); window.removeEventListener('resize', both);
    };
  }, [words]);
  return <MovingBackground ref={it} picture={shown.picture} works={shown.works} asks={asks} words={words} />;
}
