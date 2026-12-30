// Channels page for the next front end: honest notice that old agents answer here, full list controls, and single-channel view mounting EverythingFeed whole.
import { useMemo, useState } from 'react';
import { ArrowLeft, Hash, MoreHorizontal, Plus, Search, Trash2 } from 'lucide-react';
import { WholeDiff } from '../../../components/ApprovalCard';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '../../../components/ui/alert-dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '../../../components/ui/dropdown-menu';
import { useAgentsBackend, type ApiAgentRun, type ApiFeedItemBase } from '../../../data/agents-api';
import { useAgentsAvailable, useAgentsProbeError, useAgentsProbeSettled } from '../../../data/agents-availability';
import {
  createAgentChannel,
  deleteAgentChannel,
  isValidChannelName,
  useAgentChannels,
  type AgentChannel,
} from '../../../data/agents-channels';
import type { AgentTask } from '../../../data/agents-types';
import { useAreas } from '../../../data/areas';
import { plainError } from '../../../lib/errors';
import { goPath } from '../../../shell/routes';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { EverythingFeed } from '../../../surfaces/EverythingFeed';
import type { EverythingFeedItem } from '../../../surfaces/everything-feed-model';
import { useT } from '../../../i18n';
import { formatClock, formatMonthDay } from '../../../i18n/format';
import '../../../i18n/agents';
import '../../../i18n/common';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';

function formatFeedWhen(epochMs: number): string {
  const d = new Date(epochMs);
  if (Number.isNaN(d.getTime())) return '';
  const now = new Date();
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  return sameDay ? formatClock(d) : formatMonthDay(d);
}

function formatElapsedMs(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '0s';
  const totalSec = Math.floor(ms / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s < 10 ? '0' : ''}${s}s`;
  return `${s}s`;
}

function apiFeedToFeedItem(item: ApiFeedItemBase, agentFallback: string): EverythingFeedItem {
  const base = {
    id: item.id,
    runId: item.runId,
    createdAt: item.createdAt,
    channel: item.channel,
    when: formatFeedWhen(item.createdAt),
    title: item.title,
    readAt: item.readAt,
    dismissedAt: item.dismissedAt,
  };
  if (item.kind === 'briefing') {
    return { ...base, kind: 'briefing', points: item.points ?? [], links: item.links ?? [] };
  }
  if (item.kind === 'alert') {
    return { ...base, kind: 'alert', body: item.body ?? '', source: item.source ?? '', links: item.links ?? [] };
  }
  if (item.kind === 'approval') {
    return {
      ...base,
      kind: 'approval',
      agent: item.agent ?? agentFallback,
      action: item.action ?? item.title,
      detail: item.detail ?? '',
      arguments: item.arguments,
      browser: item.browser,
      diff: item.diff,
      approval: item.approval,
    };
  }
  return { ...base, kind: 'update', body: item.body ?? '', links: item.links ?? [] };
}

function apiRunToTask(run: ApiAgentRun, queuedLabel: string, reasonOverride?: string): AgentTask {
  return {
    id: run.id,
    title: run.title,
    channel: run.channel,
    state: run.state,
    elapsed: run.state === 'queued' ? queuedLabel : formatElapsedMs(run.elapsedMs),
    bucket: run.bucket,
    reason: reasonOverride ?? run.reason,
    archived: run.archived,
  };
}

export function NextChannelsPage({ rest = [] }: { rest?: readonly string[] }) {
  const t = useT();
  const channelSlug = rest[0] ? rest[0].toLowerCase() : null;
  const agentsAvailable = useAgentsAvailable();
  const agentsSettled = useAgentsProbeSettled();
  const agentsProbeError = useAgentsProbeError();
  const channelState = useAgentChannels();
  const backend = useAgentsBackend(channelSlug);
  const personasAvailable = useAreas().assistants;

  const [adding, setAdding] = useState(false);
  const [nameDraft, setNameDraft] = useState('');
  const [personaDraft, setPersonaDraft] = useState('');
  const [formBusy, setFormBusy] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [filterOpen, setFilterOpen] = useState(false);
  const [filterQuery, setFilterQuery] = useState('');
  const [confirmDelete, setConfirmDelete] = useState<AgentChannel | null>(null);

  const liveRuns = useMemo(
    () => backend.runs.map((r) => apiRunToTask(r, t('agents.tasks.queuedElapsed'), backend.queuedReasons[r.id])),
    [backend.runs, backend.queuedReasons, t],
  );
  const liveFeedItems = useMemo(
    () => backend.feed.map((item) => apiFeedToFeedItem(item, t('agents.agentFallback'))),
    [backend.feed, t],
  );

  const backToChannels = () => goPath('agents', 'more', 'channels');
  const openChannel = (slug: string) => goPath('agents', 'more', 'channels', slug);
  const onTask = (id: string) => goPath('agents', 'tasks', id);

  const agentsFailed = !agentsAvailable && agentsProbeError.failed;
  const agentsLoading = !agentsAvailable && !agentsFailed && !agentsSettled;
  const agentsOff = (!agentsAvailable && !agentsFailed && agentsSettled) || (agentsAvailable && channelState.loaded && !channelState.allowed);

  const notice = (
    <p className="nx-not-yet" data-next-channels-not-yet="">
      {t('nextMenu.channels.notYet')}
    </p>
  );

  const backLink = (
    <div className="nx-actions">
      <a
        href="#/agents/more/channels"
        className="nx-btn nx-btn-quiet"
        data-next-channels-back=""
        onClick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
          e.preventDefault();
          backToChannels();
        }}
      >
        <ArrowLeft className="size-4" aria-hidden />
        <span>{t('nextMenu.channels.backToChannels')}</span>
      </a>
    </div>
  );

  // Single channel view (#/agents/more/channels/<slug>)
  if (channelSlug) {
    const activeChannel = channelState.channels.find((c) => c.name === channelSlug) ?? null;

    if (agentsLoading || (agentsAvailable && !channelState.loaded)) {
      return (
        <SurfaceLayout title={`#${channelSlug}`} ownHeading>
          <div className="nx-page" data-next-page="channels">
            {backLink}
            <h1 className="nx-title">#{channelSlug}</h1>
            {notice}
            <p className="nx-empty" role="status" data-next-channels="loading">
              {t('nextMenu.channels.loading')}
            </p>
          </div>
        </SurfaceLayout>
      );
    }

    if (agentsFailed || (agentsAvailable && channelState.error && !activeChannel)) {
      return (
        <SurfaceLayout title={`#${channelSlug}`} ownHeading>
          <div className="nx-page" data-next-page="channels">
            {backLink}
            <h1 className="nx-title">#{channelSlug}</h1>
            {notice}
            <div className="nx-unknown" role="alert" data-next-channels="error">
              <p className="nx-row-title">{t('nextMenu.channels.unknown')}</p>
              <div className="nx-actions">
                <button
                  type="button"
                  className="nx-btn"
                  data-next-channels-retry=""
                  onClick={() => (agentsFailed ? agentsProbeError.retry() : void channelState.refresh())}
                >
                  {t('nextMenu.channels.retry')}
                </button>
              </div>
            </div>
          </div>
        </SurfaceLayout>
      );
    }

    if (agentsOff) {
      return (
        <SurfaceLayout title={`#${channelSlug}`} ownHeading>
          <div className="nx-page" data-next-page="channels">
            {backLink}
            <h1 className="nx-title">#{channelSlug}</h1>
            {notice}
            <p className="nx-not-yet" data-next-channels="unavailable">
              {t('nextMenu.channels.unavailable')}
            </p>
          </div>
        </SurfaceLayout>
      );
    }

    if (channelState.loaded && !activeChannel) {
      return (
        <SurfaceLayout title={`#${channelSlug}`} ownHeading>
          <div className="nx-page" data-next-page="channels">
            {backLink}
            <h1 className="nx-title">#{channelSlug}</h1>
            {notice}
            <p className="nx-empty" data-next-channels="not-found">
              {t('nextMenu.channels.notFound')}
            </p>
          </div>
        </SurfaceLayout>
      );
    }

    return (
      <SurfaceLayout title={`#${channelSlug}`} bare runs ownHeading>
        <div className="nx-page" data-next-page="channels" data-next-channel-open={channelSlug}>
          {backLink}
          {notice}
        </div>
        <EverythingFeed
          backend={backend}
          feedItems={liveFeedItems}
          runs={liveRuns}
          summary={backend.summary}
          onTask={onTask}
          renderDiff={(diff) => <WholeDiff {...diff} />}
          personasAvailable={personasAvailable}
          activeChannel={activeChannel}
          channels={channelState.channels}
        />
      </SurfaceLayout>
    );
  }

  // List view (#/agents/more/channels)
  const needle = filterQuery.trim().toLowerCase();
  const visible = needle
    ? channelState.channels.filter((c) => c.name.toLowerCase().includes(needle))
    : channelState.channels;

  const submitCreate = async () => {
    const clean = nameDraft.trim().toLowerCase();
    if (!isValidChannelName(clean) || formBusy) return;
    setFormBusy(true);
    setFormError(null);
    try {
      const created = await createAgentChannel(clean, personaDraft);
      setNameDraft('');
      setPersonaDraft('');
      setAdding(false);
      openChannel(created.name);
    } catch (e) {
      setFormError(plainError(e, t('shell.make.channelsCreateError')));
    } finally {
      setFormBusy(false);
    }
  };

  const confirmRemove = async (ch: AgentChannel) => {
    setFormBusy(true);
    setFormError(null);
    try {
      await deleteAgentChannel(ch.id);
    } catch (e) {
      setFormError(plainError(e, t('shell.make.channelsDeleteError')));
    } finally {
      setFormBusy(false);
    }
  };

  const channelStateMark = (name: string): 'needs' | 'working' | undefined => {
    const mine = backend.runs.filter((r) => r.channel === name);
    if (mine.some((r) => r.state === 'needs-input')) return 'needs';
    if (mine.some((r) => r.state === 'running' || r.state === 'queued')) return 'working';
    return undefined;
  };

  return (
    <SurfaceLayout title={t('nextMenu.channels.title')} ownHeading>
      <div className="nx-page" data-next-page="channels">
        <h1 className="nx-title">{t('nextMenu.channels.title')}</h1>
        {notice}

        {agentsLoading && (
          <p className="nx-empty" role="status" data-next-channels="loading">
            {t('nextMenu.channels.loading')}
          </p>
        )}

        {agentsFailed && (
          <div className="nx-unknown" role="alert" data-next-channels="error">
            <p className="nx-row-title">{t('nextMenu.channels.unknown')}</p>
            <div className="nx-actions">
              <button type="button" className="nx-btn" data-next-channels-retry="" onClick={agentsProbeError.retry}>
                {t('nextMenu.channels.retry')}
              </button>
            </div>
          </div>
        )}

        {agentsOff && (
          <p className="nx-not-yet" data-next-channels="unavailable">
            {t('nextMenu.channels.unavailable')}
          </p>
        )}

        {agentsAvailable && !agentsOff && (
          <>
            <div className="nx-actions">
              <button
                type="button"
                className="nx-btn"
                data-next-channels-add=""
                aria-label={t('rail.agent.addChannel')}
                aria-expanded={adding}
                onClick={() => {
                  setAdding((v) => !v);
                  setFormError(null);
                }}
              >
                <Plus className="size-4" aria-hidden />
                <span>{t('rail.agent.addChannel')}</span>
              </button>
              {channelState.channels.length > 0 && (
                <button
                  type="button"
                  className="nx-chip"
                  data-next-channels-filter-toggle=""
                  aria-label={t('rail.agent.filterChannels')}
                  aria-pressed={filterOpen}
                  onClick={() => {
                    setFilterOpen((v) => !v);
                    setFilterQuery('');
                  }}
                >
                  <Search className="size-4" aria-hidden />
                  <span>{t('rail.agent.filterChannels')}</span>
                </button>
              )}
            </div>

            {filterOpen && (
              <div className="nx-box">
                <div className="nx-box-row">
                  <Search className="size-4 shrink-0 opacity-60" aria-hidden />
                  <input
                    type="search"
                    className="nx-box-input flex-1 min-w-0"
                    value={filterQuery}
                    onChange={(e) => setFilterQuery(e.target.value)}
                    placeholder={t('rail.agent.filterChannels')}
                    aria-label={t('rail.agent.filterChannels')}
                    data-next-channels-filter=""
                  />
                </div>
              </div>
            )}

            {adding && (
              <form
                className="nx-card flex flex-col gap-2"
                data-next-channels-form=""
                onSubmit={(e) => {
                  e.preventDefault();
                  void submitCreate();
                }}
              >
                <input
                  autoFocus
                  maxLength={40}
                  className="nx-box-input w-full"
                  data-next-channels-name=""
                  value={nameDraft}
                  onChange={(e) => setNameDraft(e.target.value)}
                  placeholder={t('rail.agent.channelNamePlaceholder')}
                  aria-label={t('rail.agent.channelNamePlaceholder')}
                />
                <input
                  maxLength={4096}
                  className="nx-box-input w-full"
                  data-next-channels-persona=""
                  value={personaDraft}
                  onChange={(e) => setPersonaDraft(e.target.value)}
                  placeholder={t('rail.agent.channelPersonaPlaceholder')}
                  aria-label={t('rail.agent.channelPersonaPlaceholder')}
                />
                <div className="nx-actions">
                  <button
                    type="submit"
                    className="nx-btn nx-btn-main"
                    data-next-channels-create=""
                    disabled={formBusy || !isValidChannelName(nameDraft)}
                  >
                    {t('rail.agent.channelCreate')}
                  </button>
                  <button
                    type="button"
                    className="nx-btn nx-btn-quiet"
                    data-next-channels-cancel=""
                    onClick={() => {
                      setAdding(false);
                      setFormError(null);
                    }}
                  >
                    {t('common.cancel')}
                  </button>
                </div>
              </form>
            )}

            {formError && (
              <div className="nx-unknown" role="alert" data-next-channels-form-error="">
                <p className="m-0">{formError}</p>
              </div>
            )}

            {!channelState.loaded && (
              <p className="nx-empty" role="status" data-next-channels="loading">
                {t('nextMenu.channels.loading')}
              </p>
            )}

            {channelState.loaded && channelState.error && (
              <div className="nx-unknown" role="alert" data-next-channels="error">
                <p className="nx-row-title">{t('nextMenu.channels.unknown')}</p>
                <div className="nx-actions">
                  <button
                    type="button"
                    className="nx-btn"
                    data-next-channels-retry=""
                    onClick={() => void channelState.refresh()}
                  >
                    {t('nextMenu.channels.retry')}
                  </button>
                </div>
              </div>
            )}

            {channelState.loaded && !channelState.error && visible.length === 0 && (
              <p className="nx-empty" data-next-channels="empty">
                {t('nextMenu.channels.empty')}
              </p>
            )}

            {channelState.loaded && visible.length > 0 && (
              <div className="nx-group" data-next-channels-list="">
                {visible.map((ch) => {
                  const mark = channelStateMark(ch.name);
                  return (
                    <div key={ch.id} data-next-channel-row={ch.name} className="flex items-center gap-1">
                      <a
                        href={`#/agents/more/channels/${encodeURIComponent(ch.name)}`}
                        className="nx-row flex-1 min-w-0 no-underline"
                        onClick={(e) => {
                          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                          e.preventDefault();
                          openChannel(ch.name);
                        }}
                      >
                        <span className="nx-mark" data-state={mark} aria-hidden />
                        <span className="nx-row-title inline-flex items-center gap-1.5 min-w-0">
                          <Hash className="size-3.5 shrink-0 opacity-70" aria-hidden />
                          <span className="truncate">{ch.name}</span>
                        </span>
                        {ch.personaPrompt && (
                          <span className="nx-row-meta">{ch.personaPrompt}</span>
                        )}
                      </a>
                      <DropdownMenu>
                        <DropdownMenuTrigger asChild>
                          <button
                            type="button"
                            className="nx-btn nx-btn-quiet"
                            aria-label={t('rail.moreActions')}
                            data-row-menu=""
                          >
                            <MoreHorizontal className="size-4" strokeWidth={1.75} aria-hidden />
                          </button>
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end">
                          <DropdownMenuItem
                            data-next-channel-delete={ch.name}
                            onSelect={() => setConfirmDelete(ch)}
                            className="text-danger"
                          >
                            <Trash2 /> {t('rail.agent.deleteChannel')}
                          </DropdownMenuItem>
                        </DropdownMenuContent>
                      </DropdownMenu>
                    </div>
                  );
                })}
              </div>
            )}

            <AlertDialog open={confirmDelete !== null} onOpenChange={(o) => { if (!o) setConfirmDelete(null); }}>
              <AlertDialogContent>
                <AlertDialogHeader>
                  <AlertDialogTitle>{t('rail.agent.deleteChannelTitle', { name: confirmDelete?.name ?? '' })}</AlertDialogTitle>
                  <AlertDialogDescription>{t('rail.agent.deleteChannelBody')}</AlertDialogDescription>
                </AlertDialogHeader>
                <AlertDialogFooter>
                  <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
                  <AlertDialogAction
                    onClick={() => {
                      const target = confirmDelete;
                      setConfirmDelete(null);
                      if (target) void confirmRemove(target);
                    }}
                  >
                    {t('common.delete')}
                  </AlertDialogAction>
                </AlertDialogFooter>
              </AlertDialogContent>
            </AlertDialog>
          </>
        )}
      </div>
    </SurfaceLayout>
  );
}
