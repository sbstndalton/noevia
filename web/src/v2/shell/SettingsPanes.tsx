import { useEffect, useState, type ReactNode } from 'react';
import { LogOut } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Switch } from '../components/ui/switch';
import {
  apiFetch, disconnectChatGpt, fetchAutoRoles, fetchChatGptStatus, fetchFramingPreferences, fetchInstalledModels, fetchProfile, fetchProviders,
  fetchReasoningSettings, fetchRoutingDefault, fetchRoutingMode, fetchStorage, fetchVaultMirrorPreferences, putRoutingDefault, revokeSession,
  removePasskey, saveFramingPreferences, saveRoutingMode, saveVaultMirrorPreferences, updateFeatures, updateProfile,
  type FramingPreferences, type PasskeyInfo, type RoutingModeSettings, type SessionInfo, type StorageConnection,
} from '../../api';
import { invalidateReasoningSettings } from '../../model-reads';
import { modelDisplayName } from '../../model-display-name';
import type { ChatGptStatus, InstalledModel, Provider } from '../../types';
import { useSession } from '../data/session';
import { useUnfinishedSetting } from '../lib/unfinished';
import { NOTIFICATION_EVENTS, savePreferences, useAccountPreferences, type NotificationEvent } from '../../user-preferences';
import { notificationsEnabled, setNotificationsEnabled } from '../../components/notifications/notify';

// Phase 2 Settings categories that the live UI has, on the live endpoints. Anything the classic
// page does with a multi-step flow (passkey registration, storage sign-in, ChatGPT device login,
// adding providers, user admin) links there instead of being rebuilt here.

/** A long-lived account can hold hundreds of sign-ins; the list opens short. */
const SESSIONS_SHOWN = 6;

function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3">
      <div>
        <h3 className="text-sm font-medium text-fg">{title}</h3>
        {hint && <p className="text-xs text-fg-subtle">{hint}</p>}
      </div>
      {children}
    </section>
  );
}

function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex min-h-touch items-center gap-3 rounded-lg border border-border bg-surface p-3">
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="text-sm text-fg">{label}</span>
        {hint && <span className="text-xs text-fg-subtle">{hint}</span>}
      </span>
      {children}
    </div>
  );
}

function Choice<T extends string>({ label, options, value, onChange, disabled }: {
  label: string; options: readonly (readonly [T, string])[]; value: T; onChange: (v: T) => void; disabled?: boolean;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-xs text-fg-muted">{label}</span>
      <div role="radiogroup" aria-label={label} className="flex flex-wrap gap-1 rounded-lg border border-border bg-surface p-1">
        {options.map(([id, text]) => (
          <button key={id} type="button" role="radio" aria-checked={value === id} disabled={disabled} onClick={() => onChange(id)}
            className={`flex h-8 flex-1 items-center justify-center whitespace-nowrap rounded-md px-3 text-sm transition-colors duration-fast disabled:opacity-50 ${value === id ? 'bg-elevated font-medium text-fg shadow-raised' : 'text-fg-muted hover:text-fg'}`}>
            {text}
          </button>
        ))}
      </div>
    </div>
  );
}

const ClassicLink = ({ to, children }: { to: string; children: ReactNode }) => (
  <a href={to} className="text-xs text-brand underline-offset-4 hover:underline">{children}</a>
);

function useLoad<T>(load: () => Promise<T>, deps: unknown[] = []): [T | null, (v: T) => void, string] {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    load().then((v) => { if (live) setValue(v); }).catch((e) => { if (live) setError(e instanceof Error ? e.message : 'Could not load.'); });
    return () => { live = false; };
  }, deps);
  return [value, setValue, error];
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });

/** Send key and notifications: the account's choices (shared with the classic UI) plus this device's permission. */
function PreferencesSection({ act }: { act: (fn: () => Promise<unknown>, done: string) => Promise<void> }) {
  const prefs = useAccountPreferences();
  const supported = typeof window !== 'undefined' && 'Notification' in window;
  const [permission, setPermission] = useState<string>(supported ? Notification.permission : 'unsupported');
  const [device, setDevice] = useState(() => supported && Notification.permission === 'granted' && notificationsEnabled());
  const turnDevice = async (on: boolean) => {
    if (!on) { setNotificationsEnabled(false); setDevice(false); return; }
    const result = Notification.permission === 'granted' ? 'granted' : await Notification.requestPermission();
    setPermission(result);
    if (result === 'granted') { setNotificationsEnabled(true); setDevice(true); }
  };
  return (
    <Section title="Sending and notifications" hint="Saved to your account, so the classic page follows the same choices.">
      <Row label="Send with" hint={prefs.sendKey === 'enter' ? 'Enter sends; Shift+Enter adds a line.' : '⌘/Ctrl+Enter sends; Enter adds a line.'}>
        <span role="radiogroup" aria-label="Send with" className="inline-flex rounded-md border border-border p-0.5 text-sm">
          {([['enter', 'Enter'], ['mod-enter', '⌘/Ctrl+Enter']] as const).map(([id, label]) => (
            <button key={id} type="button" role="radio" aria-checked={prefs.sendKey === id} onClick={() => void act(() => savePreferences({ sendKey: id }), 'Send key saved.')}
              className={cn('h-7 rounded-sm px-2.5', prefs.sendKey === id ? 'bg-selected text-fg' : 'text-fg-muted hover:text-fg')}>{label}</button>
          ))}
        </span>
      </Row>
      <Row label="Notify on this device" hint={permission === 'denied' ? 'Blocked in the browser settings for this site.' : permission === 'unsupported' ? 'This browser cannot show notifications.' : 'Only while this tab is in the background.'}>
        <Switch aria-label="Notify on this device" checked={device} disabled={!supported || permission === 'denied'} onCheckedChange={(v) => void turnDevice(v)} />
      </Row>
      {NOTIFICATION_EVENTS.map((ev) => (
        <Row key={ev.id} label={ev.label} hint={ev.description}>
          <Switch aria-label={ev.label} checked={prefs.notifications[ev.id as NotificationEvent]} onCheckedChange={(v) => void act(() => savePreferences({ notifications: { [ev.id]: v } }), 'Notification choice saved.')} />
        </Row>
      ))}
    </Section>
  );
}

export function AccountPane() {
  const { user, signOut } = useSession();
  const [tick, setTick] = useState(0);
  const [profile, , error] = useLoad(fetchProfile, [tick]);
  const [name, setName] = useState(user.displayName);
  const [status, setStatus] = useState('');
  const [showAllSessions, setShowAllSessions] = useState(false);
  const act = async (fn: () => Promise<unknown>, done: string) => {
    setStatus('');
    try { await fn(); setStatus(done); setTick((n) => n + 1); } catch (e) { setStatus(e instanceof Error ? e.message : 'That did not save.'); }
  };
  const sessions: SessionInfo[] = profile?.sessions ?? [];
  const passkeys: PasskeyInfo[] = profile?.passkeys ?? [];
  const diary = profile?.user.diaryEnabled ?? user.diaryEnabled;
  return (
    <>
      <Section title="Profile" hint={`Signed in as ${user.username}${user.role === 'admin' ? ' (administrator)' : ''}.`}>
        <label className="flex flex-col gap-1.5 text-sm">
          <span className="text-xs text-fg-muted">Display name</span>
          <span className="flex gap-2">
            <Input value={name} onChange={(e) => setName(e.target.value)} maxLength={80} />
            <Button variant="secondary" disabled={!name.trim() || name === (profile?.user.displayName ?? user.displayName)} onClick={() => void act(() => updateProfile(name.trim()), 'Name saved.')}>Save</Button>
          </span>
        </label>
        <Row label="Diary" hint="Your private journal surface and its storage.">
          <Switch aria-label="Diary" checked={diary} onCheckedChange={(v) => void act(() => updateFeatures(v), v ? 'Diary on.' : 'Diary off.')} />
        </Row>
      </Section>
      <PreferencesSection act={act} />
      <Section title="Passkeys" hint="Add a passkey on the classic page; remove one here.">
        {passkeys.length === 0 && <p className="text-xs text-fg-subtle">No passkeys yet.</p>}
        {passkeys.map((k) => (
          <Row key={k.id} label={k.name || 'Passkey'} hint={`${k.deviceType}${k.lastUsedAt ? ` · last used ${when(k.lastUsedAt)}` : ''}`}>
            <Button size="sm" variant="ghost" onClick={() => void act(() => removePasskey(k.id), 'Passkey removed.')}>Remove</Button>
          </Row>
        ))}
        <ClassicLink to="/settings/security">Add a passkey on the classic page</ClassicLink>
      </Section>
      <Section title="Signed-in devices">
        {(showAllSessions ? sessions : sessions.slice(0, SESSIONS_SHOWN)).map((s) => (
          <Row key={s.id} label={s.current ? 'This device' : (s.userAgent || 'Another device').slice(0, 60)} hint={`Last seen ${when(s.lastSeenAt)}`}>
            {!s.current && <Button size="sm" variant="ghost" onClick={() => void act(() => revokeSession(s.id), 'Signed out that device.')}>Sign out</Button>}
          </Row>
        ))}
        {sessions.length > SESSIONS_SHOWN && (
          <Button size="sm" variant="ghost" className="self-start" onClick={() => setShowAllSessions((v) => !v)}>
            {showAllSessions ? 'Show fewer devices' : `Show all ${sessions.length} devices`}
          </Button>
        )}
      </Section>
      {(status || error) && <p role="status" className="text-xs text-fg-muted">{status || error}</p>}
      <Button variant="secondary" className="self-start" onClick={() => void signOut()}><LogOut /> Sign out</Button>
    </>
  );
}

/** Google Drive and Nextcloud as the server reports them (GET /api/connectors); connecting stays in the classic Connectors page. */
export interface ConnectorStatus { id: string; name: string; state: string; account: string | null }
const CONNECTOR_STATE: Record<string, string> = { connected: 'Connected', pending: 'Waiting for sign-in', error: 'Needs attention', disconnected: 'Not connected', 'not-configured': 'Not available on this server' };
export const fetchConnectorStatus = (): Promise<ConnectorStatus[]> => apiFetch('/api/connectors').then(async (r) => {
  if (!r.ok) throw new Error('Connectors are not available right now.');
  const v = (await r.json().catch(() => ({}))) as { connectors?: Record<string, unknown>[] };
  return (Array.isArray(v.connectors) ? v.connectors : []).map((c) => ({
    id: String(c.id ?? ''), name: String(c.name ?? c.id ?? ''), state: String(c.state ?? ''),
    account: typeof c.email === 'string' ? c.email : typeof c.account === 'string' ? c.account : null,
  })).filter((c) => c.id);
});

export function ConnectorsSection() {
  const [connectors, , error] = useLoad<ConnectorStatus[]>(fetchConnectorStatus);
  return (
    <Section title="Google Drive and Nextcloud" hint="What Noevia can reach on your behalf.">
      {error && <p className="text-xs text-danger">{error}</p>}
      {!error && !connectors && <p className="text-xs text-fg-subtle">Loading…</p>}
      {connectors?.length === 0 && <p className="text-xs text-fg-subtle">No connectors on this server.</p>}
      {connectors?.map((c) => (
        <Row key={c.id} label={c.name} hint={c.account ?? undefined}><span className={cn('text-xs', c.state === 'connected' ? 'text-success' : c.state === 'error' ? 'text-warning' : 'text-fg-subtle')}>{CONNECTOR_STATE[c.state] ?? c.state}</span></Row>
      ))}
      <ClassicLink to="/customise/connectors">Connect or change them on the classic page</ClassicLink>
    </Section>
  );
}

export function IntegrationsPane() {
  const [storage, , storageError] = useLoad<StorageConnection>(fetchStorage);
  const [tick, setTick] = useState(0);
  const [chatgpt] = useLoad<ChatGptStatus>(fetchChatGptStatus, [tick]);
  const [providers] = useLoad<{ providers: Provider[] }>(fetchProviders);
  const [status, setStatus] = useState('');
  const kind = storage ? ({ local: 'This server', nextcloud: 'Nextcloud', webdav: 'WebDAV', s3: 'S3' } as const)[storage.kind] : '';
  return (
    <>
      <Section title="Storage" hint="Where project files and the Diary live.">
        <Row label={storage ? kind : storageError ? 'Not available' : 'Loading…'} hint={storage ? [storage.baseUrl, storage.corpusRoot].filter(Boolean).join(' · ') || undefined : storageError || undefined}>
          {storage?.secretNeedsReauth && <span className="text-xs text-warning">Sign in again</span>}
        </Row>
        <ClassicLink to="/settings/diary">Change storage on the classic page</ClassicLink>
      </Section>
      <ConnectorsSection />
      <Section title="ChatGPT subscription" hint="Use your ChatGPT plan as a cloud model provider.">
        <Row label={chatgpt?.state === 'connected' ? 'Connected' : chatgpt ? 'Not connected' : 'Loading…'} hint={chatgpt?.account?.email ?? undefined}>
          {chatgpt?.state === 'connected'
            ? <Button size="sm" variant="ghost" onClick={() => void disconnectChatGpt().then(() => { setStatus('Disconnected.'); setTick((n) => n + 1); }).catch(() => setStatus('Could not disconnect.'))}>Disconnect</Button>
            : <ClassicLink to="/settings/providers">Connect</ClassicLink>}
        </Row>
      </Section>
      <Section title="Model providers" hint="OpenAI-compatible endpoints this account can use.">
        {providers?.providers.length === 0 && <p className="text-xs text-fg-subtle">Only the local engine.</p>}
        {providers?.providers.map((p) => (
          <Row key={p.id} label={p.label} hint={p.baseUrl}>{p.defaultModel && <span className="truncate text-xs text-fg-subtle">{p.defaultModel}</span>}</Row>
        ))}
        <ClassicLink to="/settings/providers">Add or edit providers on the classic page</ClassicLink>
      </Section>
      {status && <p role="status" className="text-xs text-fg-muted">{status}</p>}
    </>
  );
}

export function PrivacyPane() {
  const [routing, setRouting, routingError] = useLoad<RoutingModeSettings>(fetchRoutingMode);
  const [framing, setFraming] = useLoad<FramingPreferences>(fetchFramingPreferences);
  const [mirror, setMirror] = useLoad(fetchVaultMirrorPreferences);
  const [status, setStatus] = useState('');
  const fail = (e: unknown) => setStatus(e instanceof Error ? e.message : 'That did not save.');
  const mode = (routing?.storedMode ?? routing?.mode ?? 'local') as 'local' | 'cloud' | 'hybrid';
  const allowed = routing?.allowed ?? ['local'];
  const saveRouting = (patch: Partial<Pick<RoutingModeSettings, 'mode' | 'whenSensitive'>>) => {
    if (!routing?.cloud && (patch.mode ?? mode) !== 'local') { setStatus('Choose a cloud provider on the classic page first.'); return; }
    void saveRoutingMode({ mode: patch.mode ?? mode, whenSensitive: patch.whenSensitive ?? routing?.whenSensitive ?? 'ask', cloud: routing?.cloud ?? { providerId: '', fast: '', smart: '', code: '' } })
      .then((r) => { setRouting(r); setStatus('Saved.'); }).catch(fail);
  };
  return (
    <>
      <Section title="Where replies run" hint="Local keeps every message on your machines.">
        {routing?.enabled === false && <p className="text-xs text-fg-subtle">Cloud routing is off on this server; every reply is local.</p>}
        {routingError && <p className="text-xs text-danger">{routingError}</p>}
        {routing?.enabled && (
          <>
            <Choice label="Routing" value={mode} onChange={(v) => saveRouting({ mode: v })}
              options={([['local', 'Local only'], ['hybrid', 'Hybrid'], ['cloud', 'Cloud']] as const).filter(([id]) => allowed.includes(id))} />
            <Choice label="When a message looks sensitive" value={routing.whenSensitive ?? 'ask'} onChange={(v) => saveRouting({ whenSensitive: v })}
              options={[['ask', 'Ask me'], ['local', 'Keep it local']] as const} />
          </>
        )}
      </Section>
      <Section title="Chat organising">
        <Row label="Accept suggested projects and tags" hint="New chats are filed without asking.">
          <Switch aria-label="Accept suggested projects and tags" checked={!!framing?.autoAccept} disabled={!framing}
            onCheckedChange={(v) => void saveFramingPreferences({ autoAccept: v }).then((r) => setFraming(r)).catch(fail)} />
        </Row>
        <Row label="Keep thinking with saved chats" hint="Off: a reply's reasoning is not stored.">
          <Switch aria-label="Keep thinking with saved chats" checked={!!framing?.keepReasoningTraces} disabled={!framing}
            onCheckedChange={(v) => void saveFramingPreferences({ keepReasoningTraces: v }).then((r) => setFraming(r)).catch(fail)} />
        </Row>
        <Row label="Mirror chats to Diary" hint={mirror && !mirror.available ? 'Needs the Diary and chat organising.' : 'A copy of each chat as a Diary note.'}>
          <Switch aria-label="Mirror chats to Diary" checked={!!mirror?.enabled} disabled={!mirror?.available}
            onCheckedChange={(v) => void saveVaultMirrorPreferences({ enabled: v }).then((r) => setMirror(r)).catch(fail)} />
        </Row>
      </Section>
      <ClassicLink to="/settings/data">Export or delete your data on the classic page</ClassicLink>
      {status && <p role="status" className="text-xs text-fg-muted">{status}</p>}
    </>
  );
}

export function EnginePane() {
  const { user } = useSession();
  const admin = user.role === 'admin';
  const [routing, setRouting] = useLoad(fetchRoutingDefault);
  const [reasoning, setReasoning] = useLoad(() => fetchReasoningSettings(null));
  const [sampling, setSampling] = useLoad<{ enabled: boolean; admin: boolean }>(() => apiFetch('/api/sampling-settings').then((r) => { if (!r.ok) throw new Error('Sampling settings unavailable'); return r.json(); }));
  const [roles] = useLoad(fetchAutoRoles);
  const [tick, setTick] = useState(0);
  const [models] = useLoad<InstalledModel[]>(fetchInstalledModels, [tick]);
  const [status, setStatus] = useState('');
  const fail = (e: unknown) => setStatus(e instanceof Error ? e.message : 'That did not save.');
  const put = async (url: string, body: unknown) => {
    const r = await apiFetch(url, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(((await r.json().catch(() => ({}))) as { error?: string }).error || 'That did not save.');
  };
  const mtpModels = (models ?? []).filter((m) => m.loaded && m.mtp?.supported);
  return (
    <>
      <Section title="Model routing" hint="What answers a chat that has no model of its own.">
        <Choice label="New chats" value={routing?.routing ?? 'auto'} disabled={!routing}
          onChange={(v) => void putRoutingDefault(v).then((r) => { setRouting({ routing: r.routing }); setStatus('Saved.'); }).catch(fail)}
          options={[['auto', 'Auto (Fast / Smart)'], ['manual', 'One model']] as const} />
        {roles?.roles && (
          <div className="grid grid-cols-2 gap-2 text-sm">
            {(['fast', 'smart', 'code', 'vision'] as const).filter((r) => roles.roles?.[r]).map((r) => (
              <Row key={r} label={r[0].toUpperCase() + r.slice(1)} hint={modelDisplayName(roles.roles![r]!)}>{null}</Row>
            ))}
          </div>
        )}
      </Section>
      <Section title="Thinking" hint={admin ? 'The effort every chat starts with; a project can override it.' : 'Set by an administrator.'}>
        <Choice label="Default effort" value={(reasoning?.default ?? 'default') as 'default' | 'low' | 'high'} disabled={!reasoning?.admin}
          onChange={(v) => void put('/api/reasoning-settings', { default: v }).then(() => { invalidateReasoningSettings(); setReasoning({ ...reasoning!, default: v }); setStatus('Saved.'); }).catch(fail)}
          options={[['default', 'Auto'], ['low', 'Low'], ['high', 'High']] as const} />
      </Section>
      <Section title="Sampling">
        <Row label="Use each model's recommended sampling" hint="Temperature and top-p from the model card.">
          <Switch aria-label="Use each model's recommended sampling" checked={!!sampling?.enabled} disabled={!sampling?.admin}
            onCheckedChange={(v) => void put('/api/sampling-settings', { enabled: v }).then(() => { setSampling({ ...sampling!, enabled: v }); setStatus('Saved.'); }).catch(fail)} />
        </Row>
      </Section>
      <Section title="Multi-token prediction (MTP)" hint="Faster replies on models that ship a draft head. Switching reloads the model.">
        {mtpModels.length === 0 && <p className="text-xs text-fg-subtle">No loaded model supports MTP.</p>}
        {mtpModels.map((m) => (
          <Row key={m.name} label={modelDisplayName(m.name)} hint={m.mtp?.reason || undefined}>
            <Switch aria-label={`MTP for ${modelDisplayName(m.name)}`} checked={!!m.mtp?.enabled} disabled={!admin}
              onCheckedChange={(v) => void apiFetch('/api/models/load', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ name: m.name, mtp: v }) })
                .then((r) => { if (!r.ok) throw new Error('The model did not reload.'); setStatus(v ? 'MTP on.' : 'MTP off.'); setTick((n) => n + 1); }).catch(fail)} />
          </Row>
        ))}
      </Section>
      {status && <p role="status" className="text-xs text-fg-muted">{status}</p>}
    </>
  );
}

/** Advanced: the one switch that brings back the parts that are not connected yet (administrators only; off by default). */
export function AdvancedPane() {
  const [on, setOn] = useUnfinishedSetting();
  return (
    <Section title="Unfinished features" hint="For testing the parts of Noevia that are not connected yet.">
      <Row label="Show unfinished features" hint="Shows previews with sample data (marked Sample or Preview): the Agents composer and access rules, the Diary preview, Vault notes and more. Off keeps only what works.">
        <Switch aria-label="Show unfinished features" checked={on} onCheckedChange={setOn} />
      </Row>
    </Section>
  );
}
