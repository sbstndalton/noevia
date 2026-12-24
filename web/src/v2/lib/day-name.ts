// The name of a day that is given as 2026-12-23: "Yesterday", "Tuesday, December 22". Used by her menu and the talk.
import { activeLocale } from '../i18n';
import { formatLongDay } from '../i18n/format';

const start = (d: Date): number => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
export function dayName(day: string, now = new Date()): string {
  const [year = 1970, month = 1, date = 1] = day.split('-').map(Number);
  const at = new Date(year, month - 1, date);
  const ago = Math.round((start(now) - at.getTime()) / 86_400_000), locale = activeLocale();
  const name = ago === 0 || ago === 1 ? new Intl.RelativeTimeFormat(locale, { numeric: 'auto' }).format(-ago, 'day') : formatLongDay(at, year !== now.getFullYear());
  return `${name[0]!.toLocaleUpperCase(locale)}${name.slice(1)}`;
}
/** The day a moment falls on here, as 2026-12-23. */
export const dayOf = (at: Date): string => `${at.getFullYear()}-${String(at.getMonth() + 1).padStart(2, '0')}-${String(at.getDate()).padStart(2, '0')}`;
