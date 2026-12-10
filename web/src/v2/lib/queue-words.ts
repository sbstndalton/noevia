import type { Message } from '../../shared/types';
import { statusDetail } from '../../shared/chat-labels';
import type { QueueInfo } from '../data/inference-queue';
import { formatCount } from '../i18n/format';
import type { Translate } from '../i18n';
import '../i18n/chat';

// The words of a turn that waits for the model, in the interface language: "Waiting in line — #2, about 40 s" and "Switching model, about 38 s — #1 in line".
// A wait the router did not give is not guessed; a place it did not give is no line at all (the plain waiting line stays).

export function queueLine(t: Translate, q: QueueInfo): string {
  const position = formatCount(q.position);
  const known = q.etaS !== null && q.etaS >= 1;
  const seconds = formatCount(q.etaS ?? 0);
  if (q.state === 'swapping') return known ? t('chat.line.swapping', { position, seconds }) : t('chat.line.swappingNoEta', { position });
  return known ? t('chat.line.waiting', { position, seconds }) : t('chat.line.waitingNoEta', { position });
}

/** What a reply that has no text yet says: its place in line (the `queue` event), else the place the older `waitingForModel` status carries, else the server's own status line. */
export function replyWaitLine(t: Translate, m: Pick<Message, 'queue' | 'processingStatus' | 'processingStatusId' | 'processingStatusDetail'>): string {
  if (m.queue) return queueLine(t, m.queue);
  const detail = statusDetail(m.processingStatusDetail);
  if (m.processingStatusId === 'waitingForModel' && detail?.position !== undefined) {
    const line = queueLine(t, { state: 'queued', position: detail.position, etaS: null });
    return detail.waitedSeconds ? `${line} ${t('chat.line.waited', { seconds: formatCount(detail.waitedSeconds) })}` : line;
  }
  return m.processingStatus || '';
}
