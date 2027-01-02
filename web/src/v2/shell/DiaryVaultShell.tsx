// Minimal Diary-origin vault shell mounted ONLY when running in isDiaryVaultOriginContext().
// Never calls /api/auth/session or /api/profile (blocked with 404 on diary_origin).
import { useCallback, useEffect, useMemo, useState } from 'react';
import { lockDiaryVault } from '../data/diary-handover';
import { SessionContext } from '../data/session';
import { NextDiary } from '../next/diary';
import '../next/diary/diary-next.css';
import { useIsMobile, useIsTablet } from '../lib/use-mobile';
import { DEFAULT_LAYOUT } from './layout-model';
import { ShellContext, type ShellState } from './shell-context';
import type { AuthUser } from '../../shared/api';
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/nextDiary';

type VaultPhase = 'checking' | 'open' | 'locked' | 'error';

const VAULT_PROBE_ENDPOINT = '/api/diary/source';

const VAULT_PLACEHOLDER_USER: AuthUser = {
  id: 'diary-vault',
  username: '',
  displayName: 'Diary',
  role: 'member',
  disabled: false,
  diaryEnabled: true,
};

export function DiaryVaultShell() {
  const t = useT();
  const isMobile = useIsMobile();
  const isTablet = useIsTablet();
  const [phase, setPhase] = useState<VaultPhase>('checking');
  const [locking, setLocking] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [inspectorOpen, setInspectorOpen] = useState(false);

  useEffect(() => {
    let alive = true;
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    setPhase('checking');

    void (async () => {
      try {
        const res = await fetch(VAULT_PROBE_ENDPOINT, {
          method: 'GET',
          credentials: 'same-origin',
          cache: 'no-store',
          headers: { Accept: 'application/json' },
          signal: controller?.signal,
        });
        if (!alive || controller?.signal.aborted) return;
        if (res.status === 401) {
          setPhase('locked');
          return;
        }
        setPhase(res.ok ? 'open' : 'error');
      } catch {
        if (!alive || controller?.signal.aborted) return;
        setPhase('error');
      }
    })();

    const onUnauthorized = () => {
      if (alive) setPhase('locked');
    };
    window.addEventListener('noevia:unauthorized', onUnauthorized);

    return () => {
      alive = false;
      controller?.abort();
      window.removeEventListener('noevia:unauthorized', onUnauthorized);
    };
  }, [attempt]);

  const handleLock = useCallback(async () => {
    setLocking(true);
    try {
      await lockDiaryVault();
    } finally {
      setLocking(false);
      setPhase('locked');
    }
  }, []);

  const sessionValue = useMemo(
    () => ({
      user: VAULT_PLACEHOLDER_USER,
      signOut: handleLock,
      setDiaryEnabled: () => undefined,
    }),
    [handleLock],
  );

  const shellValue = useMemo<ShellState>(
    () => ({
      isMobile,
      isTablet,
      inspectorOpen,
      setInspectorOpen,
      openSettings: () => undefined,
      layout: DEFAULT_LAYOUT,
      setLayout: () => undefined,
    }),
    [inspectorOpen, isMobile, isTablet],
  );

  if (phase === 'checking') {
    return (
      <div className="nd-origin-status" role="status">
        <p className="nd-origin-note">{t('nextDiary.vault.opening')}</p>
      </div>
    );
  }

  if (phase === 'locked') {
    return (
      <div className="nd-origin-status" role="status">
        <div className="nd-origin-card">
          <h1 className="nd-origin-heading">{t('nextDiary.vault.lockedTitle')}</h1>
          <p className="nd-origin-note">{t('nextDiary.vault.lockedBody')}</p>
        </div>
      </div>
    );
  }

  if (phase === 'error') {
    return (
      <div className="nd-origin-status" role="alert">
        <div className="nd-origin-card">
          <h1 className="nd-origin-heading">{t('nextDiary.vault.unreachableTitle')}</h1>
          <p className="nd-origin-note">{t('nextDiary.vault.errorBody')}</p>
          <button type="button" className="nd-origin-btn nd-origin-btn-main" onClick={() => setAttempt((n) => n + 1)}>
            {t('common.tryAgain')}
          </button>
        </div>
      </div>
    );
  }

  return (
    <SessionContext.Provider value={sessionValue}>
      <ShellContext.Provider value={shellValue}>
        <div className="nd-vault-shell">
          <div className="nd-vault-bar">
            {typeof __NOEVIA_RELEASE__ !== 'undefined' && __NOEVIA_RELEASE__ ? (
              <span data-noevia-release="" className="nd-release-tag">{__NOEVIA_RELEASE__}</span>
            ) : (
              <span />
            )}
            <button
              type="button"
              className="nd-origin-btn"
              disabled={locking}
              onClick={() => void handleLock()}
            >
              {locking ? t('nextDiary.vault.locking') : t('nextDiary.vault.lock')}
            </button>
          </div>
          <div className="nd-vault-body">
            <NextDiary />
          </div>
        </div>
      </ShellContext.Provider>
    </SessionContext.Provider>
  );
}
