import { useCallback, useEffect, useRef, useState } from 'react';
import { uid } from './use-chat';
import { heldChat, letGoOfChat, NEW_CHAT_FILES_KEY } from '../../shared/new-chat-files';

/** The id a new chat gets before it has an address (`sub` is empty). One that was left with files on it and never sent is taken up again, after a reload and on
 *  the way back from another chat. New chat pressed on the new chat itself starts a clean one (#4045). `start` opens a new session under an id of its own. */
export function useFreshChatId(userId: string, sub: string, nonce: number): { freshId: string; start: (id: string) => void } {
  const [freshId, setFreshId] = useState(() => heldChat(userId)?.chatId ?? uid());
  const own = useRef(false);
  const was = useRef<string | null>(null);
  const now = useRef(freshId);
  now.current = freshId;
  useEffect(() => {
    const before = was.current;
    was.current = sub;
    if (sub || before === null) return;
    if (own.current) { own.current = false; return; }
    if (before === '') letGoOfChat(now.current);
    setFreshId((before === '' ? undefined : heldChat(userId)?.chatId) ?? uid());
  }, [sub, nonce, userId]);
  // Two tabs took up the same one, and the other has sent it: this one must not write into that chat.
  useEffect(() => {
    const on = (e: StorageEvent) => {
      if (e.key !== NEW_CHAT_FILES_KEY || sub || !(e.oldValue ?? '').includes(JSON.stringify(now.current)) || heldChat(userId, now.current)) return;
      letGoOfChat(now.current);
      setFreshId(uid());
    };
    window.addEventListener('storage', on);
    return () => window.removeEventListener('storage', on);
  }, [sub, userId]);
  const start = useCallback((id: string) => { own.current = true; setFreshId(id); }, []);
  return { freshId, start };
}
