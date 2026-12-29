// The drawing layer: one canvas, last in the page's column and under everything in it, laid exactly over the band of sky a page keeps above its words (SkyBand.tsx). It takes no
// height, no touch, and says nothing to a screen reader. It reads where things stand on the page (a few rectangles), never what stands in them.
import { useEffect, useRef, useState } from 'react';
import { usePrefersReducedMotion } from '../lib/motion';
import { smallDevice } from '../shell/glass';
import { readDustColors, type Colors } from './dust-colors';
import { createDust, type Dust, type DustInput } from './dust-engine';
import { useDustFacts, type DustRoom } from './dust-facts';
import { bandOf } from './dust-world';
import { ROOMS, type Room } from './rooms';
import type { Numbers } from './shape';
import { createWake, type Wake } from './shapes/whimsy';
import { wordsIn } from './words';
import './dust.css';

const EVERY_MS = 30; // no more often than there is a new picture
const LOW = 0.2;
const LEAST = 60; // points: a lower band is no sky any more
const COMES_MS = 1000; // so long a page that has a sky may take to bring it; until then the last one stays, and the grains can travel from there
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
  const lively = movement === 'lively', still = movement === 'calm' || reduced || low || slow;
  const known = useRef({ room, facts, still, lively });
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
    let told = '', place = '';
    let drawn: DustInput | null = null;
    let watched: Element | null = null;
    let since = 0; // when the page began to do without the sky it should have
    let wake: Wake | null = null;
    let frame = 0, last = 0;
    const again = () => { if (!frame) frame = window.requestAnimationFrame((at) => { frame = 0; if (at - last < EVERY_MS) { again(); return; } last = at; wake?.again(); }); };
    const sizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(again);
    sizes?.observe(main);
    // That something came, went or changed is all that is asked: it may be the sky itself, or a line that reaches into it.
    const changes = new MutationObserver(again);
    changes.observe(main, { childList: true, characterData: true, subtree: true });
    /** The phone's menu is out, and the page stands aside for it (AppShell): nothing in it can be used, and nothing is measured on its way. */
    const aside = () => main.hasAttribute('inert');
    const gone = () => { told = ''; drawn = null; dust.set({ shape: null, facts: {}, waiting: false, still: true, page: bandOf(0, 0, []), colors: colors! }); };
    /** Looks at everything once; returns when something will change by itself. */
    const see = (time: number): number | null => {
      if (!colors) return null;
      const k = known.current;
      if (aside()) { if (drawn && !drawn.still) { drawn = { ...drawn, still: true }; told = ''; dust.set(drawn); } return null; }
      const sky = k.room && main.querySelector('[data-sky]');
      if (sky !== watched) { if (watched) sizes?.unobserve(watched); if (sky) sizes?.observe(sky); watched = sky || null; }
      if (!k.room) { since = 0; gone(); return null; }
      if (!sky) { since ||= time; if (time - since < COMES_MS) return since + COMES_MS; gone(); return null; }
      since = 0;
      const all = main.getBoundingClientRect(), r = sky.getBoundingClientRect(), [width, height] = [Math.round(r.width), Math.round(r.height)];
      if (width < LEAST || height < LEAST) { gone(); return null; }
      const at = [Math.round(r.left - all.left), Math.round(r.top - all.top), width, height].join(' ');
      if (at !== place) { place = at; const [x, y] = at.split(' '); Object.assign(el.style, { left: `${x}px`, top: `${y}px`, width: `${width}px`, height: `${height}px` }); }
      const home = ROOMS[k.room] as Room<unknown, Numbers>, { numbers, next } = home.numbers(k.facts[k.room], time, colors.day);
      drawn = { shape: home.shape, facts: numbers, waiting: k.facts[k.room].waiting > 0, still: k.still, lively: k.lively, page: bandOf(width, height, wordsIn(main, r, [el])), colors };
      const said = JSON.stringify([k.room, numbers, drawn.waiting, k.still, k.lively, drawn.page, colors.key]);
      if (said !== told) { told = said; dust.set(drawn); }
      return next;
    };
    // The one timer there is, for the moment something changes by itself: midnight, five o'clock. None while the page is out of sight.
    wake = createWake(see);
    look.current = wake.again;
    const theme = new MutationObserver(() => { const next = readDustColors(); if (next?.key === colors?.key) return; colors = next; again(); });
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-preset', 'data-custom', 'data-oled', 'style'] });
    const menu = new MutationObserver(again);
    menu.observe(main, { attributes: true, attributeFilter: ['inert'] });
    return () => { look.current = null; wake?.stop(); dust.stop(); sizes?.disconnect(); changes.disconnect(); menu.disconnect(); theme.disconnect(); if (frame) window.cancelAnimationFrame(frame); };
  }, []);
  useEffect(() => { known.current = { room, facts, still, lively }; look.current?.(); }, [room, facts, still, lively]);

  return <canvas ref={canvas} className="dust print:hidden" data-on={on ? '' : undefined} aria-hidden="true" />;
}
