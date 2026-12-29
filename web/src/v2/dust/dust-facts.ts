// What the background may know: numbers, and nothing else. Never a word of what is said, not even its length. A page tells it here; the drawing reads it from here
// and has no other way to a page (tests/client/v2-dust.test.cjs holds both).
import { useSyncExternalStore } from 'react';

/** What each page with a background tells. `waiting` is 1 while something waits for an answer from him, so the background steps back. */
export type DustRooms = {
  chat: {
    /** How many messages the open chat has. */
    readonly messages: number; readonly waiting: number;
    /** By this device's clock: when the newest message was sent or its answer ended, and when this chat came on the page. */
    readonly last: number; readonly opened: number;
    /** 1 while an answer is being written; 1 while the page shows an error. */
    readonly writing: number; readonly error: number;
  };
  /** Nothing: the Diary tells the background not even a count. */
  diary: { readonly waiting: number };
  /** The Diary with its moon in the other place (shapes/low.ts). */
  low: { readonly waiting: number };
  /** `mood`: how she is, from her door (shapes/novie.ts, MOODS); 0 when nobody knows. */
  novie: { readonly mood: number; readonly waiting: number };
};
export type DustRoom = keyof DustRooms;
type NumbersOnly<T> = { readonly [K in keyof T]: T[K] extends number ? (number extends T[K] ? number : never) : never };

let facts: DustRooms = { chat: { messages: 0, waiting: 0, last: 0, opened: 0, writing: 0, error: 0 }, diary: { waiting: 0 }, low: { waiting: 0 }, novie: { mood: 0, waiting: 0 } };
const heard = new Set<() => void>();
/** Whatever arrives is a number afterwards, also when a caller without types sends something else. */
const number = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? Math.max(0, v) : 0);

export function tellDust<K extends DustRoom>(room: K, next: NumbersOnly<DustRooms[K]>): void {
  // Only what the room is known to tell, and told even when nothing changed: the page that tells it has just been drawn, and the layer looks where things stand now.
  const kept = Object.fromEntries(Object.keys(facts[room]).map((k) => [k, number(next[k as keyof typeof next])]));
  facts = { ...facts, [room]: kept };
  for (const f of [...heard]) f();
}
export const dustFacts = (): DustRooms => facts;
const listen = (f: () => void) => { heard.add(f); return () => { heard.delete(f); }; };
/** A new object each time a page tells something. */
export const useDustFacts = (): DustRooms => useSyncExternalStore(listen, dustFacts, dustFacts);
