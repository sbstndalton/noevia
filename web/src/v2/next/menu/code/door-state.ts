import { useCallback, useEffect, useRef, useState } from 'react';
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

/** Reads whether the coding-app door is on for this account, ignoring stale or post-unmount answers. */
export function useDoorState(): [DoorState, () => void] {
  const [state, setState] = useState<DoorState>({ status: 'loading' });
  const aliveRef = useRef(true);
  const seqRef = useRef(0);

  const read = useCallback(() => {
    const mine = (seqRef.current += 1);
    setState({ status: 'loading' });
    fetchContinueOrigin()
      .then((origin) => {
        if (aliveRef.current && mine === seqRef.current) setState(parseDoorState(origin));
      })
      .catch(() => {
        if (aliveRef.current && mine === seqRef.current) setState({ status: 'error' });
      });
  }, []);

  useEffect(() => {
    aliveRef.current = true;
    read();
    window.addEventListener(FEATURES_CHANGED, read);
    return () => {
      aliveRef.current = false;
      seqRef.current += 1;
      window.removeEventListener(FEATURES_CHANGED, read);
    };
  }, [read]);

  return [state, read];
}
