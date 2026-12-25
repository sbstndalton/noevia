import { useEffect, useMemo, useState } from 'react';
import { fetchEarlier, type Earlier } from '../../shared/cli-earlier';
import type { Message } from '../../shared/types';
import { useFeature } from './features';

/** The page saves the chat a moment after it changed; the look waits for that, and a second one counts a save that came late. */
const SAVED_MS = 500;
const AGAIN_MS = 2500;

/** What the chat shows, as a short key: another answer or version stepped to, an edit or a new message each give another one, also with as many messages as before. */
export function shownKey(messages: readonly Pick<Message, 'id' | 'content'>[]): string {
  let h = 5381;
  for (const m of messages) for (const part of [m.id, m.content]) { for (let i = 0; i < part.length; i++) h = ((h * 33) ^ part.charCodeAt(i)) | 0; h = ((h * 33) ^ 0x1f) | 0; }
  return `${messages.length}:${h}`;
}

/** What would go along with the next message of this chat to a sign-in, or null: not on, not asked, or not known. The numbers belong to exactly what the chat shows:
 *  once that changes they are gone until the server was asked again. While an answer is being written the last ones stand. */
export function useEarlier(chatId: string, active: boolean, messages: readonly Message[], streaming: boolean): Earlier | null {
  const on = useFeature('signInHistory').on && active && messages.length > 0;
  const shown = useMemo(() => (on && !streaming ? shownKey(messages) : ''), [on, streaming, messages]);
  const [known, setKnown] = useState<{ chatId: string; shown: string; earlier: Earlier | null } | null>(null);
  useEffect(() => {
    if (!on || streaming) return;
    let live = true;
    const look = () => { fetchEarlier(chatId).catch(() => null).then((earlier) => { if (live) setKnown({ chatId, shown, earlier }); }); };
    const timers = [setTimeout(look, SAVED_MS), setTimeout(look, AGAIN_MS)];
    return () => { live = false; timers.forEach(clearTimeout); };
  }, [on, chatId, shown, streaming]);
  return on && known?.chatId === chatId && (streaming || known.shown === shown) ? known.earlier : null;
}
