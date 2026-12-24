import { activeLocale } from '../i18n';
import { formatLongDay } from '../i18n/format';

const midnight = (d: Date): number => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
/** "Today", "Yesterday", "Tuesday, December 22", and the year where it isn't this one. */
export function dayWords(at: Date, now: Date = new Date()): string {
  const ago = Math.round((midnight(now) - midnight(at)) / 86_400_000);
  const day = ago === 0 || ago === 1 ? new Intl.RelativeTimeFormat(activeLocale(), { numeric: 'auto' }).format(-ago, 'day') : formatLongDay(at, at.getFullYear() !== now.getFullYear());
  return `${day[0]!.toLocaleUpperCase(activeLocale())}${day.slice(1)}`;
}
/** A day as her door names it, "2026-12-22", in his own time zone. Noon, so that no change of the clock moves it. */
export const dayOf = (name: string): Date => new Date(`${name}T12:00:00`);
