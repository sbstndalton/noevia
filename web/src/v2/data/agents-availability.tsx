import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { fetchAgentsSummary } from './agents-api';

// Does the Agents backend answer? One light probe (GET /api/agents/summary) so the rail, the mobile
// tabs and the deep-link fallback can hide Agents while it 404s (switch off, or this account is not
// allowed). The Agents page itself keeps its own polling (useAgentsBackend).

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
  useEffect(() => {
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
  }, []);
  return <Ctx.Provider value={state}>{children}</Ctx.Provider>;
}

/** For tests and previews: pin the answer without a network. */
export const AgentsAvailabilityOverride = Ctx.Provider;
export type AgentsAvailabilityValue = { available: boolean; settled: boolean };
