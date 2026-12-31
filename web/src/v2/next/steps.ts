// The two bars of the next front end and the browser's history. Novie's places are one step: whoever goes from his everyday page to her, and there from the talk to her tasks and to what she made,
// is one step back at that everyday page again, with the bar's own "Back" as with the phone's. Something opened inside a place (one task) is a step of its own, as ever.
// Each step carries how deep it is (`history.state`), so a reload changes nothing.
import { workspaceFromHash } from '../data/workspaces';
import { isHers } from '../shell/nav-list';
import { parseHash } from '../shell/routes';

/** How many steps the last everyday page lies behind; 0: this is one. */
interface Mark { deep: number }
const KEY = 'noeviaDeep';
const read = (w: Window): Mark | null => { const v = (w.history.state as Record<string, unknown> | null)?.[KEY]; return typeof v === 'number' && v >= 0 ? { deep: v } : null; };
const put = (w: Window, deep: number, hash?: string) => w.history.replaceState({ ...(w.history.state as object | null), [KEY]: deep }, '', hash);

export const hashIsHers = (hash: string): boolean => { const { known, surface, rest } = parseHash(hash), app = workspaceFromHash(hash); return isHers(app || !known ? null : surface, rest, app); };

let last = 0, going: { to: string; timer: number } | null = null, leaving = 0;
const left = (w: Window): void => { w.clearTimeout(leaving); leaving = 0; };

/** Puts another of her places in the stead of this one, without a step. */
function swap(w: Window, to: string): void {
  const oldURL = w.location.href;
  put(w, Math.max(1, read(w)?.deep ?? 1), to);
  last = read(w)!.deep;
  if (w.location.href !== oldURL) w.dispatchEvent(new HashChangeEvent('hashchange', { oldURL, newURL: w.location.href }));
}
function arrive(w: Window): void {
  if (!going) return;
  const { to, timer } = going;
  going = null; w.clearTimeout(timer);
  swap(w, to);
}
/** To one of her places from another. The browser goes back a moment later: a second press until then changes where to, and goes no step further. */
export function toHers(to: string, w: Window = window): void {
  if (going) { going.to = to; return; }
  const deep = read(w)?.deep ?? 0;
  if (deep === 0 || !hashIsHers(w.location.hash)) { w.location.hash = to; return; }
  if (deep === 1) { swap(w, to); return; }
  // Out of the task he was in first, or it would stay behind him.
  going = { to, timer: w.setTimeout(() => arrive(w), 400) };
  w.history.go(1 - deep);
}
/** To the everyday page he came from. Pressed twice quickly it is one press: the browser is on its way already. */
export function backToDay(day: string, w: Window = window): void {
  if (leaving) return;
  const deep = read(w)?.deep ?? 0;
  if (deep === 0) { w.location.hash = day; return; }
  w.history.go(-deep);
  // Whatever became of the steps behind him: he doesn't stay here. Any step that comes says that he has left.
  leaving = w.setTimeout(() => { leaving = 0; if (hashIsHers(w.location.hash)) w.location.hash = day; }, 600);
}

/** Where this step stands among the browser's, where it says so: a step that came in the stead of another has its number. */
const numberOf = (w: Window): number | null => (w as { navigation?: { currentEntry?: { index?: number } | null } }).navigation?.currentEntry?.index ?? null;

/** Marks every step as it comes. `day`: where Back leads somebody who came straight to her, by a link or a notice: that page is put behind him, so Back never leads to nothing. */
export function watchSteps(day: string, w: Window = window): () => void {
  let behind = false, number = numberOf(w);
  last = 0;
  const mark = () => {
    left(w);
    const { hash } = w.location, known = read(w), was = number;
    number = numberOf(w);
    if (known) { last = known.deep; behind = true; return; }
    // Not somewhere yet: the shell chooses the first page.
    if (!hash) return;
    if (!hashIsHers(hash)) put(w, 0);
    else if (last > 0) put(w, number !== null && number === was ? last : last + 1);
    else if (behind) put(w, 1);
    else { put(w, 0, day); w.history.pushState({ [KEY]: 1 }, '', hash); number = numberOf(w); }
    last = read(w)!.deep;
    behind = true;
  };
  const pop = () => { left(w); last = read(w)?.deep ?? last; arrive(w); };
  mark();
  w.addEventListener('popstate', pop);
  w.addEventListener('hashchange', mark, true);
  return () => { left(w); w.removeEventListener('popstate', pop); w.removeEventListener('hashchange', mark, true); };
}
