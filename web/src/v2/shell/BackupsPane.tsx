import { useCallback, useEffect, useRef, useState } from 'react';
import { httpsUrl } from '../lib/safe-url';
import { Check, Copy, Eye, EyeOff } from 'lucide-react';
import { Button, buttonVariants } from '../components/ui/button';
import { Textarea } from '../components/ui/textarea';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import '../i18n/common';
import '../i18n/account';
import { t as tNow, useT } from '../i18n';
import { formatDateTime, formatSize } from '../i18n/format';
import { useSession } from '../data/session';
import {
  RECOVERY_KEY_URL, connectDrive, copyToDrive, disconnectDrive, fetchBackupStatus, fetchRecoveryKey, runBackup, startNewStore,
  verifyBackup, type BackupStatus, type GoogleState,
} from '../data/backup-api';
import { plainError } from '../lib/errors';
import { SaveSays, useSaveFile } from '../components/SaveFile';
import { Section } from './SettingsPanes';
import { useVisibleInterval } from '../lib/poll';


// G16 Backups: administrator-only Settings page. Guarded twice like Members: the Settings dialog does not list it for
// anyone else, and the pane renders nothing (and sends no /api/admin/* request) unless the account is an administrator.
// Everything here is classic's Settings > Backups on the same routes. Classic has no "restore" button (a restore is done
// from the server, with the recovery key); what it has, and what is here, is "test restore", which checks that a sample
// can be restored and changes nothing that is live.

const when = (ms?: number | null) => (ms ? formatDateTime(ms) : tNow('common.never'));
const size = (n: number) => formatSize(n);
/** A server message is shown only when it reads like a sentence for a person. */
const sentence = (text: string | undefined, fallback: string) => (text ? plainError(new Error(text), fallback) : fallback);

/** Why backups cannot run, in plain words; null when they can. */
function reasonText(s: BackupStatus): string | null {
  if (!s.reason && !s.reasonCode) return null;
  if (s.reasonCode === 'off') return tNow('account.backups.reasonOff');
  if (s.reasonCode === 'notConfigured') return tNow('account.backups.reasonNotConfigured');
  if (s.reasonCode === 'keyUnusable') return tNow('account.backups.reasonKey');
  return sentence(s.reason ?? undefined, tNow('account.backups.reasonNotReady'));
}

const during = (what: string): string => (what === 'backup' ? tNow('account.backups.duringBackup') : what === 'restore test' ? tNow('account.backups.duringRestore') : what === 'copy to Google Drive' ? tNow('account.backups.duringCopy') : tNow('account.backups.duringOther'));

/** The destination's own wording (a folder, a bucket); the server's text, or "not set up". */
function destinationText(s: BackupStatus): string {
  if (s.destinationFolder) return s.destinationFolder.mirror ? tNow('account.backups.destMirror', { path: s.destinationFolder.path, mirror: s.destinationFolder.mirror }) : s.destinationFolder.path;
  return s.destination || tNow('account.backups.notSetUp');
}

/** How the last copy to Google Drive went, in plain words, and whether it needs attention. */
function driveCopyText(g: GoogleState): { text: string; bad: boolean } {
  const c = g.copy;
  if (!c || c.state === 'unknown') return { text: tNow('account.backups.nothingCopied'), bad: false };
  if (c.state === 'ok') return { text: tNow('account.backups.lastCopied', { when: when(c.at) }), bad: false };
  if (c.state === 'waiting') return { text: tNow('account.backups.waitingCopy'), bad: false };
  return { text: `${sentence(c.message, tNow('account.backups.copyFailed'))}${c.at ? ` (${when(c.at)})` : ''}`, bad: true };
}

/** One fact: a label and its value. Wraps instead of overflowing at phone width. */
function Fact({ label, children, bad }: { label: string; children: React.ReactNode; bad?: boolean }) {
  return (
    <div className="flex flex-wrap gap-x-3 gap-y-0.5 rounded-lg bg-surface p-3">
      <dt className="w-40 shrink-0 text-xs text-fg-subtle">{label}</dt>
      <dd className={`min-w-0 flex-1 basis-48 break-words text-sm ${bad ? 'text-danger' : 'text-fg'}`}>{children}</dd>
    </div>
  );
}

export function BackupsPane() {
  const { user } = useSession();
  if (user.role !== 'admin') return null;
  return <Backups />;
}

export type Working = '' | 'run' | 'verify' | 'newStore' | 'copy' | 'disconnect' | 'connect' | 'cancel';
type Confirm = 'newStore' | 'disconnect' | null;

function Backups() {
  const t = useT();
  const files = (n: number) => t.plural('account.backups.files', n);
  const [status, setStatus] = useState<BackupStatus | null>(null);
  const [loadError, setLoadError] = useState('');
  const [working, setWorking] = useState<Working>('');
  const workingNow = useRef<Working>('');
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const [confirm, setConfirm] = useState<Confirm>(null);
  const asked = useRef(0);

  const load = useCallback(async () => {
    const mine = ++asked.current;
    try {
      const next = await fetchBackupStatus();
      if (mine === asked.current) { setStatus(next); setLoadError(''); }
    } catch (e) {
      if (mine === asked.current) setLoadError(plainError(e, t('account.backups.loadFailed')));
    }
  }, []);
  useEffect(() => { void load(); return () => { asked.current += 1; }; }, [load]);

  // While the server is busy with a backup, or Google is waiting for an approval, look again every few seconds.
  const serverBusy = !!status?.busy;
  const drivePending = status?.google?.state === 'pending';
  useVisibleInterval(serverBusy || drivePending, load, drivePending ? 3000 : 5000);

  /** One action at a time. The status is read again afterwards so the page shows what the server holds. */
  const act = async (kind: Exclude<Working, ''>, action: () => Promise<unknown>, done: string, failed: string) => {
    if (workingNow.current) return;
    workingNow.current = kind;
    setWorking(kind);
    setMessage(null);
    asked.current += 1; // an older status read must not overwrite the result of this action
    try {
      await action();
      setMessage({ ok: true, text: done });
    } catch (e) {
      setMessage({ ok: false, text: plainError(e, failed) });
    } finally {
      workingNow.current = '';
      setWorking('');
      void load();
    }
  };

  const locked = !!working || serverBusy;
  const g = status?.google ?? null;
  const reason = status ? reasonText(status) : null;
  const lastBackup = status?.lastBackup;
  const skipped = lastBackup?.skipped ?? 0;
  const emptyDestination = !!status?.lastError?.message?.startsWith('The backup destination is empty');
  const failures = status?.backupRetry?.failures ?? 0;
  const unreadable = status?.unreadableSnapshots ?? 0;

  return (
    <>
      <p className="text-sm text-fg-muted">{t('account.backups.intro')}</p>

      {loadError && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="text-xs text-danger">{loadError}</p>
          <Button size="sm" variant="secondary" onClick={() => void load()}>{t('common.tryAgain')}</Button>
        </div>
      )}
      {!status && !loadError && <p role="status" className="text-xs text-fg-subtle">{t('account.backups.loadingStatus')}</p>}

      {status && (
        <>
          {reason && <p role="status" className="rounded-lg px-3 py-2 text-sm text-warning bg-warning/10">{reason}</p>}
          {lastBackup?.incomplete && <p role="status" className="text-xs text-warning">{skipped > 0 ? t.plural('account.backups.incomplete', skipped) : t('account.backups.incompleteSome')}</p>}
          {unreadable > 0 && <p role="status" className="text-xs text-warning">{t.plural('account.backups.unreadable', unreadable)}</p>}
          {status.waitingForQuietWindow && <p role="status" className="text-xs text-fg-muted">{t('account.backups.quiet')}</p>}
          {failures > 0 && <p role="status" className="text-xs text-warning">{t.plural('account.backups.failures', failures)}</p>}

          <Section title={t('account.backups.statusTitle')}>
            <dl className="flex flex-col gap-2">
              <Fact label={t('account.backups.whereGo')}>{destinationText(status)}</Fact>
              <Fact label={t('account.backups.howOften')}>{status.scheduleHour === undefined ? (status.schedule || t('account.backups.notSet')) : t('account.backups.daily', { time: `${String(status.scheduleHour).padStart(2, '0')}:00` })}</Fact>
              <Fact label={t('account.backups.howLong')}>{status.retentionPolicy ? t('account.backups.retention', { daily: status.retentionPolicy.daily, weekly: status.retentionPolicy.weekly, monthly: status.retentionPolicy.monthly }) : (status.retention || t('account.backups.notSet'))}</Fact>
              <Fact label={t('account.backups.stored')}>{status.snapshots === null ? t('account.backups.notKnown') : String(status.snapshots)}</Fact>
              <Fact label={t('account.backups.lastBackup')}>{lastBackup ? t('account.backups.lastBackupValue', { when: when(lastBackup.at), files: files(lastBackup.files), size: size(lastBackup.uploadedBytes) }) : t('common.never')}</Fact>
              <Fact label={t('account.backups.lastRestore')}>{status.lastVerify ? t('account.backups.passed', { when: when(status.lastVerify.verifiedAt), files: files(status.lastVerify.files) }) : t('account.backups.neverChecked')}</Fact>
              {status.lastError && <Fact label={t('account.backups.lastProblem')} bad>{t('account.backups.problemLine', { when: when(status.lastError.at), task: during(status.lastError.during), message: sentence(status.lastError.message, t('account.backups.unfinished')) })}</Fact>}
            </dl>
            {(serverBusy || working === 'run' || working === 'verify') && (
              <p role="status" className="text-xs text-fg-muted">{status.busy === 'verify' || working === 'verify' ? t('account.backups.checkingRestore') : t('account.backups.backingUp')}</p>
            )}
            <div className="flex flex-wrap gap-2">
              <Button disabled={!status.ready || locked} onClick={() => void act('run', runBackup, t('account.backups.backupDone'), t('account.backups.backupFailed'))}>{working === 'run' ? t('account.backups.backingUpBtn') : t('account.backups.backUpNow')}</Button>
              <Button variant="secondary" disabled={!status.ready || locked} onClick={() => void act('verify', verifyBackup, t('account.backups.restoreDone'), t('account.backups.restoreFailed'))}>{working === 'verify' ? t('account.backups.checkingBtn') : t('account.backups.checkRestore')}</Button>
              <Button variant="ghost" disabled={!!working} onClick={() => void load()}>{t('account.backups.refresh')}</Button>
            </div>
            <p className="text-xs text-fg-subtle">{t('account.backups.restoreExplain')}</p>
          </Section>

          {emptyDestination && (
            <Section title={t('account.backups.emptyTitle')} hint={t('account.backups.emptyHint')}>
              <Button variant="secondary" className="self-start" disabled={locked} onClick={() => setConfirm('newStore')}>{t('account.backups.startNewHere')}</Button>
            </Section>
          )}

          {status.ready && <RecoveryKey />}

          {g && (
            <DriveSection google={g} working={working} locked={locked} reload={load}
              onConnect={() => void act('connect', connectDrive, t('account.backups.driveStarted'), t('account.backups.driveUnreachable'))}
              onCancel={() => void act('cancel', disconnectDrive, t('account.backups.driveCancelled'), t('account.backups.cancelFailed'))}
              onCopy={() => void act('copy', copyToDrive, t('account.backups.copyDone'), t('account.backups.copyNotDone'))}
              onDisconnect={() => setConfirm('disconnect')} />
          )}
        </>
      )}

      {message && <p role={message.ok ? 'status' : 'alert'} className={message.ok ? 'text-xs text-fg-muted' : 'text-xs text-danger'}>{message.text}</p>}

      <AlertDialog open={confirm !== null} onOpenChange={(o) => { if (!o) setConfirm(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{confirm === 'newStore' ? t('account.backups.newStoreTitle') : t('account.backups.disconnectTitle')}</AlertDialogTitle>
            <AlertDialogDescription>
              {confirm === 'newStore'
                ? t('account.backups.newStoreBody')
                : t('account.backups.disconnectBody')}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction
              className={buttonVariants({ variant: 'destructive' })}
              onClick={() => {
                const c = confirm;
                if (c === 'newStore') void act('newStore', startNewStore, t('account.backups.newStoreDone'), t('account.backups.newStoreFailed'));
                else if (c === 'disconnect') void act('disconnect', disconnectDrive, t('account.backups.disconnectDone'), t('account.backups.disconnectFailed'));
              }}
            >
              {confirm === 'newStore' ? t('account.backups.startNew') : t('account.backups.disconnect')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

/** The recovery key: fetched only when asked for, held in this component's memory only (never logged, never stored in the
 *  browser) and cleared when hidden, when this page closes, or after two minutes. */
export function RecoveryKey() {
  const t = useT();
  const [secret, setSecret] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [copy, setCopy] = useState<'idle' | 'done' | 'failed'>('idle');
  // As a file it goes straight to the browser to save. Its copy ends with this page, or after a minute.
  const file = useSaveFile({ ends: true });
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  useEffect(() => {
    if (secret === null) return;
    const timer = window.setTimeout(() => { setSecret(null); setCopy('idle'); }, 120_000);
    return () => window.clearTimeout(timer);
  }, [secret]);

  const show = async () => {
    setBusy(true); setError(''); setCopy('idle');
    try {
      const key = await fetchRecoveryKey();
      if (live.current) setSecret(key || null);
      if (live.current && !key) setError(t('account.backups.noKey'));
    } catch (e) { if (live.current) setError(plainError(e, t('account.backups.keyFailed'))); }
    finally { if (live.current) setBusy(false); }
  };
  const hide = () => { setSecret(null); setCopy('idle'); };
  const copyKey = async () => {
    if (secret === null) return;
    try { await navigator.clipboard.writeText(secret); setCopy('done'); } catch { setCopy('failed'); }
  };

  return (
    <Section title={t('account.backups.keyTitle')} hint={t('account.backups.keyHint')}>
      <p className="text-xs text-warning">{t('account.backups.keyWarn')}</p>
      {secret === null ? (
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="secondary" disabled={busy} onClick={() => void show()}><Eye />{busy ? t('common.loading') : t('account.backups.showKey')}</Button>
          <Button variant="ghost" data-save-key="" aria-disabled={file.how.at === 'fetching' || undefined} onClick={() => void file.save(RECOVERY_KEY_URL, 'noevia-backup-recovery-key.txt')}>{t('account.backups.downloadKey')}</Button>
          <SaveSays saving={file} className="basis-full" />
        </div>
      ) : (
        <section aria-label={t('account.backups.keyTitle')} className="flex flex-col gap-2 rounded-lg p-3 bg-brand/10">
          <p className="text-xs text-fg-muted">{t('account.backups.keyOnce')}</p>
          <Textarea readOnly rows={3} value={secret} aria-label={t('account.backups.theKey')} onFocus={(e) => e.currentTarget.select()} className="field-sizing-fixed min-w-0 resize-none break-all rounded-md bg-surface p-2 font-mono text-xs" />
          <div className="flex flex-wrap gap-2">
            <Button variant="secondary" onClick={() => void copyKey()}>{copy === 'done' ? <Check className="text-success" /> : <Copy />} {copy === 'done' ? t('common.copied') : t('account.backups.copyKey')}</Button>
            <Button variant="ghost" onClick={hide}><EyeOff />{t('account.backups.hideKey')}</Button>
          </div>
          {copy === 'failed' && <p role="alert" className="text-xs text-danger">{t('account.backups.copyKeyFailed')}</p>}
        </section>
      )}
      {error && <p role="alert" className="text-xs text-danger">{error}</p>}
    </Section>
  );
}

/** Google Drive copy, the same device sign-in as classic: the server shows a code, the person approves it on Google's page. */
export function DriveSection({ google: g, working, locked, reload, onConnect, onCancel, onCopy, onDisconnect }: {
  google: GoogleState; working: Working; locked: boolean; reload: () => Promise<void>;
  onConnect: () => void; onCancel: () => void; onCopy: () => void; onDisconnect: () => void;
}) {
  const t = useT();
  const [codeCopied, setCodeCopied] = useState(false);
  const copy = g.state === 'connected' ? driveCopyText(g) : null;
  if (g.state === 'not-configured') {
    return <Section title={t('account.backups.driveTitle')}><p className="text-xs text-fg-subtle">{t('account.backups.driveNotSetUp')}</p></Section>;
  }
  return (
    <Section title={t('account.backups.driveTitle')} hint={t('account.backups.driveHint')}>
      {g.state === 'connected' && (
        <>
          <dl className="flex flex-col gap-2">
            {g.email && <Fact label={t('account.backups.googleAccount')}>{g.email}</Fact>}
            {copy && <Fact label={t('account.backups.driveCopy')} bad={copy.bad}>{copy.text}</Fact>}
          </dl>
          <div className="flex flex-wrap gap-2">
            <Button variant="secondary" disabled={locked} onClick={onCopy}>{working === 'copy' ? t('account.backups.copying') : t('account.backups.copyNow')}</Button>
            <Button variant="outline" className="text-danger hover:bg-hover bg-danger/10" disabled={locked} onClick={onDisconnect}>{t('account.backups.disconnectDrive')}</Button>
          </div>
        </>
      )}
      {g.state === 'pending' && !g.userCode && <p role="status" className="text-xs text-fg-muted">{sentence(g.message, t('account.backups.otherAdmin'))}</p>}
      {g.state === 'pending' && g.userCode && (
        <div className="flex flex-col gap-2" aria-live="polite">
          <p className="text-sm text-fg-muted">{httpsUrl(g.verificationUrl) ? <>{t('account.backups.openGoogleAt')} <a className="break-all text-brand underline-offset-4 hover:underline" href={httpsUrl(g.verificationUrl)} target="_blank" rel="noreferrer">{(httpsUrl(g.verificationUrl) ?? '').replace(/^https?:\/\//, '')}</a>. </> : null}{t('account.backups.typeCode')}</p>
          <div className="flex flex-wrap items-center gap-2">
            <output aria-label={t('account.backups.googleCode')} className="rounded-md bg-surface px-3 py-1.5 font-mono text-base tracking-widest text-fg">{g.userCode}</output>
            <Button variant="secondary" onClick={() => { void navigator.clipboard?.writeText(g.userCode ?? '').then(() => setCodeCopied(true), () => undefined); }}>{codeCopied ? t('common.copied') : t('account.backups.copyCode')}</Button>
          </div>
          <p className="text-xs text-fg-subtle">{t('account.backups.waitingAllow')}</p>
          <div className="flex flex-wrap gap-2">
            {httpsUrl(g.verificationUrl) && <a className={buttonVariants({ variant: 'default' })} href={httpsUrl(g.verificationUrl)} target="_blank" rel="noreferrer">{t('account.backups.openGoogle')}</a>}
            <Button variant="secondary" disabled={!!working} onClick={onCancel}>{t('common.cancel')}</Button>
            <Button variant="ghost" disabled={!!working} onClick={() => void reload()}>{t('account.backups.checkNow')}</Button>
          </div>
        </div>
      )}
      {(g.state === 'disconnected' || g.state === 'error') && (
        <>
          {g.state === 'error' && <p role="alert" className="text-xs text-danger">{sentence(g.message, t('account.backups.driveReconnect'))}</p>}
          <p className="text-xs text-fg-subtle">{t('account.backups.driveScope')}</p>
          <Button className="self-start" disabled={locked} onClick={onConnect}>{working === 'connect' ? t('account.backups.starting') : t('account.backups.connectDrive')}</Button>
        </>
      )}
    </Section>
  );
}
