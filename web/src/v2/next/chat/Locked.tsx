// The locked page of the new front: in the middle, with a passkey, a phone or the password. What a press does, and every reason why it came to nothing, is today's (data/novie-tab.ts,
// surfaces/NovieKeys.tsx, surfaces/NoviePassword.tsx); only the order and the look are this file's. Chat, Tasks, the Diary, her screen and what she made are covered with it (`WhileLocked`).
import { useContext, useState, type ReactNode } from 'react';
import { KeyRound, Smartphone, Square } from 'lucide-react';
import { Button } from '../../components/ui/button';
import { SessionContext } from '../../data/session';
import { useNovieTab, type NovieState, type NovieTab } from '../../data/novie-tab';
import '../../i18n/nextMenu';
import '../../i18n/novie';
import { useT } from '../../i18n';
import { AgentStopSection } from '../../shell/Rail';
import { Ask, WHY, usePhoneKey } from '../../surfaces/NovieChat';
import { AddThisDevice, useKeys } from '../../surfaces/NovieKeys';
import { UsePassword, canPasskey, mayType, usePassword } from '../../surfaces/NoviePassword';
import './locked.css';

export function Locked({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const t = useT();
  const [first] = useState(() => !tab.heard());
  const phone = usePhoneKey(), { mine: adding, mineWhy } = useKeys(tab.keys), told = !!adding || !!mineWhy, asks = adding?.how === 'making' || adding?.how === 'waiting';
  const why = state.unlockWhy, stuck = !asks && !state.unlocking && (why === 'cancelled' || why === 'no_passkey' || why === 'touch_refused');
  // A browser without passkeys: her password is the first way then, where her door has that.
  const can = usePassword(tab.password).can === true, only = can && !canPasskey();
  // Not https: neither of the two works here, and one sentence (in `UsePassword`) says where they do.
  const elsewhere = can && !mayType();
  return (
    <div className="nx-lock" data-nx-locked="">
      <div className="nx-lock-middle">
        <h2 className="nx-title">{t('nextMenu.opens.locked')}</h2>
        {/* While this device shows its number there is nothing to unlock with yet. */}
        {!asks && <p role="status" className="nx-subtitle">{state.unlocking ? t('novie.lock.now') : only || elsewhere ? '' : t('nextMenu.opens.locked.about')}</p>}
        {first && !told && !only && !elsewhere && <p className="nx-lock-heard" data-novie-first="">{t(tab.asks === 'opening' ? 'novie.lock.firstOpening' : 'novie.lock.first')}</p>}
        {!asks && !only && !elsewhere && (
          <Button type="button" className="nx-btn nx-btn-main" data-novie-unlock="" disabled={state.unlocking} onClick={() => void tab.unlock()}>
            <KeyRound aria-hidden /> {t(state.unlocking ? 'novie.lock.waiting' : 'novie.lock.button')}
          </Button>
        )}
        <p role="alert" className="nx-lock-why">{why && !elsewhere && !(only && why === 'no_passkey') ? t(WHY[why]) : ''}</p>
        {!asks && (
          <div className="nx-lock-ways">
            {phone && !only && !elsewhere && <Button type="button" className="nx-btn nx-btn-quiet" data-novie-phone="" disabled={state.unlocking} onClick={() => void tab.unlock(false, true)}><Smartphone aria-hidden /> {t('novie.key.button')}</Button>}
            <UsePassword password={tab.password} fresh={tab.fresh} first={only} />
          </div>
        )}
        {/* How adding this device went is the newest thing here: it comes before the older reason. */}
        {told && <AddThisDevice keys={tab.keys} offered={stuck} />}
        {(stuck || only) && !adding && !elsewhere && <p className="nx-lock-key" data-novie-key="">{t(why === 'no_passkey' || only ? 'novie.key.cannot' : phone ? 'novie.key.phone' : 'novie.key.elsewhere')}</p>}
        {!told && !elsewhere && <AddThisDevice keys={tab.keys} offered={stuck} />}
        {state.card && <Ask key={state.card.request} card={state.card} state={state} tab={tab} locked />}
        {state.live?.run && <Button type="button" className="nx-btn" disabled={state.live.stopping} onClick={() => void tab.stop()}><Square aria-hidden className="fill-current" /> {t(state.live.stopping ? 'novie.stopping' : 'novie.stop')}</Button>}
      </div>
      {/* What stops the old tasks needs no unlock. */}
      <div className="nx-lock-stop"><AgentStopSection collapsed={false} /></div>
    </div>
  );
}

/** Covers a page of hers while she is locked: nothing of it is drawn, not even hidden. That she can't be reached is no lock; the page says that itself. */
export function WhileLocked({ tab: given, children }: { tab?: NovieTab; children: ReactNode }) {
  const t = useT();
  const user = useContext(SessionContext)?.user, [state, tab] = useNovieTab(user?.id ?? '', given);
  if (state.at === 'locked') return <Locked state={state} tab={tab} />;
  if (state.at === 'checking') return <p role="status" className="nx-lock-wait" data-nx-checking="">{t('novie.checking')}</p>;
  return <>{children}</>;
}
