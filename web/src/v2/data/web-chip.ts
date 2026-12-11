import { useCallback, useEffect, useState, useSyncExternalStore } from 'react';
import { fetchPermittedTools } from '../../shared/api';
import type { PermittedBox } from '../../shared/tool-catalogue';

// The composer's Web chip (noevia-rs#924). Every chat turn sends its state as `webChip`, so the server can drop web search from a
// turn whose chat has it in its saved tools list. The chip starts as the saved setting of the chat's project (or of home for a free
// chat): ON when the saved tools list holds web search, otherwise OFF. A tap changes it for that chat only, for this session; it never
// becomes a default for other chats or projects.

export const WEB_BOX = 'web-search';

/** Web search is in the saved tools list the server reports for this project (or home): its box is `active`. */
export const webSaved = (boxes: readonly PermittedBox[] | undefined): boolean => Array.isArray(boxes) && boxes.some((b) => b?.id === WEB_BOX && b.active === true);

const chosen = new Map<string, boolean>();
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; };

/** What the person set the chip to in this chat, or undefined when they left it at the saved setting. */
export const chosenWebChip = (chatId: string): boolean | undefined => chosen.get(chatId);

export function chooseWebChip(chatId: string, on: boolean): void {
  chosen.set(chatId, on);
  for (const fn of listeners) fn();
}

/** Tests: forget every chat's choice. */
export function resetWebChips(): void {
  chosen.clear();
  for (const fn of listeners) fn();
}

/** The chip's state for one chat: the person's choice, else the saved setting (OFF until it is read, and when it cannot be read). */
export function useWebChip(chatId: string, home: string | null): { on: boolean; toggle: () => void } {
  const choice = useSyncExternalStore(subscribe, () => chosen.get(chatId), () => chosen.get(chatId));
  const [saved, setSaved] = useState<{ home: string | null; on: boolean } | null>(null);
  useEffect(() => {
    let live = true;
    fetchPermittedTools(home, 'chat')
      .then((r) => { if (live) setSaved({ home, on: webSaved(r.boxes) }); })
      .catch(() => { if (live) setSaved({ home, on: false }); });
    return () => { live = false; };
  }, [home]);
  const on = choice ?? (saved?.home === home ? saved.on : false);
  const toggle = useCallback(() => chooseWebChip(chatId, !on), [chatId, on]);
  return { on, toggle };
}
