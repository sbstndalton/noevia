// Her recovery code in "What opens Novie", below the password: made, shown once, and what is said when he leaves it without a word (data/novie-recovery.ts).
import { useEffect, useState, useSyncExternalStore } from 'react';
import { KeyRound } from 'lucide-react';
import { useArmed } from '../components/use-armed';
import { Button } from '../components/ui/button';
import type { NovieTab } from '../data/novie-tab';
import type { Recovery, RecoveryState } from '../data/novie-recovery';
import '../i18n/common';
import '../i18n/novie';
import '../i18n/password';
import { useT } from '../i18n';
import './novie-password.css';

const TOUCH = 'pointer-coarse:min-h-touch';
const useRecovery = (r: Recovery): RecoveryState => useSyncExternalStore(r.subscribe, r.snapshot, r.snapshot);

/** Away from the page for a moment, the code isn't drawn: a phone keeps a picture of every app it puts aside. */
function useInView(): boolean {
  const [on, setOn] = useState(() => document.visibilityState !== 'hidden');
  useEffect(() => {
    const look = () => setOn(document.visibilityState !== 'hidden');
    document.addEventListener('visibilitychange', look);
    return () => document.removeEventListener('visibilitychange', look);
  }, []);
  return on;
}

export function RecoveryCode({ tab }: { tab: NovieTab }) {
  const t = useT();
  const { recovery } = tab, { has, shown, left, lost, busy, why } = useRecovery(recovery), seen = useInView();
  const [asks, setAsks] = useState(false);
  useEffect(() => { if (shown || !has) setAsks(false); }, [shown, has]);
  useEffect(() => { window.addEventListener('pagehide', recovery.leave); return () => { window.removeEventListener('pagehide', recovery.leave); recovery.leave(); }; }, [recovery]);
  if (has === null) return null;
  if (shown) {
    return (
      <section className="np-part" data-novie-recovery="shown" aria-label={t('password.code.title')}>
        <h3>{t('password.code.title')}</h3>
        <p role="status">{t('password.code.once')}</p>
        {/* Groups of four, so that a line breaks between them and he can compare them one by one. */}
        <p className="np-code" data-novie-recovery-code="" translate="no">{seen ? recovery.code().split('-').map((group, i) => <span key={i}>{i > 0 && '-'}{group}</span>) : null}</p>
        <div className="np-acts"><Written recovery={recovery} label="password.code.written" /></div>
      </section>
    );
  }
  const make = () => { setAsks(false); void recovery.make(); };
  return (
    <section className="np-part" data-novie-recovery={String(has)}>
      <h3>{t('password.code.title')}</h3>
      <p role="status">{t(lost ? 'password.code.lost' : left ? 'password.code.left' : has ? 'password.code.is' : 'password.code.none')}</p>
      {asks && <p role="status" data-novie-recovery-asks="">{t('password.code.ask')}</p>}
      <div className="np-acts">
        {/* The first one ends nothing. Every other one does, and that is said before he presses. */}
        <Button type="button" variant="secondary" className={TOUCH} data-novie-recovery-make="" disabled={busy} onClick={() => { if (has && !asks && !left && !lost) setAsks(true); else make(); }}>
          <KeyRound aria-hidden /> {t(busy ? 'novie.lock.waiting' : has ? 'password.code.again' : 'password.code.make')}
        </Button>
        {asks && <Button type="button" variant="ghost" className={TOUCH} onClick={() => setAsks(false)}>{t('common.cancel')}</Button>}
        {left && !lost && !busy && <Written recovery={recovery} label="password.code.have" />}
      </div>
      <p role="alert" className="nt-why" data-novie-recovery-why={why ?? undefined}>{why ? t(why === 'cancelled' ? 'novie.why.cancelled' : why === 'no_passkey' ? 'novie.why.noPasskey' : why === 'touch_refused' ? 'novie.why.refused' : 'password.code.failed') : ''}</p>
    </section>
  );
}
/** It ends the only chance to see it, so a press that was meant for something else doesn't count. */
function Written({ recovery, label }: { recovery: Recovery; label: 'password.code.written' | 'password.code.have' }) {
  const t = useT();
  return <Button type="button" variant={label === 'password.code.written' ? 'brand' : 'ghost'} className={TOUCH} data-novie-recovery-written="" {...useArmed('once', label, recovery.written)}>{t(label)}</Button>;
}

/** Above the talk, once he has closed the window without a word: it would be too late to say so when he needs it. */
export function RecoveryLeft({ tab }: { tab: NovieTab }) {
  const t = useT();
  const { recovery } = tab, { has, left, shown } = useRecovery(recovery);
  if (has === null || shown || !left) return null;
  return (
    <div className="nt-new-key">
      <section className="nt-told np-new" data-novie-recovery-left="" role="status">
        <p>{t('password.code.left')}</p>
        <div className="np-acts">
          <Button type="button" size="sm" variant="secondary" className={TOUCH} onClick={() => tab.keys.show()}>{t('password.code.again')}</Button>
          <Written recovery={recovery} label="password.code.have" />
        </div>
      </section>
    </div>
  );
}
