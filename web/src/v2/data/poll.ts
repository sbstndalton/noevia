import { useEffect, useRef, useState } from 'react';
import { plainError } from '../lib/errors';
import { t } from '../i18n';
import '../i18n/engine';

/** The HTTP status a failed read carries, when it says one: `status` (EngineAccessError, MachineError) or the "…: 403" / "HTTP 403" the
 *  shared readers put in their message. Undefined when the failure was not an answer from the server (a dropped connection). */
export function statusOf(e: unknown): number | undefined {
  const own = (e as { status?: unknown } | null)?.status;
  if (typeof own === 'number') return own;
  const m = e instanceof Error ? /(?:HTTP |: )(\d{3})$/.exec(e.message.trim()) : null;
  return m ? Number(m[1]) : undefined;
}

export interface PollOptions<T = unknown> {
  /** Keep trying after failures, slowing down to at most every 30 s, instead of giving up after five (a dashboard must recover by itself). */
  keepRetrying?: boolean;
  /** False reads nothing at all (the screen has no business asking, for example a member's page for an administrator's route): no data, no error. */
  enabled?: boolean;
  /** Optional per-response delay in ms (e.g. slower polling while only paused jobs remain). */
  pollInterval?: (v: T) => number;
}

/** Longest wait between two tries after a failure (a poll slower than this keeps its own pace: a failed read is never retried sooner than the next
 *  scheduled one, so a 60 s poll is not asked again after 30 s). */
export const RETRY_CAP_MS = 30_000;
/** Wait before try number `failures` (1 = the first retry) after a failed read, when the screen keeps retrying: 4 s, 8 s, 12 s … up to the cap, and
 *  never sooner than the poll's own interval. A one-shot read (no regular polling) retries the same way, five times at most. */
export function retryDelay(pollMs: number, failures: number, keepRetrying: boolean): number {
  const backoff = Math.min(RETRY_CAP_MS, 4000 * Math.max(1, failures));
  return keepRetrying ? Math.max(pollMs, backoff) : backoff;
}
/** Retries a one-shot read gives up after. */
export const ONE_SHOT_RETRIES = 5;

/** Loads once, then again every `pollMs` while `keepPolling` says so (the screen is only mounted while it is open).
 *  A hidden tab asks nothing: the next look is scheduled and the tab coming back reads straight away. A 401 or 403 stops the polling
 *  (it will not change by asking again); other failures keep the last good data, say so in `error` and try again, slowing down (see `retryDelay`).
 *  `load` and `keepPolling` are read through a ref on every look, so an inline function never goes stale and never restarts the poll; only a new
 *  `pollMs`, `enabled` or `reload()` does. Closing the screen clears the timer and the listener, and an answer that arrives after that is ignored. */
export function usePolled<T>(load: () => Promise<T>, pollMs: number, keepPolling: (v: T) => boolean = () => true, options: PollOptions<T> = {}): { data: T | null; error: string; status: number | undefined; reload: () => void } {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState('');
  const [status, setStatus] = useState<number | undefined>(undefined);
  const [tick, setTick] = useState(0);
  const keepRetrying = options.keepRetrying === true;
  const enabled = options.enabled !== false;
  const latest = useRef({ load, keepPolling, pollInterval: options.pollInterval });
  latest.current = { load, keepPolling, pollInterval: options.pollInterval };
  useEffect(() => {
    if (!enabled) return undefined;
    let live = true;
    let timer = 0;
    let waiting = false; // a next read is scheduled: only then does coming back to the tab read early
    let failures = 0;
    let lastOkAt = 0;
    const later = (ms: number) => { window.clearTimeout(timer); waiting = true; timer = window.setTimeout(run, ms); };
    const run = (): void => {
      waiting = false;
      // A hidden tab asks nothing: the next look is scheduled, and the tab coming back reads straight away (onShow).
      if (document.visibilityState === 'hidden' && started) { later(pollMs); return; }
      started = true;
      latest.current.load().then((v) => {
        if (!live) return;
        failures = 0;
        lastOkAt = Date.now();
        setData(v); setError(''); setStatus(undefined);
        if (latest.current.keepPolling(v)) later(latest.current.pollInterval ? latest.current.pollInterval(v) : pollMs);
      }).catch((e: unknown) => {
        if (!live) return;
        const code = statusOf(e);
        setError(plainError(e, t('engine.pollFailed')));
        setStatus(code);
        // A dropped connection or restart must not freeze the list: keep the last good data and try again (a few times, or for good when asked to).
        failures += 1;
        if (code === 401 || code === 403) return;
        if (keepRetrying || failures <= ONE_SHOT_RETRIES) later(retryDelay(pollMs, failures, keepRetrying));
      });
    };
    let started = false;
    const onShow = () => { if (document.visibilityState === 'visible' && waiting && (lastOkAt === 0 || Date.now() - lastOkAt >= Math.min(pollMs, 10_000))) { window.clearTimeout(timer); run(); } };
    document.addEventListener('visibilitychange', onShow);
    run();
    return () => { live = false; window.clearTimeout(timer); document.removeEventListener('visibilitychange', onShow); };
  }, [tick, pollMs, enabled, keepRetrying]);
  return { data, error, status, reload: () => setTick((n) => n + 1) };
}
