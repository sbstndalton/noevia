import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { areaAvailable } from '../../shared/area-gate';
import { apiFetch } from '../../shared/api';

// Spaces and Coworkers exist only on a server that has their routes for this account. One probe each, when the app opens (the list route itself,
// as classic does): a 404, an error, or a 200 that is not the list means "this server does not have it", and then nothing else is ever requested for it.
// No polling: the answer is read again only on a reload.

export interface Areas { spaces: boolean; coworkers: boolean; /** False until both probes answered, so a deep link is not rewritten before we know. */ settled: boolean }
const Ctx = createContext<Areas>({ spaces: false, coworkers: false, settled: false });

export const useAreas = (): Areas => useContext(Ctx);

export function AreasProvider({ children }: { children: ReactNode }) {
  const [areas, setAreas] = useState<Areas>({ spaces: false, coworkers: false, settled: false });
  useEffect(() => {
    let live = true;
    const probe = (path: string, key: string) => areaAvailable((p) => apiFetch(p), path, key);
    void Promise.all([probe('/api/spaces', 'spaces'), probe('/api/specialists', 'specialists')]).then(([spaces, coworkers]) => { if (live) setAreas({ spaces, coworkers, settled: true }); });
    return () => { live = false; };
  }, []);
  return <Ctx.Provider value={areas}>{children}</Ctx.Provider>;
}

