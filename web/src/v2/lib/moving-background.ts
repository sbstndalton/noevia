// "Moving background" in Settings > Appearance: off until somebody switches it on, and for this browser only. Off, nothing of it is loaded.
import { useSyncExternalStore } from 'react';
import { isNext } from '../front';
import { readPref, writePref } from './persist';

const KEY = 'movingBackground', told = new Set<() => void>();
/** Where nobody has chosen: off, and on in the next front end. */
const read = (): boolean => { const chosen = readPref<unknown>(KEY, null); return typeof chosen === 'boolean' ? chosen : isNext(); };
export function setMovingBackground(on: boolean): void { writePref(KEY, on); for (const tell of told) tell(); }
const subscribe = (tell: () => void) => {
  told.add(tell); window.addEventListener('storage', tell); // another tab of this browser
  return () => { told.delete(tell); window.removeEventListener('storage', tell); };
};
export const useMovingBackground = (): boolean => useSyncExternalStore(subscribe, read, () => false);
