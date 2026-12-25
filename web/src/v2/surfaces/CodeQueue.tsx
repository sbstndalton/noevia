import { useState } from 'react';
import { ArrowDown, ArrowUp } from 'lucide-react';
import { queueCall, type QueuedMessage } from '../../shared/code/api';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { Button } from '../components/ui/button';
import { Textarea } from '../components/ui/textarea';
import type { CodeQueue as Queue } from '../data/code-queue';
import { goesOnAlone, heldWords, queueRefused, withoutWork } from '../lib/code-queue-words';
import '../i18n/common';
import '../i18n/projects';
import { useT } from '../i18n';
import './code-queue.css';

/** What he has sent and what has not been read yet, over the box: in its order, with what becomes of it, and each can be changed, moved and taken back. After a stop, a
 *  failure or a no nothing goes on by itself: it says so, and he says when. */
export function CodeQueue({ queue: q }: { queue: Queue }) {
  const t = useT();
  const { held, messages, added = [] } = q.view;
  const given = added.filter((m) => m.state !== 'read');
  if (!q.on || (messages.length + given.length + q.lost.length === 0 && !q.error && !q.note)) return null;
  const waits = messages.length > 0;
  return (
    <section className="code-queue" data-code-queue={held ?? 'goes'} aria-label={t('projects.code.queue.label')}>
      {waits && <p role="status" data-held={held ?? undefined}>{held ? heldWords(held) : t('projects.code.queue.head')}</p>}
      {given.map((m) => (
        <div key={m.messageId} data-given={m.state} className="code-queued"><p dir="auto">{m.text}</p>
          <div><span>{t(m.state === 'not_read' ? 'projects.code.queue.notRead' : 'projects.code.queue.given')}</span>
            {m.state === 'not_read' && <button type="button" data-put-back="" disabled={q.busy} onClick={() => void q.takeBack(m)}>{t('projects.code.queue.toBox')}</button>}</div></div>
      ))}
      {waits && <ol>{messages.map((m, i) => <Waits key={m.messageId} m={m} at={i} of={messages.length} held={!!held} queue={q} />)}</ol>}
      {waits && held && !goesOnAlone(held) && (
        <div className="code-go-on"><Button size="sm" data-go-on="" className="pointer-coarse:min-h-touch" disabled={q.busy} onClick={() => void q.goOn(withoutWork(held))}>{t(withoutWork(held) ? 'projects.code.queue.goOnWithout' : 'projects.code.queue.goOn')}</Button></div>
      )}
      {q.lost.map((m) => (
        <div key={m.id} data-lost={m.id} role="status" className="code-queued"><p dir="auto">{m.text}</p>
          <div><span>{t('projects.code.queue.lost')}</span>
            <button type="button" data-put-back="" onClick={() => q.putBack(m.id)}>{t('projects.code.queue.toBox')}</button>
            <button type="button" onClick={() => q.forget(m.id)}>{t('projects.code.queue.leave')}</button></div></div>
      ))}
      {q.error && <p role="alert" className="code-problem">{q.error}</p>}
      {q.note && <p role="status">{q.note}</p>}
    </section>
  );
}

/** Messages of a talk whose tasks are gone. Nothing begins them any more; the words are still his. */
export function LeftMessages({ projectId, left, toBox, load }: { projectId: string; left: { chain: string; messages: QueuedMessage[] }[]; toBox: (text: string) => void; load: () => Promise<void> }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const all = left.flatMap((q) => q.messages.map((m) => ({ ...m, chain: q.chain })));
  if (all.length === 0) return null;
  const take = async (m: (typeof all)[number]) => {
    setBusy(true); setError('');
    try { await queueCall(projectId, { queue: 'remove', continues: m.chain, messageId: m.messageId }); toBox(m.text); await load(); } catch (e) { setError(queueRefused(e)); } finally { setBusy(false); }
  };
  return (
    <section className="code-queue" data-queues-left={all.length} aria-label={t('projects.code.queue.label')}>
      {all.map((m) => <div key={m.messageId} className="code-queued"><p dir="auto">{m.text}</p>
        <div><span>{t('projects.code.queue.lost')}</span><button type="button" data-put-back="" disabled={busy} onClick={() => void take(m)}>{t('projects.code.queue.toBox')}</button></div></div>)}
      {error && <p role="alert" className="code-problem">{error}</p>}
    </section>
  );
}

function Waits({ m, at, of, held, queue: q }: { m: QueuedMessage; at: number; of: number; held: boolean; queue: Queue }) {
  const t = useT();
  const { sendKey } = useAccountPreferences();
  const [text, setText] = useState<string | null>(null);
  const begins = m.state === 'running';
  const short = m.text.slice(0, 60);
  // Whatever becomes of the change, the field closes: too late, and the words are in the box.
  const save = async () => { if (text === null || !text.trim() || q.busy) return; if (text.trim() !== m.text) await q.change(m, text.trim()); setText(null); };
  if (text !== null) return (
    <li className="code-queued" data-message={m.messageId}>
      <Textarea autoFocus value={text} maxLength={8000} rows={Math.min(6, text.split('\n').length)} aria-label={t('projects.code.queue.changeThis', { text: short })} onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') { e.preventDefault(); setText(null); return; }
          if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) === 'send') { e.preventDefault(); void save(); }
        }} />
      <div><span /><button type="button" onClick={() => setText(null)}>{t('common.cancel')}</button><button type="button" data-save="" disabled={q.busy || !text.trim()} onClick={() => void save()}>{t('common.save')}</button></div>
    </li>
  );
  return (
    <li className="code-queued" data-message={m.messageId} data-state={m.state}>
      <p dir="auto">{m.text}</p>
      <div>
        <span>{t(begins ? 'projects.code.queue.begins' : m.late ? 'projects.code.queue.late' : held ? 'projects.code.queue.holds' : at === 0 ? 'projects.code.queue.next' : 'projects.code.queue.then')}</span>
        {!begins && (
          <>
            {of > 1 && <>
              <button type="button" className="code-arrow" aria-label={t('projects.code.queue.up', { text: short })} disabled={q.busy || at === 0} onClick={() => void q.move(m, at)}><ArrowUp aria-hidden strokeWidth={1.75} /></button>
              <button type="button" className="code-arrow" aria-label={t('projects.code.queue.down', { text: short })} disabled={q.busy || at === of - 1} onClick={() => void q.move(m, at + 2)}><ArrowDown aria-hidden strokeWidth={1.75} /></button>
            </>}
            <button type="button" data-change="" aria-label={t('projects.code.queue.changeThis', { text: short })} disabled={q.busy} onClick={() => setText(m.text)}>{t('projects.code.queue.change')}</button>
            <button type="button" data-take-back="" aria-label={t('projects.code.queue.takeBackThis', { text: short })} disabled={q.busy} onClick={() => void q.takeBack(m)}>{t('projects.code.queue.takeBack')}</button>
          </>
        )}
      </div>
    </li>
  );
}
