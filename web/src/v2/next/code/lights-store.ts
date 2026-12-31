// Shared store and polling controller for Code thread lights.
// Off unless /api/features advertises flags.codeLights === true and a bare https continue.origin.
// Clears immediately on account switch, 401, flag off, or unreachable errors (never invents stale lights).
import { useSyncExternalStore } from 'react';
import { apiFetch } from '../../../shared/api';
import { FEATURES_CHANGED, fetchContinueOrigin, fetchFeatureFlags } from '../../../shared/features/api';
import {
  CODE_LIGHTS_PATH,
  CODE_LIGHTS_RETURN_COOLDOWN_MS,
  CODE_LIGHTS_TIMEOUT_MS,
  EMPTY_CODE_LIGHTS,
  isCodeLightsCapabilityOn,
  nextCodePollDelayMs,
  parseCodeLightsResponse,
  shouldPollCodeLights,
  toDotsCodeLights,
  type CodeLightsSnapshot,
} from './lights';

let current: CodeLightsSnapshot = EMPTY_CODE_LIGHTS;
const listeners = new Set<() => void>();
let activeController: CodeLightsController | null = null;

function notify(): void {
  for (const tell of listeners) tell();
}

export function setCodeLightsSnapshot(next: CodeLightsSnapshot): void {
  current = next;
  notify();
}

export function resetCodeLights(): void {
  current = EMPTY_CODE_LIGHTS;
  notify();
}

export const getCodeLightsSnapshot = (): CodeLightsSnapshot => current;

const subscribe = (tell: () => void) => {
  listeners.add(tell);
  return () => { listeners.delete(tell); };
};

export const useCodeLights = (): CodeLightsSnapshot =>
  useSyncExternalStore(subscribe, getCodeLightsSnapshot, () => EMPTY_CODE_LIGHTS);

export function setCodeSearchOpen(open: boolean): void {
  activeController?.setSearchOpen(open);
}

export function retryCodeLights(): void {
  activeController?.retry();
}

export interface CodeLightsControllerDeps {
  loadCapability?: () => Promise<{ on: boolean; origin: string }>;
  fetchLights?: (signal: AbortSignal) => Promise<Response>;
  now?: () => number;
  isVisible?: () => boolean;
  setTimer?: (fn: () => void, ms: number) => ReturnType<typeof globalThis.setTimeout>;
  clearTimer?: (id: ReturnType<typeof globalThis.setTimeout>) => void;
  events?: Pick<Window, 'addEventListener' | 'removeEventListener'>;
  docEvents?: Pick<Document, 'addEventListener' | 'removeEventListener'>;
}

export interface CodeLightsController {
  stop: () => void;
  retry: () => void;
  setSearchOpen: (open: boolean) => void;
  setOnDiary: (onDiary: boolean) => void;
}

async function defaultLoadCapability(): Promise<{ on: boolean; origin: string }> {
  const [flags, origin] = await Promise.all([fetchFeatureFlags(), fetchContinueOrigin()]);
  return isCodeLightsCapabilityOn({ flags, continue: { origin } });
}

function defaultFetchLights(signal: AbortSignal): Promise<Response> {
  return apiFetch(CODE_LIGHTS_PATH, { method: 'GET', cache: 'no-store', signal });
}

export function startCodeLightsController(
  initialOnDiary: boolean,
  deps: CodeLightsControllerDeps = {},
): CodeLightsController {
  const loadCapability = deps.loadCapability ?? defaultLoadCapability;
  const fetchLights = deps.fetchLights ?? defaultFetchLights;
  const now = deps.now ?? Date.now;
  const isVisible = deps.isVisible ?? (() => (typeof document === 'undefined' ? true : document.visibilityState !== 'hidden'));
  const setTimer = deps.setTimer ?? ((fn, ms) => globalThis.setTimeout(fn, ms));
  const clearTimer = deps.clearTimer ?? ((id) => globalThis.clearTimeout(id));
  const win = deps.events ?? (typeof window !== 'undefined' ? window : undefined);
  const doc = deps.docEvents ?? (typeof document !== 'undefined' ? document : undefined);

  let stopped = false;
  let enabled = false;
  let origin = '';
  let onDiary = initialOnDiary;
  let searchOpen = false;
  let failures = 0;
  let seq = 0;
  let timer: ReturnType<typeof globalThis.setTimeout> | null = null;
  let inflight: AbortController | null = null;
  let lastAttemptAt = 0;

  const cancelTimer = () => {
    if (timer !== null) {
      clearTimer(timer);
      timer = null;
    }
  };

  const abortInflight = () => {
    if (inflight) {
      inflight.abort();
      inflight = null;
    }
  };

  const schedule = () => {
    cancelTimer();
    if (stopped || !shouldPollCodeLights({ enabled, visible: isVisible(), onDiary })) return;
    const ms = nextCodePollDelayMs({
      status: current.status,
      threads: current.threads,
      searchOpen,
      failures,
    });
    timer = setTimer(() => {
      timer = null;
      void poll();
    }, ms);
  };

  const markError = () => {
    failures += 1;
    lastAttemptAt = now();
    setCodeLightsSnapshot({
      status: 'error',
      enabled: true,
      origin,
      environmentId: '',
      threads: [],
      lights: [],
      error: true,
      lastAttemptAt,
    });
  };

  const poll = async (force = false) => {
    if (stopped || !shouldPollCodeLights({ enabled, visible: isVisible(), onDiary })) return;
    if (!force && lastAttemptAt > 0 && now() - lastAttemptAt < CODE_LIGHTS_RETURN_COOLDOWN_MS && current.status !== 'loading') {
      schedule();
      return;
    }
    cancelTimer();
    abortInflight();
    const mine = (seq += 1);
    const ac = new AbortController();
    inflight = ac;
    const timeoutId = setTimer(() => ac.abort(), CODE_LIGHTS_TIMEOUT_MS);
    lastAttemptAt = now();
    try {
      const res = await fetchLights(ac.signal);
      if (stopped || mine !== seq) return;
      if (res.status === 401) {
        failures = 0;
        enabled = false;
        origin = '';
        resetCodeLights();
        return;
      }
      if (!res.ok) {
        markError();
        schedule();
        return;
      }
      const parsed = parseCodeLightsResponse(await res.json());
      if (stopped || mine !== seq) return;
      failures = 0;
      setCodeLightsSnapshot({
        status: 'ready',
        enabled: true,
        origin,
        environmentId: parsed.environmentId,
        threads: parsed.threads,
        lights: toDotsCodeLights(parsed.threads),
        error: false,
        lastAttemptAt,
      });
      schedule();
    } catch {
      if (stopped || mine !== seq) return;
      markError();
      schedule();
    } finally {
      clearTimer(timeoutId);
      if (inflight === ac) inflight = null;
    }
  };

  const refreshCapability = async () => {
    const mine = (seq += 1);
    cancelTimer();
    abortInflight();
    try {
      const cap = await loadCapability();
      if (stopped || mine !== seq) return;
      if (!cap.on || !cap.origin) {
        enabled = false;
        origin = '';
        failures = 0;
        resetCodeLights();
        return;
      }
      enabled = true;
      origin = cap.origin;
      if (shouldPollCodeLights({ enabled, visible: isVisible(), onDiary })) {
        setCodeLightsSnapshot({
          status: 'loading',
          enabled: true,
          origin,
          environmentId: '',
          threads: [],
          lights: [],
          error: false,
          lastAttemptAt: 0,
        });
        await poll(true);
      }
    } catch {
      if (stopped || mine !== seq) return;
      enabled = false;
      origin = '';
      failures = 0;
      resetCodeLights();
    }
  };

  const onVisibility = () => {
    if (stopped) return;
    if (!isVisible()) {
      cancelTimer();
      abortInflight();
      return;
    }
    if (shouldPollCodeLights({ enabled, visible: true, onDiary })) {
      void poll(false);
    }
  };

  const onUnauthorized = () => {
    if (stopped) return;
    seq += 1;
    cancelTimer();
    abortInflight();
    enabled = false;
    origin = '';
    failures = 0;
    resetCodeLights();
  };

  const onFeaturesChanged = () => {
    if (stopped) return;
    void refreshCapability();
  };

  const controller: CodeLightsController = {
    stop() {
      if (stopped) return;
      stopped = true;
      seq += 1;
      cancelTimer();
      abortInflight();
      win?.removeEventListener('noevia:unauthorized', onUnauthorized);
      win?.removeEventListener(FEATURES_CHANGED, onFeaturesChanged);
      doc?.removeEventListener('visibilitychange', onVisibility);
      if (activeController === controller) activeController = null;
      resetCodeLights();
    },
    retry() {
      if (stopped || !enabled) return;
      failures = 0;
      void poll(true);
    },
    setSearchOpen(open: boolean) {
      if (stopped || searchOpen === open) return;
      searchOpen = open;
      if (shouldPollCodeLights({ enabled, visible: isVisible(), onDiary })) {
        schedule();
      }
    },
    setOnDiary(next: boolean) {
      if (stopped || onDiary === next) return;
      onDiary = next;
      if (onDiary) {
        seq += 1;
        cancelTimer();
        abortInflight();
      } else if (shouldPollCodeLights({ enabled, visible: isVisible(), onDiary: false })) {
        void poll(false);
      }
    },
  };

  activeController = controller;
  win?.addEventListener('noevia:unauthorized', onUnauthorized);
  win?.addEventListener(FEATURES_CHANGED, onFeaturesChanged);
  doc?.addEventListener('visibilitychange', onVisibility);
  void refreshCapability();
  return controller;
}
