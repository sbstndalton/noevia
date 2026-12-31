// What the background may know of his tasks: an id and how it stands, and which are really completed. The dots (lib/dots) draw from this and from nothing else. A task that only left the list
// is never "completed": that is his press on Done, as the server says it.
import { useEffect, useMemo } from 'react';
import { getTaskLights, setTaskLights } from '../../lib/dots/task-lights';
import { useTasksOf, type NovieTasksStore, type TaskRow, type TasksState, type TaskState } from '../../data/novie-tasks';

export interface TaskLight { id: string; state: 'working' | 'needs' | 'ready' }
const AS: Partial<Record<TaskState, TaskLight['state']>> = { needs_you: 'needs', working: 'working', ready: 'ready' };

/** `null`: nobody knows just now. Then the lights stay as they are, and none goes out for it. While one is being checked the page says that it can't tell,
 *  and the background stands still. What she hasn't begun, what failed and what nobody can tell has none: it isn't working. */
export function taskLights(rows: readonly TaskRow[] | null | undefined): { tasks: TaskLight[]; completed: string[] } | null {
  if (!rows) return null;
  return { tasks: rows.flatMap((r) => { const state = r.why === 'helpers' ? undefined : AS[r.state]; return state ? [{ id: r.task, state }] : []; }), completed: rows.filter((r) => r.state === 'done').map((r) => r.task) };
}

/** What the sky gets, on the page of the tasks and on every other: one truth for both. `known` is false when she is locked or out of reach, when the list can't be read, and while one is being
 *  checked: then all of it stands still, as it was. */
export function skyOf(shown: boolean, { lost, list }: Pick<TasksState, 'lost' | 'list'>): { tasks: TaskLight[]; done: string[]; works: boolean; known: boolean } {
  const rows = lost ? null : list?.rows, lights = taskLights(rows);
  return { tasks: lights?.tasks ?? [], done: lights?.completed ?? [], works: !!rows?.some((r) => r.state === 'working' && r.why !== 'helpers'), known: shown && !!lights && !rows!.some((r) => r.state === 'checking') };
}

/** For the pages that don't show the tasks themselves. Called once, where her tab is there on all pages; it asks nothing itself. Locked, the store has no tasks (`on` is false). Only an id and
 *  how it stands goes in, never a word; with another account it is gone. */
export function useFillTaskLights(store: NovieTasksStore): void {
  const { on, lost, list } = useTasksOf(store), sky = useMemo(() => skyOf(on, { lost, list }), [on, lost, list]);
  // Nobody knows: the last ones stay.
  useEffect(() => { setTaskLights(sky.known ? sky.tasks : getTaskLights().tasks, sky.known); }, [sky]);
  useEffect(() => () => setTaskLights([], false), [store]);
}
