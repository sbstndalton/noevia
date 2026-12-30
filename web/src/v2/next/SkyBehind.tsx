// Loaded lazily by Sky.tsx only when the moving background switch is on.
// Reads the shared last picture and lights from MovingBackground so 'last' survives page changes.
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { lastPicture, lastTaskList, MovingBackground, type MovingBackgroundRef } from '../components/ui/moving-background';
import { moonPicture, PICTURES, type Picture } from '../lib/dots/pictures';
import type { TaskItem } from '../lib/dots/engine';
import { pictureHeight, share } from '../lib/dots/room';
import { measure, Words } from '../lib/dots/words';
import { listenFinger } from '../lib/dots/finger';
import type { SkyPicture, SkyProps } from './Sky';

const EMPTY_TASKS: readonly TaskItem[] = [];
const EMPTY_DONE: readonly string[] = [];

/** Local calendar day key so the moon picture stays identical during a day and refreshes after midnight. */
export const localDayKey = (d: Date): string => `${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`;
let cachedMoon: { day: string; pic: Picture } | null = null;
export function moonForDay(now: Date = new Date()): Picture {
  const day = localDayKey(now);
  if (cachedMoon && cachedMoon.day === day) return cachedMoon.pic;
  const pic = moonPicture(now);
  cachedMoon = { day, pic };
  return pic;
}

/** Resolves the picture a page wants to show, keeping the shared last picture on 'last' or unknown state. */
export function resolveSkyPicture(want: SkyPicture, last: Picture | null, known: boolean, now: Date = new Date()): Picture {
  if (!known) return last ?? PICTURES.rest;
  if (want === 'last') return last ?? PICTURES.rest;
  if (want === 'moon') return moonForDay(now);
  return PICTURES[want];
}

/** Tasks the engine receives: always empty on the Diary moon, kept as last when unknown. */
export function resolveSkyTasks(want: SkyPicture, tasks: readonly TaskItem[] | undefined, last: readonly TaskItem[], known: boolean): readonly TaskItem[] {
  if (want === 'moon') return EMPTY_TASKS;
  if (!known) return last;
  return tasks ?? EMPTY_TASKS;
}

export default function SkyBehind({ picture, works = false, tasks, done, known = true, asks = false }: SkyProps) {
  const it = useRef<MovingBackgroundRef>(null);
  const talk = useRef<HTMLElement | null>(null);
  const asksRef = useRef(asks);
  const [words] = useState(() => new Words(() => talk.current?.scrollTop ?? 0));
  const wasDiary = useRef(false);
  const wasKnown = useRef(known);
  const scrolledAt = useRef(-Infinity);
  asksRef.current = asks;

  const isDiary = picture === 'moon';
  const shownPic = resolveSkyPicture(picture, lastPicture(), known);
  const shownTasks = resolveSkyTasks(picture, tasks, lastTaskList(), known);
  const shownWorks = known && !isDiary && picture !== 'last' && works;
  const quiet = isDiary || wasDiary.current || (!wasKnown.current && known) || tasks === undefined;
  const shownDone = quiet || !known ? EMPTY_DONE : done ?? EMPTY_DONE;

  useEffect(() => {
    wasDiary.current = isDiary;
    wasKnown.current = known;
  }, [isDiary, known]);

  const look = useRef(() => {
    const g = it.current?.ground();
    if (!g) return;
    const scroll = g.el.querySelector<HTMLElement>('[data-sky-scroll]');
    const stageEl = g.el.querySelector<HTMLElement>('[data-sky-stage]');
    const floorEl = g.el.querySelector<HTMLElement>('[data-sky-floor]');
    talk.current = scroll;
    const { innerWidth: width, innerHeight: height } = window;
    const letter = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const low = document.documentElement.hasAttribute('data-short-viewport');
    const skyH = low || height <= 620 || letter > 20 ? 0 : share(width, height);
    g.el.style.setProperty('--sky-h', `${skyH}px`);
    const edge = scroll ? scroll.getBoundingClientRect().top - g.y : 0;
    const floor = floorEl ? Math.min(g.height, floorEl.getBoundingClientRect().top - g.y) : g.height;
    const free = Math.max(0, floor - edge);
    if (stageEl) {
      const sr = stageEl.getBoundingClientRect();
      const top = Math.max(0, sr.top + (scroll?.scrollTop ?? 0) - g.y);
      const h = Math.max(0, Math.min(floor - top, sr.height || skyH));
      it.current?.place({ top, height: h, floor, edge });
    } else {
      it.current?.place({ top: edge, height: pictureHeight(width, height, free), floor, edge });
    }
  });

  useLayoutEffect(() => {
    look.current();
    if (asks) it.current?.finger(null);
  });
  useEffect(() => {
    const g = it.current?.ground();
    if (!g || typeof ResizeObserver === 'undefined') return undefined;
    const { el } = g;
    const scroll = el.querySelector<HTMLElement>('[data-sky-scroll]');
    let asked = 0, from = 0;
    const again = () => {
      asked ||= requestAnimationFrame(() => {
        asked = 0;
        const at = it.current?.ground();
        if (!at) return;
        const sc = el.querySelector<HTMLElement>('[data-sky-scroll]');
        talk.current = sc;
        from = sc?.scrollTop ?? 0;
        if (measure(words, el, sc ?? el, at.x, at.y)) it.current?.over();
      });
    };
    const both = () => { look.current(); again(); };
    const sizes = new ResizeObserver(both);
    sizes.observe(el);
    if (scroll) sizes.observe(scroll);
    const changes = new MutationObserver(again);
    changes.observe(el, { subtree: true, childList: true, characterData: true });
    const scrolls = () => {
      scrolledAt.current = performance.now();
      it.current?.over();
      if (scroll && Math.abs(scroll.scrollTop - from) > scroll.clientHeight / 2) again();
    };
    const unlistenFinger = listenFinger(
      el,
      () => asksRef.current,
      (at) => it.current?.finger(at),
      () => scrolledAt.current,
    );
    scroll?.addEventListener('scroll', scrolls, { passive: true });
    window.addEventListener('resize', both);
    void document.fonts?.ready.then(again);
    again();
    return () => {
      sizes.disconnect();
      changes.disconnect();
      if (asked) cancelAnimationFrame(asked);
      el.style.removeProperty('--sky-h');
      unlistenFinger();
      scroll?.removeEventListener('scroll', scrolls);
      window.removeEventListener('resize', both);
    };
  }, [words]);

  return (
    <MovingBackground
      ref={it}
      picture={shownPic}
      works={shownWorks}
      asks={null}
      words={words}
      tasks={shownTasks}
      done={shownDone}
      still={!known}
      quietTasks={quiet}
    />
  );
}
