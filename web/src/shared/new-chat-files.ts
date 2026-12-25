// The files of a new chat that has not been sent. They are at the server already, in the storage of a chat id no list knows, so this browser remembers which
// id that was and what is on it: after a reload, or back from another chat, the new chat is that one again, with its files, and he can send or remove them.
// Names and places only, never a file or a picture. For the account that attached them; gone with a sign-out, and when another
// account signs in after a session that ended by itself (chat-drafts.ts does the same for text).
import { safeLocal } from './safe-storage';

export const NEW_CHAT_FILES_KEY = 'noevia:new-chat-files';
/** Two tabs may each have one. */
const MOST = 5;
/** The composer's Attached (v2/lib/chat-attach.ts) without its small picture. */
export interface HeldFile { name: string; path: string; image: boolean; assetId?: string }
/** `contextId`: the chat's own storage at the server. */
export interface HeldChat { chatId: string; contextId: string; items: HeldFile[] }

let blocked: () => boolean = () => false;
/** A tab whose account was replaced in another tab writes nothing (#1643). */
export function guardNewChatFiles(is: () => boolean): void { blocked = is; }

const text = (v: unknown): v is string => typeof v === 'string' && v.length > 0;
/** Only the fields named here are ever stored or read. */
function itemsOf(raw: unknown): HeldFile[] {
  return Array.isArray(raw) ? raw.flatMap((x: Partial<HeldFile> | null) => (x && text(x.name) && text(x.path) ? [{ name: x.name, path: x.path, image: x.image === true, ...(text(x.assetId) ? { assetId: x.assetId } : {}) }] : [])) : [];
}
function read(userId: string): HeldChat[] {
  try {
    const all = JSON.parse(safeLocal.get(NEW_CHAT_FILES_KEY) ?? 'null') as { user?: unknown; chats?: unknown } | null;
    if (!all || all.user !== userId || !Array.isArray(all.chats)) return [];
    return all.chats.flatMap((c: Partial<HeldChat> | null) => { const items = itemsOf(c?.items); return c && text(c.chatId) && text(c.contextId) && items.length ? [{ chatId: c.chatId, contextId: c.contextId, items }] : []; });
  } catch { return []; }
}
const write = (userId: string, chats: HeldChat[]): void => {
  if (blocked()) return;
  if (chats.length) safeLocal.set(NEW_CHAT_FILES_KEY, JSON.stringify({ user: userId, chats: chats.slice(0, MOST) })); else safeLocal.remove(NEW_CHAT_FILES_KEY);
};

/** What is held for `chatId`; without one, the new chat that was used last. */
export function heldChat(userId: string, chatId?: string): HeldChat | null {
  const all = read(userId);
  return (chatId === undefined ? all[0] : all.find((c) => c.chatId === chatId)) ?? null;
}
export function holdChat(userId: string, held: HeldChat): void {
  const items = itemsOf(held.items);
  write(userId, [...(items.length ? [{ ...held, items }] : []), ...read(userId).filter((c) => c.chatId !== held.chatId)]);
}
/** Sent, or he started afresh. */
export function letGoOfChat(userId: string, chatId: string): void {
  const all = read(userId);
  if (all.some((c) => c.chatId === chatId)) write(userId, all.filter((c) => c.chatId !== chatId));
}
/** Sign-in, before anything is drawn: what is held for another account, or for nobody that can be read, goes. */
export function claimNewChatFiles(userId: string): void {
  const kept = safeLocal.get(NEW_CHAT_FILES_KEY);
  if (kept === null) return;
  let owner: unknown;
  try { owner = (JSON.parse(kept) as { user?: unknown } | null)?.user; } catch { /* not readable: nobody's */ }
  if (owner !== userId) safeLocal.remove(NEW_CHAT_FILES_KEY);
}
export function clearNewChatFiles(): void { safeLocal.remove(NEW_CHAT_FILES_KEY); }
