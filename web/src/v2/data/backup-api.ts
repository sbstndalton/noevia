import { apiFetch } from '../../shared/api';
import type { GoogleState } from '../../shared/offsite-backup-types';
import '../i18n/account';
import { t } from '../i18n';
import { httpsUrl } from '../lib/safe-url';

// G16 Backups: the requests of classic's Settings > Backups (components/offsite-backup/OffsiteBackupSettings.tsx and
// GoogleDriveSetup.tsx), on the same /api/admin/offsite-backup/* routes and with the same bodies. Administrators only
// (the server answers 403 to anyone else). Nothing here is a new route.

export type { GoogleState };

export interface BackupStatus {
  enabled: boolean; ready: boolean; reason: string | null; busy: string | null; schedule: string; retention: string; destination: string | null; paths: number;
  reasonCode?: 'off' | 'notConfigured' | 'keyUnusable' | null; reasonGaps?: string[]; scheduleHour?: number;
  retentionPolicy?: { daily: number; weekly: number; monthly: number };
  destinationFolder?: { path: string; mirror: string | null } | null;
  /** `incomplete` and `skipped` say the snapshot left files out. */
  lastBackup: { at: number; id: string; files: number; uploadedBytes: number; incomplete?: boolean; skipped?: number } | null;
  lastVerify: { at?: number; verifiedAt: number; id: string; files: number } | null;
  lastError: { at: number; during: string; message: string } | null;
  snapshots: number | null;
  unreadableSnapshots?: number | null; waitingForQuietWindow?: boolean; backupRetry?: { at: number; failures: number; attempts: number } | null;
  /** Google Drive, which the server copies the backup folder to. Null for other destinations. */
  google: GoogleState | null;
}

const BASE = '/api/admin/offsite-backup';

async function call<T>(url: string, method: 'GET' | 'POST' = 'GET'): Promise<T> {
  const r = await apiFetch(url, { method, headers: method === 'POST' ? { 'Content-Type': 'application/json' } : undefined, body: method === 'POST' ? '{}' : undefined });
  const body = (await r.json().catch(() => ({}))) as Record<string, unknown>;
  if (!r.ok) throw Object.assign(new Error(typeof body.error === 'string' ? body.error : `HTTP ${r.status}`), { status: r.status });
  return body as T;
}

/** A Google sign-in address that is not https is dropped before any screen can link to it (review A3). */
const withSafeGoogle = (s: BackupStatus): BackupStatus => (s.google?.verificationUrl && !httpsUrl(s.google.verificationUrl) ? { ...s, google: { ...s.google, verificationUrl: undefined } } : s);
export const fetchBackupStatus = () => call<BackupStatus>(BASE).then(withSafeGoogle);
export const runBackup = () => call(`${BASE}/run`, 'POST');
/** "Test restore": the server restores a sample into a scratch place and checks it. It changes nothing that is live. */
export const verifyBackup = () => call(`${BASE}/verify`, 'POST');
/** Start a new backup set at an empty destination (the server refuses it unless the destination really is empty). */
export const startNewStore = () => call(`${BASE}/new-store`, 'POST');
export const copyToDrive = () => call(`${BASE}/copy`, 'POST');
export const disconnectDrive = () => call(`${BASE}/google/disconnect`, 'POST');

/**
 * Opens Google's sign-in page in a new tab as part of the click (a tab opened after the server answers is blocked as a
 * pop-up), then points it at Google once the server returns the address. If it was blocked anyway, the page's own
 * "Open Google" link still works. Same as classic's connectAndOpen. Returns the
 * server's answer, so a screen can show the Google code.
 */
export async function connectDrive(): Promise<GoogleState> {
  const tab = window.open('about:blank', '_blank');
  try {
    const started = await call<GoogleState>(`${BASE}/google/connect`, 'POST');
    if (started.verificationUrl && !httpsUrl(started.verificationUrl)) throw new Error(t('account.link.refused'));
    if (tab && started.verificationUrl) { tab.opener = null; tab.location.href = started.verificationUrl; }
    else tab?.close();
    return started;
  } catch (e) { tab?.close(); throw e; }
}

/** The recovery key as the server sends it (classic offers it as a file download). Held in memory by the caller only. */
export async function fetchRecoveryKey(): Promise<string> {
  const r = await apiFetch(`${BASE}/recovery-key`);
  if (!r.ok) throw Object.assign(new Error(`HTTP ${r.status}`), { status: r.status });
  return (await r.text()).trim();
}

export const RECOVERY_KEY_URL = `${BASE}/recovery-key`;
