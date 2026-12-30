// What stands under a question of hers about a task, wherever that is asked: in the message box (chat/TaskAsk.tsx) and on the page of the task. Apart from her choices and labelled as his: "Not yet" and
// "You find out" (Novie's own conditions, 30 Dec 2026). They go as his words, always the English ones, whatever language the button speaks. Never beside an "Allow": that is no question about a task.
import { BUTTONS, useTasksOf, type NovieTasksStore } from '../data/novie-tasks';
import { useT } from '../i18n';
import '../i18n/nextChat';
import './his-answer.css';

/** What he says with the two buttons that are his. She reads these, so they are never translated. */
export const HIS_WORDS = { notYet: 'Not yet', findOut: 'You find out' } as const;
/** Longer than this, or with a line break, is no button. */
const LONGEST = 80;
/** Her choices as buttons: all of them or none. */
export const asButtons = (choices: readonly string[]): boolean => choices.length > 0 && choices.length <= BUTTONS && choices.every((c) => !!c.trim() && c.length <= LONGEST && !/[\n\r]/.test(c));
/** `off`: her question takes no answer just now, and neither do these. */
export function HisAnswer({ store, task, round, off = false }: { store: NovieTasksStore; task: string; round: number; off?: boolean }) {
  const t = useT(), state = useTasksOf(store), busy = off || state.lost || store.busy('answer', task);
  return (
    <div className="nx-his" role="group" aria-label={t('nextChat.yours')}>
      <span aria-hidden>{t('nextChat.yours')}</span>
      <button type="button" className="nx-chip nx-chip-quiet" data-next-his="notYet" disabled={busy} onClick={() => store.answer(task, round, { text: HIS_WORDS.notYet })}>{t('nextChat.notYet')}</button>
      <button type="button" className="nx-chip nx-chip-quiet" data-next-his="findOut" disabled={busy} onClick={() => store.answer(task, round, { text: HIS_WORDS.findOut })}>{t('nextChat.findOut')}</button>
    </div>
  );
}
