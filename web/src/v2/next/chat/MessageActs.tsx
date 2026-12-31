// A tap on a message: Copy, Quote, and on his own "Make it a task" (UI-MAP, "Copy, quote a message"). A task is made by the page of tasks' own way (data/novie-tasks.ts); without tasks on her side it says so.
import { useEffect, useRef, useState } from 'react';
import type { Line, NovieTab } from '../../data/novie-tab';
import { sendable, useTasksOf, type TaskTry } from '../../data/novie-tasks';
import { quoteIntoBox } from '../../surfaces/NovieWords';
import { dropHidden } from '../../../shared/visible-controls';
import { novieMessagePlainText } from '../../lib/novie-cards';
import { useT } from '../../i18n';
import { formatLongDay, formatTime } from '../../i18n/format';
import '../../i18n/common';
import '../../i18n/novie';
import '../../i18n/nextChat';
import './chat.css';

type SaidLine = Extract<Line, { kind: 'said' }>;

export function MessageActs({ line, tab }: { line: SaidLine; tab: NovieTab }) {
  const t = useT(), at = new Date(line.at), [copied, setCopied] = useState<'yes' | 'no' | null>(null);
  useEffect(() => {
    if (!copied) return undefined;
    const timer = window.setTimeout(() => setCopied(null), copied === 'yes' ? 1500 : 5000);
    return () => window.clearTimeout(timer);
  }, [copied]);
  // As it was written; for her answers, cards become plain words instead of raw JSON. What nobody can see in it stays here.
  const plainText = () => (line.who === 'novie' ? novieMessagePlainText(line.text, t('novie.card.bad')) : dropHidden(line.text));
  const copy = async () => { try { await navigator.clipboard.writeText(plainText()); setCopied('yes'); } catch { setCopied('no'); } };
  return (
    <div className="nxc-acts" role="group" aria-label={t('nextChat.acts')}>
      <time dateTime={line.at} title={`${formatLongDay(at, true)}, ${formatTime(at)}`}>{formatTime(at)}</time>
      {line.text && <button type="button" className="nx-chip" data-novie-copy="" onClick={() => void copy()}>{t('nextChat.copy')}</button>}
      {line.text && <button type="button" className="nx-chip" data-next-quote="" onClick={() => quoteIntoBox(tab, plainText())}>{t('nextChat.quote')}</button>}
      {line.who === 'him' && line.text && !line.cut && <MakeTask text={line.text} tab={tab} />}
      <span role="status" className={copied === 'no' ? undefined : 'sr-only'}>{copied && t(copied === 'yes' ? 'common.copied' : 'novie.copy.failed')}</span>
    </div>
  );
}

type Became = 'taskMade' | 'taskBack';
/** One press, one task. What became of it stands where the button was. It is noted in the moment the press is over: what he types into the box for a new task takes the store's own word away (`why`). */
function MakeTask({ text, tab }: { text: string; tab: NovieTab }) {
  const t = useT(), store = tab.tasks, state = useTasksOf(store), [became, setBecame] = useState<Became | null>(null), was = useRef<TaskTry | null>(null);
  const mine = sendable(text), its = state.tries.find((x) => x.act === 'add' && x.body.text === mine) ?? null, back = !!state.why[''];
  // Left while nobody knew: his words are in the box again.
  useEffect(() => { const before = was.current; was.current = its; if (before && !its) setBecame(back || before.how === 'lost' ? 'taskBack' : 'taskMade'); }, [its, back]);
  if (!state.on) return <span data-next-task="off">{t('nextChat.taskNot')}</span>;
  if (!its && !became) return <button type="button" className="nx-chip" data-next-task="" disabled={store.busy('add')} onClick={() => store.add(text)}>{t('nextChat.task')}</button>;
  const how = its ? (its.how === 'lost' ? 'taskLost' : 'taskGoing') : became!;
  return <span role="status" data-next-task={how}>{t(`nextChat.${how}`)}</span>;
}
