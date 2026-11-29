import { adoptGeneratedTitle, deriveChatTitle, titleAfterSend } from './chat-title';
import { ShellIcon } from './components/ShellIcon';
import { sourceRefresher } from './source-refresh';
import { dismissSkippedToast, mentionsStorageLogin, resolveSkippedToast, skippedToastDismissed, sourceRefreshFailure, type SkippedToastState } from './source-status';
import { useAppearance } from './useAppearance';
import { useWorkspaceChanged } from './components/data/workspace-changed';
import { useGlobalShortcuts, OPEN_SEARCH } from './components/shortcuts/useGlobalShortcuts';
import { ShortcutsDialog } from './components/shortcuts/ShortcutsDialog';
import { notifyIfAway } from './components/notifications/notify';
import { notifyModelsChanged, useModelsChanged } from './models-changed';
import { modelChoiceLabel } from './model-guidance';
import { chatGenerationModels } from './model-kind';
import { applyReplyTelemetry, beginReplyTelemetry, finishReplyTelemetry, lastReplyTelemetry } from './reply-telemetry';
import { shouldShowStatsBar } from './statsbar-visibility';
import { useSpaceTier } from './space-tier';
import { useDefaultProviderId } from './use-default-provider-id';
import { planRegenerate, resendOutcome, type ResendOutcome } from './regenerate';
import { TOOL_RESULT_LIMIT } from './components/ToolCalls';
import { declineOnStop } from './stop-approvals';
import { Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { JSX } from 'react';
import { CoworkerConversation } from './coworker-conversation';
import {
  createProject,
  deleteChat,
  deleteFreeChat,
  deleteProject,
  fetchAutoRoles,
  fetchChatHistoryRevision,
  fetchHealth,
  fetchInstalledModels,
  fetchProfile,
  fetchStats,
  fetchWorkspace,
  saveChatHistory,
  saveFreeChats,
  saveProjectConfig,
  syncProjectSources,
  saveProjectChats,
  streamChat,
  startCowork,
  suggestChatFrame,
  moveChatToProject,
  fetchFramingPreferences,
  decideRoute,
  decideToolApproval,
  fetchRoutingMode,
  apiFetch,
} from './api';
import type { RoutingModeSettings } from './api';
import { ForceLocalToggle, isRouteTarget } from './components/RouteControls';
import { NEW_PROJECT_TOOLS_MODE } from './tools-mode';
import { FrameChips } from './components/FrameChips';
import { acceptPlan, acceptedFrame, chatDestinationIds, chatDestinations, frameDraftReducer, startDraft } from './chat-frame';
import { frameWithLink, keepLinks, MAX_FRAME_LINKS } from './chat-organise';
import { ChatLinks } from './components/ChatLinks';
import type { FrameAction, FrameDraft } from './chat-frame';
import { modeWithAccess, sessionMode, type ChatMode } from './chat-mode';
import { COWORK_SENDER, STOPPED_SENDER } from './chat-labels';
import type {
  ChatMeta,
  HealthState,
  HistoryEntry,
  InstalledModel,
  LiveStats,
  Message,
  Project,
  ReplyPause,
  ReplyTelemetry,
  ToolCallView,
} from './types';
import { ChatView } from './components/ChatView';
import { ModelPopup } from './components/ModelPopup';
import { rememberCreatedProject, withCreatedProjects } from './created-projects';
import { ProjectView } from './components/ProjectView';
import { ActiveCodeTasks } from './components/code/ActiveCodeTasks';
import { Coding, Customise, Diary, DiaryNotice, ModelManager, Projects, Settings, Spaces, Coworkers, CoworkerChatHeader, ViewLoading, prefetchViewsWhenIdle } from './lazy-views';
import { areaAvailable } from './area-gate';
import { KeptOffDocument } from './components/KeptOffDocument';
import { diaryOpened, diaryPresence } from './diary-presence';
import type { SettingsSection } from './components/SettingsShell';
import { FeaturePreview } from './components/PreviewPanel';
import { ArchivedChatsView } from './components/data/ArchivedChats';
import { recentChats } from './sidebar-order';
import { useFeatureFlagState } from './components/features/useFeatureFlags';
import { Sidebar } from './components/Sidebar';
import { EditProjectModal } from './components/EditProjectModal';
import { Inspector } from './components/Inspector';
import { StatsBar } from './components/StatsBar';
import { finishedToolCall, pendingToolCall, resultSlot, settleReply } from './tool-call-state';
import { clearTransientStatus, statusStep } from './reply-status';
import { chatHome } from './chat-home';
import { declinedNames, editBase, modelHistory, rerunBase } from './applied-writes';
import { bareBlankReply, foldDeferredMerge, mergeTranscripts, savedCopyExtends, savedCopyFillsReply, type DeferredMerge } from './transcript-merge';
import { fetchOpenApprovals, nextElsewhere, OPEN_APPROVALS_POLL_MS, restoredCards } from './open-approvals';
import { entriesFor, messageFromEntry, withStoredAnswers } from './transcript-variants';
import { answersBeforeRegenerate, branchesBeforeEdit, selectAnswer, selectBranch, type VariantSource } from './transcript-variants';
import { skippedChatIds, withoutSkipped } from './list-save';
import { useSaveAfterCommit } from './use-save-after-commit';
import { adoptMergedTranscript, enqueueKeyed, latestGate, resolveLoadedHistory, shouldSaveChat, upsertChatMeta } from './chat-save';
import { readLastPlace, writeLastPlace, markLastPlaceFresh, clearLastPlace, type LastPlace } from './last-view';
import { holdFreshChat, releaseFreshChat, leasedByAnotherTab, ownNewChat, rememberOwnNewChat, LEASE_BEAT_MS } from './fresh-chat-lease';
import { historyMode, matchPath, parsePath, routeForState, toPath, type CustomiseTab, type ProjectTab, type Route, type SyncedPlace } from './routes';
import { EmptyState } from './components/EmptyState';
import { currentRoutingDecision } from './current-routing';
import { nextNavState, persistedView, resolveSettingsClose, restoreNavState, settingsOpenAtLoad, withoutChat, withoutProject, type NavState } from './settings-nav';
import { useT, t as translateNow } from './i18n';
import { coworkStartFailure, failedReply, failureCopy } from './failure-copy';
import { createThinkingClock } from './thinking-time';
import { changedProjectPatch, queueProjectPatch, restoreProjectPatch, takeProjectPatch, viewBelongsToProject, projectSaveErrorText, projectSyncErrorText, type PatchQueue } from './project-patches';
import type { SkillPin } from './api-contract';
import { storablePin } from './skill-pin-store';
import { turnImageIdsToSend } from './turn-images';
import { contextMeterFromEvent, utf8Bytes } from './context-meter';

type View =
  | { kind: 'diary' }
  | { kind: 'preview'; title: string }
  | { kind: 'projects' }
  | { kind: 'plugins' }
  | { kind: 'archived' }
  | { kind: 'spaces'; spaceId?: string; pageId?: string }
  | { kind: 'coworkers'; id?: string }
  | { kind: 'models'; model?: string }
  | { kind: 'project'; id: string; codeRequest?: string }
  | { kind: 'chat'; chatId: string; projectId?: string | null; /** Set when the chat is a coworker's conversation (#2446): the address stays /coworkers/<id> and a header sits above it. */ coworkerId?: string };

/** #1508: how often the engine-wide stats snapshot is refreshed while the tab is visible. */
const STATS_POLL_MS = 15_000;

/** #1516: how often an open chat checks whether another tab changed it. */
const CHAT_SYNC_MS = 15_000;

function uid(): string {
  return `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

/** Where a load starts (#359). The address bar comes first: a link or a reload at `/c/…`,
 *  `/p/…`, `/settings/…` opens that place. A bare `/` (the home-screen icon, a typed address)
 *  keeps the older behaviour of returning to where you left off on this device
 *  (`noevia:last-view`). A path that names nothing opens a new chat and is replaced by `/`. */
type InitialNav = {
  route: Route | null;
  /** The saved place the view underneath comes from: always for `/`, and for the two overlays
   *  (Settings, Code) that have no view of their own. */
  stored: LastPlace | null;
  /** The address names no page at all (#1469): the app says so, and keeps the address as it is. */
  unknown: boolean;
};
function readInitialNav(): InitialNav {
  const matched = matchPath(window.location.pathname);
  const stored = readLastPlace();
  if (!matched) return { route: { kind: 'new' }, stored: null, unknown: true };
  if (matched.kind === 'new' && !matched.projectId) return { route: null, stored, unknown: false };
  return { route: matched, stored: matched.kind === 'settings' || matched.kind === 'code' ? stored : null, unknown: false };
}

export default function App(): JSX.Element {
  const {theme,preference,setTheme,setPreference,appearanceStatus,appearanceError,retryAppearance} = useAppearance();
  const tr = useT();
  // For callbacks that are created once (persist) but must show text in the current language.
  const trRef = useRef(tr);
  trRef.current = tr;
  const [initialNav] = useState(readInitialNav);
  const initialRoute = initialNav.route;
  // Chats created in this tab that nobody has written in yet: they have no address of their own
  // (the bar shows `/`), and are never "not found" (#359).
  const freshChats = useRef<Set<string>>(new Set());
  const freshChatId = () => { const id = `c-${uid()}`; freshChats.current.add(id); return id; };
  const [settingsSection,setSettingsSection] = useState<string>(() => (initialRoute?.kind === 'settings' ? initialRoute.section : initialNav.stored?.settings) ?? 'general');
  // Each open is a fresh Settings: reopening while the last one is still animating out replaces it.
  const [settingsKey, setSettingsKey] = useState(0);
  // #401: whatever opened Settings (an explicit opener, or else whatever had focus when this ran)
  // so Settings can hand focus back to it on close instead of the mount-time `document.activeElement`
  // read, which a caller that unmounts its own trigger (the account menu) has already lost by then.
  const settingsOpenerRef = useRef<HTMLElement | null>(null);
  const openSettings = (section: SettingsSection = 'general', opener?: HTMLElement | null) => {
    settingsOpenerRef.current = opener !== undefined ? opener : (typeof document !== 'undefined' ? (document.activeElement as HTMLElement | null) : null);
    // Connecting services moved to Plugins (user review, 2026-09-19); old links land there.
    if (section === 'connectors') { pendingFromSettingsRef.current = 'connectors'; setSettingsOpen(false); setAppMode('chat'); setCustomiseTab('connectors'); setView({ kind: 'plugins' }); return; }
    setSettingsSection(section); setSettingsKey((k) => k + 1); setSettingsOpen(true); };
  // `model` opens that model's tuning view directly; without it, the model list. Models &
  // routing is always treated as a Settings page (it has its own "back to Settings" control),
  // so it never becomes the view Settings' close returns to, regardless of how it was opened.
  const openModelManager = (model?: string) => { pendingFromSettingsRef.current = 'models'; setSettingsOpen(false); setAppMode('chat'); setView({ kind: 'models', model }); };
  useEffect(() => { const open = () => { setSettingsOpen(false); setAppMode('chat'); setCustomiseTab('connectors'); setView({ kind: 'plugins' }); }; window.addEventListener('noevia:open-customise', open); return () => window.removeEventListener('noevia:open-customise', open); }, []);
  useEffect(() => { const open = (e: Event) => { const model = (e as CustomEvent<{ model?: string }>).detail?.model; pendingFromSettingsRef.current = 'models'; setSettingsOpen(false); setAppMode('chat'); setView({ kind: 'models', model }); }; window.addEventListener('noevia:open-model-settings', open); return () => window.removeEventListener('noevia:open-model-settings', open); }, []);
  // #366: Plugins → Added's empty state links here so "built-in" isn't just a claim — an admin can
  // see those servers listed, tagged built-in vs added, in the same place Service status already shows them.
  useEffect(() => { const open = () => openSettings('status'); window.addEventListener('noevia:open-service-status', open); return () => window.removeEventListener('noevia:open-service-status', open); }, []);
  const [settingsOpen, setSettingsOpen] = useState(() => { const fresh = !!sessionStorage.getItem('cowork-new-account'); sessionStorage.removeItem('cowork-new-account');
    // A new account starts in Settings — unless it signed in at a link to somewhere else (#359).
    // A bare `/` never reopens a saved Settings overlay (#1444); only the place underneath returns.
    return settingsOpenAtLoad(initialRoute, fresh); });
  const [appMode, setAppMode] = useState<'chat'|'code'>(initialRoute?.kind === 'code' ? 'code' : 'chat');
  // An address that names no page (#1469): shown as a not-found page with a way back into the app,
  // and left in the address bar until the person goes somewhere else.
  const [pageMissing, setPageMissing] = useState(initialNav.unknown);
  // Spaces (#2446) exists only where the server has its routes for this account: null while that is
  // being asked, false for a server without them (404 or any failure), so its paths read as unknown.
  const [spacesAvailable, setSpacesAvailable] = useState<boolean | null>(null);
  const [coworkersAvailable, setCoworkersAvailable] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    void areaAvailable((path) => apiFetch(path), '/api/spaces', 'spaces').then((ok) => { if (live) setSpacesAvailable(ok); });
    void areaAvailable((path) => apiFetch(path), '/api/specialists', 'specialists').then((ok) => { if (live) setCoworkersAvailable(ok); });
    return () => { live = false; };
  }, []);
  // The tab a project and Customise are on, so the address bar can carry it (#359). A project's
  // tab is kept with its id: another project opens on its own first tab, not on this one.
  // #552: a file a reply's source chip asked the project's Sources tab to reveal.
  const [sourceFocus, setSourceFocus] = useState<{ id: string; name: string; seq: number } | null>(null);
  const sourceSeq = useRef(0);
  const openProjectSource = (projectId: string, name: string) => {
    setProjectTab({ id: projectId, tab: 'sources' });
    setSourceFocus({ id: projectId, name, seq: ++sourceSeq.current });
    setView({ kind: 'project', id: projectId });
  };
  const [projectTab, setProjectTab] = useState<{ id: string; tab: ProjectTab } | null>(() => (initialRoute?.kind === 'project' && initialRoute.tab ? { id: initialRoute.id, tab: initialRoute.tab } : null));
  const [customiseTab, setCustomiseTab] = useState<CustomiseTab>(() => (initialRoute?.kind === 'customise' ? initialRoute.tab : 'connectors'));
  // A navigation the app makes on its own (a redirect, a fallback, a normalisation) replaces the
  // history entry instead of adding one, so Back never lands on a place that bounces forward.
  // The flag records the render it was raised after; the address-bar sync consumes it on the next
  // commit, which is the one carrying the state change it belongs to.
  const renderSeq = useRef(0);
  renderSeq.current += 1;
  const thisRender = renderSeq.current;
  const replaceAfter = useRef<number | null>(null);
  const markReplace = () => { replaceAfter.current = renderSeq.current; };
  // Stable on purpose: Settings reports its section from an effect keyed on this callback, so a new
  // function every render would re-report a stale section and fight Back/Forward.
  const onSettingsSection = useCallback((id: string, opts?: { replace?: boolean }) => {
    if (opts?.replace) replaceAfter.current = renderSeq.current;
    setSettingsSection(id);
  }, []);
  // The Code page is chosen in the shared sidebar, so it lives here rather than in the workspace.
  const [codePage, setCodePage] = useState('New task');
  // Chat ⇄ Code plays a short entrance on the page instead of cutting in one frame.
  const appMain = useRef<HTMLDivElement>(null);
  const firstMode = useRef(true);
  useEffect(() => {
    if (firstMode.current) { firstMode.current = false; return; }
    const el = appMain.current;
    if (!el) return;
    el.classList.remove('mode-enter'); void el.offsetWidth; el.classList.add('mode-enter');
    const done = () => el.classList.remove('mode-enter');
    el.addEventListener('animationend', done, { once: true });
    return () => el.removeEventListener('animationend', done);
  }, [appMode]);
  // The Code workspace is a lazy chunk. Its explicit loading view replaces Chat as soon as
  // Code is chosen; codeShown swaps that loading view for the mounted workspace.
  const [codeShown, setCodeShown] = useState(false);
  useEffect(() => { if (appMode !== 'code') setCodeShown(false); }, [appMode]);
  const { flags: featureFlags, settled: flagsSettled } = useFeatureFlagState();
  // #778 (features.routingModes): this account's routing mode, for the chat's Force local toggle.
  // Re-read when Settings saves it. Flag off: never fetched, nothing shown.
  const [routingMode, setRoutingMode] = useState<RoutingModeSettings | null>(null);
  useEffect(() => {
    if (featureFlags.routingModes !== true) { setRoutingMode(null); return; }
    let live = true;
    const load = () => { fetchRoutingMode().then((v) => { if (live) setRoutingMode(v); }).catch(() => undefined); };
    load();
    window.addEventListener('noevia:routing-mode-updated', load);
    return () => { live = false; window.removeEventListener('noevia:routing-mode-updated', load); };
  }, [featureFlags.routingModes]);
  const showPreviews = featureFlags.previews === true;
  // Turning previews off while in Code must not leave both workspaces hidden.
  // Reload lands where you left off, not on a new chat. `restored` is kept so the
  // workspace load below can drop a reference to something that no longer exists.
  const restored = useRef<LastPlace | null>(initialNav.stored);
  const [view, setView] = useState<View>(() => {
    const route = initialRoute;
    if (route && route.kind !== 'settings' && route.kind !== 'code') {
      switch (route.kind) {
        case 'new': return { kind: 'chat', chatId: freshChatId(), projectId: route.projectId ?? null };
        case 'chat': return { kind: 'chat', chatId: route.chatId, projectId: null };
        case 'project': return { kind: 'project', id: route.id };
        case 'customise': return { kind: 'plugins' };
        case 'models': return route.model ? { kind: 'models', model: route.model } : { kind: 'models' };
        case 'spaces': return { kind: 'spaces', spaceId: route.spaceId, pageId: route.pageId };
        case 'coworkers': return { kind: 'coworkers', id: route.id };
        default: return { kind: route.kind };
      }
    }
    const saved = restored.current?.view;
    // #2579: a tab showing an empty new chat remembers it for its own reloads (session storage), and a tab that loads while another
    // tab holds the saved new chat starts one of its own: two tabs must not send into one chat.
    const own = ownNewChat();
    if (own && !leasedByAnotherTab(own)) { freshChats.current.add(own); return { kind: 'chat', chatId: own, projectId: null }; }
    if (saved?.kind === 'chat' && leasedByAnotherTab(saved.chatId)) return { kind: 'chat', chatId: freshChatId(), projectId: saved.projectId ?? null };
    // A saved chat may never have been written in; like a new chat it has no address yet.
    if (saved?.kind === 'chat') freshChats.current.add(saved.chatId);
    return saved ?? { kind: 'chat', chatId: freshChatId(), projectId: null };
  });
  // Latest view for async callbacks (a delete resolving after the person moved elsewhere).
  const viewRef = useRef(view);
  viewRef.current = view;
  // #304: Settings-launched detours (Models & routing, Customise, Archived, Diary) must never
  // become the view Settings' close/back returns to — otherwise closing Settings from one of
  // them just re-shows the detour, and its own "back to Settings" affordance re-opens Settings,
  // looping forever. `pendingFromSettingsRef` is set immediately before a detour's setView so
  // the effect below can tell it apart from a real navigation.
  const navRef = useRef<NavState<View>>(null!);
  if (!navRef.current) navRef.current = restoreNavState(view, { kind: 'chat', chatId: freshChatId(), projectId: null });
  const pendingFromSettingsRef = useRef<string | null>(null);
  // Skip the mount's own run: navRef already holds the restoreNavState-computed value above
  // (which, unlike this effect, knows a restored detour view is never a valid return target).
  // Treating that first render as an ordinary direct navigation would blindly overwrite it with
  // the detour itself, undoing the reload fix.
  const navMounted = useRef(false);
  useEffect(() => {
    if (view.kind === 'preview') return;
    if (!navMounted.current) { navMounted.current = true; return; }
    navRef.current = nextNavState(navRef.current, view, { fromSettingsSection: pendingFromSettingsRef.current });
    pendingFromSettingsRef.current = null;
  }, [view]);
  const [accountId, setAccountId] = useState<string | null>(null);
  // #1576: Task is admin-only (behind codeHarness); the composer offers it only to administrators.
  const [isAdmin, setIsAdmin] = useState(false);
  // #1839: the composer mode bar is held until the role is known, not drawn as for a non-admin.
  const [profileKnown, setProfileKnown] = useState(false);
  const [profileFailed, setProfileFailed] = useState(false);
  // #2599: Code is for administrators (the server answers a member 403). Once the profile says this account is not one, the Code
  // switch goes and a Code address lands in chat, instead of a preview page with a draft composer that can run nothing.
  const codeOffered = showPreviews && !(profileKnown && !profileFailed && !isAdmin);
  // Turning previews off, or learning this account is no administrator, while in Code must not leave both workspaces hidden.
  useEffect(() => { if (!codeOffered && appMode === 'code') { markReplace(); setAppMode('chat'); } }, [codeOffered, appMode]);
  const [workspaceLoaded, setWorkspaceLoaded] = useState(false);
  // #1567: the last workspace fetch failed (the sidebar then stops showing a loading placeholder).
  const [workspaceFailed, setWorkspaceFailed] = useState(false);
  const [projects, setProjects] = useState<Project[]>([]);
  const [freeChats, setFreeChats] = useState<ChatMeta[]>([]);
  const projectsRef = useRef(projects);
  const freeChatsRef = useRef(freeChats);
  projectsRef.current = projects;
  freeChatsRef.current = freeChats;
  const chatMetaSaves = useRef(new Map<string, Promise<void>>());
  // Chat framing (#738): the suggested frame awaiting the person per chat (never saved before ✓),
  // the chats already asked about, the list each one's meta was first saved to, and where an
  // accepted frame moved it — so a later meta save for that chat goes to its new list.
  const [frameDrafts, setFrameDrafts] = useState<Record<string, FrameDraft>>({});
  const frameDraftsRef = useRef(frameDrafts);
  frameDraftsRef.current = frameDrafts;
  const framingAsked = useRef(new Set<string>());
  const framingHome = useRef(new Map<string, string | null>());
  const movedChats = useRef(new Map<string, string | null>());
  const [messagesByChat, setMessagesByChat] = useState<Record<string, Message[]>>({});
  const [models, setModels] = useState<InstalledModel[]>([]);
  const [modelsLoaded, setModelsLoaded] = useState(false);
  const [editingProjectId, setEditingProjectId] = useState<string | null>(null);
  const [projectError, setProjectError] = useState<string | null>(null);
  const [skippedOpen, setSkippedOpen] = useState(false);
  const pendingFirstSend = useRef<{ chatId: string; projectId: string | null; text: string; skill?: SkillPin } | null>(null);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [health, setHealth] = useState<HealthState>({ inferenceUp: null, diaryUp: null });
  const [stats, setStats] = useState<LiveStats | null>(null);
  // Reply telemetry is per chat. Engine polling is deliberately kept in
  // `stats`: parallel chats and other tenants must not overwrite the current
  // chat's first-token time, token counts or provider-reported speed.
  const [replyTelemetryByChat, setReplyTelemetryByChat] = useState<Record<string, ReplyTelemetry>>({});
  // Per chat, not global. A generation now continues while you look at
  // something else, so "is something streaming" is only ever a question about
  // a particular chat — and one chat working must not lock the composer of
  // another.
  const [streamingChats, setStreamingChats] = useState<Record<string, true>>({});
  // #236: a mode chosen for a chat that has no saved record yet (a new, unsent session).
  const [pendingModes, setPendingModes] = useState<Record<string, ChatMode>>({});
  const pendingModesRef = useRef(pendingModes);
  pendingModesRef.current = pendingModes;
  // #1839: a pending Task choice this account cannot run is not recorded as the new chat's mode.
  const taskAccessRef = useRef({ offered: false, known: false });
  taskAccessRef.current = { offered: featureFlags.codeHarness === true && isAdmin, known: profileKnown && flagsSettled };
  const messagesRef = useRef(messagesByChat);
  messagesRef.current = messagesByChat;
  const [diaryEnabled, setDiaryEnabled] = useState(false);
  // #1635: whether the Diary has been on screen in this tab; only the Diary becoming the view sets it.
  const [diaryWasOpened, setDiaryWasOpened] = useState(false);
  const diaryCovered = appMode === 'code' && codeOffered; // the Code workspace hides the chat views
  const diaryOpenedNow = diaryOpened(diaryWasOpened, { enabled: diaryEnabled, viewKind: view.kind, covered: diaryCovered });
  if (diaryOpenedNow !== diaryWasOpened) setDiaryWasOpened(diaryOpenedNow);
  const diaryPlace = diaryPresence({ enabled: diaryEnabled, viewKind: view.kind, opened: diaryOpenedNow, covered: diaryCovered });
  const [popupOpen, setPopupOpen] = useState(false);
  // A restored chat must fetch its saved transcript; only a newly created empty
  // chat may skip that read until its first send.
  const loadedChats = useRef<Set<string>>(null!);
  if (!loadedChats.current) loadedChats.current = new Set([...freshChats.current].filter((id) => !(restored.current?.view.kind === 'chat' && restored.current.view.chatId === id)));
  // A new chat, known to have nothing to load.
  const freshChatView = (projectId: string | null = null): View => { const chatId = freshChatId(); loadedChats.current.add(chatId); return { kind: 'chat', chatId, projectId }; };
  // Chats whose saved transcript has been asked for at least once: only then can one that is in
  // no list of this account's be called missing (#359).
  const [historyChecked, setHistoryChecked] = useState<Record<string, true>>({});
  const patchTimers = useRef<Record<string, ReturnType<typeof setTimeout>>>({});
  const pendingPatches = useRef<Record<string, Partial<Project>>>({});
  const lastSourceSync = useRef<Record<string, number>>({});
  const pendingSourceSync = useRef(new Set<string>());
  // Per-project fingerprint of the skipped-source set last surfaced in the
  // toast, so the watcher (60s poll, focus, online, visibility) only reopens
  // it when something actually changed, not on every rerun.
  const lastSkippedSignature = useRef<Record<string, SkippedToastState>>({});
  // AbortController for the in-flight generation (chat or diary). Aborting
  // stops the client-side stream; the server's disconnect handling (Phase 1)
  // then terminates the upstream request.
  const streamAbort = useRef<Record<string, AbortController>>({});
  const sendingChats = useRef<Set<string>>(new Set());
  const historyLoads = useRef<Record<string, Promise<Message[] | null>>>({});
  const statsGate = useRef(latestGate());
  const historyRevisions = useRef<Record<string, string | null>>({});
  const historySaves = useRef<Record<string, Promise<void>>>({});
  // A merged transcript that arrived while a reply was streaming into that chat. Applying it then
  // would replace the live user message and reply placeholder; it is folded into the save made
  // when the stream ends instead.
  const deferredMerges = useRef<Record<string, DeferredMerge>>({});
  // Saves queued or running per chat. The multi-tab sync (#1516) only adopts another tab's copy while none is.
  const savesInFlight = useRef<Record<string, number>>({});
  // Chats deleted in this session. A save queued (or retried) after the delete must not write the
  // transcript back under the dead id.
  const deletedChats = useRef<Set<string>>(new Set());
  const abortStream = useCallback((chatId: string) => {
    streamAbort.current[chatId]?.abort();
    delete streamAbort.current[chatId];
  }, []);



  // Navigating away used to abort the generation, so stepping into another
  // chat mid-answer threw the answer away — you came back to nothing and had
  // to ask again. A reply now runs to completion wherever you are, and is
  // waiting when you return. Only leaving the app entirely cancels, because
  // nothing is left to receive the result.
  useEffect(() => {
    const controllers = streamAbort.current;
    return () => {
      for (const c of Object.values(controllers)) c.abort();
    };
  }, [streamAbort]);

  const refreshModels = useCallback(() => {
    return fetchInstalledModels()
      .then((list) => {
        setModels(list);
        setModelsLoaded(true);
        setModelsError(null);
      })
      .catch(() => setModelsError('Model manager unavailable or disabled.'));
  }, []);

  // Whether Auto routing (Fast/Smart) is actually configured server-side: a free chat's composer
  // label must say Auto only when the server would really route it that way (#305) — otherwise
  // (no roles picked yet) the server falls back to whatever model is loaded, and the label should
  // say so too rather than promise a routing decision that will not happen.
  const [autoRolesConfigured, setAutoRolesConfigured] = useState(false);
  const refreshAutoRoles = useCallback(() => {
    fetchAutoRoles().then((r) => setAutoRolesConfigured(r.configured)).catch(() => setAutoRolesConfigured(false));
  }, []);

  // Settings can download, register, rename, delete, load or unload a model.
  // The chat's own list is fetched once at start-up, so without this the header
  // and model picker kept showing the pre-change set until a reload.
  useModelsChanged(refreshModels);
  useModelsChanged(refreshAutoRoles);

  const workspaceRequest = useRef(0);
  useEffect(() => () => { workspaceRequest.current += 1; }, []);
  // #1417: projects created in this session, kept in the list until a workspace read includes them.
  const createdProjects = useRef(new Map<string, { project: Project; at: number }>());
  const refreshProjects = useCallback(() => {
    const request = ++workspaceRequest.current;
    return fetchWorkspace()
      .then((w) => {
        if (request !== workspaceRequest.current) return;
        const listed = (w.projects || []).map((p) => ({ ...p, ...pendingPatches.current[p.id] }));
        const nextProjects = withCreatedProjects(listed, createdProjects.current, Date.now());
        const nextFreeChats = Array.isArray(w.freeChats) ? w.freeChats : [];
        projectsRef.current = nextProjects;
        freeChatsRef.current = nextFreeChats;
        setProjects(nextProjects);
        setFreeChats(nextFreeChats);
        setWorkspaceLoaded(true);
        setWorkspaceFailed(false);
      })
      .catch(() => { if (request === workspaceRequest.current) setWorkspaceFailed(true); });
  }, []);
  useWorkspaceChanged(refreshProjects);

  // One-time migration: fold any localStorage free-chats into the server list
  // (free chats used to live only in this browser), then retire the key.
  useEffect(() => {
    const raw = localStorage.getItem('cowork-free-chats');
    if (!raw) return;
    localStorage.removeItem('cowork-free-chats');
    let legacy: ChatMeta[] = [];
    try {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed)) legacy = parsed;
    } catch {
      /* ignore malformed */
    }
    if (legacy.length === 0) return;
    fetchWorkspace()
      .then((w) => {
        const server = Array.isArray(w.freeChats) ? w.freeChats : [];
        const known = new Set(server.map((c) => c.id));
        const merged = [...server, ...legacy.filter((c) => !known.has(c.id))].sort(
          (a, b) => b.updatedAt - a.updatedAt,
        );
        saveFreeChats(merged)
          .then(refreshProjects)
          .catch(() => undefined);
      })
      .catch(() => undefined);
  }, [refreshProjects]);

  useEffect(() => {
    refreshProjects();
    refreshModels();
    refreshAutoRoles();
    fetchProfile().then((profile) => {
      setDiaryEnabled(profile.user.diaryEnabled);
      setAccountId(profile.user.id);
      setIsAdmin(profile.user.role === 'admin');
      setProfileKnown(true);
      // A different account on this browser starts on its own fresh chat rather
      // than on a reference it cannot load.
      if (restored.current && restored.current.user && restored.current.user !== profile.user.id) {
        restored.current = null;
        clearLastPlace();
        // Settings named in the address bar stays open; only a saved one is someone else's.
        if (initialRoute?.kind !== 'settings') setSettingsOpen(false);
        markReplace();
        setView(freshChatView());
      }
    }).catch(() => { setProfileFailed(true); setProfileKnown(true); });
    fetchHealth()
      .then(setHealth)
      .catch(() => setHealth({ inferenceUp: false, diaryUp: null }));
    // Re-poll health so an inference outage that starts mid-session surfaces
    // in the Chat/Diary warning banners instead of only failing on send.
    const t = setInterval(() => {
      if (document.visibilityState === 'hidden') return;
      fetchHealth().then(setHealth).catch(() => setHealth((prev) => ({ ...prev, inferenceUp: false })));
    }, 30_000);
    return () => clearInterval(t);
  }, [refreshAutoRoles, refreshModels, refreshProjects]);

  useEffect(() => prefetchViewsWhenIdle(), []);

  // Remember where you are, so a reload returns here. `preview` is skipped: an
  // unbuilt surface is not somewhere to come back to. A Settings-launched detour (Models &
  // routing, Customise, Archived, Diary) is never written as the place itself (#304): reloading
  // mid-detour must not turn it into a permanent return target that Settings' close resolves
  // back into forever — the return target underneath it is written instead.
  useEffect(() => {
    if (view.kind === 'preview') return;
    // Not before the account is known: a `user: null` place reads as another account's (#791).
    if (!accountId) return;
    // Spaces and Coworkers are not somewhere to return to: the server may not have them on the next visit.
    if (view.kind === 'spaces' || view.kind === 'coworkers' || (view.kind === 'chat' && view.coworkerId)) return;
    // The return target is never 'preview' by construction (this same guard runs before every
    // view change reaches navRef); the cast only tells TypeScript what the runtime already
    // guarantees.
    const persisted = persistedView(navRef.current, view);
    // A Space is not somewhere to return to: the server may not have Spaces on the next visit.
    if (persisted.kind === 'preview' || persisted.kind === 'spaces' || persisted.kind === 'coworkers' || (persisted.kind === 'chat' && persisted.coworkerId)) return;
    const toPersist = persisted;
    writeLastPlace({ user: accountId, view: toPersist, settings: settingsOpen ? settingsSection : null });
  }, [view, settingsOpen, settingsSection, accountId]);

  // A restored project or project chat that no longer exists (deleted on another
  // device, or archived) would otherwise render an empty shell with no way back.
  useEffect(() => {
    const place = restored.current;
    if (!place || !workspaceLoaded) return;
    restored.current = null;
    // #2579: a tab that is on its own new chat, not the saved place, has nothing of the saved place to drop.
    if (view.kind === 'chat' && place.view.kind === 'chat' ? view.chatId !== place.view.chatId : view.kind !== place.view.kind) return;
    const projectExists = (id: string) => projects.some((p) => p.id === id);
    const stale =
      (place.view.kind === 'project' && !projectExists(place.view.id)) ||
      (place.view.kind === 'chat' && !!place.view.projectId && !projectExists(place.view.projectId));
    if (stale) { markReplace(); setView(freshChatView()); }
  }, [workspaceLoaded, projects]);

  // Engine-wide totals and hardware are a background snapshot. Request-local
  // values arrive over the chat SSE stream and never wait on this poll.
  // #1508: every poll costs the model manager several calls, so it runs every
  // STATS_POLL_MS (not every 2.5 s) while visible; a reply's end still refreshes it at once.
  useEffect(() => {
    let alive = true, pending = false;
    const tick = () => {
      if (pending || document.visibilityState === 'hidden') return;
      pending = true;
      const seq = statsGate.current.next();
      void fetchStats()
        .then((s) => { if (alive && statsGate.current.isLatest(seq)) setStats(s); })
        .catch(() => { if (alive && statsGate.current.isLatest(seq)) setStats((prev) => (prev ? { ...prev, up: false, mtp: [] } : prev)); })
        .finally(() => { pending = false; });
    };
    tick();
    const t = setInterval(tick, STATS_POLL_MS);
    document.addEventListener('visibilitychange', tick);
    return () => {
      alive = false;
      clearInterval(t);
      document.removeEventListener('visibilitychange', tick);
    };
  }, []);

  // #1516: a chat open in two tabs. While this chat is open and idle (no send, no reply and no save in
  // flight), its saved revision is checked every CHAT_SYNC_MS, and a newer copy that extends what is on
  // screen is adopted, so the other tab's turns appear without a reload. A copy that diverges from this
  // one is left to the next save, which merges it (#1515). Checks pause while the tab is hidden.
  const chatViewId = view.kind === 'chat' ? view.chatId : null;
  // #2580: until when a chat whose approval this tab saw waiting in another tab may take the saved copy that
  // fills in the reply shown blank here (that tab answered and its reply finished there); and the open chat's
  // #1516 check, for an immediate read once the approval is answered.
  const fillReplyUntil = useRef<Record<string, number>>({});
  const chatSyncNow = useRef<(() => void) | null>(null);
  useEffect(() => {
    if (!chatViewId) return;
    const chatId = chatViewId;
    let alive = true;
    const busy = () => sendingChats.current.has(chatId) || (savesInFlight.current[chatId] ?? 0) > 0;
    const check = () => {
      if (!alive || document.visibilityState === 'hidden' || busy()) return;
      void fetchChatHistoryRevision(chatId).then(({ history, revision }) => {
        if (!alive || !revision || revision === historyRevisions.current[chatId] || busy()) return;
        if (!shouldSaveChat(chatId, deletedChats.current)) return;
        const local = entriesFor(messagesRef.current[chatId] ?? []);
        const fills = (fillReplyUntil.current[chatId] ?? 0) > Date.now() && savedCopyFillsReply(local, history);
        if (!savedCopyExtends(local, history) && !fills) return;
        historyRevisions.current[chatId] = revision;
        const loaded = withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid);
        if (fills) {
          // The blank reply is replaced, never merged beside the written one (two replies in a row).
          delete fillReplyUntil.current[chatId];
          // Only the last message is swapped when the screen is exactly the saved entries; otherwise the saved copy is taken whole.
          setMessagesByChat((prev) => {
            const shown = prev[chatId] ?? [];
            const exact = shown.length === loaded.length && entriesFor(shown).length === shown.length;
            return { ...prev, [chatId]: exact ? [...shown.slice(0, -1), loaded[loaded.length - 1]] : loaded };
          });
          return;
        }
        setMessagesByChat((prev) => ({ ...prev, [chatId]: resolveLoadedHistory(prev[chatId] ?? [], loaded) }));
      }).catch(() => undefined);
    };
    chatSyncNow.current = check;
    const timer = window.setInterval(check, CHAT_SYNC_MS);
    document.addEventListener('visibilitychange', check);
    return () => {
      alive = false;
      if (chatSyncNow.current === check) chatSyncNow.current = null;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', check);
    };
  }, [chatViewId]);

  // #2580: the chat open here while its reply, shown blank, waits for an approval in another tab or window. Only
  // the tab that started the turn has the card, so this one asks the server whether the account has a question
  // open in the chat (only while the last reply shows blank, or one was open) and says it waits there. Once
  // nothing is open, the saved copy is read at once and then at each ask while the reply there is still being
  // written, and the written reply replaces the blank one.
  // #2951, #2936: a native turn saves no blank reply while its card is open, so the chat also asks while its last
  // entry is the person's own message; and a card the server kept is shown again here (reload, or another tab).
  const [approvalElsewhere, setApprovalElsewhere] = useState<{ chatId: string; cards: ToolCallView[] } | null>(null);
  useEffect(() => {
    if (!chatViewId) return;
    const chatId = chatViewId;
    let alive = true, waiting = false, asking = false, shownCards = '';
    const blankReply = () => {
      const shown = entriesFor(messagesRef.current[chatId] ?? []);
      const last = shown[shown.length - 1];
      return bareBlankReply(last) || last?.role === 'user';
    };
    const stop = () => { if (waiting) { waiting = false; shownCards = ''; setApprovalElsewhere(null); } };
    const ask = () => {
      if (!alive || asking || document.visibilityState === 'hidden') return;
      if (sendingChats.current.has(chatId)) { stop(); return; }
      if (!waiting && !blankReply()) return;
      // Answered there, its reply still being written: the saved copy is read again until it fills the blank.
      if (!waiting && (fillReplyUntil.current[chatId] ?? 0) > Date.now()) chatSyncNow.current?.();
      asking = true;
      void fetchOpenApprovals(chatId).then((open) => {
        asking = false;
        if (!alive) return;
        if (sendingChats.current.has(chatId)) { stop(); return; }
        const next = nextElsewhere(waiting, open);
        if (next.waiting) fillReplyUntil.current[chatId] = Date.now() + 10 * 60_000;
        const cards = next.waiting ? restoredCards(open) : [];
        const key = cards.map((c) => c.approvalId).join(' ');
        if (next.waiting !== waiting || (next.waiting && key !== shownCards)) setApprovalElsewhere(next.waiting ? { chatId, cards } : null);
        waiting = next.waiting;
        shownCards = next.waiting ? key : '';
        if (next.reload) chatSyncNow.current?.();
      });
    };
    ask();
    const timer = window.setInterval(ask, OPEN_APPROVALS_POLL_MS);
    document.addEventListener('visibilitychange', ask);
    return () => {
      alive = false;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', ask);
      setApprovalElsewhere(null);
    };
  }, [chatViewId]);

  // Lazily load a chat's persisted history when it is opened.
  useEffect(() => {
    if (view.kind !== 'chat') return;
    const id = view.chatId;
    if (loadedChats.current.has(id)) return;
    loadedChats.current.add(id);
    // A send made before this resolves waits on it (see handleSend), and whatever is already on
    // screen is merged with the loaded copy rather than replaced by it.
    const load = fetchChatHistoryRevision(id)
      .then(({ history, revision }) => {
        historyRevisions.current[id] = revision;
        const loaded: Message[] = withStoredAnswers(history.map((h) => messageFromEntry(h, uid())), uid);
        setMessagesByChat((prev) => ({ ...prev, [id]: resolveLoadedHistory(prev[id] ?? [], loaded) }));
        setHistoryChecked((prev) => (prev[id] ? prev : { ...prev, [id]: true }));
        return loaded;
      })
      .catch(() => {
        // Not loaded: reopening the chat retries instead of leaving it empty with no revision.
        loadedChats.current.delete(id);
        return null;
      })
      .finally(() => { if (historyLoads.current[id] === load) delete historyLoads.current[id]; });
    historyLoads.current[id] = load;
  }, [view]);

  const allChats: ChatMeta[] = useMemo(() => {
    // Spreading a malformed entry (a bare chat-id string) yields a record with
    // no title, which throws downstream and blanks the app. The server
    // sanitizes these, but never render-crash on data we did not write.
    const fromProjects = projects.flatMap((p) =>
      (p.chats || [])
        .filter((c): c is ChatMeta => !!c && typeof c === 'object' && typeof c.id === 'string')
        .map((c) => ({ ...c, projectId: p.id })),
    );
    return [...fromProjects, ...freeChats].sort((a, b) => b.updatedAt - a.updatedAt);
  }, [projects, freeChats]);

  const activeChatMeta = view.kind === 'chat' ? allChats.find((c) => c.id === view.chatId) ?? null : null;
  const activeProject =
    view.kind === 'project'
      ? projects.find((p) => p.id === view.id) ?? null
      : view.kind === 'chat' && view.projectId
        ? projects.find((p) => p.id === view.projectId) ?? null
        : activeChatMeta?.projectId
          ? projects.find((p) => p.id === activeChatMeta.projectId) ?? null
          : null;

  // Only the open project is refreshed; hidden/offline tabs and active inference wait.
  const sourceProjectId = activeProject?.id;
  const sourceFolderKey = (activeProject?.sourceFolders || []).join('\n');
  const sourceBusy = !!activeProject?.chats.some(chat => streamingChats[chat.id]);
  useEffect(() => {
    if (!sourceProjectId || !sourceFolderKey) return;
    const watcher = sourceRefresher({
      key: `${sourceProjectId}:${sourceFolderKey}`, attempts: lastSourceSync.current,
      pending: pendingSourceSync.current,
      available: () => document.visibilityState === 'visible' && navigator.onLine && !sourceBusy,
      refresh: () => syncProjectSources(sourceProjectId),
      updated: result => {
        setProjectError(prevError => {
          const prev = lastSkippedSignature.current[sourceProjectId] || { signature: '', message: '' };
          const { signature, message, show } = resolveSkippedToast(prev, result.skipped || [], prevError, tr);
          lastSkippedSignature.current[sourceProjectId] = { signature, message };
          // #1858: dismissed once, it stays away for the session (a clear still applies).
          return show === undefined || (show && skippedToastDismissed(sourceProjectId)) ? prevError : show;
        });
        void refreshProjects();
      },
      failed: error => setProjectError(sourceRefreshFailure(error, tr)),
    });
    const revisit = () => { void watcher.run(); };
    revisit();
    const timer = window.setInterval(() => { void watcher.run(5 * 60000); }, 60000);
    window.addEventListener('focus', revisit);
    window.addEventListener('online', revisit);
    document.addEventListener('visibilitychange', revisit);
    return () => {
      watcher.dispose(); window.clearInterval(timer);
      window.removeEventListener('focus', revisit); window.removeEventListener('online', revisit);
      document.removeEventListener('visibilitychange', revisit);
    };
  }, [sourceProjectId, sourceFolderKey, sourceBusy, refreshProjects, tr]);

  const messages: Message[] = view.kind === 'chat' ? messagesByChat[view.chatId] ?? [] : [];
  const routingDecision = currentRoutingDecision(messages, view.kind === 'chat' && appMode === 'chat');
  // #527: in phone-sized space the inference strip leaves the page for the model sheet (ChatView);
  // only its screen-reader announcements stay here. The same gate decides whether it shows at all.
  const phoneSpace = useSpaceTier() === 2;
  const defaultProviderId = useDefaultProviderId(); // the id the server treats as local (#876)
  const showStats = shouldShowStatsBar(view.kind, messages.length, view.kind === 'chat' && !!replyTelemetryByChat[view.chatId]);
  const statsProps = {
    stats,
    reply: view.kind === 'chat' ? replyTelemetryByChat[view.chatId] || lastReplyTelemetry(messages) : null,
    routingDecision,
    modelLabel: modelChoiceLabel(activeProject, modelsLoaded && !modelsError ? chatGenerationModels(models) : null, autoRolesConfigured, defaultProviderId),
  };

  // ── The address bar (#359) ──────────────────────────────────────────────────────────────
  // The path is derived from what is on screen (src/routes.ts), so every one of the many places
  // that navigate — the sidebar, recents, a project's chat list, Settings' close, a deleted chat
  // falling back — moves the address bar without having to know it exists.
  const freshChatOpen = view.kind === 'chat' && freshChats.current.has(view.chatId) && !activeChatMeta && messages.length === 0 && !streamingChats[view.chatId];
  const route = routeForState({
    view, settingsOpen, settingsSection, codeMode: appMode === 'code',
    projectTab: view.kind === 'project' && projectTab?.id === view.id ? projectTab.tab : undefined,
    customiseTab, freshChat: freshChatOpen,
  });
  const routePath = route ? toPath(route) : null;
  // #2579: the new chat a tab remembers for its reloads is the one it shows: a tab on anything else (an existing chat, another page,
  // a copy of another tab's session) forgets it, or a later reload would bring it back empty.
  useEffect(() => {
    const own = ownNewChat();
    if (own && !(view.kind === 'chat' && view.chatId === own)) rememberOwnNewChat(null);
  }, [view]);
  // #2579: an empty new chat is leased, and remembered for this tab's reloads, for as long as this tab shows it (fresh-chat-lease.ts).
  // A chat restored from the saved place waits for the workspace, which tells an empty new chat from one still being fetched.
  const restoredHere = restored.current?.view.kind === 'chat' && view.kind === 'chat' && restored.current.view.chatId === view.chatId;
  // The saved place says when it was an empty new chat (`fresh`, #2691): that one is leased at once, so a second tab loading a moment
  // later does not adopt it too.
  const restoredEmpty = restoredHere && restored.current?.fresh === true;
  const placeKnown = workspaceLoaded || !restoredHere;
  const leasedChat = freshChatOpen && view.kind === 'chat' && (placeKnown || restoredEmpty) ? view.chatId : null;
  // The saved place says whether this chat is an empty new one. The mark is set only once the workspace tells a restored chat from one still
  // being fetched; taking it off is always safe.
  useEffect(() => { if (accountId && view.kind === 'chat' && (placeKnown || !freshChatOpen)) markLastPlaceFresh(view.chatId, freshChatOpen); }, [view, freshChatOpen, accountId, placeKnown]);
  const leasedInProject = view.kind === 'chat' && !!view.projectId;
  useEffect(() => {
    if (!leasedChat) return;
    holdFreshChat(leasedChat);
    if (!leasedInProject) rememberOwnNewChat(leasedChat);
    const beat = setInterval(() => holdFreshChat(leasedChat), LEASE_BEAT_MS);
    const leave = () => releaseFreshChat(leasedChat);
    // Back from the back/forward cache: another tab may have taken this empty chat meanwhile, then this tab starts its own.
    const back = (e: PageTransitionEvent) => {
      if (!e.persisted) return;
      if (leasedByAnotherTab(leasedChat)) setView(freshChatView(viewRef.current.kind === 'chat' ? viewRef.current.projectId ?? null : null));
      else holdFreshChat(leasedChat);
    };
    window.addEventListener('pagehide', leave);
    window.addEventListener('pageshow', back);
    return () => {
      clearInterval(beat); window.removeEventListener('pagehide', leave); window.removeEventListener('pageshow', back);
      releaseFreshChat(leasedChat);
      if (ownNewChat() === leasedChat) rememberOwnNewChat(null); // it has a message, or the tab went elsewhere
    };
  }, [leasedChat, leasedInProject]);
  const syncedPlace = useRef<SyncedPlace | null>(null);
  // Any move off the page the address did not name (a sidebar link, a Back step) leaves it (#1469).
  const viewAtLoad = useRef(view);
  useEffect(() => { if (view !== viewAtLoad.current) setPageMissing(false); }, [view]);
  // An area the server does not have for this account (Spaces, #2446) reads as an unknown page. After the effect above, so it wins on a view change.
  useEffect(() => { if ((view.kind === 'spaces' && spacesAvailable === false) || (view.kind === 'coworkers' && coworkersAvailable === false)) setPageMissing(true); }, [view, spacesAvailable, coworkersAvailable]);
  // Every commit, not on deps: the replace flag must be consumed by the first commit after it
  // was raised even when that commit leaves the path alone.
  useEffect(() => {
    const flagged = replaceAfter.current !== null && thisRender > replaceAfter.current;
    if (flagged) replaceAfter.current = null;
    if (pageMissing) return;
    if (!route || !routePath) return;
    const next: SyncedPlace = { path: routePath, kind: route.kind, chatId: view.kind === 'chat' ? view.chatId : null };
    const mode = historyMode(syncedPlace.current, next, { current: window.location.pathname, forceReplace: flagged });
    if (mode === 'push') window.history.pushState({ noevia: 1 }, '', routePath);
    else if (mode === 'replace') window.history.replaceState({ noevia: 1 }, '', routePath);
    syncedPlace.current = next;
  });

  // Back/Forward: show the place the entry names. Refs, not state, because the listener is
  // registered once. Settings is an overlay: stepping to a Settings entry opens it over whatever
  // is underneath, stepping off one closes it (no exit animation — the page is already moving).
  const allChatsRef = useRef(allChats);
  allChatsRef.current = allChats;
  const settingsOpenRef = useRef(settingsOpen);
  settingsOpenRef.current = settingsOpen;
  const applyRoute = useRef<(route: Route) => void>(() => undefined);
  applyRoute.current = (target: Route) => {
    if (target.kind === 'settings') {
      setSettingsSection(target.section);
      if (!settingsOpenRef.current) { setSettingsKey((k) => k + 1); setSettingsOpen(true); }
      return;
    }
    setSettingsOpen(false);
    if (target.kind === 'code') { setAppMode('code'); return; }
    setAppMode('chat');
    const current = viewRef.current;
    switch (target.kind) {
      case 'new': {
        const reuse = current.kind === 'chat' && freshChats.current.has(current.chatId) && !(messagesRef.current[current.chatId]?.length) && (current.projectId ?? null) === (target.projectId ?? null);
        if (!reuse) setView(freshChatView(target.projectId ?? null));
        return;
      }
      case 'chat': {
        if (current.kind === 'chat' && current.chatId === target.chatId) return;
        const meta = allChatsRef.current.find((c) => c.id === target.chatId);
        setView({ kind: 'chat', chatId: target.chatId, projectId: meta?.projectId ?? null });
        return;
      }
      case 'project':
        setProjectTab({ id: target.id, tab: target.tab ?? 'chats' });
        if (!(current.kind === 'project' && current.id === target.id)) setView({ kind: 'project', id: target.id });
        return;
      case 'customise':
        setCustomiseTab(target.tab);
        if (current.kind !== 'plugins') setView({ kind: 'plugins' });
        return;
      case 'spaces':
        if (!(current.kind === 'spaces' && current.spaceId === target.spaceId && current.pageId === target.pageId)) setView({ kind: 'spaces', spaceId: target.spaceId, pageId: target.pageId });
        return;
      case 'coworkers':
        if (!((current.kind === 'coworkers' && current.id === target.id) || (current.kind === 'chat' && !!target.id && current.coworkerId === target.id))) setView({ kind: 'coworkers', id: target.id });
        return;
      case 'models':
        // Models & routing is always a Settings page (#304): never the place Settings' close returns to.
        if (current.kind === 'models' && current.model === target.model) return;
        pendingFromSettingsRef.current = 'models';
        setView(target.model ? { kind: 'models', model: target.model } : { kind: 'models' });
        return;
      default:
        if (current.kind !== target.kind) setView({ kind: target.kind });
    }
  };
  useEffect(() => {
    const onPop = () => applyRoute.current(parsePath(window.location.pathname));
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  // A chat opened by its address carries no project until the chat list says which one it is in.
  useEffect(() => {
    if (view.kind === 'chat' && !view.projectId && activeChatMeta?.projectId) setView({ ...view, projectId: activeChatMeta.projectId });
  }, [view, activeChatMeta]);

  // Not this account's, or no longer anyone's (#359). Every read is scoped to the signed-in
  // account on the server, so another account's chat or project id finds nothing here — it is
  // shown exactly like a deleted one, with nothing about it (not even a title) to show.
  // A coworker's conversation lives in a hidden backing project, so it is in no chat list: never "not found" for that reason.
  const chatMissing = view.kind === 'chat' && !view.coworkerId && workspaceLoaded && !activeChatMeta && !freshChats.current.has(view.chatId)
    && !!historyChecked[view.chatId] && messages.length === 0 && !streamingChats[view.chatId];
  const projectMissing = workspaceLoaded && ((view.kind === 'project' && !activeProject)
    // A new chat addressed into a project (`/p/<id>/new`) that this account does not have.
    || (view.kind === 'chat' && freshChatOpen && !!view.projectId && !projects.some((p) => p.id === view.projectId)));

  const persist = useCallback((chatId: string, msgs: Message[]) => {
    // Reasoning, tool activity and cost are persisted too, so reopening a
    // chat shows the same thinking block and stats it had while streaming
    // instead of a bare answer. The server strips these before replaying
    // history to a model, so they cost nothing in prompt tokens.
    // A failed reply is not saved, except as the record of changes it saved (#658).
    const entries: HistoryEntry[] = entriesFor(msgs);
    // Saves for one chat run in order. If another device saved first, merge its copy with ours
    // (nothing either side wrote is dropped), show the merged transcript, and save that.
    const show = (merged: HistoryEntry[], ours: HistoryEntry[]) => {
      if (sendingChats.current.has(chatId)) { deferredMerges.current[chatId] = { merged, ours }; return; }
      setMessagesByChat((prev) => ({
        ...prev,
        [chatId]: adoptMergedTranscript(prev[chatId] ?? [], merged, uid, (h, id) => messageFromEntry(h, id)),
      }));
    };
    if (!shouldSaveChat(chatId, deletedChats.current)) return;
    const run = async () => {
      if (!shouldSaveChat(chatId, deletedChats.current)) return;
      let next = entries;
      // A merge held back while a reply streamed is folded in now, so the save that follows the
      // stream does not overwrite the other device's turns with our shorter copy.
      const deferred = deferredMerges.current[chatId];
      if (deferred && !sendingChats.current.has(chatId)) {
        delete deferredMerges.current[chatId];
        // #1515: the held copy already holds the turns it was merged with; only what came after them is added.
        const folded = foldDeferredMerge(deferred, next);
        next = folded; show(folded, folded);
      }
      for (let attempt = 0; attempt < 3; attempt++) {
        if (!shouldSaveChat(chatId, deletedChats.current)) return;
        const result = await saveChatHistory(chatId, next, historyRevisions.current[chatId]);
        if (result.ok) { historyRevisions.current[chatId] = result.revision; return; }
        const ours = next;
        const merged = mergeTranscripts(result.conflict.history, ours);
        historyRevisions.current[chatId] = result.conflict.revision;
        if (merged !== ours) {
          next = merged;
          show(merged, ours);
        }
      }
    };
    savesInFlight.current[chatId] = (savesInFlight.current[chatId] ?? 0) + 1;
    // N5 (#1071): a save that still fails is shown, not swallowed; the next message saves the whole
    // transcript again, so the banner says that rather than offering a button.
    historySaves.current[chatId] = (historySaves.current[chatId] || Promise.resolve()).then(run)
      .catch(() => { setProjectError(trRef.current('chat.saveFailed')); })
      .finally(() => { savesInFlight.current[chatId] = Math.max(0, (savesInFlight.current[chatId] ?? 1) - 1); });
  }, []);

  // Chats whose transcript is saved once the render holding their finished turn commits (#2489).
  const persistAfterCommit = useSaveAfterCommit(messagesByChat, persist);

  // Upsert one chat's meta in its list's save queue (shared by the Chat and Cowork send paths).
  const queueMetaUpsert = useCallback((sentTo: string | null, chatId: string, make: (existing: ChatMeta | undefined) => ChatMeta) => {
    void enqueueKeyed(chatMetaSaves.current, sentTo === null ? 'free' : `project:${sentTo}`, async () => {
      // An accepted frame may have moved the chat since this save was queued (#738).
      const projectId = movedChats.current.has(chatId) ? movedChats.current.get(chatId) ?? null : sentTo;
      if (projectId) {
        const project = projectsRef.current.find((p) => p.id === projectId);
        if (!project) return;
        const next = upsertChatMeta(project.chats || [], chatId, make);
        // Ids another list holds were not saved (#765); keep them out of this list's ref too.
        const saved = withoutSkipped(next, skippedChatIds(await saveProjectChats(projectId, next)));
        projectsRef.current = projectsRef.current.map((p) => (p.id === projectId ? { ...p, chats: saved } : p));
      } else {
        const next = upsertChatMeta(freeChatsRef.current, chatId, make);
        freeChatsRef.current = withoutSkipped(next, skippedChatIds(await saveFreeChats(next)));
      }
      // A workspace GET that began before this save may carry the old list.
      workspaceRequest.current += 1;
      // Await (not fire-and-forget) so the refs are back in sync with the
      // server before the next queued task for this key reads them. Every
      // render reassigns projectsRef/freeChatsRef from state at the top of
      // this component, so a render landing between two queued tasks would
      // otherwise reset the ref to the stale pre-save list and the next
      // task's whole-list PUT would drop this task's chat. If this call is
      // itself superseded by a later refreshProjects (request !==
      // workspaceRequest.current), it resolves without touching the refs,
      // but that's fine: the ref writes just above (projectsRef.current /
      // freeChatsRef.current) already reflect this task's saved list, and
      // the later, superseding refresh will bring in server truth anyway.
      await refreshProjects();
    }).catch(() => undefined);
  }, [refreshProjects]);

  // #741: a [[chat]] chosen in the composer is saved on the chat's frame through the list-save path.
  // Before the chat's first save there is no meta yet, so the link waits here for that save.
  const pendingLinks = useRef(new Map<string, string[]>());

  const framingOn = useRef(false);
  framingOn.current = featureFlags.chatFraming === true;

  // Save an accepted frame (#738) through the one move path: into the framed project when it names
  // one, otherwise in place. It runs in the chat's list queue, after its first meta save. A failure
  // keeps the row, marked, so ✓ can try again.
  const acceptFrame = useCallback(async (chatId: string, draft: FrameDraft, tagText?: string) => {
    const edited = tagText === undefined ? draft : frameDraftReducer(draft, { type: 'setTags', text: tagText }) ?? draft;
    // #741: a [[link]] typed before the suggestion was accepted is already in the stored frame; keep it.
    const frame = keepLinks(acceptedFrame(edited.frame), allChatsRef.current.find((c) => c.id === chatId)?.frame);
    setFrameDrafts((prev) => ({ ...prev, [chatId]: { frame: edited.frame, status: 'saving' } }));
    const home = movedChats.current.has(chatId) ? movedChats.current.get(chatId) ?? null : framingHome.current.get(chatId) ?? null;
    const plan = acceptPlan(frame, home);
    try {
      await enqueueKeyed(chatMetaSaves.current, home === null ? 'free' : `project:${home}`, async () => {
        await moveChatToProject(chatId, plan.projectId, frame);
      });
      if (plan.move) movedChats.current.set(chatId, plan.projectId);
      workspaceRequest.current += 1;
      await refreshProjects();
      setFrameDrafts((prev) => { const next = { ...prev }; delete next[chatId]; return next; });
      if (plan.move && viewRef.current.kind === 'chat' && viewRef.current.chatId === chatId) setView({ kind: 'chat', chatId, projectId: plan.projectId });
    } catch {
      setFrameDrafts((prev) => ({ ...prev, [chatId]: { frame: edited.frame, status: 'error' } }));
    }
  }, [refreshProjects]);

  const suggestFrameRef = useRef(async (_chatId: string, _text: string) => {});
  suggestFrameRef.current = async (chatId: string, text: string) => {
    const [suggestion, prefs] = await Promise.all([
      suggestChatFrame(text, chatId),
      fetchFramingPreferences().catch(() => ({ autoAccept: false })),
    ]);
    if (deletedChats.current.has(chatId) || !framingOn.current) return;
    const draft = startDraft(suggestion, chatDestinationIds(projectsRef.current));
    if (!draft) return;
    setFrameDrafts((prev) => ({ ...prev, [chatId]: draft }));
    if (prefs.autoAccept) void acceptFrame(chatId, draft);
  };

  const onFrameAction = useCallback((chatId: string, action: FrameAction) => {
    setFrameDrafts((prev) => {
      const next = frameDraftReducer(prev[chatId] ?? null, action);
      const out = { ...prev };
      if (next) out[chatId] = next; else delete out[chatId];
      return out;
    });
  }, []);

  const handleSend = useCallback(
    async (chatId: string, projectId: string | null, text: string, base?: Message[], turn: { turnToolboxes?: string[]; turnImageIds?: string[]; notice?: string | null; skill?: SkillPin; resend?: ResendOutcome; files?: string[]; variantOf?: VariantSource } = {}) => {
      // `streamingChats` is render state, so two sends in one tick both see it false. The ref
      // is updated synchronously and is the real guard against a duplicate generation.
      if (streamingChats[chatId] || sendingChats.current.has(chatId)) return;
      sendingChats.current.add(chatId);
      // #562/#571: the pin travels with the turn (and is saved with the transcript), so Retry and
      // Regenerate resend the same pin, also after a reload.
      const sentPin = storablePin(turn.skill);
      // #1512: the image sources this message attaches. Always an array on the request; kept on the
      // user turn (in this session only) so Retry and Regenerate send the same images again.
      const sentImages = turnImageIdsToSend(turn.turnImageIds);
      // #1514: the files attached with this message are shown on it, in this session.
      const sentFiles = turn.files?.length ? turn.files : undefined;
      // #1517: the turn this one replaces keeps its answers (Regenerate) or its version (Edit & re-run).
      const variantFields = turn.variantOf?.kind === 'answer' ? answersBeforeRegenerate(turn.variantOf.user, turn.variantOf.reply)
        : turn.variantOf?.kind === 'branch' ? branchesBeforeEdit(turn.variantOf.user, turn.variantOf.tail) : {};
      const userMsg: Message = { id: uid(), role: 'user', content: text, ...(sentPin ? { skill: sentPin } : {}), ...(sentImages.length ? { turnImageIds: sentImages } : {}), ...(sentFiles ? { files: sentFiles } : {}), ...variantFields };
      // History still loading: wait for it so the model sees the earlier turns and the load does
      // not land on top of this turn.
      const pendingLoad = base ? undefined : historyLoads.current[chatId];
      const loaded = pendingLoad ? await pendingLoad : null;
      const existing = base ?? (loaded ? resolveLoadedHistory(messagesRef.current[chatId] ?? [], loaded) : messagesRef.current[chatId] ?? []);
      // Turns, plus the changes earlier replies saved (also failed or paused ones), marked as done (#658).
      const history = modelHistory(existing);
      setMessagesByChat(prev => ({ ...prev, [chatId]: [...existing, userMsg] }));
      // #679: the user message is saved as the turn starts, not only once the reply ends. If the page
      // is reloaded mid-reply, the server then keeps the reply (as stopped, with any change it saved)
      // right after it. The save after the reply runs after this one (per-chat queue) and replaces it.
      if (!deletedChats.current.has(chatId)) persist(chatId, [...existing, userMsg]);
      const replyId = uid();
      setMessagesByChat((prev) => ({
        ...prev,
        [chatId]: [
          ...(prev[chatId] ?? []),
          { id: replyId, role: 'assistant', content: '', reasoning: '', toolCalls: [], ...(turn.notice ? { warning: turn.notice } : {}) },
        ],
      }));
      setStreamingChats((prev) => ({ ...prev, [chatId]: true }));
      setReplyTelemetryByChat((prev) => ({ ...prev, [chatId]: beginReplyTelemetry() }));
      const controller = new AbortController();
      streamAbort.current[chatId] = controller;

      // Upsert the chat's meta on every send, not only the first. Registering
      // once meant updatedAt froze at creation, so a list sorted by recency
      // never actually moved, and there was nothing to preview a chat with.
      // Each write sends the whole list, so it is built from the latest list when its turn in the
      // per-list queue comes (not the list captured when this send began), and writes for one
      // list run in order. Two new chats sent at once therefore both survive.
      const priorMessages = messagesRef.current[chatId] ?? [];
      const sentAt = Date.now();
      const make = (existing: ChatMeta | undefined): ChatMeta => existing
        ? { ...existing, title: titleAfterSend(existing.title, priorMessages, base, text), preview: text.slice(0, 200), updatedAt: sentAt }
        : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt,
            // The chosen mode is the session's even when this turn fell back to Chat (#236).
            ...(modeWithAccess(pendingModesRef.current[chatId] ?? 'chat', taskAccessRef.current) === 'cowork' ? { mode: 'cowork' as const } : {}),
            // #741: [[links]] chosen before the chat's first save travel with that save.
            ...(pendingLinks.current.get(chatId)?.length ? { frame: { projectId, kind: 'question' as const, tags: [], links: pendingLinks.current.get(chatId)!, confirmed: false, source: 'user' as const } } : {}) };
      pendingLinks.current.delete(chatId);
      queueMetaUpsert(projectId, chatId, make);
      // Chat framing (#738): a new chat's first message asks for a frame alongside the reply. It never
      // blocks or delays the send; a miss or an error simply shows nothing.
      if (framingOn.current && existing.length === 0 && !framingAsked.current.has(chatId)) {
        framingAsked.current.add(chatId);
        framingHome.current.set(chatId, projectId);
        void suggestFrameRef.current(chatId, text);
      }

      const startedAt = Date.now();
      let failed = false;
      let streamCompleted = false;
      // #1797: the reply is over when the server says 'done', not when the connection closes: a title event can
      // follow by up to 8 s. Everything that ends the generating state runs once, from 'done' or from the end of
      // the stream, whichever comes first. A new message started in between is never touched by the late call.
      let settled = false;
      const settle = () => {
        if (settled) return;
        settled = true;
        setReplyTelemetryByChat((prev) => ({
          ...prev,
          [chatId]: finishReplyTelemetry(
            prev[chatId],
            controller.signal.aborted ? 'stopped' : failed || !streamCompleted ? 'error' : 'complete',
          ),
        }));
        // Titles and replies stay out of the notification: lock screens are not private.
        if (!controller.signal.aborted) notifyIfAway(failed ? 'Reply failed' : 'Reply ready', failed ? 'noevia could not finish answering.' : 'noevia finished answering.', `reply-${chatId}`, 'replyFinished');
        sendingChats.current.delete(chatId);
        // The engine loads models on demand, so a reply can change what is loaded (#205).
        notifyModelsChanged();
        if (streamAbort.current[chatId] === controller) delete streamAbort.current[chatId];
        setStreamingChats((prev) => {
          const next = { ...prev };
          delete next[chatId];
          return next;
        });
        // A chat deleted mid-reply stays deleted: no settle write, no save.
        if (!deletedChats.current.has(chatId)) {
          persistAfterCommit.add(chatId);
          setMessagesByChat((prev) => ({
            ...prev,
            // Tool approvals and a routing question both die with the request (#793).
            [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? clearTransientStatus(settleReply(m)) : m)),
          }));
        }
      };
      try {
        let acc = '';
        let reasoning = '';
        // Thinking time: the sum of every stretch of thought in this reply, each ended by the answer or a tool
        // call (#1575). Measured here because it is what the person waited through; the engine's own timings
        // cover tokens. Only a stretch that closed writes state, so this costs nothing per token.
        const thinking = createThinkingClock();
        const endThinking = () => {
          const ms = thinking.stop();
          if (ms === undefined) return;
          setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, reasoningMs: ms } : m)) }));
        };
        const tools: ToolCallView[] = [];
        // noevia#2115: whether a "waiting for the model" or "loading the model" line is on this reply.
        let waitLineShown = false;
        for await (const ev of streamChat(
          {
            spaceId: projectId || 'free',
            message: text,
            history,
            projectId,
            chatId,
            mode: 'chat',
            ...(turn.turnToolboxes && turn.turnToolboxes.length ? { turnToolboxes: turn.turnToolboxes } : {}),
            turnImageIds: sentImages,
            // #272: an exact reviewed Skill version for this message. Retry resends the same pin (#562);
            // edits send none.
            ...(turn.skill ? { skill: turn.skill } : {}),
            ...(turn.resend ? { resend: turn.resend } : {}),
          },
          controller.signal,
        )) {
          // After 'done' only the trailing title still matters (#1797); the reply and its chat state are settled.
          if (settled && ev.type !== 'title') continue;
          // The status line: set by a status event, and ended by the first sign that the model is answering, because
          // the server sends no status when a wait ends (noevia#2115).
          const status = statusStep(ev, waitLineShown);
          waitLineShown = status.transientShown;
          if (status.patch) {
            const patch = status.patch;
            setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, ...patch } : m)) }));
          }
          if (ev.type === 'meta' && ev.reasoning) {
            window.dispatchEvent(new Event('cowork-reasoning-updated'));
            setMessagesByChat(prev => ({...prev,[chatId]:(prev[chatId] ?? []).map(m => m.id === replyId ? {...m,reasoningMode:ev.reasoning,reasoningEffort:ev.reasoningEffort} : m)}));
          }
          if (ev.type === 'meta' && ev.model) {
            setReplyTelemetryByChat((prev) => ({
              ...prev,
              [chatId]: applyReplyTelemetry(prev[chatId], { model: ev.model }),
            }));
          }
          if (ev.type === 'telemetry') {
            setReplyTelemetryByChat((prev) => ({
              ...prev,
              [chatId]: applyReplyTelemetry(prev[chatId], {
                phase: ev.phase,
                model: ev.model,
                timeToFirstToken: ev.timeToFirstToken,
              }),
            }));
          }
          // #1551: the server's context meter at prep and after each tool round. It counts tool output the client
          // cannot see, so it is kept on this reply (with the prose it already covers) and ChatContext reads it there.
          if (ev.type === 'context') {
            const meter = contextMeterFromEvent(ev);
            if (meter) setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, contextMeter: { meter, replyBytes: utf8Bytes(m.content) } } : m)) }));
          }
          // #778: where this reply went (local/cloud, with the reason), and the sensitivity card.
          if (ev.type === 'meta' && isRouteTarget(ev.routing)) {
            const target = { route: ev.routing.route, reason: ev.routing.reason, ...(typeof ev.routing.detail === 'string' ? { detail: ev.routing.detail } : {}) };
            setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, routeTarget: target, routePending: undefined } : m)) }));
          }
          if (ev.type === 'route_pending' && typeof ev.id === 'string') {
            const pending = { id: ev.id, flag: typeof ev.flag === 'string' ? ev.flag : 'unavailable' } as NonNullable<Message['routePending']>;
            notifyIfAway('Approval needed', 'A message is waiting for you in noevia.', `approval-${chatId}`, 'approvalNeeded');
            setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, routePending: pending } : m)) }));
          } else if (ev.type === 'route_remembered') {
            const patch: Partial<ChatMeta> = {};
            if (typeof ev.forceLocal === 'boolean') patch.forceLocal = ev.forceLocal;
            if (typeof ev.allowCloud === 'boolean') patch.allowCloud = ev.allowCloud;
            // The chat's current list: an accepted frame may have moved it mid-reply (#793).
            patchChatRef.current(chatHome(chatId, allChatsRef.current, movedChats.current, projectId), chatId, patch);
          } else if (ev.type === 'title' && typeof ev.title === 'string') {
            // #1785: the title the server generated after the first reply. Applied to the meta as it is when the save
            // runs, and only over the title derived from the first message, so a rename made meanwhile is kept.
            // Reopen: the title can follow a later turn (the first reply was stopped), so "still derived" is judged
            // against the chat's FIRST message, not this turn's.
            const generated = ev.title;
            const firstMessage = existing.find((m) => m.role === 'user')?.content ?? text;
            patchChatRef.current(chatHome(chatId, allChatsRef.current, movedChats.current, projectId), chatId,
              (current) => { const title = adoptGeneratedTitle(current.title, firstMessage, generated); return title ? { title } : null; });
          }
          if (ev.type === 'meta' && ev.route) {
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, senderLabel: `Assistant · Auto (${ev.route})`, routingDecision: ev.routingDecision } : m)),
            }));
          } else if (ev.type === 'sources' && Array.isArray(ev.sources)) {
            setMessagesByChat(prev => ({ ...prev, [chatId]: (prev[chatId] ?? []).map(m => m.id === replyId ? { ...m, sources: ev.sources } : m) }));
          } else if (ev.type === 'skills_scope') {
            setMessagesByChat(prev => ({ ...prev, [chatId]: (prev[chatId] ?? []).map(m => m.id === replyId ? { ...m, skillScope: ev.text || undefined } : m) }));
          } else if (ev.type === 'tools_scope') {
            setMessagesByChat(prev => ({ ...prev, [chatId]: (prev[chatId] ?? []).map(m => m.id === replyId ? { ...m, toolScope: ev.text || undefined, toolScopeBoxes: ev.boxes } : m) }));
          } else if (ev.type === 'warning' && ev.text) {
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, warning: ev.text } : m)),
            }));
          } else if (ev.type === 'reasoning' && ev.text) {
            thinking.start();
            reasoning += ev.text;
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, reasoning } : m)),
            }));
          } else if (ev.type === 'preamble' && ev.text) {
            // Narration the model wrote before calling tools belongs with its
            // thinking, not in the answer.
            const at = acc.lastIndexOf(ev.text);
            if (at >= 0) acc = acc.slice(0, at) + acc.slice(at + ev.text.length);
            reasoning += (reasoning ? '\n\n' : '') + ev.text.trim();
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, content: acc.trimStart(), reasoning } : m)),
            }));
          } else if (ev.type === 'delta' && ev.text) {
            if (ev.text.trim()) endThinking();
            acc += ev.text;
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, content: acc } : m)),
            }));
          } else if (ev.type === 'tool') {
            // Deciding to use a tool is where the thinking before it ends.
            endThinking();
            // One tool call arrives as many deltas (the name once, then the
            // arguments a few characters at a time). The server sends the
            // accumulated state keyed by index, so slot it in rather than
            // appending — appending rendered one chip per delta, most of them
            // nameless with a fragment of JSON for arguments.
            const at = typeof ev.index === 'number' ? ev.index : tools.length;
            tools[at] = { name: ev.name || 'tool', args: ev.args || '', status: 'running' };
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) =>
                m.id === replyId ? { ...m, toolCalls: tools.filter(Boolean).map((t) => ({ ...t })) } : m,
              ),
            }));
          } else if (ev.type === 'tool_pending') {
            // A write tool is waiting on the user. The stream stays open, so
            // the chip becomes an approve/deny prompt in place rather than the
            // reply appearing to stall for no reason.
            const at = typeof ev.index === 'number' ? ev.index : Math.max(0, tools.length - 1);
            tools[at] = pendingToolCall(ev);
            notifyIfAway('Approval needed', 'A tool is waiting for you in noevia.', `approval-${chatId}`, 'approvalNeeded');
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) =>
                m.id === replyId ? { ...m, toolCalls: tools.filter(Boolean).map((t) => ({ ...t })) } : m,
              ),
            }));
          } else if (ev.type === 'usage') {
            const stats = {
              promptTokens: ev.promptTokens ?? undefined,
              completionTokens: ev.completionTokens ?? undefined,
              totalTokens: ev.totalTokens ?? undefined,
              tokensPerSecond: ev.tokensPerSecond ?? undefined,
              elapsedMs: Date.now() - startedAt,
            };
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, stats } : m)),
            }));
            setReplyTelemetryByChat((prev) => ({
              ...prev,
              [chatId]: applyReplyTelemetry(prev[chatId], {
                phase: 'streaming', model: ev.model,
                promptTokens: ev.promptTokens,
                completionTokens: ev.completionTokens,
                totalTokens: ev.totalTokens,
                tokensPerSecond: ev.tokensPerSecond,
                timeToFirstToken: ev.timeToFirstToken,
                drafted: ev.drafted,
                accepted: ev.accepted,
              }),
            }));
            // Totals are engine-scoped, so reconcile them separately without
            // letting that response replace this chat's request-local facts.
            const statsSeq = statsGate.current.next();
            void fetchStats().then((s) => { if (statsGate.current.isLatest(statsSeq)) setStats(s); }).catch(() => undefined);
          } else if (ev.type === 'done') {
            streamCompleted = true;
            settle();
          } else if (ev.type === 'paused') {
            // #658: step supervision stopped the reply after tool steps that finished. Not a
            // failure: the reply ends normally ('done' follows) with a note of what was saved.
            // #666: or the person declined a write, and the reply ended with no model text.
            const applied = typeof ev.applied === 'number' && Number.isInteger(ev.applied) && ev.applied >= 0 ? ev.applied : 0;
            const pause: ReplyPause = ev.reason === 'declined' ? { reason: 'declined', applied, declined: declinedNames(ev.declined) }
              : ev.reason === 'sensitive-tool-result' ? { reason: 'sensitive', applied } : { reason: 'supervision', applied };
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? { ...m, paused: pause } : m)),
            }));
          } else if (ev.type === 'error') {
            // noevia#2115: a refusal from the local model's queue carries a stable code, worded by failureCopy.
            throw Object.assign(new Error(ev.text || 'Generation failed'), typeof ev.code === 'string' ? { code: ev.code } : {});
          } else if (ev.type === 'tool_result' && ev.name) {
            // Mark the call that produced it as complete rather than adding a
            // second chip for the same call. This also clears any 'pending'
            // state, so an approved or refused call stops offering buttons
            // that would now 404.
            // #1575: a result whose index was never announced joins its open call of the same name, not a new chip.
            const done = resultSlot(tools, typeof ev.index === 'number' ? ev.index : undefined, ev.name);
            const chip = finishedToolCall(done >= 0 ? tools[done] : undefined, { name: ev.name, text: ev.text, applied: ev.applied === true, target: ev.target, declined: ev.declined === true, notRun: ev.notRun === true, public: ev.public === true }, TOOL_RESULT_LIMIT);
            if (done >= 0) tools[done] = chip; else tools.push(chip);
            setMessagesByChat((prev) => ({
              ...prev,
              [chatId]: (prev[chatId] ?? []).map((m) =>
                m.id === replyId ? { ...m, toolCalls: tools.filter(Boolean).map((t) => ({ ...t })) } : m,
              ),
            }));
          }
        }
      } catch (err) {
        // #1797: the reply already finished; a connection that drops while waiting for the title changes nothing.
        if (settled) console.warn('Stream ended after the reply finished', err);
        else if (controller.signal.aborted) {
          // User pressed Stop (or navigated away): keep what streamed in,
          // mark nothing as an error. #1447: a reply stopped while still thinking has no
          // answer either, so it is labelled Stopped too (its thinking stays visible).
          // #1784: a reply stopped partway keeps its text and its sender, and is marked stopped,
          // so it is never mistaken for a finished answer.
          setMessagesByChat((prev) => ({
            ...prev,
            [chatId]: (prev[chatId] ?? []).map((m) =>
              m.id === replyId && !m.content
                ? { ...m, senderLabel: STOPPED_SENDER }
                : m.id === replyId ? { ...m, stopped: true } : m,
            ),
          }));
        } else {
          failed = true;
          // The raw exception stays in the console; the reply says it in plain words (#1472), and keeps
          // whatever text had streamed in, marked incomplete, instead of replacing it (#1547).
          console.error('Reply failed', err);
          // #1547: the failure may say output was preserved only when partial text is on screen for this reply.
          setMessagesByChat((prev) => ({
            ...prev,
            [chatId]: (prev[chatId] ?? []).map((m) => (m.id === replyId ? failedReply(m, failureCopy(err, translateNow, Boolean(m.content.trim()))) : m)),
          }));
        }
      } finally {
        settle();
      }
    },
    [refreshProjects, streamingChats, queueMetaUpsert, persist],
  );

  // A Cowork turn (#236): start a task on the code harness through /api/chat (the server guards
  // admin, the harness flag and the project) and show it as an inline task card. A refusal is an
  // error reply with Retry; it is never quietly re-run as a Chat turn.
  const handleCoworkSend = useCallback(
    async (chatId: string, projectId: string, text: string, repository: string) => {
      if (streamingChats[chatId] || sendingChats.current.has(chatId)) return;
      sendingChats.current.add(chatId);
      const pendingLoad = historyLoads.current[chatId];
      const loaded = pendingLoad ? await pendingLoad : null;
      const existing = loaded ? resolveLoadedHistory(messagesRef.current[chatId] ?? [], loaded) : messagesRef.current[chatId] ?? [];
      const replyId = uid();
      setMessagesByChat(prev => ({ ...prev, [chatId]: [...existing, { id: uid(), role: 'user', content: text },
        { id: replyId, role: 'assistant', content: '', senderLabel: COWORK_SENDER, processingStatus: translateNow('chat.cowork.starting') }] }));
      setStreamingChats(prev => ({ ...prev, [chatId]: true }));
      const sentAt = Date.now();
      queueMetaUpsert(projectId, chatId, (meta) => meta
        ? { ...meta, preview: text.slice(0, 200), updatedAt: sentAt, mode: 'cowork' }
        : { id: chatId, title: deriveChatTitle(text), preview: text.slice(0, 200), updatedAt: sentAt, mode: 'cowork' });
      let patch: Partial<Message>;
      try {
        const task = await startCowork({ projectId, chatId, repository, message: text });
        const repo = task.repository || repository;
        patch = { content: task.branch ? translateNow('chat.cowork.startedBranch', { repo, branch: task.branch }) : translateNow('chat.cowork.started', { repo }),
          coworkTask: { projectId, taskId: task.taskId, repository: task.repository || repository }, processingStatus: undefined };
      } catch (err) {
        patch = coworkStartFailure(translateNow('chat.cowork.failed', { reason: err instanceof Error ? err.message : translateNow('chat.cowork.unknownError') }), repository);
      }
      sendingChats.current.delete(chatId);
      setStreamingChats(prev => { const next = { ...prev }; delete next[chatId]; return next; });
      if (!deletedChats.current.has(chatId)) {
        persistAfterCommit.add(chatId);
        setMessagesByChat(prev => ({ ...prev, [chatId]: (prev[chatId] ?? []).map(m => (m.id === replyId ? { ...m, ...patch } : m)) }));
      }
    },
    [streamingChats, queueMetaUpsert],
  );

  const activeMode: ChatMode = view.kind === 'chat' ? sessionMode(activeChatMeta?.mode, pendingModes[view.chatId]) : 'chat';

  const sendToCurrent = useCallback(
    (text: string, turn: { turnToolboxes?: string[]; turnImageIds?: string[]; notice?: string | null; cowork?: { repository: string }; skill?: SkillPin; files?: string[] } = {}) => {
      if (view.kind !== 'chat') return;
      const chatId = view.chatId;
      const projectId = view.projectId ?? activeChatMeta?.projectId ?? null;
      if (turn.cowork && projectId) void handleCoworkSend(chatId, projectId, text, turn.cowork.repository);
      else void handleSend(chatId, projectId, text, undefined, turn);
    },
    [activeChatMeta, handleSend, handleCoworkSend, view],
  );

  // Retry a failed exchange: drop the failed assistant bubble and the user
  // message that triggered it, then re-send that same text. History rebuild
  // in handleSend excludes error messages, so nothing stale leaks in.
  const retryLast = useCallback((chatId: string, messageId: string) => {
    if (streamingChats[chatId]) return;
    const msgs = messagesRef.current[chatId] ?? [];
    const index = msgs.findIndex(m => m.id === messageId && (m.error || m.interrupted));
    // Retry is offered only for the final exchange. Never truncate later history.
    if (index !== msgs.length - 1 || index < 1 || msgs[index - 1].role !== 'user') return;
    const projectId = view.kind === 'chat' ? view.projectId ?? activeChatMeta?.projectId ?? null : null;
    const failed = msgs[index];
    if (failed.coworkRepository && projectId) {
      // Retry on the harness that failed, never on the other one.
      messagesRef.current = { ...messagesRef.current, [chatId]: msgs.slice(0, index - 1) };
      setMessagesByChat(prev => ({ ...prev, [chatId]: msgs.slice(0, index - 1) }));
      void handleCoworkSend(chatId, projectId, msgs[index - 1].content, failed.coworkRepository);
      return;
    }
    // #562/#571: resend with the same pin, read from the persisted turn. If that Skill has since
    // been disabled the server refuses with a readable 409 instead of quietly running the message
    // as Automatic.
    // #658: a failed reply that had already saved changes stays as their record, so the resend
    // tells the model they are done instead of replaying them (rerunBase).
    const pin = storablePin(msgs[index - 1].skill);
    void handleSend(chatId, projectId, msgs[index - 1].content, rerunBase(msgs, index), { ...(pin ? { skill: pin } : {}), turnImageIds: msgs[index - 1].turnImageIds, resend: resendOutcome('retry', failed) });
  }, [activeChatMeta, handleSend, handleCoworkSend, streamingChats, view]);

  // Edit an earlier message and re-run the conversation from that point.
  // Everything after the edited message is dropped rather than kept as dead
  // context: the point is to correct the prompt that led somewhere wrong, so
  // paying to re-send the wrong turns (and letting the model keep reading
  // them) would defeat it. The truncated tail is gone — same trade the
  // "edit" affordance makes in other chat apps.
  const editAndResend = useCallback(
    (chatId: string, messageId: string, nextText: string) => {
      if (streamingChats[chatId]) return;
      const msgs = messagesRef.current[chatId] ?? [];
      const index = msgs.findIndex((m) => m.id === messageId);
      if (index < 0 || msgs[index].role !== 'user') return;
      const text = nextText.trim();
      if (!text) return;
      const projectId =
        view.kind === 'chat' ? view.projectId ?? activeChatMeta?.projectId ?? null : null;
      // #658: the records of changes saved by the dropped replies stay (editBase).
      void handleSend(chatId, projectId, text, editBase(msgs, index), { variantOf: { kind: 'branch', user: msgs[index], tail: msgs.slice(index + 1) } });
    },
    [activeChatMeta, handleSend, streamingChats, view],
  );

  // #356: Regenerate replaces the last completed assistant reply by re-running the same user
  // turn — the same truncate-and-resend `handleSend` path Retry and Edit-and-re-run already use,
  // not a new endpoint. planRegenerate (regenerate.ts) does the guarding and truncation and
  // returns only the original user text plus the transcript before it, so nothing of the old
  // reply itself (routing decision, telemetry, thinking) can leak into the resend.
  const regenerateLast = useCallback((chatId: string, messageId: string) => {
    if (streamingChats[chatId]) return;
    const msgs = messagesRef.current[chatId] ?? [];
    const plan = planRegenerate(msgs, messageId);
    if (!plan) return;
    const projectId = view.kind === 'chat' ? view.projectId ?? activeChatMeta?.projectId ?? null : null;
    void handleSend(chatId, projectId, plan.userText, plan.base, { ...(plan.skill ? { skill: plan.skill } : {}), turnImageIds: plan.turnImageIds, resend: resendOutcome('regenerate', msgs[msgs.length - 1]), variantOf: { kind: 'answer', user: msgs[msgs.length - 2], reply: msgs[msgs.length - 1] } });
  }, [activeChatMeta, handleSend, streamingChats, view]);

  // #1517: the 1/2 switcher. Shows another stored answer or version of a turn and saves the chat with it.
  const showVariant = useCallback((chatId: string, pick: (msgs: Message[]) => Message[] | null) => {
    if (streamingChats[chatId] || sendingChats.current.has(chatId)) return;
    const msgs = messagesRef.current[chatId] ?? [];
    const updated = pick(msgs);
    if (!updated) return;
    messagesRef.current = { ...messagesRef.current, [chatId]: updated };
    setMessagesByChat((prev) => ({ ...prev, [chatId]: updated }));
    if (!deletedChats.current.has(chatId)) persist(chatId, updated);
  }, [persist, streamingChats]);
  const chooseAnswer = useCallback((chatId: string, userId: string, next: number) => showVariant(chatId, (msgs) => { const i = msgs.findIndex((m) => m.id === userId); return i < 0 ? null : selectAnswer(msgs, i, next); }), [showVariant]);
  const chooseVersion = useCallback((chatId: string, userId: string, next: number) => showVariant(chatId, (msgs) => { const i = msgs.findIndex((m) => m.id === userId); return i < 0 ? null : selectBranch(msgs, i, next, uid); }), [showVariant]);

  // A coworker with a conversation (#2446): the existing chat view on that chat, under the coworker's own address.
  const openCoworkerConversation = useCallback((c: { id: string; chatId: string | null; projectId: string | null }) => {
    if (!c.chatId) return;
    markReplace();
    setView({ kind: 'chat', chatId: c.chatId, projectId: c.projectId, coworkerId: c.id });
  // eslint-disable-next-line react-hooks/exhaustive-deps -- markReplace only touches refs
  }, []);
  const startFreeChat = useCallback(() => {
    const chatId = freshChatId();
    loadedChats.current.add(chatId);
    setMessagesByChat((prev) => ({ ...prev, [chatId]: [] }));
    setView({ kind: 'chat', chatId, projectId: null });
  }, []);

  // A prompt suggestion (Settings → Connectors) starts a new chat and sends it once that chat is on screen.
  const startFreeChatWith = useCallback((text: string) => {
    const chatId = freshChatId();
    loadedChats.current.add(chatId);
    pendingFirstSend.current = { chatId, projectId: null, text };
    setMessagesByChat((prev) => ({ ...prev, [chatId]: [] }));
    setSettingsOpen(false);
    setAppMode('chat');
    setView({ kind: 'chat', chatId, projectId: null });
  }, []);

  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const appleKeys = useGlobalShortcuts({
    search: () => { setSettingsOpen(false); setAppMode('chat'); window.dispatchEvent(new Event(OPEN_SEARCH)); },
    newChat: () => { setSettingsOpen(false); setAppMode('chat'); startFreeChat(); },
    settings: () => openSettings(),
    help: () => setShortcutsOpen(true),
  });

  const startProjectChat = useCallback(
    (projectId: string) => {
      const chatId = freshChatId();
      loadedChats.current.add(chatId);
      setMessagesByChat((prev) => ({ ...prev, [chatId]: [] }));
      setView({ kind: 'chat', chatId, projectId });
    },
    [],
  );

  // #1576: the Code sidebar's "New task" is a shortcut, not a separate view: a new chat in the
  // chosen project with Task (internal id 'cowork') preselected in the composer. It is only offered
  // to a viewer the server lets run Task (CodingWorkspace shows the picker after useCodeAccess says
  // 'allowed'); the composer and chat-mode.cjs still decide each send, so nothing is bypassed.
  const startProjectTask = useCallback(
    (projectId: string) => {
      const chatId = freshChatId();
      loadedChats.current.add(chatId);
      setPendingModes((prev) => ({ ...prev, [chatId]: 'cowork' }));
      setMessagesByChat((prev) => ({ ...prev, [chatId]: [] }));
      setSettingsOpen(false);
      setAppMode('chat');
      setView({ kind: 'chat', chatId, projectId });
    },
    [],
  );

  // Send straight from the project page: open a new chat in the project and
  // deliver the first message into it, rather than dropping into a blank chat
  // the person then has to retype into.
  //
  // The send cannot happen inline with setView. Navigating away from a chat
  // aborts any in-flight generation, and that cleanup runs when the new view
  // commits — after this handler — so a stream started here would be aborted
  // by the very navigation that opened it. Hand the message to an effect that
  // fires once the view is the one we are sending into.
  const startProjectChatWith = useCallback(
    (projectId: string, text: string, skill?: SkillPin) => {
      const chatId = freshChatId();
      // Without this the lazy-history effect fetches this brand-new chat's
      // (empty) history and overwrites the message we are about to send.
      loadedChats.current.add(chatId);
      pendingFirstSend.current = { chatId, projectId, text, ...(skill ? { skill } : {}) };
      setMessagesByChat((prev) => ({ ...prev, [chatId]: [] }));
      setView({ kind: 'chat', chatId, projectId });
    },
    [],
  );

  useEffect(() => {
    const pending = pendingFirstSend.current;
    if (!pending) return;
    if (view.kind !== 'chat' || view.chatId !== pending.chatId) return;
    pendingFirstSend.current = null;
    void handleSend(pending.chatId, pending.projectId, pending.text, [], pending.skill ? { skill: pending.skill } : {});
  }, [view, handleSend]);

  const handleCreateProject = useCallback(
    async (body: { icon?: string; color?: string; name: string; goal: string; instructions: string; files: { name: string; content: string }[] }) => {
      // No routing sent: the server applies the default from Models → Routing.
      // #1522: a new project starts Automatic (tools chosen by routing), not on the old Manual default.
      const project = await createProject({ ...body, toolsMode: NEW_PROJECT_TOOLS_MODE });
      // #1417: the new project is in the list before the page for it opens, and stays there until a
      // workspace read includes it (that read can still be behind the create).
      rememberCreatedProject(createdProjects.current, project, Date.now());
      const next = [...projectsRef.current.filter((p) => p.id !== project.id), project];
      projectsRef.current = next;
      setProjects(next);
      refreshProjects();
      setView({ kind: 'project', id: project.id });
    },
    [refreshProjects],
  );

  // The body of a debounced project patch (the 600 ms timer in handlePatchProject).
  const flushProjectPatch = useCallback(
    (projectId: string, merged: Partial<Project>) => {
      saveProjectConfig(projectId, merged)
        .then(() => refreshProjects())
        .catch((e: unknown) => {
          // Swallowing this was how a source could appear to save and then
          // vanish: the optimistic entry survived until the next refresh,
          // which is usually the first message sent in a chat. A patch that
          // did not land has to say so, and the state has to go back to
          // whatever the server actually holds.
          setProjectError(projectSaveErrorText(e, tr));
          refreshProjects();
        });
    },
    [refreshProjects, tr],
  );
  const patchQueue = useMemo<PatchQueue<Partial<Project>>>(() => ({ timers: patchTimers.current, pending: pendingPatches.current }), []);

  const handleDeleteProject = useCallback(
    (id: string) => {
      // A project created here and deleted before the server listed it must not reappear (#1417).
      createdProjects.current.delete(id);
      // A pin/archive made just before the delete is still waiting on its debounce; saving it
      // after the project is gone would report a false save error (#942).
      const held = takeProjectPatch(patchQueue, id);
      deleteProject(id)
        .then(() => {
          takeProjectPatch(patchQueue, id);
          refreshProjects();
          // Only leave the screen when it shows the deleted project or one of its chats: deleting
          // another project from the sidebar must not pull you out of a free chat or Diary. The
          // deleted address is dead either way, so replace it rather than leave it behind Back.
          const chatProjectOf = (chatId: string) => allChatsRef.current.find((c) => c.id === chatId)?.projectId;
          if (viewBelongsToProject(viewRef.current, id, chatProjectOf)) {
            markReplace();
            setView({ kind: 'projects' });
          }
          // Settings' close must never resolve back into a deleted project (or a chat inside
          // it) — that view is gone even if it was not the one on screen (e.g. reached this
          // project via a chat, then opened Models & routing before deleting it elsewhere).
          navRef.current = withoutProject(navRef.current, id, { kind: 'projects' });
        })
        .catch(() => {
          // The project is still there: say so, and put back the patch held for the delete.
          setProjectError(tr('projectDelete.failed'));
          restoreProjectPatch(patchQueue, id, held, flushProjectPatch);
        });
    },
    [refreshProjects, patchQueue, flushProjectPatch, tr],
  );

  // Handles both project chats and free chats (projectId null).
  const handleDeleteChat = useCallback(
    (projectId: string | null, chatId: string) => {
      const req = projectId ? deleteChat(projectId, chatId) : deleteFreeChat(chatId);
      // Resolves to whether the delete happened, for callers that report it (Archived chats, #232).
      return req
        .then(() => {
          // Stop the live reply first so its stream cannot write the chat back, then forget every
          // per-chat record; later saves for this id are refused (see shouldSaveChat).
          deletedChats.current.add(chatId);
          abortStream(chatId);
          loadedChats.current.delete(chatId);
          sendingChats.current.delete(chatId);
          persistAfterCommit.delete(chatId);
          delete deferredMerges.current[chatId];
          delete historyRevisions.current[chatId];
          delete historyLoads.current[chatId];
          delete historySaves.current[chatId];
          setStreamingChats((prev) => {
            if (!(chatId in prev)) return prev;
            const next = { ...prev };
            delete next[chatId];
            return next;
          });
          setMessagesByChat((prev) => {
            const next = { ...prev };
            delete next[chatId];
            return next;
          });
          // Only the open chat moves the view: a project chat returns to its project, a free chat
          // to a fresh new chat, so the next message does not go to the deleted id.
          if (viewRef.current.kind === 'chat' && viewRef.current.chatId === chatId) {
            markReplace();
            if (projectId) setView({ kind: 'project', id: projectId });
            else startFreeChat();
          }
          // As above (deleting a project): Settings' close must never resolve back into a
          // deleted chat, on screen or not.
          navRef.current = withoutChat(navRef.current, chatId, projectId ? { kind: 'project', id: projectId } : freshChatView());
          refreshProjects();
          return true;
        })
        .catch(() => false);
    },
    [refreshProjects, abortStream, startFreeChat],
  );

  // A metadata POST contains the whole list. Save one action at a time per list,
  // reading the latest list only when that action reaches the head of the queue.
  // Keep the UI at its confirmed state until the save succeeds; a failed save
  // then needs no rollback or workspace fetch (which can fail at the same time).
  const patchChatRef = useRef<(projectId: string | null, chatId: string, patch: Partial<ChatMeta> | ((current: ChatMeta) => Partial<ChatMeta> | null)) => void>(() => undefined);
  const handlePatchChat = useCallback(
    (projectId: string | null, chatId: string, patchOrUpdate: Partial<ChatMeta> | ((current: ChatMeta) => Partial<ChatMeta> | null)) => {
      const key = projectId === null ? 'free' : `project:${projectId}`;
      const save = async () => {
        const list = projectId === null
          ? freeChatsRef.current
          : projectsRef.current.find((p) => p.id === projectId)?.chats;
        const current = list?.find((c) => c.id === chatId);
        if (!list || !current) return;
        // #741: an update function is computed from the meta as it is when this save's turn in the
        // list queue comes, so a frame edit (a [[link]]) never overwrites a change saved just before it.
        const patch = typeof patchOrUpdate === 'function' ? patchOrUpdate(current) : patchOrUpdate;
        if (!patch) return;
        // The chat-list endpoints store at most 120 title characters.
        const savedPatch = typeof patch.title === 'string' ? { ...patch, title: patch.title.slice(0, 120) } : patch;
        const next = list.map((c) => (c.id === chatId ? { ...c, ...savedPatch } : c));
        try {
          const result = projectId === null ? await saveFreeChats(next) : await saveProjectChats(projectId, next);
          // A workspace GET that began before this save may carry the old meta.
          workspaceRequest.current += 1;
          // This tab's list was stale: the server kept chats that live in another list out of it
          // (#765). Show the server's lists instead of a change that did not land here.
          if (skippedChatIds(result).length) { await refreshProjects(); return; }
          // A workspace refresh or chat send may have changed other fields while
          // this request was in flight. Apply only this action to the latest list.
          if (projectId === null) {
            freeChatsRef.current = freeChatsRef.current.map((c) => (c.id === chatId ? { ...c, ...savedPatch } : c));
            setFreeChats((prev) => prev.map((c) => (c.id === chatId ? { ...c, ...savedPatch } : c)));
          } else {
            projectsRef.current = projectsRef.current.map((p) => p.id === projectId
              ? { ...p, chats: (p.chats || []).map((c) => (c.id === chatId ? { ...c, ...savedPatch } : c)) }
              : p);
            setProjects((prev) => prev.map((p) => p.id === projectId
              ? { ...p, chats: (p.chats || []).map((c) => (c.id === chatId ? { ...c, ...savedPatch } : c)) }
              : p));
          }
        } catch (e) {
          setProjectError(`Chat change did not save — ${e instanceof Error ? e.message : 'the server rejected it'}. Try again.`);
        }
      };
      const pending = (chatMetaSaves.current.get(key) || Promise.resolve()).then(save);
      chatMetaSaves.current.set(key, pending);
      void pending.finally(() => { if (chatMetaSaves.current.get(key) === pending) chatMetaSaves.current.delete(key); });
    },
    [refreshProjects],
  );

  // #1511: "Move to <project>" / "Remove from project" in the chat menu. It is the same move path as an
  // accepted frame (moveChatToProject, POST /api/chats/:id/move), queued in the chat's current list so it
  // cannot race a meta save. Only the list changes: the transcript stays put, and the frame is not sent,
  // so the server keeps the saved one with the chat.
  const moveChatTo = useCallback((chatId: string, fromProjectId: string | null, toProjectId: string | null) => {
    if (fromProjectId === toProjectId) return;
    const home = chatHome(chatId, allChatsRef.current, movedChats.current, fromProjectId);
    const key = home === null ? 'free' : `project:${home}`;
    setProjectError(null);
    const pending = (chatMetaSaves.current.get(key) || Promise.resolve()).then(async () => {
      await moveChatToProject(chatId, toProjectId);
      movedChats.current.set(chatId, toProjectId);
      workspaceRequest.current += 1;
      await refreshProjects();
      if (viewRef.current.kind === 'chat' && viewRef.current.chatId === chatId) setView({ kind: 'chat', chatId, projectId: toProjectId });
    }).catch(() => { setProjectError(tr('sidebar.moveChatFailed')); });
    chatMetaSaves.current.set(key, pending);
    void pending.finally(() => { if (chatMetaSaves.current.get(key) === pending) chatMetaSaves.current.delete(key); });
  }, [refreshProjects, tr]);

  const linkChat = useCallback((chatId: string, projectId: string | null, targetId: string) => {
    if (!targetId || targetId === chatId) return;
    const meta = allChatsRef.current.find((c) => c.id === chatId);
    if (!meta && !(messagesRef.current[chatId]?.length)) {
      const pending = pendingLinks.current.get(chatId) ?? [];
      if (!pending.includes(targetId)) pendingLinks.current.set(chatId, [...pending, targetId].slice(0, MAX_FRAME_LINKS));
      return;
    }
    const home = chatHome(chatId, allChatsRef.current, movedChats.current, projectId);
    handlePatchChat(home, chatId, (current) => { const frame = frameWithLink(current, chatId, targetId, home); return frame ? { frame } : null; });
  }, [handlePatchChat]);
  patchChatRef.current = (projectId, chatId, patch) => handlePatchChat(projectId, chatId, patch);
  // #778: the answer to a "This looks sensitive" card. The card stays until the reply's meta says
  // where it went; a failed post leaves it answerable.
  const answerRoute = useCallback((chatId: string, messageId: string, pendingId: string, choice: 'cloud' | 'local', remember: boolean) => {
    const setBusy = (busy: boolean) => setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === messageId && m.routePending ? { ...m, routePending: { ...m.routePending, busy } } : m)) }));
    setBusy(true);
    decideRoute(pendingId, choice, remember)
      .then(() => setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === messageId ? { ...m, routePending: undefined } : m)) })))
      .catch(() => { setBusy(false); setMessagesByChat((prev) => ({ ...prev, [chatId]: (prev[chatId] ?? []).map((m) => (m.id === messageId ? { ...m, warning: tr('chat.routing.decideError') } : m)) })); });
  }, [tr]);

  // #236: before the first message the mode changes in place; after it, the other harness would
  // run on context it never saw, so ChatView asks first and this opens a new session instead.
  const changeMode = useCallback((mode: ChatMode, newSession: boolean) => {
    if (view.kind !== 'chat') return;
    const projectId = view.projectId ?? activeChatMeta?.projectId ?? null;
    if (newSession) {
      const chatId = freshChatId();
      loadedChats.current.add(chatId);
      setPendingModes(prev => ({ ...prev, [chatId]: mode }));
      setMessagesByChat(prev => ({ ...prev, [chatId]: [] }));
      setView({ kind: 'chat', chatId, projectId });
      return;
    }
    setPendingModes(prev => ({ ...prev, [view.chatId]: mode }));
    if (activeChatMeta) handlePatchChat(activeChatMeta.projectId ?? null, view.chatId, { mode });
  }, [activeChatMeta, handlePatchChat, view]);

  // Saving the project settings dialog. Unlike the debounced rail edits this
  // lands immediately and then pulls the attached folders, because a folder
  // that is attached but not read is indistinguishable from one that does not
  // work: the project lists it and the model sees nothing.
  const saveProjectAndSync = useCallback(
    async (projectId: string, patch: Partial<Project>, options: { storageRetry?: boolean } = {}) => {
      // #1886: keys this press leaves unchanged (the folder list on "Refresh from storage") are not a
      // settings write. Queued rail edits are still flushed with it.
      const requested = patch;
      const changed = changedProjectPatch(projectsRef.current.find((p) => p.id === projectId), requested);
      patch = { ...pendingPatches.current[projectId], ...changed };
      delete pendingPatches.current[projectId];
      const hasWrite = Object.keys(patch).length > 0;
      if (hasWrite) setProjects((prev) => prev.map((p) => (p.id === projectId ? { ...p, ...patch, updatedAt: Date.now() } : p)));
      // A pending debounced patch would otherwise land after this one and
      // overwrite it with older values.
      if (patchTimers.current[projectId]) {
        clearTimeout(patchTimers.current[projectId]);
        delete patchTimers.current[projectId];
      }
      try {
        if (hasWrite) await saveProjectConfig(projectId, patch);
      } catch (e) {
        setProjectError(projectSaveErrorText(e, tr));
        refreshProjects();
        throw e;
      }
      try {
        // Sync whenever the folder list is touched at all, including when it
        // is emptied. Requiring a non-empty list meant detaching the LAST
        // folder skipped the sync and left its files behind — detaching one of
        // several worked, because the sync rebuilds from what remains, which
        // is why the behaviour looked arbitrary.
        if (Array.isArray(requested.sourceFolders)) {
          // #1428/#1429: only the person's own "Refresh from storage" press asks storage to be tried again now.
          const r = await syncProjectSources(projectId, { storageRetry: options.storageRetry === true });
          setProjectError(prevError => {
            const prev = lastSkippedSignature.current[projectId] || { signature: '', message: '' };
            const { signature, message, show } = resolveSkippedToast(prev, r.skipped || [], prevError, tr);
            lastSkippedSignature.current[projectId] = { signature, message };
            return show === undefined || (show && skippedToastDismissed(projectId)) ? prevError : show;
          });
        }
      } catch (e) {
        // The settings did save; only the source sync after it failed (#942).
        setProjectError(projectSyncErrorText(e, tr));
        throw e;
      } finally {
        refreshProjects();
      }
    },
    [refreshProjects, tr],
  );

  // Rail edits are debounced per project so typing doesn't hammer projects.json.
  const handlePatchProject = useCallback(
    (projectId: string, patch: Partial<Project>) => {
      setProjects((prev) =>
        prev.map((p) => (p.id === projectId ? { ...p, ...patch, updatedAt: Date.now() } : p)),
      );
      queueProjectPatch(patchQueue, projectId, patch, 600, flushProjectPatch);
    },
    [patchQueue, flushProjectPatch],
  );

  const routes = useMemo(
    () => [
      ...projects.slice(0, 3).map((p) => ({ task: p.name, model: p.model || '(loaded model)' })),
      ...(diaryEnabled ? [{ task: 'Diary app', model: 'sidecar pipeline' }] : []),
    ],
    [diaryEnabled, projects],
  );

  return (
    <CoworkerConversation.Provider value={view.kind === 'chat' ? view.coworkerId ?? null : null}>
    <div className="app">
      <div className="regular-workspace" style={{display:'contents'}}>
      <Sidebar
        mode={appMode==='code'&&codeOffered?'code':'chat'}
        codePage={codePage}
        onCodePage={setCodePage}
        onEnterCode={() => setAppMode('code')}
        onEnterChat={() => setAppMode('chat')}
        onOpenProjectCode={(id) => { setSettingsOpen(false); setAppMode('chat'); setView({ kind: 'project', id, codeRequest: uid() }); }}
        onOpenPlugins={() => { setAppMode('chat'); setCustomiseTab('connectors'); setView({ kind: 'plugins' }); }}
        onOpenArchived={() => { setAppMode('chat'); setView({ kind: 'archived' }); }}
        onOpenCoworkers={coworkersAvailable ? () => { setAppMode('chat'); setView({ kind: 'coworkers' }); } : undefined}
        onOpenSpaces={spacesAvailable ? () => { setAppMode('chat'); setView({ kind: 'spaces' }); } : undefined}
        onOpenSpacePage={spacesAvailable ? (spaceId, pageId) => { setAppMode('chat'); setView({ kind: 'spaces', spaceId, pageId }); } : undefined}
        onPreview={(title) => setView({kind:'preview',title})}
        showPreviews={codeOffered}
        projects={projects}
        projectsLoaded={workspaceLoaded}
        projectsFailed={workspaceFailed}
        chats={allChats}
        organise={featureFlags.chatFraming === true}
        activeView={view.kind === 'chat' && view.coworkerId ? 'coworkers' : view.kind}
        activeProjectId={activeProject?.id ?? null}
        activeChatId={view.kind === 'chat' && !view.coworkerId ? view.chatId : null}
        onNewChat={startFreeChat}
        onNewProjectChat={startProjectChat}
        onOpenProjects={() => { setAppMode('chat'); setView({ kind: 'projects' }); }}
        onOpenProject={(id) => setView({ kind: 'project', id })}
        onOpenChat={(chatId, projectId) => setView({ kind: 'chat', chatId, projectId })}
        onDeleteChat={handleDeleteChat}
        onPatchChat={handlePatchChat}
        onMoveChat={moveChatTo}
        streamingChats={streamingChats}
        onPatchProject={handlePatchProject}
        onEditProject={setEditingProjectId}
        onDeleteProject={handleDeleteProject}
        // Diary is its own space: from Code it switches back to the chat shell and opens it (user review, 2026-09-19).
        onOpenDiary={() => { setAppMode('chat'); setView({ kind: 'diary' }); }}
        diaryEnabled={diaryEnabled}
        onOpenSettings={openSettings}
        health={health}
        theme={theme}
        onToggleTheme={() => setTheme((t) => (t === 'light' ? 'dark' : 'light'))}
      />

      <div className={`app-stack pane${settingsOpen ? ' has-settings' : ''}`}>
      <div className="app-main" ref={appMain}>
      {/* In flow at the top of the pane: it pushes the view down rather than covering its header. */}
      {featureFlags.codeHarness === true && <ActiveCodeTasks onOpenProject={(id) => { setSettingsOpen(false); setAppMode('chat'); setView({ kind: 'project', id, codeRequest: uid() }); }}/>}
      {appMode === 'code' && codeOffered && <Suspense fallback={<ViewLoading name="coding" active={!settingsOpen} />}><div className="code-mount" style={{display:codeShown?'contents':'none'}}><Coding.View page={codePage} onStartChat={startFreeChatWith} projects={projects} projectsLoaded={workspaceLoaded} onProjectsChanged={refreshProjects} onStartTask={startProjectTask}/><MountedSignal onMounted={() => setCodeShown(true)}/></div></Suspense>}
      <div className="chat-views" style={{display:appMode==='code'&&codeOffered?'none':'contents'}}>
      {view.kind === 'plugins' && <Suspense fallback={<ViewLoading name="customise" active={appMode === 'chat' && !settingsOpen} />}><Customise.View onStartChat={startFreeChatWith} projects={projects} onProjectsChanged={refreshProjects} initialTab={customiseTab} onTabChange={setCustomiseTab}/></Suspense>}
      {view.kind === 'spaces' && spacesAvailable === null && <ViewLoading name="spaces" active={appMode === 'chat' && !settingsOpen} />}
      {view.kind === 'spaces' && spacesAvailable === true && <Suspense fallback={<ViewLoading name="spaces" active={appMode === 'chat' && !settingsOpen} />}><Spaces.View spaceId={view.spaceId} pageId={view.pageId} onNavigate={(spaceId, pageId) => setView({ kind: 'spaces', spaceId, pageId })}/></Suspense>}
      {view.kind === 'coworkers' && coworkersAvailable === null && <ViewLoading name="coworkers" active={appMode === 'chat' && !settingsOpen} />}
      {view.kind === 'coworkers' && coworkersAvailable === true && <Suspense fallback={<ViewLoading name="coworkers" active={appMode === 'chat' && !settingsOpen} />}><Coworkers.View id={view.id} onNavigate={(id) => setView({ kind: 'coworkers', id })} onOpenConversation={openCoworkerConversation}/></Suspense>}
      {view.kind === 'archived' && <ArchivedChatsView onDelete={handleDeleteChat} onOpenData={() => openSettings('data')}/>}

      {view.kind === 'preview' && showPreviews && <FeaturePreview title={view.title}/> }
      {view.kind === 'models' && (
        <Suspense fallback={<ViewLoading name="Models" active={appMode === 'chat' && !settingsOpen} />}>
          <ModelManager.View key={view.model || 'list'} initialModel={view.model} onBack={() => openSettings('models')} models={models} modelsLoaded={modelsLoaded} routes={routes} projects={projects} modelsError={modelsError} />
        </Suspense>
      )}
      {view.kind === 'projects' && (
        <Suspense fallback={<ViewLoading name="projects" active={appMode === 'chat' && !settingsOpen} />}>
          <Projects.View onEdit={setEditingProjectId}
            onPatch={handlePatchProject}
            projects={projects}
            onOpenProject={(id) => setView({ kind: 'project', id })}
            onCreate={handleCreateProject}
            onDelete={handleDeleteProject}
            loaded={workspaceLoaded}
            failed={workspaceFailed}
            onRetry={() => { setWorkspaceFailed(false); void refreshProjects(); }}
          />
        </Suspense>
      )}

      {view.kind === 'project' && activeProject && (
        <ProjectView
          key={activeProject.id}
          modelLabel={modelChoiceLabel(activeProject, modelsLoaded && !modelsError ? chatGenerationModels(models) : null, autoRolesConfigured, defaultProviderId)}
          codeRequest={view.codeRequest}
          requestedTab={projectTab?.id === activeProject.id ? projectTab.tab : undefined}
          focusSource={sourceFocus?.id === activeProject.id ? sourceFocus : null}
          onTabChange={(tab, { replace }) => { if (replace) markReplace(); setProjectTab((prev) => (prev?.id === activeProject.id && prev.tab === tab ? prev : { id: activeProject.id, tab })); }}
          onOpenModels={() => setPopupOpen(true)}
          onEdit={() => setEditingProjectId(activeProject.id)}
          project={activeProject}
          streamingChats={streamingChats}
          onRefresh={refreshProjects}
          onNewChat={startProjectChat}
          onSendFirst={startProjectChatWith}
          onSave={saveProjectAndSync}
          onOpenChat={(_projectId, chatId) => setView({ kind: 'chat', chatId, projectId: _projectId })}
          onPatch={handlePatchProject}
          onDeleteChat={handleDeleteChat}
        />
      )}
      {projectMissing && (
        <main className="main">
          <EmptyState icon="folder" title={tr('nav.notFound.projectTitle')}
            action={<button className="btn btn-primary" onClick={() => setView({ kind: 'projects' })}>{tr('sidebar.projects')}</button>}>
            {tr('nav.notFound.projectBody')}
          </EmptyState>
        </main>
      )}

      {chatMissing && (
        <main className="main">
          <EmptyState icon="chat" title={tr('nav.notFound.chatTitle')}
            action={<button className="btn btn-primary" onClick={startFreeChat}>{tr('common.newChat')}</button>}>
            {tr('nav.notFound.chatBody')}
          </EmptyState>
        </main>
      )}
      {pageMissing && (
        <main className="main">
          <EmptyState icon="chat" title={tr('nav.notFound.pageTitle')}
            action={<button className="btn btn-primary" onClick={() => { setPageMissing(false); startFreeChat(); }}>{tr('common.newChat')}</button>}>
            {tr('nav.notFound.pageBody')}
          </EmptyState>
        </main>
      )}
      {view.kind === 'chat' && view.coworkerId && !chatMissing && !projectMissing && !pageMissing && <Suspense fallback={null}><CoworkerChatHeader.View id={view.coworkerId} onDeleted={() => setView({ kind: 'coworkers' })}/></Suspense>}
      {view.kind === 'chat' && !chatMissing && !projectMissing && !pageMissing && (
        <ChatView
          project={activeProject ?? null}
          onProjectChanged={refreshProjects}
          chatId={view.chatId}
          title={view.coworkerId ? tr('sidebar.coworkerConversation') : activeChatMeta?.title ?? (activeMode === 'cowork' ? tr('sidebar.newTask') : tr('common.newChat'))}
          projectName={activeProject?.name ?? null}
          modelLabel={modelChoiceLabel(activeProject, modelsLoaded && !modelsError ? chatGenerationModels(models) : null, autoRolesConfigured, defaultProviderId)}
          installedModels={modelsLoaded && !modelsError ? models : null}
          messages={messages}
          onEditMessage={editAndResend}
          streaming={view.kind === 'chat' ? !!streamingChats[view.chatId] : false}
          approvalElsewhere={approvalElsewhere?.chatId === view.chatId && !streamingChats[view.chatId]}
          restoredApprovals={approvalElsewhere?.chatId === view.chatId && !streamingChats[view.chatId] ? approvalElsewhere.cards : undefined}
          inferenceUp={health.inferenceUp}
          onSend={sendToCurrent}
          onChooseAnswer={chooseAnswer}
          onChooseVersion={chooseVersion}
          onOpenProjects={() => { setAppMode('chat'); setView({ kind: 'projects' }); }}
          mode={activeMode}
          isAdmin={isAdmin}
          adminKnown={profileKnown}
          onModeChange={changeMode}
          onRetry={retryLast}
          onRegenerate={regenerateLast}
          onStop={() => { if (view.kind === 'chat') { declineOnStop(messagesRef.current[view.chatId] ?? [], (id) => decideToolApproval(id, 'deny')); abortStream(view.chatId); } }}
          onBack={activeProject ? () => setView({ kind: 'project', id: activeProject.id }) : null}
          onOpenModels={() => setPopupOpen(true)}
          onOpenSettings={() => openSettings()}
          onEditProject={setEditingProjectId}
          onOpenSource={openProjectSource}
          recent={view.projectId ? undefined : recentChats(allChats).filter((c) => c.id !== view.chatId).slice(0, 5).map((c) => ({ id: c.id, title: c.title, projectId: c.projectId ?? null, projectName: c.projectId ? projects.find((p) => p.id === c.projectId)?.name ?? null : null, updatedAt: c.updatedAt }))}
          onOpenRecent={(chatId, projectId) => setView({ kind: 'chat', chatId, projectId })}
          sheetStatus={phoneSpace && showStats ? <StatsBar {...statsProps} variant="sheet" /> : null}
          linkTargets={featureFlags.chatFraming === true ? allChats : null}
          onLinkChat={(target) => linkChat(view.chatId, view.projectId ?? activeChatMeta?.projectId ?? null, target.id)}
          routingControls={featureFlags.routingModes === true && routingMode?.mode && activeChatMeta ? (
            <ForceLocalToggle forceLocal={activeChatMeta.forceLocal === true} allowCloud={activeChatMeta.allowCloud === true}
              onChange={(patch) => handlePatchChat(activeChatMeta.projectId ?? null, view.chatId, patch)} />
          ) : null}
          onRouteDecision={(messageId, pendingId, choice, remember) => answerRoute(view.chatId, messageId, pendingId, choice, remember)}
          headerLinks={featureFlags.chatFraming === true ? <ChatLinks chatId={view.chatId} chats={allChats} onOpenChat={(chatId, projectId) => setView({ kind: 'chat', chatId, projectId })} /> : null}
          frameRow={featureFlags.chatFraming === true && frameDrafts[view.chatId] ? (
            <FrameChips draft={frameDrafts[view.chatId]} projects={chatDestinations(projects).map((p) => ({ id: p.id, name: p.name }))}
              onAction={(action) => onFrameAction(view.chatId, action)}
              onAccept={(tagText) => { const d = frameDraftsRef.current[view.chatId]; if (d) void acceptFrame(view.chatId, d, tagText); }} />
          ) : null}
        />
      )}

      {/* #1635: the Diary is in the document only while it is on screen. Never opened: not mounted. Left:
          kept alive (draft, editor, in-flight save) but detached, not display:none behind the chat. */}
      {/* #2456: /diary for an account whose Diary is off is a message, not an empty panel (and a loading state until the profile says). */}
      {view.kind === 'diary' && !diaryCovered && !diaryEnabled && (profileKnown
        ? <Suspense fallback={<ViewLoading name="diary" active={!settingsOpen} />}>{profileFailed
          // The profile did not answer, so whether the Diary is on is unknown: not "off".
          ? <DiaryNotice.View kind="unreachable" onRetry={() => { fetchProfile().then((p) => { setDiaryEnabled(p.user.diaryEnabled); setIsAdmin(p.user.role === 'admin'); setProfileFailed(false); }).catch(() => undefined); }} />
          : <DiaryNotice.View kind="off" onSettings={() => openSettings('diary')} />}</Suspense>
        : <ViewLoading name="diary" active={!settingsOpen} />)}
      {diaryPlace !== 'absent' && <KeptOffDocument className="diary-mount" shown={diaryPlace === 'shown'}><Suspense fallback={<ViewLoading name="diary" active={diaryPlace === 'shown' && !settingsOpen} />}>
        <Diary.View inferenceUp={health.inferenceUp} active={diaryPlace === 'shown'} /></Suspense></KeptOffDocument>}

      {popupOpen && (
        <ModelPopup
          projects={projects}
          activeProject={activeProject}
          onClose={() => setPopupOpen(false)}
          onProjectsChanged={() => Promise.all([refreshProjects(), refreshModels()])}
          onOpenModelSettings={(model?: string) => { setPopupOpen(false); openModelManager(model); }}
        />
      )}
      </div>

      </div>
      {settingsOpen && (
        <Suspense fallback={<ViewLoading name="settings" active={true} settings />}>
        <Settings.View
          key={settingsKey}
          initialSection={settingsSection}
          opener={settingsOpenerRef}
          onSection={onSettingsSection}
          appearanceStatus={appearanceStatus} appearanceError={appearanceError} retryAppearance={retryAppearance}
          onClose={() => {
            // #304: land back where the user actually was, not on a Settings-launched detour
            // (Models & routing, Customise, Archived, Diary) — forgetting it now means a second
            // close never re-shows it, even if a detour's own "back" re-opened Settings.
            const { view: target, next } = resolveSettingsClose(navRef.current);
            navRef.current = next;
            setView(target);
            setSettingsOpen(false);
          }}
          onClosing={() => { if (view.kind !== 'preview' && view.kind !== 'spaces' && view.kind !== 'coworkers' && !(view.kind === 'chat' && view.coworkerId)) writeLastPlace({ user: accountId, view, settings: null }); }}
          onStartChat={startFreeChatWith}
          onOpenArchived={() => { pendingFromSettingsRef.current = 'data'; setSettingsOpen(false); setAppMode('chat'); setView({ kind: 'archived' }); }}
          onOpenDiary={diaryEnabled ? () => { pendingFromSettingsRef.current = 'diary'; setSettingsOpen(false); setAppMode('chat'); setView({ kind: 'diary' }); } : undefined}
          theme={theme}
          onTheme={setTheme}
          preference={preference}
          onPreference={setPreference}
          models={models}
          modelsLoaded={modelsLoaded}
          routes={routes}
          modelsError={modelsError}
          projects={projects}
          health={health}
          stats={stats}
          onOpenModels={() => { setSettingsOpen(false); setAppMode('chat'); setPopupOpen(true); }}
          onOpenModelManager={() => openModelManager()}
          diaryEnabled={diaryEnabled}
          onDiaryEnabledChange={(enabled) => {
            setDiaryEnabled(enabled);
          }}
        />
        </Suspense>
      )}
      {/* #365: chats only — it used to render on every view (Customise, Settings, Archived,
          Models & routing, Diary) and overlapped Diary's calendar header there. A blank chat
          shows no row of unavailable metrics; they return with the first reply (#239). */}
      {/* A live stream in this session wins; otherwise reply rehydrates from the chat's own last
          completed message so a reload or navigation does not fake an engine outage (#357). */}
      {showStats && <StatsBar {...statsProps} variant={phoneSpace ? 'announce' : 'default'} />}
      {view.kind === 'chat' && activeProject && appMode === 'chat' && (
        <Inspector
          project={activeProject ?? null}
          models={models}
          onConfigureModels={() => setPopupOpen(true)}
          onEditProject={setEditingProjectId}
          onOpenSource={openProjectSource}
          replyModel={replyTelemetryByChat[view.chatId]?.model}
        />
      )}
      </div>

      {editingProjectId && (() => {
        const p = projects.find((x) => x.id === editingProjectId);
        return p ? (
          <EditProjectModal
            project={p}
            models={models}
            onClose={() => setEditingProjectId(null)}
            // #1589: saving the project settings is the person's own action, so a changed folder list may try storage again now.
            onSave={(patch) => saveProjectAndSync(p.id, patch, { storageRetry: true })}
          />
        ) : null;
      })()}
      {projectError && !settingsOpen && (() => {
        const lines = projectError.split('\n').filter(Boolean);
        // #1858: a list of problems is one line with a count until the person opens it.
        const list = lines.length > 1;
        return (
          <div className={`save-error save-error-storage${list ? ' is-list' : ''}`} role="alert" data-collapsed={list && !skippedOpen ? 'true' : undefined}>
            {list ? (
              <>
                <span className="save-error-summary">{tr('storage.skippedSummary', { count: lines.length })}</span>
                <button type="button" className="save-error-link save-error-toggle" aria-expanded={skippedOpen} onClick={() => setSkippedOpen(open => !open)}>{skippedOpen ? tr('storage.skippedHide') : tr('storage.skippedShow')}</button>
                {skippedOpen && <ul className="save-error-list" tabIndex={0}>
                  {lines.map((line, i) => <li key={i}>{line}</li>)}
                </ul>}
              </>
            ) : (
              <span className="save-error-message" tabIndex={0}>{projectError}</span>
            )}
            {mentionsStorageLogin(projectError, tr) && (
              <button type="button" className="save-error-link" onClick={(e) => openSettings('diary', e.currentTarget)}>{tr('storage.openSettings')}</button>
            )}
            <button className="save-error-dismiss" onClick={() => {
              // #1858: a dismissed indexing-problems toast does not come back in this session.
              for (const [id, state] of Object.entries(lastSkippedSignature.current)) if (state.message && state.message === projectError) dismissSkippedToast(id);
              setSkippedOpen(false); setProjectError(null);
            }} aria-label={tr('common.dismiss')}><ShellIcon name="close" size={16}/></button>
          </div>
        );
      })()}

      </div>
      {shortcutsOpen && <ShortcutsDialog apple={appleKeys} onClose={() => setShortcutsOpen(false)} onOpenSettings={() => { setShortcutsOpen(false); openSettings('keyboard'); }} />}

    </div>
    </CoworkerConversation.Provider>
  );
}

/** Tells its parent, before paint, that the lazy view beside it has mounted. */
function MountedSignal({ onMounted }: { onMounted: () => void }): null {
  useLayoutEffect(() => { onMounted(); }, [onMounted]);
  return null;
}
