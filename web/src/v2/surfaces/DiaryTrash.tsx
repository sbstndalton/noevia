import { useEffect, useRef, useState } from 'react';
import { plainError } from '../lib/errors';
import { Button } from '../components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '../components/ui/dialog';
import { invalidateFileListings } from '../../shared/diary-workspace';
import { listTrash, restoreFile, type TrashRecord } from '../data/diary-api';
import { useT } from '../i18n';
import '../i18n/diary';
import '../i18n/common';

/**
 * The Diary's Trash (app-managed storage): files moved to Trash, and a Restore for each. A file comes back to its original
 * name if nothing else is there. Nothing is deleted for good by this screen, and nothing is deleted automatically.
 */
export function DiaryTrash({ open, onOpenChange, managed, onRestored }: { open: boolean; onOpenChange: (open: boolean) => void; managed: boolean; onRestored: () => void }) {
  const t = useT();
  const [records, setRecords] = useState<TrashRecord[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);

  const load = async (after = '') => {
    setBusy(true); setError('');
    try {
      const page = await listTrash(after);
      if (!live.current) return;
      setRecords((old) => (after && old ? [...old, ...page.records] : page.records));
      setNext(page.next);
    } catch (e) { if (live.current) setError(plainError(e, t('diary.tr.readFailed'))); }
    finally { if (live.current) setBusy(false); }
  };
  // Read the Trash each time it opens, so a file moved a moment ago is listed.
  useEffect(() => { if (open && managed) { setStatus(''); void load(); } else if (!open) { setRecords(null); setNext(null); setError(''); } /* eslint-disable-next-line react-hooks/exhaustive-deps */ }, [open, managed]);

  const restore = async (r: TrashRecord) => {
    setBusy(true); setError(''); setStatus('');
    try {
      await restoreFile(r.id);
      invalidateFileListings();
      if (!live.current) return;
      setStatus(t('diary.tr.restored', { path: r.path }));
      onRestored();
      await load();
    } catch (e) { if (live.current) { setError(plainError(e, t('diary.tr.restoreFailed'))); setBusy(false); } }
  };

  const trashed = (records ?? []).filter((r) => r.state === 'trashed');
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{t('diary.tr.title')}</DialogTitle>
          <DialogDescription>{t('diary.tr.desc')}</DialogDescription>
        </DialogHeader>
        {!managed && <p className="text-sm text-fg-muted">{t('diary.tr.notManaged')}</p>}
        {managed && (
          <div className="flex flex-col gap-3 text-sm">
            {status && <p role="status" className="text-fg">{status}</p>}
            {error && <p role="alert" className="text-danger">{error}</p>}
            {records === null && !error && <p role="status" className="text-fg-subtle">{t('diary.tr.reading')}</p>}
            {records !== null && trashed.length === 0 && <p className="text-fg-subtle">{t('diary.tr.empty')}</p>}
            <ul className="flex max-h-80 list-none flex-col gap-2 overflow-y-auto">
              {trashed.map((r) => (
                <li key={r.id} className="flex items-center gap-2 border-b border-border pb-2">
                  <span className="min-w-0 flex-1 break-all text-fg">{r.path}</span>
                  <Button size="sm" variant="outline" disabled={busy} aria-label={t('diary.tr.restoreName', { path: r.path })} onClick={() => void restore(r)}>{t('diary.tr.restore')}</Button>
                </li>
              ))}
            </ul>
            {next && <Button size="sm" variant="ghost" className="self-start" disabled={busy} onClick={() => void load(next)}>{t('diary.tr.showMore')}</Button>}
            <Button size="sm" variant="ghost" className="self-start" disabled={busy} onClick={() => void load()}>{t('diary.tr.reload')}</Button>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
