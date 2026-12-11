import { useEffect, useRef } from 'react';
import { go, type Surface } from './routes';

// web#365: Settings is a dialog over the page, not an address, so the browser's Back (and the phone's back gesture) went past the chat under it.
// While it is open the history holds one extra entry at the same address, marked in its state: Back leaves that entry, which closes Settings.

const MARK = 'noeviaSettings';
const onSettingsEntry = (): boolean => (window.history.state as Record<string, unknown> | null)?.[MARK] === true;

export function useSettingsHistory(open: boolean, close: () => void): void {
  const closeRef = useRef(close);
  closeRef.current = close;
  const pushed = useRef(false);
  // A reload with Settings open comes back with it closed on the extra entry: leave it, or the next Back would seem to do nothing.
  useEffect(() => { if (onSettingsEntry()) window.history.back(); }, []);
  useEffect(() => {
    if (!open) {
      // Closed from the page (Close, Escape, a click outside): take the extra entry out again.
      if (pushed.current && onSettingsEntry()) window.history.back();
      pushed.current = false;
      return undefined;
    }
    pushed.current = true;
    if (!onSettingsEntry()) window.history.pushState({ ...(window.history.state as object | null), [MARK]: true }, '');
    const onPop = () => { if (!onSettingsEntry()) closeRef.current(); };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, [open]);
}

/** For a link in Settings that leaves it for another place: that place takes the extra entry, so one Back returns from it. Call after closing Settings. */
export function goFromSettings(surface: Surface, sub: string): void {
  if (onSettingsEntry()) window.location.replace(`#/${surface}/${sub}`);
  else go(surface, sub);
}
