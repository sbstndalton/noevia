import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react';
import { logout, passwordLogin, probeSession, type AuthUser } from '../../api';

// Phase 2: the real account. The same session cookie and endpoints the legacy client uses
// (GET /api/auth/session, POST /api/auth/login/password, POST /api/auth/logout), so signing in on
// either UI signs in both. Passkeys, first-run setup and invitations stay on the legacy page for now.

interface SessionState {
  user: AuthUser;
  signOut: () => Promise<void>;
}

/** Exported for tests, which render a screen with a pinned account. */
export const SessionContext = createContext<SessionState | null>(null);

export function useSession(): SessionState {
  const ctx = useContext(SessionContext);
  if (!ctx) throw new Error('useSession must be used inside <SessionGate>');
  return ctx;
}

type Phase = { kind: 'checking' } | { kind: 'signed-out'; error?: string } | { kind: 'signed-in'; user: AuthUser };

export function SessionGate({ signIn, children }: {
  signIn: (props: { onSubmit: (username: string, password: string) => Promise<void>; error?: string; checking: boolean }) => ReactNode;
  children: ReactNode;
}) {
  const [phase, setPhase] = useState<Phase>({ kind: 'checking' });

  useEffect(() => {
    let live = true;
    probeSession()
      .then((user) => { if (live) setPhase(user ? { kind: 'signed-in', user } : { kind: 'signed-out' }); })
      .catch(() => { if (live) setPhase({ kind: 'signed-out', error: 'Cannot reach Noevia. Check your connection and reload.' }); });
    // apiFetch raises this on any 401: the session ended (signed out elsewhere, expired).
    const dropped = () => setPhase({ kind: 'signed-out', error: 'Your session ended. Sign in again.' });
    window.addEventListener('cowork:unauthorized', dropped);
    return () => { live = false; window.removeEventListener('cowork:unauthorized', dropped); };
  }, []);

  const onSubmit = useCallback(async (username: string, password: string) => {
    try {
      const { user } = await passwordLogin(username, password);
      setPhase({ kind: 'signed-in', user });
    } catch (e) {
      setPhase({ kind: 'signed-out', error: e instanceof Error ? e.message : 'Sign-in failed.' });
    }
  }, []);

  const signOut = useCallback(async () => {
    try { await logout(); } finally { setPhase({ kind: 'signed-out' }); }
  }, []);

  if (phase.kind !== 'signed-in') {
    return <>{signIn({ onSubmit, error: phase.kind === 'signed-out' ? phase.error : undefined, checking: phase.kind === 'checking' })}</>;
  }
  return <SessionContext.Provider value={{ user: phase.user, signOut }}>{children}</SessionContext.Provider>;
}
