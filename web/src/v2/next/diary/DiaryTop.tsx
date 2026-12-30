import { ChevronLeft, ChevronRight } from 'lucide-react';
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

/** On top of the Diary, on every page of it: the day before, the day after, calendar, list, search, files. The same handlers as today's Diary; nothing here reads or keeps a word of his. */
export function DiaryTop({ place, day, today, talks, onDay, onCalendar, onList, onSearch }: {
  place: DiaryPlace; day: string; today: string;
  /** The Diary is a conversation. Without it (an older Diary service) the calendar is its first page. */
  talks: boolean;
  onDay: (day: string) => void; onCalendar: () => void; onList: () => void; onSearch: () => void;
}) {
  const t = useT();
  const hidden = useSharingHidden();
  const sharing = hidden === false || hidden === null;
  const name = (d: string) => (d === today ? t('diary.cal.today') : d === shiftDay(today, -1) ? t('diary.talk.yesterday') : shiftDay(today, -7) < d ? formatWeekdayLong(at(d), t.locale) : formatMonthDay(at(d), t.locale));
  const inFiles = FILES.includes(place);
  /** The other places are part of the plain Diary's address. */
  const then = (open: () => void) => () => { if (inFiles) go('diary'); open(); };
  const title = inFiles ? t('nextDiary.files') : place === 'calendar' ? t('diary.cal.calendar') : place === 'list' ? t('diary.entries') : day === today ? t('diary.talk.hello') : formatLongDay(at(day), !day.startsWith(today.slice(0, 4)), t.locale);
  return <>
    {/* The first row of what scrolls: the moon has its room here (next/Sky gives it its height; without the moving background it has none). Nothing of the Diary reaches it. */}
    <div data-sky-stage="" aria-hidden="true" />
    <div className="nd-top" data-diary-top={place}>
      <h1 className="nd-big display" data-diary-heading={place}>{title}</h1>
      <p>{t('nextDiary.private')}</p>
      <nav className="nd-acts" aria-label={t('nextDiary.parts')}>
        {place === 'talk' ? <>
          <Button variant="secondary" size="sm" data-day-before="" disabled={day <= '0001-01-01'} onClick={() => onDay(shiftDay(day, -1))}><ChevronLeft /> {name(shiftDay(day, -1))}</Button>
          {day < today && <Button variant="secondary" size="sm" data-day-after="" onClick={() => onDay(shiftDay(day, 1))}>{name(shiftDay(day, 1))} <ChevronRight /></Button>}
        </> : place !== 'day' && (talks || inFiles) && <Button variant="secondary" size="sm" data-back-talk="" onClick={then(() => { if (talks) onDay(today); })}><ChevronLeft /> {t('nextDiary.today')}</Button>}
        <Button variant="secondary" size="sm" data-diary-calendar="" aria-current={place === 'calendar' ? 'page' : undefined} onClick={then(onCalendar)}>{t('diary.cal.calendar')}</Button>
        <Button variant="secondary" size="sm" data-journal-list="" aria-current={place === 'list' ? 'page' : undefined} onClick={then(onList)}>{t('diary.cal.list')}</Button>
        <Button variant="secondary" size="sm" data-diary-files="" aria-current={place === 'files' ? 'page' : undefined} onClick={() => goPath('diary', 'files')}>{t('diary.tab.files')}</Button>
        <Button variant="ghost" size="sm" data-diary-find="" onClick={then(onSearch)}>{t('nextDiary.search')}</Button>
      </nav>
      {inFiles && (
        <nav className="nd-acts" aria-label={t('nextDiary.files')} data-diary-files-more="">
          {sharing
            ? <Button variant="ghost" size="sm" aria-current={place === 'sharing' ? 'page' : undefined} onClick={() => goPath('diary', 'sharing')}>{t('diary.tab.sharing')}</Button>
            : <Button variant="ghost" size="sm" onClick={() => openSettingsPage('Devices')}>{t('nextDiary.access')}</Button>}
          <Button variant="ghost" size="sm" aria-current={place === 'extras' ? 'page' : undefined} onClick={() => goPath('diary', 'extras')}>{t('diary.tab.extras')}</Button>
          <Button variant="ghost" size="sm" onClick={() => openSettingsPage('Integrations')}>{t('nextDiary.where')}</Button>
        </nav>
      )}
    </div>
  </>;
}
