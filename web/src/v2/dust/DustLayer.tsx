// The drawing layer behind the page: one canvas, last in the page's column and under everything in it. It takes no touch and says nothing to a screen reader. It reads
// where things stand on the page (a few rectangles), never what stands in them.
import { useEffect, useRef, useState } from 'react';
import { usePrefersReducedMotion } from '../lib/motion';
import { readDustColors, type Colors } from './dust-colors';
import { createDust, type Dust, type DustInput } from './dust-engine';
import { useDustFacts, type DustRoom } from './dust-facts';
import type { Box, Page } from './dust-world';
import { ROOMS, type Room } from './rooms';
import type { Numbers } from './shape';
import { createWake, type Wake } from './shapes/whimsy';
import { createScrolling } from './scrolling';
import { wordsIn } from './words';
import './dust.css';

const EVERY_MS = 30; // no more often than there is a new picture
const LOW = 0.2;
interface Battery extends EventTarget { charging: boolean; level: number }
/** A battery that runs low, where the browser tells (an iPhone's doesn't, and neither says so when it saves power). */
function useLowBattery(): boolean {
  const [low, setLow] = useState(false);
  useEffect(() => {
    let battery: Battery | null = null, over = false;
    const read = () => { if (battery) setLow(!battery.charging && battery.level <= LOW); };
    const ask = (navigator as { getBattery?: () => Promise<Battery> }).getBattery;
    void ask?.call(navigator).then((b) => { if (over) return; battery = b; for (const e of ['chargingchange', 'levelchange']) b.addEventListener(e, read); read(); }, () => {});
    return () => { over = true; for (const e of ['chargingchange', 'levelchange']) battery?.removeEventListener(e, read); };
  }, []);
  return low;
}


/** `room`: the page he sees, if it has a background. */
export function DustLayer({ room, moving }: { room: DustRoom | null; moving: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const facts = useDustFacts();
  const reduced = usePrefersReducedMotion();
  const low = useLowBattery();
  const [on, setOn] = useState(false);
  const still = !moving || reduced || low;
  const known = useRef({ room, facts, still });
  const look = useRef<(() => void) | null>(null);

  useEffect(() => {
    const el = canvas.current, main = el?.parentElement;
    if (!el || !main) return undefined;
    const dust: Dust | null = createDust(el, setOn);
    if (!dust) return undefined;
    let colors: Colors | null = readDustColors();
    let told = '';
    let foot = 0, size = '';
    let watched: Element[] = [];
    let left: Page | null = null;
    let wake: Wake | null = null;
    let frame = 0, last = 0;
    const again = () => { if (!frame && !scrolling.now()) frame = window.requestAnimationFrame((at) => { frame = 0; if (at - last < EVERY_MS) { again(); return; } last = at; wake?.again(); }); };
    const scrolling = createScrolling(() => wake?.again(), again);
    // The moon has a place on the page and moves with it, so it never stands behind anything else; where it can't be seen any more there is nothing to draw.
    const scrolled = (e: Event) => { const { room: at } = known.current; if (at && ROOMS[at].place) again(); else scrolling.heard(e); };
    const sizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(again);
    const changes = new MutationObserver(again);
    let listens = false;
    const page = (): Page => {
      const all = main.getBoundingClientRect(), k = known.current;
      const home = k.room && ROOMS[k.room], bar = main.querySelector(home?.bar ?? '.top'), box = home?.box ? main.querySelector(home.box) : null, parts = home ? [...main.querySelectorAll(home.words)] : [];
      // Their parents too: a new part makes them longer.
      const next = [...new Set([main, box, ...parts, ...parts.map((e) => e.parentElement)])].filter((e): e is Element => !!e);
      // A line that comes, goes or grows says so by itself, whatever line it is: that something changed is all that is asked. The Diary is only waited for, until its
      // parts are there; then nothing in it is watched but their size.
      const listen = !!home && (home.lines || !parts.length);
      if (listen !== listens) { listens = listen; if (listen) changes.observe(main, { childList: true, characterData: true, subtree: true }); else changes.disconnect(); }
      if (next.length !== watched.length || next.some((e, i) => e !== watched[i])) { sizes?.disconnect(); for (const e of next) sizes?.observe(e); watched = next; }
      // The box grows with a long draft; the planet stays where it was.
      const now = `${k.room} ${all.width}x${all.height}`;
      const at = box?.getBoundingClientRect(), top = at ? at.top - all.top : all.height;
      // While the page is still being put together there is no box, and its place isn't remembered.
      if (at) { foot = now === size ? Math.max(foot, top) : top; size = now; }
      const own = home?.place ? main.querySelector(home.place)?.getBoundingClientRect() : undefined;
      const from = (r: DOMRect): Box => [Math.round(r.left - all.left), Math.round(r.top - all.top), Math.round(r.right - all.left), Math.round(r.bottom - all.top)];
      const whole = (v: number) => Math.round(Math.min(all.height, Math.max(0, v)));
      return {
        width: Math.round(all.width), height: Math.round(all.height), top: whole(bar ? bar.getBoundingClientRect().bottom - all.top : 0), foot: whole(at ? foot : top), floor: whole(at ? at.bottom - all.top : all.height),
        words: !home ? [] : scrolling.now() && left ? left.words : home.lines ? wordsIn(main, [bar, box, el]) : parts.map((e) => e.getBoundingClientRect()).filter((r) => r.width > 1 && r.height > 1 && r.bottom > all.top && r.top < all.bottom).map(from), ...(own?.width && { place: from(own) }), ...(at && { box: { left: Math.round(at.left - all.left), right: Math.round(at.right - all.left), top: Math.round(top) } }),
      };
    };
    /** Looks at everything once; returns when something will change by itself. */
    const see = (time: number): number | null => {
      if (!colors) return null;
      const k = known.current, now = page();
      if (!now.width || !now.height) return null;
      // While it leaves it stays where it was: the next page's bar and box have nothing to do with it.
      const seen = k.room || !left ? now : { ...left, width: now.width, height: now.height };
      if (k.room) left = now;
      const home = k.room && (ROOMS[k.room] as Room<unknown, Numbers>), waiting = !!k.room && k.facts[k.room].waiting > 0;
      const drawn = home?.numbers(k.facts[k.room!], time, colors.day) ?? { numbers: {}, next: null };
      const next: DustInput = { shape: home?.shape ?? null, facts: drawn.numbers, waiting, scrolling: scrolling.now(), still: k.still, page: seen, colors };
      const said = JSON.stringify([k.room, drawn.numbers, waiting, next.scrolling, k.still, seen, colors.key]);
      if (said !== told) { told = said; dust.set(next); }
      return drawn.next;
    };
    // The one timer there is, for the moment something changes by itself: midnight, five o'clock, ten quiet minutes. None while the page is out of sight.
    wake = createWake(see);
    look.current = wake.again;
    // It doesn't bubble, so it is heard on the way down.
    main.addEventListener('scroll', scrolled, { capture: true, passive: true });
    const theme = new MutationObserver(() => { const next = readDustColors(); if (next?.key === colors?.key) return; colors = next; again(); });
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-preset', 'data-custom', 'data-oled', 'style'] });
    return () => { look.current = null; scrolling.stop(); wake?.stop(); dust.stop(); sizes?.disconnect(); changes.disconnect(); if (frame) window.cancelAnimationFrame(frame); theme.disconnect(); main.removeEventListener('scroll', scrolled, { capture: true }); };
  }, []);
  useEffect(() => { known.current = { room, facts, still }; look.current?.(); }, [room, facts, still]);

  return <canvas ref={canvas} className="dust print:hidden" data-on={on ? '' : undefined} aria-hidden="true" />;
}
