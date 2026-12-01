import { useEffect, useMemo, useState } from 'react';
import { Wrench } from 'lucide-react';
import { fetchPermittedTools, ToolsPreparingError } from '../../shared/api';
import { t as sharedT } from '../../shared/i18n';
import '../i18n/common';
import '../i18n/chat';
import { useT } from '../i18n';
import { isInAppBox, toolboxCopy } from '../../shared/toolbox-copy';
import type { PermittedBox } from '../../shared/tool-catalogue';
import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Input } from './ui/input';
import { Switch } from './ui/switch';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';
import { TOOLS_FAILURES, boxState, listedBoxes, stillAddable, boxAccess, toolsButtonLabel } from '../lib/tools-model';

// C11 Tools for a message. The list is asked for only when the person opens it (a chat that never opens it sends no request for it), from the
// same route as classic (GET /api/toolboxes/permitted, shared with the Web chip). A switch adds a toolset for the next message only; a toolset
// that is already on for the chat says so; one the account may not use stays listed, dimmed, so the boundary is visible and not hidden.

export function ToolsMenu({ projectId, added, onChange, disabled }: { projectId: string | null; added: string[]; onChange: (ids: string[]) => void; disabled?: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [boxes, setBoxes] = useState<PermittedBox[] | null>(null);
  const [error, setError] = useState('');
  const [preparing, setPreparing] = useState(false);
  const [query, setQuery] = useState('');
  const [attempt, setAttempt] = useState(0);
  // A different project or a fresh chat has its own list.
  useEffect(() => { setBoxes(null); }, [projectId]);
  useEffect(() => {
    if (!open || boxes) return;
    let live = true;
    let timer: number | undefined;
    setError(''); setPreparing(false);
    const load = (retry: boolean) => fetchPermittedTools(projectId, 'chat')
      .then((v) => { if (live) { setPreparing(false); setBoxes(v.boxes); onChange(stillAddable(added, v.boxes)); } })
      .catch((e) => {
        if (!live) return;
        // Not ready yet: wait the time the server asked for and ask once more; only a second refusal is shown.
        if (!retry && e instanceof ToolsPreparingError) { setPreparing(true); timer = window.setTimeout(() => void load(true), e.retryAfterMs); return; }
        setPreparing(false); setError(TOOLS_FAILURES.load);
      });
    void load(false);
    return () => { live = false; window.clearTimeout(timer); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, boxes, projectId, attempt]);
  const rows = useMemo(() => listedBoxes(boxes ?? [], query), [boxes, query]);
  const toggle = (id: string, on: boolean) => onChange(on ? [...added.filter((x) => x !== id), id] : added.filter((x) => x !== id));
  return (
    <Popover open={open} onOpenChange={(o) => { setOpen(o); if (!o) setQuery(''); }}>
      <PopoverTrigger asChild>
        <button type="button" disabled={disabled} aria-label={added.length ? t('chat.tools.ariaCount', { count: added.length }) : t('chat.tools.ariaNone')}
          className={cn('inline-flex h-8 items-center gap-1 rounded-md px-2 text-sm text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg disabled:opacity-50', added.length > 0 && 'bg-selected text-fg')}>
          <Wrench className="size-4" strokeWidth={1.75} />
          <span className="hidden sm:inline">{toolsButtonLabel(added.length)}</span>
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="flex w-96 max-w-(--radix-popover-content-available-width) flex-col gap-2 p-3">
        <p className="text-sm font-medium text-fg">{t('chat.tools.title')}</p>
        <p className="text-xs text-fg-subtle">{t('chat.tools.intro')}</p>
        <Input type="search" aria-label={t('chat.tools.find')} placeholder={t('chat.tools.find')} value={query} onChange={(e) => setQuery(e.target.value)} />
        {!boxes && !error && <p role="status" className="text-xs text-fg-subtle">{preparing ? TOOLS_FAILURES.preparing : t('common.loading')}</p>}
        {error && <div role="alert" className="flex flex-col gap-2"><p className="text-xs text-danger">{error}</p><Button size="sm" variant="outline" className="self-start" onClick={() => { setError(''); setBoxes(null); setAttempt((n) => n + 1); }}>{t('common.tryAgain')}</Button></div>}
        {boxes && rows.length === 0 && <p role="status" className="text-xs text-fg-subtle">{query ? t('chat.tools.noMatch') : t('chat.tools.noneOffered')}</p>}
        <ul className="flex min-w-0 flex-col gap-1.5" aria-label={t('chat.tools.list')}>
          {rows.map((b) => {
            const state = boxState(b);
            const copy = isInAppBox(b) ? toolboxCopy(sharedT, b) : { label: b.label, description: b.description };
            return (
              <li key={b.id} className={cn('flex min-w-0 items-start gap-2 rounded-md border border-border p-2', state === 'unavailable' && 'opacity-60')}>
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate text-sm text-fg">{copy.label}</span>
                  <span className="text-xs text-fg-subtle">{state === 'unavailable' ? t('chat.tools.unavailable') : copy.description}</span>
                  {state !== 'unavailable' && b.tools.length > 0 && <span className="text-xs text-fg-subtle">{t.plural('chat.tools.count', b.tools.length)}.</span>}
                  {state !== 'unavailable' && boxAccess(b) && <span className="text-xs text-fg-subtle">{boxAccess(b)}.</span>}
                </span>
                {state === 'on-for-chat' && <span className="shrink-0 text-xs text-success">{t('chat.tools.onForChat')}</span>}
                {state === 'can-add' && <Switch aria-label={t('chat.tools.useFor', { name: copy.label })} checked={added.includes(b.id)} onCheckedChange={(on) => toggle(b.id, on)} />}
              </li>
            );
          })}
        </ul>
      </PopoverContent>
    </Popover>
  );
}
