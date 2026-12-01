// Pure helpers for the Engine > Usage tab (no imports, so tests/client/v2-unfinished.test.cjs loads this file directly).

export interface UsageDayLike { day: string; replies: number }

/** Heat levels 0 to 4 for the last `weeks` calendar weeks (Sunday first), as rows[weekday][week]. Days past the end stay -1 (no cell). */
export function usageGrid(days: readonly UsageDayLike[], weeks = 20): number[][] {
  const rows: number[][] = Array.from({ length: 7 }, () => []);
  if (days.length === 0) return rows;
  const ordered = [...days].sort((a, b) => a.day.localeCompare(b.day));
  const last = ordered[ordered.length - 1];
  const lastDate = new Date(`${last.day}T00:00:00Z`);
  // The start of the first week shown: the Sunday `weeks - 1` weeks before the last day's week.
  const start = new Date(lastDate);
  start.setUTCDate(start.getUTCDate() - lastDate.getUTCDay() - (weeks - 1) * 7);
  const byDay = new Map(ordered.map((d) => [d.day, d.replies]));
  const max = Math.max(0, ...ordered.map((d) => d.replies));
  for (let w = 0; w < weeks; w += 1) {
    for (let d = 0; d < 7; d += 1) {
      const date = new Date(start);
      date.setUTCDate(start.getUTCDate() + w * 7 + d);
      if (date > lastDate) { rows[d].push(-1); continue; }
      const replies = byDay.get(date.toISOString().slice(0, 10)) ?? 0;
      rows[d].push(replies <= 0 || max <= 0 ? 0 : Math.min(4, Math.ceil((replies / max) * 4)));
    }
  }
  return rows;
}

/** 6 123 456 reads as "6.1 M", 12 345 as "12.3 K", smaller numbers as they are. */
export function compactCount(n: number): string {
  if (!Number.isFinite(n)) return '0';
  if (n >= 999_950) return `${(n / 1_000_000).toFixed(1)} M`;
  if (n >= 10_000) return `${(n / 1_000).toFixed(1)} K`;
  return String(Math.round(n));
}
