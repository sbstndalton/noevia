import { useEffect, useState } from 'react';
import '../i18n/common';
import { useT } from '../i18n';

/** Heard, not seen: what allows was off, because the request went on, and is on now. It says no more than that: nobody knows what he has read or heard. Somebody who sees the page sees the button come on; VoiceOver would say
 *  nothing. A request that was there whole from the first moment never had it off for him, and nothing is said. `question`: another one starts anew. */
export function CanAllow({ question, waits, on }: { question: string; /** It goes on, and a line says so. */ waits: boolean; on: boolean }) {
  const t = useT();
  const [waited, setWaited] = useState('');
  useEffect(() => { if (waits) setWaited(question); }, [waits, question]);
  return <p role="status" data-can-allow="" className="sr-only">{on && waited === question ? t('common.canAllow') : ''}</p>;
}
