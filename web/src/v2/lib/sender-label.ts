// The sender line under a reply ("Auto (fast) · model", "Stopped") in the interface language. The stored label stays the compact English token (reply
// telemetry and saved chats read it); this puts the language on it when it is drawn. Same tokens as shared/chat-labels.ts, words from the v2 chat area.
import { AUTO_PENDING_LABEL, CODE_TASK_SENDERS } from '../../shared/chat-labels';
import '../i18n/chat';
import type { Translate, V2Key } from '../i18n';

const ROUTES = ['fast', 'smart', 'code', 'creative'];

export function senderLabelText(t: Translate, label: string): string {
  const bare = label.replace(/^Assistant · /, '');
  if (bare === AUTO_PENDING_LABEL) return t('chat.sender.autoPending');
  const auto = /^Auto \((\w+)\)$/.exec(bare);
  if (auto) return t('chat.sender.auto', { route: ROUTES.includes(auto[1]) ? t(`chat.route.name.${auto[1]}` as V2Key) : auto[1] });
  if (bare === 'Stopped') return t('chat.sender.stopped');
  if (CODE_TASK_SENDERS.includes(bare)) return t('chat.modeName.codeTask');
  return bare;
}
