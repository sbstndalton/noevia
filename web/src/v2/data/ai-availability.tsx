import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { fetchProviderDrivers, fetchProviderStatus, isEndpointMissingError } from '../../shared/providers-api';
import { useFeature } from './features';
import { useSession } from './session';

const DEFAULT_RETRY_DELAYS_MS = [1000, 3000] as const;

const Ctx = createContext<{ available: boolean; settled: boolean }>({ available: false, settled: false });

/** True only for admins when `aiPane` and `aiProviders` are on and `/api/providers/drivers` + `/status` do not 404/405. */
export function useAiAvailable(): boolean {
  return useContext(Ctx).available;
}

export function useAiProbeSettled(): boolean {
  return useContext(Ctx).settled;
}

export function AiAvailabilityProvider({
  children,
  retryDelaysMs = DEFAULT_RETRY_DELAYS_MS,
}: {
  children: ReactNode;
  retryDelaysMs?: readonly number[];
}) {
  const [state, setState] = useState({ available: false, settled: false });
  const { user } = useSession();
  const isAdmin = user.role === 'admin';
  const aiPane = useFeature('aiPane');
  const aiProviders = useFeature('aiProviders');

  useEffect(() => {
    if (!aiPane.known || !aiProviders.known) return;
    if (!isAdmin || !aiPane.on || !aiProviders.on) {
      setState({ available: false, settled: true });
      return;
    }
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const attempt = (retryIndex: number) => {
      Promise.all([fetchProviderDrivers(), fetchProviderStatus()])
        .then(() => {
          if (live) setState({ available: true, settled: true });
        })
        .catch((err: unknown) => {
          if (!live) return;
          if (isEndpointMissingError(err) || retryIndex >= retryDelaysMs.length) {
            setState({ available: false, settled: true });
            return;
          }
          const delay = retryDelaysMs[retryIndex] ?? 0;
          timer = setTimeout(() => {
            if (live) attempt(retryIndex + 1);
          }, delay);
        });
    };

    attempt(0);
    return () => {
      live = false;
      if (timer !== undefined) clearTimeout(timer);
    };
  }, [isAdmin, aiPane.known, aiPane.on, aiProviders.known, aiProviders.on, retryDelaysMs]);

  return <Ctx.Provider value={state}>{children}</Ctx.Provider>;
}

export const AiAvailabilityOverride = Ctx.Provider;
