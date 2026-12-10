import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { SessionContext } from './session';
import { fetchLibrary } from './model-library';
import { fetchProviderDrivers, fetchProviderStatus, isEndpointMissingError } from '../../shared/providers-api';
import { useFeature } from './features';

const DEFAULT_RETRY_DELAYS_MS = [1000, 3000] as const;

/** `available`/`settled`: the providers pane. `libraryAvailable`/`libraryProbed`: the model library (administrators; GET /api/model-library answered), which the AI page can show
 *  on its own when the providers routes are missing on this server. */
interface AiAvailability { available: boolean; settled: boolean; libraryAvailable?: boolean; libraryProbed?: boolean }
const Ctx = createContext<AiAvailability>({ available: false, settled: false });

/** True when `aiPane` and `aiProviders` are on and `/api/providers/drivers` + `/status` do not 404/405. Members get the pane read-only. */
export function useAiAvailable(): boolean {
  return useContext(Ctx).available;
}

export function useAiProbeSettled(): boolean {
  const c = useContext(Ctx);
  return c.settled && c.libraryProbed !== false;
}

/** True for an administrator when the server answered GET /api/model-library: the AI page then has the Library to show even without the providers routes. */
export function useLibraryAvailable(): boolean {
  return useContext(Ctx).libraryAvailable === true;
}

export function AiAvailabilityProvider({
  children,
  retryDelaysMs = DEFAULT_RETRY_DELAYS_MS,
}: {
  children: ReactNode;
  retryDelaysMs?: readonly number[];
}) {
  const [state, setState] = useState({ available: false, settled: false });
  const isAdmin = useContext(SessionContext)?.user.role === 'admin';
  const [library, setLibrary] = useState<{ available: boolean; probed: boolean }>({ available: false, probed: false });
  // The library probe is one read for an administrator; a 404, a refusal or a failure all mean "no library page" (the Library tab inside the pane reports its own errors).
  useEffect(() => {
    if (!isAdmin) { setLibrary({ available: false, probed: true }); return; }
    let live = true;
    const ctl = new AbortController();
    fetchLibrary(ctl.signal).then(() => { if (live) setLibrary({ available: true, probed: true }); }, () => { if (live) setLibrary({ available: false, probed: true }); });
    return () => { live = false; ctl.abort(); };
  }, [isAdmin]);
  const aiPane = useFeature('aiPane');
  const aiProviders = useFeature('aiProviders');

  useEffect(() => {
    if (!aiPane.known || !aiProviders.known) return;
    if (!aiPane.on || !aiProviders.on) {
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
  }, [aiPane.known, aiPane.on, aiProviders.known, aiProviders.on, retryDelaysMs]);

  return <Ctx.Provider value={{ ...state, libraryAvailable: library.available, libraryProbed: library.probed }}>{children}</Ctx.Provider>;
}

export const AiAvailabilityOverride = Ctx.Provider;
