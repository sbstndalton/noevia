// A chat started from a project page: the project and the first message wait here for one navigation,
// so the chat that opens is filed in that project from its first message (no "Move to project" step).
import { onDeviceCleared } from '../../shared/account-device-state';

interface PendingStart { chatId: string; projectId: string; text: string }
let pending: PendingStart | null = null;

export const queueProjectChat = (start: PendingStart) => { pending = start; };
export const peekProjectChat = (chatId: string): PendingStart | null => (pending && pending.chatId === chatId ? pending : null);
export const takeProjectChat = (chatId: string): PendingStart | null => {
  const start = peekProjectChat(chatId);
  if (start) pending = null;
  return start;
};
export const clearPendingProjectChat = (): void => { pending = null; };
onDeviceCleared(() => { clearPendingProjectChat(); });
