import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { isResident } from '../../model-residency';
import { ShellIcon } from '../ShellIcon';
import type { JSX, KeyboardEvent } from 'react';
import { nextTabIndex } from '../../tab-keys';
import type { InstalledModel, Project, RouteRule } from '../../types';
import { apiFetch, fetchProfile, fetchAutoRoles, setAutoRoles as putAutoRoles, fetchRoutingDefault, putRoutingDefault } from '../../api';
import { gib as formatGib } from './mm';
import { SegmentedControl } from '../SegmentedControl';
import { matchesModelUse, modelChoiceLabel } from '../../model-guidance';
import { isChatGenerationModel } from '../../model-kind';
import { ReasoningControl } from '../ReasoningControl';
import { SamplingPresetsControl } from '../SamplingPresetsControl';
import { BenchmarksTab, PromptsTab } from './BenchmarksTab';
import { ConfigureTab } from './ConfigureTab';
import { DownloadTab } from './DownloadTab';
import { HardwareTab } from './HardwareTab';
import { LibraryTab } from './LibraryTab';
import { ServiceAssignments } from './ServiceAssignments';
import { GuidedOptimize } from './GuidedOptimize';
import { OverviewTab } from './OverviewTab';
import { notifyModelsChanged, useModelsChanged } from '../../models-changed';
import { useDefaultProviderId } from '../../use-default-provider-id';
import { routingViewState } from '../../routing-view-state';
import { RoutingModeSection } from './RoutingModeSection';
import { roleSummary } from '../../routing-copy';
import { useT } from '../../i18n';
import { sectionFromLocation, takePendingModelsSection } from '../../models-open';
import { useFeatureFlags } from '../features/useFeatureFlags';
import { ChatGptConnect } from '../ChatGptConnect';
import type { MessageKey } from '../../i18n';
export type { RoutingViewState } from '../../routing-view-state';

export type ModelSort = 'name' | 'size' | 'modified';
export type ModelFilter = 'all' | 'loaded' | 'vision' | 'unconfigured';
import { LEGACY_TABS, MODEL_SECTIONS, allowedSection, savedSection, visibleSections } from './sections';
import type { LegacyTab, Panel, Tab } from './sections';
export type { Tab } from './sections';
const LIST_KEY = 'noevia-models-list';

const SORTS: [ModelSort, MessageKey][] = [['name', 'mm.sort.name'], ['size', 'mm.sort.size'], ['modified', 'mm.sort.modified']];
const FILTERS: [ModelFilter, MessageKey][] = [['all', 'mm.filter.all'], ['loaded', 'mm.filter.loaded'], ['vision', 'mm.filter.vision'], ['unconfigured', 'mm.filter.unconfigured']];
const HF_SORTS: [string, MessageKey][] = [['fit', 'mm.hfSort.fit'], ['trendingScore', 'mm.hfSort.trending'], ['downloads', 'mm.hfSort.downloads'], ['likes', 'mm.hfSort.likes'], ['lastModified', 'mm.sort.modified']];
type RouteRole = 'fast' | 'smart' | 'vision' | 'code' | 'creative';
// Auto's role names and explanation for the Routing panel (routing-copy.ts has the summary).
const ROUTE_ROLE: Record<RouteRole, MessageKey> = { fast: 'mm.route.role.fast', smart: 'mm.route.role.smart', vision: 'mm.route.role.vision', code: 'mm.route.role.code', creative: 'mm.route.role.creative' };
const AUTO_EXPLAINED: MessageKey[] = ['mm.route.explain1', 'mm.route.explain2', 'mm.route.explain3', 'mm.route.explain4', 'mm.route.explain5'];

/** A panel that opens on demand and mounts its content only while open, so a closed benchmark or
 *  hardware panel costs no requests. */
function Fold({ id, title, note, open, onToggle, children }: { id: Panel; title: string; note?: string; open: boolean; onToggle: (id: Panel, open: boolean) => void; children: () => JSX.Element }): JSX.Element {
  return <details className="mm-panel mm-fold" data-panel={id} open={open} onToggle={(e) => { const now = (e.currentTarget as HTMLDetailsElement).open; if (now !== open) onToggle(id, now); }}>
    <summary>{title}{note ? <small>{note}</small> : null}</summary>
    {open && <div className="mm-fold-body">{children()}</div>}
  </details>;
}

// Settings → Models & routing. One model's page (detail view) or one of four sections.
export function ModelsSettings({ models, modelsLoaded, routes, projects, modelsError, initialModel = '' }: { models: InstalledModel[]; modelsLoaded: boolean; routes: RouteRule[]; projects: Project[]; modelsError: string | null; initialModel?: string }): JSX.Element {
  // #1013: the section comes from the address (/models?section=routing) or from whoever opened the
  // page (the event detail); a bare /models is Models. Old tab ids still land on their new home.
  const initial = savedSection(takePendingModelsSection() ?? sectionFromLocation());
  const [tab, setTab] = useState<Tab>(initial.tab);
  const [list, setList] = useState<'installed' | 'discover'>(() => {
    if (initial.list) return initial.list;
    try { return sessionStorage.getItem(LIST_KEY) === 'discover' ? 'discover' : 'installed'; } catch { return 'installed'; }
  });
  const [panels, setPanels] = useState<Set<Panel>>(() => new Set<Panel>(['status', 'budget', ...(initial.panel ? [initial.panel] : [])]));
  const [open, setOpen] = useState<string>(initialModel);
  // #1025: Auto-tune and apply is one entry, the open panel in the settings editor below.
  const [query, setQuery] = useState('');
  const [sort, setSort] = useState<ModelSort>('name');
  const [filter, setFilter] = useState<ModelFilter>('all');
  const [hfSort, setHfSort] = useState('fit');
  const [providersRev, setProvidersRev] = useState(0);
  const chatgptOn = useFeatureFlags().chatgptOAuth === true;
  const t = useT();
  // #2937: Performance is an administrators' section (the server refuses its reads to a member); a
  // member's address or link to it opens Models. Routing is the member's own workspace routing.
  const [admin, setAdmin] = useState<boolean | null>(null);
  useEffect(() => { let live = true; fetchProfile().then((p) => { if (live) setAdmin(p.user.role === 'admin'); }, () => { if (live) setAdmin(false); }); return () => { live = false; }; }, []);
  const shown = allowedSection(tab, admin);
  useEffect(() => { if (shown !== null && shown !== tab) setTab(shown); }, [shown, tab]);
  const TABS = visibleSections(admin === true);

  // #1024: a section the person picked is a history entry (Back returns to the previous section);
  // the first address normalisation and a section named by an event replace the current entry.
  const pushNext = useRef(false);
  const go = (next: Tab, panel?: Panel, push = false) => {
    if (push && next !== tab) pushNext.current = true;
    setTab(next); setOpen('');
    if (panel) setPanels((p) => new Set(p).add(panel));
  };
  // Keep the address in step with the section, so a reload or a shared link opens the same one.
  // Deferred a task: App writes /models into history in the same commit, and this must replace
  // that entry rather than the page the person came from.
  useEffect(() => {
    if (open) return;
    const id = window.setTimeout(() => {
      if (!/^\/models\/?$/.test(window.location.pathname)) return;
      const want = tab === 'models' ? '' : `?section=${tab}`;
      if (window.location.search !== want) {
        const push = pushNext.current;
        if (push) window.history.pushState(window.history.state, '', `/models${want}`);
        else window.history.replaceState(window.history.state, '', `/models${want}`);
      }
      pushNext.current = false;
    }, 0);
    return () => window.clearTimeout(id);
  }, [tab, open]);
  // Opened again while already mounted (AI providers' "Open Models & routing"), or Back/Forward
  // between section addresses.
  useEffect(() => {
    const onOpen = (e: Event) => { const s = (e as CustomEvent<{ section?: string }>).detail?.section; if (s) { takePendingModelsSection(); const to = savedSection(s); if (to.list) setList(to.list); go(to.tab, to.panel); } };
    const onPop = () => { if (/^\/models\/?$/.test(window.location.pathname)) { const to = savedSection(sectionFromLocation()); setTab(to.tab); } };
    window.addEventListener('noevia:open-model-settings', onOpen);
    window.addEventListener('popstate', onPop);
    return () => { window.removeEventListener('noevia:open-model-settings', onOpen); window.removeEventListener('popstate', onPop); };
  }, []);
  // #2460: ArrowLeft/ArrowRight (wrapping) and Home/End move focus and selection; only the selected tab is in the Tab order.
  const tabRow = useRef<HTMLDivElement>(null);
  const onTabKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const to = nextTabIndex(e.key, TABS.findIndex(([id]) => id === tab), TABS.length);
    if (to === null) return;
    e.preventDefault();
    go(TABS[to][0], undefined, true);
    tabRow.current?.querySelector<HTMLElement>(`[data-section="${TABS[to][0]}"]`)?.focus();
  };
  // #2459: a strip that still overflows (a long translation) scrolls sideways; an edge fade on the clipped side is the cue,
  // and the selected tab is scrolled into view.
  const markTabOverflow = () => {
    const row = tabRow.current;
    if (!row) return;
    row.dataset.fadeStart = String(row.scrollLeft > 1);
    row.dataset.fadeEnd = String(row.scrollLeft + row.clientWidth < row.scrollWidth - 1);
  };
  useLayoutEffect(() => {
    const row = tabRow.current;
    if (!row || open) return;
    const selected = row.querySelector<HTMLElement>('[aria-selected="true"]');
    if (selected && row.scrollWidth > row.clientWidth) {
      const left = selected.offsetLeft - row.offsetLeft, right = left + selected.offsetWidth;
      if (left < row.scrollLeft) row.scrollLeft = left - 32; else if (right > row.scrollLeft + row.clientWidth) row.scrollLeft = right - row.clientWidth + 32;
    }
    markTabOverflow();
    const watch = new ResizeObserver(markTabOverflow);
    watch.observe(row);
    return () => watch.disconnect();
  }, [tab, open]);
  /** Old tab ids (the guided panel and the overview still name them) land on their new home. */
  const goLegacy = (old: LegacyTab) => { const to = LEGACY_TABS[old]; if (to.list) chooseList(to.list); go(to.tab, to.panel, true); };
  const chooseList = (next: 'installed' | 'discover') => { setList(next); setQuery(''); try { sessionStorage.setItem(LIST_KEY, next); } catch { /* optional */ } };
  const togglePanel = (id: Panel, isOpen: boolean) => setPanels((p) => { const n = new Set(p); if (isOpen) n.add(id); else n.delete(id); return n; });
  const changed = () => notifyModelsChanged();
  const openModel = (name: string) => { setOpen(name); setTab('models'); };

  if (open) return <div className="mm-root">
    <div className="mm-detail-head">
      <button className="modal-btn secondary" onClick={() => setOpen('')}><ShellIcon name="left" size={16}/>{t('mm.allModels')}</button>
      <h1>{open}</h1>
    </div>
    <GuidedOptimize model={open} installed={models.find((m) => m.name === open)} onOpenTab={goLegacy} />
    <ConfigureTab initial={open} onSaved={changed} onSelect={setOpen} />
  </div>;

  return <div className="mm-root">
    <div className="settings-title"><h1>{t('mm.title')}</h1><p>{t('mm.lede')}</p></div>

    {/* One toolbar: the section, and on Models which list, a search and that list's filters. */}
    <nav className="mm-tabs mm-toolbar-one" aria-label={t('mm.navLabel')}>
      <div className="mm-tabs-row" role="tablist" ref={tabRow} onScroll={markTabOverflow} onKeyDown={onTabKey}>
        {TABS.map(([id, label]) =>
          <button key={id} role="tab" data-section={id} aria-selected={tab === id} tabIndex={tab === id ? 0 : -1} className={tab === id ? 'is-active' : ''} onClick={() => go(id, undefined, true)}>{t(label)}</button>)}
      </div>
      {tab === 'models' && <div className="mm-search mm-search-inline">
        <ShellIcon name="search" size={16} tone="decorative"/>
        <input aria-label={t('mm.search')} placeholder={list === 'installed' ? t('mm.searchYours') : t('mm.searchHf')}
          value={query} onChange={(e) => setQuery(e.target.value)} />
      </div>}
      {tab === 'models' && list === 'discover' ? <div className="mm-tabs-controls">
        <label className="mm-select"><span className="sr-only">{t('mm.hfSortLabel')}</span>
          <select value={hfSort} onChange={(e) => setHfSort(e.target.value)}>
            {HF_SORTS.map(([id, label]) => <option key={id} value={id}>{t('mm.sortOption', { label: t(label) })}</option>)}
          </select></label>
      </div> : tab === 'models' ? <div className="mm-tabs-controls">
        <label className="mm-select"><span className="sr-only">{t('mm.filterLabel')}</span>
          <select value={filter} onChange={(e) => setFilter(e.target.value as ModelFilter)}>
            {FILTERS.map(([id, label]) => <option key={id} value={id}>{t(label)}</option>)}
          </select></label>
        <label className="mm-select"><span className="sr-only">{t('mm.sortLabel')}</span>
          <select value={sort} onChange={(e) => setSort(e.target.value as ModelSort)}>
            {SORTS.map(([id, label]) => <option key={id} value={id}>{t('mm.sortOption', { label: t(label) })}</option>)}
          </select></label>
      </div> : null}
    </nav>

    <div role="tabpanel" className="mm-section-panels" aria-label={t(MODEL_SECTIONS.find(([id]) => id === tab)?.[1] ?? 'mm.section.models')}>
      {tab === 'models' && <>
        {/* #1662: what each service uses comes first; the model library follows. */}
        <ServiceAssignments models={models} />
        <SegmentedControl label={t('mm.models.which')} value={list} options={[['installed', t('mm.models.installed')], ['discover', t('mm.models.discover')]]} onChange={chooseList} />
        {list === 'installed'
          ? <LibraryTab query={query} sort={sort} filter={filter} onConfigure={openModel} onChanged={changed} />
          : <DownloadTab query={query} sort={hfSort} onDownloaded={changed} onSetUp={openModel} />}
      </>}
      {tab === 'routing' && <>
        {chatgptOn && <section className="mm-panel" data-testid="models-chatgpt"><ChatGptConnect onChanged={() => setProvidersRev((n) => n + 1)} /></section>}
        <RoutingSection models={models} modelsError={modelsError} providersRev={providersRev} />
      </>}
      {shown === 'performance' && <>
        <p className="mm-note">{t('mm.section.performanceNote')}</p>
        <Fold id="status" title={t('mm.tab.overview')} open={panels.has('status')} onToggle={togglePanel}>{() => <OverviewTab models={models} modelsLoaded={modelsLoaded} modelsError={modelsError} onOpen={openModel} onTab={goLegacy} />}</Fold>
        <InferenceBudgetSection />
        <IdleUnloadSection />
        <Fold id="benchmarks" title={t('mm.tab.benchmarks')} note={t('mm.benchmarksNote')} open={panels.has('benchmarks')} onToggle={togglePanel}>{() => <BenchmarksTab />}</Fold>
        <Fold id="hardware" title={t('mm.tab.hardware')} note={t('mm.hardwareNote')} open={panels.has('hardware')} onToggle={togglePanel}>{() => <HardwareTab />}</Fold>
      </>}
      {tab === 'advanced' && <>
        <p className="mm-note">{t('mm.section.advancedNote')}</p>
        {/* Issue #194: task-aware sampling presets. */}
        <section className="mm-panel">
          <div className="mm-panel-head"><h3>{t('mm.sampling.title')}</h3></div>
          <SamplingPresetsControl />
        </section>
        <Fold id="prompts" title={t('mm.promptLibrary')} note={t('mm.promptLibraryNote')} open={panels.has('prompts')} onToggle={togglePanel}>{() => <PromptsTab />}</Fold>
        <Fold id="projects" title={t.plural('mm.projects.title', projects.length)} open={panels.has('projects')} onToggle={togglePanel}>{() => <ProjectRoutingSection models={models} routes={routes} projects={projects} modelsError={modelsError} />}</Fold>
      </>}
    </div>
  </div>;
}

// What Auto actually routes to. This used to be edited in the chat box, where
// it competed with switching model — the one action people take mid-chat.
function RoutingSection({ models, modelsError, providersRev = 0 }: { models: InstalledModel[]; modelsError: string | null; providersRev?: number }): JSX.Element {
  const [info, setInfo] = useState<Awaited<ReturnType<typeof fetchAutoRoles>> | null>(null);
  const [pending, setPending] = useState<{ fast?: string; smart?: string; vision?: string; code?: string; creative?: string }>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  // #2948: why Save routing did not save (a role left on "pick a model", or the server's refusal), said beside the
  // button. Kept apart from `error`, the load failure, which replaces the whole form.
  const [saveError, setSaveError] = useState('');
  const [saved, setSaved] = useState('');
  const t = useT();

  // A deleted model can drop out of a role (or fall back to another one) on the server without
  // this tab remounting — refetch whenever the shared model list changes, same as a save here
  // already does for ModelsSummary.tsx. `live` guards both this and the mount effect below
  // against setting state after the tab (or the whole page) has unmounted — a models-changed
  // event can easily fire while the fetch it triggered is still in flight.
  const liveRef = useRef(true);
  useEffect(() => { liveRef.current = true; return () => { liveRef.current = false; }; }, []);
  const loadRoles = useCallback(() => {
    fetchAutoRoles().then((v) => { if (liveRef.current) setInfo(v); }).catch(() => { if (liveRef.current) setError(t('mm.route.loadError')); });
  }, [t]);
  useEffect(() => { let live = true; fetchAutoRoles().then((v) => { if (live) setInfo(v); }).catch(() => { if (live) setError(t('mm.route.loadError')); }); return () => { live = false; }; }, []);
  useModelsChanged(loadRoles);

  // Fast/Smart/Code route chat-generation prompts — an embedding, reranking or routing model
  // (Laya) there fails every request through it, matching the server-side guard on save
  // (chat-model-kind.cjs's nonChatAliases, PUT /api/auto-roles, #343/#409).
  const chatModels = models.filter((m) => !m.missingFile && isChatGenerationModel(m.name, m.labels));
  // #442: Vision used matchesModelUse(labels, 'all'), which only excludes embedding/reranking
  // labels and has no concept of a system/routing model — Laya (labels: []) passed straight
  // through. The 'vision' label itself is reliable, not a guess: it comes from the model's own
  // GGUF architecture metadata (server/llamacpp-manager.cjs's nativeLabels(), which reads
  // model.architecture.input_modalities from the native router regardless of load state — see
  // "native loaded and cold capability labels" in llamacpp-manager.test.cjs) rather than a
  // name/size heuristic, so requiring it — on top of the same isChatGenerationModel filter as
  // the other roles — both excludes Laya and narrows to models the server actually reported as
  // able to read images.
  const visionModels = chatModels.filter((m) => matchesModelUse(m.labels, 'vision'));
  const valueFor = (role: RouteRole) => pending[role] ?? info?.roles?.[role] ?? '';

  const save = async () => {
    const fast = valueFor('fast').trim(), smart = valueFor('smart').trim(), vision = valueFor('vision').trim(), code = valueFor('code').trim(), creative = valueFor('creative').trim();
    setSaved('');
    if (!fast || !smart) { setSaveError(t('mm.route.needBoth')); return; }
    setBusy(true); setSaveError('');
    try {
      await putAutoRoles({ fast, smart, vision, code, creative });
      setPending({}); setInfo({ configured: true, roles: { fast, smart, ...(vision ? { vision } : {}), ...(code ? { code } : {}), ...(creative ? { creative } : {}) } });
      setSaved(t('mm.route.saved'));
      // The Settings summary card (ModelsSummary.tsx) fetched Auto's roles once on mount and
      // cached them; without this it keeps showing the pre-save state until the page remounts.
      notifyModelsChanged();
    } catch (e) { setSaveError(e instanceof Error ? e.message : t('mm.saveError')); }
    finally { setBusy(false); }
  };

  const view = routingViewState(info, error);

  return <><DefaultModeSection />
  <RoutingModeSection providersRev={providersRev} />
  <section className="mm-panel">
    <div className="mm-panel-head"><h3>{t('mm.tab.routing')}</h3></div>
    <p className="mm-note">{t('mm.route.intro')}</p>
    {modelsError && <p role="alert" className="modal-err">{modelsError}</p>}
    {view === 'loading' && <p className="mm-note" role="status">{t('mm.loading')}</p>}
    {view === 'error' && <p role="alert" className="modal-err">{error}</p>}
    {view === 'unconfigured' && <p className="mm-note">{t('mm.route.unconfigured')}</p>}
    {!!info?.missing?.length && <p className="mm-note warn" role="alert">{t(info.missing.length === 1 ? 'mm.route.missingOne' : 'mm.route.missingSeveral', { models: info.missing.map((m) => `${t(ROUTE_ROLE[m.role])} (${m.model})`).join(', ') })}</p>}
    {view !== 'loading' && view !== 'error' && <>
    <div className="mm-form route-roles">
      {(['fast', 'smart', 'vision', 'code', 'creative'] as const).map((role) => { const roleModels = role === 'vision' ? visionModels : chatModels;
        const saved = info?.roles?.[role];
        // A saved role can name a model that either (a) no longer exists, or (b) — #442 follow-up
        // — is still installed but no longer fits this role's filter: Vision was narrowed to
        // chat + vision-labelled models, so a role saved before that change (or naming Laya, or a
        // chat model with no vision label) has no matching <option> here even though the model is
        // real. Without this fallback the controlled <select> silently falls back to "— none —"
        // while valueFor(role) still sends the stale name on Save, which the server's #442 guard
        // then 400s with no visible explanation. Keep it selectable either way, but say which case
        // it is: "not installed" (gone) vs "not suitable for this role" (installed, wrong kind).
        const savedUnavailable = !!saved && !roleModels.some((m) => m.name === saved);
        const savedInstalled = savedUnavailable && models.some((m) => m.name === saved);
        return <label key={role}>
        {t(ROUTE_ROLE[role])}
        <select value={valueFor(role)} disabled={busy} aria-invalid={!!saveError && (role === 'fast' || role === 'smart') && !valueFor(role).trim() ? true : undefined}
          onChange={(e) => { setSaveError(''); setPending((prev) => ({ ...prev, [role]: e.target.value })); }}>
          <option value="">{role === 'vision' || role === 'code' || role === 'creative' ? t('mm.route.none') : t('mm.route.pick')}</option>
          {roleModels.map((m) => <option key={m.name} value={m.name}>{isResident(m) ? t('mm.route.loadedOption', { model: m.name }) : m.name}</option>)}
          {savedUnavailable && <option value={saved}>{t(savedInstalled ? 'mm.route.unsuitableOption' : 'mm.route.notInstalledOption', { model: saved ?? '' })}</option>}
        </select>
        {role === 'creative' && <p className="mm-note" data-testid="routing-creative-note">{t('mm.assign.creativeNote')}</p>}
        {savedInstalled && <p className="mm-note warn" role="alert">{t('mm.route.unsuitableWarning', { model: saved ?? '' })}</p>}
      </label>; })}
    </div>
    <div className="mm-actions">
      <button className="modal-btn primary" disabled={busy} onClick={() => void save()}>{busy ? t('mm.saving') : t('mm.route.save')}</button>
      {saved && <span role="status" className="mm-note">{saved}</span>}
      {saveError && <span role="alert" className="modal-err" data-testid="routing-save-error">{saveError}</span>}
    </div>
    </>}

    <details className="mm-disclosure">
      <summary>{t('mm.route.howAuto')}</summary>
      <ol className="mm-hints">{AUTO_EXPLAINED.map((line) => <li key={line}>{t(line)}</li>)}</ol>
    </details>
  </section>

  {/* Thinking is a separate setting that happens to live beside routing: its own panel, so the
      routing form is one thing to read (user review, 2026-09-20). */}
  <section className="mm-panel">
    <div className="mm-panel-head"><h3>{t('composer.thinking.label')}</h3></div>
    <ReasoningControl global />
  </section>
</>;
}

// The mode a new project starts in. Switching existing projects is a separate, explicit button:
// changing the default alone never rewrites a project someone set by hand.
function DefaultModeSection(): JSX.Element {
  const [mode, setMode] = useState<'auto' | 'manual' | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState('');
  const [error, setError] = useState('');
  const t = useT();
  useEffect(() => { let live = true; fetchRoutingDefault().then((v) => { if (live) setMode(v.routing); }).catch(() => { if (live) setError(t('mm.defaultMode.loadError')); }); return () => { live = false; }; }, []);
  const save = async (next: 'auto' | 'manual', applyToExisting: boolean) => {
    setBusy(true); setError(''); setStatus('');
    try {
      const r = await putRoutingDefault(next, applyToExisting);
      setMode(r.routing);
      const modeName = next === 'auto' ? t('mm.mode.auto') : t('mm.mode.manual');
      setStatus(applyToExisting ? (r.updated ? t.plural('mm.defaultMode.switched', r.updated, { mode: modeName }) : t('mm.defaultMode.already')) : t('mm.defaultMode.saved'));
    } catch (e) { setError(e instanceof Error ? e.message : t('mm.saveError')); }
    finally { setBusy(false); }
  };
  return <section className="mm-panel">
    <div className="mm-panel-head"><h3>{t('mm.defaultMode.title')}</h3></div>
    <p className="mm-note">{t('mm.defaultMode.intro')}</p>
    {mode && <SegmentedControl label={t('mm.defaultMode.title')} value={mode} options={[['auto', t('mm.mode.auto')], ['manual', t('mm.mode.manual')]]} onChange={(next) => { if (!busy) void save(next, false); }} />}
    <div className="mm-actions">
      <button className="modal-btn secondary" disabled={busy || !mode} onClick={() => mode && void save(mode, true)}>{busy ? t('mm.saving') : t('mm.defaultMode.switch', { mode: mode === 'manual' ? t('mm.mode.manual') : t('mm.mode.auto') })}</button>
      {status && <span role="status" className="mm-note">{status}</span>}
      {error && <span role="alert" className="modal-err">{error}</span>}
    </div>
  </section>;
}

// Which model each project ends up using. Read-only here on purpose: a project's model is
// changed from the project itself. Its own tab since 2026-09-21 — it is a list about projects,
// not a setting about routing.
function ProjectRoutingSection({ models, routes, projects, modelsError }: {
  models: InstalledModel[]; routes: RouteRule[]; projects: Project[]; modelsError: string | null;
}): JSX.Element {
  const [info, setInfo] = useState<Awaited<ReturnType<typeof fetchAutoRoles>> | null>(null);
  const t = useT();
  const defaultProviderId = useDefaultProviderId();
  useEffect(() => { let live = true; fetchAutoRoles().then((v) => { if (live) setInfo(v); }).catch(() => undefined); return () => { live = false; }; }, []);
  const loaded = models.filter(isResident).map((m) => m.name);
  return <section className="mm-panel">
    <div className="mm-panel-head"><h3>{t.plural('mm.projects.title', projects.length)}</h3></div>
    {projects.length ? <div className="mm-table-wrap">
      <table className="mm-table route-projects">
      <thead><tr><th scope="col">{t('mm.projects.project')}</th><th scope="col">{t('mm.projects.picks')}</th><th scope="col">{t('mm.projects.model')}</th></tr></thead>
      <tbody>{projects.map((p) => <tr key={p.id}>
        <td data-label={t('mm.projects.project')}>{p.name}</td>
        <td data-label={t('mm.projects.picks')}>{p.routing === 'auto' ? t('mm.mode.auto') : t('mm.mode.manual')}</td>
        <td data-label={t('mm.projects.model')}>{p.routing === 'auto' ? (info?.configured ? roleSummary(info.roles, t) : t('mm.projects.autoUnconfigured')) : modelChoiceLabel(p, modelsError ? null : models, true, defaultProviderId)}</td>
      </tr>)}</tbody>
      </table>
    </div> : <p className="mm-note">{t('mm.projects.none')}</p>}
    {routes.some((r) => r.task === 'Diary app') && <p className="mm-note">{t('mm.projects.diary')}</p>}
    <p className="route-note">{t('mm.projects.change')} {loaded.length ? t('mm.projects.loadedNow', { models: loaded.join(', ') }) : t('mm.projects.noneLoaded')}</p>
  </section>;
}

// noevia#1863: how long an idle chat model stays loaded before the engine frees it. The model
// manager keeps the value (the deployment's CHAT_MODEL_IDLE_UNLOAD_SECONDS seeds it). The engine
// reads it only on a settings reload, which waits while any model runs (asleep ones too), so the
// server says whether the saved value is live (`applied`); until it is, "Apply now" is offered,
// also after the page is reloaded.
type IdleUnloadInfo = { seconds: number; source: 'setting' | 'env' | 'default'; fallbackSeconds: number | null; fallbackSource: 'env' | 'default' | null;
  defaultSeconds: number; minSeconds: number; maxSeconds: number; applied?: boolean };
type IdleApply = { state: 'applied' | 'pending' | 'failed'; loaded?: string[] };
const IDLE_CHOICES = [300, 600, 900, 1800, 3600, 7200, 14400, 28800, 43200, 86400, 0];
export function IdleUnloadSection(): JSX.Element | null {
  const t = useT();
  const [info, setInfo] = useState<IdleUnloadInfo | null>(null);
  const [draft, setDraft] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [hidden, setHidden] = useState(false);
  // #1976: a value saved in this session that the router has not picked up yet.
  const [savedHere, setSavedHere] = useState(false);
  const liveRef = useRef(true);
  useEffect(() => { liveRef.current = true; return () => { liveRef.current = false; }; }, []);
  const load = useCallback(() => {
    apiFetch('/api/models/idle-unload').then(async (r) => {
      if (!liveRef.current) return;
      // No model manager, an older one (404) or not an administrator (403): nothing to show.
      if (r.status === 404 || r.status === 403) { setHidden(true); return; }
      if (!r.ok) { setError(t('mm.idle.loadError')); return; }
      const v = await r.json() as IdleUnloadInfo;
      // #2267: as in the budget section; the 'saved but not applied' error set just before this load stays.
      if (liveRef.current) { setInfo(v); setDraft(v.seconds); setError((e) => (e === t('mm.idle.loadError') ? '' : e)); }
    }).catch(() => { if (liveRef.current) setError(t('mm.idle.loadError')); });
  }, [t]);
  useEffect(() => { load(); }, [load]);
  if (hidden) return null;
  const label = (seconds: number) => seconds === 0 ? t('mm.idle.never')
    : seconds % 3600 === 0 ? t.plural('mm.idle.hours', seconds / 3600)
    : t.plural('mm.idle.minutes', Math.round(seconds / 60));
  const choices = info && !IDLE_CHOICES.includes(info.seconds) ? [...IDLE_CHOICES.slice(0, -1), info.seconds].sort((a, b) => a - b).concat(0) : IDLE_CHOICES;
  const send = async (seconds: number | null) => {
    setBusy(true); setError(''); setStatus('');
    try {
      const r = await apiFetch('/api/models/idle-unload', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ seconds }) });
      const body = await r.json().catch(() => ({})) as Partial<IdleUnloadInfo> & { apply?: IdleApply; errorId?: string };
      if (!liveRef.current) return;
      if (!r.ok) { setError(body.errorId === 'idleUnloadInvalid' ? t('mm.idle.invalid') : body.errorId === 'idleUnloadBusy' ? t('mm.idle.busy') : t('mm.saveError')); return; }
      if (body.apply?.state === 'failed') setError(t('mm.idle.savedFailed'));
      // Not live yet: the persistent pending line below says so (from the server, after load()).
      else if (body.applied) setStatus(t('mm.idle.savedApplied'));
      setSavedHere(seconds !== null);
      load();
    } catch { if (liveRef.current) setError(t('mm.saveError')); }
    finally { if (liveRef.current) setBusy(false); }
  };
  // The same unload-and-reload as other preset changes (POST /api/models/presets/reload).
  const applyNow = async () => {
    setBusy(true); setError(''); setStatus('');
    try {
      const r = await apiFetch('/api/models/presets/reload', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ unload: true }) });
      if (!liveRef.current) return;
      if (r.ok) { setStatus(t('mm.idle.appliedNow')); setSavedHere(false); notifyModelsChanged(); load(); }
      else setError(t('mm.idle.applyFailed'));
    } catch { if (liveRef.current) setError(t('mm.idle.applyFailed')); }
    finally { if (liveRef.current) setBusy(false); }
  };
  // #1976: "Saved — applies after the next reload" only for a value that was saved: the server's own saved
  // setting, or one saved in this session. A default the router merely does not show is not a pending save.
  const pending = !!info && info.applied === false && draft === info.seconds && (info.source === 'setting' || savedHere);
  const source = !info ? '' : info.source === 'setting'
    ? t('mm.idle.sourceSetting', { time: label(info.fallbackSeconds ?? info.defaultSeconds) })
    : info.source === 'env' ? t('mm.idle.sourceEnv') : t('mm.idle.sourceDefault');
  return <section className="mm-panel" aria-labelledby="mm-idle-title" data-testid="models-idle-unload">
    <div className="mm-panel-head"><h3 id="mm-idle-title">{t('mm.idle.title')}</h3></div>
    <p className="mm-note">{t('mm.idle.intro')}</p>
    {!info && !error && <p className="mm-note" role="status">{t('mm.loading')}</p>}
    {info && draft !== null && <>
      <div className="mm-form">
        <label>{t('mm.idle.label')}
          <select value={String(draft)} disabled={busy} onChange={(e) => { setDraft(Number(e.target.value)); setStatus(''); }}>
            {choices.map((s) => <option key={s} value={String(s)}>{label(s)}{s === info.defaultSeconds ? ` (${t('mm.idle.default')})` : ''}</option>)}
          </select>
        </label>
        <p className="mm-note">{source}</p>
        {draft === 0 && <p className="mm-note warn" role="note">{t('mm.idle.neverWarn')}</p>}
        {pending && <p className="mm-note warn" data-testid="idle-pending">{t('mm.idle.pending')} {t('mm.idle.applyNote')}</p>}
      </div>
      <div className="mm-actions">
        <button className="modal-btn primary" disabled={busy || draft === info.seconds} onClick={() => void send(draft)}>{busy ? t('mm.saving') : t('mm.idle.save')}</button>
        {info.source === 'setting' && <button className="modal-btn" disabled={busy} onClick={() => void send(null)}>{t('mm.idle.reset')}</button>}
        {pending && <button className="modal-btn" disabled={busy} onClick={() => void applyNow()}>{t('mm.idle.applyNow')}</button>}
        {status && <span role="status" className="mm-note">{status}</span>}
      </div>
    </>}
    {error && <p role="alert" className="modal-err">{error}</p>}
  </section>;
}

// #697: the inference memory budget. The engine holds one model at a time, and a model loads only
// when its estimate fits this budget; each model's estimate is listed against it. Administrators
// change the figure here (the deployment's INFERENCE_MEMORY_BUDGET_GIB is only its first value).
type BudgetEstimate = { totalGib: number | null; cacheRamUnbounded?: boolean };
type BudgetInfo = { budgetGib: number; source: 'admin' | 'deployment'; defaultGib: number; minGib: number; maxGib: number; limited?: boolean;
  models: { model: string; loaded: boolean; sleeping?: boolean; system: boolean; labels: string[]; estimate: BudgetEstimate | null; fits: boolean | null }[] | null; estimateError?: string };
export function InferenceBudgetSection(): JSX.Element | null {
  const t = useT();
  const [info, setInfo] = useState<BudgetInfo | null>(null);
  const [draft, setDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [hidden, setHidden] = useState(false);
  const liveRef = useRef(true);
  useEffect(() => { liveRef.current = true; return () => { liveRef.current = false; }; }, []);
  const load = useCallback(() => {
    apiFetch('/api/models/inference-budget').then(async (r) => {
      if (!liveRef.current) return;
      // Not the native engine (404) or not an administrator (403): nothing to show.
      if (r.status === 404 || r.status === 403) { setHidden(true); return; }
      if (!r.ok) { setError(t('mm.budget.loadError')); return; }
      const v = await r.json() as BudgetInfo;
      // #2267: a load that works clears an earlier failed load, so a passing 503 does not stay beside fresh data (a save's own error stays).
      if (liveRef.current) { setInfo(v); setDraft(String(v.budgetGib)); setError((e) => (e === t('mm.budget.loadError') ? '' : e)); }
    }).catch(() => { if (liveRef.current) setError(t('mm.budget.loadError')); });
  }, [t]);
  useEffect(() => { load(); }, [load]);
  useModelsChanged(load);
  if (hidden) return null;
  const gib = (n: number) => formatGib(n, { max: 1 });
  const save = async () => {
    if (!info) return;
    const value = Number(draft.replace(',', '.'));
    if (!Number.isFinite(value) || value < info.minGib || value > info.maxGib || Math.round(value * 10) / 10 !== value) {
      setError(t('mm.budget.invalid', { min: gib(info.minGib), max: gib(info.maxGib) })); setStatus(''); return;
    }
    setBusy(true); setError(''); setStatus('');
    try {
      const r = await apiFetch('/api/models/inference-budget', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ budgetGib: value }) });
      const body = await r.json().catch(() => ({})) as { minGib?: number; maxGib?: number; errorId?: string };
      if (!r.ok) { setError(body.errorId === 'invalidBudget' ? t('mm.budget.invalid', { min: gib(body.minGib ?? info.minGib), max: gib(body.maxGib ?? info.maxGib) }) : t('mm.saveError')); return; }
      setStatus(t('mm.budget.saved'));
      load();
    } catch { setError(t('mm.saveError')); }
    finally { setBusy(false); }
  };
  // #1174: the range is checked as the person types and the refusal sits beside the field.
  const draftValue = Number(draft.replace(',', '.'));
  const draftInvalid = !!info && (draft.trim() === '' || !Number.isFinite(draftValue) || draftValue < info.minGib || draftValue > info.maxGib || Math.round(draftValue * 10) / 10 !== draftValue);
  const inlineProblem = info && draftInvalid ? t('mm.budget.invalid', { min: gib(info.minGib), max: gib(info.maxGib) }) : '';
  const rows = (info?.models || []).filter((m) => !m.system);
  const verdict = (m: (typeof rows)[number]) => !m.estimate ? t('mm.budget.unknown') : m.estimate.cacheRamUnbounded ? t('mm.budget.unbounded') : m.fits ? t('mm.budget.fits') : t('mm.budget.over');
  return <section className="mm-panel" aria-labelledby="mm-budget-title">
    <div className="mm-panel-head"><h3 id="mm-budget-title">{t('mm.budget.title')}</h3></div>
    <p className="mm-note">{t('mm.budget.intro')}</p>
    {!info && !error && <p className="mm-note" role="status">{t('mm.loading')}</p>}
    {info && <>
      <div className="mm-form">
        <label>{t('mm.budget.label')}
          <input type="number" inputMode="decimal" min={info.minGib} max={info.maxGib} step={0.1} value={draft} disabled={busy}
            aria-invalid={inlineProblem ? true : undefined} aria-describedby={inlineProblem ? 'mm-budget-problem' : undefined}
            onChange={(e) => { setDraft(e.target.value); setStatus(''); }} />
        </label>
        <p id="mm-budget-problem" aria-live="polite" className={inlineProblem ? 'modal-err' : undefined}>{inlineProblem}</p>
        <p className="mm-note">{t('mm.budget.range', { min: gib(info.minGib), max: gib(info.maxGib) })} {info.source === 'admin' ? t('mm.budget.sourceAdmin', { gib: gib(info.defaultGib) }) : t('mm.budget.sourceDeployment')}</p>
        {info.limited && <p className="mm-note warn">{t('mm.budget.limited', { gib: gib(info.budgetGib) })}</p>}
      </div>
      <div className="mm-actions">
        <button className="modal-btn primary" disabled={busy || draftInvalid || draft === String(info.budgetGib)} onClick={() => void save()}>{busy ? t('mm.saving') : t('mm.budget.save')}</button>
        {status && <span role="status" className="mm-note">{status}</span>}
      </div>
      {info.models === null ? <p className="mm-note">{t('mm.budget.estimatesUnavailable')}</p>
        : rows.length ? <div className="mm-table-wrap"><table className="mm-table">
          <thead><tr><th scope="col">{t('mm.budget.colModel')}</th><th scope="col">{t('mm.budget.colEstimate')}</th><th scope="col">{t('mm.budget.colVerdict')}</th></tr></thead>
          <tbody>{rows.map((m) => <tr key={m.model}>
            <td data-label={t('mm.budget.colModel')}>{m.loaded && !m.sleeping ? t('mm.budget.loaded', { model: m.model }) : m.model}</td>
            <td data-label={t('mm.budget.colEstimate')}>{m.estimate?.totalGib != null ? t('mm.budget.of', { gib: gib(m.estimate.totalGib), budget: gib(info.budgetGib) }) : '—'}</td>
            <td data-label={t('mm.budget.colVerdict')}>{verdict(m)}</td>
          </tr>)}</tbody>
        </table></div> : <p className="mm-note">{t('mm.budget.none')}</p>}
    </>}
    {error && <p role="alert" className="modal-err">{error}</p>}
  </section>;
}
