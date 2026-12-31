export type EffortChoice = Readonly<{
  id: string;
  label: string;
  description?: string;
  isDefault?: boolean;
}>;

type DisplayModel = Readonly<{
  /** Unique in this catalog, including across provider instances. */
  id: string;
  label: string;
  available: boolean;
  status?: 'ready' | 'sleeping' | 'unknown' | 'loading' | 'offline';
  isResident?: boolean;
  vision?: boolean;
  reasoning?: boolean;
  efforts?: readonly EffortChoice[];
}>;

// The Diary local catalog supplies display values only. Even a home model
// reached via a provider instance belongs to a different catalog.
export type DiaryLocalModel = DisplayModel & {
  readonly providerKind: 'home';
  readonly source: 'diary-local';
  readonly instanceId?: never;
  readonly driverKind?: never;
};

export type CatalogModel = DisplayModel & { readonly providerLabel?: string } & (
  | { readonly providerKind: 'home'; readonly source: 'home' | 't3' }
  | { readonly providerKind: 'cloud'; readonly source: 'cloud' | 't3' }
);

export type PickerModel = DiaryLocalModel | CatalogModel;
export type CatalogOptions = Readonly<{
  isOwner?: boolean;
  cloudEnabled?: boolean;
  allAtHome?: boolean;
}>;

type Scope = 'diary' | 'task_helper' | 'chat' | 'code' | 'tasks';

export type ModelSelection<S extends Scope = Scope> = Readonly<{
  selectionScope: S;
  allAtHome: boolean;
}> & (
  | { readonly modelId: null; readonly userOverridden: false }
  | { readonly modelId: string; readonly userOverridden: true }
);

function adapter<S extends Scope, M extends PickerModel>(
  selectionScope: S, entries: readonly M[], allAtHome: boolean,
) {
  // Bind picks to the validated snapshot, never a row supplied by a caller.
  const models = Object.freeze(entries.map(model => Object.freeze({ ...model })));
  const byId = new Map(models.map(model => [model.id, model]));
  if (byId.size !== models.length || models.some(model => !model.id.trim())) {
    throw new Error('Expected unique, non-empty model IDs');
  }
  const allowAuto = selectionScope !== 'diary';
  function select(modelId: string | null): ModelSelection<S> {
    if (modelId === null && allowAuto) {
      return { selectionScope, allAtHome, modelId, userOverridden: false };
    }
    if (modelId === null || byId.get(modelId)?.available !== true) {
      throw new Error('Model unavailable in this catalog');
    }
    return { selectionScope, allAtHome, modelId, userOverridden: true };
  }
  return { selectionScope, models, allowAuto, select } as const;
}

export function createDiaryLocalHomeAdapter(localHomeModels: readonly DiaryLocalModel[]) {
  for (const model of localHomeModels) {
    if (model.providerKind !== 'home' || model.source !== 'diary-local' ||
        'instanceId' in model || 'driverKind' in model) {
      throw new Error('Diary requires its local home catalog');
    }
  }
  return adapter('diary', localHomeModels, true);
}

function taskCatalog<S extends Exclude<Scope, 'diary'>>(
  scope: S, models: readonly CatalogModel[], options: CatalogOptions,
) {
  const allowCloud = options.cloudEnabled === true && options.isOwner === true &&
    options.allAtHome !== true;
  const home = models.filter(m => m.providerKind === 'home' && (m.source === 'home' || m.source === 't3'));
  const cloud = allowCloud
    ? models.filter(m => m.providerKind === 'cloud' && (m.source === 'cloud' || m.source === 't3'))
    : [];
  // Auto must retain the same restriction when it leaves the picker.
  return adapter(scope, [...home, ...cloud], !allowCloud);
}

export function createNovieHelperAdapter(
  models: readonly CatalogModel[], opts: CatalogOptions & { target?: 'task_helper' } = {},
) {
  if (opts.target !== undefined && opts.target !== 'task_helper') {
    throw new Error('Only a task helper can be selected');
  }
  return taskCatalog('task_helper', models, opts);
}

export const createChatAdapter = (models: readonly CatalogModel[], opts: CatalogOptions = {}) =>
  taskCatalog('chat', models, opts);
export const createCodeAdapter = (models: readonly CatalogModel[], opts: CatalogOptions = {}) =>
  taskCatalog('code', models, opts);
export const createTasksAdapter = (models: readonly CatalogModel[], opts: CatalogOptions = {}) =>
  taskCatalog('tasks', models, opts);
