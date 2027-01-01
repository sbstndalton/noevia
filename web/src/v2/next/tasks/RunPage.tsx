import '../../i18n/agents';
import '../../i18n/next';
import '../../i18n/nextTasks';
import '../../i18n/common';
import { useState } from 'react';
import { steerAgentRun, type RunCodeTaskSummary } from '../../data/agents-api';
import { MAX_STEER_CHARS } from '../../lib/run-detail-model';
import { useT } from '../../i18n';
import { TASKS_SUB } from '../../shell/nav-list';
import { Approval, runStatus } from './TaskList';
import { bucket, progress, runKey } from './task-model';
import { useRunDetail, useTaskRuns } from './task-runs';

function CodeBar({ code, model, id }: { code: RunCodeTaskSummary; model?: string | null; id: string }) {
  const t = useT();
  return <div className="nx-tp-code-bar">
    <span>{[code.agent, code.model || model, code.branch].filter(Boolean).join(' · ')}</span>
    <a className="nx-chip nx-chip-main" href={`#/agents/more/code/${encodeURIComponent(id)}`}>{t('next.task.watch')} →</a>
  </div>;
}

function Reply({ id }: { id: string }) {
  const t = useT(), [text, setText] = useState(''), [busy, setBusy] = useState(false), [notice, setNotice] = useState('');
  const send = async () => {
    if (!text.trim() || busy) return;
    setBusy(true);
    try {
      const result = await steerAgentRun(id, text.trim());
      if (result.steerable) { setText(''); setNotice(t('agents.run.steerQueued')); }
      else setNotice(t('agents.reply.steerUnavailable'));
    } catch { setNotice(t('agents.run.steerError')); }
    finally { setBusy(false); }
  };
  return <form className="nx-treply" data-task-box={runKey(id)} onSubmit={(event) => { event.preventDefault(); void send(); }}>
    <textarea disabled={busy} rows={2} maxLength={MAX_STEER_CHARS} value={text} aria-label={t('nextTasks.reply')} placeholder={t('nextTasks.reply')} onChange={(e) => { setText(e.target.value); setNotice(''); }} />
    <button type="submit" className="nx-chip nx-chip-main" data-task-send="" disabled={busy || !text.trim()}>{t('agents.run.steerSend')}</button>
    {notice && <p role="status">{notice}</p>}
  </form>;
}

export function RunPage({ id }: { id: string }) {
  const t = useT(), { runs, approvals, loading, failed } = useTaskRuns();
  const run = runs.find((r) => r.id === id);
  const detail = useRunDetail(run);
  const code = detail?.codeTask ?? run?.codeTask;
  const group = run && bucket(run.state);
  const step = group === 'working' && progress(detail?.steps);
  const approval = approvals.find((a) => a.runId === id);
  const result = detail?.resultSummary || code?.resultSummary;
  return <section className="nxt-one nx-tpage" data-next-task={run ? 'here' : 'loading'} data-state={run?.state}>
    <div data-sky-scroll="" className="nxt-scroll run-scroll"><div className="nxt-tv">
      <div data-sky-stage="" aria-hidden="true" />
      <nav className="nx-tbar"><a href={`#/agents/${TASKS_SUB}`} data-next-all="">← {t('nextTasks.all')}</a>
        {run && group && <span className="nx-tpill">{t(`nextTasks.g.${group}`)}{step && ' · ' + t('next.task.step', step)} · #{run.channel}</span>}
      </nav>
      {!run ? <p role="status">{t(loading ? 'common.loading' : failed ? 'agents.err.loadFailed' : 'agents.run.notFound')}</p> : <>
        <h1 className="nxt-name" dir="auto">{run.title}</h1>
        <section className="nx-tp-card"><h2>{t('next.task.asked')}</h2><p dir="auto">{detail?.goal || run.title}</p></section>
        {detail === null && <p role="alert">{t('agents.err.loadFailed')}</p>}
        {group === 'needs_you' && <section className="nx-tp-card nx-tapproval">
          <h2>{t('next.task.answer')}</h2>
          {approval ? <Approval key={approval.id} item={approval} /> : <p>{code?.approvalDetail || runStatus(run, t)}</p>}
        </section>}
        {code && <CodeBar code={code} model={detail?.model} id={id} />}
        {group === 'done' && <section className="nx-tp-card"><h2>{t('agents.run.result')}</h2>
          <p dir="auto">{result || runStatus(run, t)}</p>
          {detail?.outputs.map((file) => <a className="nx-chip" key={file.id} href={`#/agents/more/made/${encodeURIComponent(file.id)}`}>{file.title || file.name} · {t('next.bar.made')} →</a>)}
        </section>}
        {!!detail?.steps.length && <section className="nx-tp-card"><h2>{t('nextTasks.steps.title')}</h2>
          <ol className="nx-step-rail">{detail.steps.map((s) => <li key={s.id} data-step-state={s.state}>
            <span dir="auto">{s.label}</span>
            {s.state === 'running' && group === 'working' && <b>{t('next.task.now')}</b>}
            {s.state === 'done' && <span>{t('nextTasks.steps.stateDone')}</span>}
            {s.state === 'failed' && <span>{t('nextTasks.steps.stateFailed')}</span>}
          </li>)}</ol>
        </section>}
        {detail?.steers.map((message) => <p key={message.id} dir="auto">{message.instruction}</p>)}
      </>}
    </div></div>
    {detail?.steerable && <Reply id={id} />}
  </section>;
}
