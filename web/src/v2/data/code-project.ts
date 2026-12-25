import { useCallback, useContext, useEffect, useRef, useState } from 'react';
import { cancelTask, decideTask, fetchCode, fetchTask, startInFolder, startTask, type CodeState, type CodeTask, type StartTask, type UnreadableTask } from '../../shared/code/api';
import { isDecisionStale } from '../../shared/code/decision-guard';
import { AGAIN, useActivePoll, useVisibleInterval } from '../lib/poll';
import { cancelFailed, codePaused, isActiveCode, isPausedRefusal, readFailed, staleDecision, startFailure } from '../lib/code-tab-model';
import { plainError } from '../lib/errors';
import { answerRefused } from '../lib/task-model';
import { HeldHash } from '../shell/routes';
import { ownFolder } from './code-import';
import { refreshCodeTasks } from './code-tasks';

export type Decision = 'approve' | 'approve_all' | 'deny';
export interface CodeProject {
  /** Null until the project has answered once. */
  state: CodeState | null;
  /** The project could not be read at all: not there, not this person's, no answer, or the Diary is locked. */
  missing: 'gone' | 'failed' | 'paused' | null;
  /** The task of a page that belongs to no project: one in a folder of his own, read by its own address. `closed`: a file in that folder is protected now, and the
   *  server says nothing more of it. */
  alone: { task: CodeTask | UnreadableTask | null; missing: CodeProject['missing'] | 'closed' };
  error: string;
  /** What is being sent right now ('start', 'decide:<task>', 'cancel:<task>'), or empty. */
  busy: string;
  /** The server refused a read, a start or an answer because the account is locked after a Diary read. Novie's Diary switch says nothing about it: his own
   *  tasks run while she may read (rs diary_lock_jobs.rs). */
  paused: boolean;
  load: () => Promise<void>;
  /** What was said about the last thing he pressed goes: a question says it now. */
  quiet: () => void;
  start: (body: StartTask) => Promise<string | null>;
  /** The server's code for why it did not take the answer; empty when it did, or has none. */
  decide: (task: CodeTask, decision: Decision, approvalId: string) => Promise<string>;
  stop: (task: CodeTask) => void;
}

const NONE: { id: string } & CodeProject['alone'] = { id: '', task: null, missing: null };

/** One project's code: what a task there may use, its tasks, and the four things a person can do. The same requests, rules and words as the project's
 *  Code page had: a click answers the card that was on screen, one thing is sent at a time, every failure is a fixed sentence. `aloneId`: the task of a page without a project; the project
 *  is then only where the next one would be listed. */
export function useCodeProject(projectId: string, canAct: boolean, aloneId = ''): CodeProject {
  const [read, setRead] = useState<{ id: string; state: CodeState | null; missing: CodeProject['missing'] }>({ id: '', state: null, missing: null });
  const [aloneRead, setAlone] = useState(NONE);
  const [readError, setReadError] = useState('');
  const [aloneError, setAloneError] = useState('');
  const [actionError, setActionError] = useState('');
  const [busy, setBusy] = useState('');
  const [paused, setPaused] = useState(false);
  const mine = read.id === projectId ? read : { id: projectId, state: null, missing: null };
  // What an answer that comes back late is held against: the project on screen now, and the newest tasks.
  const alone = aloneRead.id === aloneId ? aloneRead : NONE;
  const tasks = [...(mine.state?.tasks ?? []), ...(alone.task ? [alone.task] : [])];
  const now = useRef({ projectId, aloneId, state: mine.state, alone, tasks });
  now.current = { projectId, aloneId, state: mine.state, alone, tasks };
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  const here = useCallback(() => live.current && now.current.projectId === projectId && now.current.aloneId === aloneId, [projectId, aloneId]);

  const loadProject = useCallback(async () => {
    if (!projectId) return;
    try {
      const state = await fetchCode(projectId);
      // A read that works says that the pause is over, and what was said because of it goes too.
      if (here()) { setRead({ id: projectId, state, missing: null }); setReadError(''); setPaused(false); setActionError((e) => (e === codePaused() ? '' : e)); }
    } catch (e) {
      if (!here()) return;
      if (isPausedRefusal(e)) { setPaused(true); if (!now.current.state) setRead({ id: projectId, state: null, missing: 'paused' }); return; }
      const gone = [403, 404].includes((e as { status?: number }).status ?? 0);
      if (now.current.state) { if (canAct || !gone) setReadError(readFailed()); } else setRead({ id: projectId, state: null, missing: gone ? 'gone' : 'failed' });
    }
  }, [projectId, canAct, here]);
  const loadAlone = useCallback(async () => {
    if (!aloneId) return;
    const is = (missing: CodeProject['alone']['missing'], task: CodeProject['alone']['task'] = null) => { setAlone({ id: aloneId, task, missing }); setAloneError(''); };
    try {
      const task = await fetchTask(null, aloneId);
      if (here()) is(null, task);
    } catch (e) {
      if (!here()) return;
      const { status, code } = e as { status?: number; code?: string };
      if (isPausedRefusal(e)) { setPaused(true); if (!now.current.alone.task) is('paused'); return; }
      // Of a folder that is closed or gone nothing stays on the page.
      if (code === 'protected') is('closed');
      else if (status === 403 || status === 404) is('gone');
      else if (now.current.alone.task) setAloneError(readFailed());
      else is('failed');
    }
  }, [aloneId, here]);
  const load = useCallback(async () => { await Promise.all([loadProject(), loadAlone()]); }, [loadProject, loadAlone]);
  useEffect(() => { setReadError(''); setAloneError(''); setActionError(''); setBusy(''); void load(); }, [load]);
  const running = tasks.some(isActiveCode);
  useActivePoll(running, load, tasks.some((x) => x.status === 'waiting_approval'));
  useVisibleInterval(paused && !running, load, AGAIN.ms);
  // Coming back to the page (another tab, or Settings, where an assistant may have been set up meanwhile) reads it once; while something runs the poll does.
  const under = useContext(HeldHash) !== null;
  const wasUnder = useRef(false);
  useEffect(() => { if (wasUnder.current && !under) void load(); wasUnder.current = under; }, [under, load]);
  useEffect(() => {
    if (running) return undefined;
    const back = () => { if (document.visibilityState === 'visible') void load(); };
    document.addEventListener('visibilitychange', back);
    return () => document.removeEventListener('visibilitychange', back);
  }, [running, load]);
  // The menu follows a task that ended or asks while its page is open.
  const states = tasks.map((x) => x.status).join();
  const known = useRef('');
  useEffect(() => { if (known.current && states && known.current !== states) void refreshCodeTasks(); known.current = states; }, [states]);

  const scopeOf = (task: CodeTask) => (task.id === aloneId ? null : projectId);
  const act = async <T,>(label: string, work: () => Promise<T>, words: (e: unknown) => string): Promise<T | null> => {
    if (busy || !canAct) return null;
    setBusy(label); setActionError('');
    try {
      const done = await work();
      if (here()) { setPaused(false); await load(); }
      void refreshCodeTasks();
      return done;
    } catch (e) {
      if (here()) {
        if ((e as { status?: number }).status === 409) await load();
        if (isPausedRefusal(e)) setPaused(true);
        setActionError(isPausedRefusal(e) ? (label === 'start' ? '' : codePaused()) : words(e));
      }
      return null;
    } finally { if (here()) setBusy(''); }
  };
  return {
    state: mine.state, missing: mine.missing, alone, error: actionError || readError || aloneError, busy, paused, load, quiet: () => setActionError(''),
    start: async (body) => (await act('start', () => (ownFolder(body.repository) ? startInFolder(body) : startTask(projectId, body)), startFailure))?.taskId ?? null,
    decide: async (task, decision, approvalId) => {
      // The click carries the card that was on screen; if the task has moved on to another question, refresh instead of answering the wrong one.
      if (!canAct) return '';
      const current = now.current.tasks.find((x) => x.id === task.id)?.approval?.id;
      if (isDecisionStale(current, approvalId)) { setActionError(staleDecision()); void load(); return ''; }
      let code = '';
      await act(`decide:${task.id}`, () => decideTask(scopeOf(task), task.id, approvalId, decision), (e) => { code = (e as { code?: string }).code ?? ''; return answerRefused(e, task.id === aloneId); });
      return code;
    },
    stop: (task) => void act(`cancel:${task.id}`, () => cancelTask(scopeOf(task), task.id), (e) => plainError(e, cancelFailed())),
  };
}
