import { useLayoutEffect, useRef, useState } from 'react';
import { ChevronLeft, ChevronRight, Search } from 'lucide-react';
import { Button } from '../../components/ui/button';
import { shiftDay } from '../../../shared/diary-data';
import { useSharingHidden } from '../../data/diary-sharing';
import { go, goPath } from '../../shell/routes';
import { openSettingsPage } from '../../shell/settings-nav';
import { formatLongDay, formatMonthDay, formatWeekdayLong } from '../../i18n/format';
import { useT } from '../../i18n';
import '../../i18n/diary';
import '../../i18n/nextDiary';
import './diary-next.css';

/** What the page under it shows: the day's talk, or one of the places one step behind it. */
export type DiaryPlace = 'talk' | 'calendar' | 'list' | 'day' | 'files' | 'sharing' | 'extras';
const FILES: readonly DiaryPlace[] = ['files', 'sharing', 'extras'];
const at = (day: string) => new Date(`${day}T12:00:00`);

/** On top of the Diary, on every page of it: the day before, the day after, calendar, files, search. The same handlers as today's Diary; nothing here reads or keeps a word of his. */
export function DiaryTop({ place, day, today, talks, onDay, onBack, onCalendar, onSearch }: {
  place: DiaryPlace; day: string; today: string;
  /** The Diary is a conversation. Without it (an older Diary service) the calendar is its first page. */
  talks: boolean;
  onDay: (day: string) => void;
  /** From the day's page to its talk, as it was. */
  onBack: () => void;
  onCalendar: () => void; onSearch: () => void;
}) {
  const t = useT();
  const hidden = useSharingHidden();
  const sharing = hidden === false || hidden === null;
  const name = (d: string) => (d === today ? t('diary.cal.today') : d === shiftDay(today, -1) ? t('diary.talk.yesterday') : shiftDay(today, -7) < d ? formatWeekdayLong(at(d), t.locale) : formatMonthDay(at(d), t.locale));
  // The last one is a sign where its word would begin a second row: in which language and on which screen, only the page knows.
  const row = useRef<HTMLElement>(null), [short, setShort] = useState(false);
  useLayoutEffect(() => {
    const el = row.current;
    if (!el) return;
    const look = () => {
      const all = [...el.children] as HTMLElement[], last = all.at(-1)!, word = last.querySelector('span')!, gap = parseFloat(getComputedStyle(el).columnGap) || 0;
      const css = getComputedStyle(last), pad = (parseFloat(css.paddingLeft) || 0) + (parseFloat(css.paddingRight) || 0);
      setShort(all.slice(0, -1).reduce((sum, x) => sum + x.offsetWidth + gap, 0) + word.offsetWidth + pad > el.clientWidth);
    };
    look();
    if (typeof ResizeObserver === 'undefined') return;
    const seen = new ResizeObserver(look);
    for (const x of [el, ...el.children]) seen.observe(x);
    return () => seen.disconnect();
  }, [place, day, today, t]);
  const inFiles = FILES.includes(place);
  /** The other places are part of the plain Diary's address. */
  const then = (open: () => void) => () => { if (inFiles) go('diary'); open(); };
  const title = inFiles ? t('nextDiary.files') : place === 'calendar' ? t('diary.cal.calendar') : place === 'list' ? t('diary.entries') : place === 'day' ? t('diary.talk.editPage') : day === today ? t('diary.talk.hello') : formatLongDay(at(day), !day.startsWith(today.slice(0, 4)), t.locale);
  return <>
    {/* The first row of what scrolls: the moon has its room here (next/Sky gives it its height; without the moving background it has none). Nothing of the Diary reaches it. */}
    <div data-sky-stage="" aria-hidden="true" />
    <div className="nd-top" data-diary-top={place}>
      <h1 className="nx-title nd-title" data-diary-heading={place}>{title}</h1>
      {place === 'talk' && day === today && <p className="nd-date">{formatLongDay(at(day), false, t.locale)}</p>}
      <p className="nx-subtitle">{t('nextDiary.private')}</p>
      {/* One row, as wide as a phone. The list stands beside the calendar on their own page (Diary.tsx). */}
      <nav ref={row} className="nx-actions nd-ways" aria-label={t('nextDiary.parts')}>
        {place === 'talk' ? <>
          {/* On an older day both ways are arrows, named for who can't see them: with words there the row would break on a phone. */}
          <Button className="nx-btn" data-day-before="" aria-label={name(shiftDay(day, -1))} title={name(shiftDay(day, -1))} disabled={day <= '0001-01-01'} onClick={() => onDay(shiftDay(day, -1))}>{day < today ? <ChevronLeft aria-hidden /> : name(shiftDay(day, -1))}</Button>
          {day < today && <Button className="nx-btn" data-day-after="" aria-label={name(shiftDay(day, 1))} title={name(shiftDay(day, 1))} onClick={() => onDay(shiftDay(day, 1))}><ChevronRight aria-hidden /></Button>}
        </> : place === 'day' ? <Button className="nx-btn" data-back-talk="" onClick={onBack}>{t('diary.talk.back')}</Button>
          : (talks || inFiles) && <Button className="nx-btn" data-back-talk="" aria-label={t('nextDiary.today')} onClick={then(() => { if (talks) onDay(today); })}>{t('diary.cal.today')}</Button>}
        <Button className="nx-btn" data-diary-calendar="" aria-current={place === 'calendar' ? 'page' : undefined} onClick={then(onCalendar)}>{t('diary.cal.calendar')}</Button>
        <Button className="nx-btn" data-diary-files="" aria-current={place === 'files' ? 'page' : undefined} onClick={() => goPath('diary', 'files')}>{t('diary.tab.files')}</Button>
        <Button className="nx-btn nx-btn-quiet" data-diary-find={short ? 'sign' : ''} aria-label={t('nextDiary.search')} title={short ? t('nextDiary.search') : undefined} onClick={then(onSearch)}>{short && <Search aria-hidden />}<span aria-hidden>{t('nextDiary.search')}</span></Button>
      </nav>
      {inFiles && (
        <nav className="nx-actions" aria-label={t('nextDiary.files')} data-diary-files-more="">
          {sharing
            ? <Button className="nx-btn nx-btn-quiet" aria-current={place === 'sharing' ? 'page' : undefined} onClick={() => goPath('diary', 'sharing')}>{t('diary.tab.sharing')}</Button>
            : <Button className="nx-btn nx-btn-quiet" onClick={() => openSettingsPage('Devices')}>{t('nextDiary.access')}</Button>}
          <Button className="nx-btn nx-btn-quiet" aria-current={place === 'extras' ? 'page' : undefined} onClick={() => goPath('diary', 'extras')}>{t('diary.tab.extras')}</Button>
          <Button className="nx-btn nx-btn-quiet" onClick={() => openSettingsPage('Integrations')}>{t('nextDiary.where')}</Button>
        </nav>
      )}
    </div>
  </>;
}
