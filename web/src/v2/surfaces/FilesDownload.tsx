import { useEffect, useState, type ReactNode } from 'react';
import { Download } from 'lucide-react';
import { fetchFiles, fetchFilesAbout, type FilesAbout } from '../../shared/code/api';
import { Button } from '../components/ui/button';
import { codePaused, isPausedRefusal } from '../lib/code-tab-model';
import { saveBlob } from '../lib/download';
import { showDirectionControls } from '../../shared/visible-controls';
import '../i18n/folders';
import { useT } from '../i18n';
import { formatSize } from '../i18n/format';

const REASONS = { link: 'folders.why.link', git: 'folders.why.git', name: 'folders.why.name', duplicate: 'folders.why.duplicate', too_large: 'folders.why.too_large', repository: 'folders.why.repository' } as const;
const NO_ZIP = { too_large: 'folders.files.tooLarge', too_many: 'folders.files.tooMany', busy: 'folders.no.busy', none: 'folders.files.none', protected: 'folders.closedWhy', gone: 'folders.no.gone' } as const;
/** One of these for a server's code, or nothing. */
export const pick = <M extends Record<string, string>>(m: M, code: string | null | undefined): M[keyof M] | undefined => (code && Object.hasOwn(m, code) ? m[code as keyof M] : undefined);

function Names({ label, count, names }: { label: string; count: number; names: string[] }) {
  const t = useT();
  const shown = names.slice(0, 3); const rest = count - shown.length;
  return <li>{label}: <span dir="auto">{shown.length === 0 ? count : showDirectionControls(shown.join(', '))}</span>{shown.length > 0 && rest > 0 && ` ${t('folders.namesMore', { count: rest })}`}</li>;
}
/** What the zip would hold, read anew for each version. */
function useAbout(at: string, version: string, wanted: boolean): FilesAbout | 'reading' | 'failed' {
  const [about, setAbout] = useState<FilesAbout | 'reading' | 'failed'>('reading');
  useEffect(() => {
    if (!wanted) return undefined;
    let live = true;
    setAbout('reading');
    fetchFilesAbout(at).then((a) => { if (live) setAbout(a); }, () => { if (live) setAbout('failed'); });
    return () => { live = false; };
  }, [at, version, wanted]);
  return about;
}

/** One zip of the files at `at`: how many and how large, what it leaves out and what isn't in it any more, said before he presses (`note`), and the button (`button`), or why there is none.
 *  `version`: another one is looked at anew. */
export function useDownload(at: string, name: string, version: string, wanted: boolean): { note: ReactNode; button: ReactNode; problem: string } {
  const t = useT();
  const about = useAbout(at, version, wanted);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const load = async () => {
    if (busy) return;
    setBusy(true); setProblem('');
    // The name it has in his downloads: no sign a disk gives another meaning.
    try { saveBlob(await fetchFiles(at), `${name.replace(/[\\/:]/g, '-')}.zip`); } catch (e) { setProblem(isPausedRefusal(e) ? codePaused() : t(pick(NO_ZIP, (e as { code?: string } | null)?.code) ?? 'folders.take.noFiles')); }
    setBusy(false);
  };
  const zip = typeof about === 'object' ? about : null;
  return {
    problem,
    note: zip && (
      <>
        {zip.allowed && <p data-result-size="" className="code-quiet">{t('folders.take.files')}: {t.plural('folders.files', zip.files)}, {formatSize(zip.bytes, t.locale)}</p>}
        {zip.leftOut.length + zip.deleted.count > 0 && (
          <div data-result-about="" className="code-quiet"><p>{t('folders.files.without')}</p>
            <ul>{zip.leftOut.map((l) => <Names key={l.reason} label={t(pick(REASONS, l.reason) ?? 'folders.why.unknown')} count={l.count} names={l.names} />)}{zip.deleted.count > 0 && <Names label={t('folders.files.deleted')} count={zip.deleted.count} names={zip.deleted.names} />}</ul></div>
        )}
        {!zip.allowed && <p className="code-quiet">{t(pick(NO_ZIP, zip.code) ?? 'folders.take.noFiles')}</p>}
      </>
    ),
    button: (!zip || zip.allowed) && <Button variant="secondary" data-result-files="" className="phone:min-h-touch" disabled={busy || about === 'reading'} onClick={() => void load()}><Download aria-hidden />{t(busy ? 'folders.take.loading' : 'folders.take.files')}</Button>,
  };
}
