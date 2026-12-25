import type { Message } from '../../shared/types';
import type { Translate } from '../i18n';
import { senderLabelText } from './sender-label';

/** Copy chat: who said what, which files went with a message, and that an answer was stopped, as the page shows it. */
export function transcriptCopy(t: Translate, messages: readonly Message[]): string {
  return messages.map((m) => {
    const mine = m.role === 'user';
    const who = mine ? t('chat.transcriptYou') : `Noevia${m.senderLabel ? ` (${senderLabelText(t, m.senderLabel)})` : ''}`;
    const files = mine && m.files?.length ? `${t('chat.attach.attachedFiles')}: ${m.files.join(', ')}` : '';
    const stopped = !mine && m.stopped ? t(m.content ? 'chat.stoppedByYou' : 'chat.stoppedBeforeAnswer') : '';
    return [`**${who}**`, files, m.content, stopped && `*${stopped}*`].filter(Boolean).join('\n\n');
  }).join('\n\n');
}
