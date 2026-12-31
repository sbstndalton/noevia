// The way into the Diary from outside of it (the side bar), and back out one fact: whether a day has something. Never a word of his: only dates pass here, and nothing is kept.
import { go } from '../../shell/routes';
import { isDayId } from '../../lib/diary-model';

/** `earlier`: "On this day", under today. */
export type DiaryWish = { day: string } | 'today' | 'calendar' | 'earlier';
/** So long a wish waits for the page (it is fetched, or covered while she is locked). Later he has gone on to something else. */
const WAITS_MS = 60_000;
let wish: { for: DiaryWish; at: number } | null = null;
const pages = new Set<() => void>();

/** Opens the Diary there, also when its page isn't built yet. */
export function openDiary(what: DiaryWish): void {
  if (typeof what === 'object' && !isDayId(what.day)) return;
  wish = { for: what, at: Date.now() };
  go('diary');
  for (const tell of [...pages]) tell();
}
/** For the Diary's page: what was asked for, once. */
export function takeDiaryWish(): DiaryWish | null {
  const w = wish; wish = null;
  return w && Date.now() - w.at < WAITS_MS ? w.for : null;
}
export function onDiaryWish(tell: () => void): () => void { pages.add(tell); return () => { pages.delete(tell); }; }

const lists = new Set<(day: string, has: boolean) => void>();
/** For a list of days: `has` says whether something of his stands on that day now. Told when the Diary has read, saved or deleted it. */
export function onDiaryDay(tell: (day: string, has: boolean) => void): () => void { lists.add(tell); return () => { lists.delete(tell); }; }
export function tellDiaryDay(day: string, has: boolean): void { if (isDayId(day)) for (const tell of [...lists]) tell(day, has); }
