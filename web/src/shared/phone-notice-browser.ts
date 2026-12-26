// Browser-side phone notice cleanup and ownership markers.
// Kept separate from api.ts so account-device-state.ts can clear push subscriptions with zero circular imports.
// Only an opaque owner id (who enabled notices here) and a "still to end" flag are stored; never words, endpoints, or keys.
import { safeLocal } from './safe-storage';

export const SW_PATH = '/sw.js';
export const NOTICE_OWNER_KEY = 'noevia:phone-notice-owner';
export const NOTICE_PENDING_CLEAR_KEY = 'noevia:phone-notice-clear-pending';
export const NOTICE_CLEANUP_TIMEOUT_MS = 2000;

export interface ClearBrowserResult {
  ok: boolean;
  unsubscribed: boolean;
  unregistered: boolean;
}

type CleanupListener = () => void;
const cleanupListeners = new Set<CleanupListener>();
export function onNoticeBrowserCleared(fn: CleanupListener): () => void {
  cleanupListeners.add(fn);
  return () => { cleanupListeners.delete(fn); };
}
function notifyCleared(): void {
  for (const fn of [...cleanupListeners]) {
    try { fn(); } catch { /* ignore */ }
  }
}

export function readNoticeOwner(): string | null {
  try {
    const v = safeLocal.get(NOTICE_OWNER_KEY);
    return v && v.length > 0 ? v : null;
  } catch {
    return null;
  }
}

export function writeNoticeOwner(userId: string): void {
  if (!userId) return;
  try { safeLocal.set(NOTICE_OWNER_KEY, userId); } catch { /* ignore */ }
}

export function clearNoticeOwner(): void {
  try { safeLocal.remove(NOTICE_OWNER_KEY); } catch { /* ignore */ }
}

export function hasPendingNoticeClear(): boolean {
  try { return safeLocal.get(NOTICE_PENDING_CLEAR_KEY) === '1'; } catch { return false; }
}

function setPendingNoticeClear(pending: boolean): void {
  try {
    if (pending) safeLocal.set(NOTICE_PENDING_CLEAR_KEY, '1');
    else safeLocal.remove(NOTICE_PENDING_CLEAR_KEY);
  } catch { /* ignore */ }
}

export function isOurScriptUrl(scriptUrl: string | undefined | null): boolean {
  if (!scriptUrl) return false;
  try {
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://localhost';
    const u = new URL(scriptUrl, origin);
    return u.origin === origin && u.pathname === SW_PATH;
  } catch {
    return false;
  }
}

/** True only when a serviceWorker `message` event originated from our own /sw.js worker on this origin. */
export function isOurWorkerMessage(event: MessageEvent): boolean {
  const src = event.source as { scriptURL?: string } | null;
  if (!src || typeof src.scriptURL !== 'string') return false;
  return isOurScriptUrl(src.scriptURL);
}

/** Returns our /sw.js registration (matching waiting, installing, or active scriptURL). */
export async function findOurRegistration(): Promise<ServiceWorkerRegistration | null> {
  const sw = typeof navigator !== 'undefined' ? navigator.serviceWorker : undefined;
  if (!sw) return null;
  try {
    if (typeof sw.getRegistrations === 'function') {
      const list = await sw.getRegistrations();
      return list.find((r) => isOurScriptUrl(r.waiting?.scriptURL || r.installing?.scriptURL || r.active?.scriptURL)) ?? null;
    }
    if (typeof sw.getRegistration === 'function') {
      const one = await sw.getRegistration('/');
      if (!one) return null;
      return isOurScriptUrl(one.waiting?.scriptURL || one.installing?.scriptURL || one.active?.scriptURL) ? one : null;
    }
    return null;
  } catch {
    return null;
  }
}

let activeClear: Promise<ClearBrowserResult> | null = null;

/** Ends the browser push subscription and unregisters /sw.js.
 *  Sets a "still to end" flag until both succeed so the next page start retries if anything fails. */
export function clearPhoneNoticeBrowser(): Promise<ClearBrowserResult> {
  if (activeClear) return activeClear;
  const run = async (): Promise<ClearBrowserResult> => {
    setPendingNoticeClear(true);
    let unsubscribed = true;
    let unregistered = true;
    try {
      const sw = typeof navigator !== 'undefined' ? navigator.serviceWorker : undefined;
      if (sw) {
        let reg: ServiceWorkerRegistration | null = null;
        let lookupFailed = false;
        try {
          if (typeof sw.getRegistrations === 'function') {
            const list = await sw.getRegistrations();
            reg = list.find((r) => isOurScriptUrl(r.waiting?.scriptURL || r.installing?.scriptURL || r.active?.scriptURL)) ?? null;
          } else if (typeof sw.getRegistration === 'function') {
            const one = await sw.getRegistration('/');
            reg = one && isOurScriptUrl(one.waiting?.scriptURL || one.installing?.scriptURL || one.active?.scriptURL) ? one : null;
          }
        } catch {
          lookupFailed = true;
        }
        if (lookupFailed) {
          unsubscribed = false;
          unregistered = false;
        } else if (reg) {
          if (reg.pushManager && typeof reg.pushManager.getSubscription === 'function') {
            try {
              const sub = await reg.pushManager.getSubscription();
              if (sub) {
                const ok = await sub.unsubscribe();
                if (ok === false) unsubscribed = false;
              }
            } catch {
              unsubscribed = false;
            }
          }
          try {
            const ok = await reg.unregister();
            if (ok === false) unregistered = false;
          } catch {
            unregistered = false;
          }
        }
      }
    } finally {
      const ok = unsubscribed && unregistered;
      if (ok) {
        setPendingNoticeClear(false);
        clearNoticeOwner();
      }
      notifyCleared();
      activeClear = null;
    }
    return { ok: unsubscribed && unregistered, unsubscribed, unregistered };
  };
  activeClear = run();
  return activeClear;
}

/** Runs browser cleanup waiting at most `timeoutMs` (used at sign-out so offline/hung workers never block leaving). */
export async function clearPhoneNoticeBrowserWithin(timeoutMs: number = NOTICE_CLEANUP_TIMEOUT_MS): Promise<ClearBrowserResult | 'timeout'> {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const cleanup = clearPhoneNoticeBrowser();
  const timeout = new Promise<'timeout'>((resolve) => {
    timer = setTimeout(() => resolve('timeout'), timeoutMs);
  });
  try {
    return await Promise.race([cleanup, timeout]);
  } finally {
    if (timer !== null) clearTimeout(timer);
  }
}

/** Called from account-device-state.ts on sign-in: clears any leftover notice worker/subscription
 *  when it belongs to another (or unknown) account, or when a previous cleanup did not finish. */
export function claimPhoneNoticeBrowser(userId: string): void {
  const owner = readNoticeOwner();
  if (hasPendingNoticeClear() || (owner !== null && owner !== userId)) {
    void clearPhoneNoticeBrowser();
  }
}

/** Called from account-device-state.ts on sign-out / session end. */
export function releasePhoneNoticeBrowser(): void {
  void clearPhoneNoticeBrowser();
}
