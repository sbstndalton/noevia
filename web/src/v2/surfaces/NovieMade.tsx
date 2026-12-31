// Files Novie made and gave him, under her message: one small card each, with its name, what it is and how large. A press fetches it, never before. Words are shown as
// words, a picture large, a web page or a drawing only behind the wall (lib/wall.ts), without scripts; everything can be saved.
import { isNext } from '../front';
import { useEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { Copy, Download, File, FileText, Globe, Image, Shapes } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Dialog } from '../components/ui/dialog';
import { drawnFrom, LOOKS, type Made, type MadeState, type MadeType, type NovieMadeStore } from '../data/novie-made';
import { showDirectionControls } from '../../shared/visible-controls';
import { Large } from './NoviePictures';
import { Drawing, Page } from './NoviePreview';
import { NovieView } from './NovieView';
import '../i18n/common';
import '../i18n/novie';
import { useT } from '../i18n';
import { formatSize } from '../i18n/format';

const PICTURE = { icon: Image, word: 'novie.made.picture' } as const;
const KIND = {
  'image/png': PICTURE, 'image/jpeg': PICTURE, 'image/gif': PICTURE, 'image/webp': PICTURE, 'application/pdf': { icon: FileText, word: 'novie.made.pdf' }, 'image/svg+xml': { icon: Shapes, word: 'novie.made.drawing' },
  'text/html': { icon: Globe, word: 'novie.made.page' }, 'text/markdown': { icon: FileText, word: 'novie.made.markdown' }, 'text/plain': { icon: FileText, word: 'novie.made.text' }, 'application/octet-stream': { icon: File, word: 'novie.made.file' },
} as const satisfies Record<MadeType, unknown>;
export const useMade = (store: NovieMadeStore): MadeState => useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
const useAbout = () => { const t = useT(); return (it: Made) => `${t(KIND[it.type].word)} · ${formatSize(it.size).replace(/\s/g, '\u00a0')}`; };
/** A long name is cut in the middle: how it ends says what opens it. The whole of it is in its label and in its window. */
const short = (name: string) => { const all = [...name]; return all.length > 64 ? `${all.slice(0, 44).join('')}…${all.slice(-16).join('')}` : name; };

export function NovieMadeCards({ made, store }: { made: Made[]; store: NovieMadeStore }) {
  const t = useT(), { cards } = useMade(store);
  return <ul className="nt-made" data-novie-made="" data-sky-glass={isNext() ? '' : undefined} aria-label={t('novie.made.list')}>{made.map((it) => <Card key={it.made} it={it} how={cards[it.made]} store={store} />)}</ul>;
}

/** The same card in the list of all of them (next/menu/made). `gone`: her door has said so already, and then nobody knows what it was. */
export function NovieMadeOne({ it, gone, store, children }: { it: Made; gone: boolean; store: NovieMadeStore; children: ReactNode }) {
  const { cards } = useMade(store);
  return <Card it={it} how={gone ? 'gone' : cards[it.made]} nameless={gone} store={store}>{children}</Card>;
}

function Card({ it, how, store, nameless = false, children }: { it: Made; how: MadeState['cards'][string] | undefined; store: NovieMadeStore; /** What it was and how large isn't known any more. */ nameless?: boolean; children?: ReactNode }) {
  const t = useT(), about = useAbout()(it), name = showDirectionControls(it.name), Icon = KIND[it.type].icon, gone = how === 'gone';
  const what = (
    <>
      <Icon aria-hidden className="size-5 shrink-0" />
      <span className="nt-made-what"><bdi>{short(name)}</bdi>{!nameless && <small>{about}</small>}</span>
    </>
  );
  // Gone, the buttons stay where they are and do nothing: the focus is on one of them.
  const press = (fn: () => void) => ({ 'aria-disabled': gone || undefined, onClick: () => { if (!gone) fn(); } });
  return (
    <li data-novie-made-file={it.type} data-how={how}>
      {LOOKS[it.type]
        ? <button type="button" className="nt-made-look" aria-label={nameless ? name : `${t('novie.made.open', { name })}, ${about}`} {...press(() => void store.look(it))}>{what}</button>
        : <div className="nt-made-look">{what}</div>}
      <button type="button" className="nt-made-save" data-novie-made-save="" aria-label={t('novie.made.save', { name })} title={t('novie.picture.save')} {...press(() => void store.save(it))}><Download aria-hidden className="size-5" /></button>
      {it.type === 'application/pdf' && !how && <p className="nt-made-says">{t('novie.made.onlySave')}</p>}
      <p role="status" className="nt-made-says">{how === 'fetching' ? t('novie.made.fetching') : how ? t(how === 'gone' ? 'novie.made.gone' : 'novie.made.lost') : ''}</p>
      {children}
    </li>
  );
}

/** The same card as a tile in "What she made" (next/menu/made): concept's drawn sheet, name and kind only. Nothing of a file is fetched before he presses it, or "Show pictures": then a picture is asked for while its tile is on the screen. */
export function NovieMadeTile({ it, gone, store, goneFooter }: { it: Made; gone: boolean; store: NovieMadeStore; /** Shown under the tile when it is gone (date and task link), outside the button. */ goneFooter?: ReactNode }) {
  const { cards, peeks } = useMade(store), box = useRef<HTMLLIElement>(null);
  const t = useT(), name = showDirectionControls(it.name), how = gone ? 'gone' : cards[it.made], isGone = how === 'gone', kind = t(KIND[it.type].word);
  const shows = !!peeks && !isGone && LOOKS[it.type] === 'picture', small = shows ? peeks[it.made] : undefined;
  useEffect(() => {
    if (!shows || !box.current || typeof IntersectionObserver === 'undefined') return undefined;
    const eye = new IntersectionObserver((found) => { if (found[found.length - 1]?.isIntersecting) store.peek(it); else store.unpeek(it); });
    eye.observe(box.current);
    return () => { eye.disconnect(); store.unpeek(it); };
  }, [shows, it.made, store]);
  return (
    <li ref={box} data-novie-made-file={it.type} data-how={how}>
      <button
        type="button"
        className="nt-made-look nxm-tile"
        aria-disabled={isGone || undefined}
        aria-label={isGone ? `${name}, ${t('novie.made.gone')}` : `${t('novie.made.open', { name })}, ${kind}`}
        onClick={() => { if (!isGone) void store.look(it); }}
      >
        {small ? <img className="nxm-art nxm-art-small" src={small} alt="" draggable={false} /> : <MadeArt type={it.type} gone={isGone} />}
        <b><bdi>{short(name)}</bdi></b>
        <small>{isGone ? t('novie.made.gone') : kind}</small>
      </button>
      {(how === 'fetching' || how === 'lost') && <small role="status" className="nxm-tile-status">{t(how === 'fetching' ? 'novie.made.fetching' : 'novie.made.lost')}</small>}
      {isGone && goneFooter}
    </li>
  );
}

/** Drawn sheet from the concept (noevia-v62) for each file kind; never runs or fetches file contents. */
function MadeArt({ type, gone }: { type: MadeType; gone: boolean }) {
  if (gone || type === 'application/octet-stream') {
    return <span className="nxm-art nxm-art-unknown" aria-hidden="true"><File className="size-7" strokeWidth={1.75} /></span>;
  }
  if (type === 'text/html') {
    return (
      <svg className="nxm-art" viewBox="0 0 150 96" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
        <rect width="150" height="96" className="nxm-art-bg" />
        <rect x="16" y="16" width="118" height="64" rx="8" className="nxm-art-card" />
        <rect x="28" y="30" width="40" height="36" rx="5" className="nxm-art-accent" />
        <path d="M80 36h40M80 50h28" className="nxm-art-page-lines" strokeWidth="5" />
      </svg>
    );
  }
  if (type === 'text/markdown' || type === 'text/plain' || type === 'application/pdf') {
    return (
      <svg className="nxm-art" viewBox="0 0 150 96" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
        <rect width="150" height="96" className="nxm-art-bg" />
        <path d="M20 24h74M20 38h100M20 52h88M20 66h60" className="nxm-art-lines" strokeWidth="5" />
      </svg>
    );
  }
  return <span className="nxm-art nxm-art-unknown" aria-hidden="true"><Image className="size-7" strokeWidth={1.75} /></span>;
}

/** The one that is open. It stands beside the talk, not in it: a line that is drawn anew must not shut what he reads. */
export function NovieMadeOpen({ store, extra }: { store: NovieMadeStore; extra?: (it: Made) => { about?: ReactNode; acts?: ReactNode } | undefined }) {
  const t = useT(), about = useAbout(), { open, cards } = useMade(store);
  // He leaves her page: it doesn't stand there again when he comes back, and its bytes go.
  useEffect(() => () => store.shut(), [store]);
  const more = open ? extra?.(open.it) : undefined;
  const noPreview = open ? LOOKS[open.it.type] === null && !open.got : false;
  const saveHow = open && noPreview ? cards[open.it.made] : undefined;
  const openHow = open && noPreview && cards[open.it.made] === 'gone' ? 'gone' : open?.how;
  return (
    <Dialog open={!!open} onOpenChange={(o) => { if (!o) store.shut(); }}>
      {open && (
        <NovieView data-novie-made-open={openHow} className="sm:max-w-5xl" title={<bdi className="nt-made-title">{showDirectionControls(open.it.name)}</bdi>} about={<>{t('novie.preview.title')} · {about(open.it)}{more?.about ? <> · {more.about}</> : null}</>} close={() => store.shut()}>
          {open.got ? <Shown key={open.it.made} it={open.it} got={open.got} store={store} acts={more?.acts} /> : (
            <>
              <p role={openHow === 'gone' || openHow === 'lost' ? 'alert' : 'status'} className="text-sm text-fg-muted">{t(openHow === 'gone' ? 'novie.made.gone' : openHow === 'lost' ? 'novie.made.lost' : noPreview ? 'novie.made.cannot' : 'novie.made.fetching')}</p>
              {noPreview && openHow !== 'gone' && <p role="status" className="text-sm text-fg-muted" data-novie-made-save-status="">{saveHow === 'fetching' ? t('novie.made.fetching') : saveHow === 'lost' ? t('novie.made.lost') : ''}</p>}
              <div className="nt-acts">
                {noPreview && openHow !== 'gone' && <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-made-save="" onClick={() => void store.save(open.it)}><Download aria-hidden /> {t('novie.picture.save')}</Button>}
                {openHow === 'lost' && !noPreview && <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-made-again="" onClick={() => void store.look(open.it)}>{t('common.tryAgain')}</Button>}
                {more?.acts}
              </div>
            </>
          )}
        </NovieView>
      )}
    </Dialog>
  );
}

function Shown({ it, got, store, acts }: { it: Made; got: NonNullable<NonNullable<MadeState['open']>['got']>; store: NovieMadeStore; acts?: ReactNode }) {
  const t = useT(), drawn = useMemo(() => drawnFrom(it, got), [it, got]), [bad, setBad] = useState(false), [copied, setCopied] = useState<'yes' | 'no' | null>(null);
  const copy = (text: string) => { const no = () => setCopied('no'); if (!navigator.clipboard) { no(); return; } navigator.clipboard.writeText(text).then(() => { setCopied('yes'); window.setTimeout(() => setCopied((c) => (c === 'yes' ? null : c)), 1500); }, no); };
  const says = (text: string) => <p className="text-sm text-fg-muted" data-novie-made-says="">{text}</p>;
  const name = showDirectionControls(it.name);
  return (
    <>
      {drawn.as === 'empty' ? says(t('novie.file.empty'))
        : drawn.as === 'large' ? says(t('novie.made.large'))
        : drawn.as === 'picture' && !bad ? <Large src={drawn.src} name={name} onError={() => setBad(true)} />
        : drawn.as === 'words' ? <>{drawn.whole && says(t('novie.made.start'))}<pre tabIndex={0} role="region" aria-label={name} dir="auto" className="nt-made-words">{showDirectionControls(drawn.text)}</pre></>
        : drawn.as === 'page' ? <>{says(t('novie.preview.walled'))}<Page code={drawn.code} /></>
        : drawn.as === 'drawing' ? <>{says(t('novie.preview.walled'))}<Drawing code={drawn.code} /></>
        : says(t('novie.made.cannot'))}
      <div className="nt-acts">
        {drawn.as === 'words' && <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-made-copy="" onClick={() => copy(drawn.whole ?? drawn.text)}><Copy aria-hidden /> {t(copied === 'yes' ? 'common.copied' : 'common.copy')}</Button>}
        <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-made-save="" onClick={() => void store.save(it)}><Download aria-hidden /> {t('novie.picture.save')}</Button>
        {acts}
        <span role="status" className="text-sm text-fg-muted">{copied === 'no' ? t('novie.made.notCopied') : copied === 'yes' ? <span className="sr-only">{t('common.copied')}</span> : ''}</span>
      </div>
    </>
  );
}
