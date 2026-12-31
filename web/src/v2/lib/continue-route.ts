import { dropContinue, holdContinue } from '../../shared/continue-hold';

// The address rules of the #/continue page that the first paint needs. No words here, so no translation area comes with it.
// The page passes a signed-in person on to another address of this Noevia. Signed out it says nothing about that: it is a sign-in like any other.

const PAGE = /^#\/?continue\/?(?:\?(.*))?$/;
/** The value the address carries: the base64url of a SHA-256, always 43 characters. */
const VALUE = /^[A-Za-z0-9_-]{43}$/;

export const isContinue = (hash: string) => PAGE.test(hash);

/** The address's `n`, or '' when there is none, more than one, or one of the wrong shape. */
export function continueValue(hash: string): string {
  const all = new URLSearchParams(PAGE.exec(hash)?.[1] ?? '').getAll('n');
  return all.length === 1 && VALUE.test(all[0]) ? all[0] : '';
}

/** Runs before anything renders or asks the server: whatever stands behind #/continue goes off the address and out of the history entry, and a good value is
 *  held in memory. An address that cannot be rewritten keeps nothing usable: the value is thrown away. Says whether this is that page. */
export function openContinue(win: Pick<Window, 'history' | 'location'>, now = Date.now()): boolean {
  const { hash, pathname, search } = win.location;
  if (!isContinue(hash)) return false;
  const value = continueValue(hash);
  dropContinue();
  try { win.history.replaceState(null, '', `${pathname}${search}#/continue`); } catch { /* checked below */ }
  if (win.location.hash === '#/continue') holdContinue(value, now);
  return true;
}

/** #/continue is not a screen of the app: going to it in an open tab, or from it to another place, loads the page anew. What such an address carried is
 *  taken off first and not used: only a page opened with it goes on. */
export function watchContinue(win: Window, isPage: boolean, reload: () => void = () => win.location.reload()): () => void {
  const changed = () => {
    const next = isContinue(win.location.hash);
    if (!isPage && !next) return;
    if (next) openContinue(win);
    dropContinue();
    reload();
  };
  win.addEventListener('hashchange', changed);
  return () => win.removeEventListener('hashchange', changed);
}
