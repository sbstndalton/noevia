// Place-specific bodies for the side bar: Diary, Chat, Novie, Tasks, Code, Settings.
// Hard privacy rules enforced here:
// - Locked Novie: ONLY names of places, zero channel names, zero talk titles, zero passkey/task counts, zero mood/state.
// - Diary: strictly dates only (never a word, title, or word count), fetched only while inside Diary, discarded immediately.
// - Tasks: true counts only when unlocked and loaded; 0 or unknown = no number at all.
import { useContext, useEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode } from 'react';
import {
  AlertCircle,
  Archive,
  ArrowUpRight,
  Bot,
  CalendarClock,
  CalendarDays,
  Check,
  ChevronRight,
  Code2,
  Compass,
  Cpu,
  Folder,
  FolderOpen,
  Hash,
  History,
  KeyRound,
  Layers,
  ListChecks,
  LoaderCircle,
  MessageSquare,
  Plus,
  Sparkles,
} from 'lucide-react';
import { fetchDiaryMonth, fetchDiarySource } from '../../../shared/api';
import { splitDays } from '../../../shared/diary-data';
import { useTaskRuns } from '../tasks/task-runs';
import { runKey } from '../tasks/task-model';
import { useMakeOutputs } from '../../data/make-data';
import { useAgentsAvailable } from '../../data/agents-availability';
import { useAgentChannels } from '../../data/agents-channels';
import { useCodeTasksFeed } from '../../data/code-tasks';
import { useEngineStats } from '../../data/engine-status';
import { useFeature } from '../../data/features';
import { useHer } from '../../data/novie-mood';
import { novieTabOf } from '../../data/novie-tab';
import { useTasksOf } from '../../data/novie-tasks';
import { switchName, useServerSwitches } from '../../data/server-switches';
import { SessionContext } from '../../data/session';
import { shortAge, useWorkspace } from '../../data/workspace';
import { workspaceHash, type Workspace, type WorkspaceId } from '../../data/workspaces';
import { useT, type V2Key } from '../../i18n';
import { useSideContext } from './context';
import '../../i18n/engine';
import { formatCount, formatPct, formatLongDay } from '../../i18n/format';
import { settingsPageLabel, surfaceLabel } from '../../i18n/labels';
import '../../i18n/common';
import '../../i18n/diary';
import '../../i18n/next';
import '../../i18n/nextTasks';
import '../../i18n/projects';
import '../../i18n/settings';
import '../../i18n/shell';
import { useTaskLights } from '../../lib/dots/task-lights';
import { requestArchivedList } from '../../lib/entry-routes';
import { isFeaturePlace, switchesFor } from '../../lib/feature-places';
import { adminKeywords, searchSettingsPages, SETTINGS_ADMIN_ONLY, SETTINGS_GROUPS, SETTINGS_KEYWORDS, withLocalWords, type AppearanceGroup, type SettingsGroupId, type SettingsPageName } from '../../lib/settings-search';
import { useIsMobile } from '../../lib/use-mobile';
import { CodeList } from '../../shell/CodeList';
import { RECENT_RUNS, useRecentRuns } from '../../shell/agent-recent';
import { useHash, useSubroute, type Surface } from '../../shell/routes';
import { activeRouteForSwitch, isCutoverAtRoot, isTasksEnabledOnToday, recordFrontChoice, todayFrontUrl } from '../../lib/front-switch';
import { NovieThingsRailRows } from '../../surfaces/NovieThings';
import { TASKS_SUB } from '../../shell/nav-list';
import { selectSettingsPage, settingsSlug } from '../../shell/settings-nav';
import { herState } from '../her-state';
import { onDiaryDay, openDiary } from '../diary/open';
import { requestNewChannel } from '../menu/channels';
import { NextIcon, type NextIconName } from '../icons';
import { MORE_SUB, menuPageOf, type MenuPage } from '../menu/pages';
import {
  diaryDatesOnly,
  getSettingsBackHash,
  groupChannelsByType,
  isDiaryChannel,
  groupChatsByDay,
  matchesQuery,
  taskCountsOf,
  type ChannelWorkType,
} from './model';
import { openTasksTarget, type TasksTarget } from './tasks-nav';

export interface SidePlacesProps {
  hers: boolean;
  locked: boolean;
  page: Surface | null;
  sub: readonly string[];
  app: WorkspaceId | null;
  places: { screen: boolean; place: boolean; projects: boolean; spaces: boolean; assistants: boolean; agents: boolean; code?: boolean };
  apps: readonly Workspace[];
  query: string;
  onGo?: () => void;
}

const more = (page: MenuPage): string => `#/agents/${MORE_SUB}/${page}`;

/** Leading icon slot rendered ONLY when a row actually has an icon or lead — zero ghost blank gutters. */
function Row({
  id,
  icon,
  lead,
  to,
  lit,
  onGo,
  onPress,
  small,
  trailing,
  children,
}: {
  id: string;
  icon?: NextIconName;
  lead?: ReactNode;
  to: string;
  lit?: boolean;
  onGo?: () => void;
  onPress?: (e: MouseEvent<HTMLAnchorElement>) => void;
  small?: string;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  const hasLead = Boolean(lead || icon);
  return (
    <a
      href={to}
      className="nx-line nx-side-line"
      data-next-line={id}
      data-no-icon={hasLead ? undefined : ''}
      aria-current={lit ? 'page' : undefined}
      onClick={(e) => {
        onPress?.(e);
        onGo?.();
      }}
    >
      {hasLead && (
        <span className="nx-side-lead" aria-hidden="true">{lead ?? (icon ? <NextIcon name={icon} /> : null)}</span>
      )}
      <span className="nx-side-label">{children}</span>
      {small && <small>{small}</small>}
      {trailing}
    </a>
  );
}

/** Strict Diary sidebar: Today, Calendar, Files, and (ONLY while unlocked) recent ISO dates.
 *  Search lives once in the Head field ("Find a day").
 *  While locked (or checking), DiaryRecentDays is NOT mounted at all: zero requests to /api/diary/source or /api/diary/today.
 *  Text values from fetchDiaryMonth are discarded immediately; only valid ISO YYYY-MM-DD dates are kept. */
function DiaryRecentDays({ query, onGo }: { query: string; onGo?: () => void }) {
  const t = useT();
  const [dates, setDates] = useState<string[] | null>(null);
  const [failed, setFailed] = useState(false);
  const told = useRef(new Map<string, boolean>());
  const withTold = (list: readonly string[]) =>
    diaryDatesOnly([
      ...list.filter((d) => told.current.get(d) !== false),
      ...[...told.current].filter(([, has]) => has).map(([d]) => d),
    ]).slice(0, 14);

  useEffect(() => {
    let live = true;
    setFailed(false);
    fetchDiarySource()
      .then(async (src) => {
        if (!live) return;
        const newestMonths = [...new Set(src.months.map((m) => m.id))].sort((a, b) => b.localeCompare(a)).slice(0, 2);
        const collected: string[] = [];
        for (const monthId of newestMonths) {
          if (!live) return;
          const corpus = await fetchDiaryMonth(monthId);
          if (!live) return;
          // Immediately extract ONLY date keys and discard corpus.todayLog.
          const keys = Object.keys(splitDays(corpus.todayLog ?? ''));
          collected.push(...keys);
        }
        if (!live) return;
        setDates(withTold(diaryDatesOnly(collected)));
      })
      .catch(() => { if (live) { setFailed(true); setDates([]); } });
    return () => { live = false; };
  }, []);

  // Live updates when a day is saved or deleted inside the Diary: only a date and boolean pass here.
  // Keep null as null while still reading, and apply queued day signals once the months arrive.
  useEffect(() => onDiaryDay((day, has) => {
    told.current.set(day, has);
    setDates((prev) => (prev ? withTold(prev) : null));
  }), []);

  const visibleDates = useMemo(() => {
    if (!dates) return [];
    return dates.filter((d) => matchesQuery(d, query, t.locale) || matchesQuery(formatLongDay(new Date(`${d}T12:00:00`), false, t.locale), query, t.locale));
  }, [dates, query, t.locale]);

  return (
    <>
      <h2 className="nx-cat">{t('next.side.recentDays')}</h2>
      {dates === null && <p className="nx-side-note">{t('common.loading')}</p>}
      {failed && <p className="nx-side-note">{t('next.unknown')}</p>}
      {dates !== null && !failed && visibleDates.length === 0 && <p className="nx-side-note">{t('next.side.noDays')}</p>}
      {visibleDates.map((iso) => {
        const label = formatLongDay(new Date(`${iso}T12:00:00`), false, t.locale);
        return (
          <button
            key={iso}
            type="button"
            className="nx-line nx-side-line"
            data-next-line={`diary-day:${iso}`}
            data-diary-date={iso}
            data-no-icon=""
            onClick={() => { openDiary({ day: iso }); onGo?.(); }}
          >
            <span className="nx-side-label">{label}</span>
          </button>
        );
      })}
    </>
  );
}

export function DiarySideBody({ locked, page, sub, query, onGo }: { locked: boolean; page: Surface | null; sub: readonly string[]; query: string; onGo?: () => void }) {
  const t = useT();
  const activeSub = page === 'diary' ? sub[0] ?? '' : '';

  const allLinks: { id: string; label: string; to: string; lit: boolean; lead: ReactNode; wish?: 'today' | 'calendar' | 'earlier' }[] = [
    { id: 'diary-today', label: t('diary.cal.today'), to: '#/diary', lit: page === 'diary' && !activeSub, lead: <NextIcon name="diary" />, wish: 'today' },
    { id: 'diary-calendar', label: t('diary.cal.calendar'), to: '#/diary', lit: false, lead: <CalendarDays size={16} strokeWidth={1.75} />, wish: 'calendar' },
    { id: 'diary-on-this-day', label: t('next.side.onThisDay'), to: '#/diary', lit: false, lead: <History size={16} strokeWidth={1.75} />, wish: 'earlier' },
    { id: 'diary-files', label: t('diary.tab.files'), to: '#/diary/files', lit: activeSub === 'files', lead: <FolderOpen size={16} strokeWidth={1.75} /> },
  ];
  const links = allLinks.filter((x) => matchesQuery(x.label, query, t.locale));

  return (
    <div data-side-body="diary" data-side-locked={locked ? 'true' : undefined}>
      {links.map((item) => (
        <a
          key={item.id}
          href={item.to}
          className="nx-line nx-side-line"
          data-next-line={item.id}
          aria-current={item.lit ? 'page' : undefined}
          onClick={(e) => {
            if (item.wish) {
              e.preventDefault();
              openDiary(item.wish);
            }
            onGo?.();
          }}
        >
          <span className="nx-side-lead" aria-hidden="true">{item.lead}</span>
          <span className="nx-side-label">{item.label}</span>
        </a>
      ))}
      {!locked && <DiaryRecentDays query={query} onGo={onGo} />}
    </div>
  );
}

/** Chat (a model): New chat, pinned and recent chats by day, folders (Projects, Spaces, Assistants, Make, other apps), Models. */
export function ChatSideBody({ hers, page, sub, app, places, apps, query, onGo }: SidePlacesProps) {
  const t = useT();
  const engine = useEngineStats();
  const { chats, projects } = useWorkspace();
  const [allProjects, setAllProjects] = useState(false);
  const [openBuckets, setOpenBuckets] = useState<Partial<Record<'pinned' | 'today' | 'yesterday' | 'earlier', boolean>>>({});
  const buckets = useMemo(() => {
    const filtered = chats.filter((c) => !c.archived && c.title && matchesQuery(c.title, query, t.locale));
    return groupChatsByDay(filtered);
  }, [chats, query, t.locale]);
  const openChatId = page === 'chat' ? sub[0] ?? null : null;
  const on = (surface: Surface) => page === surface;
  const searching = Boolean(query.trim());
  const matchingProjects = projects.filter((p) => !p.archived && matchesQuery(p.name, query, t.locale));
  const PROJECT_CAP = 6;
  const CHAT_CAP = 12;
  const visibleProjects = allProjects || searching ? matchingProjects : matchingProjects.slice(0, PROJECT_CAP);
  const moreProjects = !searching && matchingProjects.length > PROJECT_CAP;

  const renderBucket = (key: 'pinned' | 'today' | 'yesterday' | 'earlier', heading: string, list: typeof chats) => {
    if (list.length === 0) return null;
    const expanded = Boolean(openBuckets[key]) || searching;
    const shown = expanded ? list : list.slice(0, CHAT_CAP);
    const hasMore = !searching && list.length > CHAT_CAP;
    return (
      <>
        <h2 className="nx-cat">{heading}</h2>
        {shown.map((c) => (
          <Row
            key={c.id}
            id={`chat:${c.id}`}
            to={`#/chat/${encodeURIComponent(c.id)}`}
            lit={openChatId === c.id}
            small={shortAge(c.updatedAt)}
            onGo={onGo}
          >
            {c.title}
          </Row>
        ))}
        {hasMore && (
          <button
            type="button"
            className="nx-line nx-side-line nx-side-more"
            data-next-line={`chat-more:${key}`}
            data-no-icon=""
            aria-expanded={Boolean(openBuckets[key])}
            onClick={() => setOpenBuckets((prev) => ({ ...prev, [key]: !prev[key] }))}
          >
            <span className="nx-side-label">{openBuckets[key] ? t('rail.agent.showLessSessions') : t('shell.workspaces.noviesPlace.showMore')}</span>
          </button>
        )}
      </>
    );
  };

  return (
    <div data-side-body="chat">
      <Row id="model" icon="chat" to="#/chat" lit={on('chat') && !openChatId} onGo={onGo}>{t('rail.newChat')}</Row>

      {renderBucket('pinned', t('next.side.pinned'), buckets.pinned)}
      {renderBucket('today', t('diary.cal.today'), buckets.today)}
      {renderBucket('yesterday', t('next.side.yesterday'), buckets.yesterday)}
      {renderBucket('earlier', t('next.menu.earlier'), buckets.earlier)}

      {hers && matchesQuery(t('next.menu.earlierTalks'), query, t.locale) && (
        <Row id="chat-earlier" lead={<History size={16} strokeWidth={1.75} />} to={more('earlier')} lit={page === 'agents' && sub[0] === MORE_SUB && sub[1] === 'earlier'} onGo={onGo}>{t('next.menu.earlierTalks')}</Row>
      )}
      {hers && matchesQuery(t('rail.archivedChats'), query, t.locale) && (
        <Row
          id="chat-archived"
          lead={<Archive size={16} strokeWidth={1.75} />}
          to={more('earlier')}
          onPress={() => { requestArchivedList(); }}
          onGo={onGo}
        >
          {t('rail.archivedChats')}
        </Row>
      )}

      <h2 className="nx-cat">{t('next.menu.workspace')}</h2>
      {places.projects && matchesQuery(surfaceLabel(t, 'projects'), query, t.locale) && (
        <Row id="projects" lead={<Folder size={16} strokeWidth={1.75} />} to="#/projects" lit={on('projects') && !sub[0]} onGo={onGo}>{surfaceLabel(t, 'projects')}</Row>
      )}
      {visibleProjects.map((p) => (
        <Row key={p.id} id={`project:${p.id}`} to={`#/projects/${encodeURIComponent(p.id)}`} lit={page === 'projects' && sub[0] === p.id} onGo={onGo}>{p.name}</Row>
      ))}
      {moreProjects && (
        <button
          type="button"
          className="nx-line nx-side-line nx-side-more"
          data-next-line="projects-more"
          data-no-icon=""
          aria-expanded={allProjects}
          onClick={() => setAllProjects((v) => !v)}
        >
          <span className="nx-side-label">{allProjects ? t('rail.agent.showLessSessions') : t('shell.workspaces.noviesPlace.showMore')}</span>
        </button>
      )}
      {!hers && places.agents && matchesQuery(surfaceLabel(t, 'agents'), query, t.locale) && (
        <Row id="agents" lead={<Sparkles size={16} strokeWidth={1.75} />} to="#/agents" lit={page === 'agents' && !sub[0]} onGo={onGo}>{surfaceLabel(t, 'agents')}</Row>
      )}
      {places.spaces && matchesQuery(surfaceLabel(t, 'spaces'), query, t.locale) && (
        <Row id="spaces" lead={<Layers size={16} strokeWidth={1.75} />} to="#/spaces" lit={on('spaces')} onGo={onGo}>{surfaceLabel(t, 'spaces')}</Row>
      )}
      {places.assistants && matchesQuery(surfaceLabel(t, 'assistants'), query, t.locale) && (
        <Row id="assistants" lead={<Bot size={16} strokeWidth={1.75} />} to="#/assistants" lit={on('assistants')} onGo={onGo}>{surfaceLabel(t, 'assistants')}</Row>
      )}
      {matchesQuery(t('shell.make.title'), query, t.locale) && (
        <Row id="make" lead={<Sparkles size={16} strokeWidth={1.75} />} to="#/make" lit={on('make')} onGo={onGo}>{t('shell.make.title')}</Row>
      )}
      {apps.filter((w) => matchesQuery(w.name, query, t.locale)).map((w) => (
        <Row key={w.id} id={w.id} to={workspaceHash(w.id)} lit={app === w.id} onGo={onGo}>{w.name}</Row>
      ))}

      <h2 className="nx-cat">{t('next.menu.you')}</h2>
      {matchesQuery(surfaceLabel(t, 'engine'), query, t.locale) && (
        <Row
          id="models"
          lead={<Cpu size={16} strokeWidth={1.75} />}
          to="#/engine"
          lit={on('engine') || on('ai')}
          small={!engine ? undefined : t(engine.up === false ? 'next.menu.down' : 'next.menu.ready')}
          onGo={onGo}
        >
          {surfaceLabel(t, 'engine')}
        </Row>
      )}
    </div>
  );
}

function channelTypeIcon(type: ChannelWorkType): ReactNode {
  switch (type) {
    case 'code': return <Code2 size={13} strokeWidth={1.8} aria-hidden="true" />;
    case 'tasks': return <ListChecks size={13} strokeWidth={1.8} aria-hidden="true" />;
    case 'chat': return <MessageSquare size={13} strokeWidth={1.8} aria-hidden="true" />;
    case 'novie': return <Sparkles size={13} strokeWidth={1.8} aria-hidden="true" />;
    case 'general': return <Hash size={13} strokeWidth={1.8} aria-hidden="true" />;
  }
}

function channelTypeLabel(type: ChannelWorkType, t: ReturnType<typeof useT>): string {
  switch (type) {
    case 'code': return surfaceLabel(t, 'code');
    case 'tasks': return t('next.bar.tasks');
    case 'chat': return t('next.bar.chat');
    case 'novie': return t('shell.mode.novie');
    case 'general': return t('settingsPage.general');
  }
}

/** Channels grouped cleanly by type of work (`code`, `tasks`, `chat`, `novie`, `general`).
 *  Flat calm rows matching v44 (no heavy boxed/indented tree borders); active channel shows a subtle 4x18px left accent bar.
 *  Activity dot renders ONLY when channel metadata truthfully signals activity/unread.
 *  Never mounted while Novie is locked; sealed Diary channels are strictly excluded by `groupChannelsByType`. */
function UnlockedChannels({ open, query, onGo }: { open: string | null; query: string; onGo?: () => void }) {
  const t = useT();
  const { channels, allowed } = useAgentChannels();
  const groups = useMemo(() => {
    if (!allowed) return [];
    const matched = channels.filter((c) => !isDiaryChannel(c)).filter((c) => matchesQuery(c.name, query, t.locale));
    return groupChannelsByType(matched);
  }, [allowed, channels, query, t.locale]);
  if (!allowed || groups.length === 0) return null;
  return (
    <div className="nx-ch-groups" data-channel-groups="">
      {groups.map((group) => (
        <div key={group.type} className="nx-ch-group" data-channel-type={group.type}>
          <div className="nx-ch-group-label" data-channel-group-label={group.type}>
            {channelTypeIcon(group.type)}
            <span>{channelTypeLabel(group.type, t)}</span>
            <span className="nx-ch-group-count" aria-hidden="true">{formatCount(group.channels.length)}</span>
          </div>
          <div className="nx-ch-group-list">
            {group.channels.map((c) => {
              const meta = c as { active?: boolean; unread?: number };
              const hasActivity = Boolean(meta.active || (typeof meta.unread === 'number' && meta.unread > 0));
              return (
                <Row
                  key={c.name}
                  id={`channel:${c.name}`}
                  lead={channelTypeIcon(group.type)}
                  to={`#/agents/channels/${encodeURIComponent(c.name)}`}
                  lit={open === c.name.toLowerCase()}
                  trailing={hasActivity ? <span className="nx-ch-dot" aria-hidden="true" /> : null}
                  onGo={onGo}
                >
                  {c.name}
                </Row>
              );
            })}
          </div>
        </div>
      ))}
    </div>
  );
}

function EngineContext() {
  const t = useT();
  const reading = useSideContext();
  if (!reading) return null;
  return (
    <div className="nx-side-context" data-context-mode={reading.mode}>
      <span className="nx-side-brain">
        <i aria-hidden="true" />{reading.mode === 'split' && <i aria-hidden="true" />}
        {t(reading.mode === 'split' ? 'next.context.split' : 'next.context.single')}
      </span>
      {reading.slots.map(({ id, percent }) => {
        const label = reading.mode === 'split' || reading.slots.length > 1
          ? t('engine.slots.name', { n: String(id + 1) }) : t('engine.slots.context');
        return (
          <div key={id} role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
            <span>{label}</span> <span>{t('next.context.full', { value: formatPct(percent) })}</span>
            <div className="nx-side-track"><div style={{ width: `${percent}%` }} /></div>
          </div>
        );
      })}
    </div>
  );
}

function UnlockedHerFoot() {
  const t = useT();
  const state = useHer();
  const her = herState(state, useTaskLights());
  const engine = useFeature('engineView').on;
  const admin = useContext(SessionContext)?.user.role === 'admin';
  if (!her || her === 'next.unknown') return null;
  return <div className="nx-menu-foot" data-next-menu-foot="">
    <b>{t(her)}</b>
    {state.at === 'open' && state.mood === 'awake' && engine && admin && <EngineContext />}
  </div>;
}

function AgentsRecentSessions({ activeRun, query, onGo }: { activeRun: string | null; query: string; onGo?: () => void }) {
  const t = useT();
  const recent = useRecentRuns();
  const [showAll, setShowAll] = useState(false);
  const filtered = useMemo(() => (recent ?? []).filter((r) => matchesQuery(r.title, query, t.locale)), [recent, query, t.locale]);
  if (filtered.length === 0) return null;
  const searching = Boolean(query.trim());
  const visible = showAll || searching ? filtered : filtered.slice(0, RECENT_RUNS);
  const hasMore = !searching && filtered.length > RECENT_RUNS;
  return (
    <section aria-label={t('rail.agent.sessions')} data-agent-recent="" data-agent-sessions="">
      <h2 className="nx-cat">{t('rail.agent.sessions')}</h2>
      {visible.map((r) => (
        <Row
          key={r.id}
          id={`run:${r.id}`}
          to={`#/agents/tasks/${encodeURIComponent(r.id)}`}
          lit={activeRun === r.id}
          small={r.createdAt ? shortAge(r.createdAt) : undefined}
          onGo={onGo}
        >
          {r.title}
        </Row>
      ))}
      {hasMore && (
        <button
          type="button"
          className="nx-line nx-side-line nx-side-more"
          data-next-line="sessions-more"
          data-no-icon=""
          aria-expanded={showAll}
          onClick={() => setShowAll((v) => !v)}
        >
          <span className="nx-side-label">{showAll ? t('rail.agent.showLessSessions') : t('rail.agent.showAllSessions')}</span>
        </button>
      )}
    </section>
  );
}

/** Novie place: Our talk, open Things (NovieThingsRailRows), Earlier chats link, Channels grouped by type, What she made, Her screen, Her place, What opens her.
 *  Generic Chat-with-a-model threads stay in ChatSideBody rather than cluttering Novie's sidebar.
 *  Non-Novie agents accounts (!hers && places.agents): Tasks, Channels, Recent sessions (item 6).
 *  LOCKED: ONLY names of places, NEVER channel names, channel groups/counts, open things, passkey counts, Live badge, or mood/state footer. */
export function NovieSideBody({ hers, locked, page, sub, app, places, query, onGo, tasksCount, desktop }: SidePlacesProps & { tasksCount?: number | null; desktop?: boolean }) {
  const t = useT();
  const { keys } = useHer();
  const at = page === 'agents' ? menuPageOf(sub) : null;
  const keep = (label: string) => matchesQuery(label, query, t.locale);

  if (!hers) {
    if (!places.agents) return <div data-side-body="novie" />;
    const activeChannel = page === 'agents' && sub[0] === 'channels' ? (sub[1] ?? '').toLowerCase() : null;
    const activeRun = page === 'agents' && sub[0] === 'tasks' && sub[1] ? sub[1] : null;
    return (
      <div data-side-body="agents">
        {keep(t('rail.agent.tasks')) && (
          <Row id="agents-tasks" icon="tasks" to="#/agents/tasks" lit={page === 'agents' && sub[0] === 'tasks' && !activeRun} onGo={onGo}>{t('rail.agent.tasks')}</Row>
        )}
        <h2 className="nx-cat">{t('next.menu.channels')}</h2>
        <UnlockedChannels open={activeChannel} query={query} onGo={onGo} />
        <AgentsRecentSessions activeRun={activeRun} query={query} onGo={onGo} />
      </div>
    );
  }

  if (desktop && at === 'made') return <div data-side-body="made">{!locked && <MakeList query={query} />}</div>;
  if (desktop && app === 'novie-computer') return <div data-side-body="screen">{!locked && <UnlockedHerFoot />}</div>;
  return (
    <div data-side-body="novie" data-side-locked={locked ? 'true' : undefined}>
      {!desktop && keep(t('next.bar.thread')) && (
        <Row id="our-talk" icon="chat" to="#/agents" lit={page === 'agents' && sub.length === 0} onGo={onGo}>{t('next.bar.thread')}</Row>
      )}
      {!desktop && keep(t('next.bar.tasks')) && (
        <Row id="our-tasks" icon="tasks" to={`#/agents/${TASKS_SUB}`} onGo={onGo}
          trailing={!locked && typeof tasksCount === 'number' && tasksCount > 0 ? <span className="nx-side-count" data-side-wait="tasks">{formatCount(tasksCount)}</span> : null}>
          {t('next.bar.tasks')}
        </Row>
      )}
      {!locked && <NovieThingsRailRows onNavigate={() => onGo?.()} />}
      {keep(t('next.menu.earlierTalks')) && (
        <Row id="earlier" lead={<History size={16} strokeWidth={1.75} />} to={more('earlier')} lit={at === 'earlier'} onGo={onGo}>{t('next.menu.earlierTalks')}</Row>
      )}

      {!locked && <div className="nx-ch-head">
        <h2 className="nx-cat">{t('next.menu.channels')}</h2>
        {keep(t('next.menu.newChannel')) && (
          <button
            type="button"
            className="nx-ch-add-btn"
            data-next-line="channels-new"
            aria-label={t('next.menu.newChannel')}
            title={t('next.menu.newChannel')}
            onClick={() => { requestNewChannel(); onGo?.(); }}
          >
            <Plus size={15} strokeWidth={1.9} aria-hidden="true" />
          </button>
        )}
      </div>}
      {!locked && <UnlockedChannels open={page === 'agents' && sub[0] === 'channels' ? (sub[1] ?? '').toLowerCase() : null} query={query} onGo={onGo} />}
      {keep(t('next.menu.allChannels')) && (
        <Row id="channels" lead={<Hash size={16} strokeWidth={1.75} />} to={more('channels')} lit={at === 'channels'} onGo={onGo}>{t('next.menu.allChannels')}</Row>
      )}

      <div className="nx-side-sep" aria-hidden="true" />
      {!desktop && keep(t('next.menu.made')) && (
        <Row id="made" icon="made" to={more('made')} lit={at === 'made'} onGo={onGo}>{t('next.menu.made')}</Row>
      )}
      {!desktop && places.screen && keep(t('next.menu.screen')) && (
        <Row
          id="screen"
          icon="screen"
          to={workspaceHash('novie-computer')}
          lit={app === 'novie-computer'}
          trailing={!locked ? <span className="nx-side-live-dot" aria-hidden="true" /> : null}
          onGo={onGo}
        >
          {t('next.menu.screen')}
        </Row>
      )}
      {places.place && keep(t('next.menu.place')) && (
        <Row id="place" lead={<Compass size={16} strokeWidth={1.75} />} to={workspaceHash('novies-place')} lit={app === 'novies-place'} onGo={onGo}>{t('next.menu.place')}</Row>
      )}
      {keep(t('next.menu.opens')) && (
        <Row
          id="opens"
          lead={<KeyRound size={16} strokeWidth={1.75} />}
          to={more('opens')}
          lit={at === 'opens'}
          small={!locked && keys ? (keys.news ? t('rail.hers.newKey') : t.plural('next.menu.devices', keys.count)) : undefined}
          onGo={onGo}
        >
          {t('next.menu.opens')}
        </Row>
      )}

      {!locked && <UnlockedHerFoot />}
    </div>
  );
}

/** Tasks place: Needs you, Working, Waiting, Ready to look at, Done (true count > 0 only; 0 or unknown = NO number), On a schedule, Add a task. */
function MakeList({ query }: { query: string }) {
  const userId = useContext(SessionContext)?.user.id ?? '';
  const { outputs } = useMakeOutputs(useAgentsAvailable(), userId);
  return outputs.filter((item) => matchesQuery(item.title, query)).map((item) => (
    <Row key={item.id} id={`output:${item.id}`} to={more('made') + '/' + encodeURIComponent(item.id)}>{item.title}</Row>
  ));
}

function TaskLinks({ store, query }: { store: ReturnType<typeof novieTabOf>['tasks']; query: string }) {
  const state = useTasksOf(store), { runs } = useTaskRuns();
  const rows = [...(state.list?.rows ?? []), ...runs.map((run) => ({ task: runKey(run.id), title: run.title }))];
  return rows.filter((row) => matchesQuery(row.title, query)).map(({ task, title }) =>
    <Row key={task} id={`task:${task}`} to={`#/agents/${TASKS_SUB}/${encodeURIComponent(task)}`}>{title}</Row>);
}

export function TasksSideBody({ locked, query, onGo, desktop }: { desktop?: boolean; locked: boolean; query: string; onGo?: () => void }) {
  const userId = useContext(SessionContext)?.user.id ?? '';
  const tab = useMemo(() => (!locked && userId ? novieTabOf(userId) : null), [locked, userId]);
  const counts = tab ? <TasksCountsList store={tab.tasks} locked={locked} query={query} onGo={onGo} /> : <TasksStaticList query={query} onGo={onGo} />;
  const t = useT();
  if (desktop) return <div data-side-body="tasks">{tab && <TaskLinks store={tab.tasks} query={query} />}</div>;
  return <div data-side-body="tasks">
    <Row id="tasks-thread" icon="back" to="#/agents" onGo={onGo}>{t('next.bar.thread')}</Row>
    {counts}
  </div>;
}

function TasksStaticList({ query, onGo, counts = null }: { query: string; onGo?: () => void; counts?: ReturnType<typeof taskCountsOf> }) {
  const t = useT();
  const baseHash = `#/agents/${TASKS_SUB}`;
  const rows: { id: string; target: TasksTarget; label: string; count: number | null; tone?: 'needs' | 'ready'; lead: ReactNode }[] = [
    { id: 'tasks-needs', target: 'needs_you', label: t('nextTasks.g.needs_you'), count: counts?.needsYou ?? null, tone: 'needs', lead: <AlertCircle size={16} strokeWidth={1.75} /> },
    { id: 'tasks-working', target: 'working', label: t('nextTasks.g.working'), count: counts ? counts.working + counts.waiting : null, lead: <LoaderCircle size={16} strokeWidth={1.75} /> },
    { id: 'tasks-done', target: 'done', label: t('nextTasks.g.done'), count: counts ? counts.done + counts.ready : null, lead: <Check size={16} strokeWidth={1.75} /> },
  ];
  const visible = rows.filter((r) => matchesQuery(r.label, query, t.locale));
  const extraRows: { id: string; target: TasksTarget; label: string; lead: ReactNode }[] = [
    { id: 'tasks-schedule', target: 'schedule', label: t('nextTasks.g.schedule'), lead: <CalendarClock size={16} strokeWidth={1.75} /> },
    { id: 'tasks-add', target: 'add', label: t('nextTasks.add'), lead: <Plus size={16} strokeWidth={1.8} /> },
  ];
  const extra = extraRows.filter((r) => matchesQuery(r.label, query, t.locale));

  const jump = (target: TasksTarget) => (e: MouseEvent<HTMLAnchorElement>) => {
    e.preventDefault();
    openTasksTarget(target);
  };

  return (
    <>
      {visible.map((r) => (
        <Row
          key={r.id}
          id={r.id}
          lead={r.lead}
          to={baseHash}
          onGo={onGo}
          onPress={jump(r.target)}
          trailing={r.count !== null && r.count > 0 ? (
            <span className="nx-side-count" data-tone={r.tone} data-task-count-for={r.id}>{formatCount(r.count)}</span>
          ) : null}
        >
          {r.label}
        </Row>
      ))}
      {extra.length > 0 && <div className="nx-side-sep" aria-hidden="true" />}
      {extra.map((r) => (
        <Row key={r.id} id={r.id} lead={r.lead} to={baseHash} onGo={onGo} onPress={jump(r.target)}>
          {r.label}
        </Row>
      ))}
    </>
  );
}

function TasksCountsList({ store, locked, query, onGo }: { store: ReturnType<typeof novieTabOf>['tasks']; locked: boolean; query: string; onGo?: () => void }) {
  const state = useTasksOf(store);
  const counts = taskCountsOf({ locked, on: state.on, lost: state.lost, unloaded: state.unloaded, rows: state.list?.rows });
  return <TasksStaticList query={query} onGo={onGo} counts={counts} />;
}

/** Code place: New thread, Open Code, and the full shared CodeList (waiting-first order, project filter, waitsElsewhere, Show all, notes, Try again). */
export function CodeSideBody({ page, sub, query, onGo }: { page: Surface | null; sub: readonly string[]; query: string; onGo?: () => void }) {
  const t = useT();
  const isAdmin = useContext(SessionContext)?.user.role === 'admin';
  useCodeTasksFeed(true);

  return (
    <div data-side-body="code" data-next-code-list="">
      {isAdmin && matchesQuery(t('projects.code.newTask'), query, t.locale) && (
        <Row id="code-new" icon="code" to="#/code/new" lit={page === 'code' && (!sub[0] || sub[0] === 'new')} onGo={onGo}>{t('projects.code.newTask')}</Row>
      )}
      <Row id="code-room" lead={<ArrowUpRight size={16} strokeWidth={1.75} />} to="#/agents/more/code" lit={page === 'agents' && sub[0] === 'more' && sub[1] === 'code'} onGo={onGo}>{t('next.side.codeHome')}</Row>
      <div className="nx-side-sep" aria-hidden="true" />
      <CodeList surface={page} onNavigate={onGo} member={!isAdmin} />
    </div>
  );
}

const GROUP_LABEL: Record<SettingsGroupId, V2Key> = {
  'accounts-ai': 'settings.cat.accountsAi',
  'chat-assistant': 'settings.cat.chatAssistant',
  appearance: 'settings.cat.appearance',
  'agents-automation': 'settings.cat.agentsAutomation',
  'privacy-data': 'settings.cat.privacyData',
  system: 'settings.cat.system',
};

const GROUP_SUB: Record<SettingsGroupId, V2Key> = {
  'accounts-ai': 'settings.cat.accountsAiSub',
  'chat-assistant': 'settings.cat.chatAssistantSub',
  appearance: 'settings.cat.appearanceSub',
  'agents-automation': 'settings.cat.agentsAutomationSub',
  'privacy-data': 'settings.cat.privacyDataSub',
  system: 'settings.cat.systemSub',
};

/** Settings lives in the side bar: Back on top returns to the previous place; sections match SETTINGS_GROUPS with old addresses preserved.
 *  Reuses searchSettingsPages + keywords + local words + admin switch-name search from SettingsPage.tsx (item 3). */
export function SettingsSideBody({ query, onBack, onGo }: { query: string; onBack: () => void; onGo?: () => void }) {
  const t = useT();
  const isMobile = useIsMobile();
  const slug = useSubroute();
  const session = useContext(SessionContext);
  const userId = session?.user.id ?? '';
  const isAdmin = session?.user.role === 'admin';
  const currentHash = useHash();
  const fromRootCutover = isCutoverAtRoot();
  const todayHref = todayFrontUrl(activeRouteForSwitch(currentHash, getSettingsBackHash()), {
    cutoverAtRoot: fromRootCutover,
    tasksEnabledOnToday: isTasksEnabledOnToday(userId),
  });
  const mailOn = useFeature('mail').on;
  const switches = useServerSwitches(isAdmin);
  const canSee = (p: SettingsPageName) => (p === 'Mods' ? false : p === 'Mail' ? mailOn : isAdmin || !(SETTINGS_ADMIN_ONLY as readonly string[]).includes(p));
  const pageLabel = (p: SettingsPageName) => settingsPageLabel(t, p);

  const localWords: Record<AppearanceGroup, string> = {
    themes: t('settings.words.themes'),
    colors: t('settings.words.colors'),
    fonts: t('settings.words.fonts'),
    shape: t('settings.words.shape'),
    transparency: t('settings.words.transparency'),
  };
  const switchWords = (page: string) => (isFeaturePlace(page) ? switchesFor(page, switches.list) : []).flatMap((f) => [switchName(f), f.label, t('settingsPage.features')]);
  const keywords = withLocalWords(
    isAdmin ? adminKeywords((page) => switchWords(page)) : SETTINGS_KEYWORDS,
    { Appearance: Object.values(localWords).join(' '), General: t('settings.words.motion'), Mail: t('settings.words.mail') },
  );
  const sidebarPages = SETTINGS_GROUPS.flatMap((g) => g.pages).filter(canSee);
  const pageMatches = searchSettingsPages(sidebarPages, query, pageLabel, keywords);
  const matchByPage = new Map(pageMatches.map((m) => [m.page, m]));

  const pick = (pageName: SettingsPageName) => {
    selectSettingsPage(pageName);
    if (isMobile) onGo?.();
  };

  return (
    <div data-side-body="settings">
      <button type="button" className="nx-side-back" data-next-line="settings-back" onClick={() => { onBack(); onGo?.(); }}>
        <NextIcon name="back" />
        <span className="nx-side-label">{t('common.back')}</span>
      </button>
      {SETTINGS_GROUPS.map((group) => {
        const groupLabel = t(GROUP_LABEL[group.id]);
        const groupMatches = group.pages
          .filter((p) => canSee(p))
          .flatMap((p) => {
            const hit = matchByPage.get(p);
            if (hit) return [hit];
            if (query.trim() && matchesQuery(groupLabel, query, t.locale)) return [{ page: p, byName: false, via: null }];
            return [];
          });
        if (!groupMatches.length) return null;
        return (
          <section key={group.id} aria-label={groupLabel} data-side-settings-group={group.id} className="nx-side-set-group">
            <h2 className="nx-cat">{groupLabel}</h2>
            <p className="nx-side-set-sub">{t(GROUP_SUB[group.id])}</p>
            {groupMatches.map(({ page: p, via }) => {
              const id = settingsSlug(p);
              return (
                <button
                  key={p}
                  type="button"
                  className="nx-line nx-side-line nx-side-set-row"
                  data-next-line={`settings:${id}`}
                  data-no-icon=""
                  aria-current={slug === id ? 'page' : undefined}
                  aria-describedby={via ? `nx-settings-match-${id}` : undefined}
                  onClick={() => pick(p)}
                >
                  <span className="nx-side-label">
                    {pageLabel(p)}
                    {via && <small id={`nx-settings-match-${id}`} className="nx-side-match">{t('rail.matchesWord', { word: via })}</small>}
                  </span>
                  <ChevronRight className="nx-side-chev" size={14} strokeWidth={1.8} aria-hidden="true" />
                </button>
              );
            })}
          </section>
        );
      })}
      <h2 className="nx-cat">{t('next.menu.you')}</h2>
      {matchesQuery(t('next.menu.today'), query, t.locale) && (
        <a
          href={todayHref}
          className="nx-line nx-side-line"
          data-next-line="today"
          data-no-icon=""
          onClick={(e) => {
            if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && e.button === 0) {
              recordFrontChoice(userId, 'today', { fromRootCutover });
            }
            onGo?.();
          }}
        >
          <span className="nx-side-label">{t('next.menu.today')}</span>
        </a>
      )}
    </div>
  );
}
