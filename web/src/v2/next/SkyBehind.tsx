// Loaded lazily by Sky.tsx only when the moving background switch is on.
// Reads the shared last picture and lights from MovingBackground so 'last' survives page changes.
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { lastPicture, lastTaskList, MovingBackground, type MovingBackgroundRef } from '../components/ui/moving-background';
import { moonPicture, PICTURES, type Picture } from '../lib/dots/pictures';
import type { TaskItem } from '../lib/dots/engine';
import { pictureHeight, sky as skyHeight, start as wordStart } from '../lib/dots/room';
import { collectGlass } from '../lib/dots/glass';
import { useTaskLights } from '../lib/dots/task-lights';
import { measure, Words } from '../lib/dots/words';
import { listenFinger } from '../lib/dots/finger';
import { useShown } from '../lib/dots/shown';
import { behindTask } from '../lib/dots/steps';
import { useAgentOutline } from '../lib/dots/agent-outline-hook';
import { isDiaryLocation } from './chat/task-offer';
import { useSkyWithCodeLights } from './code/lights-ui';
import { clearSkySilhouette, reserveSkyRoom, staticRect, type SkyPicture, type SkyProps } from './Sky';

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
  if (!known) return last ?? PICTURES.planet;
  if (want === 'last') return last ?? PICTURES.planet;
  if (want === 'moon') return moonForDay(now);
  return PICTURES[want];
}

/** Tasks the engine receives: always empty on the Diary moon, kept as last when unknown. */
export function resolveSkyTasks(want: SkyPicture, tasks: readonly TaskItem[] | undefined, last: readonly TaskItem[], known: boolean): readonly TaskItem[] {
  if (want === 'moon') return EMPTY_TASKS;
  if (!known) return last;
  return tasks ?? EMPTY_TASKS;
}

/** The parts of a page that he sees now. A page's own scroller can stand inside the frame's, and a list beside a task be put away: it is the scroller round the room for the picture, else the innermost. */
export function skyParts(el: HTMLElement): { scroll: HTMLElement | null; stage: HTMLElement | null; floor: HTMLElement | null } {
  const seen = (name: string) => [...el.querySelectorAll<HTMLElement>(`[data-sky-${name}]`)].filter((e) => e.getClientRects().length > 0);
  // Her screen (data-sky-cover) stands in the place of a page's room for the picture.
  const stage = seen('stage')[0] ?? seen('cover')[0] ?? null;
  return { stage, scroll: stage?.closest<HTMLElement>('[data-sky-scroll]') ?? seen('scroll').at(-1) ?? null, floor: seen('floor')[0] ?? null };
}

export interface SkyWatchDeps {
  /** Where glass can stand that isn't in the page. */
  root?: HTMLElement;
  words: Words;
  measureWords: (words: Words, el: HTMLElement, sc: HTMLElement, x: number, y: number) => boolean;
  ground: () => { el: HTMLElement; x: number; y: number; width: number; height: number } | null;
  place: () => void;
  over: () => void;
  onGlass?: (el: HTMLElement, x: number, y: number, height: number) => void;
  onScrollAt: (t: number) => void;
  onScroller?: (sc: HTMLElement | null) => void;
}

/** Watches ground, scroller, stage, and floor elements even when a page replaces them while Sky stays mounted. */
export function watchSky(el: HTMLElement, deps: SkyWatchDeps): () => void {
  let scroll: HTMLElement | null = null;
  let stage: HTMLElement | null = null;
  let floor: HTMLElement | null = null;
  let asked = 0, glassAsked = 0, from = 0;

  const sizes = new ResizeObserver(() => both());
  sizes.observe(el);

  const syncTargets = (): boolean => {
    const { scroll: nextScroll, stage: nextStage, floor: nextFloor } = skyParts(el);
    let changed = false;
    if (nextScroll !== scroll) {
      if (scroll) sizes.unobserve(scroll);
      if (nextScroll) sizes.observe(nextScroll);
      scroll = nextScroll;
      deps.onScroller?.(scroll);
      changed = true;
    }
    if (nextStage !== stage) {
      if (stage) sizes.unobserve(stage);
      if (nextStage) sizes.observe(nextStage);
      stage = nextStage;
      changed = true;
    }
    if (nextFloor !== floor) {
      if (floor) sizes.unobserve(floor);
      if (nextFloor) sizes.observe(nextFloor);
      floor = nextFloor;
      changed = true;
    }
    return changed;
  };

  const glassSoon = () => {
    glassAsked ||= requestAnimationFrame(() => {
      glassAsked = 0;
      const at = deps.ground();
      if (!at) return;
      deps.onGlass?.(el, at.x, at.y, at.height);
    });
  };
  const again = () => {
    asked ||= requestAnimationFrame(() => {
      asked = 0;
      const at = deps.ground();
      if (!at) return;
      if (syncTargets()) deps.place();
      from = scroll?.scrollTop ?? 0;
      deps.onGlass?.(el, at.x, at.y, at.height);
      if (deps.measureWords(deps.words, el, scroll ?? el, at.x, at.y)) deps.over();
    });
  };
  const both = () => { syncTargets(); deps.place(); again(); };

  const changes = new MutationObserver(again);
  // The phone's sheet and the side bar stand beside the page, not in it.
  const outside = deps.root && deps.root !== el ? new MutationObserver(glassSoon) : null;
  outside?.observe(deps.root!, { subtree: true, attributes: true, attributeFilter: ['data-sky-glass', 'data-sky-sheet'] });
  changes.observe(el, {
    subtree: true,
    childList: true,
    characterData: true,
    attributes: true,
    attributeFilter: ['data-sky-scroll', 'data-sky-stage', 'data-sky-cover', 'data-sky-floor'],
  });

  const scrolls = (e: Event) => {
    const current = scroll;
    if (!current || e.target !== current) return;
    deps.onScrollAt(performance.now());
    deps.over();
    glassSoon();
    if (Math.abs(current.scrollTop - from) > current.clientHeight / 2) again();
  };

  el.addEventListener('scroll', scrolls, { capture: true, passive: true });
  window.addEventListener('resize', both);
  syncTargets();
  again();

  return () => {
    sizes.disconnect();
    changes.disconnect();
    outside?.disconnect();
    if (asked) cancelAnimationFrame(asked);
    if (glassAsked) cancelAnimationFrame(glassAsked);
    el.removeEventListener('scroll', scrolls, { capture: true });
    window.removeEventListener('resize', both);
  };
}

export default function SkyBehind({ picture: rawPicture, works: rawWorks = false, calm = false, task, tasks, done, known: rawKnown = true, asks = false, outlineKey = null, suppressed = false }: SkyProps) {
  const known = rawKnown && !suppressed;
  const it = useRef<MovingBackgroundRef>(null);
  const talk = useRef<HTMLElement | null>(null);
  const asksRef = useRef(asks);
  const [words] = useState(() => new Words(() => talk.current?.scrollTop ?? 0));
  const wasDiary = useRef(false);
  const wasKnown = useRef(known);
  const mountedRef = useRef(lastPicture() !== null);
  const scrolledAt = useRef(-Infinity);
  const storeLights = useTaskLights();
  asksRef.current = asks;

  const isDiaryRoute = isDiaryLocation();
  const hideThinking = suppressed || isDiaryRoute;
  const taskNow = useShown(behindTask(hideThinking ? null : task ?? null, hideThinking ? false : rawWorks), hideThinking);
  const picture = task !== undefined ? taskNow.picture : rawPicture;
  const works = task !== undefined ? taskNow.works : rawWorks;
  const pictureRef = useRef<SkyPicture>(picture);
  pictureRef.current = picture;

  const isDiary = picture === 'moon';
  const outlineActive = task !== undefined
    ? !!task && task.state === 'working'
    : rawWorks && rawPicture !== 'moon' && rawPicture !== 'last';
  const privacyBlocked = suppressed || isDiary || isDiaryRoute;
  const outlineBlocked = !known || privacyBlocked || asks || !outlineActive || !outlineKey;
  const outline = useAgentOutline(outlineKey, outlineBlocked, privacyBlocked);
  const baseTasks = tasks !== undefined ? tasks : storeLights.tasks;
  const baseKnown = tasks !== undefined ? known : known && storeLights.known;
  const { tasks: effectiveTasks, known: effectiveKnown } = useSkyWithCodeLights(picture, baseTasks, baseKnown, tasks === undefined && known);
  const shownPic = outline && !outlineBlocked ? outline : (suppressed ? PICTURES.planet : resolveSkyPicture(picture, lastPicture(), known));
  const shownTasks = suppressed ? EMPTY_TASKS : resolveSkyTasks(picture, effectiveTasks, lastTaskList(), effectiveKnown);
  const shownWorks = known && !isDiary && !isDiaryRoute && !suppressed && picture !== 'last' && (outline && !outlineBlocked ? !!outline.move : works) && !asks;
  const quiet = isDiary || suppressed || wasDiary.current || (!wasKnown.current && effectiveKnown);
  const shownDone = quiet || !effectiveKnown ? EMPTY_DONE : done ?? (tasks === undefined ? storeLights.done : EMPTY_DONE);

  useEffect(() => {
    wasDiary.current = isDiary;
    wasKnown.current = effectiveKnown;
  }, [isDiary, effectiveKnown]);

  const look = useRef((placeCanvas = true) => {
    const g = it.current?.ground();
    if (!g) return;
    const { scroll, stage: stageEl, floor: floorEl } = skyParts(g.el);
    talk.current = scroll;
    const { innerWidth: width, innerHeight: height } = window;
    const letter = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
    const low = document.documentElement.hasAttribute('data-short-viewport');
    const skyH = low || letter > 20 ? 0 : skyHeight(width, height);
    const startH = low || letter > 20 ? 0 : wordStart(width, height);
    // Its room at the top of what scrolls (tokens.css): none on a low view, with large letters, and without dots.
    g.el.toggleAttribute('data-sky-on', startH > 0);
    g.el.style.setProperty('--sky-h', `${startH}px`);
    const above = stageEl && scroll ? staticRect(stageEl, g.root).top + scroll.scrollTop - staticRect(scroll, g.root).top : 0;
    g.el.style.setProperty('--sky-above', `${Math.max(0, Math.round(above))}px`);
    if (!placeCanvas) {
      // Cold mount before MovingBackground's effects have set picture=shownPic: keep neutral still silhouette until useEffect paints the true canvas (0 empty frames, 0 half-sun flash).
      reserveSkyRoom(g.el, pictureRef.current, asksRef.current);
      return;
    }
    const col = staticRect(scroll ?? stageEl ?? g.el, g.root);
    const sx = col.left - g.x;
    const sw = col.width;
    const edge = scroll ? staticRect(scroll, g.root).top - g.y : Math.max(0, col.top - g.y);
    const floor = g.whole ? g.height : floorEl ? Math.min(g.height, staticRect(floorEl, g.root).top - g.y) : g.height;
    const free = Math.max(0, floor - edge);
    if (stageEl?.hasAttribute('data-sky-cover')) {
      // Her screen stands where the picture would: the picture keeps behind it, so only the stars are seen. None with large letters, as on every page.
      const at = staticRect(stageEl, g.root);
      it.current?.place({ x: at.left - g.x, width: at.width, top: at.top - g.y, height: skyH ? at.height : 0, floor, edge });
    } else if (stageEl) {
      // From the top of what scrolls, as on his page; the room only says where the words begin.
      const sr = staticRect(stageEl, g.root);
      const top = Math.max(0, scroll ? edge : sr.top - g.y);
      const h = low || letter > 20 ? 0 : Math.max(0, Math.min(floor - top, skyH || sr.height));
      it.current?.place({ x: sx, width: sw, top, height: h, floor, edge });
    } else {
      it.current?.place({ x: sx, width: sw, top: edge, height: low || letter > 20 ? 0 : (skyH || pictureHeight(width, height, free)), floor, edge });
    }
  });

  useLayoutEffect(() => {
    look.current(mountedRef.current || lastPicture() !== null);
    if (asks) it.current?.finger(null);
  });
  useEffect(() => {
    const g = it.current?.ground();
    if (!mountedRef.current) {
      mountedRef.current = true;
      look.current(true);
    }
    if (g) clearSkySilhouette(g.root);
    else clearSkySilhouette();
    if (!g || typeof ResizeObserver === 'undefined') return undefined;
    const { el } = g;
    const unwatch = watchSky(el, {
      root: g.root,
      words,
      measureWords: (w, page, sc, ox, oy) => measure(w, page, sc, ox, oy, g.root),
      ground: () => it.current?.ground() ?? null,
      place: () => look.current(),
      over: () => it.current?.over(),
      onGlass: (_root, ox, oy, h) => it.current?.through(collectGlass(g.root, ox, oy, oy, oy + h)),
      onScrollAt: (t) => { scrolledAt.current = t; },
      onScroller: (sc) => { talk.current = sc; },
    });
    const unlistenFinger = listenFinger(
      el,
      () => asksRef.current,
      (at) => it.current?.finger(at),
      () => scrolledAt.current,
    );
    void document.fonts?.ready.then(() => {
      const at = it.current?.ground();
      if (!at) return;
      const sc = skyParts(el).scroll;
      talk.current = sc;
      if (measure(words, el, sc ?? el, at.x, at.y, at.root)) it.current?.over();
    });
    return () => {
      unwatch();
      clearSkySilhouette(g.root);
      el.removeAttribute('data-sky-on');
      el.style.removeProperty('--sky-h');
      el.style.removeProperty('--sky-above');
      unlistenFinger();
    };
  }, [words]);

  return (
    <MovingBackground
      ref={it}
      picture={shownPic}
      works={shownWorks}
      calm={outline ? false : calm}
      asks={null}
      words={words}
      tasks={shownTasks}
      done={shownDone}
      still={!known || asks}
      quietTasks={quiet}
      concept
      glow={1}
    />
  );
}
