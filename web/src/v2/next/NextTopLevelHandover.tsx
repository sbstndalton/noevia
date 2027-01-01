// Option B `/next` 1-hop top-level handover (OFF by default behind GET /api/t3/status -> topLevel: true).
// Hard Diary wall: when on Diary (by prop or live hash), makes zero network requests and never navigates.
import { useEffect, useRef, useState } from 'react';
import { useT } from '../i18n';
import '../i18n/next';
import {
  T3_STATUS_ENDPOINT,
  isOnDiaryOrForbiddenHash,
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
  const [phase, setPhase] = useState<HandoverPhase>('idle');
  const [retryNonce, setRetryNonce] = useState(0);
  const surfaceRef = useRef(surface);
  const onNavigateRef = useRef(onNavigate);
  const abortRef = useRef<AbortController | null>(null);
  const startedRef = useRef(false);
  const initialHashRef = useRef<string | null>(null);

  surfaceRef.current = surface;
  onNavigateRef.current = onNavigate;

  if (initialHashRef.current === null && typeof window !== 'undefined') {
    initialHashRef.current = window.location.hash;
  }

  const onDiary = surface === 'diary' || isOnDiaryOrForbiddenHash();

  // If the user switches onto Diary at any time, abort in-flight work and clear any overlay immediately.
  useEffect(() => {
    const cancelIfDiary = () => {
      if (surfaceRef.current === 'diary' || isOnDiaryOrForbiddenHash()) {
        abortRef.current?.abort();
        abortRef.current = null;
        setPhase('idle');
      }
    };
    cancelIfDiary();
    if (typeof window === 'undefined') return undefined;
    window.addEventListener('hashchange', cancelIfDiary);
    return () => window.removeEventListener('hashchange', cancelIfDiary);
  }, [surface]);

  // Run once on initial non-Diary mount, and again only when the user explicitly clicks Retry.
  useEffect(() => {
    if (surfaceRef.current === 'diary' || isOnDiaryOrForbiddenHash()) return undefined;
    if (retryNonce === 0 && startedRef.current) return undefined;
    startedRef.current = true;

    let alive = true;
    const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
    abortRef.current = controller;

    const isCancelled = () => !alive || controller?.signal.aborted === true || surfaceRef.current === 'diary' || isOnDiaryOrForbiddenHash();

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
          setPhase('idle');
          return;
        }
        statusBody = await res.json();
      } catch {
        if (!isCancelled()) setPhase('idle');
        return;
      }

      if (isCancelled()) return;
      const topLevel = parseT3TopLevelStatus(statusBody);
      if (!topLevel) {
        setPhase('idle');
        return;
      }

      const currentHash = initialHashRef.current ?? (typeof window !== 'undefined' ? window.location.hash : '');
      const targetPath = mapNextHashToT3TopLevelTarget(topLevel.basePath, currentHash);
      if (!targetPath || isCancelled()) {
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
        setPhase('error');
        return;
      }

      const navigate = onNavigateRef.current;
      if (navigate) {
        navigate(result.handoverUrl);
      } else if (typeof window !== 'undefined') {
        window.location.replace(result.handoverUrl);
      }
    })();

    return () => {
      alive = false;
      controller?.abort();
      if (abortRef.current === controller) abortRef.current = null;
    };
  }, [retryNonce]);

  if (onDiary || phase === 'idle') return null;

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
