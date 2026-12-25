import { useCallback, useContext, useEffect, useRef, useState } from 'react';
import { fetchTask, isUnreadableTask, queueCall, type CodeState, type CodeTask, type QueueView, type QueuedMessage, type StartTask } from '../../shared/code/api';
import { queueRefused } from '../lib/code-queue-words';
import { useVisibleInterval } from '../lib/poll';
import { CODE_DRAFT } from './code-draft';
import { dropOut, keepOut, outWords, outbox } from './code-outbox';
import { readDraft } from '../../shared/chat-drafts';
import { refreshCodeTasks } from './code-tasks';
import { SessionContext } from './session';
import '../i18n/projects';
import { t } from '../i18n';

const NONE: QueueView = { held: null, messages: [] };
export const WATCH = { ms: 4000 };
const codeOf = (e: unknown): string => (e as { code?: string } | null)?.code ?? '';

export interface CodeQueue {
  /** The server lets messages wait, for this task. */
  on: boolean;
  view: QueueView;
  /** Words the server took once and that are now in no task and in no queue. */
  lost: { id: string; text: string }[];
  busy: boolean; error: string; note: string;
  add: (how: 'add' | 'now', body: StartTask) => Promise<boolean>;
  change: (m: QueuedMessage, text: string) => Promise<boolean>;
  takeBack: (m: QueuedMessage) => Promise<void>;
  move: (m: QueuedMessage, to: number) => Promise<void>;
  goOn: (fresh: boolean) => Promise<void>;
  putBack: (id: string) => void; forget: (id: string) => void;
}

/** His messages that wait behind a task. They wait on the server; the page shows them, and changes them only through it. */
export function useCodeQueue(projectId: string, task: CodeTask | undefined, state: CodeState | null, canAct: boolean, load: () => Promise<void>, /** The words into the box, beside what stands there already. */ toBox: (text: string) => void): CodeQueue {
  const user = useContext(SessionContext)?.user.id ?? '';
  const on = canAct && state?.queue === true && state.goesOn === true && !!task;
  const chain = task?.chain ?? task?.id ?? '';
  const [read, setRead] = useState<{ of: string; view: QueueView; n: number }>({ of: '', view: NONE, n: 0 });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [note, setNote] = useState('');
  const [lost, setLost] = useState<{ id: string; text: string }[]>([]);
  const view = on && read.of === chain ? read.view : NONE;
  const now = useRef({ chain, id: task?.id ?? '' });
  now.current = { chain, id: task?.id ?? '' };
  const look = useCallback(async () => {
    const { chain: of, id } = now.current;
    if (!on || !id) return;
    try {
      const got = await fetchTask(projectId, id);
      if (now.current.chain !== of || isUnreadableTask(got)) return;
      setRead((was) => ({ of, view: got.queue ?? NONE, n: was.n + 1 }));
    } catch { /* what was shown stays; the next look says more */ }
  }, [on, projectId]);
  useEffect(() => { setError(''); setNote(''); setLost([]); }, [chain]);
  useEffect(() => { void look(); }, [look, chain, task?.id, task?.updatedAt, task?.queued]);
  const kept = on ? outbox(user, chain).length : 0;
  useVisibleInterval(on && (view.messages.length > 0 || (view.added?.length ?? 0) > 0 || kept > 0), look, WATCH.ms);

  // What the server took is looked for in its queue and among the tasks. In three looks at the queue in neither, for between the two there is a moment: then the words are his again.
  const missed = useRef(new Map<string, number>());
  const counted = useRef(0);
  const tasks = state?.tasks;
  useEffect(() => {
    if (!on || read.of !== chain) return;
    const known = [...read.view.messages, ...(read.view.added ?? [])];
    const gone: { id: string; text: string }[] = [];
    // The tasks are read more often than the queue: one look counts once.
    const fresh = counted.current !== read.n;
    counted.current = read.n;
    for (const out of outbox(user, chain)) {
      const words = outWords(out.id);
      const there = known.find((m) => m.messageId === out.id);
      if (there?.state === 'not_read') continue; // it stands there, with the way back into the box
      if (there && there.state !== 'read') { missed.current.delete(out.id); continue; }
      const became = there?.state === 'read' || (tasks ?? []).some((x) => !isUnreadableTask(x) && (x.chain ?? x.id) === chain && (x.messageId ? x.messageId === out.id : x.createdAt >= out.at - 60_000 && !!x.task && words.trim().startsWith(x.task.trim())));
      if (became || !words) { dropOut(user, out.id); missed.current.delete(out.id); continue; }
      const times = (missed.current.get(out.id) ?? 0) + (fresh ? 1 : 0);
      missed.current.set(out.id, times);
      if (times < 3) continue;
      // The answer to it never came, and the box still has the words: nothing is lost.
      if (readDraft(CODE_DRAFT).includes(words.trim())) { dropOut(user, out.id); continue; }
      gone.push({ id: out.id, text: words });
    }
    setLost((was) => (was.length === gone.length && was.every((x, i) => x.id === gone[i].id) ? was : gone));
  }, [on, read, chain, user, tasks]);

  const act = async <T,>(work: () => Promise<T>, failed?: (e: unknown) => string | void): Promise<T | null> => {
    if (busy || !task) return null;
    setBusy(true); setError(''); setNote('');
    try { const done = await work(); return done; } catch (e) { setError(failed?.(e) || queueRefused(e)); return null; } finally { await look(); void refreshCodeTasks(); setBusy(false); }
  };
  const id = task?.id ?? '';
  return {
    on, view, lost, busy, error, note,
    add: async (how, body) => {
      const messageId = body.messageId!;
      // Kept before it is sent: also when the answer never comes.
      keepOut(user, chain, messageId, body.prompt);
      const done = await act(async () => { await queueCall(projectId, { ...body, queue: how, continues: id }); await load(); return true; }, (e) => { if ((e as { status?: number }).status) dropOut(user, messageId); });
      return !!done;
    },
    change: async (m, text) => !!(await act(async () => { await queueCall(projectId, { queue: 'change', continues: id, messageId: m.messageId, prompt: text, was: m.text }); if (outWords(m.messageId)) keepOut(user, chain, m.messageId, text); return true; }, (e) => {
      // Too late: the old words are at work. The new ones are not thrown away.
      if (codeOf(e) === 'changed') { toBox(text); return t('projects.code.queue.changedElsewhere'); }
      if (!['begun', 'not_found'].includes(codeOf(e))) return undefined;
      toBox(text); void load(); return t('projects.code.queue.begunChanged');
    })),
    takeBack: async (m) => {
      const done = await act(() => queueCall(projectId, { queue: 'remove', continues: id, messageId: m.messageId }));
      if (!done) return;
      const said = (done.message as { text?: unknown } | undefined)?.text;
      toBox(typeof said === 'string' ? said : m.text); dropOut(user, m.messageId); setNote(t('projects.code.queue.taken'));
    },
    move: async (m, to) => { await act(() => queueCall(projectId, { queue: 'move', continues: id, messageId: m.messageId, position: to })); },
    goOn: async (fresh) => { await act(async () => { await queueCall(projectId, { queue: 'go_on', continues: id, ...(fresh ? { startFresh: true } : {}) }); await load(); return true; }); },
    putBack: (out) => { const words = outWords(out); if (words) toBox(words); dropOut(user, out); setLost((was) => was.filter((x) => x.id !== out)); },
    forget: (out) => { dropOut(user, out); setLost((was) => was.filter((x) => x.id !== out)); },
  };
}
