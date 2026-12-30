// What the background may know of his tasks: an id and how it stands, and which are really completed. The dots (lib/dots) draw from this and from nothing else. A task that only left the list
// is never "completed": that is his press on Done, as the server says it.
import type { TaskRow, TaskState } from '../../data/novie-tasks';

export interface TaskLight { id: string; state: 'working' | 'needs' | 'ready' }
const AS: Partial<Record<TaskState, TaskLight['state']>> = { needs_you: 'needs', working: 'working', ready: 'ready' };

/** `null`: nobody knows just now. Then the lights stay as they are, and none goes out for it. What is being checked keeps the light it had (`was`). What she hasn't begun, what failed and what
 *  nobody can tell has none: it isn't working. */
export function taskLights(rows: readonly TaskRow[] | null | undefined, was: readonly TaskLight[] = []): { tasks: TaskLight[]; completed: string[] } | null {
  if (!rows) return null;
  return { tasks: rows.flatMap((r) => { const state = r.state === 'checking' ? was.find((l) => l.id === r.task)?.state : AS[r.state]; return state ? [{ id: r.task, state }] : []; }), completed: rows.filter((r) => r.state === 'done').map((r) => r.task) };
}
