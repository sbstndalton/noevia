// What the background may know of his tasks: an id and how it stands, and which are really completed. The dots (lib/dots) draw from this and from nothing else. A task that only left the list
// is never "completed": that is his press on Done, as the server says it.
import type { TaskRow, TaskState } from '../../data/novie-tasks';

export interface TaskLight { id: string; state: 'working' | 'needs' | 'ready' }
const AS: Partial<Record<TaskState, TaskLight['state']>> = { needs_you: 'needs', working: 'working', ready: 'ready' };

/** `null`: nobody knows just now. Then the lights stay as they are, and none goes out for it. While one is being checked the page says that it can't tell,
 *  and the background stands still. What she hasn't begun, what failed and what nobody can tell has none: it isn't working. */
export function taskLights(rows: readonly TaskRow[] | null | undefined): { tasks: TaskLight[]; completed: string[] } | null {
  if (!rows) return null;
  return { tasks: rows.flatMap((r) => { const state = r.why === 'helpers' ? undefined : AS[r.state]; return state ? [{ id: r.task, state }] : []; }), completed: rows.filter((r) => r.state === 'done').map((r) => r.task) };
}
