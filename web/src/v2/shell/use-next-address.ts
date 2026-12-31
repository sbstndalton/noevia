import { useEffect, useState } from 'react';
import { FEATURES_CHANGED, fetchContinueOrigin } from '../../shared/features/api';
import { continueOrigin, startAddress } from '../lib/continue-model';

/** The address of the new Chat and Code, or '' while the server does not name one for this account. Asked again when the switches change. */
export function useNextAddress(): string {
  const [address, setAddress] = useState('');
  useEffect(() => {
    let live = true;
    const read = () => { fetchContinueOrigin().then(continueOrigin, () => '').then((origin) => { if (live) setAddress(origin && startAddress(origin)); }); };
    read();
    window.addEventListener(FEATURES_CHANGED, read);
    return () => { live = false; window.removeEventListener(FEATURES_CHANGED, read); };
  }, []);
  return address;
}
