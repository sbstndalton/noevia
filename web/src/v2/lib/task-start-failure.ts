// Why a coding task did not start, in a fixed sentence (the server's own words are never shown). Kept apart from task-model.ts so the chat, which
// sends the task, carries only these four sentences and not the Projects catalogue.
import '../i18n/chat';
import { t } from '../i18n';

export function startFailureText(err: unknown): string {
  const status = (err as { status?: number } | null)?.status;
  if (status === 403) return t('chat.task.adminOnly');
  if (status === 409) return t('chat.task.harnessOff');
  if (status === 401) return t('chat.task.signedOut');
  return t('chat.task.startFailed');
}
