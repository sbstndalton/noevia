import { useEffect, useMemo, useRef, useState } from 'react';
import { plainError } from '../lib/errors';
import { Button } from '../components/ui/button';
import { listFiles, readFile } from '../../shared/diary-workspace';
import { searchMarkdownFolder } from '../../shared/diary-file-search';
import { linkedNotes, titleOf } from '../lib/diary-files-model';
import { useT } from '../i18n';
import '../i18n/diary';

/**
 * The notes one step away from the open file, as short lists: where this note links to (read from the text on screen, so a link
 * typed a moment ago shows) and which notes link here (found by an explicit, bounded scan of at most 50 files, the same one
 * classic's "find links to this file" runs). Nothing is indexed or written. Classic also draws these as a picture; this keeps
 * the lists, which read the same on a phone and by keyboard.
 */
export function LinkedNotes({ path, text, busy, onOpen }: { path: string; text: string; busy: boolean; onOpen: (path: string) => void }) {
  const t = useT();
  const [scan, setScan] = useState<{ phase: 'idle' | 'loading' | 'done' | 'error'; backlinks: string[]; partial: boolean; error: string }>({ phase: 'idle', backlinks: [], partial: false, error: '' });
  const abort = useRef<AbortController | null>(null);
  // Another file is open: the earlier scan is not about it.
  useEffect(() => { abort.current?.abort(); setScan({ phase: 'idle', backlinks: [], partial: false, error: '' }); return () => abort.current?.abort(); }, [path]);

  const run = async () => {
    abort.current?.abort();
    const controller = new AbortController();
    abort.current = controller;
    const timer = window.setTimeout(() => controller.abort(), 15000);
    setScan({ phase: 'loading', backlinks: [], partial: false, error: '' });
    try {
      const report = await searchMarkdownFolder({
        path: '', query: path, kind: 'backlinks', signal: controller.signal,
        list: (dir) => listFiles(dir, controller.signal), read: (file) => readFile(file, controller.signal),
      });
      if (!controller.signal.aborted) setScan({ phase: 'done', backlinks: report.results.map((r) => r.path), partial: report.partial, error: '' });
    } catch (e) {
      if (abort.current === controller) setScan({ phase: 'error', backlinks: [], partial: false, error: controller.signal.aborted ? t('diary.li.tooLong') : plainError(e, t('diary.li.failed')) });
    } finally { window.clearTimeout(timer); }
  };

  const notes = useMemo(() => linkedNotes({ path, text, backlinks: scan.backlinks }), [path, text, scan.backlinks]);
  const groups: { label: string; paths: string[] }[] = [
    { label: t('diary.li.both'), paths: notes.both },
    { label: t('diary.li.out'), paths: notes.out },
    { label: t('diary.li.in'), paths: notes.in },
  ].filter((g) => g.paths.length);

  return (
    <section aria-label={t('diary.li.aria')} className="flex flex-col gap-2 border-t border-border pt-3 text-sm">
      <h3 className="font-medium text-fg">{t('diary.li.aria')}</h3>
      <p className="text-fg-muted">{t('diary.li.intro')}</p>
      {groups.length === 0 && scan.phase !== 'loading' && <p className="text-fg-subtle">{scan.phase === 'done' ? t('diary.li.noneDone') : t('diary.li.noneYet')}</p>}
      {groups.map((g) => (
        <div key={g.label} role="group" aria-label={g.label} className="flex flex-col gap-1">
          <p className="text-xs text-fg-subtle">{g.label} ({g.paths.length})</p>
          <div className="flex flex-wrap gap-1.5">
            {g.paths.map((p) => <Button key={p} variant="outline" size="sm" disabled={busy} title={p} onClick={() => onOpen(p)}>{titleOf(p)}</Button>)}
          </div>
        </div>
      ))}
      {notes.hidden > 0 && <p className="text-xs text-fg-subtle">{t('diary.li.hidden', { count: notes.hidden })}</p>}
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="ghost" size="sm" disabled={busy || scan.phase === 'loading'} onClick={() => void run()}>{scan.phase === 'loading' ? t('diary.li.looking') : scan.phase === 'done' ? t('diary.li.lookAgain') : t('diary.li.find')}</Button>
        {scan.phase === 'done' && scan.partial && <span className="text-xs text-fg-subtle">{t('diary.li.partial')}</span>}
      </div>
      {scan.phase === 'error' && <p role="alert" className="text-danger">{scan.error}</p>}
    </section>
  );
}
