// Tasks in the new front end (concept port of noevia.html v61: `board`, `row`, `inside`):
// concept markup, sizes, glass cards, state washes and multi-column desktop grid connected to the real store.
// Logic for questions, cards, Stop and data stays untouched in data/novie-tasks.ts and surfaces/NovieTasks.tsx.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Chip } from './Chip';
import { asksNow, asksToRun, findTasks, groupOf, type NovieTasksStore, type Task, type TaskRow, type TasksState } from '../../data/novie-tasks';
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { useRunFoot } from '../../lib/run-foot';
import { goPath } from '../../shell/routes';
import { SurfaceLayout } from '../../shell/SurfaceLayout';
import { TASKS_SUB } from '../../shell/nav-tasks';
import { activeLocale, useT, type Translate } from '../../i18n';
import { NovieMadeOpen } from '../../surfaces/NovieMade';
import { AskAboveBox } from '../../surfaces/NovieChat';
import { Along, Known, nextOf, plain, reason, standing, Talk, TaskBox, Unreached, useClock, useHers, Way } from '../../surfaces/NovieTasks';
import { asButtons, HisAnswer } from '../HisAnswer';
import { Sky } from '../Sky';
import { skyOf } from './lights';
import { Schedules } from './Schedules';
import '../../i18n/common';
import '../../i18n/novie';
import '../../i18n/nextTasks';
import './next-tasks.css';

const GROUPS = ['needs_you', 'ready', 'working', 'waiting', 'put_off', 'unknown', 'failed', 'done'] as const;
/** As on the page, from top to bottom: "3 of 7" and "Next" go by it. */
export const inOrder = (rows: readonly TaskRow[]): TaskRow[] => GROUPS.flatMap((g) => rows.filter((r) => groupOf(r.state) === g));
const open = (id: string): void => goPath('agents', TASKS_SUB, id);
/** Where he was in the list when he opened a task. It lives as long as the page. */
let left: { top: number; task: string } | null = null;

/** An upright bar, never a round mark: yellow needs him, green is ready, white works. Beside a word that says the same. */
const MARK: Partial<Record<TaskRow['state'], string>> = { needs_you: 'needs', ready: 'ready', working: 'working' };
const Bar = ({ state }: { state: TaskRow['state'] }) => <span aria-hidden className="nx-mark nxt-seat" data-state={MARK[state] ?? 'waiting'} />;

/** All tasks, or one of them. Locked, the frame stands in front of this page (WhileLocked). */
export function NextTasks({ id, tab: given }: { id?: string; tab?: NovieTab }) {
  const t = useT(), { tab, her, open: isOpen, store, state } = useHers(given), shown = isOpen && state.on, foot = useRunFoot(), it = id ? state.tasks[id]?.it ?? null : null;
  useEffect(() => store.looks(), [store]);
  // The planet behind them: it turns only while one really works. What is being checked nobody can tell, and then all of it stands still, as it was.
  const sky = useMemo(() => skyOf(shown, state), [shown, state]);
  if (her.at === 'locked') return null;
  // On a computer the list stays beside the task; on a phone each has the page for itself (next-tasks.css).
  return (
    <SurfaceLayout bare runs calm title={t('nextTasks.title')}>
      <div className="nt nxt" data-next-tasks={shown ? '' : undefined} data-inside={shown && id ? '' : undefined} data-asks={shown && id && her.card?.task === id ? '' : undefined}>
        <Sky picture="planet" task={id ? state.list?.rows.find((r) => r.task === id) ?? it : null} works={sky.works} tasks={sky.tasks} done={sky.done} known={sky.known} />
        {shown
          ? <>
            <div className={`nxt-ws${id ? ' is-open' : ''}`}>
              <Board state={state} store={store} tab={tab} at={id ?? null} />
              {id && <Inside key={id} id={id} her={her} tab={tab} store={store} state={state} />}
            </div>
            {/* One box for the whole page: for a new task, or for the one that is open. What scrolls runs on under it. */}
            {(!id || it) && <div ref={foot} className="run-foot nt-foot-run" data-sky-floor={id && her.card?.task === id ? '' : undefined}>{/* Her command to allow: the card, the room and the guard of the talk (AskAboveBox), and only for the command of this very task. Nothing else stands below then. */}
              {it && id && <AskAboveBox key={id} state={her.card && her.card.task !== id ? { ...her, card: null } : her} tab={tab} stop={it.can.stop ? { off: store.busy('stop', id) || it.stopping, under: store.busy('stop', id) || it.stopping, go: () => store.stop(id), why: state.why[id] ? t(`novie.task.why.${state.why[id]}`) : null } : null} />}
              {it && id
              ? <Foot it={it} id={id} store={store} state={state} t={t} />
              : <>{state.why[''] === 'one_at_a_time' && <p className="nxt-later nxt-no-line" data-task-no-line="">{t('nextTasks.noLine')}</p>}<TaskBox floor store={store} state={state} name="" placeholder={t('nextTasks.add')} busy={store.busy('add')} send={(text) => store.add(text)} /></>}</div>}
          </>
          : <Closed her={her} tab={tab} state={state} />}
      </div>
    </SurfaceLayout>
  );
}

/** Out of reach, not kept on this server, or not said yet: each its own sentence, and never "no tasks". It stands where the list would, under the same picture. */
function Closed({ her, tab, state }: { her: NovieState; tab: NovieTab; state: TasksState }) {
  const t = useT(), lost = !state.none && (her.at === 'unreachable' || state.lost);
  return (
    <div className="nxt-ws">
      <section className="nxt-list" aria-label={t('nextTasks.title')}>
        <div data-sky-scroll="" className="nxt-scroll run-scroll">
          <div className="nxt-board-page">
            <div data-sky-stage="" aria-hidden="true" />
            <h2 className="nx-title nxt-big">{t(lost ? 'nextTasks.cantTell' : 'nextTasks.title')}</h2>
            {state.none ? <p className="nxt-sub" data-next-tasks="off">{t('novie.task.off')}</p>
              : lost ? <div data-next-tasks="lost"><Unreached unloaded={her.at === 'open' && state.unloaded} again={() => tab.open()} /></div>
                : <p role="status" className="nxt-sub" data-next-tasks="soon">{t('common.loading')}</p>}
          </div>
        </div>
      </section>
    </div>
  );
}

/** The list alone, beside the talk on a computer: no box and nothing for the sky, both are the talk's there. Nothing while nobody can say, or without tasks. */
export function TasksBeside({ tab: given }: { tab?: NovieTab }) {
  const { tab, open: isOpen, store, state } = useHers(given);
  return isOpen && state.on ? <div className="nxt nxt-beside" data-next-beside=""><Board state={state} store={store} tab={tab} at={null} beside /></div> : null;
}

function Board({ state, store, tab, at, beside = false }: { state: TasksState; store: NovieTasksStore; tab: NovieTab; at: string | null; beside?: boolean }) {
  const t = useT(), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock), { list, lost } = state, [words, setWords] = useState(''), scroll = useRef<HTMLDivElement>(null), [seeks, setSeeks] = useState(false), field = useRef<HTMLInputElement>(null), [plans, setPlans] = useState(false);
  useEffect(() => store.watch(), [store]);
  const rows = useMemo(() => findTasks(list?.rows ?? [], words, activeLocale()), [list, words]), ready = !!list;
  // Back from a task: the same place, with the focus on its row.
  useLayoutEffect(() => {
    if (!ready || at || beside || !left || !scroll.current) return;
    const { top, task } = left, row = scroll.current.querySelector<HTMLElement>(`[data-task="${task}"]`);
    left = null; scroll.current.scrollTop = top; row?.focus({ preventScroll: true });
  }, [ready, at, beside]);
  const go = (task: string) => { left = { top: scroll.current?.scrollTop ?? 0, task }; open(task); };
  // The chip leads into the field it opens.
  useEffect(() => { if (seeks) field.current?.focus(); }, [seeks]);
  const working = list?.rows.filter((r) => r.state === 'working').length ?? 0;
  return (
    <section className="nxt-list" aria-label={t('nextTasks.title')}>
      {/* Scrollable board: the heading scrolls over the planet sky, matching concept `board()`. */}
      <div ref={scroll} data-sky-scroll={at || beside ? undefined : ''} className="nxt-scroll run-scroll">
        <div className="nxt-board-page">
          {!at && !beside && <div data-sky-stage="" aria-hidden="true" />}
          {/* The page's h1 is its name, and the frame gives it (SurfaceLayout). Beside the talk only its name: how many need him stands in the bar. That the list is old or can't be loaded is said below in both. */}
          {beside ? <h2 className="nxt-beside-name">{t('nextTasks.title')}</h2> : (
            <header className="nxt-head">
              <h2 className="nx-title nxt-big" data-next-count={lost ? undefined : list?.needs}>
                {!list ? t('nextTasks.title') : lost ? t('nextTasks.cantTell') : list.needs ? t.plural('nextTasks.needs', list.needs) : t('nextTasks.nothing')}
              </h2>
              {list && !lost && <p className="nx-subtitle nxt-sub">{working ? t.plural('nextTasks.working', working) : t('nextTasks.idle')}</p>}
            </header>
          )}
          <Known state={state} />
          {!list && (lost ? <Unreached unloaded={state.unloaded} again={() => tab.open()} /> : <p role="status">{t('common.loading')}</p>)}
          {!beside && (!!list?.rows.length || plans) && (
            <div className="nx-actions nxt-chips">
              {!!list?.rows.length && <Chip data-task-seeks="" aria-expanded={seeks} onClick={() => { setSeeks(!seeks); setWords(''); }}>{t('nextTasks.search')}</Chip>}
              {/* What repeats runs on Noevia's own agent; its group says so. This leads to the line that adds one. */}
              {plans && <Chip data-task-repeats="" onClick={() => { const line = scroll.current?.querySelector<HTMLElement>('[data-schedule-new]'); line?.scrollIntoView({ block: 'center' }); line?.focus({ preventScroll: true }); }}>{t('nextTasks.repeat')}</Chip>}
            </div>
          )}
          {seeks && !!list?.rows.length && (
            <div className="nxt-find">
              <input ref={field} type="search" className="nxt-search" data-task-search="" value={words} placeholder={t('novie.task.search')} aria-label={t('novie.task.search')} onChange={(e) => setWords(e.target.value)} />
            </div>
          )}
          {list && !lost && !list.rows.length && <p data-task-none="">{t('novie.task.none')}</p>}
          {list && !!list.rows.length && <p role="status" className={rows.length ? 'sr-only' : undefined}>{rows.length ? '' : t('novie.task.noneFound')}</p>}
          <div className="nxt-cols">
            {GROUPS.filter((g) => g !== 'done').map((g) => (
              <Group key={g} name={g} rows={rows} at={at} now={lost ? null : now} go={go} />
            ))}
            {!words && !beside && <Schedules here={setPlans} />}
            <Group name="done" rows={rows} at={at} now={lost ? null : now} go={go} />
          </div>
        </div>
      </div>
    </section>
  );
}

function Group({ name, rows, at, now, go }: { name: (typeof GROUPS)[number]; rows: readonly TaskRow[]; at: string | null; now: number | null; go: (task: string) => void }) {
  const t = useT(), mine = rows.filter((r) => groupOf(r.state) === name);
  if (!mine.length) return null;
  // The dots go on softly behind every card, also behind her question: without the glass they would stand sharp behind its words.
  const washClass = name === 'needs_you' ? ' nx-card-needs' : name === 'ready' ? ' nx-card-ready' : '';
  return (
    <section className="nxt-col" data-task-group={name} aria-label={t(`nextTasks.g.${name}`)}>
      <h2 className="nx-heading nxt-h2">{t(`nextTasks.g.${name}`)}</h2>
      <ul data-sky-glass="" className={`nx-group nxt-group${washClass}`}>
        {mine.map((r) => (
          <li key={r.task}>
            <Row row={r} here={r.task === at} now={now} t={t} go={go} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function Row({ row, here, now, t, go }: { row: TaskRow; here: boolean; now: number | null; t: Translate; go: (task: string) => void }) {
  const next = nextOf(row, t, now !== null);
  return (
    <button type="button" data-row="" className="nx-row nxt-row" data-task={row.task} data-state={row.state} aria-current={here || undefined} onClick={() => go(row.task)}>
      <Bar state={row.state} />
      <b className="nx-row-title nxt-row-b" dir="auto">{plain(row.title)}</b>
      <small className="nx-row-meta nxt-row-small">{standing(row, now, t)}</small>
      {next && <small className="nx-row-meta nxt-row-small" dir="auto" data-whole={asksNow(row) ? '' : undefined}>{plain(next)}</small>}
    </button>
  );
}

/** One task from the inside: its question or result first, then what the two of them said about it, and nothing else. */
function Inside({ id, her, tab, store, state }: { id: string; her: NovieState; tab: NovieTab; store: NovieTasksStore; state: TasksState }) {
  const t = useT(), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock), one = state.tasks[id], it = one?.it ?? null, title = useRef<HTMLHeadingElement>(null), here = !!it;
  useEffect(() => store.watch(id), [store, id]);
  useEffect(() => { if (here) title.current?.focus({ preventScroll: true }); }, [here, id]);
  const all = inOrder(state.list?.rows ?? []), n = all.findIndex((r) => r.task === id), next = all.length > 1 && n >= 0 ? all[(n + 1) % all.length]! : null;
  const top = (
    <nav className="nxt-top" aria-label={t('nextTasks.title')}>
      <Chip data-next-all="" onClick={() => goPath('agents', TASKS_SUB)}>{t('nextTasks.all')}</Chip>
      <span className="nxt-count">{n >= 0 && t('nextTasks.which', { n: String(n + 1), of: String(all.length) })}</span>
      {next ? <Chip data-next-next="" onClick={() => open(next.task)}>{t('nextTasks.next')}</Chip> : <span />}
    </nav>
  );
  if (!it) {
    const how = state.lost ? 'lost' : one?.how ?? 'loading';
    return (
      <section className="nxt-one" data-next-task={how}>
        <div data-sky-scroll="" className="nxt-scroll run-scroll">
          <div className="nxt-tv">
            <div data-sky-stage="" aria-hidden="true" />
            {top}
            {how === 'lost' ? <Unreached unloaded={state.unloaded || !state.lost} again={async () => { await tab.open(); await store.read(id); }} /> : <p role={how === 'loading' ? 'status' : 'alert'}>{t(how === 'gone' ? 'novie.task.why.gone' : 'common.loading')}</p>}
          </div>
        </div>
      </section>
    );
  }
  const at = state.lost || one!.how === 'lost' ? null : now, says = reason(it, t, at !== null), asks = asksNow(it), going = (act: 'stop' | 'done' | 'retry') => store.busy(act, id), works = isOn(it), /* While she asks to run something, Stop stands beside her question. */ stops = it.can.stop && her.card?.task !== id;
  return (
    <section className="nxt-one" data-next-task="here" data-state={it.state} aria-label={plain(it.title)}>
      <NovieMadeOpen store={tab.made} />
      {/* `nt-scroll`: what her question measures its room by (lib/question-room.ts). */}
      <div data-sky-scroll="" className={`nxt-scroll run-scroll${her.card?.task === id ? ' nt-scroll' : ''}`}>
        <div className="nxt-tv">
          <div data-sky-stage="" aria-hidden="true" />
          {top}
          <h1 ref={title} tabIndex={-1} className="nxt-name" dir="auto">{plain(it.title)}</h1>
          <p className="nxt-state" data-task-stands=""><em className="nxt-em" data-state={it.state}>{standing(it, at, t)}</em></p>
          <p role="status" className="sr-only">{standing(it, null, t)}</p>
          <Known state={state} />
          {!state.lost && one!.how === 'lost' && <p role="status" data-task-stale="">{t('novie.task.stale')}</p>}
          {says && <p className="nxt-line" data-task-line="">{says}</p>}
          {it.state === 'put_off' && it.putOff && <p className="nx-prose nxt-line" dir="auto" data-task-put-off="">{plain(it.putOff)}</p>}
          {asks && <Asked task={it} store={store} lost={state.lost} />}
          {it.state === 'ready' && !it.result && it.why !== 'no_words' && <p className="nx-reply nxt-line">{t('nextTasks.belowInTalk')}</p>}
          {(stops || it.can.retry || it.can.done) && (
            <div className="nx-actions nxt-acts">
              {it.can.done && <Chip kind="main" data-task-done="" disabled={state.lost || going('done')} onClick={() => store.done(id)}>{t('novie.task.done')}</Chip>}
              {it.can.retry && (it.state === 'put_off'
                ? <Chip data-task-ask-again="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('novie.task.askAgain')}</Chip>
                : <Chip data-task-retry="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('common.tryAgain')}</Chip>)}
              {stops && <Chip data-task-stop="" disabled={going('stop') || it.stopping} onClick={() => store.stop(id)}>{t(going('stop') || it.stopping ? 'novie.task.stopping' : 'novie.task.stop')}</Chip>}
            </div>
          )}
          {works && it.can.stop && <p className="nxt-later" data-task-later="">{t('nextTasks.later')}</p>}
          {works && it.why !== 'helpers' && <p className="nxt-later" data-task-chat-waits="">{t('novie.task.chatWaits')}</p>}
          <Talk task={it} store={store} tab={tab} older={one!.loadingOlder || state.lost} />
          <Along lines={it.talk ?? []} />
        </div>
      </div>
    </section>
  );
}

/** Her question first, in words that lead nowhere by themselves. A press is an answer to this one question, and never an "Allow". All of her choices are buttons or none is; under them, apart, what is his. */
function Asked({ task, store, lost }: { task: Task; store: NovieTasksStore; lost: boolean }) {
  const t = useT(), busy = lost || store.busy('answer', task.task);
  return (
    <section data-sky-glass="" className="nx-group nx-card-needs nxt-ask" data-task-question={task.round} aria-label={t('nextTasks.g.needs_you')}>
      <h2 dir="auto">{task.question ? plain(task.question) : t('novie.task.asksInTalk')}</h2>
      {asButtons(task.choices) ? (
        <div className="nx-ask-acts">
          <div className="nx-actions nxt-acts">{task.choices.map((c, i) => <Chip key={i} data-task-choice={i} disabled={busy} onClick={() => store.answer(task.task, task.round, { choice: i })}><span dir="auto">{plain(c)}</span></Chip>)}</div>
          <HisAnswer store={store} task={task.task} round={task.round} />
        </div>
      ) : (
        <>
          {task.choices.length > 0 && <ul data-task-choices="text">{task.choices.map((c, i) => <li key={i} dir="auto">{plain(c)}</li>)}</ul>}
          <HisAnswer store={store} task={task.task} round={task.round} />
        </>
      )}
    </section>
  );
}

/** She has it, or may have it. */
const isOn = (it: Task): boolean => it.state === 'waiting' || it.state === 'working' || it.state === 'checking' || asksToRun(it);

function Foot({ it, id, store, state, t }: { it: Task; id: string; store: NovieTasksStore; state: TasksState; t: Translate }) {
  const asks = asksNow(it);
  if (asks || it.can.reply) return <TaskBox floor store={store} state={state} name={id} placeholder={t(asks ? 'novie.task.answer' : 'nextTasks.reply')} asks={asks ? it.round : null} busy={store.busy(asks ? 'answer' : 'reply', id)} send={(text) => { if (asks) store.answer(id, it.round, { text }); else store.reply(id, text); }} />;
  return <div className="nxt-foot" data-sky-floor=""><Way task={id} store={store} why={state.why[id]} /></div>;
}
