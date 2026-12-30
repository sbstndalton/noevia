// The moving background of Novie's page (lib/dots, components/ui/moving-background.tsx): which picture, and how much room it may take. Loaded only when it is switched on.
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { MovingBackground, type MovingBackgroundRef } from '../components/ui/moving-background';
import type { NovieState, NovieTab } from '../data/novie-tab';
import { fullHeight, pictureHeight } from '../lib/dots/room';
import { pictureOf, type Behind } from '../lib/dots/steps';

/** So long a step is shown at least: quick ones don't flicker. */
const SHOWN_MS = 1200;
/** Room comes back only after so much quiet, never under his finger. */
const QUIET_MS = 2000;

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
  const it = useRef<MovingBackgroundRef>(null), height = useRef<number | null>(null), timer = useRef(0), touches = useRef(false), stands = useRef(false);
  stands.current = !!state.card;
  const look = useRef(() => {
    const box = it.current?.box, ground = box?.parentElement, talk = ground?.querySelector('.nt-scroll'), foot = ground?.querySelector('.nt-foot-run');
    if (!box || !ground || !talk) return;
    const had = height.current, letter = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const end = foot?.getClientRects().length ? foot.getBoundingClientRect().top : ground.getBoundingClientRect().bottom;
    // The card of a new device or a notice gives its own room away first when there is little: that counts as missing.
    const missing = [...ground.querySelectorAll('.nt-new-key')].reduce((n, e) => n + Math.max(0, e.scrollHeight - e.clientHeight - 1), 0);
    const want = pictureHeight({ free: end - talk.getBoundingClientRect().top + (had ?? 0) - missing, ask: ground.querySelector<HTMLElement>('[data-novie-ask]')?.offsetHeight ?? 0, letter,
      full: fullHeight(window.innerWidth, window.innerHeight), low: document.documentElement.hasAttribute('data-short-viewport') });
    const put = (h: number) => { height.current = h; box.style.height = `${h}px`; };
    window.clearTimeout(timer.current);
    if (had === null || want < had) put(want);
    else if (want > had && !stands.current) timer.current = window.setTimeout(() => { if (touches.current) { look.current(); return; } if (!stands.current) { put(want); look.current(); } }, QUIET_MS);
    it.current?.size();
  });
  // Before her question is drawn for the first time, and before the talk below goes to it (its effects run after this one): it never moves because of a picture.
  useLayoutEffect(() => { look.current(); }, [state.card?.request]);
  useEffect(() => {
    const ground = it.current?.box?.parentElement;
    if (!ground || typeof ResizeObserver === 'undefined') return undefined;
    const watch = new ResizeObserver(() => look.current());
    for (const el of [ground, ...ground.querySelectorAll('.nt-sky, .nt-scroll, .nt-col, .nt-foot-run')]) watch.observe(el);
    const down = () => { touches.current = true; }, up = () => { touches.current = false; }, turned = () => look.current();
    window.addEventListener('pointerdown', down, true); for (const e of ['pointerup', 'pointercancel']) window.addEventListener(e, up, true);
    window.addEventListener('resize', turned);
    return () => { watch.disconnect(); window.clearTimeout(timer.current); window.removeEventListener('pointerdown', down, true); for (const e of ['pointerup', 'pointercancel']) window.removeEventListener(e, up, true); window.removeEventListener('resize', turned); };
  }, []);
  return <MovingBackground ref={it} picture={shown.picture} works={shown.works} asks={asks} foot=".nt-box" />;
}
