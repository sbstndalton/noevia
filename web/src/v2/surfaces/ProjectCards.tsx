import { useEffect, useRef, useState } from 'react';
import { Lock, Pencil, Trash2 } from 'lucide-react';
import { plainError } from '../lib/errors';
import { archivePatch, isDirty, memoryText, memoryWithout, parseMemory } from '../lib/projects-model';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Card, CardContent, CardHeader, CardTitle } from '../components/ui/card';
import { Textarea } from '../components/ui/textarea';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { useWorkspace } from '../data/workspace';
import { saveProjectConfig } from '../../shared/api';
import type { Project } from '../../shared/types';
import '../i18n/common';
import '../i18n/projects';
import '../i18n/shell';
import { t as tNow, useT } from '../i18n';

const BOX = 'min-h-24 max-h-72 overflow-y-auto rounded-md px-3 py-2 text-sm focus-visible:ring-2 focus-visible:ring-brand bg-field';

/** Saves one change to a project and re-reads the workspace so every screen shows what the server holds. */
export function useProjectSave() {
  const { refresh } = useWorkspace();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (projectId: string, patch: Parameters<typeof saveProjectConfig>[1], fallback: string): Promise<boolean> => {
    setBusy(true); setError(null);
    try { await saveProjectConfig(projectId, patch); await refresh(); return true; }
    catch (e) { setError(plainError(e, fallback)); return false; }
    finally { setBusy(false); }
  };
  return { busy, error, run, clearError: () => setError(null) };
}

/** A text box for a value saved on the project. Follows the saved value until the person starts typing. */
function useDraft(saved: string) {
  const [draft, setDraft] = useState(saved);
  const base = useRef(saved);
  useEffect(() => {
    if (base.current === saved) return;
    // A change from elsewhere (another tab, the assistant) shows up unless the person has unsaved typing.
    if (!isDirty(base.current, draft)) setDraft(saved);
    base.current = saved;
  }, [saved]);
  return [draft, setDraft] as const;
}

export function InstructionsCard({ project }: { project: Project }) {
  const t = useT();
  const saved = project.instructions || '';
  const [draft, setDraft] = useDraft(saved);
  const { busy, error, run, clearError } = useProjectSave();
  const [justSaved, setJustSaved] = useState(false);
  const dirty = isDirty(saved, draft);
  const save = async () => {
    if (!dirty || busy) return;
    if (await run(project.id, { instructions: draft.replace(/\s+$/, '') }, t('projects.cards.instrSaveFailed'))) setJustSaved(true);
  };
  return (
    <Card>
      <CardHeader><CardTitle>{t('projects.cards.instructions')}</CardTitle></CardHeader>
      <p className="text-xs text-fg-subtle">{t('projects.cards.instrHint')}</p>
      <Textarea
        value={draft}
        onChange={(e) => { setDraft(e.target.value); setJustSaved(false); clearError(); }}
        onKeyDown={(e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) { e.preventDefault(); void save(); } }}
        rows={4}
        placeholder={t('projects.cards.instrPlaceholder')}
        aria-label={t('projects.cards.instrAria')}
        className={BOX}
      />
      {error && <p role="alert" className="text-sm text-danger">{error}</p>}
      <div className="flex items-center justify-between gap-2">
        <span role="status" className="text-xs text-fg-subtle">{dirty ? t('projects.cards.unsaved') : justSaved ? t('projects.cards.saved') : ''}</span>
        <span className="flex gap-2">
          {dirty && <Button size="sm" variant="ghost" disabled={busy} onClick={() => { setDraft(saved); clearError(); }}>{t('projects.cards.discard')}</Button>}
          <Button size="sm" variant="brand" disabled={!dirty || busy} onClick={() => void save()}>{busy ? t('common.saving') : t('projects.cards.saveInstr')}</Button>
        </span>
      </div>
    </Card>
  );
}

export function MemoryCard({ project }: { project: Project }) {
  const t = useT();
  const memories = project.memories || [];
  const { busy, error, run, clearError } = useProjectSave();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState('');
  const [forget, setForget] = useState<{ index: number; text: string } | 'all' | null>(null);
  const start = () => { setDraft(memoryText(memories)); clearError(); setEditing(true); };
  const save = async () => {
    if (await run(project.id, { memories: parseMemory(draft) }, t('projects.cards.memSaveFailed'))) setEditing(false);
  };
  const confirmForget = async () => {
    const target = forget;
    setForget(null);
    if (!target) return;
    await run(project.id, { memories: target === 'all' ? [] : memoryWithout(memories, target.index) }, t('projects.cards.forgetFailed'));
  };
  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('settingsPage.memory')}</CardTitle>
        <span className="flex items-center gap-1">
          <Badge variant="outline"><Lock /> {t('projects.cards.onlyYou')}</Badge>
          {!editing && <Button variant="ghost" size="icon-sm" aria-label={t('projects.cards.editMemory')} onClick={start}><Pencil /></Button>}
        </span>
      </CardHeader>
      <p className="text-xs text-fg-subtle">{t('projects.cards.memHint')}</p>
      {editing ? (
        <>
          <Textarea value={draft} onChange={(e) => setDraft(e.target.value)} rows={5} aria-label={t('projects.cards.memAria')} placeholder={t('projects.cards.memPlaceholder')} className={BOX} />
          {error && <p role="alert" className="text-sm text-danger">{error}</p>}
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => { setEditing(false); clearError(); }}>{t('common.cancel')}</Button>
            <Button size="sm" variant="brand" disabled={busy || !isDirty(memoryText(memories), draft)} onClick={() => void save()}>{busy ? t('common.saving') : t('projects.cards.saveMemory')}</Button>
          </div>
        </>
      ) : (
        <CardContent>
          {memories.length === 0 && <span className="text-sm text-fg-subtle">{t('projects.cards.memEmpty')}</span>}
          {memories.map((m, i) => (
            <span key={`${i}-${m}`} className="flex items-start gap-2 text-sm text-fg-muted">
              <span className="min-w-0 flex-1 break-words">{m}</span>
              <Button variant="ghost" size="icon-sm" aria-label={t('projects.cards.forgetLine', { line: m })} disabled={busy} onClick={() => setForget({ index: i, text: m })}><Trash2 /></Button>
            </span>
          ))}
          {memories.length > 1 && <Button size="sm" variant="ghost" className="self-start" disabled={busy} onClick={() => setForget('all')}>{t('projects.cards.forgetAll')}</Button>}
          {error && <p role="alert" className="text-sm text-danger">{error}</p>}
        </CardContent>
      )}
      <AlertDialog open={!!forget} onOpenChange={(o) => { if (!o) setForget(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{forget === 'all' ? t('projects.cards.forgetAllTitle') : t('projects.cards.forgetThis')}</AlertDialogTitle>
            <AlertDialogDescription>
              {forget === 'all' ? t.plural('projects.cards.forgetAllBody', memories.length) : forget ? t('projects.cards.forgetOneBody', { text: forget.text }) : ''}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('projects.cards.keepIt')}</AlertDialogCancel>
            <AlertDialogAction onClick={() => void confirmForget()}>{forget === 'all' ? t('projects.cards.forgetAll') : t('projects.cards.forget')}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Card>
  );
}

/** Archive moves a project out of the way and keeps everything in it; Restore brings it back. Both are one saved change. */
export function useSetArchived() {
  const { busy, error, run, clearError } = useProjectSave();
  const set = (project: Project, archived: boolean) =>
    run(project.id, archivePatch(archived), archived ? tNow('projects.cards.archiveFailed') : tNow('projects.cards.restoreFailed'));
  return { busy, error, set, clearError };
}

/** The confirm before a project is archived. Nothing is deleted; the copy says where to find it again. */
export function ArchiveDialog({ project, onClose, onArchive }: { project: Project | null; onClose: () => void; onArchive: (p: Project) => void }) {
  const t = useT();
  return (
    <AlertDialog open={!!project} onOpenChange={(o) => { if (!o) onClose(); }}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t('projects.cards.archiveTitle', { name: project?.name ?? '' })}</AlertDialogTitle>
          <AlertDialogDescription>{t('projects.cards.archiveBody')}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
          <AlertDialogAction onClick={() => { if (project) onArchive(project); }}>{t('projects.cards.archiveAction')}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
