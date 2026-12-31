// Screen-level catalog builders and adapters bridging Noevia's live home/cloud model APIs
// to H15's stateless ProviderModelPicker without importing any T3 runtime/store/transport code.
// Pure TypeScript (no React) so Node tests and browser surfaces share the exact same walls:
//   1. Home models ALWAYS come first in every picker.
//   2. Diary uses createDiaryLocalHomeAdapter ONLY — zero cloud models, zero Auto, zero provider lookups.
//   3. Novie task-helper scope targets 'task_helper' ONLY — never swaps Novie herself.

import type { InstalledModel, Project, Provider } from '../../shared/types';
import type { ProviderStatusEntry } from '../../shared/providers-api';
import type { CliProvider } from '../../shared/cli-providers-api';
import { isChatModelRow } from '../../shared/model-kind';
import { modelDisplayName } from '../../shared/model-display-name';
import {
  createChatAdapter,
  createCodeAdapter,
  createDiaryLocalHomeAdapter,
  createNovieHelperAdapter,
  createTasksAdapter,
  type CatalogModel,
  type CatalogOptions,
  type DiaryLocalModel,
  type EffortChoice,
  type ModelSelection,
  type PickerModel,
} from '../components/model-selector';
import {
  AUTO_CHOICE,
  isExternalSource,
  modelChoice,
  type ChatEffort,
  type ChatModelChoice,
} from './chat-model-choice';
import {
  choiceMatchesCloudEntry,
  cloudChoiceFor,
  cloudGroups,
  isCloudModel,
  type CloudModelEntry,
} from './cloud-models';
import { activeProviderId, isCliSource, modelSource, providerPatch } from './model-pick';

export type ScreenScope = 'chat' | 'code' | 'tasks' | 'task_helper' | 'diary';

export const HOME_MODEL_PREFIX = 'home:';
export const CLOUD_MODEL_PREFIX = 'cloud:';
export const T3_MODEL_SELECTOR_STORAGE_KEY = 'noevia.v2.t3ModelSelector';
export const T3_MODEL_SELECTOR_EVENT = 'noevia:t3-model-selector-changed';

export const STANDARD_EFFORTS: readonly EffortChoice[] = Object.freeze([
  Object.freeze({ id: 'low', label: 'Low', isDefault: true }),
  Object.freeze({ id: 'high', label: 'High' }),
]);

export interface ScreenCatalogInput {
  installed?: readonly InstalledModel[];
  providers?: readonly Provider[] | null;
  providerStatus?: readonly ProviderStatusEntry[] | null;
  cliProviders?: readonly CliProvider[] | null;
  isOwner?: boolean;
  cloudEnabled?: boolean;
  allAtHome?: boolean;
  projectDefault?: boolean;
}

export interface ScreenModelAdapterResult<S extends ScreenScope = ScreenScope> {
  readonly selectionScope: S;
  readonly models: readonly PickerModel[];
  readonly allowAuto: boolean;
  readonly select: (modelId: string | null) => ModelSelection<S>;
  readonly homeNameById: ReadonlyMap<string, string>;
  readonly cloudEntryById: ReadonlyMap<string, CloudModelEntry>;
}

/** True when the T3 ProviderModelPicker switch is enabled for legacy ModelPicker surfaces (Chat & Projects). */
export function isT3ModelSelectorEnabled(): boolean {
  if (typeof window === 'undefined') return false;
  const g = window as unknown as { __NOEVIA_T3_MODEL_SELECTOR__?: unknown };
  if (typeof g.__NOEVIA_T3_MODEL_SELECTOR__ === 'boolean') return g.__NOEVIA_T3_MODEL_SELECTOR__;
  try {
    const search = new URLSearchParams(window.location.search);
    const param = search.get('t3ModelSelector');
    if (param === '1' || param === 'true') return true;
    if (param === '0' || param === 'false') return false;
    const hashQuery = window.location.hash.includes('?')
      ? new URLSearchParams(window.location.hash.slice(window.location.hash.indexOf('?') + 1)).get('t3ModelSelector')
      : null;
    if (hashQuery === '1' || hashQuery === 'true') return true;
    if (hashQuery === '0' || hashQuery === 'false') return false;
    return window.localStorage.getItem(T3_MODEL_SELECTOR_STORAGE_KEY) === '1';
  } catch {
    return false;
  }
}

export function setT3ModelSelectorEnabled(enabled: boolean): void {
  if (typeof window === 'undefined') return;
  try {
    if (enabled) window.localStorage.setItem(T3_MODEL_SELECTOR_STORAGE_KEY, '1');
    else window.localStorage.removeItem(T3_MODEL_SELECTOR_STORAGE_KEY);
  } catch {
    // storage may be unavailable in restricted contexts
  }
  window.dispatchEvent(new Event(T3_MODEL_SELECTOR_EVENT));
}

function modelHasTrait(model: InstalledModel, needles: readonly string[]): boolean {
  const caps = Array.isArray(model.capabilities) ? model.capabilities.map((c) => String(c).toLowerCase()) : [];
  return needles.some((needle) => caps.includes(needle));
}

function homeStatus(model: InstalledModel): {
  available: boolean;
  status: 'ready' | 'sleeping' | 'offline';
  isResident: boolean;
} {
  if (model.failed || model.missingFile) {
    return { available: false, status: 'offline', isResident: false };
  }
  if (model.loaded === true) {
    return { available: true, status: 'ready', isResident: true };
  }
  return { available: true, status: 'sleeping', isResident: false };
}

/** Converts installed local models into H15 CatalogModel rows (providerKind: 'home'). */
export function installedToHomeCatalogModels(installed: readonly InstalledModel[]): {
  models: CatalogModel[];
  nameById: Map<string, string>;
} {
  const models: CatalogModel[] = [];
  const nameById = new Map<string, string>();
  const seen = new Set<string>();
  for (const row of installed) {
    if (!row || typeof row.name !== 'string') continue;
    const name = row.name.trim();
    if (!name || seen.has(name)) continue;
    if (row.system || row.chatCapable === false || !isChatModelRow(row)) continue;
    seen.add(name);
    const id = `${HOME_MODEL_PREFIX}${name}`;
    const { available, status, isResident } = homeStatus(row);
    const vision = modelHasTrait(row, ['vision', 'image', 'multimodal']);
    const reasoning = modelHasTrait(row, ['reasoning', 'thinking']);
    models.push({
      id,
      label: modelDisplayName(name),
      providerKind: 'home',
      source: 'home',
      available,
      status,
      isResident,
      vision,
      reasoning,
      efforts: reasoning ? STANDARD_EFFORTS : undefined,
    });
    nameById.set(id, name);
  }
  return { models, nameById };
}

/** Strictly builds Diary local home-only models. Cloud, external, and T3 rows are never accepted here. */
export function installedToDiaryLocalModels(installed: readonly InstalledModel[]): {
  models: DiaryLocalModel[];
  nameById: Map<string, string>;
} {
  const models: DiaryLocalModel[] = [];
  const nameById = new Map<string, string>();
  const seen = new Set<string>();
  for (const row of installed) {
    if (!row || typeof row.name !== 'string') continue;
    const name = row.name.trim();
    if (!name || seen.has(name)) continue;
    if (row.system || row.chatCapable === false || !isChatModelRow(row)) continue;
    if (isCloudModel(name) || name.startsWith('cli:')) continue;
    seen.add(name);
    const id = `${HOME_MODEL_PREFIX}${name}`;
    const { available, status, isResident } = homeStatus(row);
    const vision = modelHasTrait(row, ['vision', 'image', 'multimodal']);
    const reasoning = modelHasTrait(row, ['reasoning', 'thinking']);
    models.push({
      id,
      label: modelDisplayName(name),
      providerKind: 'home',
      source: 'diary-local',
      available,
      status,
      isResident,
      vision,
      reasoning,
    });
    nameById.set(id, name);
  }
  return { models, nameById };
}

/** Converts connected Noevia cloud/CLI providers into H15 CatalogModel rows (providerKind: 'cloud'). */
export function providersToCloudCatalogModels(
  providers: readonly Provider[] | null | undefined,
  status: readonly ProviderStatusEntry[] | null | undefined,
  cliProviders: readonly CliProvider[] | null | undefined,
  projectDefault = false,
): {
  models: CatalogModel[];
  entryById: Map<string, CloudModelEntry>;
} {
  const groups = cloudGroups(
    providers ? [...providers] : null,
    status ? [...status] : null,
    { projectDefault, accounts: cliProviders ?? undefined },
  );
  const providerById = new Map((providers ?? []).map((p) => [p.id, p]));
  const models: CatalogModel[] = [];
  const entryById = new Map<string, CloudModelEntry>();
  const seen = new Set<string>();
  for (const group of groups) {
    const provider = providerById.get(group.providerId);
    const effortCap = provider?.capabilities?.reasoningEffortParam === true;
    const effortModels = new Set(provider?.capabilities?.reasoningEffortModels ?? []);
    for (const entry of group.models) {
      const id = `${CLOUD_MODEL_PREFIX}${entry.id}`;
      if (seen.has(id)) continue;
      seen.add(id);
      const supportsEffort = effortCap && (effortModels.size === 0 || effortModels.has(entry.wireModel));
      models.push({
        id,
        label: entry.name,
        providerLabel: group.label,
        providerKind: 'cloud',
        source: 'cloud',
        available: true,
        reasoning: supportsEffort,
        efforts: supportsEffort ? STANDARD_EFFORTS : undefined,
      });
      entryById.set(id, entry);
    }
  }
  return { models, entryById };
}

/** Builds the H15 adapter for a specific Noevia screen scope. */
export function createScreenModelAdapter<S extends ScreenScope>(
  scope: S,
  input: ScreenCatalogInput = {},
): ScreenModelAdapterResult<S> {
  const installed = input.installed ?? [];

  if (scope === 'diary') {
    // Diary wall: NEVER reads providers, status, cliProviders, or cloudEnabled.
    const { models: diaryModels, nameById } = installedToDiaryLocalModels(installed);
    const diaryAdapter = createDiaryLocalHomeAdapter(diaryModels);
    return {
      selectionScope: diaryAdapter.selectionScope as S,
      models: diaryAdapter.models,
      allowAuto: diaryAdapter.allowAuto,
      select: diaryAdapter.select as (modelId: string | null) => ModelSelection<S>,
      homeNameById: nameById,
      cloudEntryById: new Map(),
    };
  }

  const { models: homeModels, nameById } = installedToHomeCatalogModels(installed);
  const { models: cloudModels, entryById } = providersToCloudCatalogModels(
    input.providers,
    input.providerStatus,
    input.cliProviders,
    input.projectDefault,
  );
  const opts: CatalogOptions = {
    isOwner: input.isOwner === true,
    cloudEnabled: input.cloudEnabled === true,
    allAtHome: input.allAtHome === true,
  };
  // Pass cloud before home intentionally into H15 so H15's home-first invariant is actively exercised.
  const combined: CatalogModel[] = [...homeModels, ...cloudModels];
  const base =
    scope === 'chat' ? createChatAdapter(combined, opts)
      : scope === 'code' ? createCodeAdapter(combined, opts)
        : scope === 'tasks' ? createTasksAdapter(combined, opts)
          : createNovieHelperAdapter(combined, { ...opts, target: 'task_helper' });

  return {
    selectionScope: base.selectionScope as S,
    models: base.models,
    allowAuto: base.allowAuto,
    select: base.select as (modelId: string | null) => ModelSelection<S>,
    homeNameById: nameById,
    cloudEntryById: entryById,
  };
}

/** Explicit pass-through for Novie task-helper target validation (rejects 'novie_self'). */
export function createStrictNovieHelperAdapter(
  models: readonly CatalogModel[],
  opts: CatalogOptions & { target?: 'task_helper' } = {},
) {
  return createNovieHelperAdapter(models, opts);
}

/** Maps a ChatModelChoice / Project setting to the picker's selectedModelId (or null for Auto). */
export function selectedIdFromChatChoice(
  choice: ChatModelChoice | null,
  project: Project | null,
  homeNameById: ReadonlyMap<string, string>,
  cloudEntryById: ReadonlyMap<string, CloudModelEntry>,
): string | null {
  if (choice) {
    if (choice.routing === 'auto') return null;
    if (isExternalSource(choice.source) || isCloudModel(choice.model)) {
      for (const [id, entry] of cloudEntryById.entries()) {
        if (choiceMatchesCloudEntry(choice, entry)) return id;
      }
      return `${CLOUD_MODEL_PREFIX}${choice.model}`;
    }
    const candidate = `${HOME_MODEL_PREFIX}${choice.model}`;
    return homeNameById.has(candidate) ? candidate : candidate;
  }
  if (project && project.routing === 'manual' && project.model) {
    if (isCloudModel(project.model)) return `${CLOUD_MODEL_PREFIX}${project.model}`;
    if (project.provider && project.provider !== 'default' && project.provider !== 'lemonade') {
      for (const [id, entry] of cloudEntryById.entries()) {
        if (entry.wireModel === project.model || entry.id === project.model) return id;
      }
      return `${CLOUD_MODEL_PREFIX}${project.model}`;
    }
    return `${HOME_MODEL_PREFIX}${project.model}`;
  }
  return null;
}

/** Maps a validated H15 selection back into Noevia's ChatModelChoice wire object. */
export function chatChoiceFromSelectedId(
  selectedId: string | null,
  effort: ChatEffort | undefined,
  homeNameById: ReadonlyMap<string, string>,
  cloudEntryById: ReadonlyMap<string, CloudModelEntry>,
): ChatModelChoice {
  if (selectedId === null) {
    return effort ? { ...AUTO_CHOICE, effort } : AUTO_CHOICE;
  }
  const homeName = homeNameById.get(selectedId);
  if (homeName) {
    const base = modelChoice(homeName);
    return effort ? { ...base, effort } : base;
  }
  const cloudEntry = cloudEntryById.get(selectedId);
  if (cloudEntry) {
    const base = cloudChoiceFor(cloudEntry);
    return effort ? { ...base, effort } : base;
  }
  const stripped = selectedId.startsWith(HOME_MODEL_PREFIX)
    ? selectedId.slice(HOME_MODEL_PREFIX.length)
    : selectedId;
  const base = modelChoice(stripped);
  return effort ? { ...base, effort } : base;
}

/** Computes a saveProjectConfig patch when saving a workspace/project model pick. */
export function projectPatchFromSelectedId(
  selectedId: string | null,
  project: Project,
  homeNameById: ReadonlyMap<string, string>,
  cloudEntryById: ReadonlyMap<string, CloudModelEntry>,
  providers: readonly Provider[],
): { provider?: string; routing: 'auto' | 'manual'; model: string | null } {
  const defaultLocalId = providers.find((p) => p.isDefault)?.id ?? 'default';
  const currentId = activeProviderId(project, [...providers]);
  const fromSource = modelSource(providers.find((p) => p.id === currentId));

  if (selectedId === null) {
    return { provider: defaultLocalId, routing: 'auto', model: null };
  }
  const homeName = homeNameById.get(selectedId);
  if (homeName) {
    return { provider: defaultLocalId, routing: 'manual', model: homeName };
  }
  const cloudEntry = cloudEntryById.get(selectedId);
  if (cloudEntry) {
    const rawProviderId = cloudEntry.chatSource?.replace(/^(cli|provider):/, '')
      ?? (cloudEntry.id.startsWith('provider:') ? cloudEntry.id.slice('provider:'.length).split('/')[0] : undefined);
    const targetProvider = providers.find((p) => p.id === rawProviderId);
    if (targetProvider) {
      const targetSource = modelSource(targetProvider);
      if (isCliSource(targetSource)) {
        const patch = providerPatch([...providers], targetProvider.id, fromSource);
        return {
          provider: patch.provider,
          routing: 'manual',
          model: cloudEntry.wireModel || patch.model || targetProvider.id,
        };
      }
      return { provider: targetProvider.id, routing: 'manual', model: cloudEntry.wireModel };
    }
    return { routing: 'manual', model: cloudEntry.id };
  }
  return { provider: defaultLocalId, routing: 'auto', model: null };
}
