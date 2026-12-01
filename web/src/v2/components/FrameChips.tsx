import { useId, useState } from 'react';
import { Check, Folder, Link2, Pencil, X } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Input } from './ui/input';
import { frameChips, type FrameAction, type FrameDraft } from '../../shared/chat-frame';
import '../i18n/common';
import '../i18n/chat';
import { useT, type V2Key } from '../i18n';

/** C17: the suggested project and tags under a new chat's first message. Dashed, because nothing is applied yet.
 *  Accept saves it, Edit changes the project or tags first, Dismiss throws it away. */
export function FrameChips({ draft, projects, onAction, onAccept }: {
  draft: FrameDraft;
  projects: readonly { id: string; name: string }[];
  onAction: (action: FrameAction) => void;
  /** `tagText` is the tag box's text when it is still open, applied before the frame is saved. */
  onAccept: (tagText?: string) => void;
}) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const [tagText, setTagText] = useState('');
  const id = useId();
  const busy = draft.status === 'saving';
  const chips = frameChips(draft.frame, projects);
  const openEditor = () => { setTagText(draft.frame.tags.map((tag) => `#${tag}`).join(' ')); setEditing(true); };
  const closeEditor = () => { onAction({ type: 'setTags', text: tagText }); setEditing(false); };
  const chip = 'inline-flex max-w-full min-w-0 items-center gap-1 rounded-full px-2.5 py-0.5 text-xs text-fg-muted bg-field';
  const remove = 'phone:tap flex size-5 shrink-0 items-center justify-center rounded-full text-fg-subtle hover:bg-hover hover:text-fg disabled:opacity-50';
  return (
    <section aria-label={t('chat.frame.aria')} data-status={draft.status} className="flex flex-col gap-2 rounded-lg bg-surface px-3 py-2 text-sm">
      <p className="text-xs text-fg-subtle">{t('chat.frame.intro')}</p>
      <ul className="flex min-w-0 flex-wrap items-center gap-1.5 phone:mb-1 phone:gap-y-5">
        {chips.map((c) => (
          <li key={c.id} className={chip}>
            {c.type === 'project' && <>
              <Folder className="size-3 shrink-0" strokeWidth={1.75} aria-hidden />
              <span className="min-w-0 truncate">{c.label}</span>
              <button type="button" data-tap="own" className={remove} disabled={busy} aria-label={t('chat.frame.removeProject', { name: c.label })} onClick={() => onAction({ type: 'removeProject' })}><X className="size-3" /></button>
            </>}
            {c.type === 'kind' && <span>{t(`chat.frame.kind.${c.kind}` as V2Key)}</span>}
            {c.type === 'tag' && <>
              <span className="min-w-0 truncate">#{c.tag}</span>
              <button type="button" data-tap="own" className={remove} disabled={busy} aria-label={t('chat.frame.removeTag', { tag: c.tag })} onClick={() => onAction({ type: 'removeTag', tag: c.tag })}><X className="size-3" /></button>
            </>}
            {c.type === 'links' && <>
              <Link2 className="size-3 shrink-0" strokeWidth={1.75} aria-hidden />
              <span>{t.plural('chat.frame.related', c.count)}</span>
              <button type="button" data-tap="own" className={remove} disabled={busy} aria-label={t('chat.frame.removeLinks')} onClick={() => onAction({ type: 'removeLinks' })}><X className="size-3" /></button>
            </>}
          </li>
        ))}
      </ul>
      {editing && (
        <div id={`${id}-edit`} className="flex flex-col gap-2 sm:flex-row sm:items-end">
          <label className="flex min-w-0 flex-1 flex-col gap-1 text-xs text-fg-muted">
            <span>{t('chat.frame.project')}</span>
            <select
              value={draft.frame.projectId ?? ''}
              disabled={busy}
              onChange={(e) => onAction({ type: 'setProject', projectId: e.currentTarget.value || null })}
              className={cn('h-9 w-full min-w-0 rounded-md bg-field px-2 text-sm text-fg outline-none focus-visible:ring-2 focus-visible:ring-brand')}
            >
              <option value="">{t('chat.frame.noProject')}</option>
              {projects.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </select>
          </label>
          <label className="flex min-w-0 flex-1 flex-col gap-1 text-xs text-fg-muted">
            <span>{t('chat.frame.tags')}</span>
            <Input value={tagText} disabled={busy} maxLength={600} placeholder={t('chat.frame.tagsHint')}
              onChange={(e) => setTagText(e.currentTarget.value)}
              onBlur={() => onAction({ type: 'setTags', text: tagText })}
              onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); closeEditor(); } }} />
          </label>
        </div>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="brand" disabled={busy} onClick={() => { const pending = editing ? tagText : undefined; setEditing(false); onAccept(pending); }}><Check /> {busy ? t('chat.frame.saving') : t('chat.frame.accept')}</Button>
        <Button size="sm" variant="secondary" disabled={busy} aria-expanded={editing} aria-controls={`${id}-edit`} onClick={() => (editing ? closeEditor() : openEditor())}><Pencil /> {t('chat.frame.edit')}</Button>
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => onAction({ type: 'dismiss' })}>{t('chat.frame.dismiss')}</Button>
      </div>
      {draft.status === 'error' && <p role="alert" className="text-xs text-danger">{t('chat.frame.saveFailed')}</p>}
    </section>
  );
}
