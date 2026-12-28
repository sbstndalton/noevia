// What stands under a message of the Diary while it waits for Novie. A file of its own: it is fetched only when something waits, so nobody who doesn't talk with her
// loads her part. Her lock and her questions are those of "Our talk" (data/novie-tab.ts).
import { useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react';
import { KeyRound, RotateCcw, Square } from 'lucide-react';
import { NovieAsk, WHY } from '../components/NovieAsk';
import { Button } from '../components/ui/button';
import type { DiaryTalk as Talk } from '../data/diary-talk';
import { FIVE_MINUTES, novieTabOf, type Code } from '../data/novie-tab';
import type { Turn } from '../lib/diary-talk';
import { formatTime } from '../i18n/format';
import { useT, type V2Key } from '../i18n';
import '../i18n/common';
import '../i18n/diary';
import '../i18n/novie';

/** Why she hasn't answered yet, and that nothing is lost by it. */
const HERS_WAITS: Record<string, V2Key> = { behind: 'diary.talk.novie.behind', kept: 'diary.talk.novie.kept', again: 'diary.talk.novie.again', approval: 'diary.talk.novie.approval', locked: 'diary.talk.novie.locked', sendAgain: 'diary.talk.novie.sendAgain' };

/** She has it or will get it: why it isn't answered yet, what he can do, and Stop at the message itself, so that the box stays free. */
export function HersWaits({ turn, userId, talk, onGrow }: { turn: Turn; userId: string; talk: Talk; /** This part became taller or shorter: a page that stood at its end goes back there. */ onGrow: () => void }) {
  const t = useT();
  // It is fetched after the message was drawn, and a line in her question comes and goes: without this the end of the page would lie behind the box.
  const root = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    onGrow();
    if (!root.current || typeof ResizeObserver === 'undefined') return undefined;
    const sizes = new ResizeObserver(onGrow); sizes.observe(root.current);
    return () => sizes.disconnect();
  }, [onGrow]);
  const tab = useMemo(() => novieTabOf(userId), [userId]);
  const her = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<Code | null>(null);
  const { card, answerCode: code } = turn;
  const now = useRef(card); now.current = card;
  const ends = useMemo(() => (card ? Math.min(Date.parse(card.expires), Date.now() + FIVE_MINUTES) : 0), [card?.expires]); // eslint-disable-line react-hooks/exhaustive-deps
  const act = async (run: () => Promise<Code | null | void>) => { setBusy(true); setWhy(null); try { setWhy(await run() ?? null); } finally { setBusy(false); } };
  const decide = (choice: 'once' | 'deny') => { const asked = card; if (asked) void act(async () => { const said = await tab.decide(asked, choice, () => now.current?.request === asked.request && now.current.generation === asked.generation); talk.wake(); return said; }); };
  const unlock = () => void act(async () => { await tab.unlock(); if (tab.snapshot().at === 'open') { talk.wake(); return null; } return tab.snapshot().unlockWhy; });
  const time = turn.until ? formatTime(new Date(turn.until), t.locale) : null;
  return (
    <div ref={root} className="flex flex-col gap-2" data-novie-waits={code ?? ''}>
      {card
        ? <NovieAsk key={`${card.request} ${card.generation}`} card={card} ends={ends} busy={busy} why={why} onAllow={() => decide('once')} onDeny={() => decide('deny')} />
        : <p role="status" className="dt-quiet">{code === 'asleep' ? (time ? t('diary.talk.novie.asleepUntil', { time }) : t('diary.talk.novie.asleep')) : t(HERS_WAITS[code ?? ''] ?? 'diary.talk.novie.kept')}</p>}
      <span className="flex flex-wrap gap-2">
        {code === 'locked' && <Button size="sm" variant="secondary" data-diary-unlock="" disabled={busy || her.unlocking} onClick={unlock}><KeyRound /> {t(her.unlocking ? 'novie.lock.waiting' : 'novie.lock.button')}</Button>}
        {code === 'sendAgain' && <Button size="sm" variant="outline" onClick={() => talk.retry(turn.id)}><RotateCcw /> {t('common.tryAgain')}</Button>}
        <Button size="sm" variant="ghost" data-take-back="" disabled={busy} onClick={() => void act(() => talk.stop(turn.id))}><Square /> {t('diary.talk.novie.takeBack')}</Button>
      </span>
      {why && !card && <p role="alert" className="text-sm text-danger">{t(WHY[why])}</p>}
    </div>
  );
}

const OUTCOME: Partial<Record<string, V2Key>> = { deny: 'novie.over.deny', expired: 'diary.talk.novie.expired', stopped: 'novie.over.stopped' };
/** What became of her question, where it is worth a word. */
export function HersOutcome({ outcome }: { outcome: string }) {
  const t = useT();
  const says = OUTCOME[outcome];
  return says ? <p className="dt-quiet" data-novie-outcome={outcome}>{t(says)}</p> : null;
}
