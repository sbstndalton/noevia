import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, buttonVariants } from '../components/ui/button';
import { Input } from '../components/ui/input';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { useSession } from '../data/session';
import { WebAddressError, fetchWebAddress, normalizeOrigin, removeEarlierAddress, saveWebAddress, type WebAddress } from '../data/web-address-api';
import { plainError } from '../lib/errors';
import { Section } from './SettingsPanes';
import '../i18n/common';
import '../i18n/account';
import { t as tNow, useT } from '../i18n';

// G15 Web address: administrator-only, like Members. Before saving, the server opens the new address itself and checks that
// it reaches this same Noevia, so a typo or a missing tunnel route cannot lock anyone out; earlier addresses keep working
// for sign-in until they are removed here.

/** Whether the typed text can be an address at all (classic leaves the rest to the server). */
function looksLikeAddress(origin: string): boolean {
  try { const u = new URL(origin); return (u.protocol === 'https:' || u.protocol === 'http:') && u.hostname.length > 0; } catch { return false; }
}

export function WebAddressPane() {
  const { user } = useSession();
  if (user.role !== 'admin') return null;
  return <WebAddressForm />;
}

type Confirm = { kind: 'anyway'; origin: string } | { kind: 'remove'; origin: string } | null;

function WebAddressForm() {
  const t = useT();
  const [current, setCurrent] = useState<WebAddress | null>(null);
  const [value, setValue] = useState('');
  const [loadError, setLoadError] = useState('');
  const [error, setError] = useState('');
  const [unreachable, setUnreachable] = useState(false);
  const [saved, setSaved] = useState('');
  const [busy, setBusy] = useState(false);
  const busyNow = useRef(false);
  const [confirm, setConfirm] = useState<Confirm>(null);
  const asked = useRef(0);

  const load = useCallback(async () => {
    const mine = ++asked.current;
    setLoadError('');
    try {
      const a = await fetchWebAddress();
      if (mine === asked.current) { setCurrent(a); setValue((v) => v || a.origin); }
    } catch (e) {
      if (mine === asked.current) setLoadError(plainError(e, tNow('account.web.loadFailed')));
    }
  }, []);
  useEffect(() => { void load(); return () => { asked.current += 1; }; }, [load]);

  const save = async (force: boolean) => {
    if (busyNow.current) return;
    const next = normalizeOrigin(value);
    if (!looksLikeAddress(next)) { setError(t('account.web.notAddress')); setUnreachable(false); setSaved(''); return; }
    busyNow.current = true; setBusy(true); setError(''); setSaved(''); setUnreachable(false);
    try {
      const a = await saveWebAddress(next, force);
      setCurrent(a); setValue(a.origin); setSaved(a.origin);
    } catch (e) {
      setError(plainError(e, t('account.web.saveFailed')));
      setUnreachable(e instanceof WebAddressError && e.unreachable);
    } finally { busyNow.current = false; setBusy(false); }
  };

  const remove = async (origin: string) => {
    if (busyNow.current) return;
    busyNow.current = true; setBusy(true); setError(''); setSaved('');
    try { setCurrent(await removeEarlierAddress(origin)); }
    catch (e) { setError(plainError(e, t('account.web.removeFailed'))); }
    finally { busyNow.current = false; setBusy(false); }
  };

  const moved = saved && saved !== window.location.origin;
  const typed = normalizeOrigin(value);
  const unchanged = !!current && current.origin === typed;

  return (
    <>
      <p className="text-sm text-fg-muted">{t('account.web.intro')}</p>

      {loadError && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="text-xs text-danger">{loadError}</p>
          <Button size="sm" variant="secondary" onClick={() => void load()}>{t('common.tryAgain')}</Button>
        </div>
      )}
      {!current && !loadError && <p role="status" className="text-xs text-fg-subtle">{t('account.web.loading')}</p>}

      {current && (
        <>
          <Section title={t('account.web.current')}>
            <p className="min-w-0 break-all rounded-lg border border-border bg-surface p-3 text-sm text-fg">{current.origin || t('account.backups.notSet')}</p>
          </Section>

          {current.previous.length > 0 && (
            <Section title={t('account.web.earlier')} hint={t('account.web.earlierHint')}>
              <ul aria-label={t('account.web.earlier')} className="flex flex-col gap-2">
                {current.previous.map((origin) => (
                  <li key={origin} className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-border bg-surface p-3">
                    <span className="min-w-0 flex-1 basis-40 break-all text-sm text-fg">{origin}</span>
                    <Button size="sm" variant="outline" className="border-danger text-danger hover:bg-hover" disabled={busy} aria-label={t('account.admin.removeFor', { name: origin })} onClick={() => setConfirm({ kind: 'remove', origin })}>{t('common.remove')}</Button>
                  </li>
                ))}
              </ul>
            </Section>
          )}

          <Section title={t('account.web.change')} hint={t('account.web.changeHint')}>
            <form className="flex flex-col gap-2" onSubmit={(e) => { e.preventDefault(); void save(false); }}>
              <label htmlFor="v2-web-address" className="text-xs text-fg-muted">{t('account.web.newAddress')}</label>
              <div className="flex flex-wrap gap-2">
                <Input id="v2-web-address" type="text" inputMode="url" autoComplete="off" spellCheck={false} className="min-w-0 flex-1 basis-56" placeholder="https://noevia.example.com" value={value} disabled={busy} onChange={(e) => { setValue(e.target.value); setSaved(''); setError(''); setUnreachable(false); }} />
                <Button type="submit" disabled={busy || !value.trim() || unchanged}>{busy ? t('account.backups.checkingBtn') : t('account.web.checkSave')}</Button>
              </div>
            </form>
            {error && <p role="alert" className="text-xs text-danger">{error}</p>}
            {unreachable && (
              <div className="flex flex-col gap-2">
                <p className="text-xs text-fg-muted">{t('account.web.unreachable')}</p>
                <Button variant="secondary" className="self-start" disabled={busy} onClick={() => setConfirm({ kind: 'anyway', origin: typed })}>{t('account.web.saveAnyway')}</Button>
              </div>
            )}
            {saved && (
              <p role="status" className="text-xs text-fg-muted">
                {t('account.web.savedOpen')} <strong className="break-all font-medium text-fg">{saved}</strong>.
                {moved && <> <a className="text-brand underline-offset-4 hover:underline" href={saved}>{t('account.web.openThere')}</a> {t('account.web.signInAgain')}</>}
              </p>
            )}
          </Section>
        </>
      )}

      <AlertDialog open={confirm !== null} onOpenChange={(o) => { if (!o) setConfirm(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{confirm?.kind === 'remove' ? t('account.web.removeTitle') : t('account.web.anywayTitle')}</AlertDialogTitle>
            <AlertDialogDescription>
              {confirm?.kind === 'remove'
                ? t('account.web.removeBody', { origin: confirm.origin })
                : t('account.web.anywayBody', { origin: confirm?.origin ?? '' })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              className={buttonVariants({ variant: 'destructive' })}
              onClick={() => { const c = confirm; if (!c) return; if (c.kind === 'remove') void remove(c.origin); else void save(true); }}
            >
              {confirm?.kind === 'remove' ? t('account.web.removeAddress') : t('account.web.saveAnywayAction')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
