// The way back from Google. The server answers it with `/#/settings/accounts-ai?mail=<mailbox>&result=<word>`. Both are words of closed lists, taken out of the
// address before anything else reads it (a reload for a newer build, a page that remembers where it was). An unknown word counts as "failed" and is itself dropped.
import { MAIL_IDS, oneOf, type MailId } from '../../shared/mail-api';
import { safeSession, type SafeStorage } from '../../shared/safe-storage';

export const MAIL_RESULTS = ['connected', 'cancelled', 'other_account', 'rights', 'too_old', 'not_here', 'project', 'switched_off', 'service', 'failed'] as const;
export type MailResult = (typeof MAIL_RESULTS)[number];
/** `id` null: the server named no mailbox (or none this page knows). */
export interface MailReturn { id: MailId | null; result: MailResult }

const KEY = 'noevia.v2.mail.return';
/** As long as a connection may be on its way. Signing in can lie between coming back and seeing it. */
const KEEP_MS = 10 * 60 * 1000;
export const MAIL_PLACE = '#/settings/accounts-ai#mail';

export function parseMailReturn(hash: string): MailReturn | null {
  const m = /^#\/?settings\/accounts-ai\/?\?([^#]*)/.exec(hash);
  if (!m) return null;
  const q = new URLSearchParams(m[1]);
  if (!q.has('mail') && !q.has('result')) return null;
  return { id: oneOf(MAIL_IDS, q.get('mail')), result: oneOf(MAIL_RESULTS, q.get('result')) ?? 'failed' };
}

type Win = Pick<Window, 'location' | 'history'>;
type Store = Pick<SafeStorage, 'get' | 'set' | 'remove'>;

/** Takes the result out of the address and keeps the two words for the page. */
export function takeMailReturn(win: Win, now = Date.now(), store: Store = safeSession): void {
  const back = parseMailReturn(win.location.hash);
  if (!back) return;
  try { win.history.replaceState(null, '', `${win.location.pathname}${win.location.search}${MAIL_PLACE}`); } catch { win.location.hash = MAIL_PLACE; }
  store.set(KEY, JSON.stringify({ ...back, at: now }));
}

/** What came back a moment ago; checked again, since anything could stand in the storage. */
export function keptMailReturn(now = Date.now(), store: Store = safeSession): MailReturn | null {
  try {
    const v = JSON.parse(store.get(KEY) ?? 'null') as { id?: unknown; result?: unknown; at?: unknown } | null;
    if (!v || typeof v.at !== 'number' || now - v.at > KEEP_MS || v.at > now + 1000) return null;
    const result = oneOf(MAIL_RESULTS, v.result);
    return result ? { id: oneOf(MAIL_IDS, v.id), result } : null;
  } catch { return null; }
}

export function forgetMailReturn(store: Store = safeSession): void { store.remove(KEY); }
