import { useCallback, useEffect, useReducer, useRef } from 'react';
import {
  parseAguiEvent,
  streamSseFrames,
  type AguiCustom,
  type AguiEvent,
  type AguiInterrupt,
  type AguiPausedResult,
  type AguiRunError,
  type AguiRunFinished,
  type AguiRunStarted,
  type AguiSpacePageSavedValue,
  type AguiTextMessageContent,
  type AguiThinkingTextMessageContent,
  type AguiToolCallArgs,
  type AguiToolCallResult,
  type AguiToolCallStart,
} from '../../shared/agui-sse';
import {
  cancelSpecialistRun,
  getSpecialistRun,
  openSpecialistRunEvents,
  resumeSpecialistInterrupt,
  SpecialistRunHttpError,
  startSpecialistRun,
} from '../../shared/specialist-runs-api';
import { pausedNoteText } from '../../shared/chat-labels';
import { useT as useSharedT } from '../../shared/i18n';
import type { ToolCallView } from '../../shared/types';

export type SpecialistRunStatus =
  | 'idle'
  | 'starting'
  | 'running'
  | 'stopping'
  | 'finished'
  | 'paused'
  | 'stopped'
  | 'error';

export interface SpecialistToolCall extends ToolCallView {
  toolCallId: string;
}

export interface SpecialistInterrupt {
  interruptId: string;
  toolCallId: string;
  toolCallName: string;
  reason: string;
  message?: string;
  submitting?: boolean;
  decision?: 'approved' | 'declined';
  conflict?: boolean;
  error?: string | null;
}

export interface SpecialistRunState {
  status: SpecialistRunStatus;
  runId: string | null;
  userMessage: string | null;
  text: string;
  thinking: string;
  thinkingActive: boolean;
  thinkingStartedAt: number | null;
  thinkingMs: number | undefined;
  toolCalls: SpecialistToolCall[];
  savedPages: AguiSpacePageSavedValue[];
  paused: AguiPausedResult | null;
  pendingInterrupts: SpecialistInterrupt[];
  interruptSupported: boolean;
  errorCode: string | null;
  errorMessage: string | null;
  reconnecting: boolean;
}

export const INITIAL_RUN_STATE: SpecialistRunState = {
  status: 'idle',
  runId: null,
  userMessage: null,
  text: '',
  thinking: '',
  thinkingActive: false,
  thinkingStartedAt: null,
  thinkingMs: undefined,
  toolCalls: [],
  savedPages: [],
  paused: null,
  pendingInterrupts: [],
  interruptSupported: true,
  errorCode: null,
  errorMessage: null,
  reconnecting: false,
};

type Action =
  | { type: 'start'; userMessage: string }
  | { type: 'started'; runId: string }
  | { type: 'reconnecting'; value: boolean }
  | { type: 'stopping' }
  | { type: 'event'; event: AguiEvent }
  | { type: 'fail'; code: string | null; message: string | null }
  | { type: 'interrupt_submitting'; interruptId: string }
  | { type: 'interrupt_decided'; interruptId: string; approved: boolean }
  | { type: 'interrupt_error'; interruptId: string; error: string | null }
  | { type: 'interrupt_conflict'; interruptId: string; runStatus?: string }
  | { type: 'interrupt_unsupported' };

function updateInterrupt(
  list: SpecialistInterrupt[],
  interruptId: string,
  updater: (p: SpecialistInterrupt) => SpecialistInterrupt,
): SpecialistInterrupt[] {
  let changed = false;
  const next = list.map((item) => {
    if (item.interruptId !== interruptId) return item;
    changed = true;
    return updater(item);
  });
  return changed ? next : list;
}

function terminalStatusFromRun(runStatus?: string): SpecialistRunStatus | undefined {
  if (runStatus === 'finished' || runStatus === 'completed') return 'finished';
  if (runStatus === 'paused') return 'paused';
  if (runStatus === 'cancelled' || runStatus === 'stopped') return 'stopped';
  if (runStatus === 'failed' || runStatus === 'error') return 'error';
  return undefined;
}

function updateToolCall(
  calls: SpecialistToolCall[],
  toolCallId: string,
  updater: (c: SpecialistToolCall) => SpecialistToolCall,
): SpecialistToolCall[] {
  let changed = false;
  const next = calls.map((c) => {
    if (c.toolCallId !== toolCallId) return c;
    changed = true;
    return updater(c);
  });
  return changed ? next : calls;
}

export function applyAguiEvent(state: SpecialistRunState, event: AguiEvent): SpecialistRunState {
  switch (event.type) {
    case 'RUN_STARTED': {
      const e = event as AguiRunStarted;
      return {
        ...state,
        status: state.status === 'stopping' ? 'stopping' : 'running',
        runId: typeof e.runId === 'string' && e.runId ? e.runId : state.runId,
        reconnecting: false,
      };
    }
    case 'TEXT_MESSAGE_CONTENT': {
      const e = event as AguiTextMessageContent;
      if (typeof e.delta !== 'string' || !e.delta) return state;
      return { ...state, text: state.text + e.delta, reconnecting: false };
    }
    case 'THINKING_START':
      return {
        ...state,
        thinkingActive: true,
        thinkingStartedAt: state.thinkingStartedAt ?? Date.now(),
        reconnecting: false,
      };
    case 'THINKING_TEXT_MESSAGE_CONTENT': {
      const e = event as AguiThinkingTextMessageContent;
      if (typeof e.delta !== 'string' || !e.delta) return state;
      return { ...state, thinking: state.thinking + e.delta, reconnecting: false };
    }
    case 'THINKING_END':
      return {
        ...state,
        thinkingActive: false,
        thinkingMs: state.thinkingStartedAt ? Math.max(1, Date.now() - state.thinkingStartedAt) : state.thinkingMs,
      };
    case 'TOOL_CALL_START': {
      const e = event as AguiToolCallStart;
      if (typeof e.toolCallId !== 'string' || typeof e.toolCallName !== 'string') return state;
      if (state.toolCalls.some((c) => c.toolCallId === e.toolCallId)) return state;
      return {
        ...state,
        reconnecting: false,
        toolCalls: [
          ...state.toolCalls,
          { toolCallId: e.toolCallId, name: e.toolCallName, args: '', status: 'running' },
        ],
      };
    }
    case 'TOOL_CALL_ARGS': {
      const e = event as AguiToolCallArgs;
      if (typeof e.toolCallId !== 'string' || typeof e.delta !== 'string') return state;
      return {
        ...state,
        toolCalls: updateToolCall(state.toolCalls, e.toolCallId, (c) => ({
          ...c,
          args: c.args + e.delta,
        })),
      };
    }
    case 'TOOL_CALL_RESULT': {
      const e = event as AguiToolCallResult;
      if (typeof e.toolCallId !== 'string') return state;
      return {
        ...state,
        toolCalls: updateToolCall(state.toolCalls, e.toolCallId, (c) => ({
          ...c,
          result: typeof e.content === 'string' ? e.content : String(e.content ?? ''),
          status: 'done',
        })),
        pendingInterrupts: state.pendingInterrupts.filter((p) => p.toolCallId !== e.toolCallId),
      };
    }
    case 'INTERRUPT': {
      const e = event as AguiInterrupt;
      if (typeof e.interruptId !== 'string' || !e.interruptId || typeof e.toolCallId !== 'string' || !e.toolCallId) return state;
      const mappedStatus: ToolCallView['status'] =
        e.reason === 'approval_pending' ? 'pending'
          : e.reason === 'declined' ? 'denied'
            : e.reason === 'not_run' ? 'stopped'
              : 'pending';
      const toolCalls = updateToolCall(state.toolCalls, e.toolCallId, (c) => ({
        ...c,
        status: mappedStatus,
      }));
      const pendingInterrupts =
        e.reason === 'approval_pending'
          ? (!state.pendingInterrupts.some((p) => p.interruptId === e.interruptId)
              ? [
                  ...state.pendingInterrupts,
                  {
                    interruptId: e.interruptId,
                    toolCallId: e.toolCallId,
                    toolCallName: typeof e.toolCallName === 'string' ? e.toolCallName : '',
                    reason: e.reason,
                    message: typeof e.message === 'string' ? e.message : undefined,
                  },
                ]
              : state.pendingInterrupts)
          : state.pendingInterrupts.filter((p) => p.toolCallId !== e.toolCallId);
      return { ...state, toolCalls, pendingInterrupts, reconnecting: false };
    }
    case 'CUSTOM': {
      const e = event as AguiCustom;
      if (e.name !== 'noevia.space_page_saved' || !e.value || typeof e.value !== 'object') return state;
      const v = e.value as Partial<AguiSpacePageSavedValue>;
      if (typeof v.pageId !== 'string' || typeof v.spaceId !== 'string') return state;
      if (state.savedPages.some((p) => p.pageId === v.pageId)) return state;
      return {
        ...state,
        savedPages: [
          ...state.savedPages,
          {
            pageId: v.pageId,
            spaceId: v.spaceId,
            title: typeof v.title === 'string' ? v.title : '',
            link: typeof v.link === 'string' ? v.link : '',
          },
        ],
      };
    }
    case 'RUN_FINISHED': {
      const e = event as AguiRunFinished;
      const stopped = Boolean(e.result?.stopped);
      const rawPaused = e.result?.paused;
      const paused: AguiPausedResult | null =
        rawPaused && typeof rawPaused === 'object' && typeof rawPaused.reason === 'string'
          ? {
              reason: rawPaused.reason,
              applied: typeof rawPaused.applied === 'number' && Number.isFinite(rawPaused.applied) ? rawPaused.applied : 0,
              ...(Array.isArray(rawPaused.declined) ? { declined: rawPaused.declined.filter((d): d is string => typeof d === 'string') } : {}),
            }
          : null;
      return {
        ...state,
        status: stopped ? 'stopped' : paused ? 'paused' : 'finished',
        paused,
        thinkingActive: false,
        reconnecting: false,
      };
    }
    case 'RUN_ERROR': {
      const e = event as AguiRunError;
      if (e.code === 'cancelled') {
        return {
          ...state,
          status: 'stopped',
          thinkingActive: false,
          reconnecting: false,
          errorCode: null,
          errorMessage: null,
          pendingInterrupts: [],
          toolCalls: state.toolCalls.map((c) =>
            c.status === 'running' || c.status === 'pending' ? { ...c, status: 'stopped' } : c,
          ),
        };
      }
      return {
        ...state,
        status: 'error',
        thinkingActive: false,
        reconnecting: false,
        errorCode: typeof e.code === 'string' ? e.code : null,
        errorMessage: typeof e.message === 'string' && e.message ? e.message : null,
        pendingInterrupts: [],
        toolCalls: state.toolCalls.map((c) =>
          c.status === 'running' || c.status === 'pending' ? { ...c, status: 'error' } : c,
        ),
      };
    }
    default:
      return state;
  }
}

function reducer(state: SpecialistRunState, action: Action): SpecialistRunState {
  switch (action.type) {
    case 'start':
      return { ...INITIAL_RUN_STATE, status: 'starting', userMessage: action.userMessage };
    case 'started':
      return { ...state, status: state.status === 'stopping' ? 'stopping' : 'running', runId: action.runId };
    case 'reconnecting':
      return { ...state, reconnecting: action.value };
    case 'stopping':
      return state.status === 'starting' || state.status === 'running'
        ? { ...state, status: 'stopping' }
        : state;
    case 'event':
      return applyAguiEvent(state, action.event);
    case 'fail':
      return {
        ...state,
        status: 'error',
        thinkingActive: false,
        reconnecting: false,
        errorCode: action.code,
        errorMessage: action.message,
      };
    case 'interrupt_submitting':
      return {
        ...state,
        pendingInterrupts: updateInterrupt(state.pendingInterrupts, action.interruptId, (item) => ({
          ...item,
          submitting: true,
          error: null,
        })),
      };
    case 'interrupt_decided':
      return {
        ...state,
        pendingInterrupts: updateInterrupt(state.pendingInterrupts, action.interruptId, (item) => ({
          ...item,
          submitting: false,
          decision: action.approved ? 'approved' : 'declined',
          error: null,
        })),
      };
    case 'interrupt_error':
      return {
        ...state,
        pendingInterrupts: updateInterrupt(state.pendingInterrupts, action.interruptId, (item) => ({
          ...item,
          submitting: false,
          error: action.error,
        })),
      };
    case 'interrupt_conflict': {
      const nextStatus = terminalStatusFromRun(action.runStatus);
      return {
        ...state,
        ...(nextStatus ? { status: nextStatus, thinkingActive: false, reconnecting: false } : {}),
        pendingInterrupts: updateInterrupt(state.pendingInterrupts, action.interruptId, (item) => ({
          ...item,
          submitting: false,
          conflict: true,
          error: null,
        })),
      };
    }
    case 'interrupt_unsupported':
      return {
        ...state,
        interruptSupported: false,
        pendingInterrupts: state.pendingInterrupts.map((item) => ({
          ...item,
          submitting: false,
          error: null,
        })),
      };
    default:
      return state;
  }
}

const BACKOFF_MS = [100, 250, 500, 1000] as const;

function delay(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    if (signal.aborted) { resolve(); return; }
    const timer = setTimeout(done, ms);
    function done() {
      clearTimeout(timer);
      signal.removeEventListener('abort', done);
      resolve();
    }
    signal.addEventListener('abort', done, { once: true });
  });
}

export function useSpecialistRun(specialistId: string) {
  const sharedT = useSharedT();
  const [state, dispatch] = useReducer(reducer, INITIAL_RUN_STATE);
  const abortRef = useRef<AbortController | null>(null);
  const runIdRef = useRef<string | null>(null);
  const stateRunIdRef = useRef<string | null>(null);
  const stopRequestedRef = useRef(false);
  const pendingInterruptsRef = useRef<SpecialistInterrupt[]>(state.pendingInterrupts);
  const interruptSupportedRef = useRef<boolean>(state.interruptSupported);
  const inFlightInterruptsRef = useRef<Set<string>>(new Set());
  stateRunIdRef.current = state.runId;
  pendingInterruptsRef.current = state.pendingInterrupts;
  interruptSupportedRef.current = state.interruptSupported;

  useEffect(() => () => {
    abortRef.current?.abort();
    inFlightInterruptsRef.current.clear();
    runIdRef.current = null;
    stateRunIdRef.current = null;
    pendingInterruptsRef.current = [];
  }, [specialistId]);

  const start = useCallback(async (message: string, opts?: { chatId?: string | null }) => {
    abortRef.current?.abort();
    const ac = new AbortController();
    abortRef.current = ac;
    runIdRef.current = null;
    stateRunIdRef.current = null;
    pendingInterruptsRef.current = [];
    inFlightInterruptsRef.current.clear();
    stopRequestedRef.current = false;
    interruptSupportedRef.current = true;
    dispatch({ type: 'start', userMessage: message });

    let runId = '';
    try {
      const started = await startSpecialistRun(
        specialistId,
        { message, ...(opts?.chatId ? { chatId: opts.chatId } : {}) },
        ac.signal,
      );
      if (ac.signal.aborted) return;
      runId = started.runId;
      runIdRef.current = runId;
      dispatch({ type: 'started', runId });
      if (stopRequestedRef.current) {
        void cancelSpecialistRun(specialistId, runId).catch(() => {});
      }
    } catch (err) {
      if (ac.signal.aborted) return;
      const code = err instanceof SpecialistRunHttpError ? (err.code ?? null) : null;
      const msg = err instanceof Error ? err.message : null;
      dispatch({ type: 'fail', code, message: msg });
      return;
    }

    const seenIds = new Set<string>();
    let lastEventId: string | null = null;
    let terminal = false;
    let reconnects = 0;

    while (!ac.signal.aborted && !terminal) {
      try {
        const res = await openSpecialistRunEvents(specialistId, runId, {
          lastEventId,
          signal: ac.signal,
        });
        if (ac.signal.aborted) break;
        dispatch({ type: 'reconnecting', value: false });
        await streamSseFrames(
          res.body!,
          (frame) => {
            if (ac.signal.aborted) return;
            if (frame.id) {
              if (seenIds.has(frame.id)) return;
              seenIds.add(frame.id);
              lastEventId = frame.id;
            }
            const ev = parseAguiEvent(frame);
            if (!ev) return;
            if (ev.type === 'RUN_FINISHED' || ev.type === 'RUN_ERROR') {
              terminal = true;
              runIdRef.current = null;
            }
            dispatch({ type: 'event', event: ev });
          },
          ac.signal,
        );
        if (ac.signal.aborted || terminal) break;
      } catch (err) {
        if (ac.signal.aborted || terminal) break;
        if (err instanceof SpecialistRunHttpError && [400, 401, 403, 404, 409].includes(err.status)) {
          runIdRef.current = null;
          dispatch({ type: 'fail', code: err.code ?? null, message: err.message });
          return;
        }
      }

      if (reconnects >= BACKOFF_MS.length) {
        runIdRef.current = null;
        dispatch({ type: 'fail', code: 'connection_lost', message: null });
        return;
      }
      dispatch({ type: 'reconnecting', value: true });
      await delay(BACKOFF_MS[reconnects], ac.signal);
      reconnects += 1;
    }
  }, [specialistId]);

  const stop = useCallback(async () => {
    stopRequestedRef.current = true;
    dispatch({ type: 'stopping' });
    const runId = runIdRef.current;
    if (!runId) return;
    try {
      await cancelSpecialistRun(specialistId, runId);
    } catch {
      // If cancel fails (e.g. already terminal), the stream will resolve or fail on its own.
    }
  }, [specialistId]);

  const respondInterrupt = useCallback(async (interruptId: string, approved: boolean, answer?: unknown) => {
    if (!interruptId || inFlightInterruptsRef.current.has(interruptId)) {
      return;
    }
    const runId = runIdRef.current ?? stateRunIdRef.current;
    const interrupt = pendingInterruptsRef.current.find((item) => item.interruptId === interruptId);
    if (
      !runId ||
      !interrupt ||
      !interrupt.toolCallId ||
      interrupt.submitting ||
      interrupt.decision ||
      interrupt.conflict ||
      !interruptSupportedRef.current
    ) {
      return;
    }
    inFlightInterruptsRef.current.add(interruptId);
    const signal = abortRef.current?.signal;
    dispatch({ type: 'interrupt_submitting', interruptId });
    try {
      await resumeSpecialistInterrupt(
        specialistId,
        runId,
        { interruptId, toolCallId: interrupt.toolCallId, approved, answer },
        signal,
      );
      if (signal?.aborted) return;
      dispatch({ type: 'interrupt_decided', interruptId, approved });
    } catch (err) {
      if (signal?.aborted) return;
      if (
        err instanceof SpecialistRunHttpError &&
        (err.status === 404 || err.status === 405 || (err.status === 503 && err.code !== 'busy'))
      ) {
        interruptSupportedRef.current = false;
        dispatch({ type: 'interrupt_unsupported' });
        return;
      }
      if (err instanceof SpecialistRunHttpError && err.status === 409) {
        let runStatus: string | undefined;
        try {
          const refreshed = await getSpecialistRun(specialistId, runId, signal);
          runStatus = refreshed.run.status;
        } catch {
          // Run lookup is best-effort when resolving a 409 conflict.
        }
        if (signal?.aborted) return;
        const isTerminal = Boolean(terminalStatusFromRun(runStatus));
        if (isTerminal) {
          runIdRef.current = null;
        }
        dispatch({ type: 'interrupt_conflict', interruptId, runStatus });
        if (isTerminal) {
          abortRef.current?.abort();
        }
        return;
      }
      const message = err instanceof SpecialistRunHttpError && err.message ? err.message : '';
      dispatch({ type: 'interrupt_error', interruptId, error: message });
    } finally {
      inFlightInterruptsRef.current.delete(interruptId);
    }
  }, [specialistId]);

  const isActive = state.status === 'starting' || state.status === 'running' || state.status === 'stopping';
  const pausedNote = state.status === 'paused' && state.paused
    ? pausedNoteText(sharedT, state.paused as Parameters<typeof pausedNoteText>[1])
    : null;

  return {
    ...state,
    isActive,
    pausedNote,
    start,
    stop,
    respondInterrupt,
  };
}
