// The app has two faces for a while: today's, and the next one, which has a page of its own (ui-next.html). That page carries the mark below and is otherwise the same: the same code,
// the same words, the same server. Where a part of a page differs it asks here. Without the mark everything is as it always was.
export type Front = 'today' | 'next';
const MARK = 'meta[name="noevia-front"]';

/** Asked where it is needed, not remembered: a test sets the mark and takes it away. */
export const front = (): Front => (typeof document !== 'undefined' && document.querySelector(MARK)?.getAttribute('content') === 'next' ? 'next' : 'today');
export const isNext = (): boolean => front() === 'next';
