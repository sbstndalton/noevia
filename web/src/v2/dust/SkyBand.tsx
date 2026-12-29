// The band of sky above a page's words, on every page that has a picture (rooms.ts). It is only the room for it: the one canvas of the app lies over it (DustLayer.tsx). A page puts
// it between its bar and its words, outside of what scrolls.
import { useEffect, useState } from 'react';
import { useKeyboardOpen } from '../lib/use-keyboard-open';
import './dust.css';

/** So long nothing may have asked and no keyboard been open before it takes its room again: one question answered and the next already there, or a button pressed that closes the
 *  keyboard, and it would push what he is about to press down under his finger. */
const QUIET_MS = 2000;

/** `asks`: something on this page waits for his answer. It gives its height to the words then, also with the keyboard open, on a low screen and with large letters (dust.css). A page
 *  must say so in the same moment in which the question itself comes, so that it stands there from its first picture on and nothing moves under his finger. */
export function SkyBand({ asks }: { asks: boolean }) {
  const busy = useKeyboardOpen() || asks, [quiet, setQuiet] = useState(!busy);
  useEffect(() => {
    if (busy) { setQuiet(false); return undefined; }
    const timer = window.setTimeout(() => setQuiet(true), QUIET_MS);
    return () => window.clearTimeout(timer);
  }, [busy]);
  return <div className="sky-band" data-sky="" data-gone={busy || !quiet ? '' : undefined} aria-hidden="true" />;
}
