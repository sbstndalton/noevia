// Tasks on Novie's page: the list, one task, and what a task leaves in the talk (its name above her answer; a question or a result that comes back). Everything that is said here
// comes from her door by way of data/novie-tasks.ts; this file works out nothing: no state, no count, no order inside a group. The order of a row and of the page follows OpenDuet's
// `task-card` and `task-sheet` (CopilotKit/OpenDuet, MIT licence, (c) CopilotKit; see THIRD_PARTY_NOTICES.md); the code is ours. The two parts draw no bar, no head and no menu; OurTasks.tsx
// puts them into today's page.
import { useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ArrowUp, Check, ChevronRight, CircleCheck, ListChecks, Square } from 'lucide-react';
import { HerButton } from '../components/HerButton';
import { Textarea } from '../components/ui/textarea';
import { useSeen } from '../components/use-seen';
import { SessionContext } from '../data/session';
import { findTasks, FOLDED, groupOf, asksNow, closed, didOf, groupTasks, nextOf, useTasksOf, whyWaits, type NamedTask, type NovieTasksStore, type Task, type TaskBack, type TaskEntry, type TaskRow, type TasksState, type TaskState, type TaskStep, type Waits } from '../data/novie-tasks';
import { useNovieTab, type NovieState, type NovieTab } from '../data/novie-tab';
import { goPath } from '../shell/routes';
import { TASKS_SUB } from '../shell/nav-tasks';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { showDirectionControls } from '../../shared/visible-controls';
import { activeLocale, useT, type Translate } from '../i18n';
import { formatLasting, formatList, formatTime } from '../i18n/format';
import { NovieMadeCards, NovieMadeOpen } from './NovieMade';
import '../i18n/common';
import '../i18n/novie';
import './novie-tasks.css';

/** The task he has just opened himself: only then the focus goes to its title. A page that opens by itself takes no words from under his hands. */
let opening: string | null = null;
export const openTask = (id: string): void => { opening = id; goPath('agents', TASKS_SUB, id); };
export const openTasks = (): void => goPath('agents', TASKS_SUB);

/** Filled signs, each beside a word that says the same: ? needs him, a tick is ready, ! failed, a disc that fills up works, everything that rests or waits is a small dot. */
const TONE: Partial<Record<TaskState, string>> = { needs_you: 'asks', ready: 'good', failed: 'bad', working: 'runs' };
/** Only what really runs turns, and only for somebody who hasn't asked for less motion (novie-tasks.css). */
function Sign({ state, still = false }: { state: TaskState; still?: boolean }) {
  const runs = state === 'working' && !still;
  return <span aria-hidden className="nk-sign" data-sign={state === 'working' && still ? undefined : TONE[state]} data-turns={runs ? '' : undefined}>{state === 'needs_you' ? '?' : state === 'failed' ? '!' : state === 'ready' ? <Check strokeWidth={3} /> : null}</span>;
}

/** How long something has been so, in the units of the language: "4 min", "3 h", "2 days". */
export function lasts(sinceIso: string, now: number, locale = activeLocale()): string {
  const min = Math.max(0, Math.floor((now - Date.parse(sinceIso)) / 60_000)), [n, unit] = min < 60 ? [min, 'minute'] : min < 60 * 24 ? [Math.floor(min / 60), 'hour'] : [Math.floor(min / 1440), 'day'];
  return formatLasting(n as number, unit as 'minute' | 'hour' | 'day', locale);
}
/** Under a minute nobody needs a number. */
const aMinute = (sinceIso: string, now: number): boolean => now - Date.parse(sinceIso) >= 60_000;
/** The server's time, a little newer every few seconds. */
function useClock(clock: () => number): number {
  const [now, setNow] = useState(clock);
  useEffect(() => { const every = window.setInterval(() => setNow(clock()), 10_000); return () => window.clearInterval(every); }, [clock]);
  return now;
}
/** Only while it waits for its next round: a question whether to do it again is no "it starts again". */
const startsAgain = (r: TaskRow): boolean => r.again && r.state === 'waiting';
/** How it stands, in words. Out of reach there is no clock: nobody knows how long it goes on. */
function standing(r: TaskRow, now: number | null, t: Translate, waits?: Waits | null): string {
  if (r.stopping) return t('novie.task.stopping');
  if (r.state === 'waiting' && now !== null && waits) return t(`novie.task.wait.${waits}`);
  if (r.state === 'working' && now !== null && aMinute(r.since, now)) return t('novie.task.workingFor', { time: lasts(r.since, now) });
  return t(`novie.task.s.${groupOf(r.state) === 'unknown' ? 'unknown' : r.state}`);
}
const plain = (words: string): string => showDirectionControls(words);

/** The program's fixed question in his language, and its two answers. Whatever isn't exactly that sentence is shown as it came. */
function asked(t: Translate, mark: 'repeat' | undefined, words: string): string {
  const did = mark && didOf(words);
  return did ? t('novie.task.repeat', { what: formatList(did.map((x) => t(`novie.task.did.${x}`))) }) : words;
}
const CHOICES: Record<string, 'novie.task.repeat.again' | 'novie.task.repeat.skip'> = { 'Do it again': 'novie.task.repeat.again', 'Skip it': 'novie.task.repeat.skip' };
const choiceOf = (t: Translate, mark: 'repeat' | undefined, words: string): string => (mark && Object.hasOwn(CHOICES, words) ? t(CHOICES[words]!) : words);

/** What he sees of tasks: her tab (it knows whether she is open, and asks her door), and the store of the tasks in it. */
export function useHers(given?: NovieTab): { tab: NovieTab; her: NovieState; open: boolean; store: NovieTasksStore; state: TasksState } {
  const user = useContext(SessionContext)?.user, [her, tab] = useNovieTab(user?.id ?? '', given), state = useTasksOf(tab.tasks);
  return { tab, her, open: her.at === 'open' || her.at === 'unreachable', store: tab.tasks, state };
}

/** Where he was in the list when he opened a task: the way back leads there. It lives as long as the page. */
let left: { top: number; task: string } | null = null;

export function NovieTasks({ tab: given }: { tab?: NovieTab }) {
  const t = useT(), { tab, her, open, store, state } = useHers(given), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock);
  const [words, setWords] = useState(''), [unfolded, setUnfolded] = useState<ReadonlySet<string>>(new Set()), scroll = useRef<HTMLDivElement>(null);
  const shown = open && state.on, { list, lost } = state;
  useEffect(() => (shown ? store.watch() : undefined), [shown, store]);
  const rows = useMemo(() => findTasks(list?.rows ?? [], words, activeLocale(), (r) => r.question && asked(t, r.fixed, r.question)), [list, words, t]), groups = useMemo(() => groupTasks(rows), [rows]);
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
            const folds = FOLDED.has(group), out = !folds || !!words.trim() || unfolded.has(group), name = t(`novie.task.g.${group}`), head = <>{name} <span className="nk-n">{some.length}{folds && list?.older ? '+' : ''}</span></>;
            return (
              <section key={group} aria-label={name} data-task-group={group}>
                <h2 className="nk-group">{folds
                  ? <HerButton kind="text" icon={<ChevronRight />} aria-expanded={out} onClick={() => setUnfolded((was) => { const next = new Set(was); if (!next.delete(group)) next.add(group); return next; })}>{head}</HerButton>
                  : head}</h2>
                {out && <ul>{some.map((r) => <li key={r.task}><Row row={r} now={lost ? null : now} waits={whyWaits(r.task, list!.rows, her)} onOpen={go} /></li>)}</ul>}
              </section>
            );
          })}
          {list?.older && <HerButton kind="text" data-task-older="" disabled={state.loadingOlder || lost} onClick={() => void store.loadOlder()}>{t('novie.task.older')}</HerButton>}
        </div>
      </div>
      <TaskBox store={store} state={state} name="" placeholder={t('novie.task.add')} busy={store.busy('add')} send={(text) => store.add(text, tab.chatOpen())} />
    </section>
  );
}

/** Out of reach: what is here is the last that was known, and when that was. */
function Known({ state: { lost, unloaded, list } }: { state: TasksState }) {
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

function Row({ row, now, waits, onOpen }: { row: TaskRow; now: number | null; waits: Waits | null; onOpen: (task: string) => void }) {
  const t = useT(), next = row.state === 'needs_you' && row.question ? asked(t, row.fixed, row.question) : nextOf(row), whose = row.whose !== 'unknown' && t(`novie.task.w.${row.whose}`), runs = row.state === 'working';
  // In a group of its own name the state would only be said twice; a screen reader hears it with the row.
  const more = [whose, startsAgain(row) && t('novie.task.again'), (runs || row.state === 'waiting' || groupOf(row.state) !== row.state) && standing(row, now, t, waits)].filter((x): x is string => !!x);
  return (
    <button type="button" data-row="" className="nk-row" data-task={row.task} data-state={row.state} onClick={() => onOpen(row.task)}>
      <Sign state={row.state} still={now === null} />
      <span className="nk-what">
        <span className="nk-first"><span className="nk-title" dir="auto">{plain(row.title)}</span>{now !== null && !runs && <span className="nk-age">{aMinute(row.updated, now) ? lasts(row.updated, now) : t('novie.thing.justNow')}</span>}</span>
        <span className="sr-only">, {standing(row, now, t, waits)}. </span>
        {next && <span className="nk-next" dir="auto" data-whole={row.state === 'needs_you' ? '' : undefined}>{plain(next)}</span>}
        {more.length > 0 && <span className="nk-whose">{more.join(' · ')}</span>}
      </span>
    </button>
  );
}

/** One task: what he gets, how it stands, the step she is at with the others folded, what was said about it and what she made. */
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
  const at = state.lost || one!.how === 'lost' ? null : now, waits = whyWaits(id, state.list?.rows ?? null, her), asks = asksNow(it);
  const going = (act: 'stop' | 'done' | 'retry') => store.busy(act, id), whose = it.whose !== 'unknown' && t(`novie.task.w.${it.whose}`), said = it.state === 'done' ? it.closing : it.reason ?? it.line;
  // A failure is opened by its reason: that has to stand before him, not a word below it.
  const line = said ? <p className="nk-line" dir="auto" data-task-line="">{plain(said)}</p> : null, fresh = it.state === 'failed' && it.opened < it.outcome;
  return (
    <section className="nk" data-novie-task="here" data-state={it.state} aria-label={plain(it.title)}>
      <NovieMadeOpen store={tab.made} />
      <div className="nk-scroll run-scroll">
        <div className="nk-col nk-one">
          <h1 ref={title} tabIndex={-1} dir="auto">{plain(it.title)}</h1>
          <p className="nk-stands" data-task-stands=""><Sign state={it.state} still={at === null} /><span data-tone={at === null ? undefined : TONE[it.state]}>{standing(it, at, t, waits)}</span>{whose && <span> · {whose}</span>}</p>
          <p role="status" className="sr-only">{it.state === 'waiting' ? standing(it, at, t, waits) : standing(it, null, t)}</p>
          <Known state={state} />
          {!state.lost && one!.how === 'lost' && <p role="status" className="nk-says" data-task-stale="">{t('novie.task.stale')}</p>}
          {startsAgain(it) && <p className="nk-says">{t('novie.task.again')}</p>}
          {it.promise && <p className="nk-promise" dir="auto">{plain(it.promise)}</p>}
          {fresh ? <Opened id={`${it.task} ${it.outcome}`} tell={() => store.opened(it.task, it.outcome)}>{line ?? <p className="nk-event">{t('novie.task.s.failed')}</p>}</Opened> : line}
          <Steps steps={it.steps} runs={it.state === 'working' && at !== null} />
          {it.files.length > 0 && <section aria-label={t('novie.task.made')}><h2 className="nk-group">{t('novie.task.made')}</h2><NovieMadeCards made={it.files} store={tab.made} /></section>}
          <Said task={it} store={store} tab={tab} older={one!.loadingOlder || state.lost} asks={asks} />
          {asks && <Question key={asks.entry} task={it.task} entry={asks.entry} fixed={asks.fixed} words={asks.text ?? it.question ?? ''} choices={asks.choices ?? []} store={store} below />}
          {(it.can.stop || it.can.retry || it.can.done) && (
            <div className="nk-acts">
              {it.can.retry && <HerButton kind="go" data-task-retry="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('common.tryAgain')}</HerButton>}
              {it.can.stop && <HerButton kind="pill" icon={<Square className="fill-current" />} data-task-stop="" disabled={going('stop')} onClick={() => store.stop(id)}>{t(going('stop') ? 'novie.task.stopping' : 'novie.task.stop')}</HerButton>}
              {it.can.done && <HerButton kind="pill" icon={<CircleCheck />} data-task-done="" disabled={state.lost || going('done')} onClick={() => store.done(id)}>{t('novie.task.done')}</HerButton>}
            </div>
          )}
        </div>
      </div>
      {/* While she asks, his words here answer that. Otherwise they go to the task. */}
      {(asks || it.can.reply) && <TaskBox store={store} state={state} name={id} placeholder={t(asks ? 'novie.task.answer' : 'novie.task.reply')} asks={asks?.entry ?? null} busy={store.busy(asks ? 'answer' : 'reply', id)} send={(text) => { if (asks) store.answer(id, asks.entry, { text }); else store.reply(id, text); }} />}
      {!asks && !it.can.reply && <div className="nk-box"><Way task={id} store={store} why={state.why[id]} /></div>}
    </section>
  );
}

function Steps({ steps, runs }: { steps: TaskStep[]; runs: boolean }) {
  const t = useT(), over = steps.filter((s) => s.state === 'done' || s.state === 'skipped'), left = steps.filter((s) => s.state === 'todo'), now = steps.filter((s) => !over.includes(s) && !left.includes(s));
  if (!steps.length) return null;
  return (
    <section className="nk-steps" aria-label={t('novie.task.steps')} data-task-steps="">
      {over.length > 0 && <Fold name={t.plural('novie.task.stepsDone', over.length)} steps={over} />}
      {now.length > 0 && <ol>{now.map((s) => <li key={s.step} className="nk-now" data-step={s.state} aria-current={s.state === 'now' ? 'step' : undefined}>{s.state === 'failed' ? <Sign state="failed" /> : <Sign state={runs ? 'working' : 'waiting'} still={!runs} />}<StepWords step={s} /></li>)}</ol>}
      {left.length > 0 && <Fold name={t.plural('novie.task.stepsLeft', left.length)} steps={left} />}
    </section>
  );
}
function Fold({ name, steps }: { name: string; steps: TaskStep[] }) {
  const t = useT(), [out, setOut] = useState(false), id = useId();
  return (
    <>
      <div className="nk-fold"><HerButton kind="text" icon={<ChevronRight />} aria-expanded={out} aria-controls={id} onClick={() => setOut(!out)}>{name}</HerButton></div>
      <ol id={id} hidden={!out}>{steps.map((s) => <li key={s.step} className="nk-step" data-step={s.state}><StepWords step={s} />{s.state === 'skipped' && <span className="nk-whose">{t('novie.task.skipped')}</span>}</li>)}</ol>
    </>
  );
}
const StepWords = ({ step }: { step: TaskStep }) => <span className="nk-what"><span dir="auto">{plain(step.words)}</span>{step.detail && <span className="nk-whose" dir="auto">{plain(step.detail)}</span>}</span>;

/** The task's own short record. A result counts as opened when it stood before him from its beginning to its end, here and nowhere else. */
function Said({ task, store, tab, older, asks }: { task: Task; store: NovieTasksStore; tab: NovieTab; older: boolean; /** Her question that stands below, with its buttons. */ asks?: TaskEntry }) {
  const t = useT(), last = task.record.filter((e) => e.kind === 'result').at(-1);
  // Every file stands once, under "What she made"; in the record it is only named.
  const above = new Set(task.files.map((f) => f.made));
  const answered = new Set(task.record.map((e) => (e.kind === 'question' ? e.answer : null)));
  // His answer stands with her question, once.
  const open = task.record.filter((e) => !(e.kind === 'answer' && answered.has(e.text)) && e !== asks && !(e.kind === 'line' && e.text === task.line && e === task.record.at(-1)));
  return (
    <section aria-label={t('novie.task.said')} className="nk-record">
      {task.older && <HerButton kind="text" data-task-lines="" disabled={older} onClick={() => void store.readOlder(task.task)}>{t('novie.task.olderLines')}</HerButton>}
      {open.map((e) => { const line = <Entry key={e.entry} entry={e} tab={tab} above={above} over={e.kind === 'question' && e.answer === null && closed(task.record, e)} />; return e === last && task.opened < task.outcome && task.state !== 'failed' ? <Opened key={e.entry} id={`${task.task} ${task.outcome}`} tell={() => store.opened(task.task, task.outcome)}>{line}</Opened> : line; })}
    </section>
  );
}
function Opened({ id, tell, children }: { id: string; tell: () => void; children: ReactNode }) {
  const start = useRef<HTMLSpanElement>(null), end = useRef<HTMLSpanElement>(null), says = useSeen(id, end, false, start), now = useRef(tell);
  now.current = tell;
  useEffect(() => {
    if (says !== 'seen') return undefined;
    const said = () => now.current();
    said();
    document.addEventListener('visibilitychange', said);
    return () => document.removeEventListener('visibilitychange', said);
  }, [says, id]);
  return <div className="nk-seen" data-task-unopened=""><span ref={start} aria-hidden className="nt-mark" />{children}<span ref={end} aria-hidden className="nt-mark" /></div>;
}
function Entry({ entry: e, tab, above, over }: { entry: TaskEntry; tab: NovieTab; above: ReadonlySet<string>; /** A question that ended without an answer. */ over: boolean }) {
  const t = useT(), named = [...(e.files ?? []), ...(e.made ?? []).filter((f) => above.has(f.made)).map((f) => f.name)], cards = (e.made ?? []).filter((f) => !above.has(f.made)), when = formatTime(new Date(e.at));
  if (e.kind === 'event') return e.event && e.event !== 'unknown' ? <p className="nk-event" data-entry={e.event}>{t(`novie.task.e.${e.event}`)} · {when}</p> : null;
  const name = t(e.who === 'him' ? 'novie.task.you' : e.fixed ? 'novie.task.program' : 'novie.task.her');
  return (
    <article className="nk-entry" data-entry={e.kind} data-who={e.who} aria-label={`${name}, ${when}`}>
      <p className="nk-whose" aria-hidden>{name} · {when}</p>
      {e.text && <p className="nk-words" dir="auto">{plain(asked(t, e.fixed, e.text))}</p>}
      {e.kind === 'question' && e.answer && <p className="nk-whose" dir="auto">{t('novie.task.answered', { answer: plain(choiceOf(t, e.fixed, e.answer)) })}</p>}
      {over && <p className="nk-whose">{t('novie.task.over')}</p>}
      {named.length > 0 && <p className="nk-whose">{formatList(named.map(plain))}</p>}
      {cards.length > 0 && <NovieMadeCards made={cards} store={tab.made} />}
    </article>
  );
}

/** Her question about a task. An answer, and never an "Allow": that is another card, with its own rules (ApprovalCard), and shares nothing with this one. */
function Question({ task, entry, words, fixed, choices, store, below = false }: { task: string; entry: string; words: string; /** The program's own sentence. */ fixed?: 'repeat'; choices: string[]; store: NovieTasksStore; below?: boolean }) {
  const t = useT(), state = useTasksOf(store), busy = state.lost || store.busy('answer', task), head = useId(), why = state.why[task];
  return (
    <section className="nk-question" data-task-question={entry} aria-labelledby={head}>
      <p id={head} className="nk-words" dir="auto">{plain(asked(t, fixed, words))}</p>
      {fixed && <p className="nk-whose" data-task-fixed="">{t('novie.task.repeat.whose')}</p>}
      {choices.length > 0 && <div className="nk-acts">{choices.map((c, i) => <HerButton key={i} kind="pill" data-task-choice={i} disabled={busy} onClick={() => store.answer(task, entry, { choice: i })}><span dir="auto">{plain(choiceOf(t, fixed, c))}</span></HerButton>)}</div>}
      <p className="nk-whose">{t('novie.task.own')}</p>
      {!below && <Way task={task} store={store} why={why} />}
    </section>
  );
}

/** The box at the foot, for a new task or for words to one. What he types stays his until it is with her. */
function TaskBox({ store, state, name, placeholder, asks = null, busy, send }: { /** The question that what he sends is the answer to. */ asks?: string | null; store: NovieTasksStore; state: TasksState; /** The task, `''` for a new one. */ name: string; placeholder: string; busy: boolean; send: (text: string) => void }) {
  const t = useT(), { sendKey } = useAccountPreferences(), draft = state.drafts[name] ?? '', long = [...draft].length > 4000, box = useRef<HTMLTextAreaElement>(null);
  const go = () => { if (draft.trim() && !busy && !long && !state.lost) { send(draft); if (window.matchMedia?.('(hover: hover) and (pointer: fine)').matches) box.current?.focus(); } };
  return (
    <div className="nk-box" data-task-box={name || 'new'}>
      <Way task={name} store={store} why={long ? 'too_large' : state.why[name]} />
      <Meant writing={!!draft.trim()} asks={asks} />
      <LeftOpen store={store} state={state} />
      <form onSubmit={(e) => { e.preventDefault(); go(); }}>
        <Textarea ref={box} rows={1} autoComplete="off" value={draft} placeholder={placeholder} aria-label={placeholder} className="nk-field" onChange={(e) => store.type(name, e.target.value)}
          onKeyDown={(e) => { if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) !== 'send') return; e.preventDefault(); go(); }} />
        <HerButton kind="go" type="submit" icon={<ArrowUp />} label={t('common.send')} data-task-send="" disabled={!draft.trim() || busy || long || state.lost} />
      </form>
    </div>
  );
}
/** What the page before this one had under way when it was loaded again: arrived, not arrived, or nobody can say. It is never sent again by itself. */
function LeftOpen({ store, state: { left, lost } }: { store: NovieTasksStore; state: TasksState }) {
  const t = useT();
  // Which one it was: he may have done something new meanwhile, and that is not what this is about.
  const what = { add: t('novie.task.left.add'), reply: t('novie.task.left.reply'), answer: t('novie.task.left.answer'), retry: `“${t('common.tryAgain')}”`, done: `“${t('novie.task.done')}”`, stop: `“${t('novie.task.stop')}”`, opened: '' };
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
function Meant({ writing, asks }: { writing: boolean; asks: string | null }) {
  const t = useT(), [began, setBegan] = useState<string | null | undefined>(undefined);
  useEffect(() => { setBegan((was) => (!writing ? undefined : was === undefined ? asks : was)); }, [writing, asks]);
  const other = writing && began !== undefined && began !== asks;
  return <p role="status" className="nt-note" data-task-meant={other ? '' : undefined}>{other && t(asks ? 'novie.task.asksNow' : 'novie.task.askedNot')}</p>;
}
/** What became of the last thing he did here: on its way, nobody knows, or why it didn't count. */
function Way({ task, store, why }: { task: string; store: NovieTasksStore; why: TasksState['why'][string] | undefined }) {
  const t = useT(), state = useTasksOf(store), tries = state.tries.filter((x) => (x.task ?? '') === task && x.act !== 'opened'), lost = tries.find((x) => x.how === 'lost'), words = lost?.body.text;
  return (
    <>
      <p role="status" className="nt-note" data-task-going={tries.length ? '' : undefined}>{lost ? t('novie.task.why.lost') : tries.length ? t('novie.sending') : ''}</p>
      {typeof words === 'string' && <p className="nk-words" dir="auto" data-task-unclear="">{plain(words)}</p>}
      {lost && <div className="nk-acts"><HerButton kind="pill" data-task-again="" disabled={state.lost} onClick={() => store.again(lost.write)}>{t('common.tryAgain')}</HerButton><HerButton kind="pill" data-task-drop="" onClick={() => store.leave(lost.write)}>{t('novie.task.leave')}</HerButton></div>}
      <p role="alert" className="nt-note" data-task-why={why}>{why && t(`novie.task.why.${why}`)}</p>
    </>
  );
}

// ── In the talk ───────────────────────────────────────────────────────────────────────────

/** The names of the tasks an answer of hers has started or changed, above it. */
export function TaskLinks({ tasks }: { tasks: NamedTask[] }) {
  const t = useT();
  return <ul className="nk-links" aria-label={t('novie.task.named')}>{tasks.map((x) => <li key={x.task}><HerButton kind="text" icon={<ListChecks />} data-task-link={x.task} onClick={() => openTask(x.task)}><span dir="auto">{plain(x.title)}</span></HerButton></li>)}</ul>;
}
/** The name of the task that a message has come back from, and below her words what it wants of him. The words themselves are hers and stand as any others. */
export function TaskCameBack({ back, at, words, store, children }: { back: TaskBack; /** When it came. */ at: string; words: string; store: NovieTasksStore; children: ReactNode }) {
  const t = useT(), state = useTasksOf(store), row = state.list?.rows.find((r) => r.task === back.task), it = state.tasks[back.task]?.it ?? null;
  const entry = back.kind === 'question' ? it?.record.find((e) => e.entry === back.question) : undefined, answer = back.kind === 'question' ? back.answer ?? entry?.answer ?? null : null;
  // Open only while the door says that the task needs him: an answer on another device, or a Stop, closes it here as well. A list from before her question says nothing about it.
  const newer = !!row && (Date.parse(row.updated) >= Date.parse(at) || (state.list?.at ?? 0) > Date.parse(at) + 5000);
  const over = back.kind === 'question' && (answer !== null || state.tasks[back.task]?.how === 'gone' || (newer && row.state !== 'needs_you') || (!!entry && (it!.state !== 'needs_you' || (closed(it!.record, entry) && asksNow(it!) !== entry))));
  const known = over || newer || !!entry, unsure = back.kind === 'question' && answer === null && !entry && (over || !known), number = state.list?.number;
  useEffect(() => { if (unsure) void store.read(back.task); }, [unsure, store, back.task, number]);
  const name = it?.title ?? row?.title;
  return (
    <div data-task-back={back.kind}>
      {name && <TaskLinks tasks={[{ task: back.task, title: name }]} />}
      {back.kind === 'question' && !over && known ? <Question task={back.task} entry={back.question} words={words} fixed={back.fixed} choices={back.choices} store={store} /> : back.kind === 'question' && back.fixed ? <><p className="nk-words" dir="auto">{plain(asked(t, back.fixed, words))}</p><p className="nk-whose" data-task-fixed="">{t('novie.task.repeat.whose')}</p></> : children}
      {over && <p className="nk-whose" data-task-over="" dir="auto">{answer !== null ? t('novie.task.answered', { answer: plain(back.kind === 'question' ? choiceOf(t, back.fixed, answer) : answer) }) : t('novie.task.over')}</p>}
      {back.kind === 'result' && <HerButton kind="go" data-task-look="" onClick={() => openTask(back.task)}>{t('novie.task.look')}</HerButton>}
    </div>
  );
}
