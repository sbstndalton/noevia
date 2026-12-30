import { useCallback, useEffect, useState } from 'react';
import { FEATURES_CHANGED, fetchContinueOrigin } from '../../../../shared/features/api';
import { continueOrigin, startAddress } from '../../../lib/continue-model';

export type DoorState =
  | { status: 'loading' }
  | { status: 'on'; href: string }
  | { status: 'off' }
  | { status: 'error' };

export function parseDoorState(raw: unknown): Exclude<DoorState, { status: 'loading' | 'error' }> {
  const origin = continueOrigin(raw);
  return origin ? { status: 'on', href: startAddress(origin) } : { status: 'off' };
}

/** Reads whether the coding-app door is on for this account, keeping loading / off / error distinct. */
export function useDoorState(): [DoorState, () => void] {
  const [state, setState] = useState<DoorState>({ status: 'loading' });

  const load = useCallback(() => {
    setState({ status: 'loading' });
    fetchContinueOrigin()
      .then((origin) => setState(parseDoorState(origin)))
      .catch(() => setState({ status: 'error' }));
  }, []);

  useEffect(() => {
    let live = true;
    const read = () => {
      fetchContinueOrigin()
        .then((origin) => { if (live) setState(parseDoorState(origin)); })
        .catch(() => { if (live) setState({ status: 'error' }); });
    };
    read();
    window.addEventListener(FEATURES_CHANGED, read);
    return () => {
      live = false;
      window.removeEventListener(FEATURES_CHANGED, read);
    };
  }, []);

  return [state, load];
}
