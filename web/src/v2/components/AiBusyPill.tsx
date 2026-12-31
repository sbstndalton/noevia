import { Hourglass } from 'lucide-react';
import { useQueueSize } from '../data/inference-queue';
import { formatCount } from '../i18n/format';
import { useT } from '../i18n';
import '../i18n/chat';

// "AI busy: N waiting": a small pill in the topbar while at least one turn waits for the model (any lane: chats, agents, background; no names, no content). It is only there
// when the server answers GET /api/inference/queue and says someone waits; otherwise nothing is drawn. Words and numbers, never colour alone.
export function AiBusyPill() {
  const t = useT();
  const size = useQueueSize();
  if (!size || size.waiting < 1) return null;
  const n = formatCount(size.waiting);
  return (
    <span data-ai-busy role="status" aria-label={t('chat.line.busyLabel', { n })} className="inline-flex h-line-7 shrink-0 items-center gap-1 rounded-full bg-field px-2.5 text-xs text-fg">
      <Hourglass aria-hidden className="size-3 text-fg-muted" />
      <span>{t('chat.line.busy', { n })}</span>
    </span>
  );
}
