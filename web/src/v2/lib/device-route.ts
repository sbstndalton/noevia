// The two pure address rules of the /device page that the first paint needs. No words, so no translation area is imported here;
// the page's own words (lib/device-model.ts, which re-exports these) load with the page.

/** The page is for the address /device (and /device/). */
export const isDevicePath = (pathname: string) => /^\/device\/?$/.test(pathname);

/** The code a link carries (`?code=`), read once; the page only ever looks it up, it never approves from the link. */
export const codeFromSearch = (search: string) => new URLSearchParams(search).get('code') ?? '';

/** Review A5: the code is held in memory and taken off the address at once, so the history entry, a bookmark and a screenshot of the
 *  address bar do not keep it. A reload of /device therefore asks for the code again, which is the safe way round. */
export function takeDeviceCodeOffAddress(win: Pick<Window, 'history' | 'location'>, code: string): string {
  if (code) { try { win.history.replaceState(win.history.state, '', win.location.pathname); } catch { /* an address that cannot be rewritten keeps its code; nothing else is lost */ } }
  return code;
}
