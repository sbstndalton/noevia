import { useEffect, useSyncExternalStore } from 'react';
import { fetchDevices } from './engine-devices';
import type { DevicesReading } from './engine-devices-parse';
import { statusOf } from './poll';

// One shared reading of GET /api/engine/devices for the screens that only DRAW it (the side panel). Every subscriber shares one request loop: it starts with the
// first and stops with the last; a hidden tab asks nothing; a 404 (the server's switch is off) or a 401/403 ends it for the life of the page. Engine Live reads
// the same route itself, for its own cards, so the page that has both asks twice at most (the panel there is given Engine Live's reading instead).

export interface DevicesStream { available: boolean | null; reading: DevicesReading | null; live: boolean }
const INTERVAL = 2000;
/** A reading whose time has not moved for this long is no longer current. */
const FRESH_MS = 3 * INTERVAL + 2000;

let snapshot: DevicesStream = { available: null, reading: null, live: false };
let subs = 0;
let timer: number | undefined;
let staleTimer: number | undefined;
let stop = false;
let movedAt = 0;
let stamp: string | null | undefined;
let failures = 0;
const listeners = new Set<() => void>();
const publish = (next: DevicesStream) => { snapshot = next; listeners.forEach((l) => l()); };

async function look() {
  window.clearTimeout(timer);
  if (stop || subs === 0) return;
  if (document.visibilityState === 'hidden') { timer = window.setTimeout(look, INTERVAL); return; }
  try {
    const a = await fetchDevices();
    if (subs === 0) return;
    failures = 0;
    if (!a.available) { stop = true; publish({ available: false, reading: null, live: false }); return; }
    const s = a.reading ? a.reading.measuredAt ?? JSON.stringify(a.reading) : null;
    if (s !== stamp) { stamp = s; movedAt = Date.now(); }
    publish({ available: true, reading: a.reading, live: a.reading != null });
    window.clearTimeout(staleTimer);
    staleTimer = window.setTimeout(() => { if (snapshot.live && Date.now() - movedAt >= FRESH_MS) publish({ ...snapshot, live: false }); }, FRESH_MS + 100);
  } catch (e) {
    const code = statusOf(e);
    if (code === 401 || code === 403) { stop = true; publish({ available: false, reading: null, live: false }); return; }
    failures++;
    if (snapshot.live) publish({ ...snapshot, live: false });
  }
  if (!stop && subs > 0) timer = window.setTimeout(look, Math.min(30_000, INTERVAL * (1 + failures)));
}

function subscribe(l: () => void) {
  listeners.add(l);
  if (++subs === 1) void look();
  return () => {
    listeners.delete(l);
    if (--subs === 0) { window.clearTimeout(timer); window.clearTimeout(staleTimer); }
  };
}

const subscribeNothing = () => () => {};

/** The shared devices reading. `enabled` false subscribes to nothing (no request). The subscribe function must be the same one on every render: a new one each
 *  render would unsubscribe and subscribe again, and every subscribe of the first reader starts a request. */
export function useDevicesStream(enabled: boolean): DevicesStream {
  const snap = useSyncExternalStore(
    enabled ? subscribe : subscribeNothing,
    () => snapshot,
    () => snapshot,
  );
  useEffect(() => {
    if (!enabled) return;
    const onVisible = () => { if (document.visibilityState === 'visible' && !stop) void look(); };
    document.addEventListener('visibilitychange', onVisible);
    return () => document.removeEventListener('visibilitychange', onVisible);
  }, [enabled]);
  return enabled ? snap : { available: null, reading: null, live: false };
}

/** For tests: forget everything this module remembers. */
export function resetDevicesStream() {
  window.clearTimeout(timer); window.clearTimeout(staleTimer);
  subs = 0; stop = false; movedAt = 0; stamp = undefined; failures = 0;
  snapshot = { available: null, reading: null, live: false };
}
