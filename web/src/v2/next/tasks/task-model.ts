import type { TaskRow, TaskSteps } from '../../data/novie-tasks';
import type { ApiAgentRun } from '../../data/agents-api';
import type { RunStepItem } from '../../lib/run-detail-model';

export const groups = ['needs_you', 'working', 'done'] as const;
export type TaskBucket = typeof groups[number];
export function bucket(state: TaskRow['state'] | ApiAgentRun['state']): TaskBucket {
  switch (state) {
    case 'needs_you': case 'needs-input': return 'needs_you';
    case 'queued': case 'running': case 'waiting': case 'checking': case 'working': return 'working';
    default: return 'done';
  }
}
export const runKey = (id: string) => 'run:' + id;
export function progress(steps?: readonly RunStepItem[] | TaskSteps | null) {
  if (!steps) return null;
  if ('list' in steps && steps.more) return null;
  const list = 'list' in steps ? steps.list : steps;
  const current = list.findIndex((step) => step.state === 'running' || step.state === 'started');
  return current < 0 ? null : { current: String(current + 1), total: String(list.length) };
}
