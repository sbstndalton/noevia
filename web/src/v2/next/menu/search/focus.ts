// One-shot focus handoff when Cmd/Ctrl+K or PALETTE_EVENT opens the next Search page (even while lazy-loaded or still fetching).
let wanted = false;

/** Marks that the next Search page should focus its input as soon as it can. */
export function requestSearchFocus(): void {
  wanted = true;
}

/** True while a focus handoff to the next Search page is waiting. */
export function hasSearchFocusRequest(): boolean {
  return wanted;
}

/** Reads and clears the pending focus handoff. */
export function consumeSearchFocus(): boolean {
  if (!wanted) return false;
  wanted = false;
  return true;
}
