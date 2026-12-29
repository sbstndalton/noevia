// Which page has which picture in its sky. A page that isn't in here has none.
import type { DustRooms } from './dust-facts';
import type { Numbers, Shape } from './shape';
import { chatShape, type ChatNumbers } from './shapes/chat';
import { dawnHour } from './shapes/dawn';
import { diaryShape, type DiaryNumbers } from './shapes/diary';
import { isSouthern } from './shapes/moon';
import { novieShape, type NovieNumbers } from './shapes/novie';
import { windowAt } from './shapes/window';

export interface Room<Told, Drawn extends Numbers> {
  shape: Shape<Drawn>;
  /** What the shape needs, from what the page told and the clock, and when that will change by itself (null: not by itself). */
  numbers(told: Told, now: number, day: boolean): { numbers: Drawn; next: number | null };
}
const QUARTER = 900_000;
let south: number | null = null;

export const ROOMS: { readonly chat: Room<DustRooms['chat'], ChatNumbers>; readonly diary: Room<DustRooms['diary'], DiaryNumbers>; readonly novie: Room<DustRooms['novie'], NovieNumbers> } = {
  chat: {
    shape: chatShape,
    numbers: (told, now, day) => { const { lit, next } = windowAt(now, { chat: 1, ...told }, day); return { numbers: { messages: told.messages, lit: lit ? 1 : 0, litA: lit?.a ?? 0, litB: lit?.b ?? 0 }, next }; },
  },
  diary: {
    shape: diaryShape,
    // The moon hardly turns in a quarter of an hour. It is looked at when the page opens or comes back into sight, never by a timer.
    numbers: (_told, now) => ({ numbers: { time: Math.floor(now / QUARTER) * QUARTER, south: south ??= isSouthern(Intl.DateTimeFormat().resolvedOptions().timeZone) ? 1 : 0 }, next: null }),
  },
  novie: {
    shape: novieShape,
    // Her light goes about twelve points an hour: to the quarter is enough, and only when something is told anyway.
    numbers: ({ mood }, now) => ({ numbers: { mood, hour: Math.round(dawnHour(now) * 4) / 4 }, next: null }),
  },
};
