// Option B `/next` 1-hop top-level handover (OFF by default behind GET /api/t3/status -> topLevel: true).
// Hard Diary / Noevia-exclusive Settings / locked-Novie Tasks walls: makes zero network requests and never navigates.
import { useEffect, useRef, useState } from 'react';
import { useHerAt } from '../data/novie-mood';
import { useT } from '../i18n';
import '../i18n/next';
import {
  T3_STATUS_ENDPOINT,
  isNextTopLevelHandoverBlocked,
  mapNextHashToT3TopLevelTarget,
  parseT3TopLevelStatus,
  requestT3Handover,
} from './menu/code/t3-bridge';
import './next-top-level-handover.css';

export interface NextTopLevelHandoverProps {
  surface: string;
  onNavigate?: (handoverUrl: string) => void;
}

type HandoverPhase = 'idle' | 'handing-over' | 'error';

/** Performs a single fail-closed 1-hop top-level handover when `/api/t3/status` opts into `topLevel: true`. */
export function NextTopLevelHandover({ surface, onNavigate }: NextTopLevelHandoverProps) {
  const t = useT();
  const herAt = useHerAt();
  const [hash, setHash] = useState<string>(() => (typeof window !== 'undefined' ? window.location.hash : ''));
  const [phase, setPhase] = useState<HandoverPhase>('idle');
  const [retryNonce, setRetryNonce] = useState(0);
  const surfaceRef = useRef(surface);
  const herAtRef = useRef(herAt);
  const onNavigateRef = useRef(onNavigate);
  const abortRef = useRef<AbortController | null>(null);
  const startedRef = useRef(false);

  surfaceRef.current = surface;
  herAtRef.current = herAt;
  onNavigateRef.current = onNavigate;

  const blocked = isNextTopLevelHandoverBlocked({ surface, hash, herAt });

  // Track live hash changes and abort immediately if navigating onto Diary, Noevia-exclusive Settings, or locked Novie Tasks.
  useEffect(() => {
    const syncAndMaybeCancel = () => {
      const nextHash = typeof window !== 'undefined' ? window.location.hash : '';
      setHash(nextHash);
      if (isNextTopLevelHandoverBlocked({ surface: surfaceRef.current, hash: nextHash, herAt: herAtRef.current })) {
        abortRef.current?.abort();
        abortRef.current = null;
        setPhase('idle');
      }
    };
    syncAndMaybeCancel();
    if (typeof window === 'undefined') return undefined;
    window.addEventListener('hashchange', syncAndMaybeCancel);
    return () => window.removeEventListener('hashchange', syncAndMaybeCancel);
  }, [surface, herAt]);

  // Run once when entering an eligible view, and again only when the user explicitly clicks Retry.
  useEffect(() => {
    const isLiveBlocked = () => isNextTopLevelHandoverBlocked({
      surface: surfaceRef.current,
      hash: typeof window !== 'undefined' ? window.location.hash : hash,
      herAt: herAtRef.current,
    });
    if (blocked || isLiveBlocked()) {
      abortRef.current?.abort();
      abortRef.current = null;
      setPhase('idle');
      return undefined;
    }
    if (retryNonce === 0 && startedRef.current) return undefined;
    startedRef.current = true;

    const startHash = typeof window !== 'undefined' ? window.location.hash : hash;
    let alive = true;
    let completed = false;
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    abortRef.current = controller;

    const isCancelled = () => !alive || controller?.signal.aborted === true || isLiveBlocked();

    (async () => {
      let statusBody: unknown;
      try {
        const res = await fetch(T3_STATUS_ENDPOINT, {
          credentials: 'same-origin',
          cache: 'no-store',
          headers: { Accept: 'application/json' },
          signal: controller?.signal,
        });
        if (isCancelled()) return;
        if (!res.ok) {
          completed = true;
          setPhase('idle');
          return;
        }
        statusBody = await res.json();
      } catch {
        if (!isCancelled()) {
          completed = true;
          setPhase('idle');
        }
        return;
      }

      if (isCancelled()) return;
      const topLevel = parseT3TopLevelStatus(statusBody);
      if (!topLevel) {
        completed = true;
        setPhase('idle');
        return;
      }

      const targetPath = mapNextHashToT3TopLevelTarget(topLevel.basePath, startHash);
      if (isCancelled()) return;
      if (!targetPath) {
        completed = true;
        setPhase('idle');
        return;
      }

      setPhase('handing-over');

      const result = await requestT3Handover({
        handoverPath: topLevel.handoverPath,
        expectedOrigin: topLevel.origin,
        basePath: topLevel.basePath,
        targetPath,
        signal: controller?.signal,
      });

      if (isCancelled()) return;
      if (!result.ok) {
        completed = true;
        setPhase('error');
        return;
      }

      completed = true;
      const navigate = onNavigateRef.current;
      if (navigate) {
        navigate(result.handoverUrl);
      } else if (typeof window !== 'undefined') {
        window.location.replace(result.handoverUrl);
      }
    })();

    return () => {
      alive = false;
      if (!completed) startedRef.current = false;
      controller?.abort();
      if (abortRef.current === controller) abortRef.current = null;
    };
  }, [blocked, retryNonce]);

  if (blocked || phase === 'idle') return null;

  if (phase === 'handing-over') {
    return (
      <div
        className="nx-toplevel-handover"
        role="status"
        aria-live="polite"
        data-next-toplevel-handover="handing-over"
      >
        <div className="nx-toplevel-handover-card">
          <p className="nx-toplevel-handover-title">{t('next.handover.opening')}</p>
        </div>
      </div>
    );
  }

  return (
    <div
      className="nx-toplevel-handover"
      role="alert"
      data-next-toplevel-handover="error"
    >
      <div className="nx-toplevel-handover-card">
        <p className="nx-toplevel-handover-title">{t('next.handover.error')}</p>
        <button
          type="button"
          className="nx-toplevel-handover-retry"
          data-next-toplevel-handover-retry=""
          onClick={() => setRetryNonce((n) => n + 1)}
        >
          {t('next.handover.retry')}
        </button>
      </div>
    </div>
  );
}
