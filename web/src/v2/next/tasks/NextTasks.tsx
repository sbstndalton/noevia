// Tasks in the new front end (concept port of noevia.html v61: `board`, `row`, `inside`):
// concept markup, sizes, glass cards, state washes and multi-column desktop grid connected to the real store.
// Logic for questions, cards, Stop and data stays untouched in data/novie-tasks.ts and surfaces/NovieTasks.tsx.
import { Fragment, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Chip } from './Chip';
import { asksNow, asksToRun, findTasks, groupOf, type NovieTasksStore, type Task, type TaskHelp, type TaskLineQueue, type TaskRow, type TasksState, type TaskStep, type TaskTold } from '../../data/novie-tasks';
import { realFileDeps, type FileDeps } from '../../data/novie-files';
import { useFeature } from '../../data/features';
import type { HearDeps } from '../../data/hearing';
import { LONGEST_S } from '../../lib/plain-sound';
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { useRunFoot } from '../../lib/run-foot';
import { goPath } from '../../shell/routes';
import { SurfaceLayout } from '../../shell/SurfaceLayout';
import { TASKS_SUB } from '../../shell/nav-tasks';
import { activeLocale, useT, type Translate } from '../../i18n';
import { NovieMadeOpen, useMade } from '../../surfaces/NovieMade';
import { AskAboveBox } from '../../surfaces/NovieChat';
import { Along, Known, lasts, nextOf, plain, reason, standing, Talk, TaskBox, Unreached, useClock, useHers, Way } from '../../surfaces/NovieTasks';
import { asButtons, HisAnswer } from '../HisAnswer';
import { Sky } from '../Sky';
import { skyOf } from './lights';
import { isDiaryLocation } from '../chat/task-offer';
import { clearAgentOutline, clearAllAgentOutlines } from '../../lib/dots/agent-outline';
import { Schedules } from './Schedules';
import { TaskFileBags } from './files-contract';
import { filesText } from './files-i18n';
import { TaskFilesRow, TaskLineFilesNote, TaskRetryFilesNote, useTaskFiles, useTaskVoice, useTrayReveal } from './files';
import { TaskVersionsStore } from './versions-model';
import { TaskVersionActions, TaskVersionsSection } from './versions';
import '../../i18n/common';
import '../../i18n/next';
import '../../i18n/novie';
import '../../i18n/nextTasks';
import './next-tasks.css';
import './files.css';

const GROUPS = ['needs_you', 'ready', 'working', 'waiting', 'put_off', 'unknown', 'failed', 'done'] as const;
/** As on the page, from top to bottom: "3 of 7" and "Next" go by it. */
export const inOrder = (rows: readonly TaskRow[]): TaskRow[] => GROUPS.flatMap((g) => rows.filter((r) => groupOf(r.state) === g));
const open = (id: string): void => goPath('agents', TASKS_SUB, id);
/** Where he was in the list when he opened a task. It lives as long as the page. */
let left: { top: number; task: string } | null = null;

/** An upright bar, never a round mark: yellow needs him, green is ready, white works. Beside a word that says the same. */
const MARK: Partial<Record<TaskRow['state'], string>> = { needs_you: 'needs', ready: 'ready', working: 'working' };
const Bar = ({ state }: { state: TaskRow['state'] }) => <span aria-hidden className="nx-mark nxt-seat" data-state={MARK[state] ?? 'waiting'} />;

/** N5: keep waiting bags and version drafts alive across route changes away from Tasks (cleared on lock/sign-out). */
const companionStores = new WeakMap<NovieTasksStore, { bags: TaskFileBags; versions: TaskVersionsStore; idRef: { current: string | undefined } }>();
function getCompanions(store: NovieTasksStore, fileDeps?: FileDeps) {
  let entry = companionStores.get(store);
  if (!entry) {
    const idRef: { current: string | undefined } = { current: undefined };
    const bags = new TaskFileBags(fileDeps ?? realFileDeps);
    // P4: match VersionsDeps strictly (`ask`, `uuid`, `locked`, `onTaskUpdated`, `onQueued`).
    const versions = new TaskVersionsStore({
      ask: <T,>(method: 'GET' | 'POST', path: string, body?: unknown) => store.ask<T>(method, path, body),
      uuid: () => store.uuid(),
      locked: () => { bags.clear(); store.locked(); },
      onTaskUpdated: () => { void store.load(); if (idRef.current) void store.read(idRef.current); },
      onQueued: () => { void store.load(); if (idRef.current) void store.read(idRef.current); },
    });
    // T2: clear bags / keep version drafts on lock, and close both on sign-out, even while Tasks is unmounted (e.g. in Chat).
    store.onLifecycle((kind) => {
      if (kind === 'clear') {
        bags.configure(null, false);
        versions.clear(versions.snapshot().drafts);
      } else {
        bags.close();
        versions.close();
        companionStores.delete(store);
      }
    });
    entry = { bags, versions, idRef };
    companionStores.set(store, entry);
  }
  return entry;
}

/** All tasks, or one of them. Locked, the frame stands in front of this page (WhileLocked). */
export function NextTasks({ id, tab: given, fileDeps, hearDeps }: { id?: string; tab?: NovieTab; fileDeps?: FileDeps; hearDeps?: HearDeps }) {
  const t = useT(), { tab, her, open: isOpen, store, state } = useHers(given), shown = isOpen && state.on, foot = useRunFoot(), it = id ? state.tasks[id]?.it ?? null : null;
  const { bags, versions, idRef } = useMemo(() => getCompanions(store, fileDeps), [store, fileDeps]);
  idRef.current = id;
  useEffect(() => {
    if (her.at === 'locked' || !state.filesCap) bags.configure(null, false);
    else bags.configure(state.filesCap, true);
  }, [bags, her.at, state.filesCap]);
  useEffect(() => {
    // N5: keep "Not quite" / "Open again" drafts across a lock, just like other drafts.
    if (her.at === 'locked' || !state.versionsOn) versions.clear(versions.snapshot().drafts);
    else versions.tellSupported(state.rawList);
  }, [versions, her.at, state.versionsOn, state.rawList]);
  useEffect(() => {
    if (!id || !state.versionsOn || !state.rawTasks[id]) return;
    versions.ingestTask(state.rawTasks[id]);
  }, [versions, id, state.versionsOn, state.rawTasks]);
  useEffect(() => store.looks(), [store]);
  // The planet behind them: it turns only while one really works (hers or any other agent's/helper's). Private rounds, sleep hour, Stop, locked, or Diary suppress thinking pictures and agent outlines.
  const sky = useMemo(() => skyOf(shown, state), [shown, state]);
  const herDoing = tab.doing();
  const tasksQuiet =
    her.at !== 'open' ||
    her.mood === 'asleep' ||
    her.mood === 'away' ||
    !!her.live?.asleepUntil ||
    !!her.live?.stopping ||
    !!her.live?.lost ||
    !!tab.awayUntil() ||
    herDoing?.kind === 'own' ||
    herDoing?.kind === 'night' ||
    isDiaryLocation();
  const activeTask = useMemo(() => {
    if (!shown || tasksQuiet || state.lost || !state.list || state.list.rows.some((r) => r.state === 'checking')) return null;
    if (id) {
      const row = state.list.rows.find((r) => r.task === id) ?? it;
      return row && row.state === 'working' && !row.stopping ? row : null;
    }
    const workingRows = state.list.rows.filter((r) => r.state === 'working' && !r.stopping);
    return workingRows.find((r) => r.step && r.step !== 'shortening' && Object.hasOwn(STEP_LABEL, r.step)) ?? workingRows[0] ?? null;
  }, [shown, tasksQuiet, state.lost, state.list, id, it]);
  const outlineKey = activeTask && !tasksQuiet ? activeTask.task : null;
  useEffect(() => {
    if (tasksQuiet) {
      clearAllAgentOutlines();
      return;
    }
    if (id && (!activeTask || activeTask.task !== id)) {
      clearAgentOutline(id);
    }
  }, [tasksQuiet, id, activeTask]);
  if (her.at === 'locked') return null;
  // On a computer the list stays beside the task; on a phone each has the page for itself (next-tasks.css).
  return (
    <SurfaceLayout bare runs calm title={t('nextTasks.title')}>
      <div className="nt nxt" data-next-tasks={shown ? '' : undefined} data-inside={shown && id ? '' : undefined} data-asks={shown && id && her.card?.task === id ? '' : undefined}>
        <Sky picture="planet" task={activeTask} works={tasksQuiet ? false : sky.works} tasks={tasksQuiet ? [] : sky.tasks} done={tasksQuiet ? [] : sky.done} known={!tasksQuiet && sky.known} asks={!!(id && her.card?.task === id)} outlineKey={outlineKey} suppressed={tasksQuiet} />
        {shown
          ? <>
            <div className={`nxt-ws${id ? ' is-open' : ''}`}>
              <Board state={state} store={store} tab={tab} at={id ?? null} />
              {id && <Inside key={id} id={id} her={her} tab={tab} store={store} state={state} versions={versions} />}
            </div>
            {/* One box for the whole page: for a new task, or for the one that is open. What scrolls runs on under it. */}
            {(!id || it) && <div ref={foot} className="run-foot nt-foot-run" data-sky-floor={id && her.card?.task === id ? '' : undefined}>{/* Her command to allow: the card, the room and the guard of the talk (AskAboveBox), and only for the command of this very task. Nothing else stands below then. */}
              {it && id && <AskAboveBox key={id} state={her.card && her.card.task !== id ? { ...her, card: null } : her} tab={tab} stop={it.can.stop ? { off: store.busy('stop', id) || it.stopping, under: store.busy('stop', id) || it.stopping, go: () => store.stop(id), why: state.why[id] && state.why[id] !== 'line_full' ? t(`novie.task.why.${state.why[id]}`) : null } : null} />}
              {it && id
              ? <Foot key={id} it={it} id={id} cardHere={her.card?.task === id} tab={tab} store={store} state={state} bags={bags} hearDeps={hearDeps} t={t} />
              : <NextTaskBox
                floor
                tab={tab}
                store={store}
                state={state.why[''] === 'line_full' ? { ...state, why: Object.fromEntries(Object.entries(state.why).filter(([k]) => k !== '')) } : state}
                name=""
                mode="add"
                placeholder={t('nextTasks.add')}
                busy={store.busy('add')}
                bags={bags}
                hearDeps={hearDeps}
                aboveNotes={
                  <>
                    {state.why[''] === 'one_at_a_time' && !state.line && <p className="nxt-no-line" data-task-no-line="">{t('nextTasks.noLine')}</p>}
                    {state.why[''] === 'line_full' && <p role="alert" className="nxt-no-line" data-task-line-full="">{t('nextTasks.line.full', { max: String(state.line?.max ?? 20) })}</p>}
                    {state.line && state.list?.rows.some((r) => r.state === 'working') && !state.why[''] && <p className="nxt-no-line" data-task-adds-line="">{t('nextTasks.line.adds')}</p>}
                  </>
                }
                send={(text, files, onRefuseFiles) => store.add(text, files, onRefuseFiles)}
              />}</div>}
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
              <Fragment key={g}>
                <Group name={g} rows={rows} line={state.line} at={at} now={lost ? null : now} go={go} />
                {g === 'waiting' && state.line && state.line.rows.length > 0 && !beside && (
                  <WaitingLineGroup line={state.line} store={store} lost={lost} />
                )}
              </Fragment>
            ))}
            {!words && !beside && <Schedules here={setPlans} />}
            <Group name="done" rows={rows} line={state.line} at={at} now={lost ? null : now} go={go} />
          </div>
        </div>
      </div>
    </section>
  );
}

function WaitingLineGroup({ line, store, lost }: { line: TaskLineQueue; store: NovieTasksStore; lost: boolean }) {
  const t = useT();
  const anyFits = line.rows.some((r) => r.fits);
  const firstFitIdx = line.rows.findIndex((r) => r.fits);
  const whyKey = line.why === null ? 'nextTasks.line.why.soon' : `nextTasks.line.why.${line.why}` as const;
  return (
    <section className="nxt-col" data-task-line-group="" aria-label={t('nextTasks.line.title')}>
      <h2 className="nx-heading nxt-h2">{t('nextTasks.line.title')}</h2>
      {anyFits && <p className="nxt-line-why" data-task-line-why={line.why ?? 'soon'}>{t(whyKey)}</p>}
      <ul data-sky-glass="" className="nx-group nxt-group">
        {line.rows.map((row, idx) => (
          <li key={row.task} data-line-row={row.task} data-line-kind={row.kind} data-line-fits={row.fits ? undefined : 'false'}>
            <div className="nx-row nxt-row nxt-row-static">
              <span aria-hidden className="nx-mark nxt-seat" data-state="waiting" />
              <b className="nx-row-title nxt-row-b" dir="auto">{plain(row.title)}</b>
              <small className="nx-row-meta nxt-row-small">
                {idx + 1}{row.kind !== 'add' ? ` · ${t(`nextTasks.line.kind.${row.kind}` as const)}` : ''}
              </small>
              {!row.fits && (row.filesGone ? <TaskLineFilesNote /> : <small className="nx-row-meta nxt-row-small" data-line-no-fit="">{t('nextTasks.line.noLongerFits')}</small>)}
            </div>
            <div className="nxt-row-acts">
              {row.fits && (
                <Chip
                  kind={idx === firstFitIdx || line.why === 'failed' ? 'main' : undefined}
                  data-line-start=""
                  disabled={lost || store.busy('start', row.task)}
                  onClick={() => store.startNow(row.task)}
                >
                  {t('nextTasks.line.start')}
                </Chip>
              )}
              {row.fits && idx > 0 && (
                <Chip
                  data-line-up=""
                  disabled={lost || store.busy('move', row.task)}
                  onClick={() => store.moveUp(row.task)}
                >
                  {t('nextTasks.line.up')}
                </Chip>
              )}
              <Chip
                data-line-back=""
                disabled={lost || store.busy('take_back', row.task)}
                onClick={() => store.takeBack(row.task)}
              >
                {t('nextTasks.line.back')}
              </Chip>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}

function Group({ name, rows, line, at, now, go }: { name: (typeof GROUPS)[number]; rows: readonly TaskRow[]; line: TaskLineQueue | null; at: string | null; now: number | null; go: (task: string) => void }) {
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
            <Row row={r} lineRow={line?.rows.find((lr) => lr.task === r.task) ?? null} here={r.task === at} now={now} t={t} go={go} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function Row({ row, lineRow, here, now, t, go }: { row: TaskRow; lineRow: TaskLineQueue['rows'][number] | null; here: boolean; now: number | null; t: Translate; go: (task: string) => void }) {
  const next = lineRow ? t(lineRow.fits ? 'nextTasks.line.rowWaits' : 'nextTasks.line.noLongerFits') : nextOf(row, t, now !== null);
  return (
    <button type="button" data-row="" className="nx-row nxt-row" data-task={row.task} data-state={row.state} aria-current={here || undefined} onClick={() => go(row.task)}>
      <Bar state={row.state} />
      <b className="nx-row-title nxt-row-b" dir="auto">{plain(row.title)}</b>
      <small className="nx-row-meta nxt-row-small">{standing(row, now, t)}</small>
      {next && <small className="nx-row-meta nxt-row-small" dir="auto" data-whole={!lineRow && asksNow(row) ? '' : undefined}>{plain(next)}</small>}
    </button>
  );
}

/** One task from the inside: its question or result first, then what the two of them said about it, and nothing else. */
function Inside({ id, her, tab, store, state, versions }: { id: string; her: NovieState; tab: NovieTab; store: NovieTasksStore; state: TasksState; versions: TaskVersionsStore }) {
  const t = useT(), { cards: madeCards } = useMade(tab.made), clock = useMemo(() => () => tab.clock(), [tab]), now = useClock(clock), one = state.tasks[id], it = one?.it ?? null, title = useRef<HTMLHeadingElement>(null), here = !!it;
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
  const queued = state.line?.rows.find((r) => r.task === id) ?? null;
  const at = state.lost || one!.how === 'lost' ? null : now, says = reason(it, t, at !== null), asks = !queued && asksNow(it), going = (act: 'stop' | 'done' | 'retry') => store.busy(act, id), works = isOn(it), /* While she asks to run something, Stop stands beside her question. */ stops = it.can.stop && her.card?.task !== id;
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
          {queued && !queued.fits ? (
            <div className="nxt-line" data-task-in-line="stale">
              {queued.filesGone ? <TaskLineFilesNote /> : <p className="m-0">{t('nextTasks.line.noLongerFits')}</p>}
              <div className="nx-actions nxt-acts">
                <Chip data-line-back="" disabled={state.lost || store.busy('take_back', id)} onClick={() => store.takeBack(id)}>{t('nextTasks.line.back')}</Chip>
              </div>
            </div>
          ) : queued && (
            <p className="nxt-line" data-task-in-line={queued.kind}>{t(
              queued.kind === 'answer' ? 'nextTasks.line.answerWaits'
                : queued.kind === 'reply' ? 'nextTasks.line.replyWaits'
                  : queued.kind === 'not_quite' ? 'nextTasks.line.notQuiteWaits'
                    : queued.kind === 'reopen' ? 'nextTasks.line.reopenWaits'
                      : 'nextTasks.line.rowWaits'
            )}</p>
          )}
          {asks && <Asked task={it} store={store} lost={state.lost} />}
          {/* When turning versions on against a real door, verify once that the made-file route still serves older-version files. */}
          {state.versionsOn && (
            <TaskVersionsSection
              taskId={id}
              taskTitle={it.title}
              state={it.state}
              store={versions}
              lost={state.lost}
              fileStates={madeCards}
              onOpenFile={(file) => { void tab.made.look(file); }}
              onSaveFile={(file) => { void tab.made.save(file); }}
            />
          )}
          {!it.can.retry && it.retryFilesGone && <TaskRetryFilesNote />}
          {!it.can.retry && it.retryWhy === 'not_kept' && <p role="status" className="nxt-later" data-task-retry-not-kept="">{t('nextTasks.retryNotKept')}</p>}
          {/* P6: Stop and Done NEVER depend on versions/TaskVersionActions; only Not quite and Open again do. */}
          {(stops || it.can.retry || it.can.done || state.versionsOn) && (
            <div className="nx-actions nxt-acts">
              {it.can.done && <Chip kind="main" data-task-done="" disabled={state.lost || going('done')} onClick={() => store.done(id)}>{t('novie.task.done')}</Chip>}
              {it.can.retry && (it.state === 'put_off'
                ? <Chip data-task-ask-again="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('novie.task.askAgain')}</Chip>
                : <Chip data-task-retry="" disabled={state.lost || going('retry')} onClick={() => store.retry(id)}>{t('common.tryAgain')}</Chip>)}
              {stops && <Chip data-task-stop="" disabled={going('stop') || it.stopping} onClick={() => { store.stop(id); versions.stopWin(id); }}>{t(going('stop') || it.stopping ? 'novie.task.stopping' : 'novie.task.stop')}</Chip>}
              {state.versionsOn && (
                <TaskVersionActions
                  taskId={id}
                  state={it.state}
                  store={versions}
                  lost={state.lost}
                />
              )}
            </div>
          )}
          <StepsSection task={it} now={at} />
          <HelpsSection helps={it.state === 'working' ? it.helps : null} />
          <Talk task={it} store={store} tab={tab} older={one!.loadingOlder || state.lost} />
          <ToldList told={it.told} />
          {works && it.can.tell ? <p className="nxt-later" data-task-tell-hint="">{t('nextTasks.tell.hint')}</p> : works && it.can.stop && !it.can.reply && !asks && <p className="nxt-later" data-task-later="">{t('nextTasks.later')}</p>}
          {works && it.why !== 'helpers' && <p className="nxt-later" data-task-chat-waits="">{t('novie.task.chatWaits')}</p>}
          <Along lines={it.talk ?? []} />
        </div>
      </div>
    </section>
  );
}

const STEP_LABEL = {
  planning: 'next.step.planning',
  memory: 'next.step.memory',
  reading: 'next.step.reading',
  looking: 'next.step.looking',
  listening: 'next.step.listening',
  searching: 'next.step.searching',
  browsing: 'next.step.browsing',
  writing: 'next.step.writing',
  drawing: 'next.step.drawing',
  terminal: 'next.step.terminal',
  screen: 'next.step.screen',
  helping: 'next.step.helping',
  asking: 'next.step.asking',
  thinking: 'next.step.thinking',
  shortening: 'nextTasks.steps.shortening',
} as const satisfies Record<TaskStep, string>;

/** Steps so far without words (Security: kind, state and times only). Collapsible as in the prototype ("Worked for" / "Show steps"). */
function StepsSection({ task, now }: { task: Task; now: number | null }) {
  const t = useT(), [open, setOpen] = useState(false), listId = useId(), steps = task.steps;
  if (!steps || (!steps.list.length && !steps.more)) return null;
  const working = task.state === 'working';
  const doneCount = steps.list.filter((s) => s.state === 'done').length;
  // Y1 / N9: for ended states (ready/put_off/failed/stopped) task.since marks when she ended; never use task.updated (Done moves it later).
  // In other states (e.g. done), if any step lacks `ended`, show the count of done steps instead of a partial duration.
  const endedState = task.state === 'ready' || task.state === 'put_off' || task.state === 'failed' || task.state === 'stopped';
  const hasOpenStep = steps.list.some((s) => !s.ended);
  const firstStep = steps.list.reduce((m, s) => (s.since > 0 && s.since < m ? s.since : m), Number.POSITIVE_INFINITY);
  const lastEnded = steps.list.reduce((m, s) => {
    const end = s.ended ?? (endedState && task.since > s.since ? task.since : 0);
    return end > m ? end : m;
  }, 0);
  const summary = working && now !== null && Number.isFinite(firstStep) && now - firstStep >= 60_000
    ? t('novie.task.workingFor', { time: lasts(firstStep, now) })
    : !working && (endedState || !hasOpenStep) && Number.isFinite(firstStep) && lastEnded > firstStep && lastEnded - firstStep >= 60_000
      ? t('nextTasks.steps.workedFor', { time: lasts(firstStep, lastEnded) })
      : doneCount > 0
        ? t.plural('nextTasks.steps.done', doneCount)
        : t('nextTasks.steps.title');
  const shown = open ? steps.list : working ? steps.list.filter((s) => s.state === 'started') : [];
  return (
    <section className="nxt-steps" data-task-steps-section="" aria-label={t('nextTasks.steps.title')}>
      <button type="button" className="nxt-worked" data-task-steps-toggle="" aria-expanded={open} aria-controls={listId} onClick={() => setOpen((was) => !was)}>
        <span>{summary}</span>
        <span>{t(open ? 'nextTasks.steps.hide' : 'nextTasks.steps.show')}</span>
      </button>
      {(open || shown.length > 0) && (
        <ol id={listId} className="nxt-step-list" data-task-steps="">
          {open && steps.more && <li className="nxt-step-more" data-task-steps-more="">{t('nextTasks.steps.more')}</li>}
          {shown.map((s, i) => (
            <li key={`${s.kind}-${s.since}-${i}`} data-task-step={s.kind} data-step-state={s.state} className={working && s.state === 'started' ? 'is-now' : s.state === 'failed' ? 'is-failed' : undefined}>
              <span>{t(STEP_LABEL[s.kind])}</span>
              {s.state === 'done' && <span className="nxt-step-state">{t('nextTasks.steps.stateDone')}</span>}
              {s.state === 'failed' && <span className="nxt-step-state">{t('nextTasks.steps.stateFailed')}</span>}
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}

/** Who helps with this task; shown independently of `steps` so `why: "helpers"` still shows helpers after her answer finishes. */
function HelpsSection({ helps }: { helps: TaskHelp[] | null | undefined }) {
  const t = useT();
  if (!helps || !helps.length) return null;
  return (
    <div className="nxt-crew" data-task-helps="">
      {helps.map((h, i) => (
        <p key={`${h.who}-${h.where ?? 'none'}-${h.since}-${i}`} data-task-help={h.who} data-help-where={h.where ?? undefined}>
          <b>{h.who === 'helper' ? t.plural('nextTasks.help.helper', h.count) : t('nextTasks.help.biggerModel')}</b>
          {h.where === 'home' && <span>{t('nextTasks.help.onDevice')}</span>}
          {h.where === 'cloud' && <span>{t('nextTasks.help.cloud')}</span>}
        </p>
      ))}
    </div>
  );
}

const TOLD_KEY = {
  waits: 'nextTasks.told.waits',
  read: 'nextTasks.told.read',
  next: 'nextTasks.told.next',
  not_read: 'nextTasks.told.notRead',
} as const satisfies Record<TaskTold['state'], string>;

/** Messages he sent into a running task, newest last, in memory only. */
function ToldList({ told }: { told: TaskTold[] | undefined }) {
  const t = useT();
  if (!told || !told.length) return null;
  return (
    <section className="nxt-told" data-task-told="" aria-label={t('nextTasks.told.label')}>
      {told.map((x) => (
        <article key={x.write} className="nxt-told-item" data-told-write={x.write} data-told-state={x.state}>
          <p className="nxt-told-text" dir="auto">{plain(x.text)}</p>
          <p className="nxt-told-state" role="status">{t(TOLD_KEY[x.state])}</p>
        </article>
      ))}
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

const TELL_MAX_BYTES = 4 * 1024;
const HEAR_WHY_KEY = {
  refused: 'voice.refused', not_ready: 'voice.notReady', reload: 'voice.reload', none: 'voice.none',
  in_use: 'voice.inUse', cannot: 'voice.cannot', nothing: 'voice.nothing', too_long: 'voice.tooLong',
  busy: 'voice.busy', no_room: 'voice.noRoom', away: 'voice.away', broken: 'voice.broken',
} as const;
const clockOf = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;

/** Tasks box with speaking enabled wherever `novieHears` is on, and files enabled only when `GET /tasks` advertises `files` (never during `tell`). */
function NextTaskBox({ tab, store, state, name, mode, placeholder, asks = null, cardHere = false, hidden = false, floor, maxBytes, busy, bags, hearDeps, aboveNotes, send }: {
  tab: NovieTab; store: NovieTasksStore; state: TasksState; name: string; mode: 'add' | 'reply' | 'answer' | 'tell';
  placeholder: string; asks?: number | null; cardHere?: boolean; hidden?: boolean; floor?: boolean; maxBytes?: number; busy: boolean;
  bags: TaskFileBags; hearDeps?: HearDeps; aboveNotes?: ReactNode; send: (text: string, files?: string[], onRefuseFiles?: (spent: boolean) => void) => void;
}) {
  const t = useT();
  const locale = t.locale;
  const mayHear = useFeature('novieHears').on || !!hearDeps;
  const cap = mode === 'tell' ? null : state.filesCap;
  const filesOn = cap !== null;
  const boxRef = useRef<HTMLTextAreaElement>(null);
  const pickerRef = useRef<HTMLInputElement>(null);
  const trayRef = useRef<HTMLDivElement>(null);
  const draft = state.drafts[name] ?? '';
  const draftRef = useRef(draft);
  draftRef.current = draft;

  const { files, tooMany, ready, hasError, uploading } = useTaskFiles(bags, name);
  const { hearing, at, seconds, why: hearWhy } = useTaskVoice(
    (sound, signal) => tab.writeDown(sound, signal),
    () => draftRef.current,
    (text) => store.type(name, text),
    boxRef,
    hearDeps,
  );
  const errorKeys = files.filter((f) => f.why).map((f) => f.key).join('|');
  useTrayReveal(trayRef, at !== 'off', hearWhy, errorKeys);
  useEffect(() => { if (!mayHear && at !== 'off') hearing.cancel(); }, [mayHear, at, hearing]);
  useEffect(() => { if (cardHere) hearing.hidden(); }, [cardHere, hearing]);

  const listening = at === 'listening';
  const hearStatus = at === 'off' ? '' : filesText(listening ? 'voice.listening' : at === 'asking' ? 'voice.asking' : 'voice.writing', undefined, locale);
  const hasReady = filesOn && files.some((f) => f.id !== null);
  const allowEmpty = filesOn && mode === 'reply' && hasReady;
  const sendBlocked = filesOn && !ready;

  const addFiles = (chosen: File[]) => { if (filesOn && chosen.length) bags.add(name, chosen); };

  const above = (aboveNotes || mayHear || filesOn) ? (
    <>
      {aboveNotes}
      {mayHear && <p role="status" className="sr-only">{hearStatus}</p>}
      {(mayHear || filesOn) && (
        <div ref={trayRef} className="nxtf-tray" data-task-tray="">
          {mayHear && (
            <>
              <p role="alert" className="nxtf-note" data-task-hear-why={hearWhy ?? undefined}>
                {hearWhy ? filesText(HEAR_WHY_KEY[hearWhy], undefined, locale) : ''}
              </p>
              {hearStatus && (
                <div className="nxtf-hear" data-task-hear-bar="">
                  <span className="nxtf-hear-state" aria-hidden>
                    {listening && <i className="nxtf-hear-dot" />}
                    {hearStatus}
                  </span>
                  {listening && (
                    <span className="nxtf-hear-time" role="timer" aria-live="off">
                      {filesText('voice.time', { time: clockOf(seconds), max: clockOf(LONGEST_S) }, locale)}
                    </span>
                  )}
                  <button type="button" className="nx-chip nx-chip-quiet nxtf-hear-cancel" data-task-hear-cancel="" onClick={() => hearing.cancel()}>
                    {filesText('voice.cancel', undefined, locale)}
                  </button>
                </div>
              )}
            </>
          )}
          {filesOn && (
            <>
              <TaskFilesRow files={files} maxBytes={cap.maxBytes} locale={locale} onRemove={(k) => bags.remove(name, k)} onRetry={(k) => bags.retry(name, k)} />
              {tooMany && <p role="alert" className="nxtf-note" data-task-files-too-many="">{filesText('files.tooMany', { count: cap.maxCount }, locale)}</p>}
              {(uploading || hasError) && <p role="status" className="nxtf-note" data-task-files-wait="">{filesText('files.waitUpload', undefined, locale)}</p>}
              {mode !== 'reply' && hasReady && !draft.trim() && !uploading && !hasError && (
                <p role="status" className="nxtf-note" data-task-files-need-words="">{filesText('files.needWords', undefined, locale)}</p>
              )}
            </>
          )}
        </div>
      )}
    </>
  ) : undefined;

  const leading = filesOn ? (
    <>
      <input ref={pickerRef} type="file" multiple hidden data-task-file-input="" accept={cap.accept ? cap.accept.join(',') : undefined} aria-label={filesText('files.add', undefined, locale)} onChange={(e) => { const chosen = Array.from(e.target.files ?? []); e.target.value = ''; addFiles(chosen); }} />
      <button type="button" className="nx-chip nx-chip-quiet nxtf-plus" data-task-plus="" aria-label={filesText('files.add', undefined, locale)} disabled={files.length >= cap.maxCount} onClick={() => pickerRef.current?.click()}>+</button>
    </>
  ) : undefined;

  const trailing = mayHear ? (
    <button
      type="button"
      className="nx-chip nxtf-voice"
      data-task-speak={at}
      aria-pressed={listening}
      aria-label={filesText(listening ? 'voice.stopLabel' : 'voice.startLabel', undefined, locale)}
      disabled={at === 'asking' || at === 'writing'}
      onClick={() => void (listening ? hearing.finish() : hearing.start())}
    >
      {filesText(listening ? 'voice.stop' : 'voice.talk', undefined, locale)}
    </button>
  ) : undefined;

  return (
    <TaskBox
      floor={floor}
      store={store}
      state={state}
      name={name}
      placeholder={placeholder}
      asks={asks}
      maxBytes={maxBytes}
      busy={busy}
      inputRef={boxRef}
      extraAbove={above}
      extraLeading={leading}
      extraTrailing={trailing}
      allowEmptySend={allowEmpty}
      sendBlocked={sendBlocked || hidden}
      hidden={hidden}
      onPasteFiles={filesOn ? addFiles : undefined}
      onDropFiles={filesOn ? addFiles : undefined}
      send={(text) => {
        hearing.cancel();
        const held = filesOn ? bags.take(name) : [];
        const ids = held.filter((h) => h.id !== null).map((h) => h.id!);
        const onRefuseFiles = held.length ? (spent: boolean) => bags.giveBack(name, held, spent) : undefined;
        send(text, ids.length ? ids : undefined, onRefuseFiles);
      }}
    />
  );
}

function Foot({ it, id, cardHere, tab, store, state, bags, hearDeps, t }: { it: Task; id: string; cardHere: boolean; tab: NovieTab; store: NovieTasksStore; state: TasksState; bags: TaskFileBags; hearDeps?: HearDeps; t: Translate }) {
  const queued = state.line?.rows.some((r) => r.task === id) ?? false;
  const asks = !queued && asksNow(it);
  const showBox = !queued && (asks || it.can.tell || it.can.reply);
  // Z1: keep the exact same NextTaskBox mounted (hidden + inert, sending off) while her command card hides it,
  // so useTaskVoice finishes writing down what he said instead of calling hearing.cancel() on unmount.
  const hadBox = useRef(false);
  if (showBox) hadBox.current = true;
  else if (!asksToRun(it) && !cardHere) hadBox.current = false;
  const keepHidden = !showBox && hadBox.current && (asksToRun(it) || cardHere);
  if (showBox || keepHidden) {
    const mode = asks ? 'answer' : it.can.tell ? 'tell' : 'reply';
    const placeholder = t(mode === 'answer' ? 'novie.task.answer' : mode === 'tell' ? 'nextTasks.tell.placeholder' : 'nextTasks.reply');
    return (
      <>
        <NextTaskBox
          floor
          tab={tab}
          store={store}
          state={state}
          name={id}
          mode={mode}
          placeholder={placeholder}
          asks={asks ? it.round : null}
          cardHere={cardHere || keepHidden}
          hidden={keepHidden}
          maxBytes={mode === 'tell' ? TELL_MAX_BYTES : undefined}
          busy={keepHidden || store.busy(mode, id)}
          bags={bags}
          hearDeps={hearDeps}
          send={(text, files, onRefuseFiles) => {
            if (keepHidden) return;
            if (mode === 'answer') store.answer(id, it.round, { text, ...(files ? { files } : {}), ...(onRefuseFiles ? { onRefuseFiles } : {}) });
            else if (mode === 'tell') store.tellTask(id, text);
            else store.reply(id, text, files, onRefuseFiles);
          }}
        />
        {keepHidden && !cardHere && <div className="nxt-foot" data-sky-floor=""><Way task={id} store={store} why={state.why[id]} /></div>}
      </>
    );
  }
  return <div className="nxt-foot" data-sky-floor=""><Way task={id} store={store} why={state.why[id]} /></div>;
}
