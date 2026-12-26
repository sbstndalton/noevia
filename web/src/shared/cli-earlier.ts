import { getJson } from './api';

// What of a chat goes along with its next message to one of the person's own sign-ins, in the server's numbers (GET /api/cli-providers/earlier/<chat>, and with
// each answer). The page never works it out itself: only the server knows which answers it can prove came from a sign-in.

/** `ok`: `sent` of `total` earlier questions go along, with their answers. `alone`: only the new message. `diary`: this chat's messages never go.
 *  `unchecked`: the server could not look at the chat, so nothing of it goes; that says nothing about the Diary. */
export interface Earlier { state: 'ok' | 'alone' | 'diary' | 'unchecked'; sent: number; total: number; tooOld: number; unproven: number; from: string[];
  /** Only where answers of other models may go along (the server's switch): how many of `sent` they are, whether they stay because the chat is from before the server
   *  recorded for sure if the Diary was used, and the server's seal of exactly these. The page gives the seal back with the message only while it shows the numbers. */
  others?: number; old?: boolean; seal?: string }

const NAMES: Record<string, string> = { claude: 'Claude', codex: 'ChatGPT', agy: 'Gemini' };
/** An account this page has no name for. It is never left out: whose answers go along must not look shorter than it is. */
export const OTHER_ACCOUNT = 'other';
const count = (v: unknown): v is number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0;

/** Untrusted; null when it cannot be read as a whole. Nothing is said then. */
export function parseEarlier(raw: unknown): Earlier | null {
  if (!raw || typeof raw !== 'object') return null;
  const { state, sent, total, tooOld, unproven, from, others, old, seal } = raw as Record<string, unknown>;
  if (state !== 'ok' && state !== 'alone' && state !== 'diary' && state !== 'unchecked') return null;
  if (!count(sent) || !count(total) || !count(tooOld) || !count(unproven) || sent > total) return null;
  const named = (f: unknown): string => (typeof f !== 'string' ? OTHER_ACCOUNT : Object.hasOwn(NAMES, f) ? NAMES[f] : Object.values(NAMES).includes(f) ? f : OTHER_ACCOUNT);
  return { state, sent, total, tooOld, unproven, from: Array.isArray(from) ? [...new Set(from.map(named))] : [],
    ...(count(others) && others <= sent && typeof old === 'boolean' ? { others, old, ...(others > 0 && typeof seal === 'string' && /^[0-9a-f]{64}$/.test(seal) ? { seal } : {}) } : {}) };
}

export const fetchEarlier = (chatId: string): Promise<Earlier | null> => getJson<unknown>(`/api/cli-providers/earlier/${encodeURIComponent(chatId)}`).then(parseEarlier);

/** By chat: the seal of the numbers that stand at the message box right now (AccountEarlier sets it while it is on the screen). */
const shownNow = new Map<string, string>();
export function showSeal(chatId: string, seal: string | undefined): () => void {
  if (!seal) return () => undefined;
  shownNow.set(chatId, seal);
  return () => { if (shownNow.get(chatId) === seal) shownNow.delete(chatId); };
}
/** What the chat request carries of it: nothing when no such numbers are shown, and then no answer of another model goes. */
export const shownSeal = (chatId: string): { earlierSeal?: string } => (shownNow.has(chatId) ? { earlierSeal: shownNow.get(chatId) } : {});
