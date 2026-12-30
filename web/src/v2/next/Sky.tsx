// The dots behind every page of the next front end.
// One canvas lives for the life of the page inside MovingBackground; each page places <Sky /> as the first child of its ground element.
import { Component, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { MovingBackground, type MovingBackgroundRef } from '../components/ui/moving-background';
import { moonPicture, PICTURES, type Picture } from '../lib/dots/pictures';
import type { TaskItem } from '../lib/dots/engine';
import { pictureHeight } from '../lib/dots/room';
import { measure, Words } from '../lib/dots/words';
import { readPref } from '../lib/persist';
import { isNext } from '../front';

export type SkyPicture = 'planet' | 'moon' | 'code' | 'last';
export interface SkyProps {
  picture: SkyPicture;
  works?: boolean;
  tasks?: readonly TaskItem[];
  done?: readonly string[];
  known?: boolean;
  asks?: boolean;
}

const KEY = 'movingBackground';
const EMPTY_TASKS: readonly TaskItem[] = [];
const EMPTY_DONE: readonly string[] = [];

/** Whether dots are enabled: a stored preference always wins; nothing stored means on for next and off for today. */
export const readSkyEnabled = (): boolean => readPref<unknown>(KEY, isNext()) === true;
const subscribe = (tell: () => void) => {
  window.addEventListener('storage', tell);
  return () => window.removeEventListener('storage', tell);
};
export const useSkyEnabled = (): boolean => useSyncExternalStore(subscribe, readSkyEnabled, isNext);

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

/** Resolves the picture a page wants to show, keeping the last picture on 'last' or unknown state. */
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

class OnlyForTheEye extends Component<{ children: ReactNode }, { broken: boolean }> {
  state = { broken: false };
  static getDerivedStateFromError(): { broken: boolean } { return { broken: true }; }
  render() { return this.state.broken ? null : this.props.children; }
}

function SkyInner({ picture, works = false, tasks, done, known = true }: SkyProps) {
  const it = useRef<MovingBackgroundRef>(null);
  const talk = useRef<HTMLElement | null>(null);
  const [words] = useState(() => new Words(() => talk.current?.scrollTop ?? 0));
  const lastPic = useRef<Picture | null>(null);
  const lastTasks = useRef<readonly TaskItem[]>(EMPTY_TASKS);
  const wasDiary = useRef(false);
  const wasKnown = useRef(known);

  const isDiary = picture === 'moon';
  const shownPic = resolveSkyPicture(picture, lastPic.current, known);
  const shownTasks = resolveSkyTasks(picture, tasks, lastTasks.current, known);
  const shownWorks = known && !isDiary && picture !== 'last' && works;
  const quiet = isDiary || wasDiary.current || (!wasKnown.current && known);
  const shownDone = quiet || !known ? EMPTY_DONE : done ?? EMPTY_DONE;

  useEffect(() => {
    lastPic.current = shownPic;
    if (known) lastTasks.current = shownTasks;
    wasDiary.current = isDiary;
    wasKnown.current = known;
  }, [shownPic, shownTasks, isDiary, known]);

  const look = useRef(() => {
    const g = it.current?.ground();
    if (!g) return;
    const scroll = g.el.querySelector<HTMLElement>('[data-sky-scroll]');
    const floorEl = g.el.querySelector<HTMLElement>('[data-sky-floor]');
    talk.current = scroll;
    const { innerWidth: width, innerHeight: height } = window;
    const edge = scroll ? scroll.getBoundingClientRect().top - g.y : 0;
    const floor = floorEl ? Math.min(g.height, floorEl.getBoundingClientRect().top - g.y) : g.height;
    const free = Math.max(0, floor - edge);
    it.current?.place({ top: edge, height: pictureHeight(width, height, free), floor, edge });
  });

  useLayoutEffect(() => { look.current(); });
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
      it.current?.over();
      if (scroll && Math.abs(scroll.scrollTop - from) > scroll.clientHeight / 2) again();
    };
    scroll?.addEventListener('scroll', scrolls, { passive: true });
    window.addEventListener('resize', both);
    void document.fonts?.ready.then(again);
    again();
    return () => {
      sizes.disconnect();
      changes.disconnect();
      if (asked) cancelAnimationFrame(asked);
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

export function Sky(props: SkyProps) {
  const on = useSkyEnabled();
  if (!on) return null;
  return (
    <OnlyForTheEye>
      <SkyInner {...props} />
    </OnlyForTheEye>
  );
}
