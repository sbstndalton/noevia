// "What opens her", in her menu: her passkeys and a new device that asks, the password, and what is open now, with "Close all others". The lists, the answers and every reason why something
// came to nothing are today's (data/novie-keys.ts, data/novie-password.ts and their surfaces); this page only gives them their order and the new look.
import { useContext, useEffect, useId } from 'react';
import { KeyRound } from 'lucide-react';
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
import { HerPassword, Notices } from '../../../surfaces/NoviePassword';
import { WhileLocked } from '../../chat/Locked';
import './opens.css';

/** Today's notices lead to this list with `keys.show()`. Whoever draws them says here how to get to this page. */
export function useOpensHerWanted(tab: NovieTab, go: () => void): void {
  const { listed } = useKeys(tab.keys);
  useEffect(() => { if (listed) { tab.keys.show(false); go(); } }, [listed, tab, go]);
}

export function OpensHer({ tab: given }: { tab?: NovieTab }) {
  const user = useContext(SessionContext)?.user, [state, tab] = useNovieTab(user?.id ?? '', given);
  return <WhileLocked tab={given}><Page tab={tab} open={state.at === 'open'} /></WhileLocked>;
}

const here = () => { /* he is here already */ };
function Page({ tab, open }: { tab: NovieTab; open: boolean }) {
  const t = useT();
  const { keys } = useKeys(tab.keys), title = useId();
  useOpensHerWanted(tab, here);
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
          <section aria-labelledby={title} data-novie-keys="">
            <h2 id={title} className="nx-heading">{t('nextMenu.opens.passkeys')}</h2>
            <p className="nx-opens-says">{t.plural('novie.keys.count', keys.list.length)} {t('novie.keys.most', { most: keys.most })}</p>
            <ul className="nx-group">
              {keys.list.map((k, i) => (
                <li key={k.ask ?? i} className="nx-row">
                  {k.noted ? <KeyRound aria-hidden className="nx-opens-key" /> : <span className="nx-mark" data-state="needs" aria-hidden />}
                  <span className="nx-row-title">{k.ask ? <Name name={k.name} /> : t('novie.keys.byHand')}</span>
                  <span className="nx-row-meta">{k.at ? t('novie.keys.since', { day: formatDay(new Date(k.at)) }) : t('novie.keys.noDay')}</span>
                </li>
              ))}
            </ul>
            <p className="nx-opens-says" data-nx-opens-add="">{t('nextMenu.opens.add', { add: t('novie.add.button') })} {t('novie.keys.remove')}</p>
          </section>
          <HerPassword tab={tab} />
        </>
      )}
    </div></div>
  );
}
