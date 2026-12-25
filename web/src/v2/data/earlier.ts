import { useEffect, useState } from 'react';
import { fetchEarlier, type Earlier } from '../../shared/cli-earlier';
import { useFeature } from './features';

/** A finished answer is saved a moment after it ends; the second look counts it. */
const AGAIN_MS = 2500;

/** What would go along with the next message of this chat to a sign-in, or null: not on, not asked, or not known. `asked` is how many messages the chat shows, so
 *  a new one asks again; while an answer is being written the last numbers stand. */
export function useEarlier(chatId: string, active: boolean, asked: number, streaming: boolean): Earlier | null {
  const on = useFeature('signInHistory').on && active && asked > 0;
  const [known, setKnown] = useState<{ chatId: string; earlier: Earlier | null } | null>(null);
  useEffect(() => {
    if (!on || streaming) return;
    let live = true;
    const look = () => { fetchEarlier(chatId).catch(() => null).then((earlier) => { if (live) setKnown({ chatId, earlier }); }); };
    look();
    const again = setTimeout(look, AGAIN_MS);
    return () => { live = false; clearTimeout(again); };
  }, [on, chatId, asked, streaming]);
  return on && known?.chatId === chatId ? known.earlier : null;
}
