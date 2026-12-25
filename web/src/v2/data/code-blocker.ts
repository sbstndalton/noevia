import { isUnreadableTask, type CodeState, type CodeTask } from '../../shared/code/api';
import type { ActiveTask } from '../../shared/code/active-tasks';
import { holdsNext, isActiveCode } from '../lib/code-tab-model';
import { useOptionalActiveTasks } from './active-tasks';
import type { CodeProject } from './code-project';

/** A task that is at work, wherever: `projectId` null is one in a folder of his own. */
export type AtWorkTask = Pick<ActiveTask, 'id' | 'projectId' | 'stage'> & { status: CodeTask['status']; /** The next task has to wait for it. One that only waits for his answer is named, and holds nothing (noevia#4711). */ holds: boolean };

/** A row of the list: the server says whether it holds the next; an older one doesn't, and there only a finished change lets go. */
const rowHolds = (x: ActiveTask): boolean => x.status !== 'waiting_approval' || (x.holds ?? x.approvalAction !== 'review_change');

/** The task to speak of over the box: the one that keeps the next from starting (`holds`), else one of this page that only waits for him. By the server's rule (code-harness `active`, `busy_elsewhere`): one per project at a time; a task in a folder of his own
 *  runs beside no other, and none beside it. `own`: the next one would work in such a folder. Another account's tasks are not known here: the server refuses then, and
 *  the page says so. The list of all tasks is read every 20 seconds; the page's own project and task are fresher, and count before it. */
export function useBlocker(projectId: string, state: CodeState, code: CodeProject): (own: boolean) => AtWorkTask | undefined {
  const all = useOptionalActiveTasks();
  const alone = code.alone.task;
  const here = state.tasks.filter((x): x is CodeTask => !isUnreadableTask(x) && isActiveCode(x)).map((x): AtWorkTask => ({ id: x.id, projectId, stage: x.stage, status: x.status, holds: holdsNext(x) }));
  const own: AtWorkTask[] = alone && !isUnreadableTask(alone) && isActiveCode(alone) ? [{ id: alone.id, projectId: null, stage: alone.stage, status: alone.status, holds: holdsNext(alone) }] : [];
  const others = (all && !all.error ? all.tasks : []).filter((x) => x.projectId !== projectId && x.id !== alone?.id && isActiveCode(x)).map((x): AtWorkTask => ({ id: x.id, projectId: x.projectId, stage: x.stage, status: x.status, holds: rowHolds(x) }));
  return (inOwn) => (inOwn ? [...own, ...here, ...others] : [...here, ...own, ...others.filter((x) => x.projectId === null)]).find((x) => x.holds) ?? (inOwn ? own[0] : here[0]);
}
