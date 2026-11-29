// Which interface a person lands on: the classic one at `/` or UI v2 at `/ui-v2.html`.
// Client-only and shared by both entry points (no React, no server cookie): the choice lives in
// localStorage under `noevia.ui`, which both pages read because they are the same origin.
//
// ESCAPE HATCH: `?ui=classic` or `?ui=v2` on either address wins over the stored choice, is stored
// as the new choice, and is removed from the address. `/?ui=classic` therefore always shows the
// classic interface, whatever was stored (and whatever a broken v2 does).
//
// Loop safety: classic only leaves for v2 when v2 is wanted, and v2 only leaves for classic when
// classic is wanted. An unreadable store (Safari private mode) reads as "no choice", which stays
// where the person already is. The redirect URL never carries `ui=`, so the target cannot bounce.

export type UiChoice = 'v2' | 'classic';
export type EntryDecision = 'stay' | 'go-v2' | 'go-classic';

export const UI_CHOICE_KEY = 'noevia.ui';
export const V2_PATH = '/ui-v2.html';
export const CLASSIC_PATH = '/';

/** Entry links that only the classic app reads (sign-up, password reset, native sign-in). */
const CLASSIC_ONLY_PARAMS = ['invite', 'recovery', 'device', 'code'] as const;

export function readUiChoice(): UiChoice | null {
  try {
    const v = window.localStorage.getItem(UI_CHOICE_KEY);
    return v === 'v2' || v === 'classic' ? v : null;
  } catch { return null; }
}

export function setUiChoice(choice: UiChoice): void {
  try { window.localStorage.setItem(UI_CHOICE_KEY, choice); } catch { /* private mode: the toggle still navigates */ }
}

/** The `?ui=` override on an address, or null. */
export function parseUiOverride(search: string): UiChoice | null {
  const v = new URLSearchParams(search).get('ui');
  return v === 'v2' || v === 'classic' ? v : null;
}

/** The query string without `ui=` (empty, or starting with "?"), other params untouched. */
export function stripUiParam(search: string): string {
  const p = new URLSearchParams(search);
  if (!p.has('ui')) return search;
  p.delete('ui');
  const rest = p.toString();
  return rest ? `?${rest}` : '';
}

const onV2Page = (path: string) => path === V2_PATH || path.endsWith('/ui-v2.html');
const onDevicePage = (path: string) => /^\/device\/?$/.test(path);

export function decideEntry({ path, search, stored }: { path: string; search: string; stored: UiChoice | null }): EntryDecision {
  const wanted = parseUiOverride(search) ?? stored;
  if (onV2Page(path)) return wanted === 'classic' ? 'go-classic' : 'stay';
  if (wanted !== 'v2' || onDevicePage(path)) return 'stay';
  // v2 does not read these links, so they must be finished in classic (it drops them from the address after).
  const params = new URLSearchParams(search);
  return CLASSIC_ONLY_PARAMS.some((k) => params.has(k)) ? 'stay' : 'go-v2';
}

/** Where a redirect goes: the other interface, other params and hash kept, `ui=` dropped. */
export function entryUrl(decision: Exclude<EntryDecision, 'stay'>, search: string, hash: string): string {
  return (decision === 'go-v2' ? V2_PATH : CLASSIC_PATH) + stripUiParam(search) + hash;
}

/**
 * Call first thing in each entry point. Applies a `?ui=` override (stores it, strips it from the
 * address) and redirects when the other interface is wanted. Returns true while redirecting, so
 * the caller can skip mounting.
 */
export function enterUi(): boolean {
  const { pathname, search, hash } = window.location;
  const override = parseUiOverride(search);
  if (override) setUiChoice(override);
  const decision = decideEntry({ path: pathname, search, stored: readUiChoice() });
  if (decision !== 'stay') { window.location.replace(entryUrl(decision, search, hash)); return true; }
  if (override) { try { window.history.replaceState(window.history.state, '', pathname + stripUiParam(search) + hash); } catch { /* keep the address */ } }
  return false;
}

/** The toggles: remember the choice, then open that interface. `?ui=` makes the switch hold even if storage fails. */
export function switchUi(to: UiChoice): void {
  setUiChoice(to);
  window.location.assign(to === 'v2' ? `${V2_PATH}?ui=v2` : '/?ui=classic');
}
