import type { Message } from '../../shared/types';

/** A finished reply with nothing to show: no answer text, no tool calls, no routing question, no pause and no cards.
 *  When it is not cut off (interrupted or stopped), the chat shows "The reply ended without any answer text." with Retry for it. */
export function isEmptyAnswer(m: Message): boolean {
  return !m.error && !m.content && !(m.toolCalls && m.toolCalls.length > 0) && !m.routePending && !m.paused && !m.ui;
}

/** The replies Retry re-runs: a failed, cut-off (interrupted or stopped) or empty reply. The chat offers Retry on exactly these. */
export function canRetry(m: Message): boolean {
  return Boolean(m.error || m.interrupted || m.stopped) || isEmptyAnswer(m);
}
