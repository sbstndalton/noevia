import { useEffect, useState } from 'react';
import { talkApi } from '../../data/diary-talk-api';
import { readDay } from '../../lib/diary-talk';
import { onDiaryDay } from './open';
import { useT } from '../../i18n';
import '../../i18n/diary';
import './diary-next.css';

/** One line for a day: the newest summary that stands in it, else the last thing he wrote. Empty: nothing stands there. */
export function lineOf(text: string): string {
  const newestFirst = readDay(text).reverse(), one = newestFirst.find((x) => x.summary.trim())?.summary ?? newestFirst.find((x) => x.words.trim())?.words ?? '';
  return one.replace(/\s+/g, ' ').trim().slice(0, 240);
}

/** Yesterday in one line, over today's talk: read from the Diary's own file, shown on the Diary's page only, and nowhere kept. Without anything there, or while it can't be read, there is no card. */
export function YesterdayCard({ day, onOpen }: { day: string; onOpen: (day: string) => void }) {
  const t = useT();
  const [line, setLine] = useState('');
  useEffect(() => {
    let live = true;
    const read = () => { talkApi.text(day).then((text) => { if (live) setLine(lineOf(text)); }, () => { if (live) setLine(''); }); };
    read();
    const end = onDiaryDay((d) => { if (d === day) read(); });
    return () => { live = false; end(); };
  }, [day]);
  if (!line) return null;
  return (
    <button type="button" className="nx-card nd-yesterday" data-diary-yesterday="" onClick={() => onOpen(day)}>
      <b>{t('diary.talk.yesterday')}</b><small dir="auto">{line}</small>
    </button>
  );
}
