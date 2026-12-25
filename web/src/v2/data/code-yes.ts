import { useCallback, useEffect, useRef, useState } from 'react';
import { startFailure } from '../lib/code-tab-model';
import '../i18n/folders';
import { t } from '../i18n';
import { allowAssistant, assistantToAllow, isRefusal } from './code-import';

type Asked = { folder: string; assistant: string; name: string };
/** His yes to an assistant outside, for the folder of his own that the next task works in (`folder`; empty: another kind, and nothing is asked). It can be another one than at
 *  the import. `wanted`: he has pressed Start, and only this yes is missing; the start goes on after it. A start never comes from a yes alone. */
export function useFolderYes(folder: string, /** Changes when a start was refused: it is looked at again then. */ after: string) {
  const [asked, setAsked] = useState<Asked | null>(null);
  const [wanted, setWanted] = useState(false);
  const [declined, setDeclined] = useState('');
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const turn = useRef(0);
  const look = useCallback(async (): Promise<Asked | null> => {
    const mine = ++turn.current;
    const found = folder ? await assistantToAllow(folder) : null;
    const next = found && { folder, ...found };
    if (mine === turn.current) setAsked(next);
    return next;
  }, [folder]);
  useEffect(() => { setWanted(false); setProblem(''); }, [folder]);
  useEffect(() => { void look(); return () => { turn.current += 1; }; }, [look, after]);
  const open = asked?.folder === folder ? asked : null;
  return {
    asked: open, wanted: wanted && !!open, busy, problem,
    /** He said no to this one: it is asked again only when he presses Start. */
    declined: !!open && declined === open.assistant,
    look, want: () => setWanted(true),
    decline: () => { if (open) setDeclined(open.assistant); setWanted(false); setProblem(''); },
    /** True once the server has his yes. */
    allow: async (): Promise<boolean> => {
      if (!open || busy) return false;
      setBusy(true); setProblem('');
      const r = await allowAssistant(open.folder, open.assistant);
      setBusy(false);
      if (r && isRefusal(r)) {
        // Another one by now: he sees that one, and the yes he gave counts for nothing.
        setProblem(r.refused === 'assistant_changed' ? t('folders.changedSince') : startFailure({ code: r.refused, message: r.refused === 'paused' ? 'diary_tainted_external_refused' : '' }));
        await look();
        return false;
      }
      turn.current += 1; setAsked(null); setWanted(false);
      return true;
    },
  };
}
export type FolderYes = ReturnType<typeof useFolderYes>;
