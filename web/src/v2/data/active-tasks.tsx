import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { apiFetch } from '../../api';
import { useSession } from './session';
import { parseActiveTasks, type ActiveTask } from '../../components/code/active-tasks';

// The one agent-like thing the server really runs today: code tasks (GET /api/code/active). The
// rail badge and Agents → Tasks read it; everything else on the Agents page is sample data until
// the server has an agent runner, scheduler and briefing service.

interface ActiveTasksState {
  tasks: ActiveTask[];
  total: number;
  /** Tasks that are paused for the person's decision. */
  needsYou: number;
  error: string | null;
  /** The server only shows code tasks to administrators (403): not an error, just nothing for this account. */
  restricted: boolean;
  loaded: boolean;
  refresh: () => Promise<void>;
}

const Ctx = createContext<ActiveTasksState | null>(null);

export function useActiveTasks(): ActiveTasksState {
  const ctx = useContext(Ctx);
  if (!ctx) throw new Error('useActiveTasks must be used inside <ActiveTasksProvider>');
  return ctx;
}

const POLL_MS = 20_000;

export function ActiveTasksProvider({ children }: { children: ReactNode }) {
  // The server shows code tasks to administrators only; asking as a member is a 403 on every page load.
  const isAdmin = useSession().user.role === 'admin';
  const [tasks, setTasks] = useState<ActiveTask[]>([]);
  const [total, setTotal] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [restricted, setRestricted] = useState(false);

  const refresh = useCallback(async () => {
    if (!isAdmin) { setRestricted(true); setLoaded(true); return; }
    try {
      const r = await apiFetch('/api/code/active');
      if (r.status === 403) { setRestricted(true); setTasks([]); setTotal(0); setError(null); return; }
      if (!r.ok) throw new Error(`Task status unavailable (${r.status})`);
      const parsed = parseActiveTasks(await r.json());
      setTasks(parsed.tasks);
      setTotal(parsed.total);
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Task status unavailable');
    } finally {
      setLoaded(true);
    }
  }, [isAdmin]);

  const restrictedRef = useRef(false);
  restrictedRef.current = restricted;
  useEffect(() => {
    void refresh();
    const tick = () => { if (document.visibilityState === 'visible' && !restrictedRef.current) void refresh(); };
    const timer = window.setInterval(tick, POLL_MS);
    const answered = () => void refresh();
    window.addEventListener('noevia:code-task-answered', answered);
    document.addEventListener('visibilitychange', tick);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('noevia:code-task-answered', answered);
      document.removeEventListener('visibilitychange', tick);
    };
  }, [refresh]);

  const value = useMemo<ActiveTasksState>(
    () => ({ tasks, total, needsYou: tasks.filter((t) => t.status === 'waiting_approval').length, error, restricted, loaded, refresh }),
    [tasks, total, error, restricted, loaded, refresh],
  );
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}
