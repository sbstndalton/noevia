import { useEffect, useState } from 'react';
import { useHer, type HerDoing } from '../data/novie-mood';
import { dayOf, dayWords } from '../lib/day-words';
import { useT } from '../i18n';
import '../i18n/shell';
import { RailRow } from './Rail';
import { CalendarDays } from 'lucide-react';

/** Her own words where she gives them, the numbers only both together; otherwise no more than her door says. Null: nothing, or nobody knows. */
export function doingWords(doing: HerDoing | null, t: ReturnType<typeof useT>): string | null {
  if (!doing) return null;
  if (doing.words) return doing.done !== null && doing.of !== null ? t('rail.hers.doing.counted', { words: doing.words, done: doing.done, of: doing.of }) : doing.words;
  return doing.kind === 'elsewhere' ? t('rail.hers.doing.elsewhere') : doing.kind === 'own' ? t('rail.hers.doing.own') : null;
}

const FIRST = 7;
const MORE = 30;

/** The days before the newest one, each a way to that day in the talk. Not there while her door doesn't tell the days. */
export function NovieDays({ onOpen }: { onOpen: () => void }) {
  const t = useT();
  const { at, days, day: open, loadDays, openDay } = useHer();
  const [count, setCount] = useState(FIRST);
  // Asked for when the menu is there, and again when he comes back to it: a new day may have begun.
  useEffect(() => {
    if (at !== 'open' || !loadDays) return undefined;
    void loadDays();
    const again = () => void loadDays();
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  }, [at, loadDays]);
  const earlier = (days ?? []).filter((d) => d.before !== null);
  if (at !== 'open' || !openDay || !earlier.length) return null;
  const which = earlier.findIndex((d) => d.day === open);
  const shown = earlier.slice(0, Math.max(count, which + 1));
  return (
    <section aria-label={t('rail.hers.days')} data-novie-days="" className="flex flex-col">
      <div className="side-label"><span>{t('rail.hers.days')}</span></div>
      {shown.map((d) => (
        <button key={d.day} type="button" className="recent" data-novie-day={d.day} aria-current={d.day === open ? 'true' : undefined} onClick={() => { void openDay(d.day); onOpen(); }}>
          <span className="ell">{dayWords(dayOf(d.day))}</span>
        </button>
      ))}
      {earlier.length > shown.length && <RailRow icon={CalendarDays} label={t('rail.hers.daysMore')} collapsed={false} onClick={() => setCount(shown.length + MORE)} />}
    </section>
  );
}
