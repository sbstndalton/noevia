import { createContext, useContext, useEffect, useState, type ReactNode } from 'react';
import { useAgentsAvailable } from '../../data/agents-availability';
import { CHANNELS_CHANGED, fetchAgentChannels } from '../../data/agents-channels';
import { AGENT_ANSWERED, AGENTS_CHANGED, fetchAgentsFeed, fetchAgentsRuns, fetchRunDetail, type ApiAgentRun, type ApiFeedItemBase, type RunDetailWithCode } from '../../data/agents-api';
import { isDiaryChannel } from '../side/model';

type Snapshot = { runs: ApiAgentRun[]; channels: string[]; approvals: ApiFeedItemBase[]; failed?: boolean; loading?: boolean };
const empty: Snapshot = { runs: [], channels: [], approvals: [] };
const Context = createContext(empty);
export const useTaskRuns = () => useContext(Context);

// Only an explicit membership in the server's current channel list authorises a channel task.
// Drop stale responses on navigation, account change, lock or a new refresh.
export function TaskRuns({ enabled, account, children }: { enabled: boolean; account: string; children: ReactNode }) {
  const available = useAgentsAvailable();
  const owner = enabled && available ? account : '';
  const [snapshot, set] = useState<Snapshot & { owner: string }>({ ...empty, owner: '' });
  useEffect(() => {
    if (!owner) { set({ ...empty, owner }); return; }
    let epoch = 0, timer: number;
    const refresh = async () => {
      window.clearTimeout(timer);
      const mine = ++epoch;
      try {
        const [list, result, feed] = await Promise.all([fetchAgentChannels(), fetchAgentsRuns({ archived: '0', limit: 100 }), fetchAgentsFeed({ limit: 50 })]);
        if (epoch !== mine) return;
        const channels = (list ?? []).filter((c) => !isDiaryChannel(c)).map((c) => c.name);
        const runs = (result?.runs ?? []).filter((r) => !r.archived && channels.includes(r.channel)
          && (!r.codeTask?.channel || r.codeTask.channel === r.channel));
        const approvals = (feed?.items ?? []).filter((f) => f.kind === 'approval' && f.approval?.state === 'open'
          && runs.some((r) => r.state === 'needs-input' && r.id === f.runId && r.channel === f.channel));
        set({ owner, channels, runs, approvals });
      } catch {
        if (mine === epoch) set({ ...empty, owner, failed: true });
      } finally {
        if (mine === epoch) timer = window.setTimeout(refresh, 15000);
      }
    };
    const events = [CHANNELS_CHANGED, AGENTS_CHANGED, AGENT_ANSWERED, 'focus'];
    events.forEach((e) => window.addEventListener(e, refresh));
    void refresh();
    return () => {
      epoch++;
      window.clearTimeout(timer);
      events.forEach((e) => window.removeEventListener(e, refresh));
    };
  }, [owner]);
  return <Context.Provider value={!owner ? empty : snapshot.owner === owner ? snapshot : { ...empty, loading: true }}>{children}</Context.Provider>;
}

export function useRunDetail(run?: ApiAgentRun) {
  const [detail, set] = useState<RunDetailWithCode | null | undefined>();
  const id = run?.id, channel = run?.channel;
  useEffect(() => {
    if (!id) return;
    const controller = new AbortController();
    let timer: number;
    const load = async () => {
      const value = await fetchRunDetail(id, controller.signal).catch(() => null);
      if (controller.signal.aborted) return;
      const valid = value && value.id === id && value.channel === channel && (!value.codeTask?.channel || value.codeTask.channel === channel);
      set(valid ? value : null);
      if (valid && ['running', 'queued', 'needs-input'].includes(value.state)) timer = window.setTimeout(load, 5000);
    };
    void load();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [id, channel, run?.state]);
  return run && detail?.id === id && detail?.channel === channel ? detail : detail === null ? null : undefined;
}
