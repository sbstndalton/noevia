// Which chats are streaming a reply right now (one open chat at a time, but the answer outlives a screen change). Read, never subscribed to:
// the background source sync (use-source-sync.ts) asks before each tick and simply waits for the next one while a reply is coming in (review B3).
const streaming = new Set<string>();

export function markChatStreaming(chatId: string, on: boolean): void {
  if (on) streaming.add(chatId); else streaming.delete(chatId);
}
export const anyChatStreaming = (): boolean => streaming.size > 0;
/** For tests. */
export const resetStreamingState = (): void => streaming.clear();
