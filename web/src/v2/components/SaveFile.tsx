import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { cn } from '../lib/utils';
import { saveBlob } from '../lib/download';
import { fetchFile, LARGEST, NotFetched, untilSignOut, type NoFile } from '../lib/save-file';
import { Button } from './ui/button';
import '../i18n/common';
import { useT } from '../i18n';
import { formatSize } from '../i18n/format';

/** After a longer fetch his press may no longer count for the browser. It is saved all the same, but nothing tells the page whether that worked: so it also says that the file is here, with
 *  a button to save it by a press of now. */
export const LATE = { ms: 4000 };
/** How long that stands there, and the file with it: as long as the address of a copy (lib/download.ts). */
const HELD_MS = 60_000;

interface How {
  /** Of the last file asked for. `ready`: it took long, and is here. */
  at: 'idle' | 'fetching' | 'ready' | NoFile;
  url: string;
  /** When it is too large: how large, or 0 when only the limit is known. */
  size: number;
  /** Asked for by "Try again": that button stays while it is fetched, and the focus on it. */
  again: boolean;
  /** Another file he pressed for meanwhile. */
  other: string;
}
export interface Saving {
  how: How;
  /** What became of it; nothing when a press was one too many, or the place is gone. */
  save: (url: string, named: string) => Promise<NoFile | 'saved' | undefined>;
  /** What the button beside the words does: ask once more, or save what is here. */
  again: () => void;
  /** Where the focus was when he asked. */
  from: RefObject<HTMLElement | null>;
}
const IDLE: How = { at: 'idle', url: '', size: 0, again: false, other: '' };

/** One button that saves a file of this server (lib/save-file.ts). While one is fetched another press fetches nothing. `ends`: nothing of it outlives the place the button stands in: what
 *  is on its way is dropped, and so is the address of the copy. A sign-out drops in any case what is on its way, and what is here and waits for a second press. */
export function useSaveFile({ ends = false }: { ends?: boolean } = {}): Saving {
  const [how, setHow] = useState<How>(IDLE);
  const going = useRef<AbortController | null>(null), last = useRef<[string, string] | null>(null), here = useRef(true), from = useRef<HTMLElement | null>(null);
  const drop = useRef<(() => void) | null>(null), held = useRef<{ blob: Blob; name: string; timer: number; end: () => void } | null>(null);
  const letGo = useCallback(() => { const now = held.current; held.current = null; if (now) { window.clearTimeout(now.timer); untilSignOut.delete(now.end); } }, []);
  const give = useCallback((blob: Blob, name: string) => {
    const done = saveBlob(blob, name);
    if (ends) { drop.current?.(); drop.current = done; }
    return done;
  }, [ends]);
  useEffect(() => {
    here.current = true;
    return () => { here.current = false; letGo(); if (ends) { going.current?.abort(); drop.current?.(); drop.current = null; } };
  }, [ends, letGo]);
  const ask = useCallback(async (url: string, named: string, again: boolean): Promise<NoFile | 'saved' | undefined> => {
    if (going.current) { if (last.current?.[0] !== url) setHow((h) => ({ ...h, other: url })); return undefined; }
    const mine = going.current = new AbortController(), began = performance.now(), say = (more: Partial<How>) => { if (here.current) setHow({ ...IDLE, url, ...more }); };
    const stop = () => mine.abort();
    untilSignOut.add(stop); letGo();
    last.current = [url, named];
    if (!again) from.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    say({ at: 'fetching', again });
    try {
      const { blob, name } = await fetchFile(url, named, mine.signal);
      mine.signal.throwIfAborted();
      const done = give(blob, name);
      if (here.current && performance.now() - began > LATE.ms) {
        const end = () => { letGo(); done(); say({}); };
        held.current = { blob, name, end, timer: window.setTimeout(() => { letGo(); say({}); }, HELD_MS) };
        untilSignOut.add(end);
        say({ at: 'ready' });
      } else say({});
      return 'saved';
    } catch (e) {
      if (mine.signal.aborted) { say({}); return undefined; }
      const why = e instanceof NotFetched ? e.why : 'lost';
      say({ at: why, size: e instanceof NotFetched ? e.size : 0 });
      return here.current ? why : undefined;
    } finally { going.current = null; untilSignOut.delete(stop); }
  }, [give, letGo]);
  const save = useCallback<Saving['save']>((url, named) => ask(url, named, false), [ask]);
  const again = useCallback(() => {
    const now = held.current;
    if (now) { letGo(); give(now.blob, now.name); setHow((h) => ({ ...IDLE, url: h.url })); } else if (last.current) void ask(...last.current, true);
  }, [ask, give, letGo]);
  return { how, save, again, from };
}

/** What is said beside such a button. The line is always there, or a screen reader would not hear it fill. `url`: only what became of this file. */
export function SaveSays({ saving: { how, again, from }, url = how.url, className }: { saving: Saving; url?: string; className?: string }) {
  const t = useT(), at = how.url === url ? how.at : how.at === 'fetching' && how.other === url ? 'other' : 'idle';
  const more = at === 'lost' || at === 'ready' || (at === 'fetching' && how.again), focused = useRef(false);
  // The small button goes when it has nothing left to do: the focus goes back to where he asked.
  useLayoutEffect(() => {
    if (more || !focused.current) return;
    focused.current = false;
    if (!document.activeElement || document.activeElement === document.body) from.current?.focus();
  }, [more, from]);
  const words = at === 'fetching' ? t('common.file.fetching') : at === 'other' ? t('common.file.another') : at === 'ready' ? t('common.file.ready') : at === 'lost' ? t('common.file.lost')
    : at === 'large' ? t('common.file.large', { size: how.size ? formatSize(how.size) : `> ${formatSize(LARGEST)}` }) : '';
  return (
    <div data-save-says={at} className={at === 'idle' ? 'sr-only' : cn('flex min-w-0 flex-wrap items-center gap-x-2', className)}>
      <p role="status" className={cn('min-w-0 text-xs', at === 'lost' || at === 'large' ? 'text-danger' : 'text-fg-subtle')}>{words}</p>
      {more && (
        <Button type="button" variant="ghost" size="sm" data-save-again="" aria-disabled={at === 'fetching' || undefined} onFocus={() => { focused.current = true; }} onBlur={() => { focused.current = false; }} onClick={again}>
          {t(at === 'ready' ? 'common.save' : 'common.tryAgain')}
        </Button>
      )}
    </div>
  );
}
