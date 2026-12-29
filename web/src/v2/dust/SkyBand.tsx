// The band of sky above a page's words, on every page that has a picture (rooms.ts). It is only the room for it: the one canvas of the app lies over it (DustLayer.tsx). A page puts
// it between its bar and its words, outside of what scrolls.
import { useKeyboardOpen } from '../lib/use-keyboard-open';
import './dust.css';

/** `asks`: something on this page waits for his answer. It gives its height to the words then, also with the keyboard open, on a low screen and with large letters (dust.css). A page
 *  must say so in the same moment in which the question itself comes, so that it stands there from its first picture on and nothing moves under his finger. */
export function SkyBand({ asks }: { asks: boolean }) {
  const typing = useKeyboardOpen();
  return <div className="sky-band" data-sky="" data-gone={asks || typing ? '' : undefined} aria-hidden="true" />;
}
