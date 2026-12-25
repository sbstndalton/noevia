import { clearDraft, readDraft, writeDraft } from '../../shared/chat-drafts';
import { readPref, writePref } from '../lib/persist';

// His messages that the server has taken and that have not become a task yet. The words stay on this device until they did, so that none is ever gone without a word: not when
// the server forgets them, and not when the page was closed meanwhile. They lie with the drafts and go with a sign-out or another account. Nothing here sends anything.
const KEPT = 30;
export interface Out { id: string; chain: string; at: number }
const keyOf = (user: string) => `codeOut.${user}`;
const wordsOf = (id: string) => `out-code-${id}`;
export function outbox(user: string, chain: string): Out[] {
  const v = readPref<unknown>(keyOf(user), []);
  return (user && Array.isArray(v) ? v : []).filter((x): x is Out => !!x && typeof x.id === 'string' && typeof x.chain === 'string' && typeof x.at === 'number' && x.chain === chain);
}
const all = (user: string): Out[] => { const v = readPref<unknown>(keyOf(user), []); return Array.isArray(v) ? v as Out[] : []; };
export const outWords = (id: string): string => readDraft(wordsOf(id));
export function keepOut(user: string, chain: string, id: string, text: string): void {
  if (!user) return;
  writeDraft(wordsOf(id), text);
  const next = [{ id, chain, at: Date.now() }, ...all(user).filter((x) => x.id !== id)];
  for (const old of next.slice(KEPT)) clearDraft(wordsOf(old.id));
  writePref(keyOf(user), next.slice(0, KEPT));
}
/** It became a task, or he has the words again. */
export function dropOut(user: string, id: string): void {
  clearDraft(wordsOf(id));
  writePref(keyOf(user), all(user).filter((x) => x.id !== id));
}
