// What the menus may know of her: written by the object that holds the talk, read by the shell. It asks nothing and holds none of the talk, so the shell needs none of her
// page's code for it.
import { useSyncExternalStore } from 'react';

export interface Her {
  /** The page of the talk: its menu is there only when this is `open` or `unreachable`. */
  at: 'checking' | 'locked' | 'open' | 'unreachable';
  /** Null: locked, not reachable, or not asked yet. */
  mood: 'awake' | 'asleep' | null;
  /** She is at it, not asleep and not waiting for his answer. */
  working: boolean;
  /** An answer of hers runs, whatever its state: `stop` ends it. */
  running: boolean;
  /** ... but she sleeps, over the answer or before it. */
  asleepOver: boolean;
  /** She has written to him first, and he hasn't seen it yet. */
  wrote: boolean;
  /** True only when unlocked and her door supports shared notes (false on older doors or when locked). */
  notes?: boolean;
  /** She asks him something and waits for his answer. Never what: that stands only on its own card, on her page. False while she is locked or out of reach: then nobody knows. */
  asks: boolean;
  /** The task in whose talk she asks, for the way there. Null: her open talk. */
  asksIn?: string | null;
  /** How many passkeys open her, and whether he still has to read that one was added. Null: locked, or an older door that doesn't say. */
  keys?: { count: number; news: boolean } | null;
  /** What has opened her here. With `password` she can't be offered the Diary. Null: locked, or an older door that knows only passkeys. */
  with?: 'passkey' | 'password' | null;
  /** Opens the list of them on her page. */
  showKeys?: () => void;
  /** The step she is at, as her door names it (data/novie-tab.ts, `Doing`). Null: none, or nobody knows. */
  step?: string | null;
  /** How full her two memory notes are (integer 0..=100). Null: absent, locked, or unknown. */
  memoryPercent?: number | null;
  /** Stops what she is doing, and says whether that worked. */
  stop: (() => Promise<boolean>) | null;
}
/** Older than this, nobody knows any more how she is: the page asks every minute or two. */
const STALE_MS = 180_000;
let stale: ReturnType<typeof setTimeout> | undefined;
const NOBODY: Her = { at: 'checking', mood: null, working: false, running: false, asleepOver: false, wrote: false, asks: false, notes: false, memoryPercent: null, stop: null };
let her = NOBODY;
/** The object of her talk has her open here, and speaks for her. While it doesn't (her page was not opened yet, she is locked, her door gave no answer) data/novie-asks.ts asks. */
let held = false;
export const herIsHeld = (): boolean => held;
const readers = new Set<() => void>();

/** `asksUntil`: until when her question can be answered, by this device's clock; 0 or not there: she asks nothing. */
export type HerTold = Omit<Her, 'asks'> & { asksUntil?: number };
let ends: ReturnType<typeof setTimeout> | undefined, until = 0;
/** Her question is over when its time is, also if nobody comes to say so. */
function endsAt(at: number): boolean {
  clearTimeout(ends);
  until = at;
  const left = until - Date.now();
  if (!(left > 0)) return false;
  ends = setTimeout(() => put({ ...her, asks: false }), left);
  (ends as { unref?: () => void }).unref?.();
  return true;
}
/** The page is there again, perhaps after the device slept: a question whose time is over by the clock is gone, whatever its timer says. */
export function asksOver(): void { if (her.asks && until <= Date.now()) put({ ...her, asks: false }); }
/** While nobody else speaks for her: only that she asks. */
export function tellAsks(at: number, asksIn: string | null = null): void { if (!held) put({ ...her, asks: endsAt(at), asksIn }); }
/** While nobody else speaks for her: what the quiet status check tells. Never marks her talk held or open, and never reveals private time or locks. */
export function tellQuiet(next: Pick<Her, 'mood' | 'working' | 'step' | 'memoryPercent'>, at: number, asksIn: string | null = null): void {
  if (held) return;
  clearTimeout(stale);
  if (next.mood || typeof next.memoryPercent === 'number') {
    stale = setTimeout(() => { if (!held) put({ ...her, mood: null, working: false, step: null, memoryPercent: null }); }, STALE_MS);
    (stale as { unref?: () => void }).unref?.();
  }
  put({ ...her, ...next, asks: endsAt(at), asksIn });
}
export function tellHer(next: HerTold | null): void {
  held = next?.at === 'open';
  clearTimeout(stale);
  if (next?.mood || typeof next?.memoryPercent === 'number') {
    stale = setTimeout(() => { put({ ...her, mood: null, working: false, running: false, asleepOver: false, wrote: false, step: null, memoryPercent: null }); }, STALE_MS);
    (stale as { unref?: () => void }).unref?.();
  }
  const { asksUntil = 0, ...rest } = next ?? NOBODY as HerTold;
  put({ ...rest, notes: rest.notes ?? false, asks: endsAt(asksUntil) });
}
function put(to: Her): void {
  if (to.at === her.at && to.mood === her.mood && to.working === her.working && to.running === her.running && to.asleepOver === her.asleepOver && to.wrote === her.wrote && (to.notes ?? false) === (her.notes ?? false) && to.asks === her.asks && (to.asksIn ?? null) === (her.asksIn ?? null) && to.keys?.count === her.keys?.count && to.keys?.news === her.keys?.news && to.showKeys === her.showKeys && to.with === her.with && (to.step ?? null) === (her.step ?? null) && (to.memoryPercent ?? null) === (her.memoryPercent ?? null) && to.stop === her.stop) return;
  her = to;
  for (const fn of [...readers]) fn();
}
const subscribe = (fn: () => void) => { readers.add(fn); return () => { readers.delete(fn); }; };
export function useHer(): Her { return useSyncExternalStore(subscribe, () => her, () => NOBODY); }
/** Only where the talk stands, for the shell: a step of hers is no reason to draw all of it again. */
export function useHerAt(): Her['at'] { return useSyncExternalStore(subscribe, () => her.at, () => NOBODY.at); }
