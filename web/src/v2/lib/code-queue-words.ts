// Why a message could not wait, or not go on, in words: by the server's fixed codes, never by its own words.
import { codePaused, isPausedRefusal } from './code-tab-model';
import '../i18n/projects';
import { t } from '../i18n';

const WHY = {
  begun: 'projects.code.queue.begun', not_found: 'projects.code.queue.begun', queue_full: 'projects.code.queue.full', not_held: 'projects.code.queue.notHeld',
  branch_gone: 'projects.code.queue.held.branch_gone', work_unsaved: 'projects.code.queue.held.work_unsaved', work_missing: 'projects.code.queue.held.branch_gone',
  question: 'projects.code.queue.no.question', running: 'projects.code.queue.no.running', busy: 'projects.code.queue.no.running', not_the_last: 'projects.code.queue.no.not_the_last',
  other_folder: 'projects.code.queue.no.other_folder', chain_full: 'projects.code.queue.no.chain_full', chain_broken: 'projects.code.queue.no.chain_broken', planned: 'projects.code.queue.no.planned', off: 'projects.code.queue.no.off',
} as const;
export const goesOnCode = (code: string): boolean => Object.hasOwn(WHY, code);
export function queueRefused(e: unknown): string {
  if (isPausedRefusal(e)) return codePaused();
  const { status, code = '' } = (e ?? {}) as { status?: number; code?: string };
  if (goesOnCode(code)) return t(WHY[code as keyof typeof WHY]);
  return status === 503 ? t('projects.code.queue.no.later') : t('projects.code.queue.failed');
}
const HELD = { question: 'projects.code.queue.held.question', stopped: 'projects.code.queue.held.stopped', failed: 'projects.code.queue.held.failed', declined: 'projects.code.queue.held.declined', branch_gone: 'projects.code.queue.held.branch_gone', work_unsaved: 'projects.code.queue.held.work_unsaved', refused: 'projects.code.queue.held.refused' } as const;
/** Why the waiting messages don't go on by themselves. */
export const heldWords = (held: string): string => (held === 'locked' ? codePaused() : Object.hasOwn(HELD, held) ? t(HELD[held as keyof typeof HELD]) : t('projects.code.queue.held.unknown'));
/** These end by themselves: an answer, or the lock coming off. */
export const goesOnAlone = (held: string): boolean => held === 'question' || held === 'locked';
/** The earlier work is missing: he goes on without it, or not at all. */
export const withoutWork = (held: string): boolean => held === 'branch_gone' || held === 'work_unsaved' || held === 'work_missing';
