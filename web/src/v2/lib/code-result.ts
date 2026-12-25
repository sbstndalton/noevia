// What became of a finished task's work, as the server says it, and what he can do with it (hub lanes/ui/code-start-shapes.md, 10). The only place that knows the field's
// name: a server without it shows no button.
import type { CodeChanges, CodeTask } from '../../shared/code/api';
import { isBinary } from './code-diff';
import { isActiveCode } from './code-tab-model';
import '../i18n/folders';
import { t } from '../i18n';

export interface TaskResult {
  /** `apart`: the folder does not have it. `taken`: it does. `none`: nothing was changed. */
  state: 'apart' | 'taken' | 'none' | 'unknown';
  canTake: boolean;
  /** Why it can't be taken: `moved`, `busy`, … */
  code: string | null;
  /** The version the server would take. */
  head: string | null;
}
const STATES = ['apart', 'taken', 'none', 'unknown'] as const;
export function resultOf(task: CodeTask | undefined): TaskResult | null {
  const r = (task as { outcome?: unknown } | undefined)?.outcome;
  if (!task || isActiveCode(task) || !r || typeof r !== 'object') return null;
  const { state, canTake, code, head } = r as Record<string, unknown>;
  const known = STATES.find((x) => x === state) ?? 'unknown';
  return { state: known, canTake: known === 'apart' && canTake === true && typeof head === 'string' && !!head, code: typeof code === 'string' && code ? code : null, head: typeof head === 'string' && head ? head : null };
}
/** Whether this work can be taken as it stands on the page: the version the server would take, every line of it here, and of each file that has none its sizes. */
export const takeable = (result: TaskResult | null, changes: CodeChanges | null, lines: string): boolean =>
  !!result?.canTake && lines === 'all' && !!changes?.available && changes.headSha === result.head && changes.files.every((f) => !!f.binary || !isBinary(f.patch));
const WHY = { moved: 'folders.take.moved', changed: 'folders.take.changed', busy: 'folders.take.busy', unsafe: 'folders.take.unsafe', not_released: 'folders.take.notYet', protected: 'folders.closedWhy', gone: 'folders.no.gone', unavailable: 'folders.no.unavailable' } as const;
/** Why the work is not in the folder, in words; a code nobody knows gets the general sentence. */
export const takeRefused = (code: string | undefined): string => (code && Object.hasOwn(WHY, code) ? t(WHY[code as keyof typeof WHY]) : t('folders.take.failed'));
