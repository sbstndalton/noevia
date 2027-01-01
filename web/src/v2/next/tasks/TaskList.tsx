import '../../i18n/next';
import '../../i18n/nextTasks';
import '../../i18n/novie';
import { useState, type ReactNode } from 'react';
import { ChevronDown, Circle, CircleCheck, CircleDot, CircleHelp } from 'lucide-react';
import { decideAgentApproval, type ApiAgentRun, type ApiFeedItemBase } from '../../data/agents-api';
import { asksNow, type NovieTasksStore, type TaskRow, type TasksState } from '../../data/novie-tasks';
import { useT } from '../../i18n';
import { formatCount } from '../../i18n/format';
import '../../i18n/agents';
import { nextOf, plain, standing } from '../../surfaces/NovieTasks';
import { asButtons, HisAnswer } from '../HisAnswer';
import { EmptyHonest } from '../menu/EmptyHonest';
import { Chip } from './Chip';
import { bucket, groups, progress, runKey } from './task-model';
import { useTaskRuns } from './task-runs';

export function Approval({ item }: { item: ApiFeedItemBase }) {
  const t = useT(), [busy, setBusy] = useState(false), [error, setError] = useState('');
  const decide = async (choice: 'approve' | 'reject') => {
    if (busy || !item.approval) return;
    setBusy(true);
    setError('');
    try {
      const result = await decideAgentApproval(item.approval.id, choice);
      if (result.state === 'open') { setBusy(false); setError(t('agents.err.decisionNotConfirmed')); }
      else setError(t(result.state === 'approved' ? 'agents.approved' : result.state === 'rejected' ? 'agents.rejected' : 'agents.expired'));
    } catch (e) {
      setBusy(false);
      setError(e instanceof Error ? e.message : t('agents.ctl.failed'));
    }
  };
  return <div className="nx-tc-acts">
    <strong dir="auto">{item.action || item.title}</strong>
    {item.detail && <p dir="auto">{item.detail}</p>}
    {item.arguments && <pre>{item.arguments}</pre>}
    {item.diff && <pre>{item.diff.file}{'\n'}{item.diff.lines.map((l) => (l.kind === 'add' ? '+' : l.kind === 'del' ? '-' : ' ') + l.text).join('\n')}</pre>}
    <Chip disabled={busy} onClick={() => void decide('reject')}>{t('agents.deny')}</Chip>
    <Chip kind="main" disabled={busy} onClick={() => void decide('approve')}>{t('agents.approve')}</Chip>
    {error && <p role="status">{error}</p>}
  </div>;
}

export function runStatus(run: ApiAgentRun, t: ReturnType<typeof useT>) {
  return t(run.state === 'needs-input' ? 'agents.state.needsInput' : `agents.state.${run.state}`);
}

type Entry = { id: string; row: TaskRow; run?: never } | { id: string; run: ApiAgentRun; row?: never };
type Props = {
  rows: TaskRow[]; runs: ApiAgentRun[]; store: NovieTasksStore; state: TasksState; at: string | null;
  go: (id: string) => void; now: number | null; queue?: ReactNode; channel?: string;
};

/** Both Tasks and the column beside Main thread use this exact list. */
export function TaskList({ rows, runs, store, state, at, go, now, queue, channel }: Props) {
  const t = useT(), { channels, approvals, failed, loading } = useTaskRuns();
  const [filter, setFilter] = useState(''), [folded, fold] = useState<Set<string>>(new Set());
  const scope = channel || (channels.includes(filter) ? filter : '');
  const items: Entry[] = [
    ...(scope ? [] : rows).map((row) => ({ id: row.task, row })),
    ...runs.filter((run) => !scope || scope === run.channel).map((run) => ({ id: runKey(run.id), run })),
  ];
  return <>
    {!channel && channels.length > 0 && <div className="nx-tfilters">
      {['', ...channels].map((c) => <button type="button" key={c} aria-pressed={scope === c} onClick={() => setFilter(c)}>{c ? '#' + c : t('next.task.all')}</button>)}
    </div>}
    {failed && <p role="status">{t('agents.err.loadFailed')}</p>}
    {!items.length && !queue && state.list && !state.lost && !failed && !loading && <EmptyHonest kind="empty" surface="tasks" message={t(scope || state.list.rows.length ? 'novie.task.noneFound' : 'novie.task.none')} rootProps={{ 'data-task-none': '' }} />}
    <div className="nxt-cols">
      {groups.map((group) => {
        const mine = items.filter(({ row, run }) => bucket((row ?? run).state) === group);
        const line = !scope && group === 'working' ? queue : null;
        if (!mine.length && !line) return null;
        const expanded = !folded.has(group);
        return <section key={group} className="nxt-col" data-task-group={group}>
          <h2 className="nxt-h2"><button type="button" className="nx-tgroup-h" aria-expanded={expanded} onClick={() => {
            const next = new Set(folded);
            if (expanded) next.add(group); else next.delete(group);
            fold(next);
          }}>{t(`nextTasks.g.${group}`)} <span>{formatCount(mine.length + (line ? state.line?.rows.length ?? 0 : 0))}</span><ChevronDown size={14} aria-hidden /></button></h2>
          {expanded && <div className="nx-tlist">
            {mine.map(({ id, row, run }) => {
              const approval = run && approvals.find((a) => a.runId === run.id);
              const steps = row ? state.tasks[id]?.it?.steps : run.steps;
              const count = group === 'working' && progress(steps);
              const lineRow = row ? state.line?.rows.find((lr) => lr.task === id) ?? null : null;
              const status = row ? (lineRow ? t(lineRow.fits ? 'nextTasks.line.rowWaits' : 'nextTasks.line.noLongerFits') : nextOf(row, t, now !== null) || standing(row, now, t)) : run.codeTask?.resultSummary || runStatus(run, t);
              const Icon = group === 'needs_you' ? CircleHelp : group === 'done' ? CircleCheck : (row ?? run).state === 'waiting' || run?.state === 'queued' ? Circle : CircleDot;
              return <article key={id} className="nx-tcard" data-sky-glass="" data-open={id === at || undefined}>
                <button type="button" className="nx-tc-open" data-row="" data-task={id} data-state={(row ?? run).state} aria-current={id === at || undefined} onClick={() => go(id)}>
                  <Icon className="nx-mark" data-state={row?.state === 'put_off' ? 'waiting' : group} size={18} aria-hidden />
                  <span className="nx-tc-body">
                    <b dir="auto">{plain((row ?? run).title)}</b>
                    <small dir="auto" data-whole={!lineRow && row && asksNow(row) ? '' : undefined}>{count && t('next.task.step', count) + ' · '}{plain(status)}</small>
                  </span>
                  {run && <span className="nx-tc-meta">#{run.channel}</span>}
                </button>
                {at !== id && approval && <Approval key={approval.id} item={approval} />}
                {!lineRow && at !== id && row && asksNow(row) && <div className="nx-tc-acts">
                  {asButtons(row.choices) ? row.choices.map((c, i) => <Chip key={i} disabled={state.lost || store.busy('answer', id)} onClick={() => store.answer(id, row.round, { choice: i })}>{plain(c)}</Chip>)
                    : <HisAnswer store={store} task={id} round={row.round} />}
                </div>}
              </article>;
            })}
            {line}
          </div>}
        </section>;
      })}
    </div>
  </>;
}
