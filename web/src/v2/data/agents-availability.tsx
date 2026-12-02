import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { fetchAgentsSummary } from './agents-api';
import { useFeature } from './features';

// Does the Agents backend answer? The server says first (#210: `agents` in /api/features); only when it
// is on does one light probe (GET /api/agents/summary) check this account, so the rail, the mobile tabs
// and the deep-link fallback can hide Agents. With the flag off or absent nothing is probed (no 404 in
// the console on every page). The Agents page itself keeps its own polling (useAgentsBackend).

/** `settled` is false until the first probe answered, so a deep link is not rewritten before we know. */
const Ctx = createContext<{ available: boolean; settled: boolean }>({ available: false, settled: false });

/** true only after the backend answered; false while unknown, on a 404 and on an error. */
export function useAgentsAvailable(): boolean {
  return useContext(Ctx).available;
}

export function useAgentsProbeSettled(): boolean {
  return useContext(Ctx).settled;
}

export function AgentsAvailabilityProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState({ available: false, settled: false });
  const flag = useFeature('agents');
  useEffect(() => {
    if (!flag.known) return;
    if (!flag.on) { setState({ available: false, settled: true }); return; }
    let live = true;
    const probe = () => {
      if (document.visibilityState !== 'visible') return;
      fetchAgentsSummary()
        .then((s) => { if (live) setState({ available: s !== null, settled: true }); })
        .catch(() => { if (live) setState((cur) => ({ ...cur, settled: true })); });
    };
    probe();
    document.addEventListener('visibilitychange', probe);
    return () => { live = false; document.removeEventListener('visibilitychange', probe); };
  }, [flag.known, flag.on]);
  return <Ctx.Provider value={state}>{children}</Ctx.Provider>;
}

/** For tests and previews: pin the answer without a network. */
export const AgentsAvailabilityOverride = Ctx.Provider;
export type AgentsAvailabilityValue = { available: boolean; settled: boolean };
