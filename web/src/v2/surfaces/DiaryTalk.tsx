import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { ArrowDown, CalendarDays, Check, ChevronDown, ChevronLeft, ChevronRight, MoreHorizontal, RotateCcw } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Composer } from '../components/Composer';
import { DiaryBox } from '../next/diary/DiaryBox';
import { ReplyProse } from '../components/ReplyProse';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '../components/ui/dropdown-menu';
import { ScrollArea } from '../components/ui/scroll-area';
import { Textarea } from '../components/ui/textarea';
import { NEEDS_CHANGE, diaryTalkOf, talkDraftKey, useDiaryTalk, type DiaryTalk as Talk, type TalkState } from '../data/diary-talk';
import { useTabDraft } from '../data/diary-talk-draft';
import { CopyWords, DiaryWaiting, Discard } from './DiaryWaiting';
import { DeleteQuestion, Unfinished, canDelete, canDeleteDay } from './DiaryDelete';
import type { StorageHealth } from './DiaryStorage';
import { useTalkSwitch } from '../data/diary-talk-switch';
import { focusAfterRemoval } from '../lib/focus-return';
import { safeSession } from '../../shared/safe-storage';
import { SIGN_IN_AGAIN_EVENT } from '../../shared/account-device-state';
import { BUSY_MODEL, type Turn } from '../lib/diary-talk';
import { useRunFoot } from '../lib/run-foot';
import { localDay, shiftDay } from '../../shared/diary-data';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { useShell } from '../shell/shell-context';
import { formatLongDay, formatMonthDay, formatTime, formatWeekdayLong } from '../i18n/format';
import { useT, type V2Key } from '../i18n';
import '../i18n/common';
import '../i18n/diary';
import './diary-talk.css';

/** Said by the server and worth another word than "Not saved yet". */
const WORDS_WHY: Record<string, V2Key> = {
  notSaved: 'diary.talk.why.locked', offline: 'diary.talk.why.offline', signedOut: 'diary.talk.why.signedOut', locked: 'diary.talk.why.locked', reload: 'diary.talk.why.reload', tooLong: 'diary.talk.why.tooLong', storageLogin: 'diary.talk.why.storageLogin', storageAway: 'diary.talk.why.storageAway',
};
/** These are sent again by themselves (data/diary-talk.ts). */
const BY_ITSELF = new Set(['lost', 'offline', 'busy', 'stillBusy', 'storageAway', 'interrupted', 'companionAway']);
const ANSWER_WHY: Record<string, V2Key> = { chat_timeout: 'diary.talk.why.slow', length_cap: 'diary.talk.why.long', modelNotServed: 'diary.talk.why.model', contextFailed: 'diary.talk.why.context', busy: 'diary.talk.why.busy' };
const NEAR_END = 80;

const at = (day: string) => new Date(`${day}T12:00:00`);

/** A day of the Diary as a conversation (owner, Dec 26, 2026): his words as he wrote them, the whole answer under them, the box at the bottom; read back later it looks the same.
 *  The day's file has his words and a summary of each answer. The summary is shown here only where no whole answer is kept, and is called one. */
export function DiaryTalk({ userId, day, today, evening, offers, top, under, storage, onDay, onNewDay, onCalendar, onPage, onDeleted }: {
  userId: string; day: string; today: string;
  /** The day before, whose talk goes on in this one: shown above it for as long as the page stays open. */
  evening: string | null;
  /** Unsaved writing of other pages of the Diary, offered back. */
  offers?: ReactNode;
  /** The new front's own top, in place of the two day buttons, and what stands under the day there (next/diary). */
  top?: ReactNode;
  /** `onDeleteDay`: asks before the whole day goes; unset where nothing of it can be deleted here. */
  under?: (talk: Talk, state: TalkState, onDeleteDay?: () => void) => ReactNode;
  /** Where the Diary lies: what a deletion can't reach depends on it. */
  storage: StorageHealth;
  /** Something of the Diary was deleted: what other views have read of it is over. */
  onDeleted: () => void;
  onDay: (day: string) => void;
  /** Midnight has passed: this is today now. */
  onNewDay: (today: string, evening: string | null) => void;
  /** Calendar, older days, search. */
  onCalendar: () => void;
  /** The day's own page in the editor. */
  onPage: (day: string) => void;
}) {
  const t = useT();
  const { isMobile } = useShell();
  const { talk, state } = useDiaryTalk(userId, day);
  const draft = useTabDraft(talkDraftKey(userId, day));
  const isToday = day === today;
  const [goOn, setGoOn] = useState('');
  const writing = isToday || goOn === day || !!draft.text.trim() || state.turns.some((x) => x.wordsState === 'sending' || x.wordsState === 'unsaved');
  const yesterday = shiftDay(today, -1);
  const name = (d: string) => (d === today ? t('diary.cal.today') : d === yesterday ? t('diary.talk.yesterday') : shiftDay(today, -7) < d ? formatWeekdayLong(at(d), t.locale) : formatMonthDay(at(d), t.locale));
  const box = useRef<HTMLTextAreaElement>(null);

  // The page stays at its end while he is there: his own scrolling up leaves it, coming back to the end takes it up again.
  const view = useRef<HTMLDivElement>(null);
  const end = useRef(true), last = useRef({ top: 0, height: 0 });
  const [below, setBelow] = useState(false);
  const pin = useCallback(() => { const el = view.current; if (el && end.current) { el.scrollTop = el.scrollHeight; last.current = { top: el.scrollTop, height: el.scrollHeight }; } }, []);
  const foot = useRunFoot(pin);
  const onScroll = () => {
    const el = view.current;
    if (!el) return;
    const left = el.scrollHeight - el.scrollTop - el.clientHeight;
    if (left <= NEAR_END) end.current = true;
    else if (el.scrollTop < last.current.top - 1 && el.scrollHeight >= last.current.height) end.current = false;
    last.current = { top: el.scrollTop, height: el.scrollHeight };
    setBelow(!end.current);
  };
  useLayoutEffect(() => { end.current = true; setBelow(false); pin(); }, [day, pin]);
  useLayoutEffect(pin, [state.turns, pin]);
  // In the new front the moon behind the page has to know what scrolls (next/Sky).
  const over = !!top;
  useLayoutEffect(() => { view.current?.toggleAttribute('data-sky-scroll', over); }, [over]);

  /** Words belong to the day in which he presses send. True: the page moves on to the new day. */
  const turnOver = (words: string | null): boolean => {
    const now = localDay();
    if (!isToday || now === today) return false;
    if (words !== null && !diaryTalkOf(userId, now).send(words)) return false;
    onNewDay(now, shiftDay(now, -1) === day && talk.lastWithin(Date.now()) ? day : null);
    return true;
  };
  const send = (words: string): boolean => {
    const taken = isToday && localDay() !== today ? turnOver(words) : talk.send(words);
    if (taken) { setGone(null); end.current = true; pin(); }
    return taken;
  };
  // Back on the page the next morning: it is a new day, and what he had begun to write comes along.
  const wake = useRef(() => {});
  wake.current = () => {
    if (document.visibilityState === 'hidden' || state.answering || !isToday || localDay() === today) return;
    const next = talkDraftKey(userId, localDay());
    if (draft.text && !safeSession.get(next)) { safeSession.set(next, draft.text); draft.clear(); }
    turnOver(null);
  };
  useEffect(() => {
    const run = () => wake.current();
    document.addEventListener('visibilitychange', run); window.addEventListener('focus', run);
    return () => { document.removeEventListener('visibilitychange', run); window.removeEventListener('focus', run); };
  }, []);
  // What stands in the box is in this tab only: closing it asks first, as the day's page does.
  const typed = !!draft.text.trim();
  useEffect(() => { if (draft.text.trim()) talk.typing(); }, [draft.text, talk]);
  useEffect(() => {
    if (!typed) return;
    const warn = (e: BeforeUnloadEvent) => { e.preventDefault(); };
    window.addEventListener('beforeunload', warn);
    return () => { window.removeEventListener('beforeunload', warn); };
  }, [typed]);
  const toBox = (words: string) => { draft.setText(draft.text.trim() ? `${draft.text}\n\n${words}` : words); setGoOn(day); box.current?.focus(); };
  const deletes = useTalkSwitch().deletes === true;
  /** What he is asked about: a message, or a day of which nothing else is named. */
  const [question, setQuestion] = useState<{ day: string; turn: Turn | null } | null>(null);
  const [gone, setGone] = useState<Gone | null>(null);
  useEffect(() => { setGone(null); setQuestion(null); }, [day]);
  /** "Deleted" is said of the last one only: with the next question it goes. */
  const ask = (q: { day: string; turn: Turn | null }) => { setGone(null); setQuestion(q); };
  const deleted = (what: Gone['what'], left = false) => {
    const asked = document.querySelector('[data-delete-question]');
    setQuestion(null); setGone({ what, left }); onDeleted();
    focusAfterRemoval(asked, () => document.querySelector<HTMLElement>('[data-diary-day-title], [data-diary-heading]'));
  };
  const goneWords = gone && [t(gone.what === 'day' ? 'diary.del.goneDay' : gone.what === 'finished' ? 'diary.del.finished' : 'diary.del.gone'), gone.what === 'finished' && state.turns.length > 0 && t('diary.del.restStays'), gone.left && t('diary.del.leftOver')].filter(Boolean).join(' ');
  const about = question && diaryTalkOf(userId, question.day);
  const newest = state.turns[state.turns.length - 1];
  const said = goneWords ? goneWords : newest && state.fresh.has(newest.id) ? (newest.answerState === 'complete' ? t('diary.talk.sr.answered') : newest.wordsState === 'saved' && newest.answerState === 'running' ? t('diary.talk.saved') : '') : '';
  const heading = (
    <button type="button" className="dt-day" data-diary-day-title="" aria-label={t('diary.talk.openCalendar', { day: formatLongDay(at(day), true, t.locale) })} onClick={onCalendar}>
      <b>{name(day)} <ChevronDown aria-hidden /></b>
      <small>{formatLongDay(at(day), !day.startsWith(today.slice(0, 4)), t.locale)}</small>
    </button>
  );
  const calendar = <button type="button" className="icon-btn" data-diary-calendar="" aria-label={t('diary.talk.calendar')} title={t('diary.talk.calendar')} onClick={onCalendar}><CalendarDays className="i" strokeWidth={1.6} /></button>;
  const more = deletes && canDeleteDay(state.turns) && (
    <DropdownMenu>
      <DropdownMenuTrigger asChild><button type="button" className="icon-btn" data-day-menu="" aria-label={t('diary.del.dayMore')} title={t('diary.del.dayMore')}><MoreHorizontal className="i" strokeWidth={1.6} /></button></DropdownMenuTrigger>
      <DropdownMenuContent align="end"><DropdownMenuItem data-delete-day="" className="text-danger" onSelect={() => ask({ day, turn: null })}>{t('diary.del.dayMenu')}</DropdownMenuItem></DropdownMenuContent>
    </DropdownMenu>
  );
  const empty = !evening && state.ready && state.turns.length === 0;

  return (
    <SurfaceLayout bare runs ownHeading calm title={isMobile && !top ? heading : t('diary.title')} actions={isMobile && !top ? <>{calendar}{more}</> : undefined}>
      <section className="relative flex min-h-0 flex-1 flex-col" data-diary-talk={day} aria-label={t('diary.talk.aria', { day: formatLongDay(at(day), true, t.locale) })}>
        {!top && <h1 className="sr-only">{t('diary.title')}</h1>}
        {!isMobile && !top && <header className="dt-head">{heading}<span>{calendar}{more}</span></header>}
        <p role="status" className="sr-only">{said}</p>
        <div className="relative flex min-h-0 flex-1 flex-col">
          <ScrollArea className="run-talk flex-1" viewportRef={view} onViewportScroll={onScroll}>
            <div className="thread">
              {top ?? <nav className="dt-steps" aria-label={t('diary.talk.days')}>
                <Button variant="ghost" size="sm" data-day-before="" onClick={() => onDay(shiftDay(day, -1))}><ChevronLeft /> {name(shiftDay(day, -1))}</Button>
                {!isToday && <Button variant="ghost" size="sm" data-day-after="" onClick={() => onDay(shiftDay(day, 1))}>{name(shiftDay(day, 1))} <ChevronRight /></Button>}
              </nav>}
              {offers}
              <DiaryWaiting userId={userId} shown={evening ? [day, evening] : [day]} today={today} onOpen={onDay} />
              {state.readFailed && <div role="alert" className="dt-note"><p>{t(state.ready || state.turns.length > 0 ? 'diary.talk.readOld' : 'diary.talk.readFailed')}</p><Button size="sm" variant="outline" onClick={() => void talk.read()}>{t('common.tryAgain')}</Button></div>}
              {!state.readFailed && state.answersMissing && state.turns.length > 0 && <div role="status" className="dt-note" data-answers-missing=""><p>{t('diary.talk.answersMissing')}</p><Button size="sm" variant="outline" onClick={() => void talk.read()}>{t('common.tryAgain')}</Button></div>}
              {!state.ready && !state.readFailed && state.turns.length === 0 && <p role="status" className="dt-quiet">{t('diary.talk.opening')}</p>}
              {empty && (isToday
                ? <div className="dt-hello">{!top && <h2 className="display">{t('diary.talk.hello')}</h2>}<p>{t('diary.talk.helloMore')}</p></div>
                : <p className="dt-quiet">{t('diary.talk.nothing')}</p>)}
              {evening && <Evening day={evening} next={day} userId={userId} onPage={onPage} toBox={toBox} onGrow={pin} onDelete={deletes ? (turn) => ask({ day: evening, turn }) : undefined} onGone={deleted} />}
              {state.turns.map((turn) => <Row key={turn.id} turn={turn} fresh={state.fresh.has(turn.id)} day={day} userId={userId} talk={talk} state={state} onPage={onPage} toBox={toBox} onGrow={pin} onDelete={deletes ? (x) => ask({ day, turn: x }) : undefined} onGone={deleted} />)}
              <DayLeft talk={talk} state={state} onGone={deleted} />
              {gone && <p className="dt-quiet" data-deleted={gone.what} data-left={gone.left ? '' : undefined}>{goneWords}</p>}
              {state.deleted && <p role="status" className="dt-quiet" data-entry-gone="">{t('diary.talk.entryGone')}</p>}
              {state.ready && <Lost userId={userId} day={day} ids={state.turns.map((x) => x.id)} />}
              {under?.(talk, state, deletes && canDeleteDay(state.turns) ? () => ask({ day, turn: null }) : undefined)}
            </div>
          </ScrollArea>
          {below && (
            <div className="chat-jump pointer-events-none absolute inset-0">
              <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center px-4 max-md:justify-end">
                <Button variant="secondary" size="sm" aria-label={t('diary.talk.toEnd')} className="pointer-events-auto rounded-full shadow-raised max-md:size-11 max-md:p-0" onClick={() => { end.current = true; setBelow(false); pin(); }}><ArrowDown /><span className="max-md:sr-only">{t('diary.talk.toEnd')}</span></Button>
              </div>
            </div>
          )}
        </div>
        {question && about && <DeleteQuestion key={`${question.day}:${question.turn?.id ?? ''}`} turn={question.turn} day={question.day} talk={about} state={about.get()} storage={storage} onClose={() => setQuestion(null)} onGone={(left) => deleted(question.turn ? 'message' : 'day', left)} />}
        <div ref={foot} className="run-foot">
          <div className="dock print:hidden">
            {writing ? (
              <div>
                {state.stopFailed && <p role="alert" className="dt-quiet">{t('diary.talk.stopFailed')}</p>}
                <p className="dt-who">{t('diary.talk.who')}</p>
                {top ? <DiaryBox placeholder={isToday ? t('diary.talk.placeholder') : t('diary.talk.placeholderDay', { day: formatMonthDay(at(day), t.locale) })} draft={draft} textareaRef={box} onSend={send} streaming={state.answering} onStop={() => void talk.stop()} />
                  : <Composer exact showModel={false} placeholder={isToday ? t('diary.talk.placeholder') : t('diary.talk.placeholderDay', { day: formatMonthDay(at(day), t.locale) })} draft={draft} textareaRef={box} onSend={send} streaming={state.answering} sendWhileStreaming onStop={() => void talk.stop()} />}
              </div>
            ) : (
              <Button variant="outline" className="dt-go-on" data-diary-go-on="" onClick={() => { setGoOn(day); requestAnimationFrame(() => box.current?.focus()); }}>{t('diary.talk.goOn')}</Button>
            )}
          </div>
        </div>
      </section>
    </SurfaceLayout>
  );
}

/** The evening before, with a quiet line where the new day begins. */
function Evening({ day, next, userId, onPage, toBox, onGrow, onDelete, onGone }: { onDelete?: (turn: Turn) => void; onGone: (what: Gone['what'], left?: boolean) => void; onGrow: () => void; day: string; next: string; userId: string; onPage: (day: string) => void; toBox: (words: string) => void }) {
  const t = useT();
  const { talk, state } = useDiaryTalk(userId, day);
  return <>
    {state.turns.map((turn) => <Row key={turn.id} turn={turn} fresh={state.fresh.has(turn.id)} day={day} userId={userId} talk={talk} state={state} onPage={onPage} toBox={toBox} onGrow={onGrow} onDelete={onDelete} onGone={onGone} />)}
    <DayLeft talk={talk} state={state} onGone={onGone} />
    <p className="dt-midnight" data-midnight={next}><span>{formatLongDay(at(next), false, t.locale)}</span></p>
  </>;
}

interface Gone { what: 'message' | 'day' | 'finished'; left: boolean }

/** A whole day whose deletion was begun: said once, under what is still there of it. */
function DayLeft({ talk, state, onGone }: { talk: Talk; state: TalkState; onGone: (what: 'finished', left: boolean) => void }) {
  const left = state.turns.filter((x) => x.deleting?.day);
  return left.length ? <Unfinished talk={talk} now={left.some((x) => x.deleting!.how === 'now')} onGone={(left) => onGone('finished', left)} /> : null;
}

/** What a half-made change began from. */
const beganFrom = (turn: Turn): string => JSON.stringify([turn.words, turn.summary]);
interface Begun { me: string | null; summary: string | null; was: string | null }
const begun = (key: string): Begun | null => { const v = { me: safeSession.get(`${key}:me`), summary: safeSession.get(`${key}:summary`), was: safeSession.get(`${key}:was`) }; return v.me === null && v.summary === null ? null : v; };
/** Only what he changed himself counts: a summary that came meanwhile doesn't make it another entry. */
const stillFits = (b: Begun | null, turn: Turn): boolean => {
  if (!b?.was) return false;
  try { const [words, summary] = JSON.parse(b.was) as [string, string]; return words.trim() === turn.words.trim() && (b.summary === null || summary === turn.summary); } catch { return false; }
};
const drop = (key: string): void => { for (const part of ['me', 'summary', 'was']) safeSession.remove(`${key}:${part}`); };

/** His half-made change of an entry that is another one by now, or gone: shown, to be copied or put away. Nothing takes it away by itself. */
function SetAside({ draftKey, gone, onAway }: { draftKey: string; gone: boolean; onAway: () => void }) {
  const t = useT();
  const mine = begun(draftKey);
  if (!mine) return null;
  const words = [mine.me, mine.summary].filter((x) => x !== null).join('\n\n');
  return (
    <div role="note" className="dt-aside" data-set-aside="">
      <p>{t(gone ? 'diary.talk.asideGone' : 'diary.talk.aside')}</p>
      <div className="whitespace-pre-wrap break-words">{words}</div>
      <span className="flex flex-wrap gap-2"><CopyWords words={words} /><Button size="sm" variant="ghost" onClick={() => { drop(draftKey); onAway(); }}>{t('diary.discard')}</Button></span>
    </div>
  );
}
function Lost({ userId, day, ids }: { userId: string; day: string; ids: readonly string[] }) {
  const [, again] = useState(0);
  const prefix = `${talkDraftKey(userId, day)}:`;
  const left = new Set(safeSession.keys().filter((k) => k.startsWith(prefix)).map((k) => k.slice(prefix.length).split(':')[0]!).filter((id) => !ids.includes(id)));
  return <>{[...left].map((id) => <SetAside key={id} draftKey={prefix + id} gone onAway={() => again((n) => n + 1)} />)}</>;
}

/** How many messages wait with this one, if it is the newest of them; what is being read already doesn't count. */
function waits(turns: readonly Turn[], turn: Turn): number {
  // What stands before the one that is being answered is read with it.
  const all = turns.slice(turns.map((x) => x.answerState).lastIndexOf('running') + 1).filter((x) => x.answerState === 'waiting' && !x.lead && !x.deleting);
  return all.at(-1) === turn && !turns.slice(turns.indexOf(turn)).some((x) => x.answerState === 'failed') ? all.length : 0;
}

/** The next message says it for both: both were stopped, or both lost their answer with a deleted one. */
function saidNext(turns: readonly Turn[], turn: Turn): boolean {
  const next = turns[turns.indexOf(turn) + 1];
  return !!next && !next.deleting && ((turn.answerState === 'stopped' && next.answerState === 'stopped') || (turn.answerCode === 'answerDeleted' && next.answerCode === 'answerDeleted'));
}

function Row({ turn, fresh, day, userId, talk, state, onPage, toBox, onGrow, onDelete, onGone }: { /** Unset: this server can't. */ onDelete?: (turn: Turn) => void; onGone: (what: 'message') => void; onGrow: () => void; turn: Turn; fresh: boolean; day: string; userId: string; talk: Talk; state: TalkState; onPage: (day: string) => void; toBox: (words: string) => void }) {
  const t = useT();
  // A change he had begun is still open after a reload, as long as the entry is the same. Otherwise it is shown beside it.
  const draftKey = `${talkDraftKey(userId, day)}:${turn.id}`;
  const [editing, setEditing] = useState(() => !!turn.block && stillFits(begun(draftKey), turn));
  const [, again] = useState(0);
  if (editing) return <Edit turn={turn} draftKey={draftKey} talk={talk} token={state.token} onClose={() => setEditing(false)} />;
  const wrote = turn.time ? new Date(`${turn.added ?? day}T${turn.time.padStart(5, '0')}:00`) : null;
  const clock = wrote && formatTime(wrote, t.locale);
  const time = [turn.added ? t('diary.talk.added', { when: [formatLongDay(at(turn.added), turn.added.slice(0, 4) !== day.slice(0, 4), t.locale), clock].filter(Boolean).join(', ') }) : clock, turn.topic].filter(Boolean).join(' · ');
  const mine = state.live === turn.id;
  const safe = turn.wordsState === 'saved' || turn.wordsState === 'queued';
  const aside = begun(draftKey);
  const change = turn.deleting ? null : turn.kind === 'page' ? () => onPage(day) : turn.block && !mine && !aside ? () => setEditing(true) : null;
  return (
    <>
      <div className="group ml-auto flex max-w-4/5 min-w-0 flex-col items-end gap-1" data-role="user" data-turn={turn.id} data-words={turn.wordsState}>
        {/* Plain text on purpose: what he typed, sign by sign. */}
        <div dir="auto" className="msg-u forced-outline whitespace-pre-wrap break-words">{turn.words}</div>
        <div className="dt-under">
          {time && <time data-turn-time="">{time}</time>}
          {turn.wordsState === 'saved' ? fresh && <span data-saved=""><Check aria-hidden /> {t('diary.talk.saved')}</span>
            : turn.wordsState === 'queued' ? <span>{t('diary.talk.queued')}</span>
            : turn.wordsState === 'sending' ? <span role="status">{t('diary.talk.saving')}</span> : null}
          <DropdownMenu>
            <DropdownMenuTrigger asChild><Button variant="ghost" size="icon-sm" data-turn-menu="" aria-label={t('diary.talk.more')}><MoreHorizontal /></Button></DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {change && <DropdownMenuItem onSelect={change}>{t(turn.kind === 'page' ? 'diary.talk.editPage' : 'common.edit')}</DropdownMenuItem>}
              {turn.wordsState === 'saved' && turn.answerState === 'complete' && turn.summaryState === 'failed' && <DropdownMenuItem disabled={state.answering} data-summary-again="" onSelect={() => talk.retry(turn.id)}>{t('diary.talk.summaryAgain')}</DropdownMenuItem>}
              <DropdownMenuItem onSelect={() => { navigator.clipboard?.writeText(turn.words).catch(() => {}); }}>{t('common.copy')}</DropdownMenuItem>
              {onDelete && canDelete(turn) && <DropdownMenuItem data-delete-message="" className="text-danger" onSelect={() => onDelete(turn)}>{t('diary.del.menu')}</DropdownMenuItem>}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        {aside && <SetAside draftKey={draftKey} gone={false} onAway={() => again((n) => n + 1)} />}
        {turn.deleting && !turn.deleting.day && <Unfinished id={turn.id} talk={talk} now={turn.deleting.how === 'now'} onGone={() => onGone('message')} />}
        {turn.wordsState === 'unsaved' && !turn.deleting && <NotSaved day={day} words={turn.words} keeps={state.keeps} token={state.token} onAway={turn.recorded ? undefined : () => talk.putAway(turn.id)} code={turn.wordsCode ?? 'lost'} onAgain={() => talk.retry(turn.id)} onBack={() => { const words = talk.takeBack(turn.id); if (words !== null) toBox(words); }} />}
      </div>
      {/* An answer that is there stays in view, also when the words turn out not to be saved. */}
      {turn.kind === 'talk' && !safe && !turn.deleting && turn.answer.trim() && turn.answerState === 'complete' && <div className="msg-a min-w-0" data-role="assistant"><ReplyProse text={turn.answer} live={false} /></div>}
      {turn.kind === 'talk' && safe && !turn.deleting && <Answer turn={turn} waits={waits(state.turns, turn)} more={saidNext(state.turns, turn)} mine={mine} busy={state.answering} token={state.token} unknown={state.answersMissing && !turn.recorded} onGrow={onGrow} onAgain={() => talk.retry(turn.id)} />}
    </>
  );
}

function NotSaved({ code, day, words, keeps, token, onAgain, onBack, onAway }: { code: string; day: string; words: string; keeps: boolean; token: TalkState['token']; /** Unset: the server has a record of it, and it would come back. */ onAway?: () => void; onAgain: () => void; onBack: () => void }) {
  const t = useT();
  if (code === 'busy') return <p role="status" className="dt-quiet" data-not-saved={code}>{t('diary.talk.why.moment')}</p>;
  return (
    <div role="alert" className="dt-note" data-not-saved={code}>
      <p>{t(code === 'reload' && token === 'signIn' ? 'diary.talk.why.signInAgain' : code === 'reload' && !keeps ? 'diary.talk.why.reloadCopy' : WORDS_WHY[code] ?? (BY_ITSELF.has(code) ? 'diary.talk.notYet' : 'diary.talk.notSaved'))}</p>
      <span className="flex flex-wrap gap-2">
        {code === 'reload' && (token === 'signIn' || !keeps) && <CopyWords words={words} />}
        {code === 'reload' ? <NewToken token={token} /> : code !== 'tooLong' && <Button size="sm" variant="outline" onClick={onAgain}><RotateCcw /> {t('common.tryAgain')}</Button>}
        {NEEDS_CHANGE.has(code) && <Button size="sm" variant="ghost" onClick={onBack}>{t('diary.talk.toBox')}</Button>}
        {/* Only where the server has said no: of the others it may have the words, and nothing here could take those back. */}
        {!BY_ITSELF.has(code) && code !== 'signedOut' && onAway && <Discard day={day} onYes={onAway} />}
      </span>
    </div>
  );
}

/** The way to a token the server takes: a loaded page, or, when that didn't help, a new sign-in. His words wait in this tab for the same account meanwhile. */
function NewToken({ token }: { token: TalkState['token'] }) {
  const t = useT();
  return token === 'signIn'
    ? <Button size="sm" variant="outline" onClick={() => window.dispatchEvent(new Event(SIGN_IN_AGAIN_EVENT))}>{t('diary.talk.signInAgain')}</Button>
    : <Button size="sm" variant="outline" onClick={() => window.location.reload()}><RotateCcw /> {t('diary.tr.reload')}</Button>;
}

function Answer({ turn, waits, more, mine, busy, token, unknown, onGrow, onAgain }: { turn: Turn; /** How many messages wait, said once, under the newest of them. */ waits: number; /** The next message says it for both (saidNext). */ more: boolean; mine: boolean; busy: boolean; token: TalkState['token']; unknown: boolean; onGrow: () => void; onAgain: () => void }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const id = useId();
  useLayoutEffect(() => { if (open) onGrow(); }, [open, onGrow]);
  const again = token ? <><p>{t(token === 'signIn' ? 'diary.talk.why.answerSignIn' : 'diary.talk.why.answerReload')}</p><NewToken token={token} /></> : <Button size="sm" variant="outline" disabled={busy && !mine} onClick={onAgain}><RotateCcw /> {t('common.tryAgain')}</Button>;
  const { answerState: s } = turn;
  if (s === 'with') return null; // it stands under the later message
  if (turn.answerCode === 'answerDeleted' && more) return null; // said once, under the last of them
  if (s === 'waiting') return waits ? <div className="msg-a min-w-0" data-mail={waits}><p role="status" className="dt-quiet">{t.plural('diary.talk.waits', waits)}</p></div> : null;
  const running = s === 'running';
  const whole = !!turn.answer.trim() && s !== 'none' && s !== 'failed' && !(s === 'partial' && turn.summary.trim());
  if (!whole && turn.summary.trim()) {
    return <div className="msg-a dt-summary" data-role="assistant" data-summary=""><small>{t(unknown ? 'diary.talk.summaryInstead' : 'diary.talk.summary')}</small><ReplyProse text={turn.summary} live={false} /></div>;
  }
  // Nothing is said about an answer where nobody can ask for one any more (an old entry), or nobody knows whether there is one.
  if (s === 'none' && (turn.old || unknown || turn.id.startsWith('entry-'))) return null;
  return (
    <div className="msg-a flex min-w-0 flex-col gap-2" data-role="assistant" data-streaming={running && mine ? 'true' : undefined} data-answer={s}>
      {(whole || (s === 'failed' && turn.answer.trim())) && <ReplyProse text={turn.answer} live={running} />}
      {running && !turn.answer.trim() && (turn.answerCode === BUSY_MODEL
        ? <p role="status" className="dt-quiet" data-model-busy="">{t('diary.talk.modelBusy')}</p>
        : <p role="status" className="dt-quiet motion-safe:animate-pulse">{t('diary.talk.thinking')}</p>)}
      {turn.shortened && <p className="dt-quiet">{t('diary.talk.shortened')}</p>}
      {(s === 'failed' || s === 'none') && (
        <div className="dt-note" data-no-answer={turn.answerCode ?? ''}>
          <p>{turn.answerCode === 'answerDeleted' ? t('diary.del.answerGone') : turn.answerCode === BUSY_MODEL ? t(turn.wordsState === 'queued' ? 'diary.talk.modelBusyAllQueued' : 'diary.talk.modelBusyAll') : <>{t(turn.wordsState === 'queued' ? 'diary.talk.noAnswerQueued' : 'diary.talk.noAnswer')}{(ANSWER_WHY[turn.answerReason ?? ''] ?? ANSWER_WHY[turn.answerCode ?? '']) && <> {t(ANSWER_WHY[turn.answerReason ?? ''] ?? ANSWER_WHY[turn.answerCode ?? '']!)}</>}</>}{turn.again && <> {t('diary.talk.byItself')}</>}</p>
          {again}
        </div>
      )}
      {s === 'stopped' && !more && <div className="dt-note" data-stopped=""><p>{t('diary.talk.stopped')}</p>{again}</div>}
      {s === 'complete' && (turn.summaryState === 'running' ? <p className="dt-quiet" role="status">{t('diary.talk.summing')}</p>
        : turn.summaryState === 'saved' && turn.summary.trim() ? (
          <div className="flex flex-col gap-1">
            <button type="button" className="dt-fold" data-summary-fold="" aria-expanded={open} aria-controls={id} title={t('diary.talk.savedSummary')} onClick={() => setOpen(!open)}><Check aria-hidden /> {t('diary.talk.summarySaved')} <ChevronRight aria-hidden data-open={open ? '' : undefined} /></button>
            {open && <div id={id} className="dt-summary"><ReplyProse text={turn.summary} live={false} /></div>}
          </div>
        ) : turn.summaryState === 'failed' ? <p className="dt-quiet" data-summary-failed="">{t('diary.talk.summaryFailed')}</p> : null)}
    </div>
  );
}

/** One entry, changed in its place: his words and, if there is one, the summary under them. Nothing is written over a version he hasn't seen. */
function Edit({ turn: now, draftKey: key, talk, token, onClose }: { turn: Turn; draftKey: string; talk: Talk; token: TalkState['token']; onClose: () => void }) {
  const t = useT();
  // What he began from, not what has come since.
  const [{ turn, draftKey }] = useState({ turn: now, draftKey: key });
  const me = useTabDraft(`${draftKey}:me`, turn.words), summary = useTabDraft(`${draftKey}:summary`, turn.summary);
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<'conflict' | 'failed' | 'unsure' | 'later' | null>(null);
  const done = () => { me.clear(); summary.clear(); drop(draftKey); onClose(); };
  const from = beganFrom(turn);
  useEffect(() => { if (begun(draftKey)) safeSession.set(`${draftKey}:was`, from); else safeSession.remove(`${draftKey}:was`); }, [draftKey, from, me.text, summary.text]);
  const save = async () => {
    setBusy(true); setWhy(null);
    const said = await talk.edit(turn, me.text, summary.text);
    setBusy(false);
    if (said === 'saved') done(); else setWhy(said);
  };
  return (
    <div className="ml-auto flex w-full max-w-4/5 max-md:max-w-full flex-col gap-3 rounded-lg bg-elevated p-3" data-turn-edit={turn.id}>
      <Textarea value={me.text} readOnly={busy || why === 'later'} onChange={(e) => me.setText(e.target.value)} aria-label={t('diary.talk.editWords')} autoFocus rows={3} />
      {turn.summary.trim() && <label className="flex flex-col gap-1 text-xs text-fg-subtle">{t('diary.talk.summary')}<Textarea value={summary.text} readOnly={busy || why === 'later'} onChange={(e) => summary.setText(e.target.value)} rows={2} /></label>}
      {why && <p role="alert" className="text-sm text-danger">{t(why === 'conflict' ? 'diary.talk.editConflict' : why === 'unsure' ? 'diary.talk.editUnsure' : why === 'later' ? 'diary.talk.editLater' : 'diary.talk.editFailed')}{why === 'failed' && token && <> {t(token === 'signIn' ? 'diary.talk.why.answerSignIn' : 'diary.talk.why.answerReload')}</>}</p>}
      <div className="flex flex-wrap justify-end gap-2">
        <Button size="sm" variant="ghost" disabled={busy} onClick={done}>{t(why === 'later' ? 'common.close' : 'common.cancel')}</Button>
        <Button size="sm" variant="brand" disabled={busy || why === 'later' || !me.text.trim() || (me.text === turn.words && summary.text === turn.summary)} onClick={() => void save()}>{busy ? t('common.saving') : t('common.save')}</Button>
      </div>
    </div>
  );
}
