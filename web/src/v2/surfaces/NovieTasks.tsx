// Tasks on Novie's page: the list, one task, and what a task leaves in the talk (its name above her answer; a question or a result that comes back). Everything that is said here
// comes from her door by way of data/novie-tasks.ts; this file works out nothing: no state, no count, no order inside a group. The order of a row and of the page follows OpenDuet's
// `task-card` and `task-sheet` (CopilotKit/OpenDuet, MIT licence, (c) CopilotKit; see THIRD_PARTY_NOTICES.md); the code is ours. The two parts draw no bar, no head and no menu; `OurTasks`
// puts them into today's page.
import { useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ArrowUp, Check, ChevronRight, CircleCheck, ListChecks, MessageCircle, Square } from 'lucide-react';
import { HerButton } from '../components/HerButton';
import { Textarea } from '../components/ui/textarea';
import { useSeen } from '../components/use-seen';
import { SessionContext } from '../data/session';
import { findTasks, FOLDED, groupOf, groupTasks, nextOf, useTasksOf, type NamedTask, type NovieTasksStore, type Task, type TaskBack, type TaskEntry, type TaskRow, type TasksState, type TaskState, type TaskStep } from '../data/novie-tasks';
import { useNovieTab, type NovieTab } from '../data/novie-tab';
import { goPath } from '../shell/routes';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { showDirectionControls } from '../../shared/visible-controls';
import { activeLocale, useT, type Translate } from '../i18n';
import { formatList, formatTime } from '../i18n/format';
import { NovieMadeCards, NovieMadeOpen } from './NovieMade';
import '../i18n/common';
import '../i18n/novie';
import './novie-tasks.css';

const PLACE = 'our-tasks';
/** The task he has just opened himself: only then the focus goes to its title. A page that opens by itself takes no words from under his hands. */
let opening: string | null = null;
export const openTask = (id: string): void => { opening = id; goPath('agents', PLACE, id); };
export const openTasks = (): void => goPath('agents', PLACE);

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
  return new Intl.NumberFormat(locale, { style: 'unit', unit, unitDisplay: 'short' }).format(n as number).replace(/\s/g, '\u00a0');
}
/** The server's time, a little newer every few seconds. */
function useClock(clock: () => number): number {
  const [now, setNow] = useState(clock);
  useEffect(() => { const every = window.setInterval(() => setNow(clock()), 10_000); return () => window.clearInterval(every); }, [clock]);
  return now;
}
/** How it stands, in words. Out of reach there is no clock: nobody knows how long it goes on. */
function standing(r: TaskRow, now: number | null, t: Translate): string {
  if (r.stopping) return t('novie.task.stopping');
  if (r.state === 'working' && now !== null) return t('novie.task.workingFor', { time: lasts(r.since, now) });
  return t(`novie.task.s.${r.state}`);
}
const plain = (words: string): string => showDirectionControls(words);

/** What he sees of tasks: her tab (it knows whether she is open, and asks her door), and the store of the tasks in it. */
function useHers(given?: NovieTab): { tab: NovieTab; open: boolean; store: NovieTasksStore; state: TasksState } {
  const user = useContext(SessionContext)?.user, [{ at }, tab] = useNovieTab(user?.id ?? '', given), state = useTasksOf(tab.tasks);
  return { tab, open: at === 'open' || at === 'unreachable', store: tab.tasks, state };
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
  const go = (task: string) => { left = { top: scroll.current?.scrollTop ?? 0, task }; openTask(task); };
  return (
    <section className="nk" data-novie-tasks={lost ? 'lost' : 'here'} aria-label={t('novie.task.list')}>
      <h1 className="sr-only">{t('novie.task.list')}</h1>
      <div ref={scroll} className="nk-scroll run-scroll">
        <div className="nk-col">
          {!!list?.rows.length && <input type="search" className="nk-search" data-task-search="" value={words} placeholder={t('novie.task.search')} aria-label={t('novie.task.search')} onChange={(e) => setWords(e.target.value)} />}
          <Known state={state} />
          {!list && !lost && <p role="status" className="nk-says">{t('common.loading')}</p>}
          {list && !list.rows.length && <p className="nk-says" data-task-none="">{t('novie.task.none')}</p>}
          {list && !!list.rows.length && <p role="status" className={rows.length ? 'sr-only' : 'nk-says'}>{rows.length ? '' : t('novie.task.noneFound')}</p>}
          {groups.map(({ group, rows: some }) => {
            // Looking for something opens what is folded: it may be in there.
            const folds = FOLDED.has(group), out = !folds || !!words.trim() || unfolded.has(group), name = t(`novie.task.g.${group}`), head = <>{name} <span className="nk-n">{some.length}{folds && list?.older ? '+' : ''}</span></>;
            return (
              <section key={group} aria-label={name} data-task-group={group}>
                <h2 className="nk-group">{folds
                  ? <HerButton kind="text" aria-expanded={out} onClick={() => setUnfolded((was) => { const next = new Set(was); if (!next.delete(group)) next.add(group); return next; })}>{head}<ChevronRight aria-hidden /></HerButton>
                  : head}</h2>
                {out && <ul>{some.map((r) => <li key={r.task}><Row row={r} now={lost ? null : now} onOpen={go} /></li>)}</ul>}
              </section>
            );
          })}
          {list?.older && <HerButton kind="text" data-task-older="" disabled={state.loadingOlder} onClick={() => void store.loadOlder()}>{t('novie.task.older')}</HerButton>}
        </div>
      </div>
      <TaskBox store={store} state={state} name="" placeholder={t('novie.task.add')} busy={store.busy('add')} send={(text) => store.add(text, tab.chatOpen())} />
    </section>
  );
}

/** Out of reach: what is here is the last that was known, and when that was. */
function Known({ state: { lost, list } }: { state: TasksState }) {
  const t = useT();
  return <p role="status" className="nk-says nk-lost" data-task-lost={lost ? '' : undefined}>{lost && (list ? t('novie.task.lost', { time: formatTime(new Date(list.at)) }) : t('novie.away'))}</p>;
}

function Row({ row, now, onOpen }: { row: TaskRow; now: number | null; onOpen: (task: string) => void }) {
  const t = useT(), next = nextOf(row), whose = row.whose !== 'unknown' && t(`novie.task.w.${row.whose}`), runs = row.state === 'working';
  // In a group of its own name the state would only be said twice; a screen reader hears it with the row.
  const more = [whose, row.again && t('novie.task.again'), (runs || groupOf(row.state) !== row.state) && standing(row, now, t)].filter((x): x is string => !!x);
  return (
    <button type="button" data-row="" className="nk-row" data-task={row.task} data-state={row.state} onClick={() => onOpen(row.task)}>
      <Sign state={row.state} still={now === null} />
      <span className="nk-what">
        <span className="nk-first"><span className="nk-title" dir="auto">{plain(row.title)}</span>{now !== null && !runs && <span className="nk-age">{lasts(row.updated, now)}</span>}</span>
        <span className="sr-only">, {standing(row, now, t)}. </span>
        {next && <span className="nk-next" dir="auto" data-whole={row.state === 'needs_you' ? '' : undefined}>{plain(next)}</span>}
        {more.length > 0 && <span className="nk-whose">{more.join(' · ')}</span>}
      </span>
    </button>
  );
}

/** One task: what he gets, how it stands, the step she is at with the others folded, what was said about it and what she made. */
export function NovieTask({ id, tab: given }: { id: string; tab?: NovieTab }) {
  const t = useT(), { tab, open, store, state } = useHers(given), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock);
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
          <p role={how === 'loading' ? 'status' : 'alert'} className="nk-says">{t(how === 'gone' ? 'novie.task.why.gone' : how === 'lost' ? 'novie.away' : 'common.loading')}</p>
          {how === 'lost' && <HerButton kind="go" onClick={() => void store.read(id)}>{t('common.tryAgain')}</HerButton>}
          {how === 'gone' && <HerButton kind="go" onClick={openTasks}>{t('novie.task.toList')}</HerButton>}
        </div></div>
      </section>
    );
  }
  const at = state.lost || one!.how === 'lost' ? null : now, asks = it.state === 'needs_you' ? it.record.find((e) => e.kind === 'question' && e.answer === null) : undefined;
  const going = (act: 'stop' | 'done' | 'retry') => store.busy(act, id), whose = it.whose !== 'unknown' && t(`novie.task.w.${it.whose}`), said = it.state === 'done' ? it.closing : it.reason ?? it.line;
  return (
    <section className="nk" data-novie-task="here" data-state={it.state} aria-label={plain(it.title)}>
      <NovieMadeOpen store={tab.made} />
      <div className="nk-scroll run-scroll">
        <div className="nk-col nk-one">
          <h1 ref={title} tabIndex={-1} dir="auto">{plain(it.title)}</h1>
          <p className="nk-stands" data-task-stands=""><Sign state={it.state} still={at === null} /><span data-tone={at === null ? undefined : TONE[it.state]}>{standing(it, at, t)}</span>{whose && <span> · {whose}</span>}</p>
          <p role="status" className="sr-only">{standing(it, null, t)}</p>
          <Known state={state} />
          {it.again && <p className="nk-says">{t('novie.task.again')}</p>}
          {it.promise && <p className="nk-promise" dir="auto">{plain(it.promise)}</p>}
          {said && <p className="nk-line" dir="auto" data-task-line="">{plain(said)}</p>}
          <Steps steps={it.steps} runs={it.state === 'working' && at !== null} />
          {it.files.length > 0 && <section aria-label={t('novie.task.made')}><h2 className="nk-group">{t('novie.task.made')}</h2><NovieMadeCards made={it.files} store={tab.made} /></section>}
          <Said task={it} store={store} tab={tab} older={one!.loadingOlder} />
          {asks && <Question key={asks.entry} task={it.task} entry={asks.entry} words={asks.text ?? it.question ?? ''} choices={asks.choices ?? []} store={store} below />}
          {(it.can.stop || it.can.retry || it.can.done) && (
            <div className="nk-acts">
              {it.can.retry && <HerButton kind="go" data-task-retry="" disabled={going('retry')} onClick={() => store.retry(id)}>{t('common.tryAgain')}</HerButton>}
              {it.can.stop && <HerButton kind="pill" icon={<Square className="fill-current" />} data-task-stop="" disabled={going('stop')} onClick={() => store.stop(id)}>{t(going('stop') ? 'novie.task.stopping' : 'novie.task.stop')}</HerButton>}
              {it.can.done && <HerButton kind="pill" icon={<CircleCheck />} data-task-done="" disabled={going('done')} onClick={() => store.done(id)}>{t('novie.task.done')}</HerButton>}
            </div>
          )}
        </div>
      </div>
      {/* While she asks, his words here answer that. Otherwise they go to the task. */}
      {(asks || it.can.reply) && <TaskBox store={store} state={state} name={id} placeholder={t(asks ? 'novie.task.answer' : 'novie.task.reply')} busy={store.busy(asks ? 'answer' : 'reply', id)} send={(text) => { if (asks) store.answer(id, asks.entry, { text }); else store.reply(id, text); }} />}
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
function Said({ task, store, tab, older }: { task: Task; store: NovieTasksStore; tab: NovieTab; older: boolean }) {
  const t = useT(), last = task.record.filter((e) => e.kind === 'result').at(-1);
  // A failure has no entry of its own to look at: its reason stands above.
  const failed = task.state === 'failed' && task.opened < task.outcome;
  const open = task.record.filter((e) => !(e.kind === 'question' && e.answer === null && task.state === 'needs_you') && !(e.kind === 'line' && e.text === task.line && e === task.record.at(-1)));
  return (
    <section aria-label={t('novie.task.said')} className="nk-record">
      {task.older && <HerButton kind="text" data-task-lines="" disabled={older} onClick={() => void store.readOlder(task.task)}>{t('novie.task.olderLines')}</HerButton>}
      {open.map((e) => { const line = <Entry key={e.entry} entry={e} tab={tab} />; return e === last && task.opened < task.outcome && !failed ? <Opened key={e.entry} id={`${task.task} ${task.outcome}`} tell={() => store.opened(task.task, task.outcome)}>{line}</Opened> : line; })}
      {failed && <Opened id={`${task.task} ${task.outcome}`} tell={() => store.opened(task.task, task.outcome)}><p className="nk-event">{t('novie.task.s.failed')}</p></Opened>}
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
function Entry({ entry: e, tab }: { entry: TaskEntry; tab: NovieTab }) {
  const t = useT(), when = formatTime(new Date(e.at));
  if (e.kind === 'event') return e.event && e.event !== 'unknown' ? <p className="nk-event" data-entry={e.event}>{t(`novie.task.e.${e.event}`)} · {when}</p> : null;
  const name = t(e.who === 'him' ? 'novie.task.you' : 'novie.task.her');
  return (
    <article className="nk-entry" data-entry={e.kind} data-who={e.who} aria-label={`${name}, ${when}`}>
      <p className="nk-whose" aria-hidden>{name} · {when}</p>
      {e.text && <p className="nk-words" dir="auto">{plain(e.text)}</p>}
      {e.kind === 'question' && e.answer && <p className="nk-whose" dir="auto">{t('novie.task.answered', { answer: plain(e.answer) })}</p>}
      {e.files && <p className="nk-whose">{formatList(e.files.map(plain))}</p>}
      {e.made && <NovieMadeCards made={e.made} store={tab.made} />}
    </article>
  );
}

/** Her question about a task. An answer, and never an "Allow": that is another card, with its own rules (ApprovalCard), and shares nothing with this one. */
function Question({ task, entry, words, choices, store, below = false }: { task: string; entry: string; words: string; choices: string[]; store: NovieTasksStore; below?: boolean }) {
  const t = useT(), state = useTasksOf(store), busy = store.busy('answer', task), head = useId(), why = state.why[task];
  return (
    <section className="nk-question" data-task-question={entry} aria-labelledby={head}>
      <p id={head} className="nk-words" dir="auto">{plain(words)}</p>
      {choices.length > 0 && <div className="nk-acts">{choices.map((c, i) => <HerButton key={i} kind="pill" data-task-choice={i} disabled={busy} onClick={() => store.answer(task, entry, { choice: i })}><span dir="auto">{plain(c)}</span></HerButton>)}</div>}
      <p className="nk-whose">{t('novie.task.own')}</p>
      {!below && <Way task={task} store={store} why={why} />}
    </section>
  );
}

/** The box at the foot, for a new task or for words to one. What he types stays his until it is with her. */
function TaskBox({ store, state, name, placeholder, busy, send }: { store: NovieTasksStore; state: TasksState; /** The task, `''` for a new one. */ name: string; placeholder: string; busy: boolean; send: (text: string) => void }) {
  const t = useT(), { sendKey } = useAccountPreferences(), draft = state.drafts[name] ?? '', long = [...draft].length > 4000, box = useRef<HTMLTextAreaElement>(null);
  const go = () => { if (draft.trim() && !busy && !long) { send(draft); if (window.matchMedia?.('(hover: hover) and (pointer: fine)').matches) box.current?.focus(); } };
  return (
    <div className="nk-box" data-task-box={name || 'new'}>
      <Way task={name} store={store} why={long ? 'too_large' : state.why[name]} />
      <form onSubmit={(e) => { e.preventDefault(); go(); }}>
        <Textarea ref={box} rows={1} autoComplete="off" value={draft} placeholder={placeholder} aria-label={placeholder} className="nk-field" onChange={(e) => store.type(name, e.target.value)}
          onKeyDown={(e) => { if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) !== 'send') return; e.preventDefault(); go(); }} />
        <HerButton kind="go" type="submit" icon={<ArrowUp />} label={t('common.send')} data-task-send="" disabled={!draft.trim() || busy || long} />
      </form>
    </div>
  );
}
/** What became of the last thing he did here: on its way, nobody knows, or why it didn't count. */
function Way({ task, store, why }: { task: string; store: NovieTasksStore; why: TasksState['why'][string] | undefined }) {
  const t = useT(), state = useTasksOf(store), tries = state.tries.filter((x) => (x.task ?? '') === task && x.act !== 'opened'), lost = tries.find((x) => x.how === 'lost');
  return (
    <>
      <p role="status" className="nt-note" data-task-going={tries.length ? '' : undefined}>{lost ? t('novie.task.why.lost') : tries.length ? t('novie.sending') : ''}</p>
      {lost && <div className="nk-acts"><HerButton kind="pill" data-task-again="" onClick={() => store.again(lost.write)}>{t('common.tryAgain')}</HerButton><HerButton kind="pill" data-task-drop="" onClick={() => store.drop(lost.write)}>{t('novie.task.leave')}</HerButton></div>}
      <p role="alert" className="nt-note" data-task-why={why}>{why && t(`novie.task.why.${why}`)}</p>
    </>
  );
}

// ── The page, in today's look ─────────────────────────────────────────────────────────────

/** `#/agents/our-tasks` and `#/agents/our-tasks/<id>`. It stands in the place of the talk and never over it: nothing of the talk is drawn then, so nothing there counts as seen and no
 *  question of hers can be allowed from here. Locked, out of reach for the first time, or a door without tasks: `closed` is drawn, which is the talk with its lock. */
export function OurTasks({ id, tab: given, closed }: { id?: string; tab?: NovieTab; closed: ReactNode }) {
  const t = useT(), { tab, open, state } = useHers(given), back = id ? tab.tasks.wayBack(id) : null;
  if (!open || !state.on) return closed;
  const home = id ? { label: t('novie.task.list'), onClick: openTasks } : { label: 'Novie', onClick: () => goPath('agents') };
  return (
    <SurfaceLayout bare runs calm title={id ? '' : t('novie.task.list')} back={home}
      actions={back && <HerButton kind="round" icon={<MessageCircle />} label={t('novie.task.back')} data-task-from="" onClick={back} />}>
      {id ? <NovieTask key={id} id={id} tab={given} /> : <NovieTasks tab={given} />}
    </SurfaceLayout>
  );
}

// ── In the talk ───────────────────────────────────────────────────────────────────────────

/** The names of the tasks an answer of hers has started or changed, above it. */
export function TaskLinks({ tasks }: { tasks: NamedTask[] }) {
  const t = useT();
  return <ul className="nk-links" aria-label={t('novie.task.named')}>{tasks.map((x) => <li key={x.task}><HerButton kind="text" icon={<ListChecks />} data-task-link={x.task} onClick={() => openTask(x.task)}><span dir="auto">{plain(x.title)}</span></HerButton></li>)}</ul>;
}
/** The name of the task that a message has come back from, and below her words what it wants of him. The words themselves are hers and stand as any others. */
export function TaskCameBack({ back, words, store, children }: { back: TaskBack; words: string; store: NovieTasksStore; children: ReactNode }) {
  const t = useT(), state = useTasksOf(store), row = state.list?.rows.find((r) => r.task === back.task), it = state.tasks[back.task]?.it ?? null;
  const entry = back.kind === 'question' ? it?.record.find((e) => e.entry === back.question) : undefined, answer = back.kind === 'question' ? back.answer ?? entry?.answer ?? null : null;
  // Open only while the door says that the task needs him: an answer on another device, or a Stop, closes it here as well.
  const over = back.kind === 'question' && (answer !== null || (!!row && row.state !== 'needs_you') || (!!entry && it?.state !== 'needs_you'));
  const unsure = over && answer === null && !entry;
  useEffect(() => { if (unsure) void store.read(back.task); }, [unsure, store, back.task]);
  const name = it?.title ?? row?.title;
  return (
    <div data-task-back={back.kind}>
      {name && <TaskLinks tasks={[{ task: back.task, title: name }]} />}
      {back.kind === 'question' && !over ? <Question task={back.task} entry={back.question} words={words} choices={back.choices} store={store} /> : children}
      {over && <p className="nk-whose" data-task-over="" dir="auto">{answer !== null ? t('novie.task.answered', { answer: plain(answer) }) : t('novie.task.over')}</p>}
      {back.kind === 'result' && <HerButton kind="go" data-task-look="" onClick={() => openTask(back.task)}>{t('novie.task.look')}</HerButton>}
    </div>
  );
}
