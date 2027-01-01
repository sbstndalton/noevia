// A picture that is shown stays a moment, whatever comes after it: behind her talk (surfaces/NovieDots.tsx) and behind the pages of her menu (next/menu).
import { useEffect, useRef, useState } from 'react';
import { useHer } from '../../data/novie-mood';
import { isNext } from '../../front';
import { behindHer, type Behind } from './steps';
import { useTaskLights } from './task-lights';

/** So long a step is shown at least: quick ones don't flicker. */
const SHOWN_MS = 1200;
/** So long the last picture goes on when a step is over: the next one mostly comes at once. */
const BETWEEN_MS = 600;

const QUIET_PICS = new Set<Behind['picture']>(['rest', 'planet']);

export function useShown(now: Behind, immediate = false): Behind {
  const [picture, setPicture] = useState(now.picture), since = useRef(performance.now());
  useEffect(() => {
    if (picture === now.picture) return undefined;
    // Privacy/suppression drops any retained action picture immediately so it never lingers or returns.
    if (immediate) {
      since.current = performance.now();
      setPicture(now.picture);
      return undefined;
    }
    // A real active step arriving while quiet switches immediately in /next instead of waiting out the 1.2 s hold.
    const stepArrived = isNext() && QUIET_PICS.has(picture) && now.works && !now.between && !QUIET_PICS.has(now.picture);
    const turn = () => { since.current = performance.now(); setPicture(now.picture); }, left = stepArrived ? 0 : Math.max(now.between ? BETWEEN_MS : 0, SHOWN_MS - (performance.now() - since.current));
    if (left <= 0) { turn(); return undefined; }
    const timer = window.setTimeout(turn, left);
    return () => window.clearTimeout(timer);
  }, [now.picture, now.between, now.works, picture, immediate]);
  if (immediate) return now;
  // What has stopped stands still at once, also while its picture is still there.
  return { picture, works: now.works, ...(now.between && now.picture === picture ? { between: true as const } : {}) };
}

/** Which picture stands on a page that isn't her talk: by what the menus know of her, as the words in the header. Nobody can tell: the last one of this page, still, and the sun if there was none. */
export function useBehindHer(): Behind {
  const now = behindHer(useHer(), useTaskLights()), told = useRef<Behind['picture']>('planet');
  if (now) told.current = now.picture;
  return useShown(now ?? { picture: told.current, works: false });
}
