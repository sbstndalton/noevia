// "On a schedule" on the Tasks page: today's schedules of Noevia's own agent (data/agents-schedules-api.ts), in concept row+acts markup.
import { useCallback, useEffect, useRef, useState } from 'react';
import { HerButton } from '../../components/HerButton';
import { startBriefRun } from '../../data/agents-api';
import { createAgentSchedule, deleteAgentSchedule, fetchAgentSchedules, parseSchedulePhrase, setAgentScheduleEnabled, viewerTimeZone, type AgentSchedule, type ScheduleProposal } from '../../data/agents-schedules-api';
import { useT } from '../../i18n';
import '../../i18n/common';
import '../../i18n/nextTasks';

type Said = { list: AgentSchedule[] | null; how: 'asking' | 'here' | 'off' | 'lost' };

export function Schedules() {
  const t = useT(), [said, setSaid] = useState<Said>({ list: null, how: 'asking' }), [busy, setBusy] = useState<string | null>(null), [why, setWhy] = useState<string | null>(null), [ran, setRan] = useState(false);
  const [words, setWords] = useState(''), [offer, setOffer] = useState<ScheduleProposal | null>(null), [removing, setRemoving] = useState<string | null>(null), live = useRef(true);
  const load = useCallback(async () => {
    try { const list = await fetchAgentSchedules(); if (live.current) setSaid({ list, how: list ? 'here' : 'off' }); } catch { if (live.current) setSaid((was) => ({ ...was, how: 'lost' })); }
  }, []);
  useEffect(() => { live.current = true; void load(); return () => { live.current = false; }; }, [load]);
  // Not for this account, or not on this server: then there is no such group.
  if (said.how === 'off') return null;
  const run = async (what: string, does: () => Promise<unknown>) => {
    if (busy) return;
    setBusy(what); setWhy(null); setRan(false);
    try { await does(); await load(); } catch (e) { if (live.current) setWhy(e instanceof Error && e.message ? e.message : t('nextTasks.s.failed')); } finally { if (live.current) setBusy(null); }
  };
  const ask = () => void run('ask', async () => { setOffer(await parseSchedulePhrase(words.trim(), viewerTimeZone())); });
  const make = () => void run('make', async () => {
    const it = offer!, prompt = it.kind === 'task' ? it.task ?? words.trim() : undefined;
    await createAgentSchedule({ rule: it.rule, timezone: it.timezone || viewerTimeZone(), kind: it.kind, ...(prompt ? { prompt, title: prompt.slice(0, 80) } : {}) });
    setOffer(null); setWords('');
  });
  return (
    <section className="nxt-col" data-task-group="schedule" aria-label={t('nextTasks.g.schedule')}>
      <h2 className="nx-heading nxt-h2">{t('nextTasks.g.schedule')}</h2>
      <p className="nx-subtitle nxt-sub">{t('nextTasks.s.whose')}</p>
      {said.how === 'asking' && <p role="status">{t('common.loading')}</p>}
      {said.how === 'lost' && <p role="alert" data-schedules-lost="">{t('nextTasks.s.lost')} <HerButton kind="text" onClick={() => void load()}>{t('common.tryAgain')}</HerButton></p>}
      {said.list && said.list.length > 0 && (
        <ul className="nx-group nxt-group">
          {said.list.map((s) => (
            <li key={s.id} className="nxt-planned" data-schedule={s.id} data-on={s.enabled ? '' : undefined}>
              <div className="nx-row nxt-row nxt-row-static">
                <span aria-hidden className="nx-mark nxt-seat" />
                <b className="nx-row-title nxt-row-b" dir="auto">{s.title}</b>
                <small className="nx-row-meta nxt-row-small">{s.description}{!s.enabled && ` · ${t('nextTasks.s.paused')}`}</small>
              </div>
              <div className="nx-row-acts nxt-row-acts">
                {s.kind === 'brief' && <HerButton kind="text" data-schedule-now="" disabled={!!busy} onClick={() => void run(s.id, async () => { await startBriefRun(); if (live.current) setRan(true); })}>{t('nextTasks.s.now')}</HerButton>}
                <HerButton kind="text" data-schedule-switch="" disabled={!!busy} onClick={() => void run(s.id, () => setAgentScheduleEnabled(s.id, !s.enabled))}>{t(s.enabled ? 'nextTasks.s.pause' : 'nextTasks.s.resume')}</HerButton>
                {removing === s.id
                  ? <><HerButton kind="pill" data-schedule-remove="sure" disabled={!!busy} onClick={() => { setRemoving(null); void run(s.id, () => deleteAgentSchedule(s.id)); }}>{t('nextTasks.s.sure')}</HerButton><HerButton kind="text" onClick={() => setRemoving(null)}>{t('common.cancel')}</HerButton></>
                  : <HerButton kind="text" data-schedule-remove="" disabled={!!busy} onClick={() => setRemoving(s.id)}>{t('nextTasks.s.remove')}</HerButton>}
              </div>
            </li>
          ))}
        </ul>
      )}
      {said.how === 'here' && (offer
        ? <div className="nx-group nxt-ask" data-schedule-offer=""><p>{offer.confirm}</p><div className="nx-actions nxt-acts"><HerButton kind="go" data-schedule-make="" disabled={!!busy} onClick={make}>{t('nextTasks.s.make')}</HerButton><HerButton kind="text" onClick={() => setOffer(null)}>{t('common.cancel')}</HerButton></div></div>
        : (
          <form className="nxt-find nxt-plan" onSubmit={(e) => { e.preventDefault(); if (words.trim()) ask(); }}>
            <input className="nxt-search" value={words} placeholder={t('nextTasks.s.add')} aria-label={t('nextTasks.s.add')} onChange={(e) => setWords(e.target.value)} />
            {words.trim() && <HerButton kind="pill" type="submit" data-schedule-ask="" disabled={!!busy}>{t('nextTasks.s.look')}</HerButton>}
          </form>
        ))}
      <p role="status">{ran && t('nextTasks.s.started')}</p>
      <p role="alert">{why}</p>
    </section>
  );
}
