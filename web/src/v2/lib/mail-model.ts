// The sentences of "Connect Gmail", chosen from what the server said. Pure, so each state is tested without a page.
import type { MailAccount, MailEnd } from '../../shared/mail-api';
import type { MailResult } from './mail-return';
import type { Translate, V2Key } from '../i18n';
import '../i18n/settings';
import { formatAgo, formatDateTime, formatDay, formatMonthDay, formatTime } from '../i18n/format';

/** Where he looks at, and takes back, what Google allows. Fixed here, never an address the server names. */
export const GOOGLE_CONNECTIONS = 'https://myaccount.google.com/connections';
/** As long as Google's page may take. After that "on its way" is not said any more, whatever the server still says. */
export const WAIT_MS = 10 * 60 * 1000;

const day = (at: number, now: number): string => (new Date(at).getFullYear() === new Date(now).getFullYear() ? formatMonthDay(at) : formatDay(at));
const today = (at: number, now: number): boolean => new Date(at).toDateString() === new Date(now).toDateString();

const ENDED = {
  refused: ['settings.mail.ended.refusedOn', 'settings.mail.ended.refused'],
  project: ['settings.mail.ended.projectOn', 'settings.mail.ended.project'],
  rights: ['settings.mail.ended.rightsOn', 'settings.mail.ended.rights'],
  switched_off: ['settings.mail.ended.switchedOffOn', 'settings.mail.ended.switchedOff'],
  us: ['settings.mail.ended.usOn', 'settings.mail.ended.us'],
  other: ['settings.mail.ended.unsaidOn', 'settings.mail.ended.unsaid'],
} as const satisfies Record<string, readonly [V2Key, V2Key]>;

const LAST = {
  connected: ['settings.mail.last.connected', 'settings.mail.lastDay.connected'],
  none: ['settings.mail.last.none', 'settings.mail.lastDay.none'],
  ended: ['settings.mail.last.ended', 'settings.mail.lastDay.ended'],
} as const satisfies Record<string, readonly [V2Key, V2Key]>;

/** A short day or time can end in its own full stop ("30. Dez.", "vor 5 Min."): the sentence then has one, not two. */
const oneStop = (s: string): string => s.replace(/\.\.(?=\s|$)/g, '.');

/** What stands at the mailbox: one sentence each, only what is known. */
export function stateWords(t: Translate, a: MailAccount, now = Date.now()): string[] { return words(t, a, now).map(oneStop); }

function words(t: Translate, a: MailAccount, now: number): string[] {
  switch (a.state) {
    case 'none': return [t('settings.mail.none')];
    case 'waiting': return [t('settings.mail.waiting')];
    case 'connected': return [
      a.since === null ? t('settings.mail.connected') : t('settings.mail.connectedSince', { date: day(a.since, now) }),
      ...(a.lastRead === null ? [] : [now - a.lastRead < 60_000 ? t('settings.mail.lastReadNow') : t('settings.mail.lastRead', { ago: formatAgo(a.lastRead, now) })]),
    ];
    case 'ended': {
      const [on, plain] = ENDED[a.reason ?? 'other'];
      return [a.endedAt === null ? t(plain) : t(on, { date: day(a.endedAt, now) })];
    }
    case 'other_rights': return [t('settings.mail.otherRights')];
    default: {
      const last = a.last === 'connected' || a.last === 'none' || a.last === 'ended' ? LAST[a.last] : null;
      return [t('settings.mail.unknown'), ...(last && a.checkedAt !== null ? [today(a.checkedAt, now) ? t(last[0], { time: formatTime(a.checkedAt) }) : t(last[1], { time: formatDateTime(a.checkedAt) })] : [])];
    }
  }
}

const RESULT = {
  cancelled: 'settings.mail.result.cancelled', other_account: 'settings.mail.result.otherAccount', rights: 'settings.mail.result.rights', too_old: 'settings.mail.result.tooOld',
  not_here: 'settings.mail.result.notHere', project: 'settings.mail.result.project', switched_off: 'settings.mail.result.switchedOff', service: 'settings.mail.result.service', failed: 'settings.mail.result.failed',
} as const satisfies Record<Exclude<MailResult, 'connected'>, V2Key>;

/** What is said once after coming back from Google. The word came through the address, so it never outweighs what the server says about the mailbox:
 *  "connected" only for one that is, and "nothing was connected" never beside one that is, with whatever rights. */
export function resultWords(t: Translate, result: MailResult, a: MailAccount | null): string {
  if (result === 'connected') return a?.state === 'connected' ? t('settings.mail.result.connected') : '';
  // A word this page does not know counts as "failed"; while the mailbox can't be checked, that is not enough to say that nothing was connected.
  if (a?.state === 'connected' || a?.state === 'other_rights' || (a?.state === 'unknown' && result === 'failed')) return '';
  if (result === 'other_account' && a?.lastTry) return t('settings.mail.result.otherAccountNamed', { address: a.lastTry });
  return t(RESULT[result]);
}

export const END_WORDS = {
  both: 'settings.mail.end.both', here: 'settings.mail.end.here', service: 'settings.mail.end.service', unsure: 'settings.mail.end.unsure',
} as const satisfies Record<MailEnd, V2Key>;
