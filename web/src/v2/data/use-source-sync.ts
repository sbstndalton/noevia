import { useEffect, useRef, useState } from 'react';
import { onDeviceCleared } from '../../shared/account-device-state';
import { syncProjectSources } from '../../shared/api';
import { sourceRefresher } from '../../shared/source-refresh';
import { dismissSkippedToast, resolveSkippedToast, skippedToastDismissed, type SkippedSource } from '../../shared/source-status';
import { interfaceLocale, t as sharedT, type MessageKey, type Translate } from '../../shared/i18n';
import { plainError } from '../lib/errors';
import '../i18n/projects';
import { t } from '../i18n';
import { anyChatStreaming } from './streaming-state';

// B3: the project's linked storage folders are read again on their own, as classic does (App.tsx): when the project opens, when the window is
// focused or comes back online or visible, and at most every five minutes while it stays open. Not while the tab is hidden or offline, and not
// while a reply is streaming (the model is busy). A project with no linked folder is never asked. What a read leaves out is reported once, as a quiet
// note that can be dismissed for the rest of the session; a read that fails is a short line that tries again by itself.

/** The shared catalogue's reason words (why a file was left out) in the interface language, outside React. */
const sharedTranslate = (): Translate => Object.assign((key: MessageKey, params?: Record<string, string | number>) => sharedT(key, params), {
  plural: (key: string, count: number, params?: Record<string, string | number>) => sharedT(`${key}.${count === 1 ? 'one' : 'other'}` as MessageKey, { count, ...params }),
  locale: interfaceLocale(),
}) as Translate;

// Shared across screens, so going between a project's pages does not start a second read inside the cool-down (classic keeps the same two maps).
const lastAttempt: Record<string, number> = {};
const inFlight = new Set<string>();
const shownSkipped: Record<string, { signature: string; message: string }> = {};
/** For tests: the cool-downs only (a focus after this reads at once), keeping what was already reported. */
export function resetSourceCooldowns(): void {
  for (const k of Object.keys(lastAttempt)) delete lastAttempt[k];
  inFlight.clear();
}
/** For tests: everything. */
export function resetSourceSyncState(): void {
  for (const k of Object.keys(lastAttempt)) delete lastAttempt[k];
  for (const k of Object.keys(shownSkipped)) delete shownSkipped[k];
  inFlight.clear();
}
onDeviceCleared(() => { resetSourceSyncState(); });

export interface SourceSyncNote { kind: 'skipped' | 'failed'; text: string; count?: number }

export function useSourceSync(project: { id: string; sourceFolders?: string[] }, refresh: () => Promise<void>): { note: SourceSyncNote | null; dismiss: () => void } {
  const [note, setNote] = useState<SourceSyncNote | null>(null);
  const noteRef = useRef<SourceSyncNote | null>(null);
  noteRef.current = note;
  const refreshRef = useRef(refresh);
  refreshRef.current = refresh;
  const projectId = project.id;
  const folderKey = (project.sourceFolders || []).join('\n');

  useEffect(() => {
    if (!folderKey) { setNote(null); return; }
    const watcher = sourceRefresher({
      key: `${projectId}:${folderKey}`, attempts: lastAttempt, pending: inFlight,
      available: () => document.visibilityState === 'visible' && navigator.onLine && !anyChatStreaming(),
      refresh: () => syncProjectSources(projectId),
      updated: (result) => {
        const skipped = (result.skipped || []) as SkippedSource[];
        const prev = shownSkipped[projectId] || { signature: '', message: '' };
        const current = noteRef.current?.kind === 'skipped' ? prev.message : noteRef.current?.text ?? null;
        const { signature, message, show } = resolveSkippedToast(prev, skipped, current, sharedTranslate());
        shownSkipped[projectId] = { signature, message };
        if (show === null) setNote(null);
        else if (typeof show === 'string' && !skippedToastDismissed(projectId)) setNote({ kind: 'skipped', text: show, count: skipped.length });
        else if (noteRef.current?.kind === 'failed') setNote(null);
        void refreshRef.current();
      },
      failed: (error) => setNote({ kind: 'failed', text: plainError(error, t('projects.sync.failed')) }),
    });
    const revisit = () => { void watcher.run(); };
    revisit();
    const timer = window.setInterval(() => { void watcher.run(5 * 60000); }, 60000);
    window.addEventListener('focus', revisit);
    window.addEventListener('online', revisit);
    document.addEventListener('visibilitychange', revisit);
    return () => {
      watcher.dispose(); window.clearInterval(timer);
      window.removeEventListener('focus', revisit); window.removeEventListener('online', revisit);
      document.removeEventListener('visibilitychange', revisit);
    };
  }, [projectId, folderKey]);

  const dismiss = () => { if (noteRef.current?.kind === 'skipped') dismissSkippedToast(projectId); setNote(null); };
  return { note, dismiss };
}
