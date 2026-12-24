// The drawing layer behind the page: one canvas, last in the page's column and under everything in it. It takes no touch and says nothing to a screen reader. It reads
// where things stand on the page (a few rectangles), never what stands in them.
import { useEffect, useRef, useState } from 'react';
import { usePrefersReducedMotion } from '../lib/motion';
import { readDustColors, type Colors } from './dust-colors';
import { createDust, type Dust, type DustInput } from './dust-engine';
import { useDustFacts } from './dust-facts';
import type { Page } from './dust-world';
import { wordsOf } from './words';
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

const PARTS = '.thread, .dock, .chat-home .suggest, .chat-home .greet'; // whose size says that something has moved
const BOX = ':is(.dock, .home-box) .composer';

export function DustLayer({ here, moving }: { here: boolean; moving: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const facts = useDustFacts();
  const reduced = usePrefersReducedMotion();
  const low = useLowBattery();
  const [on, setOn] = useState(false);
  const still = !moving || reduced || low;
  const known = useRef({ here, ...facts, still });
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
    let frame = 0, last = 0;
    const words = wordsOf(main);
    const soon = () => { if (!frame) frame = window.requestAnimationFrame((at) => { frame = 0; if (at - last < EVERY_MS) { soon(); return; } last = at; look.current?.(); }); };
    const again = () => { words.forget(); soon(); };
    // Scrolling moves whole messages, and what they are made of isn't measured again. Something small that scrolls moves what is in it.
    const scrolled = (e: Event) => { if (e.target instanceof Element && e.target.clientHeight > main.clientHeight / 2) soon(); else again(); };
    // A line that comes, goes or grows says so by itself, whatever line it is. That it changed is all that is asked.
    const changes = new MutationObserver(again);
    let hears = false;
    const watchWords = () => { const here = known.current.here; if (here === hears) return; hears = here; words.forget(); if (here) changes.observe(main, { childList: true, characterData: true, subtree: true }); else changes.disconnect(); };
    const sizes = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(again);
    const page = (): Page => {
      const all = main.getBoundingClientRect(), k = known.current;
      const bar = main.querySelector('.top'), box = main.querySelector(BOX), parts = k.here ? [...main.querySelectorAll(PARTS)] : [];
      const next = [main, box, ...parts].filter((e): e is Element => !!e);
      if (next.length !== watched.length || next.some((e, i) => e !== watched[i])) { sizes?.disconnect(); for (const e of next) sizes?.observe(e); watched = next; }
      // The box grows with a long draft; the planet stays where it was.
      const now = `${all.width}x${all.height}`;
      const at = box?.getBoundingClientRect(), top = at ? at.top - all.top : all.height;
      // While the page is still being put together there is no box, and its place isn't remembered.
      if (at) { foot = now === size ? Math.max(foot, top) : top; size = now; }
      const whole = (v: number) => Math.round(Math.min(all.height, Math.max(0, v)));
      return {
        width: Math.round(all.width), height: Math.round(all.height), top: whole(bar ? bar.getBoundingClientRect().bottom - all.top : 0), foot: whole(at ? foot : top), floor: whole(at ? at.bottom - all.top : all.height),
        words: k.here ? words.find([bar, box, el]) : [],
      };
    };
    look.current = () => {
      watchWords();
      if (!colors) return;
      const k = known.current, now = page();
      if (!now.width || !now.height) return;
      // While it leaves it stays where it was: the next page's bar and box have nothing to do with it.
      const seen = k.here || !left ? now : { ...left, width: now.width, height: now.height };
      if (k.here) left = now;
      const next: DustInput = { ...k, page: seen, colors };
      const said = JSON.stringify([k, seen, colors.key]);
      if (said === told) return;
      told = said;
      dust.set(next);
    };
    look.current();
    // It doesn't bubble, so it is heard on the way down.
    main.addEventListener('scroll', scrolled, { capture: true, passive: true });
    const theme = new MutationObserver(() => { const next = readDustColors(); if (next?.key === colors?.key) return; colors = next; again(); });
    theme.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-preset', 'data-custom', 'data-oled', 'style'] });
    return () => { look.current = null; dust.stop(); sizes?.disconnect(); changes.disconnect(); if (frame) window.cancelAnimationFrame(frame); theme.disconnect(); main.removeEventListener('scroll', scrolled, { capture: true }); };
  }, []);
  useEffect(() => { known.current = { here, ...facts, still }; look.current?.(); }, [here, facts, still]);

  return <canvas ref={canvas} className="dust print:hidden" data-on={on ? '' : undefined} aria-hidden="true" />;
}
