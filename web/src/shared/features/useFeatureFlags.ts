import { useEffect, useState } from 'react';
import { FEATURES_CHANGED, fetchFeatureFlags } from './api';
import type { FeatureFlags } from './api';
import { accountChangedElsewhere } from '../account-session';
import { safeLocal } from '../safe-storage';

// Flags are presentation hints: the server enforces each feature on its own routes.
// The last flags this browser saw paint first so an enabled surface doesn't shift the layout
// on every load; the server's answer replaces them. A failed load turns everything off.
const CACHE_KEY = 'noevia:feature-flags';
// A refused sign-in in another tab settles in seconds; give up after about the marker's own lifetime.
const RETRY_MS = 3000;
const RETRIES = 10;
// #4585: right after a start the server has no feature context yet (it answers 503 with this code for
// about its first 20 seconds). That is not "off", so keep the last flags and ask again; after the
// bounded retries (about 30 seconds) the failure counts as any other and turns everything off.
const UNAVAILABLE_CODE = 'FEATURE_RUNTIME_CONTEXT_UNAVAILABLE';
const UNAVAILABLE_RETRY_MS = 1000;
const UNAVAILABLE_RETRIES = 30;

function cached(): FeatureFlags {
  try {
    const value = JSON.parse(safeLocal.get(CACHE_KEY) || '{}');
    return value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).filter(([, v]) => v === true)) : {};
  } catch { return {}; }
}

/** Reads the flags now and again whenever `FEATURES_CHANGED` fires; returns the cleanup. Exported for tests. */
export function startFlagReads(read: () => Promise<FeatureFlags>, apply: (flags: FeatureFlags) => void): () => void {
  let live = true;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let attempts = 0;
  let unavailable = 0;
  const load = () => read().then((next) => { if (live) { unavailable = 0; apply(next); } }).catch((error: unknown) => {
    if (!live) return;
    // #1643: another tab is signing in and nothing was sent. That says nothing about the flags, so the
    // last ones stay (switching everything off until a remount is wrong if that sign-in is refused), and
    // the read is repeated until the sign-in has settled. A changed account reloads the page instead.
    const refused = error as { name?: string; reason?: string; code?: string } | null;
    if (refused?.name === 'AccountChangedError') {
      if (refused.reason === 'signing-in' && attempts++ < RETRIES) { clearTimeout(retry); retry = setTimeout(load, RETRY_MS); }
      return;
    }
    // #4585: the server has not registered its feature context yet. Keep the last flags and ask again;
    // only when the server stays unavailable for the whole budget does this read count as a failure.
    if (refused?.code === UNAVAILABLE_CODE && unavailable++ < UNAVAILABLE_RETRIES) { clearTimeout(retry); retry = setTimeout(load, UNAVAILABLE_RETRY_MS); return; }
    apply({});
  });
  load();
  window.addEventListener(FEATURES_CHANGED, load);
  return () => { live = false; clearTimeout(retry); window.removeEventListener(FEATURES_CHANGED, load); };
}

/** The flags plus whether the server has answered yet (#1839): until then `flags` is only the cached paint. */
export function useFeatureFlagState(): { flags: FeatureFlags; settled: boolean } {
  const [flags, setFlags] = useState<FeatureFlags>(cached);
  const [settled, setSettled] = useState(false);
  useEffect(() => startFlagReads(fetchFeatureFlags, (next) => {
    setFlags(next);
    setSettled(true);
    // #1643: not under a new account's name once another tab has replaced this tab's account.
    if (accountChangedElsewhere()) return;
    try { safeLocal.set(CACHE_KEY, JSON.stringify(next)); } catch { /* storage unavailable */ }
  }), []);
  return { flags, settled };
}

export function useFeatureFlags(): FeatureFlags { return useFeatureFlagState().flags; }
