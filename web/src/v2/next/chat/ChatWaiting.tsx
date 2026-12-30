// What he has written while she is at something stands in the talk, where it will be said, and under it what he can still do with it (UI-MAP, "A message that waits").
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { showDirectionControls } from '../../../shared/visible-controls';
import { useT } from '../../i18n';
import '../../i18n/novie';
import '../../i18n/nextChat';
import './chat.css';

export function ChatWaiting({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const t = useT(), { waiting, more, tookBack } = state;
  if (!waiting.length && !more && !tookBack) return null;
  return (
    <section className="nxc-waiting" data-next-waiting="" aria-label={t('novie.waits.label')}>
      {more > 0 && <p className="nt-under">{t.plural('novie.waits.more', more)}</p>}
      {waiting.length > 0 && (
        <ol>
          {waiting.map((w, i) => {
            const text = (w.text || w.files.join(', ')).slice(0, 60);
            return (
              <li key={w.id} data-novie-waits={w.run ? 'there' : 'going'}>
                {w.text && <div dir="auto" data-sky-glass="" className="msg-u forced-outline whitespace-pre-wrap break-words">{w.text}</div>}
                {w.previews.length > 0 && <p className="nxc-went">{w.previews.map((src, n) => <img key={n} src={src} alt={t('novie.picture.his')} />)}</p>}
                {w.files.length > 0 && <p className="nxc-went">{w.files.map((name, n) => <bdi key={n}>{showDirectionControls(name)}</bdi>)}</p>}
                <div className="nxc-acts">
                  <span>{t(w.taking ? 'novie.waits.taking' : !w.run ? 'novie.sending' : i === 0 && !more ? 'novie.waits.next' : 'novie.waits.then')}{w.cut && ` ${t('novie.cut')}`}</span>
                  {w.run && !w.cut && !w.taking && (
                    <>
                      <button type="button" className="nx-chip nx-chip-quiet" data-novie-change="" aria-label={t('novie.waits.changeThis', { text })} onClick={() => { void tab.takeBack(w.id); document.querySelector<HTMLTextAreaElement>('[data-novie-box]')?.focus(); }}>{t('novie.waits.change')}</button>
                      <button type="button" className="nx-chip nx-chip-quiet" data-novie-take-back="" aria-label={t('novie.waits.takeBackThis', { text })} onClick={() => void tab.takeBack(w.id, false)}>{t('novie.waits.takeBack')}</button>
                    </>
                  )}
                </div>
              </li>
            );
          })}
        </ol>
      )}
      {waiting.length > 0 && <p className="nt-under" data-novie-after-stop="">{t('novie.waits.head')}</p>}
      {tookBack && <p role="status" className="nt-under" data-novie-took-back="">{t('novie.waits.taken')} <button type="button" className="nx-chip nx-chip-quiet" onClick={() => tab.putBack()}>{t('novie.waits.toBox')}</button></p>}
    </section>
  );
}
