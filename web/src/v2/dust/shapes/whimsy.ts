// Two small, rare things in the sky behind Chat: a lit window (window.ts) and a moon that sits down (seat.ts). Here is what both ask first, and the one timer they
// share. Numbers in, like all of the dust: never a word of what is said, not even its length.

export interface Calm {
  /** 1 on Chat. Everywhere else, the Diary above all, nothing of this kind happens. */
  readonly chat: number;
  /** 1 while something waits for an answer from him. */
  readonly waiting: number;
  /** 1 while the page shows an error. */
  readonly error: number;
}
/** Whether this is a moment for something playful. */
export const calm = (c: Calm) => c.chat === 1 && c.waiting === 0 && c.error === 0;

export interface Wake { /** Something changed: look now. */ again: () => void; stop: () => void }
/** Calls `look` now, and once more at the moment it names; null means nothing will change by itself. So there is one timer at most, and none while the page is
 *  hidden. A timer may ring late after the computer slept, or a little early, so `look` always reads the clock it is given. */
export function createWake(look: (now: number) => number | null): Wake {
  let timer: number | undefined;
  const rest = () => { window.clearTimeout(timer); timer = undefined; };
  const again = () => {
    rest();
    if (document.visibilityState === 'hidden') return;
    const now = Date.now(), next = look(now);
    if (next !== null) timer = window.setTimeout(again, Math.max(1000, next - now));
  };
  document.addEventListener('visibilitychange', again);
  again();
  return { again, stop: () => { document.removeEventListener('visibilitychange', again); rest(); } };
}
