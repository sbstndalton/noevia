// For the browser checks only (qa/alive-dist.cjs adds it to a copy of the built app): the living background in its one place, last in <main>, on an app that doesn't have it yet.
// What the pages will tell it once they do is read off the page here: which page it is, how many messages there are, whether something waits, how she is.
import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { createRoot } from 'react-dom/client';
import { DustLayer, type Movement } from '../src/v2/dust/DustLayer';
import { tellDust, type DustRoom } from '../src/v2/dust/dust-facts';
import { SkyBand } from '../src/v2/dust/SkyBand';
import { MOODS } from '../src/v2/dust/shapes/novie';

const main = () => document.querySelector('main');
const roomNow = (): DustRoom | null => {
  const at = window.location.hash;
  if (document.querySelector('.settings-page, [data-settings-page]') || /^#\/settings/.test(at)) return null;
  return /^#\/diary/.test(at) ? 'diary' : /^#\/agents$/.test(at) ? 'novie' : /^#\/?$|^#\/chat/.test(at) ? 'chat' : null;
};
/** Where a page will put its sky: between its bar and its words, outside of what scrolls. */
function places(room: DustRoom | null) {
  const page = main(), was = page?.querySelector('[data-qa-sky]');
  if (!page || !room) { was?.remove(); return null; }
  const nt = page.querySelector('.nt'), top = page.querySelector('.top');
  const before = room === 'novie' ? nt?.querySelector('.nt-sky') : top ? top.nextElementSibling : null, parent = before?.parentElement;
  if (!before || !parent) return null;
  if (was?.nextElementSibling === before) return was;
  was?.remove();
  const own = document.createElement('div'); own.setAttribute('data-qa-sky', room); parent.insertBefore(own, before);
  return own;
}
const asksNow = () => !!main()?.querySelector('[data-novie-ask], [data-approval="open"]');
function tell() {
  const page = main(), waiting = asksNow() ? 1 : 0;
  tellDust('chat', { messages: page?.querySelectorAll('.thread .msg-u, .thread .msg-a').length ?? 0, waiting, error: 0 });
  const tab = page?.querySelector('[data-novie-tab]')?.getAttribute('data-novie-tab'), bar = page?.parentElement?.querySelector('.nt-bar')?.textContent ?? '';
  const mood = tab !== 'open' ? 'unknown' : /Asleep|Schl\u00e4ft/.test(bar) ? 'asleep' : page?.querySelector('[data-novie-live]') ? 'answering' : 'awake';
  tellDust('novie', { mood: MOODS.indexOf(mood), waiting });
}
function Alive() {
  const [at, setAt] = useState<{ main: Element | null; sky: Element | null; asks: boolean; room: DustRoom | null; motion: Movement | 'off' }>({ main: null, sky: null, asks: false, room: null, motion: 'soft' });
  useEffect(() => {
    let frame = 0;
    const look = () => {
      frame = 0;
      const room = roomNow(), motion = (window as { qaMotion?: Movement | 'off' }).qaMotion ?? 'soft', next = { main: main(), sky: motion === 'off' ? null : places(room), asks: asksNow(), room, motion };
      setAt((was) => ((Object.keys(next) as (keyof typeof next)[]).every((k) => was[k] === next[k]) ? was : next)); tell();
    };
    const soon = () => { if (!frame) frame = window.setTimeout(look, 0); };
    const seen = new MutationObserver((all) => { if (all.some((m) => !(m.target as Element).classList?.contains('dust'))) soon(); });
    seen.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ['data-novie-tab', 'data-asks'] });
    window.addEventListener('hashchange', soon); window.addEventListener('qa-motion', soon); soon();
    return () => { seen.disconnect(); window.removeEventListener('hashchange', soon); };
  }, []);
  return at.main && <>{at.sky && createPortal(<SkyBand asks={at.asks} />, at.sky)}{createPortal(<DustLayer room={at.room} movement={at.motion === 'off' ? 'calm' : at.motion} off={at.motion === 'off'} />, at.main)}</>;
}
const root = document.createElement('div');
document.body.append(root);
createRoot(root).render(<Alive />);
