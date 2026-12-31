// Keeps page changes in /next seamless:
//   1. Prefetches all /next route chunks once the browser has a quiet moment after initial paint.
//   2. Uses React's startTransition to hold the previous page on screen until a lazy chunk resolves,
//      never flashing a blank black screen or "Loading..." text.
// Today's app (!next) is untouched.
import { useEffect, useState, useTransition } from 'react';
import { movingBackgroundOn } from '../../lib/moving-background';

export type PageLoader = () => Promise<unknown>;

/** All /next route modules fetched ahead once the first screen stands. */
export const NEXT_PAGE_LOADERS: readonly PageLoader[] = [
  () => import('../../surfaces/NovieChat'),
  () => import('../tasks/NextTasks'),
  () => import('../diary'),
  () => import('../../surfaces/Code'),
  () => import('../menu'),
  () => import('../menu/place'),
  () => import('../menu/screen'),
  () => import('../NextGround'),
  () => import('../Cover'),
  () => import('../../surfaces/NovieComputer'),
  () => import('../../surfaces/Projects'),
  () => import('../../surfaces/Spaces'),
  () => import('../../surfaces/Assistants'),
  () => import('../../surfaces/Make'),
  () => import('../../surfaces/Engine'),
  () => import('../../surfaces/Waiting'),
  () => import('../../shell/SettingsPage'),
];

/** The sky has code of its own. Switched off, nothing of it is fetched; switched on later, the page fetches it then (next/Sky.tsx). */
const SKY: PageLoader = () => import('../SkyBehind');
export const loadersNow = (): readonly PageLoader[] => (movingBackgroundOn() ? [...NEXT_PAGE_LOADERS, SKY] : NEXT_PAGE_LOADERS);

/** Fetches every chunk quietly; failures are ignored so opening the page retries normally. */
export function prefetchNextPages(loaders: readonly PageLoader[] = loadersNow()): void {
  for (const load of loaders) {
    try {
      void load().catch(() => undefined);
    } catch {
      // Ignore sync loader errors; opening the route will surface or retry them.
    }
  }
}

/** Schedules prefetching once the app has a quiet moment after start (requestIdleCallback, else 200 ms). */
export function useNextPrefetch(enabled: boolean): void {
  useEffect(() => {
    if (!enabled) return undefined;
    const w = typeof window === 'undefined' ? null : (window as Window & {
      requestIdleCallback?: (cb: () => void, opts?: { timeout?: number }) => number;
      cancelIdleCallback?: (id: number) => void;
    });
    if (w?.requestIdleCallback) {
      const id = w.requestIdleCallback(() => prefetchNextPages(), { timeout: 500 });
      return () => { w.cancelIdleCallback?.(id); };
    }
    const timer = window.setTimeout(() => prefetchNextPages(), 200);
    return () => window.clearTimeout(timer);
  }, [enabled]);
}

export interface SettledRoute<S extends string = string> {
  pageKey: string;
  pageSurface: S;
  hash: string;
}

/** Same route check used to avoid redundant transitions. */
export function sameRoute<S extends string>(a: SettledRoute<S>, b: SettledRoute<S>): boolean {
  return a.pageKey === b.pageKey && a.pageSurface === b.pageSurface && a.hash === b.hash;
}

/**
 * Holds the previous route on screen during lazy chunk fetches in /next so switching pages
 * never flashes black or shows "Loading...". Disabled for today's app (`enabled = false`).
 */
export function useSettledRoute<S extends string>(want: SettledRoute<S>, enabled: boolean): { route: SettledRoute<S>; pending: boolean } {
  const [shown, setShown] = useState<SettledRoute<S>>(want);
  const [pending, startTransition] = useTransition();

  useEffect(() => {
    if (!enabled) return;
    if (sameRoute(shown, want)) return;
    startTransition(() => {
      setShown(want);
    });
  }, [enabled, want.pageKey, want.pageSurface, want.hash, shown]);

  if (!enabled) return { route: want, pending: false };
  return { route: shown, pending: pending || !sameRoute(shown, want) };
}
