// "Moving background" in Settings > Appearance: off on today's face, on by default on the next one; a stored value always wins. Each face keeps its own and never reads the other.
import { useSyncExternalStore } from 'react';
import { isNext } from '../front';
import { dropPref, readPref, writePref } from './persist';

const KEY = 'movingBackground', NEXT_KEY = 'movingBackgroundNext', told = new Set<() => void>();
const read = (): boolean => (isNext() ? readPref<unknown>(NEXT_KEY, true) : readPref<unknown>(KEY, false)) === true;
export function setMovingBackground(on: boolean): void { writePref(isNext() ? NEXT_KEY : KEY, on); for (const tell of told) tell(); }
export function resetMovingBackground(): void { dropPref(isNext() ? NEXT_KEY : KEY); for (const tell of told) tell(); }
const subscribe = (tell: () => void) => {
  told.add(tell); window.addEventListener('storage', tell); // another tab of this browser
  return () => { told.delete(tell); window.removeEventListener('storage', tell); };
};
export const useMovingBackground = (): boolean => useSyncExternalStore(subscribe, read, isNext);
