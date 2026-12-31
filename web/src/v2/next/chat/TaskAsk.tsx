// Her question about a task, in the message box as in the concept (#ask). It is no permission: it stands only while she asks for none, and shares nothing with the card that has "Allow" (surfaces/NovieChat.tsx).
// Novie's own conditions (30 Dec 2026): her choices letter for letter; more than three, or one that is no button, and all of them are plain text; his own words are always possible; buttons only while the question is
// open. Under them, apart and as his, "Not yet" and "You find out": she gets these English words, whatever language the button speaks.
import type { NovieTab } from '../../data/novie-tab';
import { asksNow, useTasksOf, type TaskLineQueue, type TaskRow } from '../../data/novie-tasks';
import { showDirectionControls } from '../../../shared/visible-controls';
import { goPath } from '../../shell/routes';
import { TASKS_SUB } from '../../shell/nav-list';
import { useT } from '../../i18n';
import { asButtons, HisAnswer } from '../HisAnswer';
import { useTooSoon } from './too-soon';
import '../../i18n/novie';
import '../../i18n/nextChat';
import '../../i18n/nextTasks';

/** The question that has waited longest. N1: skips only tasks with a fitting answer waiting in line. */
export const nextAsk = (rows: readonly TaskRow[] | undefined, line?: TaskLineQueue | null): TaskRow | null => {
  const queued = new Set((line?.rows ?? []).filter((r) => r.fits).map((r) => r.task));
  return (rows ?? []).filter((r) => !queued.has(r.task) && asksNow(r) && r.question).sort((a, b) => a.since - b.since || (a.task < b.task ? -1 : 1))[0] ?? null;
};

export function useTaskAsk(tab: NovieTab): TaskRow | null {
  const state = useTasksOf(tab.tasks);
  return nextAsk(state.list?.rows, state.line);
}

export function TaskAsk({ tab, row }: { tab: NovieTab; row: TaskRow }) {
  const t = useT(), store = tab.tasks, state = useTasksOf(store), busy = useTooSoon(`${row.task} ${row.round}`) || state.lost || store.busy('answer', row.task), why = state.why[row.task], buttons = asButtons(row.choices);
  return (
    <section className="nxc-ask" data-next-ask={row.task} aria-label={t('nextChat.asks')}>
      <p><span className="nx-mark" data-state="needs" aria-hidden /><button type="button" onClick={() => goPath('agents', TASKS_SUB, row.task)}><bdi>{showDirectionControls(row.title)}</bdi></button></p>
      <b dir="auto">{showDirectionControls(row.question!)}</b>
      {buttons ? (
        <div className="nx-ask-acts">
          <div className="nx-actions" data-next-choices="">{row.choices.map((c, i) => <button key={i} type="button" className="nx-chip" data-next-choice={i} disabled={busy} dir="auto" onClick={() => store.answer(row.task, row.round, { choice: i })}>{showDirectionControls(c)}</button>)}</div>
          <HisAnswer store={store} task={row.task} round={row.round} off={busy} />
        </div>
      ) : (
        <>
          {row.choices.length > 0 && <ul data-next-choices="text">{row.choices.map((c, i) => <li key={i} dir="auto">{showDirectionControls(c)}</li>)}</ul>}
          <HisAnswer store={store} task={row.task} round={row.round} off={busy} />
        </>
      )}
      {why && <p role="alert">{why === 'line_full' ? t('nextTasks.line.fullShort') : t(`novie.task.why.${why}`)}</p>}
    </section>
  );
}
