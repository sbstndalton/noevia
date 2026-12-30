// What isn't everybody's yet, and who sees it. The server names the accounts that may try (`tryNew`, rs try_new.rs); each thing is on only where one of them has switched it on, on this
// device, in Settings, Appearance. Everybody else has the app as it is. A new thing gets its name here, its words in shell/TryNew.tsx, and stands in TRYABLE from the commit on that
// brings it: before that there would be a switch with nothing behind it.
import { useCallback, useContext, useRef, useSyncExternalStore } from 'react';
import { isNext } from '../front';
import { readPref, writePref } from '../lib/persist';
import { useFeature } from './features';
import { SessionContext } from './session';

export type NewThing = 'tasks' | 'nav';
/** `nav` has its code and no switch: the next front end (/next) came instead of it, and what its browser suite still finds stays red until somebody wants it again. */
export const TRYABLE: readonly NewThing[] = ['tasks'];

const readers = new Set<() => void>();
const key = (thing: NewThing, userId: string): string => `tryNew.${thing}.${userId}`;

/** Switched on here. The next front end is made of these things: there they have no switch, and only the server's word counts. */
const chosen = (thing: NewThing, userId: string): boolean => isNext() || readPref<unknown>(key(thing, userId), false) === true;

/** What the server said last, for what isn't drawn. */
let offers: { userId: string; on: boolean } | null = null;
/** Whether he tries it now, for what isn't drawn (data/novie-tasks.ts): switched on here, and offered to this account. Not before the server has said so. */
export const switchedOn = (thing: NewThing, userId: string): boolean => offers?.on === true && offers.userId === userId && chosen(thing, userId);

export interface Trying {
  /** The server offers it to this account and he has switched it on here. The only one of these that shows anything. */
  on: boolean;
  /** Whether the server offers it. Null: it hasn't said yet. */
  offered: boolean | null;
  /** He has switched it on here, whatever the server says: for keeping a place free until it has. */
  wanted: boolean;
  /** It was asked and gave no answer. */
  failed: boolean;
  choose: (on: boolean) => void;
}

export function useTrying(thing: NewThing): Trying {
  const userId = useContext(SessionContext)?.user.id ?? '';
  const { on: tries, known, failed } = useFeature('tryNew'), nextPage = useFeature('nextPage').on;
  const on = tries || (isNext() && nextPage);
  // A question that got no answer takes back none that was there.
  const said = useRef<boolean | null>(null);
  if (known && !failed) { said.current = on; if (offers?.userId !== userId || offers.on !== on) offers = { userId, on }; }
  const wanted = useSyncExternalStore((fn) => { readers.add(fn); return () => { readers.delete(fn); }; }, () => chosen(thing, userId), () => false);
  const choose = useCallback((next: boolean) => { writePref(key(thing, userId), next); for (const fn of [...readers]) fn(); }, [thing, userId]);
  return { on: wanted && said.current === true, offered: said.current, wanted, failed: failed && said.current === null, choose };
}
