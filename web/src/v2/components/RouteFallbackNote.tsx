import { useContext } from 'react';
import { Button } from './ui/button';
import { ShellContext } from '../shell/shell-context';
import { fallbackNotes } from '../lib/route-fallback-note';
import '../i18n/chat';
import { useT } from '../i18n';

/** #3505: under a reply, where its route is shown: an Automatic role whose saved model is gone answered with another model, so say which and offer to
 *  choose models. The sentences come from fixed translated words (the server sends only the role, the two model names and a code), and a reply whose
 *  fallbacks are absent or not shaped right gets nothing. Plain text beside the badge, not a live region: it describes a reply that is already there. */
export function RouteFallbackNote({ reply }: { reply: { routeFallbacks?: unknown; routingDecision?: unknown } }) {
  const t = useT();
  const openSettings = useContext(ShellContext)?.openSettings;
  const notes = fallbackNotes(reply);
  if (!notes.length) return null;
  return (
    <div role="group" aria-label={t('chat.route.fallback.label')} data-testid="route-fallbacks" className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
      <ul className="flex min-w-0 flex-col gap-0.5 text-xs text-fg-muted">
        {notes.map((s, i) => <li key={i} className="break-words">{s}</li>)}
      </ul>
      {openSettings && <Button size="sm" variant="secondary" className="min-h-touch md:min-h-8" onClick={() => openSettings('Engine')}>{t('chat.route.fallback.choose')}</Button>}
    </div>
  );
}
