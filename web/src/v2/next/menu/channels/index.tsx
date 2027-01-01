// Channels list page for the next front end: honest notice that old agents answer here, full list controls; each channel opens today's page (#/agents/channels/<name>).
import { useEffect, useState } from 'react';
import { Hash, MoreHorizontal, Plus, Search, Trash2 } from 'lucide-react';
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
import { useAgentsBackend } from '../../../data/agents-api';
import { useAgentsAvailable, useAgentsProbeError, useAgentsProbeSettled } from '../../../data/agents-availability';
import {
  createAgentChannel,
  deleteAgentChannel,
  isValidChannelName,
  useAgentChannels,
  type AgentChannel,
} from '../../../data/agents-channels';
import { plainError } from '../../../lib/errors';
import { goPath } from '../../../shell/routes';
import { SurfaceLayout } from '../../../shell/SurfaceLayout';
import { useT } from '../../../i18n';
import '../../../i18n/agents';
import '../../../i18n/common';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';
import '../menu.css';
import '../../alive/drop-menu.css';
import { groupChannelsByType } from '../../side/model';
import { EmptyHonest } from '../EmptyHonest';

/** First non-empty trimmed line of a channel's specialty, or empty string when none is written. */
export function firstSpecialtyLine(prompt: string | undefined): string {
  if (!prompt) return '';
  for (const line of prompt.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (trimmed) return trimmed;
  }
  return '';
}

/** Above one channel, which is today's page. */
export function NextChannelNote() {
  const t = useT();
  return (
    <div className="nx-under" data-next-channel-note="">
      <p className="nx-row-meta">{t('nextMenu.channels.notYet')}</p>
      <a className="nx-chip nx-chip-quiet" href="#/agents/more/channels">{t('nextMenu.channels.backToChannels')}</a>
    </div>
  );
}

const NEW_CHANNEL_EVENT = 'noevia:channels-new';
let newChannelAsked = false;
/** Open the channels page directly with the create-channel form open. */
export function requestNewChannel(): void {
  newChannelAsked = true;
  goPath('agents', 'more', 'channels');
  window.dispatchEvent(new CustomEvent(NEW_CHANNEL_EVENT));
}

export function NextChannelsPage({ rest = [] }: { rest?: readonly string[] }) {
  const t = useT();
  const channelSlug = rest[0] ? rest[0].toLowerCase() : null;
  const agentsAvailable = useAgentsAvailable();
  const agentsSettled = useAgentsProbeSettled();
  const agentsProbeError = useAgentsProbeError();
  const channelState = useAgentChannels();
  const backend = useAgentsBackend(null);

  const [adding, setAdding] = useState(false);

  useEffect(() => {
    const take = () => {
      if (!newChannelAsked) return;
      newChannelAsked = false;
      setAdding(true);
      setFormError(null);
    };
    take();
    window.addEventListener(NEW_CHANNEL_EVENT, take);
    return () => window.removeEventListener(NEW_CHANNEL_EVENT, take);
  }, []);
  const [nameDraft, setNameDraft] = useState('');
  const [personaDraft, setPersonaDraft] = useState('');
  const [formBusy, setFormBusy] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [filterOpen, setFilterOpen] = useState(false);
  const [filterQuery, setFilterQuery] = useState('');
  const [confirmDelete, setConfirmDelete] = useState<AgentChannel | null>(null);

  const openChannel = (slug: string) => goPath('agents', 'channels', slug);

  // One channel stays today's page (#/agents/channels/<name>).
  useEffect(() => {
    if (channelSlug) window.location.replace(`#/agents/channels/${encodeURIComponent(channelSlug)}`); // no step of its own for Back
  }, [channelSlug]);

  const agentsFailed = !agentsAvailable && agentsProbeError.failed;
  const agentsLoading = !agentsAvailable && !agentsFailed && !agentsSettled;
  const agentsOff = (!agentsAvailable && !agentsFailed && agentsSettled) || (agentsAvailable && channelState.loaded && !channelState.allowed && !channelState.error);

  const channels = groupChannelsByType(channelState.channels).flatMap((group) => group.channels);
  const needle = filterQuery.trim().toLowerCase();
  const visible = needle
    ? channels.filter((c) => c.name.toLowerCase().includes(needle))
    : channels;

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

  const channelStateMark = (name: string): 'needs' | 'working' | 'waiting' | undefined => {
    const mine = backend.runs.filter((r) => r.channel === name);
    if (mine.some((r) => r.state === 'needs-input')) return 'needs';
    if (mine.some((r) => r.state === 'running')) return 'working';
    if (mine.some((r) => r.state === 'queued')) return 'waiting';
    return undefined;
  };

  return (
    <SurfaceLayout title={t('nextMenu.channels.title')} ownHeading>
      <div className="nx-page" data-next-page="channels">
        <h1 className="nx-title">{t('nextMenu.channels.title')}</h1>
        <p className="nx-subtitle">{t('nextMenu.channels.subtitle')}</p>

        {agentsLoading && (
          <p className="nx-empty" role="status" data-next-channels="loading">
            {t('nextMenu.channels.loading')}
          </p>
        )}

        {agentsFailed && (
          <EmptyHonest
            kind="unreachable"
            surface="channels"
            role="alert"
            rootProps={{ 'data-next-channels': 'error' }}
            message={t('nextMenu.channels.unknown')}
            action={(
              <button type="button" className="nx-btn" data-next-channels-retry="" onClick={agentsProbeError.retry}>
                {t('nextMenu.channels.retry')}
              </button>
            )}
          />
        )}

        {agentsOff && (
          <EmptyHonest
            kind="unreachable"
            surface="channels"
            rootProps={{ 'data-next-channels': 'unavailable' }}
            message={t('nextMenu.channels.unavailable')}
          />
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
              {channels.length > 0 && (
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
              <div className="nxm-find">
                <input
                  type="search"
                  className="nx-box-input nxm-find-input"
                  value={filterQuery}
                  onChange={(e) => setFilterQuery(e.target.value)}
                  placeholder={t('rail.agent.filterChannels')}
                  aria-label={t('rail.agent.filterChannels')}
                  data-next-channels-filter=""
                />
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

            {backend.error && (
              <div className="nx-unknown" role="alert" data-next-channels-runs-error="">
                <p className="m-0">{t('nextMenu.channels.runsUnknown')}</p>
              </div>
            )}

            {!channelState.loaded && (
              <p className="nx-empty" role="status" data-next-channels="loading">
                {t('nextMenu.channels.loading')}
              </p>
            )}

            {channelState.loaded && channelState.error && (
              <EmptyHonest
                kind="unreachable"
                surface="channels"
                role="alert"
                rootProps={{ 'data-next-channels': 'error' }}
                message={t('nextMenu.channels.unknown')}
                action={(
                  <button
                    type="button"
                    className="nx-btn"
                    data-next-channels-retry=""
                    onClick={() => void channelState.refresh()}
                  >
                    {t('nextMenu.channels.retry')}
                  </button>
                )}
              />
            )}

            {channelState.loaded && !channelState.error && visible.length === 0 && (
              <EmptyHonest
                kind="empty"
                surface="channels"
                message={needle ? t('nextMenu.channels.emptyMatch') : t('nextMenu.channels.empty')}
                messageProps={{ className: 'nx-reply', 'data-next-channels': 'empty' }}
              />
            )}

            {channelState.loaded && visible.length > 0 && (
              <div className="nx-group" data-next-channels-list="">
                {visible.map((ch) => {
                  const mark = channelStateMark(ch.name);
                  const note = firstSpecialtyLine(ch.personaPrompt);
                  return (
                    <div key={ch.id} data-next-channel-row={ch.name} className="nxm-row-wrap">
                      <a
                        href={`#/agents/channels/${encodeURIComponent(ch.name)}`}
                        className="nx-row flex-1 min-w-0 no-underline"
                        onClick={(e) => {
                          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                          e.preventDefault();
                          openChannel(ch.name);
                        }}
                      >
                        <span className="nx-mark" data-state={mark} aria-hidden />
                        <b className="nx-row-title inline-flex items-center gap-1.5 min-w-0">
                          <Hash className="size-3.5 shrink-0 opacity-70" aria-hidden />
                          <span className="truncate">{ch.name}</span>
                        </b>
                        {note && (
                          <small className="nx-row-meta nxm-channel-note">{note}</small>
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
