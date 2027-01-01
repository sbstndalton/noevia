// What a phone notice leaves in this browser, and how it goes again. Kept apart from api.ts, so that account-device-state.ts can use it without a circle.
//
// One rule carries all of it: a mark is written BEFORE anything is made, and goes only after the browser has confirmed that subscription and worker are gone.
//   - {"for":"<account id>"}  a worker and a subscription may exist here, for this account. The id is opaque; nothing else is ever stored: no name, word, endpoint or key.
//   - {"end":true}            they have to go (signed out, another account, switched off): tried at once, and at every start until it has worked.
//   - no mark                 never switched on here: nothing is looked up, written or waited for, at sign-out, on loading or at sign-in.
// A tab closed in the middle of switching on or off, or another tab signing out meanwhile, is then an ordinary case of the same rule.
import { safeLocal } from './safe-storage';

export const SW_PATH = '/sw.js';
export const NOTICE_MARK_KEY = 'noevia:phone-notice';
/** How long leaving an account waits for the browser. The mark stays when that is not enough. */
export const NOTICE_LEAVE_MS = 2000;
/** A browser that has not answered by then counts as failed; the mark stays, the next start tries again. */
export const NOTICE_END_MS = 8000;

const DONE = Promise.resolve(true);

type Mark = { for: string } | { end: true };

function readMark(): Mark | null {
  const raw = safeLocal.get(NOTICE_MARK_KEY);
  if (raw === null) return null;
  try {
    const v = JSON.parse(raw) as { for?: unknown } | null;
    if (typeof v?.for === 'string' && v.for) return { for: v.for };
  } catch { /* damaged: nobody can say whose it was */ }
  return { end: true };
}

/** The account the mark names; null when there is none or when it has to go. */
export function noticeMarkOwner(): string | null {
  const m = readMark();
  return m && 'for' in m ? m.for : null;
}
export const noticeMustEnd = (): boolean => { const m = readMark(); return m !== null && 'end' in m; };

/** False when this browser keeps nothing: then nothing may be made either, since nobody could find it again. */
export function markNoticeFor(userId: string): boolean {
  if (userId && safeLocal.set(NOTICE_MARK_KEY, JSON.stringify({ for: userId }))) return true;
  safeLocal.remove(NOTICE_MARK_KEY);
  return false;
}
export function markNoticeEnding(): void { safeLocal.set(NOTICE_MARK_KEY, '{"end":true}'); }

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

const serviceWorker = (): ServiceWorkerContainer | undefined => (typeof navigator !== 'undefined' ? navigator.serviceWorker : undefined);

/** Our /sw.js registration, or null. Throws when the browser does not say. */
export async function findOurRegistration(): Promise<ServiceWorkerRegistration | null> {
  const sw = serviceWorker();
  if (!sw) return null;
  const list = await sw.getRegistrations();
  return list.find((r) => isOurScriptUrl(r.waiting?.scriptURL || r.installing?.scriptURL || r.active?.scriptURL)) ?? null;
}

/** Our worker is in charge of this very page: one that outlived its mark (storage cleared). Only a property is read, nothing is asked. */
const ourWorkerIsHere = (): boolean => { try { return isOurScriptUrl(serviceWorker()?.controller?.scriptURL); } catch { return false; } };

/** Ends subscription and worker, step by step only as long as the mark still says so: another account may have switched on meanwhile, in this tab or another. */
async function endNow(): Promise<boolean> {
  const reg = await findOurRegistration();
  if (!noticeMustEnd()) return true;
  if (reg) {
    let subscriptionGone = true;
    try {
      const sub = await reg.pushManager?.getSubscription();
      if (!noticeMustEnd()) return true;
      if (sub) {
        await sub.unsubscribe();
        subscriptionGone = !(await reg.pushManager.getSubscription());
      }
    } catch { subscriptionGone = false; }
    if (!noticeMustEnd()) return true;
    try { await reg.unregister(); } catch { /* looked at below */ }
    if (!subscriptionGone || (await findOurRegistration())) return false;
  }
  return true;
}

let ending: { done: Promise<boolean> } | null = null;
let asked = 0;

async function endUntilQuiet(): Promise<boolean> {
  let ok = false;
  // Asked again meanwhile: something may have appeared after this one had looked.
  for (let seen = 0; seen !== asked;) { seen = asked; ok = await endNow().catch(() => false); }
  // Only now the mark: nothing was asked since, and it still says "end".
  if (ok && noticeMustEnd()) safeLocal.remove(NOTICE_MARK_KEY);
  return ok;
}

/** Ends what is here, whoever's it was. True once the browser has confirmed it; otherwise the mark stays. Never throws, never hangs. */
export function endPhoneNotice(): Promise<boolean> {
  markNoticeEnding();
  asked += 1;
  if (ending) return ending.done;
  const run = { done: DONE };
  run.done = new Promise((resolve) => {
    const finish = (ok: boolean) => { clearTimeout(timer); if (ending === run) ending = null; resolve(ok); };
    const timer = setTimeout(() => finish(false), NOTICE_END_MS);
    void endUntilQuiet().then(finish);
  });
  ending = run;
  return run.done;
}

// ── whose it is ──────────────────────────────────────────────────────────────

let account = '';
/** The account this tab is signed in as, '' for nobody. */
export const noticeAccount = (): string => account;

type Watcher = (what: 'account' | 'ended') => void;
const watchers = new Set<Watcher>();
/** 'account': this tab belongs to another account, or to nobody. 'ended': what was here was ended from outside the settings card. */
export function onNoticeAccount(fn: Watcher): () => void { watchers.add(fn); return () => { watchers.delete(fn); }; }
const tell: Watcher = (what) => { for (const fn of [...watchers]) { try { fn(what); } catch { /* the others still hear it */ } } };
function setAccount(userId: string): void { if (userId !== account) { account = userId; tell('account'); } }

function endIf(mustGo: (owner: string | null) => boolean): Promise<boolean> {
  const mark = readMark();
  if (mark ? !('end' in mark) && !mustGo(mark.for) : !ourWorkerIsHere()) return DONE;
  return endPhoneNotice().then((ok) => { tell('ended'); return ok; });
}

/** Sign-in and every start of a signed-in page (account-device-state.ts): what is here and not this account's goes. */
export function claimPhoneNotice(userId: string): void {
  setAccount(userId);
  void endIf((owner) => owner !== userId);
}

/** Sign-out or a session's end in this tab. What another account has switched on meanwhile, from another tab, is not this tab's to end. */
export function releasePhoneNotice(): Promise<boolean> {
  const mine = account;
  setAccount('');
  return endIf((owner) => owner === mine);
}

/** This tab's own goes, whether or not the account does (signing out begins, or another tab changed the account). */
export function endOwnPhoneNotice(): Promise<boolean> { return endIf((owner) => owner === account); }

/** The server said that nobody is signed in: whatever is here goes. */
export function endPhoneNoticeOfNobody(): Promise<boolean> { setAccount(''); return endIf(() => true); }

/** This server has no notices (any more): what is marked here goes, and without a mark nothing is asked. */
export function endPhoneNoticeSwitchedOff(): void { if (readMark() !== null) void endPhoneNotice(); }

/** A start of the page: what could not be ended the last time is tried again, before anybody is known. */
export function retryPhoneNoticeEnd(): void { if (noticeMustEnd()) void endPhoneNotice(); }

/** Waits for an end, but not for long: leaving never hangs on it. */
export async function shortly(end: Promise<boolean>, ms: number = NOTICE_LEAVE_MS): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  await Promise.race([end, new Promise((resolve) => { timer = setTimeout(resolve, ms); })]);
  clearTimeout(timer);
}
