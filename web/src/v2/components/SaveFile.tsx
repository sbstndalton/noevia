import { useCallback, useEffect, useRef, useState } from 'react';
import { cn } from '../lib/utils';
import { NotFetched, saveFile, type NoFile } from '../lib/save-file';
import { Button } from './ui/button';
import '../i18n/common';
import { useT } from '../i18n';
import { formatSize } from '../i18n/format';

export interface Saving {
  /** Of the last file asked for: where it stands, and how large it is when it is too large. */
  how: { at: 'idle' | 'fetching' | NoFile; url: string; size: number };
  /** What became of it; nothing when a press was one too many, or the place is gone. */
  save: (url: string, named: string) => Promise<NoFile | 'saved' | undefined>;
  again: () => void;
}

/** One button that saves a file of this server (lib/save-file.ts). While one is fetched another press does nothing. `ends`: nothing of it outlives the place the button stands in: what is
 *  on its way is dropped, and so is the address of the copy. */
export function useSaveFile({ ends = false }: { ends?: boolean } = {}): Saving {
  const [how, setHow] = useState<Saving['how']>({ at: 'idle', url: '', size: 0 });
  const going = useRef<AbortController | null>(null), drop = useRef<(() => void) | null>(null), last = useRef<[string, string] | null>(null), here = useRef(true);
  useEffect(() => {
    here.current = true;
    return () => { here.current = false; if (ends) { going.current?.abort(); drop.current?.(); drop.current = null; } };
  }, [ends]);
  const save = useCallback<Saving['save']>(async (url, named) => {
    if (going.current) return undefined;
    const mine = going.current = new AbortController();
    last.current = [url, named];
    setHow({ at: 'fetching', url, size: 0 });
    try {
      const done = await saveFile(url, named, mine.signal);
      if (ends) { drop.current?.(); drop.current = done; }
      if (here.current) setHow({ at: 'idle', url, size: 0 });
      return 'saved';
    } catch (e) {
      if (mine.signal.aborted || !here.current) return undefined;
      const at = e instanceof NotFetched ? e.why : 'lost';
      setHow({ at, url, size: e instanceof NotFetched ? e.size : 0 });
      return at;
    } finally { going.current = null; }
  }, [ends]);
  const again = useCallback(() => { if (last.current) void save(...last.current); }, [save]);
  return { how, save, again };
}

/** What is said beside such a button. The line is always there, or a screen reader would not hear it fill. `url`: only what became of this file. */
export function SaveSays({ saving: { how, again }, url = how.url, className }: { saving: Saving; url?: string; className?: string }) {
  const t = useT(), at = how.url === url ? how.at : 'idle';
  return (
    <div data-save-says={at} className={at === 'idle' ? 'sr-only' : cn('flex min-w-0 flex-wrap items-center gap-x-2', className)}>
      <p role="status" className={cn('min-w-0 text-xs', at === 'fetching' ? 'text-fg-subtle' : 'text-danger')}>
        {at === 'fetching' ? t('common.file.fetching') : at === 'lost' ? t('common.file.lost') : at === 'large' ? t('common.file.large', { size: formatSize(how.size) }) : ''}
      </p>
      {at === 'lost' && <Button type="button" variant="ghost" size="sm" data-save-again="" onClick={again}>{t('common.tryAgain')}</Button>}
    </div>
  );
}
