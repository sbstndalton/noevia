// "Preview" beside a page or a drawing Novie wrote in her answer: drawn behind the wall (lib/wall.ts), large, with her words about it left where they are.
// Her scripts never run in it.
import { useEffect, useMemo, useState } from 'react';
import { Eye } from 'lucide-react';
import { Dialog } from '../components/ui/dialog';
import { asPicture, drawable, walled, type Drawable } from '../lib/wall';
import '../i18n/novie';
import { useT } from '../i18n';
import { NovieView } from './NovieView';

export const previewTool = (code: string, lang: string) => { const as = drawable(code, lang); return as && <NoviePreview code={code} as={as} />; };

export function NoviePreview({ code, as }: { code: string; as: Drawable }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" data-novie-preview={as} onClick={() => setOpen(true)}><Eye aria-hidden className="inline size-3.5" /> {t('novie.preview.open')}</button>
      <Dialog open={open} onOpenChange={setOpen}>
        {open && (
          <NovieView data-novie-previewed={as} className="sm:max-w-5xl" title={t('novie.preview.title')} about={t('novie.preview.walled')} close={() => setOpen(false)}>
            {as === 'drawing' ? <Drawing code={code} /> : <Page code={code} />}
          </NovieView>
        )}
      </Dialog>
    </>
  );
}

/** A photograph of it (lib/wall.ts), and only to be looked at: neither a menu nor a finger nor a drag finds it. To keep the drawing itself there is Save, or its code. */
export function Drawing({ code }: { code: string }) {
  const t = useT();
  const [seen, setSeen] = useState<{ code: string; png: string | null } | null>(null), png = seen?.code === code ? seen.png : undefined;
  useEffect(() => { let here = true; void asPicture(code).then((to) => { if (here) setSeen({ code, png: to }); }); return () => { here = false; }; }, [code]);
  if (png === null) return <p role="alert" data-novie-undrawn="" className="text-sm text-fg-muted">{t('novie.preview.bad')}</p>;
  return <div className="nt-stage nt-drawing" aria-busy={png === undefined} onContextMenu={(e) => e.preventDefault()}>{png && <img src={png} alt={t('novie.preview.title')} draggable={false} onError={() => setSeen({ code, png: null })} />}</div>;
}

/** Scripts never run here: a browser lets them out of a frame in ways no policy closes yet (Security, Dec 28). It says so where a page has some. */
export function Page({ code }: { code: string }) {
  const t = useT();
  const page = useMemo(() => walled(code), [code]);
  return (
    <>
      {/<script|\son[a-z]+\s*=/i.test(code) && <p data-novie-still="" className="text-sm text-fg-muted">{t('novie.preview.still')}</p>}
      <iframe title={t('novie.preview.title')} srcDoc={page} sandbox="" referrerPolicy="no-referrer" className="nt-stage" />
    </>
  );
}
