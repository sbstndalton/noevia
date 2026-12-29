// His last message once more: other words for it, in its own place in the talk, so that what stands in the box stays there. And the talk itself made shorter (data/novie-shorten.ts),
// asked once. What becomes of her old answer is said before the press: it goes from the talk, and what she did for it stays done.
import { useEffect, useId, useRef, useState, useSyncExternalStore } from 'react';
import { ArrowUp, FoldVertical } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Textarea } from '../components/ui/textarea';
import type { NovieShorten, ShortWhy } from '../data/novie-shorten';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/novie';
import './novie-redo.css';

const TOUCH = 'pointer-coarse:min-h-touch';
export interface Edit { text: string; was: string; files: boolean }

/** In place of his bubble. */
export function EditLast({ edit, going, type, send, drop }: { edit: Edit; going: boolean; type: (text: string) => void; send: () => void; drop: () => void }) {
  const t = useT(), { sendKey } = useAccountPreferences(), says = useId();
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => { const el = box.current; if (!el) return; el.focus({ preventScroll: true }); el.setSelectionRange(el.value.length, el.value.length); }, []);
  // In view down to its buttons, also when it grows and when a keyboard comes up; his words before the buttons when both have no room.
  useEffect(() => {
    const show = () => { const el = box.current; if (!el?.form?.contains(document.activeElement)) return; el.form.scrollIntoView?.({ block: 'nearest' }); el.scrollIntoView?.({ block: 'nearest' }); };
    let frame = 0;
    const later = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(show); };
    show();
    window.visualViewport?.addEventListener('resize', later);
    return () => { cancelAnimationFrame(frame); window.visualViewport?.removeEventListener('resize', later); };
  }, [edit.text]);
  return (
    <form className="nt-edit" data-novie-edit="" aria-label={t('novie.redo.changeLabel')} onSubmit={(e) => { e.preventDefault(); send(); }}
      onKeyDown={(e) => { if (e.key === 'Escape' && !going && edit.text === edit.was) { e.preventDefault(); e.stopPropagation(); drop(); } }}>
      <Textarea ref={box} rows={1} autoComplete="off" value={edit.text} aria-label={t('novie.redo.changeLabel')} aria-describedby={says} data-novie-edit-box="" className="max-h-96 max-md:max-h-composer-mobile max-md:overflow-y-auto" readOnly={going}
        onChange={(e) => type(e.target.value)}
        onKeyDown={(e) => { if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) !== 'send') return; e.preventDefault(); send(); }} />
      <p id={says} className="nt-over">{t('novie.redo.changeHint')}{edit.files && ` ${t('novie.redo.files')}`}</p>
      <div className="nt-acts">
        <Button type="button" variant="ghost" size="sm" className={TOUCH} data-novie-edit-drop="" disabled={going} onClick={drop}>{t('common.cancel')}</Button>
        <Button type="submit" size="sm" className={TOUCH} data-novie-edit-send="" disabled={going || !edit.text.trim()}><ArrowUp aria-hidden /> {t(going ? 'novie.sending' : 'common.send')}</Button>
      </div>
    </form>
  );
}

const useShort = (short: NovieShorten) => useSyncExternalStore(short.subscribe, short.snapshot, short.snapshot);
const WHY = { busy: 'novie.short.busy', away: 'novie.why.away', nothing: 'novie.short.nothing', failed: 'novie.short.failed' } as const satisfies Record<ShortWhy, string>;

/** Where the talk's own things stand: the phone's sheet of talks, and the side list of a computer. One press asks, the second one does it. */
export function ShortenTalk({ short, begun, rail = false }: { short: NovieShorten; /** It has begun: a sheet can go. */ begun?: () => void; /** A row like the others of the side list. */ rail?: boolean }) {
  const t = useT(), { can, running, why, said } = useShort(short), id = useId();
  const [asks, setAsks] = useState(false);
  const first = useRef<HTMLButtonElement>(null), yes = useRef<HTMLButtonElement>(null), back = useRef(false);
  useEffect(() => { if (running || !can) setAsks(false); }, [running, can]);
  useEffect(() => { if (asks) yes.current?.focus({ preventScroll: true }); else if (back.current) { back.current = false; first.current?.focus({ preventScroll: true }); } }, [asks]);
  if (!can && !running && !why && !said) return null;
  return (
    <div className="nt-short" data-novie-short={running ? 'going' : asks ? 'asks' : ''}>
      {running ? <p role="status" className="nt-over">{t('novie.short.going')}</p>
        : !asks ? can && <button ref={first} type="button" className={rail ? 'nav-i' : 'nt-short-open'} data-novie-shorten="" onClick={() => { short.read(); setAsks(true); }}><FoldVertical aria-hidden className={rail ? 'i' : 'size-4'} strokeWidth={rail ? 1.6 : undefined} /><span>{t('novie.short.open')}</span></button>
          : (
            <div role="group" aria-labelledby={id} className="nt-short-asks" onKeyDown={(e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); back.current = true; setAsks(false); } }}>
              <p id={id}>{t('novie.short.asks')}</p>
              <div className="nt-acts">
                <Button type="button" variant="ghost" size="sm" className={TOUCH} data-novie-short-no="" onClick={() => { back.current = true; setAsks(false); }}>{t('common.cancel')}</Button>
                <Button ref={yes} type="button" size="sm" className={TOUCH} data-novie-short-yes="" onClick={() => { setAsks(false); begun?.(); void short.go(); }}>{t('novie.short.yes')}</Button>
              </div>
            </div>
          )}
      {!running && why && <p role="status" className="nt-over" data-novie-short-why={why}>{t(WHY[why])}</p>}
    </div>
  );
}

/** Above the box, while it goes on and until he goes on himself: how it stands. What he writes meanwhile waits in the box. */
export function ShortenLine({ short }: { short: NovieShorten }) {
  const t = useT(), { running, said, why } = useShort(short);
  const says = running ? t('novie.short.going') : said ? t(said === 'done' ? 'novie.short.done' : said === 'over' ? 'novie.short.over' : 'novie.short.nothing') : why ? t(WHY[why]) : '';
  return <p role="status" className="nt-short-line" data-novie-short-line={running ? 'going' : said ?? why ?? undefined}>{running && <i aria-hidden />}{says}</p>;
}
