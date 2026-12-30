// "Moving background" in Settings > Appearance: off on today's face, on by default on the next face; a stored value always wins.
import { useSyncExternalStore } from 'react';
import { isNext } from '../front';
import { readPref, writePref } from './persist';

const KEY = 'movingBackground', told = new Set<() => void>();
const read = (): boolean => readPref<unknown>(KEY, isNext()) === true;
export function setMovingBackground(on: boolean): void { writePref(KEY, on); for (const tell of told) tell(); }
const subscribe = (tell: () => void) => {
  told.add(tell); window.addEventListener('storage', tell); // another tab of this browser
  return () => { told.delete(tell); window.removeEventListener('storage', tell); };
};
export const useMovingBackground = (): boolean => useSyncExternalStore(subscribe, read, isNext);
