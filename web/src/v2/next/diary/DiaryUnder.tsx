import { useEffect, useRef } from 'react';
import { ChevronRight } from 'lucide-react';
import { Button } from '../../components/ui/button';
import type { DiaryTalk, TalkState } from '../../data/diary-talk';
import { DiaryOnThisDay } from '../../surfaces/DiaryOnThisDay';
import { useT } from '../../i18n';
import '../../i18n/diary';
import '../../i18n/nextDiary';
import './diary-next.css';

/** Under the day: its page in the editor, a summary that is missing, and the same day in earlier years, which is only read when he opens it. */
export function DiaryUnder({ day, today, talk, state, refresh, earlier: open, onEarlier: setOpen, onPage, onDay }: {
  day: string; today: string; talk: DiaryTalk; state: TalkState; refresh: number; /** "On this day" is open. */ earlier: boolean; onEarlier: (open: boolean) => void; onPage: (day: string) => void; onDay: (day: string) => void;
}) {
  const t = useT();
  const earlier = useRef<HTMLDivElement>(null);
  useEffect(() => { if (open) earlier.current?.scrollIntoView?.({ block: 'nearest' }); }, [open]);
  // The same condition as in the message's own menu (DiaryTalk.tsx, Row).
  const missing = state.turns.find((x) => x.wordsState === 'saved' && x.answerState === 'complete' && x.summaryState === 'failed');
  // Where the day has nothing but the talk there is no page to change: its entries are changed in the talk, each by its own menu.
  const page = state.turns.some((x) => x.kind === 'page');
  if (!page && !missing && day !== today) return null;
  return (
    <section className="nd-under" data-diary-under="" aria-label={t('nextDiary.under')}>
      <div className="nx-actions">
        {page && <Button className="nx-btn nx-btn-quiet" data-diary-page="" onClick={() => onPage(day)}>{t('diary.talk.editPage')}</Button>}
        {missing && <Button className="nx-btn nx-btn-quiet" data-diary-summary="" disabled={state.answering} onClick={() => talk.retry(missing.id)}>{t('diary.talk.summaryAgain')}</Button>}
        {day === today && <Button className="nx-btn nx-btn-quiet" data-diary-earlier="" aria-expanded={open} onClick={() => setOpen(!open)}>{t('diary.otd.title')} <ChevronRight className="nd-turn" data-open={open || undefined} /></Button>}
      </div>
      {open && day === today && <div ref={earlier}><DiaryOnThisDay today={today} refresh={refresh} onOpen={onDay} /></div>}
    </section>
  );
}
