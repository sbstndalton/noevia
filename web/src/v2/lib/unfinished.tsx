import { createContext, useCallback, useContext, useSyncExternalStore, type ReactNode } from 'react';
import { readPref, writePref } from './persist';
import { SHOW_UNFINISHED_KEY, SHOW_UNFINISHED_PREF, effectiveShowUnfinished } from './unfinished-model';
import { useSession } from '../data/session';

// One small store so the Settings toggle and every screen that reads the switch stay in step
// (usePref keeps its own copy per component, which would leave the screens behind).
const listeners = new Set<() => void>();
const readStored = () => readPref<boolean>(SHOW_UNFINISHED_PREF, false) === true;

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  const onStorage = (e: StorageEvent) => { if (e.key === SHOW_UNFINISHED_KEY || e.key === null) onChange(); };
  window.addEventListener('storage', onStorage);
  return () => { listeners.delete(onChange); window.removeEventListener('storage', onStorage); };
}

function setStored(value: boolean) {
  writePref(SHOW_UNFINISHED_PREF, value);
  listeners.forEach((l) => l());
}

/** What the switch is set to on this device (for the Settings toggle itself). */
export function useUnfinishedSetting(): [boolean, (value: boolean) => void] {
  const stored = useSyncExternalStore(subscribe, readStored, () => false);
  return [stored, useCallback((v: boolean) => setStored(v), [])];
}

const UnfinishedContext = createContext(false);

/** The one hook every screen uses. Default OFF; ON only for an administrator who switched it on. */
export function useShowUnfinished(): boolean {
  return useContext(UnfinishedContext);
}

export function UnfinishedProvider({ children }: { children: ReactNode }) {
  const isAdmin = useSession().user.role === 'admin';
  const [stored] = useUnfinishedSetting();
  return <UnfinishedContext.Provider value={effectiveShowUnfinished(stored, isAdmin)}>{children}</UnfinishedContext.Provider>;
}

/** For tests and previews: pin the switch without a session. */
export const UnfinishedOverride = UnfinishedContext.Provider;
