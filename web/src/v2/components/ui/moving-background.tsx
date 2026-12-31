// The picture of dots behind a page: no box and no edge, the page's words scroll over it. For the eye only: what it shows is always said in words as well, and it takes no press.
// The dots are made once for the life of the page and are the same ones wherever it is opened.
import { useEffect, useImperativeHandle, useRef, useState, type Ref } from 'react';
import { usePrefersReducedMotion } from '../../lib/motion';
import { mix, normalizeColor } from '../../shell/theme';
import { counted } from '../../lib/dots/count';
import { dustColour } from '../../lib/dots/dust';
import { NoeviaDots, type GlassBox, type TaskItem } from '../../lib/dots/engine';
import { drawGlow } from '../../lib/dots/glow';
import { PICTURES, type Picture, type SceneName } from '../../lib/dots/pictures';
import type { Words } from '../../lib/dots/words';

interface Made { dots: NoeviaDots; back: HTMLCanvasElement; glow: HTMLCanvasElement; lastPic: Picture | null; lastTasks: readonly TaskItem[]; glowKey: string; glowAccent: string }
let made: Made | null = null;
let skyHost: HTMLDivElement | null = null;
let skyHostRoot: HTMLElement | null = null;
let skyHostTimer = 0;

/** Returns the single [data-sky-canvas] host as the root's first child, reused across page changes. */
export function acquireSkyCanvasHost(root: HTMLElement): HTMLDivElement {
  window.clearTimeout(skyHostTimer);
  skyHostTimer = 0;
  skyHost?.removeAttribute('data-leaving');
  if (skyHost && skyHostRoot === root && root.contains(skyHost)) return skyHost;
  if (skyHost && skyHostRoot !== root) { skyHost.remove(); skyHost = null; }
  const existing = root.querySelector<HTMLDivElement>(':scope > [data-sky-canvas]');
  if (existing) { skyHost = existing; skyHostRoot = root; return existing; }
  const el = document.createElement('div');
  el.setAttribute('data-sky-canvas', '');
  el.setAttribute('aria-hidden', 'true');
  root.prepend(el);
  skyHost = el;
  skyHostRoot = root;
  return el;
}

/** No page wants dots: they fade at once (tokens.css), and after 1.5 s the element goes. A page that comes before that finds it again; one that comes with the change never saw it fade. */
export function releaseSkyCanvasHost(): void {
  window.clearTimeout(skyHostTimer);
  skyHost?.setAttribute('data-leaving', '');
  skyHostTimer = window.setTimeout(() => {
    skyHostTimer = 0;
    skyHost?.remove();
    skyHost = null;
    skyHostRoot = null;
  }, 1500);
}
function theDots(): Made | null {
  if (made) return made;
  const back = document.createElement('canvas');
  if (!back.getContext('2d')) return null;
  back.dataset.dots = 'back';
  const glow = document.createElement('canvas');
  glow.dataset.dots = 'glow';
  glow.setAttribute('aria-hidden', 'true');
  return (made = { dots: new NoeviaDots({ back, stats: counted }), back, glow, lastPic: null, lastTasks: [], glowKey: '', glowAccent: '' });
}
const EMPTY_TASKS: readonly TaskItem[] = [];
/** The last picture the shared dots were asked to show, across page changes. */
export const lastPicture = (): Picture | null => made?.lastPic ?? null;
/** The last task lights the shared dots were asked to show, across page changes. */
export const lastTaskList = (): readonly TaskItem[] => made?.lastTasks ?? EMPTY_TASKS;
const TOKENS = { ink: '--text', muted: '--text-muted', subtle: '--text-subtle', accent: '--accent', danger: '--danger', yellow: '--warning', green: '--success', bg: '--bg' } as const;
const colourKeys = Object.keys(TOKENS) as (keyof typeof TOKENS)[];
type Palette = Record<keyof typeof TOKENS, string>;
/** The page's colours as they are now, or null when one can't be read. */
function pageColours(): Palette | null {
  const cs = getComputedStyle(document.documentElement);
  const all = Object.entries(TOKENS).map(([k, token]) => [k, normalizeColor(cs.getPropertyValue(token).trim(), (name) => cs.getPropertyValue(name))] as const);
  return all.every(([, hex]) => hex) ? (Object.fromEntries(all) as Palette) : null;
}

/** How much of the yellow is in each step of a wave of it. */
const FLOW = Array.from({ length: 12 }, (_, n) => 0.08 + (0.8 * n) / 11);

/** Light round a light only in the dark: on paper there is none. */
const haloOf = (glow: number): number => (document.documentElement.getAttribute('data-theme') === 'light' ? 0 : glow);
/** Nothing has been placed on this page yet. Not the same as `no room`, which has to be carried out. */
const NOT_YET = '-';
/** The part of the ground the picture lies in, from its top; `floor`: no dot goes below that. */
export interface Place { x?: number; width?: number; top: number; height: number; floor: number; /** Where the words that scroll begin: they fade there. */ edge: number }
export interface MovingBackgroundRef { /** The page element (`el`), the canvas root (`root`), and where the canvas begins on screen (`x, y, width, height`). */ ground: () => { el: HTMLElement; root: HTMLElement; whole: boolean; x: number; y: number; width: number; height: number } | null; place: (at: Place) => void; /** Scrolled, or words stand elsewhere. */ over: () => void; /** Frosted glass boxes on the page for soft dots. */ through: (list: readonly GlassBox[]) => void; /** His finger, in px of the screen; null: it is gone. `tap`: it only touched. */ finger: (at: { x: number; y: number; tap?: boolean } | null) => void; /** Small plain white ripple for an arriving message. */ pulse: () => void }
/** It lies behind the nearest [data-sky-ground] or its parent element. `asks`: what waits for an answer, one small yellow light until then. `words`: where they stand. */
export function MovingBackground({ picture, works, asks, words, tasks, done, still = false, calm = false, quietTasks = false, concept = false, glow = 0, ref }: { picture: SceneName | Picture; works: boolean; asks: string | null; words: Words; tasks?: readonly TaskItem[]; done?: readonly string[]; still?: boolean; /** It hardly moves. */ calm?: boolean; quietTasks?: boolean; concept?: boolean; glow?: number; ref: Ref<MovingBackgroundRef> }) {
  const swatches = useRef<HTMLSpanElement>(null);
  const fade = useRef<HTMLDivElement>(null), here = useRef<HTMLDivElement>(null), all = useRef<HTMLDivElement>(null), was = useRef(NOT_YET), last = useRef<Place | null>(null), accentRef = useRef(''), glowTimer = useRef(0), prevConcept = useRef(concept);
  const reduced = usePrefersReducedMotion();
  // A browser that can't draw it: the page goes on without it (OnlyForTheEye in NovieChat.tsx).
  const [broken, setBroken] = useState<{ error: unknown } | null>(null);
  if (broken) throw broken.error;
  const ground = () => {
    const el = here.current?.parentElement;
    if (!el) return null;
    const root = here.current?.closest<HTMLElement>('[data-sky-ground]') ?? el;
    const whole = root.hasAttribute('data-sky-ground');
    // The whole app root ([data-sky-ground]) starts at its very top behind the header; a single page skips its paddingTop.
    const r = root.getBoundingClientRect(), bar = whole ? 0 : parseFloat(getComputedStyle(root).paddingTop) || 0;
    return { el, root, whole, x: r.left, y: r.top + bar, width: r.width, height: r.height - bar };
  };
  const syncGlow = (immediate = false) => {
    const it = made;
    if (!it) return;
    const theme = document.documentElement.getAttribute('data-theme');
    const less = typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-transparency: reduce)').matches;
    const peak = concept && theme !== 'light' && !less && glow > 0 ? (glow > 1 ? 0.2 : 0.145) : 0;
    const geo = it.dots.geometry();
    if (!geo.W || !was.current) return;
    // The dithered alpha mask depends only on geometry and strength. Reuse it for
    // every colour frame, including a reversal halfway through the page transition.
    const key = [peak, geo.W, Math.round(geo.cx), Math.round(geo.cy), Math.round(geo.R)].join();
    window.clearTimeout(glowTimer.current);
    if (key === it.glowKey && it.glow.hidden === (peak <= 0)) {
      if (peak > 0 && it.glowAccent !== accentRef.current) {
        const ctx = it.glow.getContext('2d');
        if (ctx) {
          ctx.save();
          ctx.globalCompositeOperation = 'source-in';
          ctx.fillStyle = accentRef.current;
          ctx.fillRect(0, 0, it.glow.width, it.glow.height);
          ctx.restore();
          it.glowAccent = accentRef.current;
        }
      }
      return;
    }
    const run = () => {
      if (made !== it || !was.current) return;
      it.glowKey = key;
      it.glowAccent = accentRef.current;
      it.glow.hidden = peak <= 0;
      drawGlow(it.glow, { ...geo, accent: it.glowAccent, peak });
    };
    if (immediate || peak <= 0 || !it.glowKey || it.glow.hidden) run();
    else glowTimer.current = window.setTimeout(run, 150);
  };
  const place = (at: Place) => {
    last.current = at;
    const g = ground(), host = all.current, el = here.current;
    const sx = at.x ?? 0, sw = at.width ?? g?.width ?? 0;
    const strip = fade.current, around = strip?.offsetParent?.getBoundingClientRect();
    if (g && strip && around) { strip.style.top = `${at.edge + g.y - around.top}px`; strip.style.left = `${g.x + sx - around.left}px`; strip.style.width = `${sw}px`; }
    if (!g || !host || !el || !made) return;
    const room = at.height >= 40 && g.width >= 1 && sw >= 1, from = el.getBoundingClientRect(), now = room ? [g.width, g.height, from.left - g.x, from.top - g.y, sx, at.top, sw, at.height, at.floor].map(Math.round) : [];
    if (now.join() === was.current) return;
    was.current = now.join();
    if (g.whole) {
      const rootHost = acquireSkyCanvasHost(g.root);
      rootHost.hidden = !room;
      host.hidden = true;
    } else {
      host.hidden = !room;
    }
    // Without room nothing may be left of the page before: its lights least of all (the Diary shows none).
    if (!room) { made.dots.leaveOff(); made.dots.wipe(); made.glow.hidden = true; return; }
    const [w, h, x, y, stx, top, stw, height, floor] = now;
    if (!g.whole) { host.style.left = `${-x}px`; host.style.top = `${-y}px`; host.style.width = `${w}px`; host.style.height = `${h}px`; }
    made.dots.place(w, h, { x: stx, y: top, w: stw, h: height }, floor);
    syncGlow();
  };
  useImperativeHandle(ref, () => ({ ground, place, over: () => made?.dots.over(), through: (list) => made?.dots.through(list), finger: (at) => { const g = at && ground(); if (at && g) made?.dots.touch(at.x - g.x, at.y - g.y, at.tap); else made?.dots.lift(); }, pulse: () => made?.dots.pulse() }));
  useEffect(() => {
    const it = theDots(), host = all.current;
    if (!host) return undefined;
    if (!it) { setBroken({ error: new Error('no canvas') }); return undefined; }
    it.dots.broken = (error) => { made = null; setBroken({ error }); };
    it.dots.words = words;
    it.dots.concept = concept;
    it.dots.glow = haloOf(glow);
    const g0 = ground();
    const whole = !!g0?.whole;
    if (whole && g0) {
      const rootHost = acquireSkyCanvasHost(g0.root);
      if (it.glow.parentElement !== rootHost || it.back.parentElement !== rootHost) rootHost.append(it.glow, it.back);
    } else {
      host.append(it.glow, it.back);
    }
    let had = '', frame = 0;
    const paint = () => {
      cancelAnimationFrame(frame);
      const c = pageColours();
      if (!c) return;
      // Custom properties jump to the destination. Read the actual CSS colour
      // transitions so both canvases follow the page's clock, even on retarget.
      const samples = swatches.current;
      if (had && samples && document.documentElement.hasAttribute('data-colour-fade')
        && samples.getAnimations?.({ subtree: true }).some((a) => 'transitionProperty' in a && a.transitionProperty === 'color')) {
        colourKeys.forEach((k, i) => { c[k] = normalizeColor(getComputedStyle(samples.children[i]!).color) ?? c[k]; });
        frame = requestAnimationFrame(paint);
      }
      const key = JSON.stringify(c) + document.documentElement.dataset.theme;
      if (key === had) return;
      had = key;
      accentRef.current = c.accent; it.dots.glow = haloOf(glow);
      it.dots.paint({ ink: c.ink, accent: c.accent, yellow: c.yellow, green: c.green, flow: FLOW.map((k) => mix(c.yellow, c.ink, k)), greenFlow: FLOW.map((k) => mix(c.green, c.ink, k)), dust: dustColour({ bg: c.bg, text: c.ink, muted: c.muted, subtle: c.subtle, accent: c.accent, danger: c.danger }) }, true);
      syncGlow(true);
    };
    paint(); was.current = NOT_YET; if (last.current) place(last.current);
    const watch = new MutationObserver(paint);
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-colour-fade', 'data-motion', 'data-preset', 'data-custom', 'data-oled', 'data-nx-own', 'data-nx-own-tone', 'style'] });
    return () => {
      window.clearTimeout(glowTimer.current);
      cancelAnimationFrame(frame);
      watch.disconnect();
      it.dots.asks(null);
      it.dots.leaveOff();
      if (whole) releaseSkyCanvasHost();
      else { it.glow.remove(); it.back.remove(); }
    };
  }, [words]);
  useEffect(() => {
    const it = made; if (!it) return;
    const d = it.dots, next = typeof picture === 'string' ? PICTURES[picture] : picture;
    const conceptChanged = prevConcept.current !== concept;
    prevConcept.current = concept;
    it.lastPic = next; d.reduced = reduced; d.working = works; d.still = still; d.gentle = calm; d.concept = concept; d.glow = haloOf(glow); d.show(next); d.go();
    if (conceptChanged && last.current) { was.current = NOT_YET; place(last.current); }
    syncGlow();
  }, [reduced, works, still, calm, concept, glow, picture]);
  useEffect(() => { made?.dots.asks(asks); }, [asks]);
  useEffect(() => {
    const it = made;
    if (!it) return;
    if (tasks === undefined) { it.lastTasks = EMPTY_TASKS; it.dots.tasks(EMPTY_TASKS, [], true); return; }
    it.lastTasks = tasks;
    it.dots.tasks(tasks, done ?? [], quietTasks);
  }, [tasks, done, quietTasks]);
  // The strip stands in the page itself: whoever asks how high it is (components/use-seen.ts) finds the strip and not a box around it.
  return <><div ref={here} aria-hidden="true" data-moving-background={typeof picture === 'string' ? picture : 'moon'} data-works={works ? '' : undefined}>
    <div ref={all} />
    <span ref={swatches} style={{ position: 'absolute', visibility: 'hidden' }}>
      {Object.values(TOKENS).map((token) => <span key={token} style={{ color: `var(${token})` }} />)}
    </span>
  </div><div ref={fade} aria-hidden="true" data-dots-fade="" /></>;
}
