// The picture of dots behind a page. It has a box of its own, where no word ever stands; around it lies quiet dust, behind everything. For the eye only: what it shows is always
// said in words as well. The dots are made once for the life of the page and are the same ones wherever it is opened.
import { useEffect, useImperativeHandle, useRef, useState, type Ref } from 'react';
import { usePrefersReducedMotion } from '../../lib/motion';
import { normalizeColor } from '../../shell/theme';
import { counted } from '../../lib/dots/count';
import { dustColour } from '../../lib/dots/dust';
import { NoeviaDots } from '../../lib/dots/engine';
import type { SceneName } from '../../lib/dots/pictures';

interface Made { dots: NoeviaDots; back: HTMLCanvasElement; front: HTMLCanvasElement }
let made: Made | null = null;
function theDots(): Made | null {
  if (made) return made;
  const back = document.createElement('canvas'), front = document.createElement('canvas');
  if (!back.getContext('2d') || !front.getContext('2d')) return null;
  back.dataset.dots = 'back'; front.dataset.dots = 'front';
  return (made = { dots: new NoeviaDots({ back, front, stats: counted }), back, front });
}
const TOKENS = { ink: '--text', muted: '--text-muted', subtle: '--text-subtle', accent: '--accent', danger: '--danger', yellow: '--warning', green: '--success', bg: '--bg' } as const;
/** The page's colours as they are now, or null when one can't be read. */
function pageColours(): { [k in keyof typeof TOKENS]: string } | null {
  const cs = getComputedStyle(document.documentElement);
  const all = Object.entries(TOKENS).map(([k, token]) => [k, normalizeColor(cs.getPropertyValue(token).trim(), (name) => cs.getPropertyValue(name))] as const);
  return all.every(([, hex]) => hex) ? (Object.fromEntries(all) as { [k in keyof typeof TOKENS]: string }) : null;
}
/** A light that is answered goes white and is seen so for a moment before it is dust again. */
const WHITE_MS = 1600;

export interface MovingBackgroundRef { box: HTMLDivElement | null; /** The page or the box has another size. */ size: () => void }
/** It lies behind the element it stands in. `asks`: what waits for an answer, one small yellow star until then. `foot`: no dot goes behind this and what is below it. */
export function MovingBackground({ picture, works, asks, foot, ref }: { picture: SceneName; works: boolean; asks: string | null; foot: string; ref: Ref<MovingBackgroundRef> }) {
  const box = useRef<HTMLDivElement>(null), all = useRef<HTMLDivElement>(null), was = useRef('');
  const reduced = usePrefersReducedMotion();
  // A browser that can't draw it: the page goes on without it (OnlyForTheEye in NovieChat.tsx).
  const [broken, setBroken] = useState<{ error: unknown } | null>(null);
  if (broken) throw broken.error;
  const size = () => {
    const el = box.current, ground = el?.parentElement, host = all.current;
    if (!el || !ground || !host || !made) return;
    // Not under the bar at the top, which would cover the dots there.
    const b = el.getBoundingClientRect(), whole = ground.getBoundingClientRect(), bar = parseFloat(getComputedStyle(ground).paddingTop) || 0, g = { left: whole.left, top: whole.top + bar, width: whole.width, height: whole.height - bar }, f = ground.querySelector(foot)?.getBoundingClientRect(), room = b.height >= 1 && b.width >= 1;
    const now = room ? [g.width, g.height, b.left - g.left, b.top - g.top, b.width, b.height, f?.height ? f.top - g.top : g.height].map(Math.round) : [];
    if (now.join() === was.current) return;
    was.current = now.join();
    host.hidden = !room;
    if (!room) { made.dots.leaveOff(); return; }
    const [w, h, x, y, bw, bh, floor] = now;
    host.style.left = `${-x}px`; host.style.top = `${-y}px`; host.style.width = `${w}px`; host.style.height = `${h}px`;
    made.dots.place(w, h, { x, y, w: bw, h: bh }, floor);
  };
  useImperativeHandle(ref, () => ({ box: box.current, size }));
  useEffect(() => {
    const it = theDots(), host = all.current;
    if (!host) return undefined;
    if (!it) { setBroken({ error: new Error('no canvas') }); return undefined; }
    it.dots.broken = (error) => { made = null; setBroken({ error }); };
    host.append(it.back, it.front);
    let last = '';
    const paint = () => {
      const c = pageColours(), key = JSON.stringify(c);
      if (!c || key === last) return;
      last = key;
      it.dots.paint({ ink: c.ink, yellow: c.yellow, green: c.green, dust: dustColour({ bg: c.bg, text: c.ink, muted: c.muted, subtle: c.subtle, accent: c.accent, danger: c.danger }) });
    };
    paint(); was.current = ''; size();
    const watch = new MutationObserver(paint);
    watch.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-preset', 'data-custom', 'data-oled', 'style'] });
    return () => { watch.disconnect(); it.dots.setTasks([]); it.dots.leaveOff(); it.back.remove(); it.front.remove(); };
  }, []);
  useEffect(() => { const d = made?.dots; if (!d) return; d.reduced = reduced; d.working = works; d.show(picture); d.go(); }, [reduced, works, picture]);
  const lit = useRef<string | null>(null);
  useEffect(() => {
    const d = made?.dots;
    if (!d) return undefined;
    const before = lit.current;
    lit.current = asks;
    if (asks) { d.setTasks([{ id: asks, state: 'needs' }]); return undefined; }
    if (!before) { d.setTasks([]); return undefined; }
    d.setTasks([{ id: before, state: 'working' }]);
    const timer = window.setTimeout(() => d.setTasks([]), WHITE_MS);
    return () => window.clearTimeout(timer);
  }, [asks]);
  return <div ref={box} aria-hidden="true" data-moving-background={picture} data-works={works ? '' : undefined} data-asks-light={asks ? '' : undefined}><div ref={all} /></div>;
}
