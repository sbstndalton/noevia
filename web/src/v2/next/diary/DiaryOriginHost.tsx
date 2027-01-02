// Separate-origin Diary iframe host (Option A).
// When POST /api/diary/handover returns 404 (Option A OFF), renders same-origin children verbatim.
// Never places handoverUrl or its fragment ticket in React state, storage, DOM attributes, or logs.
import { useCallback, useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { mfaLogin, passwordLogin } from '../../../shared/api';
import { plainError } from '../../lib/errors';
import { currentPasskeySupport } from '../../lib/get-in-model';
import { signInWithPasskey } from '../../data/passkeys';
import { SessionContext } from '../../data/session';
import {
  isDiaryVaultOriginContext,
  mintDiaryHandover,
  type MintDiaryHandoverOptions,
} from '../../data/diary-handover';
import { useT } from '../../i18n';
import '../../i18n/auth';
import '../../i18n/common';
import '../../i18n/mfa';
import '../../i18n/nextDiary';
import '../../i18n/shell';
import './diary-next.css';

export interface DiaryOriginHostProps {
  children: ReactNode;
  targetPath?: string;
  mintImpl?: (options?: MintDiaryHandoverOptions) => ReturnType<typeof mintDiaryHandover>;
}

type HostPhase =
  | 'checking'
  | 'disabled'
  | 'ready'
  | 'step_up_required'
  | 'diary_disabled'
  | 'rate_limited'
  | 'unauthorized'
  | 'error';

export function DiaryOriginHost({
  children,
  targetPath = '/diary',
  mintImpl = mintDiaryHandover,
}: DiaryOriginHostProps) {
  const alreadyVault = isDiaryVaultOriginContext();
  const t = useT();
  const username = useContext(SessionContext)?.user?.username ?? '';
  const [phase, setPhase] = useState<HostPhase>(alreadyVault ? 'disabled' : 'checking');
  const [attempt, setAttempt] = useState(0);
  const [reauthBusy, setReauthBusy] = useState(false);
  const [reauthError, setReauthError] = useState('');
  const [showPassword, setShowPassword] = useState(() => currentPasskeySupport() !== 'ok');
  const [password, setPassword] = useState('');
  const [mfaToken, setMfaToken] = useState<string | null>(null);
  const [mfaCode, setMfaCode] = useState('');

  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const pendingUrlRef = useRef<string | null>(null);
  const appliedSeqRef = useRef<number>(-1);
  const mintSeqRef = useRef(0);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      pendingUrlRef.current = null;
      if (iframeRef.current) {
        iframeRef.current.src = 'about:blank';
      }
    };
  }, []);

  useEffect(() => {
    if (alreadyVault) {
      setPhase('disabled');
      return undefined;
    }

    const seq = ++mintSeqRef.current;
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    pendingUrlRef.current = null;
    appliedSeqRef.current = -1;
    setPhase('checking');

    void (async () => {
      const result = await mintImpl({ targetPath, signal: controller?.signal });
      if (!mountedRef.current || controller?.signal.aborted || seq !== mintSeqRef.current) return;

      if (result.kind === 'ready') {
        pendingUrlRef.current = result.handoverUrl;
        setPhase('ready');
        return;
      }
      if (result.kind === 'error' && result.reason === 'aborted') return;
      setPhase(result.kind);
    })();

    return () => {
      controller?.abort();
    };
  }, [alreadyVault, attempt, mintImpl, targetPath]);

  // Imperatively assign iframe.src once from ref so the ticket never enters React state or DOM attrs.
  useEffect(() => {
    if (phase !== 'ready') {
      pendingUrlRef.current = null;
      return;
    }
    const frame = iframeRef.current;
    const url = pendingUrlRef.current;
    const seq = mintSeqRef.current;
    if (!frame || !url || appliedSeqRef.current === seq) return;
    appliedSeqRef.current = seq;
    frame.src = url;
    pendingUrlRef.current = null;
  }, [phase]);

  const retryMint = useCallback(() => {
    setReauthError('');
    setPassword('');
    setMfaToken(null);
    setMfaCode('');
    setAttempt((n) => n + 1);
  }, []);

  const handlePasskeyReauth = useCallback(async () => {
    if (!username) {
      setReauthError(t('auth.session.signInAgain'));
      return;
    }
    setReauthBusy(true);
    setReauthError('');
    try {
      await signInWithPasskey(username);
      if (!mountedRef.current) return;
      retryMint();
    } catch (err) {
      if (!mountedRef.current) return;
      setReauthError(plainError(err, t('auth.session.passkeyFailed')));
    } finally {
      if (mountedRef.current) setReauthBusy(false);
    }
  }, [retryMint, t, username]);

  const handlePasswordReauth = useCallback(async (e: FormEvent) => {
    e.preventDefault();
    if (!username) {
      setReauthError(t('auth.session.signInAgain'));
      return;
    }
    if (!password) {
      setReauthError(t('auth.enterPassword'));
      return;
    }
    setReauthBusy(true);
    setReauthError('');
    const submitted = password;
    setPassword('');
    try {
      const res = await passwordLogin(username, submitted);
      if (!mountedRef.current) return;
      if ('mfaRequired' in res) {
        setMfaToken(res.mfaToken);
        setMfaCode('');
        return;
      }
      retryMint();
    } catch (err) {
      if (!mountedRef.current) return;
      setReauthError(plainError(err, t('auth.session.signInFailed')));
    } finally {
      if (mountedRef.current) setReauthBusy(false);
    }
  }, [password, retryMint, t, username]);

  const handleMfaReauth = useCallback(async (e: FormEvent) => {
    e.preventDefault();
    if (!mfaToken) return;
    if (!mfaCode.trim()) {
      setReauthError(t('mfa.badCode'));
      return;
    }
    setReauthBusy(true);
    setReauthError('');
    const code = mfaCode.trim();
    setMfaCode('');
    try {
      await mfaLogin(mfaToken, code);
      if (!mountedRef.current) return;
      retryMint();
    } catch (err) {
      if (!mountedRef.current) return;
      if ((err as { status?: number }).status === 401) {
        setMfaToken(null);
        setReauthError(t('mfa.signin.expired'));
      } else {
        setReauthError(plainError(err, t('mfa.badCode')));
      }
    } finally {
      if (mountedRef.current) setReauthBusy(false);
    }
  }, [mfaCode, mfaToken, retryMint, t]);

  if (alreadyVault || phase === 'disabled') {
    return <>{children}</>;
  }

  if (phase === 'ready') {
    return (
      <div className="nd-origin-host">
        <iframe
          ref={iframeRef}
          className="diary-origin-frame"
          title={t('shell.nav.diary')}
          referrerPolicy="no-referrer"
        />
      </div>
    );
  }

  if (phase === 'checking') {
    return (
      <div className="nd-origin-status" role="status">
        <p className="nd-origin-note">{t('nextDiary.vault.opening')}</p>
      </div>
    );
  }

  if (phase === 'step_up_required') {
    const canPasskey = currentPasskeySupport() === 'ok';
    return (
      <div className="nd-origin-status">
        <div className="nd-origin-card">
          <h1 className="nd-origin-heading">{t('nextDiary.vault.stepUpTitle')}</h1>
          <p className="nd-origin-note">{t('nextDiary.vault.stepUpBody')}</p>
          {reauthError && <p role="alert" className="nd-origin-error">{reauthError}</p>}
          {mfaToken ? (
            <form className="nd-origin-form" onSubmit={(e) => void handleMfaReauth(e)}>
              <label className="nd-origin-label" htmlFor="diary-stepup-mfa">{t('nextDiary.vault.codeLabel')}</label>
              <input
                id="diary-stepup-mfa"
                className="nd-origin-input"
                type="text"
                inputMode="numeric"
                autoComplete="one-time-code"
                value={mfaCode}
                onChange={(e) => setMfaCode(e.target.value)}
                disabled={reauthBusy}
              />
              <button type="submit" className="nd-origin-btn nd-origin-btn-main" disabled={reauthBusy}>
                {reauthBusy ? t('nextDiary.vault.verifying') : t('nextDiary.vault.continue')}
              </button>
              <button
                type="button"
                className="nd-origin-btn"
                disabled={reauthBusy}
                onClick={() => { setMfaToken(null); setMfaCode(''); setReauthError(''); }}
              >
                {t('common.back')}
              </button>
            </form>
          ) : showPassword || !canPasskey ? (
            <form className="nd-origin-form" onSubmit={(e) => void handlePasswordReauth(e)}>
              <label className="nd-origin-label" htmlFor="diary-stepup-password">{t('auth.password')}</label>
              <input
                id="diary-stepup-password"
                className="nd-origin-input"
                type="password"
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                disabled={reauthBusy}
              />
              <button type="submit" className="nd-origin-btn nd-origin-btn-main" disabled={reauthBusy}>
                {reauthBusy ? t('nextDiary.vault.confirming') : t('nextDiary.vault.confirmPassword')}
              </button>
              {canPasskey && (
                <button
                  type="button"
                  className="nd-origin-btn"
                  disabled={reauthBusy}
                  onClick={() => { setShowPassword(false); setPassword(''); setReauthError(''); }}
                >
                  {t('auth.usePasskeyInstead')}
                </button>
              )}
            </form>
          ) : (
            <div className="nd-origin-form">
              <button
                type="button"
                className="nd-origin-btn nd-origin-btn-main"
                disabled={reauthBusy}
                onClick={() => void handlePasskeyReauth()}
              >
                {reauthBusy ? t('auth.waitingDevice') : t('auth.passkeyButton')}
              </button>
              <button
                type="button"
                className="nd-origin-btn"
                disabled={reauthBusy}
                onClick={() => { setShowPassword(true); setReauthError(''); }}
              >
                {t('auth.usePasswordInstead')}
              </button>
            </div>
          )}
        </div>
      </div>
    );
  }

  if (phase === 'diary_disabled') {
    return (
      <div className="nd-origin-status" role="status">
        <div className="nd-origin-card">
          <h1 className="nd-origin-heading">{t('nextDiary.vault.disabledTitle')}</h1>
          <p className="nd-origin-note">{t('nextDiary.vault.disabledBody')}</p>
        </div>
      </div>
    );
  }

  if (phase === 'rate_limited') {
    return (
      <div className="nd-origin-status" role="alert">
        <div className="nd-origin-card">
          <h1 className="nd-origin-heading">{t('nextDiary.vault.rateLimitedTitle')}</h1>
          <p className="nd-origin-note">{t('nextDiary.vault.rateLimitedBody')}</p>
          <button type="button" className="nd-origin-btn nd-origin-btn-main" onClick={retryMint}>
            {t('common.tryAgain')}
          </button>
        </div>
      </div>
    );
  }

  if (phase === 'unauthorized') {
    return (
      <div className="nd-origin-status" role="alert">
        <div className="nd-origin-card">
          <h1 className="nd-origin-heading">{t('nextDiary.vault.sessionExpiredTitle')}</h1>
          <p className="nd-origin-note">{t('nextDiary.vault.sessionExpiredBody')}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="nd-origin-status" role="alert">
      <div className="nd-origin-card">
        <h1 className="nd-origin-heading">{t('nextDiary.vault.errorTitle')}</h1>
        <p className="nd-origin-note">{t('nextDiary.vault.errorBody')}</p>
        <button type="button" className="nd-origin-btn nd-origin-btn-main" onClick={retryMint}>
          {t('common.tryAgain')}
        </button>
      </div>
    </div>
  );
}
