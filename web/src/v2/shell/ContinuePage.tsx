import { useCallback, useEffect, useRef, useState } from 'react';
import '../i18n/auth';
import { useT } from '../i18n';
import { NoeviaMark } from '../components/NoeviaMark';
import { Button, buttonVariants } from '../components/ui/button';
import { askTicket, postTicket, startAddress, type Outcome } from '../lib/continue-model';
import { StartupMark } from './StartupMark';

// #/continue replaces the app (main.tsx) behind the sign-in: "Opening…" for a moment, then the browser is somewhere else. When it does not get there, one plain
// sentence and one link, which only somebody signed in ever sees. Nothing here tries again by itself.

type Stopped = Exclude<Outcome, { kind: 'ticket' | 'closed' }>;
const WORDS = {
  none: ['auth.continue.once', 'auth.continue.again'],
  late: ['auth.continue.late', 'auth.continue.again'],
  failed: ['auth.continue.failed', 'auth.continue.retry'],
} as const;

export function ContinuePage() {
  const t = useT();
  const [stopped, setStopped] = useState<Stopped | null>(null);
  const here = useRef(false);
  const begun = useRef(false);
  const takeBack = useRef<(() => void) | null>(null);

  const go = useCallback(async () => {
    setStopped(null);
    const out = await askTicket();
    // Signed out while the answer was on its way: nothing goes anywhere.
    if (!here.current) return;
    // Nothing is named for this account: then there is no such page, and Noevia opens as it does for any address it
    // does not know (watchContinue loads it).
    if (out.kind === 'closed') { window.location.replace('#/chat'); return; }
    if (out.kind !== 'ticket') { setStopped(out); return; }
    const { origin, ticket } = out;
    const stop = (kind: 'failed' | 'none') => { takeBack.current?.(); takeBack.current = null; setStopped({ kind, origin }); };
    const undo = postTicket(document, origin, ticket, () => stop('failed'));
    // The browser may keep this page as it is and show it again on Back: without the ticket, and saying so.
    const shown = (e: PageTransitionEvent) => { if (e.persisted) stop('none'); };
    window.addEventListener('pageshow', shown);
    takeBack.current = () => { undo(); window.removeEventListener('pageshow', shown); };
  }, []);

  useEffect(() => {
    here.current = true;
    if (!begun.current) { begun.current = true; void go(); }
    return () => { here.current = false; takeBack.current?.(); takeBack.current = null; };
  }, [go]);

  if (!t.ready) return <StartupMark />;
  const link = stopped && 'origin' in stopped ? WORDS[stopped.kind] : null;
  return (
    <div className="flex h-dvh-shell items-center justify-center bg-bg px-4 text-fg" data-continue={stopped?.kind ?? 'opening'}>
      {!stopped ? (
        <p role="status" className="flex flex-col items-center gap-3 text-sm text-fg-muted"><NoeviaMark className="size-9 text-fg nv-mark-pulse" />{t('auth.continue.opening')}</p>
      ) : (
        <section className="flex w-full max-w-sm flex-col gap-4 rounded-xl bg-surface p-6 shadow-raised">
          <div className="flex items-center gap-2">
            <NoeviaMark className="size-7 shrink-0 text-fg" />
            <p role="alert">{t(link ? link[0] : 'auth.continue.failed')}</p>
          </div>
          {link && 'origin' in stopped && <a className={buttonVariants({ variant: 'outline' })} href={startAddress(stopped.origin)}>{t(link[1])}</a>}
          {stopped.kind === 'unread' && <Button type="button" variant="outline" onClick={() => void go()}>{t('auth.continue.retry')}</Button>}
        </section>
      )}
    </div>
  );
}
