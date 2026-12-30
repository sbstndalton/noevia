// Whether Novie asks him something, while the object of her talk (novie-tab.ts) can't say it: her page was not opened in this window yet, or she was locked or out of reach there. Nobody else would
// ask her door then. Only that she asks, and until when, is kept; the question itself is dropped here. Her page's code is not fetched for it. Once she is open there, that object asks, and this is still.
import { useEffect } from 'react';
import { apiFetch } from '../../shared/api';
import { herIsHeld, tellAsks } from './novie-mood';

/** While she is unlocked here, and while she is locked or nobody answers. A question waits five minutes at most. */
export const ASKS_MS = { open: 20_000, shut: 120_000, most: 5 * 60_000 };

/** Until when her question can be answered, by this device's clock. Zero: none, or she is locked, and then nothing is said. */
export function asksUntil(status: unknown, serverDate: string | null, now: number): number {
  const { unlocked, approval } = (status ?? {}) as { unlocked?: unknown; approval?: { expires?: unknown } | null };
  if (unlocked !== true || !approval) return 0;
  const at = Date.parse(serverDate ?? ''), skew = Math.abs(at - now) > 2000 ? at - now : 0; // no date: not more than 2000, so none
  const left = Date.parse(String(approval.expires)) - (now + skew);
  return left > 0 ? now + Math.min(left, ASKS_MS.most) : 0;
}

/** Mounted once, by the shell. `on`: Noevia is Novie's for this account. */
export function useNovieAsks(on: boolean, userId: string): void {
  useEffect(() => {
    if (!on) return undefined;
    let live = true, timer = 0, out = false;
    const ask = async () => {
      window.clearTimeout(timer);
      let next = ASKS_MS.shut;
      if (!out && !herIsHeld() && document.visibilityState === 'visible') {
        out = true;
        try {
          const res = await apiFetch('/api/novie-tab/status', { cache: 'no-store' });
          const status: unknown = res.ok ? await res.json() : null;
          // What gave no answer takes nothing back: a question that was there ends with its own time.
          if (live && status) {
            tellAsks(asksUntil(status, res.headers.get('date'), Date.now()));
            if ((status as { unlocked?: unknown }).unlocked === true) next = ASKS_MS.open;
          }
        } catch { /* asked again */ } finally { out = false; }
      } else if (herIsHeld()) next = ASKS_MS.open;
      if (live) { window.clearTimeout(timer); timer = window.setTimeout(() => void ask(), next); }
    };
    const back = () => { if (document.visibilityState === 'visible') void ask(); };
    void ask();
    document.addEventListener('visibilitychange', back);
    return () => { live = false; window.clearTimeout(timer); document.removeEventListener('visibilitychange', back); tellAsks(0); };
  }, [on, userId]);
}
