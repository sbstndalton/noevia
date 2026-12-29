// The drawing layer behind the page: one canvas, last in the page's column and under everything in it. It takes no touch and says nothing to a screen reader. It reads
// where things stand on the page (a few rectangles), never what stands in them.
import { useEffect, useRef, useState } from 'react';
import { usePrefersReducedMotion } from '../lib/motion';
import { useKeyboardOpen } from '../lib/use-keyboard-open';
import { smallDevice } from '../shell/glass';
import { readDustColors, type Colors } from './dust-colors';
import { createDust, type Dust, type DustInput } from './dust-engine';
import { useDustFacts, type DustRoom } from './dust-facts';
import type { Box, Page } from './dust-world';
import { ROOMS, type Room } from './rooms';
import type { Numbers, Shape } from './shape';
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

/** "Movement" in the settings. `calm`: nothing moves, each page has its picture. `soft`: the dust travels when he goes from page to page or something changes, and has settled
 *  within six seconds. `lively`: her light also breathes for as long as she answers. */
export type Movement = 'calm' | 'soft' | 'lively';
/** This device couldn't keep up, or says that it is small. It stays so until the app is opened anew: trying again would stutter again. */
let tired = false;

/** `room`: the page he sees, if it has a background. One layer for the whole app: it stays while he goes from page to page, so the same grains can travel. */
export function DustLayer({ room, movement, off = false }: { room: DustRoom | null; movement: Movement; /** He has the glow switched off: then there is no background either. */ off?: boolean }) {
  return off ? null : <Layer room={room} movement={movement} />;
}

function Layer({ room, movement }: { room: DustRoom | null; movement: Movement }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const facts = useDustFacts();
  const reduced = usePrefersReducedMotion();
  const low = useLowBattery();
  const [on, setOn] = useState(false);
  const [slow, setSlow] = useState(() => { tired ||= smallDevice(navigator); return tired; });
  // With the keyboard open there is little page left and much going on in it: one picture, as dim everywhere as under words, and nothing until it is closed.
  const held = useKeyboardOpen();
  const lively = movement === 'lively', still = movement === 'calm' || reduced || low || slow || held;
  const known = useRef({ room, facts, still, held, lively });
  const look = useRef<(() => void) | null>(null);

  useEffect(() => {
    const el = canvas.current, main = el?.parentElement;
    if (!el || !main) return undefined;
    const dust: Dust | null = createDust(el, setOn, {
      late: () => { tired = true; setSlow(true); },
      // What lies over it may be see-through, but isn't blurred while it moves: the blur would be worked out anew for every picture (dust.css).
      moves: (yes) => { document.documentElement.toggleAttribute('data-dust-moves', yes); },
    });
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
    const writes = () => { const k = known.current; return !!k.room && !!(ROOMS[k.room] as Room<unknown, Numbers>).writes?.(k.facts[k.room]); };
    /** The phone's menu is out, and the page stands aside for it (AppShell): nothing in it can be used, and nothing is measured on its way. */
    const aside = () => main.hasAttribute('inert');
    const page = (): Page => {
      const all = main.getBoundingClientRect(), k = known.current;
      if ((k.held || aside()) && left) return { ...left, width: Math.round(all.width), height: Math.round(all.height) };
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
        words: !home ? [] : (scrolling.now() || writes()) && left ? left.words : home.lines ? wordsIn(main, [bar, box, el]) : parts.map((e) => e.getBoundingClientRect()).filter((r) => r.width > 1 && r.height > 1 && r.bottom > all.top && r.top < all.bottom).map(from), ...(own?.width && { place: from(own) }), ...(at && { box: { left: Math.round(at.left - all.left), right: Math.round(at.right - all.left), top: Math.round(top) } }),
      };
    };
    /** Without the lines the shape has nothing to do with. */
    const near = (at: Page, shape?: Shape): Page => { const b = shape?.reach?.(at); return b ? { ...at, words: at.words.filter((w) => w[0] < b[2] + 20 && w[2] > b[0] - 20 && w[1] < b[3] + 20 && w[3] > b[1] - 20) } : at; };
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
      const next: DustInput = { shape: home?.shape ?? null, facts: drawn.numbers, waiting, scrolling: scrolling.now() || k.held || writes(), still: k.still || aside(), lively: k.lively, page: near(seen, home?.shape), colors };
      const said = JSON.stringify([k.room, drawn.numbers, waiting, next.scrolling, next.still, next.lively, next.page, colors.key]);
      if (said !== told) { told = said; dust.set(next); }
      return drawn.next;
    };
    // The one timer there is, for the moment something changes by itself: midnight, five o'clock, ten quiet minutes. None while the page is out of sight.
    wake = createWake(see);
    look.current = wake.again;
    // It doesn't bubble, so it is heard on the way down.
    main.addEventListener('scroll', scrolled, { capture: true, passive: true });
    const theme = new MutationObserver(() => { const next = readDustColors(); if (next?.key === colors?.key) return; colors = next; again(); });
    const menu = new MutationObserver(again);
    menu.observe(main, { attributes: true, attributeFilter: ['inert'] });
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-preset', 'data-custom', 'data-oled', 'style'] });
    return () => { look.current = null; scrolling.stop(); wake?.stop(); dust.stop(); sizes?.disconnect(); changes.disconnect(); if (frame) window.cancelAnimationFrame(frame); theme.disconnect(); menu.disconnect(); main.removeEventListener('scroll', scrolled, { capture: true }); };
  }, []);
  useEffect(() => { known.current = { room, facts, still, held, lively }; look.current?.(); }, [room, facts, still, held, lively]);

  return <canvas ref={canvas} className="dust print:hidden" data-on={on ? '' : undefined} aria-hidden="true" />;
}
