import { useCallback, useContext, useEffect, useRef, useState } from 'react';
import { ExternalLink } from 'lucide-react';
import { cancelChatGptLogin, disconnectChatGpt, fetchChatGptModels, fetchChatGptStatus, pollChatGptLogin, startChatGptLogin } from '../../shared/api';
import type { ChatGptDeviceLogin, ChatGptStatus } from '../../shared/types';
import { plainError } from '../lib/errors';
import { httpsUrl } from '../lib/safe-url';
import { Button, buttonVariants } from '../components/ui/button';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { SessionContext } from '../data/session';
import { useFeature } from '../data/features';
import { chatgptFailure, pollDelayMs } from '../lib/connections-model';
import '../i18n/common';
import '../i18n/account';
import { t as tNow, useT } from '../i18n';
import { Row, Section } from './settings-ui';

// G12 Sign in with ChatGPT: use a ChatGPT plan as a cloud model service. Administrators only, and only while the server's chatgptOAuth
// switch is on (classic shows it in the same place: Models and routing, for an administrator). With the switch off, or for a member,
// nothing here is shown and no /api/providers/chatgpt request is sent. The sign-in is OpenAI's device-code flow, the same shared calls
// as classic: this page shows a short code and the address to type it at, then asks the server every few seconds whether it was
// approved. The code is held in this page's memory only. The sign-in tokens stay on the server; this page only ever sees a state and a
// masked account.

const note = 'text-xs text-fg-subtle';

export function ChatGptCard({ onChanged }: { onChanged?: () => void }) {
  const t = useT();
  const [status, setStatus] = useState<ChatGptStatus | null>(null);
  const [login, setLogin] = useState<ChatGptDeviceLogin | null>(null);
  const [models, setModels] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [confirmOff, setConfirmOff] = useState(false);
  const timer = useRef<number | null>(null);
  const loginRef = useRef<ChatGptDeviceLogin | null>(null);
  const stop = () => { if (timer.current !== null) { window.clearTimeout(timer.current); timer.current = null; } };
  const loadStatus = useCallback(async () => {
    try { setStatus(await fetchChatGptStatus()); setError(''); } catch (e) { setError(plainError(e, tNow('account.gpt.checkFailed'))); }
  }, []);
  useEffect(() => {
    void loadStatus();
    return () => { stop(); const l = loginRef.current; if (l) void cancelChatGptLogin(l.loginId).catch(() => undefined); };
  }, [loadStatus]);
  useEffect(() => {
    if (status?.state !== 'connected') { setModels([]); return; }
    fetchChatGptModels().then((r) => setModels(r.models)).catch(() => setModels([]));
  }, [status?.state]);

  const poll = (current: ChatGptDeviceLogin, delay: number) => {
    stop();
    timer.current = window.setTimeout(async () => {
      try {
        const r = await pollChatGptLogin(current.loginId);
        if (r.state === 'connected') { loginRef.current = null; setLogin(null); await loadStatus(); onChanged?.(); return; }
        if (r.state === 'expired') { loginRef.current = null; setLogin(null); setError(chatgptFailure('expired')); return; }
        poll(current, pollDelayMs(r.interval, current.interval));
      } catch (e) { loginRef.current = null; setLogin(null); setError(plainError(e, chatgptFailure('failed'))); }
    }, delay);
  };
  const start = async () => {
    if (busy) return;
    setBusy(true); setError('');
    try { const l = await startChatGptLogin(); if (!httpsUrl(l.verificationUrl)) { setError(tNow('account.link.refused')); return; } loginRef.current = l; setLogin(l); poll(l, pollDelayMs(l.interval, 5)); }
    catch (e) { setError(plainError(e, chatgptFailure('start'))); } finally { setBusy(false); }
  };
  const cancel = async () => {
    stop();
    const l = loginRef.current;
    loginRef.current = null; setLogin(null);
    if (l) await cancelChatGptLogin(l.loginId).catch(() => undefined);
  };
  const disconnect = async () => {
    if (busy) return;
    setBusy(true); setError('');
    try { await disconnectChatGpt(); await loadStatus(); onChanged?.(); } catch (e) { setError(plainError(e, chatgptFailure('disconnect'))); } finally { setBusy(false); }
  };
  const state = status?.state;
  const who = [status?.account?.email, status?.account?.plan].filter(Boolean).join(' · ');
  return (
    <>
      <Row label={state === 'connected' ? t('account.conn.badgeConnected') : state === 'reconnect' ? t('account.conn.badgeError') : status ? t('account.conn.badgeDisconnected') : error ? t('account.storage.notAvailable') : t('common.loading')}
        hint={state === 'connected' ? who || t('account.gpt.yourAccount') : t('account.gpt.goesToOpenAi')}>
        {!login && state !== 'connected' && status && <Button size="sm" variant="brand" disabled={busy} onClick={() => void start()}>{busy ? t('account.backups.starting') : state === 'reconnect' ? t('account.storage.signInAgain') : t('account.gpt.signIn')}</Button>}
        {!login && (state === 'connected' || state === 'reconnect') && <Button size="sm" variant="ghost" disabled={busy} onClick={() => setConfirmOff(true)}>{t('account.backups.disconnect')}</Button>}
      </Row>
      {login && (
        <div role="status" aria-live="polite" className="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3">
          <p className="text-sm text-fg">{t('account.gpt.step1')} <a className="text-brand underline-offset-4 hover:underline" href={login.verificationUrl} target="_blank" rel="noopener noreferrer">{t('account.gpt.openPage')} <ExternalLink className="inline size-3" aria-hidden /></a></p>
          <p className="text-sm text-fg">{t('account.gpt.step2')} <output aria-label={t('account.gpt.codeLabel')} className="font-mono text-lg tracking-widest">{login.userCode}</output></p>
          <p className={note}>{t('account.gpt.waiting')}</p>
          <Button variant="outline" className="self-start" onClick={() => void cancel()}>{t('common.cancel')}</Button>
        </div>
      )}
      {state === 'connected' && models.length > 0 && <p className={note}>{t('account.gpt.models', { models: `${models.slice(0, 8).join(', ')}${models.length > 8 ? '…' : ''}` })}</p>}
      {error && <p role="alert" className="text-xs text-danger">{error}</p>}
      <AlertDialog open={confirmOff} onOpenChange={setConfirmOff}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('account.gpt.disconnectTitle')}</AlertDialogTitle>
            <AlertDialogDescription>{t('account.gpt.disconnectBody')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('account.conn.keepConnected')}</AlertDialogCancel>
            <AlertDialogAction className={buttonVariants({ variant: 'destructive' })} onClick={() => void disconnect()}>{t('account.backups.disconnect')}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** Shown to an administrator while the server's chatgptOAuth switch is on; otherwise nothing is rendered and nothing is asked. */
export function ChatGptSection({ onChanged }: { onChanged?: () => void }) {
  const t = useT();
  const isAdmin = useContext(SessionContext)?.user.role === 'admin';
  const { on } = useFeature('chatgptOAuth');
  if (!isAdmin || !on) return null;
  return (
    <Section title={t('account.gpt.title')} hint={t('account.gpt.hint')}>
      <ChatGptCard onChanged={onChanged} />
    </Section>
  );
}
