// His tasks for Novie (#/agents/novie-tasks): one box, and what became of each. The server says how a task stands (data/novie-tasks.ts); nothing is worked out here.
import { useContext, useState, type FormEvent, type ReactNode } from 'react';
import { ArrowUpRight, Check, RotateCw, Square } from 'lucide-react';
import { Button } from '../components/ui/button';
import { SessionContext } from '../data/session';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { go } from '../shell/routes';
import { useT } from '../i18n';
import '../i18n/novie';
import { useNovieTab } from '../data/novie-tab';
import { useNovieTasks, withHer, type NovieTask, type NovieTasks as Store } from '../data/novie-tasks';
import { Locked, Unreachable } from './NovieChat';
import './novie-tasks.css';

type T = ReturnType<typeof useT>;
const GROUPS = [
  ['needs', (x: NovieTask) => x.state === 'needs_you'], ['ready', (x: NovieTask) => x.state === 'ready'], ['working', (x: NovieTask) => x.state === 'working' || x.state === 'checking'],
  ['failed', (x: NovieTask) => x.state === 'failed' || x.state === 'stopped'], ['done', (x: NovieTask) => x.state === 'done'],
] as const;

function refusal(t: T, code: string): string {
  if (code === 'not_kept') return t('novie.tasks.notKept');
  if (code === 'task_working') return t('novie.tasks.busy');
  return t('novie.tasks.lost');
}

/** The one line under his words. */
function stands(t: T, x: NovieTask): string | null {
  if (x.state === 'checking') return t('novie.tasks.checking');
  if (x.state === 'working') return x.why === 'asleep' ? t('novie.tasks.asleep') : null;
  if (x.state === 'needs_you') return x.why === 'approval' ? t('novie.tasks.approval') : x.question ? null : t('novie.tasks.inTalk');
  if (x.state === 'ready') return x.why === 'limit' ? t('novie.tasks.limit') : x.result ? null : t('novie.tasks.inTalk');
  if (x.state === 'stopped') return t('novie.tasks.whyStopped');
  if (x.state === 'failed') return t(x.why === 'unknown' ? 'novie.tasks.whyUnknown' : x.why && ['model', 'too_long', 'failed'].includes(x.why) ? 'novie.tasks.whyFailed' : 'novie.tasks.whyNotThere');
  return null;
}

function Words({ label, button, busy, onSay }: { label: string; button: string; busy: boolean; onSay: (text: string) => Promise<boolean> }) {
  const [text, setText] = useState('');
  const send = (e: FormEvent) => { e.preventDefault(); const it = text.trim(); if (it && !busy) void onSay(it).then((good) => { if (good) setText(''); }); };
  return (
    <form className="ntk-words" onSubmit={send}>
      <textarea rows={1} aria-label={label} placeholder={label} value={text} onChange={(e) => setText(e.target.value)} />
      <Button type="submit" variant="secondary" className="pointer-coarse:min-h-touch" disabled={!text.trim() || busy}>{button}</Button>
    </form>
  );
}

function Row({ x, store, busy, why, t }: { x: NovieTask; store: Store; busy: boolean; why: string | null; t: T }) {
  const line = stands(t, x), asks = x.state === 'needs_you' && x.why !== 'approval', talk = x.cut || x.why === 'approval' || x.why === 'unknown' || line === t('novie.tasks.inTalk');
  return (
    <li className="ntk-task" data-novie-task={x.id} data-state={x.state}>
      <h3>{x.request}</h3>
      {x.answer && <p className="ntk-said">{t('novie.tasks.youSaid', { answer: x.answer })}</p>}
      {x.result && x.state !== 'done' && <p className="ntk-result">{x.result}{x.cut && '…'}</p>}
      {line && <p className="ntk-line">{line}</p>}
      {x.question && asks && <p className="ntk-question">{x.question}</p>}
      {asks && x.choices.length > 0 && <div className="ntk-acts">{x.choices.map((c) => <Button key={c} type="button" variant="brand" className="ntk-choice pointer-coarse:min-h-touch" disabled={busy} onClick={() => void store.answer(x.id, c)}>{c}</Button>)}</div>}
      {(asks || x.state === 'ready') && <Words label={t(asks ? 'novie.tasks.answerHere' : 'novie.tasks.moreHere')} button={t('novie.tasks.reply')} busy={busy} onSay={(text) => store.answer(x.id, text)} />}
      <div className="ntk-acts">
        {(withHer(x) || asks) && <Button type="button" variant="ghost" data-ghost="" className="pointer-coarse:min-h-touch" disabled={busy || x.stopping} onClick={() => void store.stop(x.id)}><Square aria-hidden className="fill-current" /> {t(x.stopping ? 'novie.tasks.stopping' : 'novie.tasks.stop')}</Button>}
        {(x.state === 'failed' || x.state === 'stopped') && <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" disabled={busy} onClick={() => void store.again(x.id)}><RotateCw aria-hidden /> {t('novie.tasks.again')}</Button>}
        {['ready', 'failed', 'stopped'].includes(x.state) && <Button type="button" variant={x.state === 'ready' ? 'brand' : 'ghost'} className="pointer-coarse:min-h-touch" data-novie-task-done="" disabled={busy} onClick={() => void store.done(x.id)}><Check aria-hidden /> {t('novie.tasks.markDone')}</Button>}
        {talk && x.state !== 'done' && <Button type="button" variant="ghost" className="pointer-coarse:min-h-touch" onClick={() => go('agents')}><ArrowUpRight aria-hidden /> {t('novie.tasks.openTalk')}</Button>}
      </div>
      <p role="alert" className="ntk-why">{why ? refusal(t, why) : ''}</p>
    </li>
  );
}

export function NovieTasks() {
  const t = useT();
  const user = useContext(SessionContext)?.user;
  const [her, tab] = useNovieTab(user?.id ?? '');
  const [state, store] = useNovieTasks();
  const { tasks, why, busy } = state;
  let page: ReactNode = null;
  if (her.at === 'locked') page = <Locked state={her} tab={tab} />;
  else if (her.at === 'unreachable' && !tasks) page = <Unreachable why={her.why ?? 'lost'} tab={tab} />;
  else if (tasks) {
    page = (
      <div className="ntk">
        <Words label={t('novie.tasks.placeholder')} button={t('novie.tasks.add')} busy={busy === 'new'} onSay={(text) => store.add(text)} />
        <p role="alert" className="ntk-why">{why?.at === 'new' ? refusal(t, why.code) : ''}</p>
        {!state.reached && <p role="status" className="ntk-line">{t('novie.tasks.notReached')}</p>}
        {!tasks.length && <p className="ntk-line">{t('novie.tasks.empty')}</p>}
        {GROUPS.map(([name, mine]) => {
          const these = tasks.filter(mine);
          return these.length > 0 && (
            <section key={name} data-novie-tasks={name} aria-label={t(`novie.tasks.${name}`)}>
              <h2>{t(`novie.tasks.${name}`)} <span>{these.length}</span></h2>
              <ul>{these.map((x) => <Row key={x.id} x={x} store={store} busy={busy === x.id} why={why?.at === x.id ? why.code : null} t={t} />)}</ul>
            </section>
          );
        })}
      </div>
    );
  }
  return <SurfaceLayout calm title={t('novie.tasks.title')}>{page}</SurfaceLayout>;
}
