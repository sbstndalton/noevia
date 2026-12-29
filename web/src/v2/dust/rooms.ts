// Which page has which background, and what the layer looks at there. A page that isn't in here has none.
import type { DustRooms } from './dust-facts';
import type { Numbers, Shape } from './shape';
import { chatShape, type ChatNumbers } from './shapes/chat';
import { dawnHour } from './shapes/dawn';
import { diaryShape, type DiaryNumbers } from './shapes/diary';
import { lowShape } from './shapes/low';
import { isSouthern } from './shapes/moon';
import { novieShape, type NovieNumbers } from './shapes/novie';
import { seatAt } from './shapes/seat';
import { windowAt } from './shapes/window';

export interface Room<Told, Drawn extends Numbers> {
  shape: Shape<Drawn>;
  /** What the shape needs, from what the page told and the clock, and when that will change by itself (null: not by itself). */
  numbers(told: Told, now: number, day: boolean): { numbers: Drawn; next: number | null };
  /** What holds words. `lines`: the dust steps aside for each line by itself. Without it, for the whole of each part, and nothing inside is looked at. */
  words: string; lines: boolean;
  /** Lines come one after the other now, and would be followed with a picture each: as dim everywhere as under words instead, until that is over. */
  writes?(told: Told): boolean;
  /** The box the picture goes down behind. */
  box: string | null;
  /** What stands above the picture. */
  bar: string;
  /** The empty place the page keeps for the picture, where it may stand nowhere else. */
  place: string | null;
}
const sooner = (a: number | null, b: number | null) => (a === null ? b : b === null ? a : Math.min(a, b));
const QUARTER = 900_000;
let south: number | null = null;
/** The moon hardly turns in a quarter of an hour. It is looked at when the page opens or comes back into sight, never by a timer. */
const tonight = (now: number) => ({ numbers: { time: Math.floor(now / QUARTER) * QUARTER, south: south ??= isSouthern(Intl.DateTimeFormat().resolvedOptions().timeZone) ? 1 : 0 }, next: null });
const DIARY_PARTS = '.journal-column > :not(.diary-head, [data-diary-section]), [data-diary-section] > :not(.journal-calendar), .journal-calendar > :not(.journal-month), .journal-month > *';

export const ROOMS: { readonly chat: Room<DustRooms['chat'], ChatNumbers>; readonly diary: Room<DustRooms['diary'], DiaryNumbers>; readonly low: Room<DustRooms['low'], DiaryNumbers>; readonly novie: Room<DustRooms['novie'], NovieNumbers> } = {
  chat: {
    shape: chatShape,
    writes: (told) => told.writing > 0,
    numbers: (told, now, day) => {
      const talk = { chat: 1, ...told }, window = windowAt(now, talk, day), seat = seatAt(now, talk);
      return { numbers: { messages: told.messages, sits: seat.sits ? 1 : 0, lit: window.lit ? 1 : 0, litA: window.lit?.a ?? 0, litB: window.lit?.b ?? 0 }, next: sooner(window.next, seat.next) };
    },
    words: '.thread, .dock, .chat-home .suggest, .chat-home .greet', lines: true, box: ':is(.dock, .home-box) .composer', bar: '.top', place: null,
  },
  diary: {
    shape: diaryShape,
    numbers: (_told, now) => tonight(now),
    words: `.diary-head-t > :not(.diary-sky), ${DIARY_PARTS}`, lines: false, box: null, bar: '.top', place: '.diary-sky',
  },
  // The same page with the moon in the other place. `place`: it has none of its own, but what the page leaves free is looked at again while he scrolls.
  low: { shape: lowShape, numbers: (_told, now) => tonight(now), words: `.diary-head-t, ${DIARY_PARTS}`, lines: false, box: null, bar: '.top', place: '.diary-head-t' },
  novie: {
    shape: novieShape,
    // Her light goes about twelve points an hour: to the quarter is enough, and only when something is told anyway.
    numbers: ({ mood }, now) => ({ numbers: { mood, hour: Math.round(dawnHour(now) * 4) / 4 }, next: null }),
    words: '.nt-col, .nt-middle, .nt-stop, .nt-box', lines: true, box: '.nt-box .composer', bar: '.top, .nt-bar', place: null,
  },
};
