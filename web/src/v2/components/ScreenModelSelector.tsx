// Reusable T3-skinned screen model selector wrapping H15's stateless ProviderModelPicker.
// Lives outside web/src/v2/components/model-selector/* so H15 stays 100% read-only.
//
// Invariants enforced on every mount:
//   - Home models ALWAYS come first (enforced by H15's adapters).
//   - Diary scope ('diary') NEVER fetches /api/providers or /api/cli-providers and NEVER exposes cloud models.
//   - Novie helper scope ('task_helper') NEVER swaps Novie herself.
//   - Zero T3 runtime/store/transport imports.

import { useCallback, useContext, useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { apiFetch, fetchInstalledModels, fetchProviders, saveProjectConfig } from '../../shared/api';
import { fetchProviderStatus, type ProviderStatusEntry } from '../../shared/providers-api';
import { fetchCliProviders, type CliProvider } from '../../shared/cli-providers-api';
import { invalidateReasoningSettings } from '../../shared/model-reads';
import { useModelsChanged } from '../../shared/models-changed';
import type { InstalledModel, Project, Provider } from '../../shared/types';
import { SessionContext } from '../data/session';
import { useFeature } from '../data/features';
import { useWorkspace } from '../data/workspace';
import { AUTO_CHOICE, type ChatEffort, type ChatModelChoice } from '../lib/chat-model-choice';
import { ProviderModelPicker, type ModelSelection } from './model-selector';
import {
  chatChoiceFromSelectedId,
  createScreenModelAdapter,
  isT3ModelSelectorEnabled,
  projectPatchFromSelectedId,
  selectedIdFromChatChoice,
  T3_MODEL_SELECTOR_EVENT,
  type ScreenCatalogInput,
  type ScreenModelAdapterResult,
  type ScreenScope,
} from '../lib/screen-model-catalog';
import './screen-model-selector.css';

export interface ScreenModelSelectorProps<S extends ScreenScope = ScreenScope> {
  scope: S;
  selectedModelId: string | null;
  onSelect: (
    selection: ModelSelection<S>,
    meta: { homeModelName: string | null; cloudWireModel: string | null; cloudSource: string | null },
  ) => void;
  settingLabel?: string;
  /** Optional live status text (e.g. "Writing…" / "Waiting for answer") preserved alongside the picker. */
  statusText?: string;
  /** Compact header-line appearance used in /next Chat's top header bar. */
  headerLine?: boolean;
  disabled?: boolean;
  effort?: string | null;
  onEffortChange?: (effort: string) => void;
  allAtHome?: boolean;
  cloudEnabled?: boolean;
  projectDefault?: boolean;
  compact?: boolean;
  /** Hide completely when no local/catalog models exist and allowAuto is false (e.g. Diary without installed models). */
  hideWhenEmpty?: boolean;
  /** Optional pre-supplied catalog for deterministic/offline callers; when omitted, fetches live home (and gated cloud) models. */
  catalogOverride?: Omit<ScreenCatalogInput, 'allAtHome' | 'cloudEnabled' | 'projectDefault'>;
  className?: string;
  /** Optional callback whenever the resolved adapter updates (useful for translating saved chat/project choices). */
  onAdapterChange?: (adapter: ScreenModelAdapterResult<S>) => void;
  /** Optional callback receiving the gated live provider list (never invoked for Diary or closed cloud gates). */
  onProvidersChange?: (providers: readonly Provider[]) => void;
}

interface LiveCatalogState {
  installed: InstalledModel[];
  providers: Provider[] | null;
  providerStatus: ProviderStatusEntry[] | null;
  cliProviders: CliProvider[] | null;
  loaded: boolean;
}

const EMPTY_LIVE: LiveCatalogState = {
  installed: [],
  providers: null,
  providerStatus: null,
  cliProviders: null,
  loaded: false,
};

/** Reactive hook for the T3 Model Selector switch on legacy ModelPicker screens (Chat & Projects). */
export function useT3ModelSelectorFlag(): boolean {
  const [on, setOn] = useState<boolean>(() => isT3ModelSelectorEnabled());
  useEffect(() => {
    const sync = () => setOn(isT3ModelSelectorEnabled());
    sync();
    window.addEventListener(T3_MODEL_SELECTOR_EVENT, sync);
    window.addEventListener('hashchange', sync);
    window.addEventListener('storage', sync);
    return () => {
      window.removeEventListener(T3_MODEL_SELECTOR_EVENT, sync);
      window.removeEventListener('hashchange', sync);
      window.removeEventListener('storage', sync);
    };
  }, []);
  return on;
}

/** Loads installed home models for every scope, and cloud providers ONLY for non-Diary owner scopes when cloud is allowed. */
export function useScreenModelCatalog(
  scope: ScreenScope,
  opts: {
    skipFetch: boolean;
    isOwner: boolean;
    cloudEnabled: boolean;
    allAtHome: boolean;
  },
): LiveCatalogState {
  const [state, setState] = useState<LiveCatalogState>(EMPTY_LIVE);
  const [rev, setRev] = useState(0);
  useModelsChanged(useCallback(() => setRev((n) => n + 1), []));

  const allowCloudFetch = scope !== 'diary' && opts.isOwner && opts.cloudEnabled && !opts.allAtHome;

  useEffect(() => {
    if (opts.skipFetch) return undefined;
    let live = true;

    const installedPromise = fetchInstalledModels().catch(() => [] as InstalledModel[]);
    if (!allowCloudFetch) {
      // Diary wall & all-at-home / non-owner wall: zero network requests to cloud/CLI provider routes.
      installedPromise.then((installed) => {
        if (!live) return;
        setState({
          installed: Array.isArray(installed) ? installed : [],
          providers: null,
          providerStatus: null,
          cliProviders: null,
          loaded: true,
        });
      });
      return () => { live = false; };
    }

    Promise.all([
      installedPromise,
      fetchProviders().then((r) => r.providers).catch(() => null),
      fetchProviderStatus().then((r) => r.providers).catch(() => null),
      fetchCliProviders().catch(() => null),
    ]).then(([installed, providers, providerStatus, cliProviders]) => {
      if (!live) return;
      setState({
        installed: Array.isArray(installed) ? installed : [],
        providers: Array.isArray(providers) ? providers : null,
        providerStatus: Array.isArray(providerStatus) ? providerStatus : null,
        cliProviders: Array.isArray(cliProviders) ? cliProviders : null,
        loaded: true,
      });
    });

    return () => { live = false; };
  }, [opts.skipFetch, allowCloudFetch, rev]);

  return state;
}

export function ScreenModelSelector<S extends ScreenScope>({
  scope,
  selectedModelId,
  onSelect,
  settingLabel,
  statusText,
  headerLine = false,
  disabled = false,
  effort = null,
  onEffortChange,
  allAtHome,
  cloudEnabled,
  projectDefault = false,
  compact = false,
  hideWhenEmpty = false,
  catalogOverride,
  className,
  onAdapterChange,
  onProvidersChange,
}: ScreenModelSelectorProps<S>) {
  const session = useContext(SessionContext);
  const aiPane = useFeature('aiPane');
  const aiProviders = useFeature('aiProviders');
  const featuresAllowCloud = aiPane.on && aiProviders.on;
  const rootRef = useRef<HTMLDivElement>(null);
  const isOwner = catalogOverride?.isOwner ?? (session?.user?.role === 'admin');
  const effectiveCloud = scope === 'diary'
    ? false
    : catalogOverride
      ? (cloudEnabled === true)
      : (cloudEnabled ?? featuresAllowCloud) && featuresAllowCloud;
  const effectiveAllAtHome = scope === 'diary' ? true : (Boolean(allAtHome) || !effectiveCloud);

  const live = useScreenModelCatalog(scope, {
    skipFetch: Boolean(catalogOverride),
    isOwner,
    cloudEnabled: effectiveCloud,
    allAtHome: effectiveAllAtHome,
  });

  useEffect(() => {
    if (!onProvidersChange) return;
    if (scope === 'diary' || !isOwner || !effectiveCloud || effectiveAllAtHome) {
      onProvidersChange([]);
      return;
    }
    const list = catalogOverride ? catalogOverride.providers : live.providers;
    onProvidersChange(Array.isArray(list) ? list : []);
  }, [onProvidersChange, scope, isOwner, effectiveCloud, effectiveAllAtHome, catalogOverride, live.providers]);

  const adapter = useMemo(
    () => createScreenModelAdapter(scope, {
      installed: catalogOverride ? catalogOverride.installed : live.installed,
      providers: scope === 'diary' ? null : (catalogOverride ? catalogOverride.providers : live.providers),
      providerStatus: scope === 'diary' ? null : (catalogOverride ? catalogOverride.providerStatus : live.providerStatus),
      cliProviders: scope === 'diary' ? null : (catalogOverride ? catalogOverride.cliProviders : live.cliProviders),
      isOwner,
      cloudEnabled: effectiveCloud,
      allAtHome: effectiveAllAtHome,
      projectDefault,
    }),
    [
      scope,
      catalogOverride,
      live.installed,
      live.providers,
      live.providerStatus,
      live.cliProviders,
      isOwner,
      effectiveCloud,
      effectiveAllAtHome,
      projectDefault,
    ],
  );

  useEffect(() => {
    onAdapterChange?.(adapter);
  }, [adapter, onAdapterChange]);

  const handleSelect = useCallback((modelId: string | null) => {
    const validated = adapter.select(modelId);
    const homeModelName = modelId ? (adapter.homeNameById.get(modelId) ?? null) : null;
    const cloudEntry = modelId ? (adapter.cloudEntryById.get(modelId) ?? null) : null;
    onSelect(validated, {
      homeModelName,
      cloudWireModel: cloudEntry?.wireModel ?? null,
      cloudSource: cloudEntry?.chatSource ?? null,
    });
  }, [adapter, onSelect]);

  // Keyboard ergonomics on top of H15's native popover: ArrowDown/ArrowUp/Home/End across options,
  // and Escape closes popover + restores focus to the trigger button.
  const handleKeyDown = useCallback((e: KeyboardEvent<HTMLDivElement>) => {
    const root = rootRef.current;
    if (!root) return;
    const popover = root.querySelector<HTMLElement>('[popover]');
    const trigger = root.querySelector<HTMLButtonElement>('[data-chat-provider-model-picker="true"]');
    if (!popover || !trigger) return;

    if (e.key === 'Escape') {
      const target = e.target as Node | null;
      if (target && popover.contains(target)) {
        e.preventDefault();
        if (typeof (popover as unknown as { hidePopover?: () => void }).hidePopover === 'function') {
          try { (popover as unknown as { hidePopover: () => void }).hidePopover(); } catch { /* already closed */ }
        }
        trigger.focus();
      }
      return;
    }

    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Home' && e.key !== 'End') return;
    const target = e.target as HTMLElement | null;
    if (!target || !popover.contains(target)) return;
    const items = Array.from(popover.querySelectorAll<HTMLButtonElement>('[data-model-picker-content] button:not(:disabled)'));
    if (!items.length) return;
    const current = items.indexOf(target as HTMLButtonElement);
    if (current < 0 && target.tagName === 'INPUT') return;
    e.preventDefault();
    let next = 0;
    if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = items.length - 1;
    else if (e.key === 'ArrowDown') next = current < 0 ? 0 : (current + 1) % items.length;
    else next = current < 0 ? items.length - 1 : (current - 1 + items.length) % items.length;
    items[next]?.focus();
  }, []);

  if (hideWhenEmpty && adapter.models.length === 0) {
    return null;
  }

  const resolvedSettingLabel = settingLabel
    ?? (scope === 'diary' ? 'Diary home model' : statusText ? `${statusText} — Model` : 'Model');

  return (
    <div
      ref={rootRef}
      data-screen-model-selector={compact ? 'compact' : scope}
      data-model-selector-scope={scope}
      data-header-line={headerLine ? 'true' : undefined}
      className={className}
      onKeyDown={handleKeyDown}
    >
      {statusText && (
        <span data-model-status-text="" className="screen-model-status">
          {statusText}
        </span>
      )}
      <ProviderModelPicker
        models={adapter.models}
        allowAuto={adapter.allowAuto}
        selectedModelId={selectedModelId}
        onSelect={handleSelect}
        settingLabel={resolvedSettingLabel}
        disabled={disabled}
        effort={effort}
        onEffortChange={onEffortChange}
      />
    </div>
  );
}

/** Chat & Project/Workspace adapter connecting H15's ProviderModelPicker to Noevia's per-chat and project config stores. */
export function ChatScreenModelSelector({
  project = null,
  chatModel,
  className,
  statusText,
  headerLine = false,
  allAtHome,
  cloudEnabled,
  catalogOverride,
}: {
  project?: Project | null;
  chatModel?: { choice: ChatModelChoice | null; onChoose: (choice: ChatModelChoice) => void; onClear?: () => void };
  className?: string;
  statusText?: string;
  headerLine?: boolean;
  allAtHome?: boolean;
  cloudEnabled?: boolean;
  catalogOverride?: Omit<ScreenCatalogInput, 'allAtHome' | 'cloudEnabled' | 'projectDefault'>;
}) {
  const { refresh } = useWorkspace();
  const [adapter, setAdapter] = useState<ScreenModelAdapterResult<'chat'> | null>(null);
  const [providers, setProviders] = useState<Provider[]>([]);
  const [saving, setSaving] = useState(false);

  const handleProvidersChange = useCallback((next: readonly Provider[]) => {
    setProviders(next.length ? [...next] : []);
  }, []);

  const currentEffort: ChatEffort | null = (chatModel?.choice?.effort ?? (project?.reasoningEffort as ChatEffort | undefined) ?? null);
  const selectedModelId = useMemo(() => {
    if (!adapter) return null;
    return selectedIdFromChatChoice(
      chatModel?.choice ?? null,
      project,
      adapter.homeNameById,
      adapter.cloudEntryById,
    );
  }, [adapter, chatModel?.choice, project]);

  const handleSelect = useCallback((selection: ModelSelection<'chat'>) => {
    if (!adapter) return;
    const nextId = selection.modelId;
    if (chatModel) {
      const nextChoice = chatChoiceFromSelectedId(
        nextId,
        currentEffort ?? undefined,
        adapter.homeNameById,
        adapter.cloudEntryById,
      );
      chatModel.onChoose(nextChoice);
      return;
    }
    if (project && !saving) {
      setSaving(true);
      const patch = projectPatchFromSelectedId(
        nextId,
        project,
        adapter.homeNameById,
        adapter.cloudEntryById,
        providers,
      );
      void saveProjectConfig(project.id, patch)
        .then(() => refresh())
        .catch(() => undefined)
        .finally(() => setSaving(false));
    }
  }, [adapter, chatModel, currentEffort, project, providers, refresh, saving]);

  const handleEffortChange = useCallback((nextEffort: string) => {
    const level: ChatEffort = nextEffort === 'low' || nextEffort === 'high' ? nextEffort : 'default';
    if (chatModel) {
      const base = chatModel.choice ?? AUTO_CHOICE;
      chatModel.onChoose({ ...base, effort: level });
      return;
    }
    if (project && !saving) {
      setSaving(true);
      void saveProjectConfig(project.id, { reasoningEffort: level === 'default' ? null : level })
        .then(() => refresh())
        .catch(() => undefined)
        .finally(() => setSaving(false));
      return;
    }
    void apiFetch('/api/reasoning-settings', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ default: level }),
    }).then(() => invalidateReasoningSettings()).catch(() => undefined);
  }, [chatModel, project, refresh, saving]);

  return (
    <ScreenModelSelector
      scope="chat"
      selectedModelId={selectedModelId}
      onSelect={handleSelect}
      statusText={statusText}
      headerLine={headerLine}
      effort={currentEffort === 'low' || currentEffort === 'high' ? currentEffort : null}
      onEffortChange={handleEffortChange}
      allAtHome={allAtHome}
      cloudEnabled={cloudEnabled}
      projectDefault={Boolean(project && !chatModel)}
      disabled={saving}
      catalogOverride={catalogOverride}
      className={className}
      onAdapterChange={setAdapter}
      onProvidersChange={handleProvidersChange}
    />
  );
}
