// His tasks for Novie: the list, and one task with the whole of its talk. Everything that is said here comes from the server by way of data/novie-tasks.ts; this file works out nothing:
// no state, no count, no order inside a group. The order of a row and of the page follows OpenDuet's `task-card` and `task-sheet` (CopilotKit/OpenDuet, MIT licence, (c) CopilotKit; see
// THIRD_PARTY_NOTICES.md); the code is ours. The two parts draw no bar, no head and no menu; OurTasks.tsx puts them into today's page.
import { useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from 'react';
import { ArrowUp, Check, ChevronRight, CircleCheck, Square } from 'lucide-react';
import { Chip } from '../next/tasks/Chip';
import { TaskTalkFiles } from '../next/tasks/files';
import { HerButton } from '../components/HerButton';
import { Textarea } from '../components/ui/textarea';
import { SessionContext } from '../data/session';
import { asksNow, asText, findTasks, FOLDED, groupOf, groupTasks, useTasksOf, type NovieTasksStore, type Task, type TaskLine, type TaskRow, type TasksState, type TaskState } from '../data/novie-tasks';
import { useNovieTab, type NovieState, type NovieTab } from '../data/novie-tab';
import { goPath } from '../shell/routes';
import { TASKS_SUB } from '../shell/nav-tasks';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { showDirectionControls } from '../../shared/visible-controls';
import { activeLocale, useT, type Translate } from '../i18n';
import { formatLasting, formatMonthDay, formatTime } from '../i18n/format';
import { Ask } from './NovieChat';
import { NovieRichText } from './NovieCards';
import { NovieMadeCards, NovieMadeOpen } from './NovieMade';
import { NovieScreenCard } from './NovieScreenCard';
import { CARD_LANG, novieMessagePlainText } from '../lib/novie-cards';
import '../i18n/common';
import '../i18n/nextTasks';
import '../i18n/novie';
import './novie-tasks.css';

/** The task he has just opened himself: only then the focus goes to its title. A page that opens by itself takes no words from under his hands. */
let opening: string | null = null;
export const openTask = (id: string): void => { opening = id; goPath('agents', TASKS_SUB, id); };
export const openTasks = (): void => goPath('agents', TASKS_SUB);

/** Filled signs, each beside a word that says the same: ? needs him, a tick is ready, ! failed, a disc that fills up works, everything else is a small dot. */
const TONE: Partial<Record<TaskState, string>> = { needs_you: 'asks', ready: 'good', failed: 'bad', working: 'runs' };
/** Only what really runs turns, and only for somebody who hasn't asked for less motion (novie-tasks.css). */
function Sign({ state, still = false }: { state: TaskState; still?: boolean }) {
  const runs = state === 'working' && !still;
  return <span aria-hidden className="nk-sign" data-sign={state === 'working' && still ? undefined : TONE[state]} data-turns={runs ? '' : undefined}>{state === 'needs_you' ? '?' : state === 'failed' ? '!' : state === 'ready' ? <Check strokeWidth={3} /> : null}</span>;
}

/** How long something has been so, in the units of the language: "4 min", "3 h", "2 days". */
export function lasts(since: number, now: number, locale = activeLocale()): string {
  const min = Math.max(0, Math.floor((now - since) / 60_000)), [n, unit] = min < 60 ? [min, 'minute'] : min < 60 * 24 ? [Math.floor(min / 60), 'hour'] : [Math.floor(min / 1440), 'day'];
  return formatLasting(n as number, unit as 'minute' | 'hour' | 'day', locale);
}
/** Under a minute nobody needs a number. */
const aMinute = (since: number, now: number): boolean => now - since >= 60_000;
/** The server's time, a little newer every few seconds. */
export function useClock(clock: () => number): number {
  const [now, setNow] = useState(clock);
  useEffect(() => { const every = window.setInterval(() => setNow(clock()), 10_000); return () => window.clearInterval(every); }, [clock]);
  return now;
}
/** How it stands, in words. Out of reach there is no clock: nobody knows how long it goes on. */
export function standing(r: TaskRow, now: number | null, t: Translate): string {
  if (r.stopping) return t('novie.task.stopping');
  if (r.state === 'working' && now !== null && aMinute(r.since, now)) return t('novie.task.workingFor', { time: lasts(r.since, now) });
  return t(`novie.task.s.${r.state}`);
}
const REASONS = { busy: 'novie.task.r.busy', behind: 'novie.task.r.behind', helpers: 'novie.task.r.helpers', asleep: 'novie.task.r.asleep', kept: 'novie.task.r.kept', limit: 'novie.task.r.limit', model: 'novie.task.r.model', too_long: 'novie.task.r.tooLong', not_sent: 'novie.task.r.notSent', approval: 'novie.task.r.approval', no_words: 'novie.task.r.noWords' } as const;
/** What his Stop did to her helpers. How many it ended is a fact and stays; whether one still works is said only while it is known, and that none does only when her door has said exactly that. It is said of helpers alone: a command she started may go on, and her door doesn't count those. None ended and none left: nothing is said, he may never have known of one. */
function helped(r: TaskRow, t: Translate, known: boolean): (string | false)[] {
  if (!r.helpers) return [known && r.why === 'helpers' && t('novie.task.r.helperGoesOn')];
  const { ended, left } = r.helpers;
  return [ended !== null && ended > 0 && t.plural('novie.task.r.helpersEnded', ended), left === 0 ? ended !== 0 && t('novie.task.r.noHelperWorks') : known && (left === null ? t('novie.task.r.helpersUnknown') : t.plural('novie.task.r.helpersLeft', left))];
}
/** Why it stands so, where there is more to say than the state. */
export function reason(r: TaskRow, t: Translate, /** Out of reach nobody knows what goes on right now. */ known = true): string | null {
  if (r.state === 'unclear') return t('novie.task.r.unclear');
  if (r.state === 'put_off' && r.since) {
    const at = new Date(r.since), time = formatTime(at);
    return at.toDateString() === new Date().toDateString() ? t('novie.task.r.putOffAt', { time }) : t('novie.task.r.putOffOn', { day: formatMonthDay(at), time });
  }
  // A Stop takes nothing back that had already run, and nobody here knows whether it had.
  // Nor does it end a helper she had sent out. The server says that only while it is known.
  if (r.state === 'stopped') {
    const at = r.allowed ? new Date(r.allowed) : null, time = at ? formatTime(at) : '';
    const ran = at && (at.toDateString() === new Date().toDateString() ? t('novie.task.r.allowed', { time }) : t('novie.task.r.allowedOn', { day: formatMonthDay(at), time }));
    return [...helped(r, t, known), ran].filter(Boolean).join(' ') || null;
  }
  return r.why && Object.hasOwn(REASONS, r.why) ? t(REASONS[r.why as keyof typeof REASONS]) : null;
}
/** The next concrete thing about it, under its name: her question whole, else her not-now words, else why it stands so, else the beginning of what she said. */
export const nextOf = (r: TaskRow, t: Translate, known = true): string | null => (asksNow(r) ? r.question ?? t('novie.task.asksInTalk') : r.state === 'put_off' ? r.putOff ?? r.result : reason(r, t, known) ?? (r.state === 'ready' || r.state === 'done' ? r.result : null));
export const plain = (words: string): string => showDirectionControls(words);

/** What he sees of tasks: her tab (it knows whether she is open, and asks her door), and the store of the tasks in it. */
export function useHers(given?: NovieTab): { tab: NovieTab; her: NovieState; open: boolean; store: NovieTasksStore; state: TasksState } {
  const user = useContext(SessionContext)?.user, [her, tab] = useNovieTab(user?.id ?? '', given), state = useTasksOf(tab.tasks);
  return { tab, her, open: her.at === 'open' || her.at === 'unreachable', store: tab.tasks, state };
}

/** Where he was in the list when he opened a task: the way back leads there. It lives as long as the page. */
let left: { top: number; task: string } | null = null;

export function NovieTasks({ tab: given }: { tab?: NovieTab }) {
  const t = useT(), { tab, open, store, state } = useHers(given), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock);
  const [words, setWords] = useState(''), [unfolded, setUnfolded] = useState<ReadonlySet<string>>(new Set()), scroll = useRef<HTMLDivElement>(null);
  const shown = open && state.on, { list, lost } = state;
  useEffect(() => (shown ? store.watch() : undefined), [shown, store]);
  const rows = useMemo(() => findTasks(list?.rows ?? [], words, activeLocale()), [list, words]), groups = useMemo(() => groupTasks(rows), [rows]);
  // Back from a task: the same place, with the focus on its row.
  const ready = !!list;
  useLayoutEffect(() => {
    if (!ready || !left || !scroll.current) return;
    const { top, task } = left, row = scroll.current.querySelector<HTMLElement>(`[data-task="${task}"]`);
    left = null;
    scroll.current.scrollTop = top;
    row?.focus({ preventScroll: true });
  }, [ready]);
  if (!shown) return null;
  if (!list && lost) return <section className="nk" data-novie-tasks="lost" aria-label={t('novie.task.list')}><Unreached unloaded={state.unloaded} again={() => tab.open()} /></section>;
  const go = (task: string) => { left = { top: scroll.current?.scrollTop ?? 0, task }; openTask(task); };
  return (
    <section className="nk" data-novie-tasks={lost ? 'lost' : 'here'} aria-label={t('novie.task.list')}>
      <h1 className="sr-only">{t('novie.task.list')}</h1>
      <div ref={scroll} className="nk-scroll run-scroll">
        <div className="nk-col">
          {!!list?.rows.length && <input type="search" className="nk-search" data-task-search="" value={words} placeholder={t('novie.task.search')} aria-label={t('novie.task.search')} onChange={(e) => setWords(e.target.value)} />}
          <Known state={state} />
          {!list && <p role="status" className="nk-says">{t('common.loading')}</p>}
          {list && !lost && !list.rows.length && <p className="nk-says" data-task-none="">{t('novie.task.none')}</p>}
          {list && !!list.rows.length && <p role="status" className={rows.length ? 'sr-only' : 'nk-says'}>{rows.length ? '' : t('novie.task.noneFound')}</p>}
          {groups.map(({ group, rows: some }) => {
            // Looking for something opens what is folded: it may be in there.
            const folds = FOLDED.has(group), out = !folds || !!words.trim() || unfolded.has(group), name = t(`novie.task.g.${group}`), head = <>{name} <span className="nk-n">{some.length}</span></>;
            return (
              <section key={group} aria-label={name} data-task-group={group}>
                <h2 className="nk-group">{folds
                  ? <HerButton kind="text" icon={<ChevronRight />} aria-expanded={out} onClick={() => setUnfolded((was) => { const next = new Set(was); if (!next.delete(group)) next.add(group); return next; })}>{head}</HerButton>
                  : head}</h2>
                {out && <ul>{some.map((r) => <li key={r.task}><Row row={r} now={lost ? null : now} onOpen={go} /></li>)}</ul>}
              </section>
            );
          })}
        </div>
      </div>
      <TaskBox store={store} state={state} name="" placeholder={t('novie.task.add')} busy={store.busy('add')} send={(text) => store.add(text)} />
    </section>
  );
}

/** Out of reach: what is here is the last that was known, and when that was. */
export function Known({ state: { lost, unloaded, list } }: { state: TasksState }) {
  const t = useT();
  return <p role="status" className="nk-says nk-lost" data-task-lost={lost ? '' : undefined}>{lost && list && t(unloaded ? 'novie.task.unloadedOld' : 'novie.task.lost', { time: formatTime(new Date(list.at)) })}</p>;
}
/** She can't be reached, and nothing of it has ever been here: that is all there is to say. It is never "no tasks". */
export function Unreached({ unloaded, again }: { unloaded: boolean; again: () => Promise<unknown> }) {
  const t = useT(), [busy, setBusy] = useState(false);
  return (
    <div className="nk-col nk-unreached" data-task-unreached="">
      <p role="alert" className="nk-says">{t(unloaded ? 'novie.task.unloaded' : 'novie.task.reach')}</p>
      <HerButton kind="pill" disabled={busy} onClick={() => { setBusy(true); void again().finally(() => setBusy(false)); }}>{t('common.tryAgain')}</HerButton>
    </div>
  );
}

function Row({ row, now, onOpen }: { row: TaskRow; now: number | null; onOpen: (task: string) => void }) {
  const t = useT(), next = nextOf(row, t, now !== null), runs = row.state === 'working';
  // In a group of its own name the state would only be said twice; a screen reader hears it with the row.
  const more = runs || groupOf(row.state) !== row.state ? standing(row, now, t) : null;
  return (
    <button type="button" data-row="" className="nk-row" data-task={row.task} data-state={row.state} onClick={() => onOpen(row.task)}>
      <Sign state={row.state} still={now === null} />
      <span className="nk-what">
        <span className="nk-first"><span className="nk-title" dir="auto">{plain(row.title)}</span>{now !== null && !runs && <span className="nk-age">{aMinute(row.updated, now) ? lasts(row.updated, now) : t('novie.thing.justNow')}</span>}</span>
        <span className="sr-only">, {standing(row, now, t)}. </span>
        {next && <span className="nk-next" dir="auto" data-whole={asksNow(row) ? '' : undefined}>{plain(next)}</span>}
        {more && <span className="nk-whose">{more}</span>}
      </span>
    </button>
  );
}

/** One task: his words, how it stands, her question if she asks one, and the whole of its talk. */
export function NovieTask({ id, tab: given }: { id: string; tab?: NovieTab }) {
  const t = useT(), { tab, her, open, store, state } = useHers(given), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock);
  const shown = open && state.on, one = state.tasks[id], it = one?.it ?? null, title = useRef<HTMLHeadingElement>(null);
  useEffect(() => (shown ? store.watch(id) : undefined), [shown, store, id]);
  const here = !!it;
  useEffect(() => { if (here && opening === id) { opening = null; title.current?.focus({ preventScroll: true }); } }, [here, id]);
  if (!shown) return null;
  if (!it) {
    const how = state.lost ? 'lost' : one?.how ?? 'loading';
    return (
      <section className="nk" data-novie-task={how} aria-label={t('novie.task.list')}>
        <div className="nk-scroll run-scroll"><div className="nk-col">
          {how === 'lost' ? <Unreached unloaded={state.unloaded || (!state.lost && her.at === 'open')} again={async () => { await tab.open(); await store.read(id); }} /> : <p role={how === 'loading' ? 'status' : 'alert'} className="nk-says">{t(how === 'gone' ? 'novie.task.why.gone' : 'common.loading')}</p>}
          {how === 'gone' && <HerButton kind="go" onClick={openTasks}>{t('novie.task.toList')}</HerButton>}
        </div></div>
      </section>
    );
  }
  const queued = state.line?.rows.some((r) => r.task === id && r.fits) ?? false;
  const at = state.lost || one!.how === 'lost' ? null : now, asks = !queued && asksNow(it), says = reason(it, t, at !== null), busy = it.why !== 'helpers' && (it.state === 'waiting' || it.state === 'working' || it.state === 'checking');
  const going = (act: 'stop' | 'done' | 'retry') => store.busy(act, id);
  return (
    <section className="nk" data-novie-task="here" data-state={it.state} aria-label={plain(it.title)}>
      <NovieMadeOpen store={tab.made} />
      <div className="nk-scroll run-scroll">
        <div className="nk-col nk-one">
          <h1 ref={title} tabIndex={-1} dir="auto">{plain(it.title)}</h1>
          <p className="nk-stands" data-task-stands=""><Sign state={it.state} still={at === null} /><span data-tone={at === null ? undefined : TONE[it.state]}>{standing(it, at, t)}</span></p>
          <p role="status" className="sr-only">{standing(it, null, t)}</p>
          <Known state={state} />
          {!state.lost && one!.how === 'lost' && <p role="status" className="nk-says" data-task-stale="">{t('novie.task.stale')}</p>}
          {says && <p className="nk-line" data-task-line="">{says}</p>}
          {it.state === 'put_off' && it.putOff && <p className="nk-words" dir="auto" data-task-put-off="">{plain(it.putOff)}</p>}
          {/* A command she wants to run in this talk: the same card with the same guard as in her open talk (ApprovalCard), and only the one that belongs to this very task. */}
          {her.card?.task === id && <Ask key={her.card.request} card={her.card} state={her} tab={tab} />}
          <NovieScreenCard shown={it.screenShown === true} task={id} />
          {busy && <p className="nk-says" data-task-chat-waits="">{t('novie.task.chatWaits')}</p>}
          <Talk task={it} store={store} tab={tab} older={one!.loadingOlder || state.lost} />
          {asks && <Question task={it} store={store} />}
          {(it.can.stop || it.can.retry || it.can.done) && (
            <div className="nk-acts">
              {it.can.retry && (it.state === 'put_off'
                ? <HerButton kind="go" data-task-ask-again="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('novie.task.askAgain')}</HerButton>
                : <HerButton kind="go" data-task-retry="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('common.tryAgain')}</HerButton>)}
              {it.can.stop && <HerButton kind="pill" icon={<Square className="fill-current" />} data-task-stop="" disabled={going('stop') || it.stopping} onClick={() => store.stop(id)}>{t(going('stop') || it.stopping ? 'novie.task.stopping' : 'novie.task.stop')}</HerButton>}
              {it.can.done && <HerButton kind="pill" icon={<CircleCheck />} data-task-done="" disabled={state.lost || going('done')} onClick={() => store.done(id)}>{t('novie.task.done')}</HerButton>}
            </div>
          )}
          <Along lines={it.talk ?? []} />
        </div>
      </div>
      {/* While she asks, his words here answer that. Otherwise they go to the task. */}
      {(asks || it.can.reply) && <TaskBox store={store} state={state} name={id} placeholder={t(asks ? 'novie.task.answer' : 'novie.task.reply')} asks={asks ? it.round : null} busy={store.busy(asks ? 'answer' : 'reply', id)} send={(text) => { if (asks) store.answer(id, it.round, { text }); else store.reply(id, text); }} />}
      {!asks && !it.can.reply && <div className="nk-box"><Way task={id} store={store} why={state.why[id]} /></div>}
    </section>
  );
}

/** What she says before her question or not-now line, whole. The line itself stands separately below. */
const before = (text: string, mark: string): string => { const at = text.lastIndexOf(mark); return (at < 0 ? text : text.slice(0, at)).trim(); };
/** The talk of this task: everything he and she have said in it, read from her door each time and kept nowhere. Without it the beginning of her answer stands here, if that was written down. */
export function Talk({ task, store, tab, older }: { task: Task; store: NovieTasksStore; tab: NovieTab; older: boolean }) {
  const t = useT(), { talk } = task;
  if (!talk) return <>{task.result && <p className="nk-words" dir="auto">{plain(novieMessagePlainText(task.result, t('novie.card.bad')))}{task.cut && '…'}</p>}<p role="status" className="nk-says" data-task-no-talk="">{t('novie.task.noTalk')}</p></>;
  // Her question or not-now words stand on their own: here only what she said before them. With more choices than buttons it stands here, whole, as she wrote it.
  const last = talk.at(-1);
  const trimMark = asksNow(task) && task.question && !asText(task) ? 'TASK-QUESTION:' : task.state === 'put_off' && task.putOff && last?.who === 'novie' && last.text.includes('TASK-NOT-NOW:') ? 'TASK-NOT-NOW:' : null;
  const asked = trimMark ? last : null;
  // His first words are the name of the task, above.
  const lines = talk.filter((l, i) => !(i === 0 && !task.older && l.who === 'him' && l.text === task.title));
  return (
    <section aria-label={t('novie.task.said')} className="nk-record">
      {task.older && <HerButton kind="text" data-task-lines="" disabled={older} onClick={() => void store.readOlder(task.task)}>{t('novie.task.olderLines')}</HerButton>}
      {lines.map((l) => (l === asked && !before(l.text, trimMark!) && !l.made.length ? null : <Line key={l.id} line={l} words={l === asked ? before(l.text, trimMark!) : l.text} tab={tab} />))}
    </section>
  );
}
function Line({ line: l, words, tab }: { line: TaskLine; words: string; tab: NovieTab }) {
  const t = useT(), when = formatTime(new Date(l.at)), name = t(l.who === 'him' ? 'novie.task.you' : 'novie.task.her');
  return (
    <article className="nk-entry" data-entry={l.id} data-who={l.who === 'him' ? 'him' : 'her'} aria-label={`${name}, ${when}`}>
      <p className="nk-whose" aria-hidden>{name} · {when}</p>
      {words && (l.who === 'him' || !words.includes(CARD_LANG) ? <p className="nk-words" dir="auto">{plain(words)}</p> : <div dir="auto" className="nk-words" data-novie-words=""><NovieRichText text={words} at={l.at} cut={l.cut} /></div>)}
      {l.cut && <p className="nk-whose">{t('novie.cut')}</p>}
      {l.files && l.files.length > 0 && <TaskTalkFiles files={l.files} />}
      {l.made.length > 0 && <NovieMadeCards made={l.made} store={tab.made} />}
    </article>
  );
}
/** Exactly what went to her along with his words, message by message. Nothing is hidden from him, and nothing of it stands in his way. */
export function Along({ lines }: { lines: TaskLine[] }) {
  const t = useT(), [out, setOut] = useState(false), id = useId(), his = lines.filter((l) => l.along);
  if (!his.length) return null;
  return (
    <div data-task-along="">
      <div className="nk-fold"><HerButton kind="text" icon={<ChevronRight />} aria-expanded={out} aria-controls={id} onClick={() => setOut(!out)}>{t('novie.task.along')}</HerButton></div>
      <ol id={id} hidden={!out}>{his.map((l) => <li key={l.id} className="nk-step"><p className="nk-words">{plain(l.along![0])}<b dir="auto">{plain(l.text)}</b>{plain(l.along![1])}</p></li>)}</ol>
    </div>
  );
}

/** Her question about a task, as text and nothing else. A press is an answer, and never an "Allow": that is another card, with its own rules (ApprovalCard), and shares nothing with this one. */
export function Question({ task, store }: { task: Task; store: NovieTasksStore }) {
  const t = useT(), state = useTasksOf(store), busy = state.lost || store.busy('answer', task.task), head = useId(), text = asText(task);
  // Her last words above are that very question: only then this leads there. Where they aren't, or can't be read just now, the question and all its choices stand here instead.
  const last = task.talk?.at(-1), above = last?.who === 'novie' && last.text.includes('TASK-QUESTION:');
  const says = !task.question || (text && above) ? null : text ? [task.question, ...task.choices.map((c) => `- ${c}`)].join('\n') : task.question;
  return (
    <section className="nk-question" data-task-question={task.round} aria-labelledby={head}>
      <p id={head} className="nk-words" dir="auto">{says ? plain(says) : t('novie.task.asksInTalk')}</p>
      {!text && task.choices.length > 0 && <div className="nk-acts">{task.choices.map((c, i) => <HerButton key={i} kind="pill" data-task-choice={i} disabled={busy} onClick={() => store.answer(task.task, task.round, { choice: i })}><span dir="auto">{plain(c)}</span></HerButton>)}</div>}
      {!text && <p className="nk-whose">{t('novie.task.own')}</p>}
    </section>
  );
}

/** The longest the server takes. */
const MOST = 16 * 1024;
/** The box at the foot, for a new task or for words to one. What he types stays his until it is with her. */
export function TaskBox({ store, state, name, placeholder, asks = null, floor, busy, maxBytes = MOST, send, extraAbove, extraLeading, extraTrailing, allowEmptySend = false, sendBlocked = false, hidden = false, onPasteFiles, onDropFiles, inputRef }: { /** Only the new front end says it, and gets the box of its look: whether this is the lowest thing in view, above which the sky ends. */ floor?: boolean; /** The question that what he sends is the answer to. */ asks?: number | null; store: NovieTasksStore; state: TasksState; /** The task, `''` for a new one. */ name: string; placeholder: string; busy: boolean; /** Byte limit for the draft (defaults to 16 KB; 4 KB when telling her during a running task). */ maxBytes?: number; send: (text: string) => void; extraAbove?: ReactNode; extraLeading?: ReactNode; extraTrailing?: ReactNode; allowEmptySend?: boolean; sendBlocked?: boolean; /** Keeps the box mounted out of sight (and non-interactive) while her approval card hides it, so dictation can finish safely. */ hidden?: boolean; onPasteFiles?: (files: File[]) => void; onDropFiles?: (files: File[]) => void; inputRef?: RefObject<HTMLTextAreaElement | null> }) {
  const t = useT(), { sendKey } = useAccountPreferences(), draft = state.drafts[name] ?? '', long = new TextEncoder().encode(draft).length > maxBytes, ownRef = useRef<HTMLTextAreaElement>(null), box = inputRef ?? ownRef, next = floor !== undefined, canSend = (allowEmptySend || !!draft.trim()) && !busy && !long && !sendBlocked && !state.lost;
  const go = () => { if (canSend) { send(draft); if (window.matchMedia?.('(hover: hover) and (pointer: fine)').matches) box.current?.focus(); } };
  return (
    <div className={next ? `nx-box nxt-box${asks === null ? '' : ' nx-box-asks'}` : 'nk-box'} hidden={hidden || undefined} inert={hidden || undefined} data-sky-floor={floor ? '' : undefined} data-sky-glass={next && asks === null ? 'thick' : undefined} data-task-box={name || 'new'}>
      <Way task={name} store={store} why={long ? 'too_large' : state.why[name]} />
      <Meant writing={!!draft.trim()} asks={asks} />
      <LeftOpen store={store} state={state} />
      {extraAbove}
      <form className={next ? 'nx-box-row' : undefined} onSubmit={(e) => { e.preventDefault(); go(); }}
        onDragOver={(e) => { if (!onDropFiles || !Array.from(e.dataTransfer?.types ?? []).includes('Files')) return; e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; }}
        onDrop={(e) => { if (!onDropFiles) return; const dropped = Array.from(e.dataTransfer?.files ?? []); if (!dropped.length) return; e.preventDefault(); onDropFiles(dropped); }}>
        {extraLeading}
        <Textarea ref={box} rows={1} autoComplete="off" value={draft} placeholder={placeholder} aria-label={placeholder} className={next ? 'nx-box-input' : 'nk-field'} onChange={(e) => store.type(name, e.target.value)}
          onPaste={(e) => { if (!onPasteFiles) return; const pasted = Array.from(e.clipboardData?.files ?? []); if (pasted.length) { e.preventDefault(); onPasteFiles(pasted); } }}
          onKeyDown={(e) => { if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) !== 'send') return; e.preventDefault(); go(); }} />
        {next
          ? (
            <span className="nxt-box-acts">
              {extraTrailing}
              <Chip kind="main" type="submit" data-task-send="" disabled={!canSend}>{t('common.send')}</Chip>
            </span>
          )
          : (
            <>
              {extraTrailing}
              <HerButton kind="go" type="submit" icon={<ArrowUp />} label={t('common.send')} data-task-send="" disabled={!canSend} />
            </>
          )}
      </form>
    </div>
  );
}
/** What the page before this one had under way when it was loaded again: arrived, not arrived, or nobody can say. It is never sent again by itself. */
function LeftOpen({ store, state: { left, lost } }: { store: NovieTasksStore; state: TasksState }) {
  const t = useT();
  // Which one it was: he may have done something new meanwhile, and that is not what this is about.
  const what = { add: t('novie.task.left.add'), reply: t('novie.task.left.reply'), tell: t('novie.task.left.reply'), answer: t('novie.task.left.answer'), retry: `“${t('common.tryAgain')}”`, done: `“${t('novie.task.done')}”`, stop: `“${t('novie.task.stop')}”`, move: `“${t('nextTasks.line.up')}”`, take_back: `“${t('nextTasks.line.back')}”`, start: `“${t('nextTasks.line.start')}”` };
  return (
    <div role="status">
      {left.map(({ write, act, how }) => (
        <div key={write} className="nk-left" data-task-left={how === 'asking' && lost ? 'unknown' : how}>
          <p className="nt-note">{t(`novie.task.left.${how === 'asking' && lost ? 'unknown' : how}`, { what: what[act] })}</p>
          {how !== 'asking' && <HerButton kind="text" data-task-left-read="" onClick={() => store.readLeft(write)}>{t('common.close')}</HerButton>}
        </div>
      ))}
    </div>
  );
}
/** She has asked, or a question is over, while he was writing: what he sends now is something else than when he began, and he hears that before he sends it. */
function Meant({ writing, asks }: { writing: boolean; asks: number | null }) {
  const t = useT(), [began, setBegan] = useState<number | null | undefined>(undefined);
  useEffect(() => { setBegan((was) => (!writing ? undefined : was === undefined ? asks : was)); }, [writing, asks]);
  const other = writing && began !== undefined && began !== asks;
  return <p role="status" className="nt-note" data-task-meant={other ? '' : undefined}>{other && t(asks ? 'novie.task.asksNow' : 'novie.task.askedNot')}</p>;
}
/** What became of the last thing he did here: on its way, nobody knows, or why it didn't count. */
export function Way({ task, store, why }: { task: string; store: NovieTasksStore; why: TasksState['why'][string] | undefined }) {
  const t = useT(), state = useTasksOf(store), tries = state.tries.filter((x) => (x.task ?? '') === task), lost = tries.find((x) => x.how === 'lost'), words = lost?.body.text;
  return (
    <>
      <p role="status" className="nt-note" data-task-going={tries.length ? '' : undefined}>{lost ? t('novie.task.why.lost') : tries.length ? t('novie.sending') : ''}</p>
      {typeof words === 'string' && <p className="nk-words" dir="auto" data-task-unclear="">{plain(words)}</p>}
      {lost && <div className="nk-acts"><HerButton kind="pill" data-task-again="" disabled={state.lost} onClick={() => store.again(lost.write)}>{t('common.tryAgain')}</HerButton><HerButton kind="pill" data-task-drop="" onClick={() => store.leave(lost.write)}>{t('novie.task.leave')}</HerButton></div>}
      <p role={why ? 'alert' : undefined} className="nt-note" data-task-why={why}>{why && (why === 'line_full' ? t('nextTasks.line.fullShort') : t(`novie.task.why.${why}`))}</p>
    </>
  );
}
