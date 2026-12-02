import { useEffect, useState, type ReactNode } from 'react';
import { Wrench } from 'lucide-react';
import '../../shared/i18n/assistants';
import { t as sharedT } from '../../shared/i18n';
import { listSpaces, type Space } from '../../shared/spaces-api';
import type { ToolCallView } from '../../shared/types';
import { Button } from './ui/button';

function parsePageSaveArgs(args: string, target?: string): { spaceId: string; title: string; draft: string } {
  try {
    const parsed = JSON.parse(args || '{}') as Record<string, unknown>;
    return {
      spaceId: typeof parsed.spaceId === 'string' && parsed.spaceId ? parsed.spaceId : (target || ''),
      title: typeof parsed.title === 'string' ? parsed.title : '',
      draft: typeof parsed.content === 'string' ? parsed.content : (typeof parsed.draft === 'string' ? parsed.draft : ''),
    };
  } catch {
    return { spaceId: target || '', title: '', draft: '' };
  }
}

/** #190: pending `space_page_save` approval card; resolves Space name and adds Space id when another Space shares the name. */
export function PageSaveCard({
  call,
  onDecide,
  pendingLabel,
  provenanceNode,
}: {
  call: ToolCallView;
  onDecide?: (approvalId: string, d: 'approve' | 'deny' | 'approve_all') => void;
  pendingLabel: string;
  provenanceNode?: ReactNode;
}) {
  const { spaceId, title, draft } = parsePageSaveArgs(call.args, call.target);
  const [spacesState, setSpacesState] = useState<'loading' | 'failed' | Space[]>(spaceId ? 'loading' : []);
  useEffect(() => {
    if (!spaceId) { setSpacesState([]); return; }
    const controller = new AbortController();
    setSpacesState('loading');
    listSpaces(controller.signal)
      .then((res) => { if (!controller.signal.aborted) setSpacesState(res.spaces); })
      .catch(() => { if (!controller.signal.aborted) setSpacesState('failed'); });
    return () => controller.abort();
  }, [spaceId]);

  let destination = '';
  if (spaceId) {
    if (spacesState === 'loading') {
      destination = sharedT('pageSave.checking');
    } else if (spacesState === 'failed') {
      destination = sharedT('pageSave.unverified', { space: spaceId });
    } else {
      const match = spacesState.find((s) => s.id === spaceId);
      if (!match) {
        destination = sharedT('pageSave.unverified', { space: spaceId });
      } else if (spacesState.some((s) => s.id !== match.id && s.name === match.name)) {
        destination = sharedT('pageSave.askTwin', { space: match.name, id: match.id });
      } else {
        destination = sharedT('pageSave.ask', { space: match.name });
      }
    }
  }

  return (
    <li className="rounded-md bg-surface text-sm">
      <div className="flex items-center gap-2 px-2.5 py-1.5 text-fg-muted">
        <Wrench className="size-3.5 shrink-0" strokeWidth={1.75} />
        <span className="min-w-0 flex-1 truncate text-xs font-medium text-fg">{sharedT('pageSave.group')}</span>
        <span className="shrink-0 text-xs text-warning">{pendingLabel}</span>
      </div>
      <div className="flex flex-col gap-1.5 border-t border-border px-2.5 py-2 text-xs">
        {destination && <p className="text-fg-muted">{destination}</p>}
        {title && (
          <p className="text-fg">
            <span className="text-fg-subtle">{sharedT('pageSave.titleLabel')}: </span>
            <span className="font-medium">{title}</span>
          </p>
        )}
        {draft && (
          <div className="flex flex-col gap-1">
            <span className="text-fg-subtle">{sharedT('pageSave.draftLabel')}</span>
            <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-words rounded bg-field px-2 py-1.5 font-mono text-xs text-fg-muted">{draft}</pre>
          </div>
        )}
      </div>
      {provenanceNode}
      {call.approvalId && onDecide && (
        <div className="flex flex-wrap items-center gap-2 border-t border-border px-2.5 py-2">
          <Button size="sm" variant="brand" onClick={() => onDecide(call.approvalId!, 'approve')}>{sharedT('pageSave.approve')}</Button>
          <Button size="sm" variant="ghost" onClick={() => onDecide(call.approvalId!, 'deny')}>{sharedT('pageSave.decline')}</Button>
        </div>
      )}
    </li>
  );
}

export function StoppedPageSaveNote({ call }: { call: ToolCallView }) {
  const spaceId = parsePageSaveArgs(call.args, call.target).spaceId;
  const spaceHref = spaceId ? `#/spaces/${encodeURIComponent(spaceId)}` : '#/spaces';
  return (
    <p role="status" className="flex flex-wrap items-center gap-2 border-t border-border px-2.5 py-2 text-xs text-warning">
      <span>{sharedT('pageSave.stoppedInFlight')}</span>
      <a href={spaceHref} className="font-medium underline hover:text-fg">{sharedT('pageSave.openSpace')}</a>
    </p>
  );
}
