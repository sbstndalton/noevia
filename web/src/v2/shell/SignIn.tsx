import { useState } from 'react';
import { NoeviaMark } from '../components/NoeviaMark';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';

/** Password sign-in for the v2 preview. Passkeys, setup and invitations open the classic page. */
export function SignIn({ onSubmit, error, checking }: { onSubmit: (username: string, password: string) => Promise<void>; error?: string; checking: boolean }) {
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  if (checking) {
    return <div className="flex h-dvh-shell items-center justify-center bg-bg text-fg"><NoeviaMark className="size-9 animate-pulse text-fg" /></div>;
  }
  return (
    <div className="flex h-dvh-shell items-center justify-center bg-bg px-4 text-fg">
      <form
        className="flex w-full max-w-sm flex-col gap-4 rounded-xl bg-surface p-6 shadow-raised"
        onSubmit={async (e) => {
          e.preventDefault();
          if (!username.trim() || !password) return;
          setBusy(true);
          try { await onSubmit(username.trim(), password); } finally { setBusy(false); setPassword(''); }
        }}
      >
        <div className="flex items-center gap-2">
          <NoeviaMark className="size-7 text-fg" />
          <h1 className="font-display text-xl">Sign in to Noevia</h1>
        </div>
        <label className="flex flex-col gap-1.5 text-sm">
          <span className="text-fg-muted">Username</span>
          <Input autoComplete="username" autoCapitalize="none" autoCorrect="off" spellCheck={false} value={username} onChange={(e) => setUsername(e.target.value)} autoFocus />
        </label>
        <label className="flex flex-col gap-1.5 text-sm">
          <span className="text-fg-muted">Password</span>
          <Input type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        {error && <p role="alert" className="text-sm text-danger">{error}</p>}
        <Button type="submit" variant="brand" disabled={busy || !username.trim() || !password}>{busy ? 'Signing in…' : 'Sign in'}</Button>
        <a href="/" className="text-center text-xs text-fg-subtle hover:text-fg">Use a passkey, set up or accept an invitation on the classic page</a>
      </form>
    </div>
  );
}
