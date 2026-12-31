// Engine context is shared telemetry. Novie's memory_percent measures her notes, a different quantity.
import { useEffect, useState } from 'react';
import { apiFetch } from '../../../shared/api';
import { parseDevices } from '../../data/engine-devices-parse';

type Context = { mode: 'single' | 'split'; slots: { id: number; percent: number }[] };

export function contextOf(brain: unknown, devices: unknown, now = Date.now()): Context | null {
  const { state, running, model } = (brain ?? {}) as { state?: unknown; running?: unknown; model?: { id?: unknown } };
  if (state !== 'ready' || (running !== 'single' && running !== 'split') || !model?.id) return null;
  const reading = parseDevices(devices);
  const measured = Date.parse(reading?.measuredAt ?? '');
  if (!Number.isFinite(measured) || Math.abs(now - measured) > 30000) return null;
  const matches = reading?.activity?.filter((a) => a.model === model.id);
  if (matches?.length !== 1 || !matches[0].slots?.length || (running === 'split' && matches[0].sharedContext)) return null;
  const slots = matches[0].slots.flatMap(({ id, used, size }) =>
    used != null && size != null && size > 0 && used <= size ? [{ id, percent: Math.round(100 * used / size) }] : []);
  if (new Set(slots.map((s) => s.id)).size !== slots.length) return null;
  return slots.length ? { mode: running, slots } : null;
}

/** Mounted only for an unlocked administrator with Engine view. Pause when hidden and discard stale readings. */
export function useSideContext() {
  const [context, setContext] = useState<Context | null>(null);
  useEffect(() => {
    let timer: number;
    let pending: AbortController | undefined;
    const stop = () => { pending?.abort(); window.clearTimeout(timer); };
    const refresh = async () => {
      stop();
      if (document.hidden) { setContext(null); return; }
      pending = new AbortController();
      const { signal } = pending;
      const timeout = window.setTimeout(() => { if (!signal.aborted) { pending?.abort(); setContext(null); } }, 8000);
      try {
        const read = async (path: string) => {
          const response = await apiFetch(path, { signal, cache: 'no-store' });
          return response.ok ? response.json() : null;
        };
        const [brain, devices] = await Promise.all([read('/api/engine/brain-mode'), read('/api/engine/devices')]);
        if (!signal.aborted) setContext(contextOf(brain, devices));
      } catch {
        if (!signal.aborted) setContext(null);
      } finally {
        window.clearTimeout(timeout);
      }
    };
    const start = () => {
      void refresh();
      if (!document.hidden) timer = window.setTimeout(start, 15000);
    };
    start();
    document.addEventListener('visibilitychange', start);
    return () => { stop(); document.removeEventListener('visibilitychange', start); };
  }, []);
  return context;
}
