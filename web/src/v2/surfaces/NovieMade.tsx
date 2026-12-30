// Files Novie made and gave him, under her message: one small card each, with its name, what it is and how large. A press fetches it, never before. Words are shown as
// words, a picture large, a web page or a drawing only behind the wall (lib/wall.ts), without scripts; everything can be saved.
import { isNext } from '../front';
import { useEffect, useMemo, useState, useSyncExternalStore, type ReactNode } from 'react';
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
const useMade = (store: NovieMadeStore): MadeState => useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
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

/** The one that is open. It stands beside the talk, not in it: a line that is drawn anew must not shut what he reads. */
export function NovieMadeOpen({ store }: { store: NovieMadeStore }) {
  const t = useT(), about = useAbout(), { open } = useMade(store);
  // He leaves her page: it doesn't stand there again when he comes back, and its bytes go.
  useEffect(() => () => store.shut(), [store]);
  return (
    <Dialog open={!!open} onOpenChange={(o) => { if (!o) store.shut(); }}>
      {open && (
        <NovieView data-novie-made-open={open.how} className="sm:max-w-5xl" title={<bdi className="nt-made-title">{showDirectionControls(open.it.name)}</bdi>} about={<>{t('novie.preview.title')} · {about(open.it)}</>} close={() => store.shut()}>
          {open.got ? <Shown key={open.it.made} it={open.it} got={open.got} store={store} /> : (
            <>
              <p role={open.how === 'fetching' ? 'status' : 'alert'} className="text-sm text-fg-muted">{t(open.how === 'gone' ? 'novie.made.gone' : open.how === 'lost' ? 'novie.made.lost' : 'novie.made.fetching')}</p>
              {open.how === 'lost' && <div><Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-made-again="" onClick={() => void store.look(open.it)}>{t('common.tryAgain')}</Button></div>}
            </>
          )}
        </NovieView>
      )}
    </Dialog>
  );
}

function Shown({ it, got, store }: { it: Made; got: NonNullable<NonNullable<MadeState['open']>['got']>; store: NovieMadeStore }) {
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
        <span role="status" className="text-sm text-fg-muted">{copied === 'no' ? t('novie.made.notCopied') : copied === 'yes' ? <span className="sr-only">{t('common.copied')}</span> : ''}</span>
      </div>
    </>
  );
}
