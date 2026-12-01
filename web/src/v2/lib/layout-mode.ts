import { useSyncExternalStore } from 'react';
import { safeLocal } from '../../shared/safe-storage';
import { LEGACY_LAYOUT_KEY } from '../../shared/legacy-wire-names';

// A5 Phone / desktop layout. The work is classic's own public/layout-mode.js, loaded by ui-v2.html before the page paints: it rewrites the
// viewport meta (the one input every responsive rule reads), so a phone or tablet can be widened to the desktop layout, and it saves the choice
// in this browser under LAYOUT_KEY, so both agree. A choice saved under the key used before the rename (LEGACY_LAYOUT_KEY) is moved
// over on first read, by that script or, without it, by readLayoutMode here. A computer ignores the viewport meta, so there
// "Phone" is a preview: the shell uses its phone chrome (use-mobile.ts) while the window stays as wide as it is. If the script is not present
// (a dev server without it, a blocked script) the choice is still saved and read back, and only the device-widening is missing.

export type LayoutMode = 'auto' | 'mobile' | 'desktop';
export const LAYOUT_KEY = 'noevia-layout-mode';
export const LAYOUT_EVENT = 'noevia-layout-change';
export const LAYOUT_MODES: readonly LayoutMode[] = ['auto', 'mobile', 'desktop'];
type Device = 'mobile' | 'desktop';
type LayoutApi = { get(): LayoutMode; device(): Device; set(mode: LayoutMode): string };
const api = (): LayoutApi | undefined => (typeof window === 'undefined' ? undefined : (window as unknown as { noeviaLayout?: LayoutApi }).noeviaLayout);

export const isLayoutMode = (v: unknown): v is LayoutMode => typeof v === 'string' && (LAYOUT_MODES as readonly string[]).includes(v);

export function readLayoutMode(): LayoutMode {
  const a = api();
  if (a) return a.get();
  return migrateLayoutKey();
}

/** The saved choice: the Noevia key first, then the one used before the rename, which is moved under the new key and removed.
 *  The old key is removed only once the new key holds a choice: if the browser refuses the write (storage full or blocked), the old key stays
 *  and keeps answering, so the choice is not lost on the next load. */
export function migrateLayoutKey(): LayoutMode {
  const saved = safeLocal.get(LAYOUT_KEY);
  const old = safeLocal.get(LEGACY_LAYOUT_KEY);
  if (old !== null) {
    const kept = isLayoutMode(saved) || !isLayoutMode(old) || safeLocal.set(LAYOUT_KEY, old);
    if (kept) safeLocal.remove(LEGACY_LAYOUT_KEY);
  }
  if (isLayoutMode(saved)) return saved;
  return isLayoutMode(old) ? old : 'auto';
}

/** What this device is, as layout-mode.js detected it; a computer when the script is not there. */
export const currentDevice = (): Device => api()?.device() ?? 'desktop';

export function setLayoutMode(mode: LayoutMode): void {
  const next = isLayoutMode(mode) ? mode : 'auto';
  const a = api();
  if (a) { a.set(next); return; }
  safeLocal.set(LAYOUT_KEY, next); // refused: the choice lasts for this tab only
  window.dispatchEvent(new CustomEvent(LAYOUT_EVENT, { detail: { mode: next } }));
}

/** On a computer, "Phone layout" previews the phone shell. (On a phone the viewport itself changes, so nothing extra is needed.) */
export const phonePreview = (mode: LayoutMode, device: Device) => mode === 'mobile' && device === 'desktop';

const subscribe = (onChange: () => void) => { window.addEventListener(LAYOUT_EVENT, onChange); return () => window.removeEventListener(LAYOUT_EVENT, onChange); };
const snapshot = () => `${readLayoutMode()}|${currentDevice()}`;

export function useLayoutMode(): { mode: LayoutMode; device: Device; set: (m: LayoutMode) => void } {
  const [mode, device] = useSyncExternalStore(subscribe, snapshot, () => 'auto|desktop').split('|') as [LayoutMode, Device];
  return { mode, device, set: setLayoutMode };
}

/** True while a computer is showing the phone layout. A hook so the shell redraws the moment the choice changes. */
export function usePhonePreview(): boolean {
  const { mode, device } = useLayoutMode();
  return phonePreview(mode, device);
}

/** The three choices, in the order Settings lists them (their words live in the language catalogue, `settings.screen.*`). */
export const LAYOUT_OPTIONS: readonly (readonly [LayoutMode])[] = [['auto'], ['mobile'], ['desktop']];
