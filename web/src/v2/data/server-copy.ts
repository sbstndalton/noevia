import type { Message } from '../../shared/types';

// What the server holds of a chat, as far as this page knows for a fact: the transcript it sent, or the one it just accepted. Asked before a sentence such as
// "Your message and this half are safe" is shown. Nothing known means no such sentence.

type Entry = { role: string; content: string; at?: number };
const KEEP = 6;
const copies = new Map<string, readonly Entry[]>();
// Every message of the person the server is known to have had in a chat (text, and the times it was sent; 0 is unknown). Unlike the copy,
// this never shrinks: the server moves a long chat's oldest messages to its archive.
const had = new Map<string, Map<string, Set<number>>>();

export function rememberServerCopy(chatId: string, history: readonly Entry[]): void {
  copies.delete(chatId);
  copies.set(chatId, history);
  noteServerHad(chatId, history);
  for (const id of copies.keys()) { if (copies.size <= KEEP) break; copies.delete(id); had.delete(id); }
}

/** The server sent or accepted these messages, whatever it holds by now. */
export function noteServerHad(chatId: string, history: readonly Entry[]): void {
  const known = had.get(chatId);
  if (!known && !copies.has(chatId)) return; // only for a chat whose copy is known, so that nothing grows past KEEP
  const texts = known ?? new Map<string, Set<number>>();
  had.set(chatId, texts);
  for (const e of history) {
    if (e.role !== 'user') continue;
    const times = texts.get(e.content) ?? new Set<number>();
    texts.set(e.content, times.add(e.at || 0));
  }
}

/** #4581: tells whether the server ever had a message of the person, or undefined when nothing is known of the chat. Two messages with the
 *  same text and different times are two. */
export function serverHadIn(chatId: string): ((message: Entry) => boolean) | undefined {
  const texts = had.get(chatId);
  if (!texts) return undefined;
  return (m) => { const times = texts.get(m.content); return !!times && (!m.at || times.has(m.at)); };
}

/** Sign-out: nothing of any chat stays. */
export function forgetServerCopies(): void {
  copies.clear();
  had.clear();
}

/** The server has exactly this answer, right after exactly this message. */
export function serverHas(chatId: string, user: Pick<Message, 'content'> | undefined, reply: Pick<Message, 'content'>): boolean {
  if (!user || !reply.content) return false;
  const copy = copies.get(chatId);
  return !!copy?.some((e, i) => i > 0 && e.role === 'assistant' && e.content === reply.content && copy[i - 1].role === 'user' && copy[i - 1].content === user.content);
}

/** The server has this message. */
export const serverHasMessage = (chatId: string, user: Pick<Message, 'content'> | undefined): boolean => !!user && !!copies.get(chatId)?.some((e) => e.role === 'user' && e.content === user.content);
