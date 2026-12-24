// What the background may know: numbers, and nothing else. Never a word of what is said, not even its length. A page tells it here; the drawing reads it from here
// and has no other way to a page (tests/client/v2-dust.test.cjs holds both).
import { useSyncExternalStore } from 'react';

/** What each page with a background tells. `waiting` is 1 while something waits for an answer from him, so the background steps back. */
export type DustRooms = {
  /** `messages`: how many the open chat has. */
  chat: { readonly messages: number; readonly waiting: number };
};
export type DustRoom = keyof DustRooms;
type NumbersOnly<T> = { readonly [K in keyof T]: T[K] extends number ? (number extends T[K] ? number : never) : never };

let facts: DustRooms = { chat: { messages: 0, waiting: 0 } };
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
