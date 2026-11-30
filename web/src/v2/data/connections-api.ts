import { apiFetch } from '../../shared/api';
import '../i18n/account';
import { t } from '../i18n';
import { httpsUrl } from '../lib/safe-url';

// Settings > Integrations (G9 storage, G10 Google Drive and Nextcloud, G12 providers): the requests of classic's
// components/connectors/ConnectorsSettings.tsx, on the same routes with the same bodies (GET /api/connectors,
// POST /api/connectors/gdrive/{connect,disconnect}, PUT /api/connectors/gdrive/{policy,backup-copy},
// PUT /api/connectors/nextcloud/policy). Storage, provider and ChatGPT calls are src/api.ts as before. Nothing here is a new
// route, and nothing here keeps a code or a token: a Google code lives in the screen that shows it and nowhere else.

export type ToolMode = 'allow' | 'ask' | 'block';
export interface ConnTool { name: string; label: string; write: boolean; mode: ToolMode }
export type ConnState = 'not-configured' | 'disconnected' | 'pending' | 'connected' | 'error';
export interface DriveInfo {
  state: ConnState; email: string | null; userCode?: string; verificationUrl?: string;
  /** Only for the administrator whose Drive also holds this server's backups. */
  backup: { copyEnabled: boolean; copy: { state: string; at: number | null } | null; lastBackup: { at: number; uploadedBytes: number } | null } | null;
  tools: ConnTool[];
}
export interface NextcloudInfo { state: ConnState; account: string | null; baseUrl: string | null; boxes: { id: string; label: string; toolCount: number }[]; tools: ConnTool[] }

const MODES: readonly string[] = ['allow', 'ask', 'block'];
const str = (v: unknown) => (typeof v === 'string' ? v : '');

function tools(v: unknown): ConnTool[] {
  if (!Array.isArray(v)) return [];
  return v.flatMap((t) => {
    const o = (t && typeof t === 'object' ? t : {}) as Record<string, unknown>;
    return str(o.name) ? [{ name: str(o.name), label: str(o.label) || str(o.name), write: o.write === true, mode: (MODES.includes(str(o.mode)) ? o.mode : 'ask') as ToolMode }] : [];
  });
}

function drive(o: Record<string, unknown>): DriveInfo {
  const b = o.backup && typeof o.backup === 'object' ? (o.backup as Record<string, unknown>) : null;
  const copy = b?.copy && typeof b.copy === 'object' ? (b.copy as Record<string, unknown>) : null;
  const last = b?.lastBackup && typeof b.lastBackup === 'object' ? (b.lastBackup as Record<string, unknown>) : null;
  return {
    state: (str(o.state) || 'disconnected') as ConnState, email: str(o.email) || null,
    userCode: str(o.userCode) || undefined, verificationUrl: httpsUrl(o.verificationUrl),
    backup: b ? { copyEnabled: b.copyEnabled === true, copy: copy ? { state: str(copy.state), at: typeof copy.at === 'number' ? copy.at : null } : null, lastBackup: last && typeof last.at === 'number' ? { at: last.at, uploadedBytes: Number(last.uploadedBytes) || 0 } : null } : null,
    tools: tools(o.tools),
  };
}

function nextcloud(o: Record<string, unknown>): NextcloudInfo {
  return {
    state: (str(o.state) || 'disconnected') as ConnState, account: str(o.account) || null, baseUrl: str(o.baseUrl) || null,
    boxes: Array.isArray(o.boxes) ? o.boxes.flatMap((x) => { const b = (x ?? {}) as Record<string, unknown>; return str(b.id) ? [{ id: str(b.id), label: str(b.label) || str(b.id), toolCount: Number(b.toolCount) || 0 }] : []; }) : [],
    tools: tools(o.tools),
  };
}

async function call<T>(url: string, method = 'GET', body?: unknown): Promise<T> {
  const r = await apiFetch(url, { method, headers: body === undefined ? undefined : { 'Content-Type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  const data = (await r.json().catch(() => ({}))) as Record<string, unknown>;
  if (!r.ok) throw Object.assign(new Error(typeof data.error === 'string' && data.error ? data.error : `HTTP ${r.status}`), { status: r.status });
  return data as T;
}

/** Both connectors as the server reports them. A server with no Nextcloud has `nextcloud: null`. */
export async function fetchConnections(): Promise<{ drive: DriveInfo | null; nextcloud: NextcloudInfo | null }> {
  const v = await call<{ connectors?: unknown }>('/api/connectors');
  const list = (Array.isArray(v.connectors) ? v.connectors : []) as Record<string, unknown>[];
  const d = list.find((c) => c?.id === 'gdrive');
  const n = list.find((c) => c?.id === 'nextcloud');
  return { drive: d ? drive(d) : null, nextcloud: n ? nextcloud(n) : null };
}

/**
 * Starts Google's sign-in. The tab is opened inside the click (a tab opened after the server answers is blocked as a pop-up),
 * then pointed at Google once the server returns the address; if it was blocked anyway, the page's own "Open Google" link works.
 */
export async function connectDriveAccount(): Promise<DriveInfo> {
  const tab = window.open('about:blank', '_blank');
  try {
    const raw = await call<Record<string, unknown>>('/api/connectors/gdrive/connect', 'POST', {});
    const next = drive(raw);
    // An address that is not https is never opened: the tab closes and the person sees a plain failure (review A3).
    if (str(raw.verificationUrl) && !next.verificationUrl) throw new Error(t('account.link.refused'));
    if (tab && next.verificationUrl) { tab.opener = null; tab.location.href = next.verificationUrl; } else tab?.close();
    return next;
  } catch (e) { tab?.close(); throw e; }
}
/** Ends the sign-in, or cancels one that is still waiting for Google. */
export const disconnectDriveAccount = async () => drive(await call<Record<string, unknown>>('/api/connectors/gdrive/disconnect', 'POST', {}));
export const setDrivePolicy = async (toolNames: string[], mode: ToolMode) => drive(await call<Record<string, unknown>>('/api/connectors/gdrive/policy', 'PUT', { tools: toolNames, mode }));
export const setDriveBackupCopy = async (enabled: boolean) => drive(await call<Record<string, unknown>>('/api/connectors/gdrive/backup-copy', 'PUT', { enabled }));
export const setNextcloudPolicy = async (toolNames: string[], mode: ToolMode) => nextcloud(await call<Record<string, unknown>>('/api/connectors/nextcloud/policy', 'PUT', { tools: toolNames, mode }));
