// Mount and Search UI components for Code thread lights.
// Words live in i18n/nextMenu/* (all 9 locales); controls are mapped in qa/ui-map/ui-map.json.
import { useEffect, useMemo, useRef, useState } from 'react';
import { showDirectionControls } from '../../../shared/visible-controls';
import { useT } from '../../i18n';
import '../../i18n/nextMenu';
import { useHash, useSurface } from '../../shell/routes';
import {
  codeThreadHref,
  findCodeThreads,
  isDiaryRoute,
  mergeDotsLights,
  type CodeThreadState,
  type DotsLightItem,
} from './lights';
import {
  retryCodeLights,
  setCodeSearchOpen,
  startCodeLightsController,
  useCodeLights,
  type CodeLightsController,
} from './lights-store';

const DEFAULT_MAX_HITS = 8;
const MORE_STEP = 50;
const STATE_KEY: Record<CodeThreadState, 'nextMenu.search.codeNeeds' | 'nextMenu.search.codeWorking' | 'nextMenu.search.codeReady'> = {
  needs: 'nextMenu.search.codeNeeds',
  working: 'nextMenu.search.codeWorking',
  ready: 'nextMenu.search.codeReady',
};

/**
 * Headless companion to KeepsLights. Starts polling only when the server advertises flags.codeLights
 * and a valid bare https continue.origin. Never polls on the Diary; clears on account switch or unmount.
 */
export function KeepsCodeLights({ userId }: { userId: string }) {
  const surface = useSurface();
  const hash = useHash();
  const onDiary = isDiaryRoute(surface, hash);
  const controllerRef = useRef<CodeLightsController | null>(null);
  const initialDiaryRef = useRef(onDiary);
  initialDiaryRef.current = onDiary;

  useEffect(() => {
    const ctrl = startCodeLightsController(initialDiaryRef.current);
    controllerRef.current = ctrl;
    return () => {
      controllerRef.current = null;
      ctrl.stop();
    };
  }, [userId]);

  useEffect(() => {
    controllerRef.current?.setOnDiary(onDiary);
  }, [onDiary]);

  return null;
}

/**
 * Combines Novie task lights with Code lights for SkyBehind.tsx.
 * When the flag is off, not ready, or there are no Code lights, returns exact inputs unchanged.
 * Always returns [] on the Diary moon picture.
 */
export function useSkyWithCodeLights(
  picture: string,
  taskLights: readonly DotsLightItem[],
  known: boolean,
  allowCodeWake: boolean = false,
): { tasks: readonly DotsLightItem[]; known: boolean } {
  const code = useCodeLights();
  return useMemo(() => {
    if (!code.enabled || code.status !== 'ready') return { tasks: taskLights, known };
    if (picture === 'moon') return { tasks: [], known };
    if (code.lights.length === 0) return { tasks: taskLights, known };
    // #7: when her task state is unknown (locked/unreachable), omit her stale lights instead of presenting them as current.
    const baseLights = known ? taskLights : [];
    return { tasks: mergeDotsLights(picture, baseLights, code.lights), known: allowCodeWake ? true : known };
  }, [picture, taskLights, known, allowCodeWake, code.enabled, code.status, code.lights]);
}

/** Reports matching Code thread count and loading state so Search never says "nothing" above live Code hits or while loading. */
export function useCodeSearchStatus(query: string): { count: number; loading: boolean; error: boolean } {
  const t = useT();
  const code = useCodeLights();
  return useMemo(() => {
    if (!code.enabled || code.status === 'off') return { count: 0, loading: false, error: false };
    if (code.error || code.status === 'error') return { count: 0, loading: false, error: true };
    if (code.status !== 'ready') return { count: 0, loading: true, error: false };
    return { count: findCodeThreads(code.threads, query, t.locale).length, loading: false, error: false };
  }, [code.enabled, code.status, code.error, code.threads, query, t.locale]);
}

/**
 * Search results group for Code threads.
 * Off when the server hasn't enabled flags.codeLights. Shows an honest unreachable notice on error
 * and never invents rows or lights. Pressing a row opens that thread in the Code room.
 */
export function CodeThreadsSearchGroup({ query, max = DEFAULT_MAX_HITS }: { query: string; max?: number }) {
  const t = useT();
  const code = useCodeLights();
  const [extra, setExtra] = useState<{ query: string; count: number }>({ query: '', count: 0 });

  useEffect(() => {
    setCodeSearchOpen(true);
    return () => setCodeSearchOpen(false);
  }, []);

  const matches = useMemo(() => {
    if (!code.enabled || code.status !== 'ready') return [];
    return findCodeThreads(code.threads, query, t.locale);
  }, [code.enabled, code.status, code.threads, query, t.locale]);

  if (!code.enabled || code.status === 'off') return null;

  if (code.error || code.status === 'error') {
    return (
      <div className="nx-unknown" role="alert" data-next-code-lights-error="">
        <p className="nx-row-title m-0">{t('nextMenu.search.groupCode')}</p>
        <p className="nx-row-meta m-0">{t('nextMenu.search.failedCode')}</p>
        <div className="nx-actions">
          <button type="button" className="nx-btn" data-next-code-lights-retry="" onClick={retryCodeLights}>
            {t('nextMenu.search.retry')}
          </button>
        </div>
      </div>
    );
  }

  if (code.status !== 'ready' || matches.length === 0) return null;

  const shown = max + (extra.query === query ? extra.count : 0);
  const visible = matches.slice(0, shown);
  const remaining = matches.length - visible.length;

  return (
    <div role="group" aria-label={t('nextMenu.search.groupCode')} data-next-code-lights-group="">
      <div className="nx-heading">{t('nextMenu.search.groupCode')}</div>
      <div className="nx-group">
        {visible.map((thread) => {
          const href = codeThreadHref(code.origin, code.environmentId, thread.id);
          if (!href) return null;
          return (
            <a
              key={thread.id}
              href={href}
              className="nx-row"
              data-next-code-light-hit={thread.id}
            >
              <span className="nx-mark" data-state={thread.state} aria-hidden />
              <b className="nx-row-title" dir="auto">{showDirectionControls(thread.title)}</b>
              <small className="nx-row-meta">{t('nextMenu.search.kindCode')} · {t(STATE_KEY[thread.state])}</small>
            </a>
          );
        })}
        {remaining > 0 && (
          <button
            type="button"
            className="nx-row"
            data-next-code-lights-more=""
            onClick={() => setExtra((prev) => ({ query, count: (prev.query === query ? prev.count : 0) + MORE_STEP }))}
          >
            <span className="nx-mark" aria-hidden />
            <b className="nx-row-title">{t.plural('nextMenu.search.moreCode', remaining)}</b>
            <small className="nx-row-meta">{t('nextMenu.search.groupCode')}</small>
          </button>
        )}
      </div>
    </div>
  );
}
