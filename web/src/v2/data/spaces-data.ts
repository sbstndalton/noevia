import { useCallback, useEffect, useRef, useState } from 'react';
import { listSpaces, type SpaceList } from '../../shared/spaces-api';

/** How long a list read stays fresh when the tab comes back to the front (no timer: nothing is fetched while the tab is hidden or idle). */
export const SPACES_FRESH_MS = 30_000;

export interface SpaceListState { status: 'loading' | 'ready' | 'failed'; list: SpaceList | null; reload: () => void }

/**
 * The person's Spaces: read once when the screen opens, again after a change (the caller calls `reload`), and again when the tab comes back to the
 * front after the list went stale. A failed re-read keeps the list that is on screen, so the screen stays usable.
 */
export function useSpaceList(): SpaceListState {
  const [state, setState] = useState<{ status: 'loading' | 'ready' | 'failed'; list: SpaceList | null }>({ status: 'loading', list: null });
  const control = useRef<AbortController | null>(null);
  const readAt = useRef(0);

  const reload = useCallback(() => {
    control.current?.abort();
    const c = new AbortController();
    control.current = c;
    listSpaces(c.signal)
      .then((list) => { if (c.signal.aborted) return; readAt.current = Date.now(); setState({ status: 'ready', list }); })
      .catch(() => { if (!c.signal.aborted) setState((s) => (s.list ? s : { status: 'failed', list: null })); });
  }, []);

  useEffect(() => {
    reload();
    const onShow = () => { if (document.visibilityState === 'visible' && Date.now() - readAt.current > SPACES_FRESH_MS) reload(); };
    document.addEventListener('visibilitychange', onShow);
    return () => { document.removeEventListener('visibilitychange', onShow); control.current?.abort(); };
  }, [reload]);

  return { status: state.status === 'failed' ? 'failed' : state.list ? 'ready' : 'loading', list: state.list, reload: useCallback(() => { setState((s) => (s.status === 'failed' ? { status: 'loading', list: null } : s)); reload(); }, [reload]) };
}
