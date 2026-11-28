import { applyAppearance, savedPalette } from '../appearance';
import type { Preference } from '../appearance';
import { useCallback, useEffect, useRef, useState } from 'react';
import type { JSX } from 'react';
import { startRegistration } from '@simplewebauthn/browser';
import {
  completeOnboarding,
  completeSetup,
  passkeyRegistrationOptions,
  passkeyRegistrationVerify,
  logout,
  updateFeatures,
  setupStatus,
  apiFetch,
  putRoutingDefault,
  fetchProfile,
  probeSession,
} from '../api';
import type { AuthUser } from '../api';
import { classifyOrigin, isIpAddressHost } from '../browser-support';
import { timezoneEnvSetting } from '../setup-timezone';
import { deferPasskeyStep } from '../passkey-later';
import { SETUP_STEPS, loadSetupSteps, resumeAt, saveSetupSteps, withStep } from '../setup-progress';
import type { SetupStep } from '../setup-progress';
import { ProviderForm } from './ProviderForm';
import { StorageChoice } from './StorageChoice';
import { GoogleDriveConnect, RecoveryKeyLink } from './offsite-backup/GoogleDriveSetup';
import type { GoogleState } from './offsite-backup/GoogleDriveSetup';
import { ReasoningControl } from './ReasoningControl';
import { TechnicalDetail } from './TechnicalDetail';
import { useT } from '../i18n';

type Step = 'welcome' | 'choice' | 'account' | 'provider' | 'diary' | 'backup' | 'prefs' | 'passkey' | 'done';

const STEP_ORDER: Step[] = ['welcome', 'choice', 'account', 'provider', 'diary', 'backup', 'prefs', 'passkey'];
/** How long a resumed wizard waits for the account's record before it opens on #2474's reading of the account. */
const RESUME_READ_MS = 5000;

interface BackupState { ready: boolean; google: GoogleState | null }

// Same wording the server returns for a rejected origin, so blocking the
// submit client-side reads identically to hitting the server check.
const INVALID_ORIGIN_MESSAGE =
  'use https://, or a private-network address (a LAN IP, a bare LAN hostname, or localhost) over http://';

const STEP_TITLES: Record<Step, string> = {
  welcome: 'Welcome to noevia',
  choice: 'Would you like a diary?',
  account: 'Create the administrator',
  provider: 'Connect an inference provider',
  diary: 'Set up the diary',
  backup: 'Back up to Google Drive',
  prefs: 'Preferences',
  passkey: 'Secure your account',
  done: 'Setup complete',
};

/** The private-address warning on the account step (#1656). Plain words for everyone; the variable name
 *  it points at is shown to an administrator only. The account step only runs for the first
 *  administrator (mode 'fresh'), so a member (mode 'invited') never reaches it. */
export function PrivateLanOriginNote({ isAdmin }: { isAdmin: boolean }): JSX.Element {
  const t = useT();
  return <>
    <p className="auth-error" role="alert">{t('wizard.originPrivateLan')}</p>
    <TechnicalDetail isAdmin={isAdmin} name="ADDITIONAL_TRUSTED_ORIGINS" className="route-note"/>
  </>;
}

export interface SetupWizardProps {
  /** Once setup finishes, hand control back (AuthGate proceeds to the app). */
  onFinished: () => void;
  /** Fresh bootstrap, resumed administrator, or member account setup. */
  mode?: 'fresh' | 'resume' | 'invited';
  initialUser?: AuthUser;
}

/** The step a resumed wizard opens at when the account's record of passed steps (#2478) cannot be read (#2474):
 * the first one the server does not already show as done for the account. Only the Diary choice (when it is on)
 * and a registered passkey are visible in what the server reports, so provider and preferences count as open. */
export function resumeStep(mode: 'resume' | 'invited', diaryEnabled: boolean): Step {
  if (mode === 'resume') return 'provider';
  return diaryEnabled ? 'prefs' : 'diary';
}

/** Account choices live on the server; reload resumes the optional steps at the first one not done, without
 * overwriting them. Members never see deployment or global model controls. */
export function SetupWizard({ onFinished, mode = 'fresh', initialUser }: SetupWizardProps): JSX.Element {
  const [step, setStep] = useState<Step>(mode === 'fresh' ? 'welcome' : resumeStep(mode, initialUser?.diaryEnabled ?? false));
  const [accountCreated, setAccountCreated] = useState(mode !== 'fresh');
  const heading = useRef<HTMLHeadingElement>(null);
  // Backups are deployment-wide, so only an administrator sees the step, and only when the
  // server has backups turned on with a folder and Google sign-in available.
  const [backup, setBackup] = useState<BackupState | null>(null);
  const loadBackup = useCallback(() => apiFetch('/api/admin/offsite-backup')
    .then(r => (r.ok ? r.json() : null))
    .then((s: (BackupState & { enabled: boolean }) | null) => { const shown = s?.enabled && s.google?.configured ? s : null; setBackup(shown); return shown; })
    .catch(() => { setBackup(null); return null; }), []);
  // A resumed administrator's wizard reads it with the passed steps, below.
  useEffect(() => { if (accountCreated && mode === 'fresh') void loadBackup(); }, [accountCreated, mode, loadBackup]);
  const order = STEP_ORDER.filter(s => s !== 'backup' || backup);
  const steps = order.filter(s => !['account','welcome','choice'].includes(s) && (mode !== 'invited' || s !== 'provider'));
  const visibleSteps = mode === 'fresh' ? order : steps;
  const afterDiary: Step = backup ? 'backup' : 'prefs';
  const stepNumber = step === 'done' ? visibleSteps.length : visibleSteps.indexOf(step) + 1;
  // #2478: the steps this account has passed, from its record. A resumed wizard reads them (and, for an
  // administrator, whether the backup step shows) before it opens, at the first step not passed; an unreadable
  // record opens it where #2474 would. Each step left forward is recorded, so signing out resumes after it.
  const [passed, setPassed] = useState<SetupStep[] | null>(null);
  const passedRef = useRef<SetupStep[] | null>(null);
  // Whether this wizard knows the whole record: a fresh one starts it; a resumed one only once it was read.
  // Without it a save would replace the steps passed before with this session's alone, so none is made.
  const recordKnown = useRef(mode === 'fresh');
  const saving = useRef<Promise<void>>(Promise.resolve());
  const [resolving, setResolving] = useState(mode !== 'fresh');
  useEffect(() => {
    if (mode === 'fresh') return;
    let settled = false;
    const settle = (done: SetupStep[] | null, backupShown: boolean) => {
      if (settled) return;
      settled = true;
      recordKnown.current = done !== null;
      passedRef.current = done;
      setPassed(done);
      const seen = SETUP_STEPS.filter(s => (s !== 'provider' || mode === 'resume') && (s !== 'backup' || backupShown));
      setStep(resumeAt(seen, done, resumeStep(mode, initialUser?.diaryEnabled ?? false)));
      setResolving(false);
    };
    const timer = window.setTimeout(() => settle(null, false), RESUME_READ_MS);
    void Promise.all([loadSetupSteps(), mode === 'resume' ? loadBackup() : Promise.resolve(null)])
      .then(([done, shown]) => settle(done, !!shown));
    return () => { settled = true; window.clearTimeout(timer); };
    // Once per wizard: AuthGate keys it by account.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode]);
  useEffect(() => { heading.current?.focus(); }, [step, resolving]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  // Account-step fields (fresh deployments only).
  const [setupCode, setSetupCode] = useState('');
  const [origin, setOrigin] = useState(window.location.origin);
  const [username, setUsername] = useState('');
  const [displayName, setDisplayName] = useState('');
  const [password, setPassword] = useState('');
  const [diaryEnabled, setDiaryEnabled] = useState(initialUser?.diaryEnabled ?? false);
  // Steps the account already shows as done (#2474): marked on the progress dots; Back still reaches them.
  const [hasPasskey, setHasPasskey] = useState(false);
  useEffect(() => {
    if (mode === 'fresh') return;
    let live = true;
    void fetchProfile().then(p => { if (live) setHasPasskey(p.passkeys.length > 0); }).catch(() => undefined);
    return () => { live = false; };
  }, [mode]);
  const stepDone = (s: Step) => accountCreated && ((passed ? (passed as readonly Step[]).includes(s) : s === 'diary' && diaryEnabled) || (s === 'passkey' && hasPasskey));

  // Prefs-step fields.
  // #2236: a browser with no earlier choice follows its device, as the sign-in page before and Settings → Appearance
  // after (System is the default there). Only an explicit light or dark kept in this browser pins it.
  const [theme, setTheme] = useState<Preference>(() => {
    const kept = localStorage.getItem('cowork-theme');
    return kept === 'light' || kept === 'dark' ? kept : 'system';
  });
  const [autoRouting, setAutoRouting] = useState(true);
  const [timezone, setTimezone] = useState(() => Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC');
  const timezoneSetting = timezoneEnvSetting(timezone);

  useEffect(() => {
    // Through applyAppearance, so the saved preference and data-theme-preference follow the
    // choice too. Setting only data-theme left the preference stale, and picking a palette then
    // re-applied that stale mode: light was ticked while the page turned dark.
    const apply = () => applyAppearance({ theme, light: savedPalette('light'), dark: savedPalette('dark') });
    apply();
    if (theme !== 'system') return;
    // System follows the device while the wizard is open, as the app does after it.
    const query = window.matchMedia?.('(prefers-color-scheme: light)');
    query?.addEventListener('change', apply);
    return () => query?.removeEventListener('change', apply);
  }, [theme]);

  useEffect(() => {
    if (mode === 'fresh') void setupStatus()
      .then(s => { if (s.publicOrigin) setOrigin(s.publicOrigin); })
      .catch(() => undefined);
  }, [mode]);

  const saveDiaryChoice = async (enabled: boolean) => {
    if (busy) return;
    setBusy(true); setError(null);
    try {
      const saved = await updateFeatures(enabled);
      setDiaryEnabled(saved.diaryEnabled);
    } catch { setError('Could not save your Diary choice. Please retry.'); }
    finally { setBusy(false); }
  };

  const go = useCallback((next: Step) => {
    setError(null);
    setStep(next);
  }, []);
  // Leaves `from` forward and records it as passed. Best effort: a save that fails only means the step shows
  // again when setup resumes. Saves run one after another, so the last list sent is the longest.
  const pass = useCallback((from: SetupStep, next: Step) => {
    go(next);
    const done = withStep(passedRef.current ?? [], from);
    passedRef.current = done;
    setPassed(done);
    if (!recordKnown.current) return;
    saving.current = saving.current.then(() => saveSetupSteps(done)).catch(() => undefined);
  }, [go]);

  // Categorized the same way the server's setup() will categorize it, so the
  // wizard never shows a green light for an origin the server then rejects.
  const originClass = classifyOrigin(origin);

  const createAccount = async (event: React.FormEvent) => {
    event.preventDefault();
    if (originClass === 'invalid') {
      setError(INVALID_ORIGIN_MESSAGE);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await completeSetup({
        setupCode,
        publicOrigin: origin,
        username,
        displayName: displayName || username,
        password,
        diaryEnabled,
      });
      // completeSetup issues a session; the rest of the wizard runs as
      // authenticated calls, with the explicitly saved Diary choice.
      setAccountCreated(true);
      setStep('provider');
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not create the account');
    } finally {
      setBusy(false);
    }
  };

  const finishPasskey = async () => {
    setBusy(true);
    setError(null);
    try {
      const challenge = await passkeyRegistrationOptions();
      const response = await startRegistration({ optionsJSON: challenge.options });
      await passkeyRegistrationVerify(challenge.challengeToken, response, 'Primary passkey');
      sessionStorage.setItem('cowork-new-account', '1');
      go('done');
    } catch {
      setError(
        isIpAddressHost(window.location.hostname)
          ? 'Passkeys need a real hostname — they cannot work from a bare IP address like this one. Skip this step and add a passkey later in Settings, once you reach noevia through a domain name.'
          : 'Passkey setup was cancelled or failed. You can add one later in Settings.',
      );
    } finally {
      setBusy(false);
    }
  };

  const finish = async (deferPasskey = false) => {
    setBusy(true);
    setError(null);
    try {
      await completeOnboarding();
      // #2581: "Set up later" on the passkey step is the choice #2457 remembers for 30 days in this browser; without it the next
      // password sign-in asks again. A session that cannot be read only means the step shows once more.
      if (deferPasskey) { const id = initialUser?.id ?? (await probeSession().catch(() => null))?.id; if (id) deferPasskeyStep(id); }
      sessionStorage.setItem('cowork-new-account', '1');
      onFinished();
    } catch {
      setError('Could not finish setup. Please retry; your settings have been saved.');
    } finally { setBusy(false); }
  };

  const progress = (
    <div className="wizard-progress" aria-label={`Step ${stepNumber} of ${visibleSteps.length}`}>
      {visibleSteps.map((s, i) => (
        <span
          key={s}
          className={`wizard-dot${s === step ? ' active' : ''}${i < stepNumber - 1 || (s !== step && stepDone(s)) ? ' done' : ''}`}
        />
      ))}
      <span className="wizard-step-label">
        {stepNumber} / {visibleSteps.length}
      </span>
    </div>
  );

  if (resolving) return <main className="auth-screen"><div className="auth-card" role="status"><h1>Opening noevia…</h1></div></main>;

  return (
    <main className="auth-screen">
      <section className="auth-card wizard-card">
        <div className="auth-mark" aria-hidden="true">n</div>
        <h1 ref={heading} tabIndex={-1}>{STEP_TITLES[step]}</h1>
        {progress}
        {accountCreated && <p>Saved account choices survive reload. Closing or signing out resumes these optional steps next time; finishing setup leaves later changes in Settings.</p>}

        {step === 'welcome' && <div>
          <p>Your own workspace for chat, projects and an optional private diary. Choose the essentials now; later steps can be skipped.</p>
          <button type="button" onClick={() => go('choice')}>Get started</button>
        </div>}
        {step === 'choice' && <div>
          <p>Your choice will be saved with the account. You can change it later in Settings.</p>
          <div style={{display:'grid',gap:12}}>
            <button type="button" className="modal-btn secondary" onClick={() => { setDiaryEnabled(true); go('account'); }}>Yes, I want a diary</button>
            <button type="button" className="modal-btn secondary" onClick={() => { setDiaryEnabled(false); go('account'); }}>Chat only</button>
          </div>
          <button type="button" className="modal-btn secondary" onClick={() => go('welcome')}>Back</button>
        </div>}

        {step === 'account' && (
          <form onSubmit={(e) => void createAccount(e)}>
            <p>Welcome to noevia. This walks through the essentials — every later step can be skipped and finished later in Settings.</p>
            <label htmlFor="wiz-code">One-time setup code</label>
            <input id="wiz-code" type="password" value={setupCode} onChange={(e) => setSetupCode(e.target.value)} required />
            <small>Find it in the container logs (<code>docker compose logs web</code>) — it is printed once at first start.</small>
            <label htmlFor="wiz-origin">Canonical URL of this deployment</label>
            <input id="wiz-origin" value={origin} onChange={(e) => setOrigin(e.target.value)} required />
            {originClass === 'public-https' && (
              <small>Recommended — passkeys and remote access will work here.</small>
            )}
            {originClass === 'loopback' && <small>This machine only — other devices cannot reach it.</small>}
            {originClass === 'private-lan-http' && <PrivateLanOriginNote isAdmin={mode !== 'invited'}/>}
            {originClass === 'invalid' && (
              <p className="auth-error" role="alert">{INVALID_ORIGIN_MESSAGE}</p>
            )}
            <label htmlFor="wiz-username">Username</label>
            <input id="wiz-username" autoComplete="username" value={username} onChange={(e) => setUsername(e.target.value)} required />
            <label htmlFor="wiz-display">Display name (optional)</label>
            <input id="wiz-display" autoComplete="name" value={displayName} onChange={(e) => setDisplayName(e.target.value)} />
            <label htmlFor="wiz-password">Password</label>
            <input id="wiz-password" type="password" minLength={12} maxLength={128} autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} required />
            <p>Diary: {diaryEnabled ? 'enabled' : 'off'}. <button type="button" className="popup-tab" disabled={busy} onClick={() => go('choice')}>Change choice</button></p>
            {error && <p className="auth-error" role="alert">{error}</p>}
            <button type="submit" disabled={busy || originClass === 'invalid'}>{busy ? 'Creating…' : 'Create account'}</button>
            <small>Passwords use Argon2id. Passkey private keys never leave your device.</small>
          </form>
        )}

        {step === 'provider' && (
          <div>
            <p>Connect a personal OpenAI-compatible provider, or skip to use an available deployment provider. Administrators manage shared providers and local models in Settings.</p>
            <ProviderForm
              autoFocus
              submitLabel="Connect provider"
              cancelLabel="Skip — set up later in Settings"
              onCancel={() => pass('provider', 'diary')}
              onConnected={() => pass('provider', 'diary')}
            />
            {error && <p className="auth-error" role="alert">{error}</p>}
          </div>
        )}

        {step === 'diary' && (
          <div aria-busy={busy}>
            {mode === 'invited' && <p>Your administrator manages shared models. You can use available models after setup, or add an approved personal provider in Settings → AI providers.</p>}
            <label className="auth-option">
              <input type="checkbox" checked={diaryEnabled} aria-disabled={busy} onChange={e => void saveDiaryChoice(e.target.checked)} />
              <span><strong>Enable the Diary add-on</strong><small>Saved for your account when changed. Turning it off keeps existing files.</small></span>
            </label>
            <fieldset disabled={busy} style={{ border: 0, padding: 0, margin: 0, minWidth: 0 }}>
              {diaryEnabled ? (
                <>
                  <StorageChoice onContinue={() => pass('diary', afterDiary)}/>
                </>
              ) : (
                <>
                  <p>The Diary add-on is currently disabled for your account.</p>
                  <button className="modal-btn primary" onClick={() => pass('diary', afterDiary)}>Continue</button>
                </>
              )}
            </fieldset>
            {error && <p className="auth-error" role="alert">{error}</p>}
          </div>
        )}

        {step === 'backup' && backup?.google && (
          <div>
            <p>Every night noevia makes an encrypted copy of everything on this server — accounts, projects, chats, settings and the Diary. Connect Google Drive so a copy also lives somewhere safe if this server fails. Google only ever sees scrambled files.</p>
            {backup.google.state === 'connected'
              ? <p role="status"><strong>Google Drive is connected{backup.google.email ? ` as ${backup.google.email}` : ''}.</strong> Copies run every night.</p>
              : <GoogleDriveConnect google={backup.google} onChange={loadBackup}/>}
            {backup.ready && <p className="gdrive-note">Also download your recovery key and keep it in a password manager: without it, no backup can be opened. <RecoveryKeyLink/></p>}
            <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 16 }}>
              {backup.google.state === 'connected'
                ? <button className="modal-btn primary" onClick={() => pass('backup', 'prefs')}>Continue</button>
                : <button className="modal-btn secondary" onClick={() => pass('backup', 'prefs')}>Skip — set up later in Settings</button>}
            </div>
          </div>
        )}

        {step === 'prefs' && (
          <div>
            <p>Theme changes apply immediately in this browser. Auto routing is saved only when you choose “Use these preferences”. Check your browser timezone below.</p>
            <label className="auth-option">
              <input type="radio" name="wiz-theme" checked={theme === 'system'} onChange={() => setTheme('system')} />
              <span><strong>Match this device</strong></span>
            </label>
            <label className="auth-option">
              <input type="radio" name="wiz-theme" checked={theme === 'light'} onChange={() => setTheme('light')} />
              <span><strong>Light theme</strong></span>
            </label>
            <label className="auth-option">
              <input type="radio" name="wiz-theme" checked={theme === 'dark'} onChange={() => setTheme('dark')} />
              <span><strong>Dark theme</strong></span>
            </label>
            <label className="auth-option">
              <input type="checkbox" checked={autoRouting} onChange={(e) => setAutoRouting(e.target.checked)} />
              <span>
                <strong>Use Auto Fast/Smart routing for new projects</strong>
                <small>Lets noevia pick a lighter or heavier model per message. Choose available models beside the composer’s Send button.</small>
              </span>
            </label>
            {mode !== 'invited' && <div style={{marginBlock:16}}><ReasoningControl global/><small>Changing the thinking default saves immediately for this deployment. Members inherit it unless a project overrides it.</small></div>}
            <label htmlFor="wiz-timezone">Your timezone</label>
            <input
              id="wiz-timezone"
              value={timezone}
              onChange={(e) => setTimezone(e.target.value)}
              aria-describedby="wiz-timezone-help"
              aria-invalid={!timezoneSetting}
              autoComplete="off"
              spellCheck={false}
            />
            <small id="wiz-timezone-help">
              Detected from your browser; confirm or enter an IANA name such as America/New_York.
              Diary entries use your browser clock. The server fallback timezone is shared by all users.
            </small>
            {timezoneSetting ? (
              <p>
                Give your server administrator this setting for the deployment’s <code>.env</code> file:
                {' '}<code>{timezoneSetting}</code>. Recreate the diary container to apply it.
                This wizard cannot change the container’s timezone.
              </p>
            ) : (
              <p className="auth-error" role="alert">Enter a valid IANA timezone, such as America/New_York or UTC.</p>
            )}
            {error && <p className="auth-error" role="alert">{error}</p>}
            <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
              <button className="modal-btn secondary" onClick={() => pass('prefs', 'passkey')}>Skip — set up later</button>
              <button className="modal-btn primary" disabled={!timezoneSetting} onClick={() => {
                void putRoutingDefault(autoRouting ? 'auto' : 'manual').catch(() => undefined); // changeable later in Models → Routing
                pass('prefs', 'passkey');
              }}>Use these preferences</button>
            </div>
          </div>
        )}

        {step === 'passkey' && (
          <div>
            <p>Passkeys are the recommended way to sign in using your device or a security key.</p>
            {error && <p className="auth-error" role="alert">{error}</p>}
            <div className="wizard-actions">
              <button type="button" disabled={busy} onClick={() => void finishPasskey()}>
                {busy ? 'Waiting for your device…' : 'Create a passkey'}
              </button>
              <button type="button" className="modal-btn secondary" disabled={busy} onClick={() => void finish(true)}>
                Set up later
              </button>
            </div>
            <small>You can add or remove passkeys in Settings → Security.</small>
          </div>
        )}

        {accountCreated && step !== 'done' && (
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, marginTop: 16 }}>
            {steps.indexOf(step) > 0 && <button type="button" className="modal-btn secondary" disabled={busy}
              onClick={() => go(steps[steps.indexOf(step) - 1])}>Back</button>}
            <button type="button" className="modal-btn secondary" disabled={busy} onClick={() => {
              setBusy(true);
              // The step just left is recorded first (waited for 3 s at most), so the next sign-in resumes after it.
              void Promise.race([saving.current, new Promise<void>((r) => { window.setTimeout(r, 3000); })]).then(() => logout()).then(() => window.location.reload()).catch(() => { setError('Could not sign out. Please retry.'); setBusy(false); });
            }}>Sign out — resume later</button>
          </div>
        )}

        {step === 'done' && (
          <div>
            <p>You're all set. You can finish configuration any time in Settings.</p>
            {error && <p className="auth-error" role="alert">{error}</p>}
            <button type="button" disabled={busy} onClick={() => void finish()}>
              Start using noevia
            </button>
          </div>
        )}
      </section>
    </main>
  );
}
