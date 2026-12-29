// For the browser checks only (qa/alive-dist.cjs adds it to a copy of the built app): the living background in its one place, last in <main>, on an app that doesn't have it yet.
// What the pages will tell it once they do is read off the page here: which page it is, how many messages there are, whether something waits, how she is.
import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { createRoot } from 'react-dom/client';
import { DustLayer, type Movement } from '../src/v2/dust/DustLayer';
import { tellDust, type DustRoom } from '../src/v2/dust/dust-facts';
import { MOODS } from '../src/v2/dust/shapes/novie';

const main = () => document.querySelector('main');
const roomNow = (): DustRoom | null => {
  const at = window.location.hash;
  if (document.querySelector('.settings-page, [data-settings-page]') || /^#\/settings/.test(at)) return null;
  return /^#\/diary/.test(at) ? ((window as { qaMoon?: string }).qaMoon === 'low' ? 'low' : 'diary') : /^#\/agents$/.test(at) ? 'novie' : /^#\/?$|^#\/chat/.test(at) ? 'chat' : null;
};
let chat = '', said = 0, last = 0, opened = 0;
function tell() {
  const page = main(), waiting = page?.querySelector('[data-novie-ask], [data-approval="open"]') ? 1 : 0;
  const now = Date.now(), here = window.location.hash, n = page?.querySelectorAll('.thread .msg-u, .thread .msg-a, .thread [data-role]').length ?? 0;
  if (here !== chat) { chat = here; opened = now; last = 0; said = n; } else if (n !== said) { said = n; last = now; }
  tellDust('chat', { messages: n, waiting, last, opened, writing: page?.querySelector('.stop') ? 1 : 0, error: 0 });
  const tab = page?.querySelector('[data-novie-tab]')?.getAttribute('data-novie-tab'), bar = page?.parentElement?.querySelector('.nt-bar')?.textContent ?? '';
  const mood = tab !== 'open' ? 'unknown' : /Asleep|Schl\u00e4ft/.test(bar) ? 'asleep' : page?.querySelector('[data-novie-live]') ? 'answering' : 'awake';
  tellDust('novie', { mood: MOODS.indexOf(mood), waiting });
  // The Diary keeps an empty place beside its title for tonight's moon.
  const head = page?.querySelector('.diary-head-t');
  if (head && (window as { qaMoon?: string }).qaMoon !== 'low' && !head.querySelector('.diary-sky')) { const place = document.createElement('span'); place.className = 'diary-sky'; place.setAttribute('aria-hidden', 'true'); head.prepend(place); }
}
function Alive() {
  const [at, setAt] = useState<{ main: Element | null; room: DustRoom | null; motion: Movement | 'off' }>({ main: null, room: null, motion: 'soft' });
  useEffect(() => {
    let frame = 0;
    const look = () => { frame = 0; const next = { main: main(), room: roomNow(), motion: ((window as { qaMotion?: Movement | 'off' }).qaMotion ?? 'soft') }; setAt((was) => (was.main === next.main && was.room === next.room && was.motion === next.motion ? was : next)); tell(); };
    const soon = () => { if (!frame) frame = window.setTimeout(look, 0); };
    const seen = new MutationObserver((all) => { if (all.some((m) => !(m.target as Element).classList?.contains('dust'))) soon(); });
    seen.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ['data-novie-tab', 'data-asks'] });
    window.addEventListener('hashchange', soon); window.addEventListener('qa-motion', soon); soon();
    return () => { seen.disconnect(); window.removeEventListener('hashchange', soon); };
  }, []);
  return at.main && createPortal(<DustLayer room={at.room} movement={at.motion === 'off' ? 'calm' : at.motion} off={at.motion === 'off'} />, at.main);
}
const root = document.createElement('div');
document.body.append(root);
createRoot(root).render(<Alive />);
