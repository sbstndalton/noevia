// "What opens her", in her menu: concept's three rows in one glass card, with all safety notices always above them.
// Each row opens its own view reusing today's components (data/novie-keys.ts, data/novie-password.ts, NovieKeys.tsx, NoviePassword.tsx).
import { useCallback, useContext, useEffect, useId, useRef, useState } from 'react';
import { ArrowLeft, KeyRound } from 'lucide-react';
import { Button } from '../../../components/ui/button';
import { SessionContext } from '../../../data/session';
import { useNovieTab, type NovieTab } from '../../../data/novie-tab';
import '../../../i18n/common';
import '../../../i18n/next';
import '../../../i18n/nextMenu';
import '../../../i18n/novie';
import { useT } from '../../../i18n';
import { formatDay } from '../../../i18n/format';
import { Name, useKeys } from '../../../surfaces/NovieKeys';
import { Notices, Open, Setting, usePassword } from '../../../surfaces/NoviePassword';
import { WhileLocked } from '../../chat/Locked';
import './opens.css';

type View = 'home' | 'devices' | 'password' | 'open';

function wantedView(tab: NovieTab, fallback: 'home' | 'open'): View {
  const s = tab.password.snapshot();
  if (s.set !== null && (s.said || s.why || s.form)) return 'password';
  if (fallback === 'open') return s.set !== null ? 'open' : 'devices';
  return 'home';
}

/** Today's notices lead to this list with `keys.show()`. Whoever draws them says here how to get to this page. */
export function useOpensHerWanted(tab: NovieTab, go: () => void): void {
  const { listed } = useKeys(tab.keys);
  useEffect(() => { if (listed) { tab.keys.show(false); go(); } }, [listed, tab, go]);
}

export function OpensHer({ tab: given }: { tab?: NovieTab }) {
  const user = useContext(SessionContext)?.user, [state, tab] = useNovieTab(user?.id ?? '', given);
  return <WhileLocked tab={given}><Page tab={tab} open={state.at === 'open'} /></WhileLocked>;
}

function Page({ tab, open }: { tab: NovieTab; open: boolean }) {
  const t = useT();
  const { keys } = useKeys(tab.keys), title = useId();
  const pwState = usePassword(tab.password), pwKnown = pwState.set !== null;
  const [view, setView] = useState<View>(() => wantedView(tab, 'home'));
  const backRef = useRef<HTMLButtonElement>(null);
  const rowRefs = useRef<Partial<Record<Exclude<View, 'home'>, HTMLButtonElement | null>>>({});
  const lastRow = useRef<Exclude<View, 'home'> | null>(null);
  const focusBack = useRef(false);
  const focusRow = useRef<Exclude<View, 'home'> | null>(null);
  const openRow = useCallback((which: Exclude<View, 'home'>) => {
    lastRow.current = which;
    focusBack.current = true;
    setView(which);
  }, []);
  const goHome = useCallback(() => {
    tab.password.change(false);
    focusRow.current = lastRow.current;
    setView('home');
  }, [tab.password]);
  const goWanted = useCallback(() => setView(wantedView(tab, 'open')), [tab]);
  useOpensHerWanted(tab, goWanted);

  // Keep HerPassword's lifecycle active across home and all three sub-views (NEXT-EXACT-SAFETY.md).
  useEffect(() => {
    tab.password.here();
    window.addEventListener('pagehide', tab.password.away);
    return () => { window.removeEventListener('pagehide', tab.password.away); tab.password.left(); };
  }, [tab.password]);
  useEffect(() => {
    if (!open || !pwKnown) return undefined;
    void tab.password.list();
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') void tab.password.list(); }, 20_000);
    return () => window.clearInterval(timer);
  }, [tab.password, open, pwKnown]);

  const activeView: View = !pwKnown && (view === 'password' || view === 'open') ? 'home' : view;
  useEffect(() => {
    if (activeView !== 'home' && focusBack.current) {
      focusBack.current = false;
      backRef.current?.focus();
      backRef.current?.scrollIntoView?.({ block: 'start' });
    } else if (activeView === 'home' && focusRow.current) {
      const k = focusRow.current;
      focusRow.current = null;
      rowRefs.current[k]?.focus();
    }
  }, [activeView]);
  return (
    <div className="nx-opens-scroll run-scroll" data-sky-scroll="">
      <div data-sky-stage="" aria-hidden="true" />
      <div className="nx-page nx-opens" data-nx-opens="">
        <h1 className="nx-title">{t('next.menu.opens')}</h1>
        <p className="nx-subtitle">{t('nextMenu.opens.about')}</p>
        {!open || !keys ? (
          <div className="nx-unknown" role="status" data-nx-opens-unknown="">
            <p>{t('nextMenu.opens.unknown')}</p>
            <Button type="button" className="nx-btn" onClick={() => void tab.open()}>{t('common.tryAgain')}</Button>
          </div>
        ) : (
          <>
            <Notices tab={tab} />
            {activeView === 'home' ? (
              <div className="nx-group" data-nx-opens-rows="">
                <button type="button" ref={(el) => { rowRefs.current.devices = el; }} className="nx-row" data-nx-opens-row="devices" onClick={() => openRow('devices')}>
                  <span className="nx-mark" aria-hidden />
                  <span className="nx-row-title">{t('nextMenu.opens.rowDevices')}</span>
                </button>
                {pwKnown && (
                  <>
                    <button type="button" ref={(el) => { rowRefs.current.password = el; }} className="nx-row" data-nx-opens-row="password" onClick={() => openRow('password')}>
                      <span className="nx-mark" aria-hidden />
                      <span className="nx-row-title">{t('nextMenu.opens.rowPassword')}</span>
                    </button>
                    <button type="button" ref={(el) => { rowRefs.current.open = el; }} className="nx-row" data-nx-opens-row="open" onClick={() => openRow('open')}>
                      <span className="nx-mark" aria-hidden />
                      <span className="nx-row-title">{t('nextMenu.opens.rowOpen')}</span>
                    </button>
                  </>
                )}
              </div>
            ) : (
              <>
                <div className="nx-actions">
                  <button type="button" ref={backRef} className="nx-chip" data-nx-opens-back="" onClick={goHome}>
                    <ArrowLeft className="size-4" strokeWidth={1.75} aria-hidden />
                    <span>{t('nextMenu.opens.back')}</span>
                  </button>
                </div>
                {activeView === 'devices' && (
                  <section aria-labelledby={title} data-novie-keys="">
                    <h2 id={title} className="nx-heading">{t('nextMenu.opens.passkeys')}</h2>
                    <p className="nx-opens-says">{t.plural('novie.keys.count', keys.list.length)} {t('novie.keys.most', { most: keys.most })}</p>
                    <ul className="nx-group">
                      {keys.list.map((k, i) => {
                        const day = k.at ? formatDay(new Date(k.at)) : '';
                        return (
                          <li key={k.ask ?? i} className="nx-row">
                            {k.noted ? <KeyRound aria-hidden className="nx-opens-key" /> : <span className="nx-mark" data-state="needs" aria-hidden />}
                            <span className="nx-row-title">{k.ask ? <Name name={k.name} /> : t('novie.keys.byHand')}</span>
                            <span className="nx-row-meta">{day ? t('novie.keys.since', { day }) : t('novie.keys.noDay')}</span>
                          </li>
                        );
                      })}
                    </ul>
                    <p className="nx-opens-says" data-nx-opens-add="">{t('nextMenu.opens.add', { add: t('novie.add.button') })} {t('novie.keys.remove')}</p>
                  </section>
                )}
                {activeView === 'password' && <Setting tab={tab} state={pwState} />}
                {activeView === 'open' && <Open password={tab.password} state={pwState} />}
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}
