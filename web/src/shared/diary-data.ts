export function localDay(now = new Date()): string {
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`;
}
export function localTimestamp(now = new Date()): string {
  const offset = -now.getTimezoneOffset();
  return `${localDay(now)}T${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}:${String(now.getSeconds()).padStart(2, '0')}${offset < 0 ? '-' : '+'}${String(Math.floor(Math.abs(offset) / 60)).padStart(2, '0')}:${String(Math.abs(offset) % 60).padStart(2, '0')}`;
}
const monthNames = ['January','February','March','April','May','June','July','August','September','October','November','December'];
export function dateInText(text: string): string | null {
  const iso = text.match(/\b(\d{4})-(\d{2})-(\d{2})\b/);
  const named = text.match(/\b(January|February|March|April|May|June|July|August|September|October|November|December) (\d{1,2}), (\d{4})\b/);
  const result = iso ? `${iso[1]}-${iso[2]}-${iso[3]}` : named ? `${named[3]}-${String(monthNames.indexOf(named[1])+1).padStart(2,'0')}-${named[2].padStart(2,'0')}` : null;
  if (!result) return null;
  const d = new Date(`${result}T12:00:00`);
  return !Number.isNaN(d.valueOf()) && localDay(d) === result ? result : null;
}
// A date, before it a weekday (whole or short) or any one word with a comma, if there is one, and a title after a dash, a colon, a comma or in brackets. The same rule as
// services/diary/agent/days.py, by which the service reads and deletes: both are held to web/tests/fixtures/day-headings.json.
const DAY_HEADING = new RegExp(`^#{1,2} +(?:(?:Mon|Tue|Tues|Wed|Weds|Wednes|Thu|Thur|Thurs|Fri|Sat|Satur|Sun)(?:day)?\\.?,? +|\\p{L}+\\.?, +)?((?:[0-9]{4}-[0-9]{2}-[0-9]{2})|(?:${monthNames.join('|')}) [0-9]{1,2}, [0-9]{4})(?=[ \\t\\r]*$|[ \\t]*[\u2014\u2013:,(]|[ \\t]+-[ \\t])`, 'iu');
/** The day this line begins, or null. A heading that only mentions a date begins none. */
export function dayOfHeading(line: string): string | null { const m = DAY_HEADING.exec(line); return m ? dateInText(m[1].replace(/^[a-z]+/i, (w) => w[0].toUpperCase() + w.slice(1).toLowerCase())) : null; }

/** A month log or day file split by day. A `# `/`## ` line that is a date opens that day. An undated `## ` line closes the
 *  day only when a `## ` date line opened it (a month file's `## Open questions` after `## July 9`); under a `# ` date
 *  line it is a section inside the day (`## Notes` under the server's `# 2026-12-01`, noevia-services#255 R1). An
 *  undated `# ` line never closes a day, nor does a heading that only mentions a date, and nothing closes the day of a file named by its date (`fallback`). */
export function splitDays(text: string, fallback: string | null = null): Record<string, string> {
  const result: Record<string, string> = {};
  let current = fallback;
  let dayLevel = 0; // level of the heading that opened `current`; 0 = no heading (the fallback day)
  for (const line of text.split('\n')) {
    const heading = /^(#{1,2}) /.exec(line);
    if (heading) {
      const level = heading[1].length;
      const date = dayOfHeading(line);
      if (date) { current = date; dayLevel = level; }
      else if (level === 2 && dayLevel === 2 && !dateInText(line)) current = null;
    }
    if (current) result[current] = (result[current] || '') + line + '\n';
  }
  return result;
}
/** "September 2026" / "septembre 2026", in the given locale (the interface's Intl locale; undefined is the browser's). */
export function monthLabel(id: string, locale?: string): string {
  return new Intl.DateTimeFormat(locale, { month: 'long', year: 'numeric' }).format(new Date(`${id}-01T12:00:00`));
}
/** "September 1, 2026" / "1 septembre 2026", in the given locale. */
export function dayLabel(id: string, locale?: string): string {
  return new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric', year: 'numeric' }).format(new Date(`${id}T12:00:00`));
}

// First day of the week, 0 = Sunday … 6 = Saturday. Used only when the runtime cannot say
// (Intl.Locale weekInfo / getWeekInfo() is missing): CLDR's answer by region, Monday unless the
// region is listed. A bare language is resolved to its likely region first (fr -> FR, en -> US).
const SUNDAY_FIRST = new Set(['US', 'CA', 'MX', 'BR', 'PT', 'JP', 'IL', 'IN', 'KR', 'TW', 'HK', 'PH', 'ZA', 'SA', 'CO', 'VE', 'PE', 'PA', 'DO', 'GT', 'HN', 'NI', 'SV', 'PR', 'TH', 'ID', 'PK', 'SG', 'MO', 'BD', 'ET', 'KE', 'ZW']);
const SATURDAY_FIRST = new Set(['AE', 'AF', 'BH', 'DJ', 'DZ', 'EG', 'IQ', 'IR', 'JO', 'KW', 'LY', 'OM', 'QA', 'SD', 'SY']);
const LIKELY_REGION: Record<string, string> = { en: 'US', de: 'DE', fr: 'FR', es: 'ES', it: 'IT', nb: 'NO', no: 'NO', nn: 'NO', nl: 'NL', pt: 'BR', sv: 'SE', ja: 'JP', ko: 'KR', he: 'IL', ar: 'SA', hi: 'IN', zh: 'CN' };

/** The locale's first weekday as a JS day number (0 = Sunday … 6 = Saturday). Reads Intl.Locale's
 *  week info where the runtime has it, otherwise a fallback table. `locale` undefined is the
 *  browser's own language. Never throws. */
export function firstWeekday(locale?: string): number {
  const tag = locale || (typeof navigator !== 'undefined' ? navigator.languages?.[0] || navigator.language : '') || 'en-US';
  try {
    const l = new Intl.Locale(tag) as Intl.Locale & { getWeekInfo?: () => { firstDay: number }; weekInfo?: { firstDay: number } };
    const info = typeof l.getWeekInfo === 'function' ? l.getWeekInfo() : l.weekInfo;
    if (info && Number.isInteger(info.firstDay)) return info.firstDay % 7; // Intl: 1 = Monday … 7 = Sunday
  } catch { /* fall through to the table */ }
  return fallbackFirstWeekday(tag);
}
/** The table half of firstWeekday, exported so its answers are tested on a runtime that has weekInfo. */
export function fallbackFirstWeekday(tag: string): number {
  const parts = tag.replace(/_/g, '-').split('-');
  const language = (parts[0] || 'en').toLowerCase();
  const region = (parts.slice(1).find((p) => /^[A-Za-z]{2}$|^\d{3}$/.test(p)) || LIKELY_REGION[language] || '').toUpperCase();
  if (SATURDAY_FIRST.has(region)) return 6;
  return SUNDAY_FIRST.has(region) ? 0 : 1;
}
/** The month's day ids, padded with null so the first day falls in the right column for a week that starts on `firstDay`. */
export function calendarDays(id: string, firstDay = 0): (string | null)[] {
  const start = new Date(`${id}-01T12:00:00`);
  const count = new Date(start.getFullYear(), start.getMonth()+1, 0).getDate();
  return [...Array((start.getDay() - firstDay + 7) % 7).fill(null), ...Array.from({length: count}, (_, i) => `${id}-${String(i+1).padStart(2,'0')}`)];
}
/** #1518: the day `delta` days from `id` (a `YYYY-MM-DD` day id). Calendar arithmetic in UTC, so a
 *  daylight-saving change never lands a step on the wrong day. */
export function shiftDay(id: string, delta: number): string {
  const date = new Date(`${id}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() + delta);
  return date.toISOString().slice(0, 10);
}
/** #1518: where an arrow key moves focus in the calendar grid. Left/Right step one day, Up/Down one week.
 *  Null when the key is not an arrow. The caller decides whether the target is in the month and enabled. */
export function calendarArrowStep(key: string): number | null {
  return key === 'ArrowLeft' ? -1 : key === 'ArrowRight' ? 1 : key === 'ArrowUp' ? -7 : key === 'ArrowDown' ? 7 : null;
}
