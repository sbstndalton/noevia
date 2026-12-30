// A question that has only just come takes no press yet: the finger that answered the one before it, or was on its way to something else, would answer this one.
import { useEffect, useState } from 'react';
import { GAP } from '../../lib/question-room';

/** Whether the question named `which` stands here for less time than a double tap can take. */
export function useTooSoon(which: string): boolean {
  const [ready, setReady] = useState('');
  useEffect(() => { const timer = window.setTimeout(() => setReady(which), GAP.ms); return () => window.clearTimeout(timer); }, [which]);
  return ready !== which;
}
