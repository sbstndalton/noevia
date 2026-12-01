import { useEffect, useState } from 'react';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile } from '../lib/use-mobile';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from './ui/drawer';
import { apiFetch, fetchAutoRoles, fetchInstalledModels, fetchProviders, fetchReasoningSettings, saveProjectConfig } from '../../shared/api';
import { invalidateReasoningSettings } from '../../shared/model-reads';
import { chatGenerationModels, isListableChatRow } from '../../shared/model-kind';
import { modelDisplayName } from '../../shared/model-display-name';
import type { InstalledModel, Project, Provider } from '../../shared/types';
import { plainError } from '../lib/errors';
import { PICK_WORDS, activeProviderId, contextChoiceOffered, machineModels, modelSource } from '../lib/model-pick';
import { AccountModels, ContextChoice, HostedModel, MachineModelRows, ProviderChoice } from './ModelSources';
import { useWorkspace } from '../data/workspace';
import { go } from '../shell/routes';
import '../i18n/chat';
import { useT, type V2Key } from '../i18n';
import { formatCount, formatSizeGB } from '../i18n/format';

// Phase 2: the real model list (GET /api/models/installed, chat models only) and effort.
// A project chat picks its project's model and effort (POST /api/projects/:id/config, the legacy
// model popup's save). A free chat follows the account's routing default and the deployment's
// effort default (Settings → Engine), so its list says what will answer instead of offering a
// choice the server would ignore.

const EFFORTS = [
  { id: 'default', label: 'chat.model.effort.auto', hint: 'chat.model.effort.autoHint' },
  { id: 'low', label: 'chat.model.effort.low', hint: 'chat.model.effort.lowHint' },
  { id: 'high', label: 'chat.model.effort.high', hint: 'chat.model.effort.highHint' },
] as const satisfies readonly { id: string; label: V2Key; hint: V2Key }[];
type Effort = (typeof EFFORTS)[number]['id'];

export function useChatModels(): { models: InstalledModel[] | null; failed: boolean } {
  const [state, setState] = useState<{ models: InstalledModel[] | null; failed: boolean }>({ models: null, failed: false });
  useEffect(() => {
    let live = true;
    fetchInstalledModels()
      .then((rows) => { if (live) setState({ models: chatGenerationModels(rows.filter((m) => !m.system && !m.failed && !m.missingFile && isListableChatRow(m))) ?? [], failed: false }); })
      .catch(() => { if (live) setState({ models: [], failed: true }); });
    return () => { live = false; };
  }, []);
  return state;
}

function PickerList({ project, onDone }: { project: Project | null; onDone: () => void }) {
  const t = useT();
  const { models, failed: modelsFailed } = useChatModels();
  const { refresh } = useWorkspace();
  const [effort, setEffort] = useState<{ value: Effort; admin: boolean } | null>(null);
  const [effortFailed, setEffortFailed] = useState(false);
  const [error, setError] = useState('');
  // A project chat can also run on a cloud service, on another machine, or with the long-context profile (C13): asked for only here, when the list is open.
  const [providers, setProviders] = useState<Provider[]>([]);
  const [roles, setRoles] = useState<Awaited<ReturnType<typeof fetchAutoRoles>> | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!project) return;
    let live = true;
    fetchProviders().then((r) => { if (live) setProviders(r.providers ?? []); }).catch(() => undefined);
    fetchAutoRoles().then((r) => { if (live) setRoles(r); }).catch(() => undefined);
    return () => { live = false; };
  }, [project?.id]);
  useEffect(() => {
    let live = true;
    fetchReasoningSettings(project?.id ?? null).then((s) => {
      if (!live) return;
      const value = (project ? project.reasoningEffort ?? 'default' : s.default) as Effort;
      setEffort({ value: EFFORTS.some((e) => e.id === value) ? value : 'default', admin: s.admin });
    }).catch(() => { if (live) setEffortFailed(true); });
    return () => { live = false; };
  }, [project]);
  const auto = !project || project.routing !== 'manual';

  /** One change at a time, saved through the project's own settings (the fields classic's model popup writes); closes the list when `close`. */
  const save = async (patch: Parameters<typeof saveProjectConfig>[1], close: boolean) => {
    if (!project || busy) return;
    setError(''); setBusy(true);
    try {
      await saveProjectConfig(project.id, patch);
      await refresh();
      if (close) onDone();
    } catch (e) { setError(plainError(e, PICK_WORDS.failed)); } finally { setBusy(false); }
  };
  const pickModel = (model: string | null) => save(model ? { routing: 'manual', model } : { routing: 'auto', model: null }, true);
  const providerId = activeProviderId(project, providers);
  const source = modelSource(providers.find((p) => p.id === providerId));
  const answering = [roles?.roles?.fast, roles?.roles?.smart, roles?.roles?.code];
  const offerContext = !!project && !!models && contextChoiceOffered({ source, auto, project, roles: answering, installed: models });
  const otherMachines = machineModels(roles?.machineModels);
  const pickEffort = async (value: Effort) => {
    setError('');
    try {
      if (project) { await saveProjectConfig(project.id, { reasoningEffort: value === 'default' ? null : value }); await refresh(); }
      else {
        const r = await apiFetch('/api/reasoning-settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ default: value }) });
        if (!r.ok) throw new Error(t('chat.model.effortAdminOnly'));
      }
      invalidateReasoningSettings();
      setEffort((e) => (e ? { ...e, value } : e));
      onDone();
    } catch (e) { setError(e instanceof Error ? e.message : t('chat.model.effortFailed')); }
  };
  const canEffort = !!project || !!effort?.admin;

  return (
    <div className="flex flex-col">
      {!project && <p className="px-2 pt-1 pb-2 text-xs text-fg-subtle">{t('chat.model.freeChats')}</p>}
      {project && <ProviderChoice providers={providers} value={providerId} busy={busy} onPick={(id) => void save({ provider: id }, false)} />}
      <button type="button" disabled={!project || busy} onClick={() => void pickModel(null)} className="flex items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-hover disabled:hover:bg-transparent">
        <span className="flex-1">
          <span className="block text-sm text-fg">{t('chat.model.auto')}</span>
          <span className="block text-xs text-fg-subtle">{t('chat.model.autoHint')}</span>
        </span>
        {auto && <Check className="mt-0.5 size-4 text-brand" />}
      </button>
      {project && source === 'chatgpt' && <AccountModels key={providerId} project={project} busy={busy} onPick={(m) => void save({ routing: 'manual', model: m }, true)} />}
      {project && source === 'hosted' && <HostedModel key={providerId} project={project} busy={busy} onSet={(m) => void save({ routing: 'manual', model: m }, true)} />}
      {source === 'local' && models === null && !modelsFailed && <span className="px-2 py-2 text-xs text-fg-subtle">{t('chat.model.loading')}</span>}
      {source === 'local' && modelsFailed && <p role="alert" className="px-2 py-1 text-xs text-danger">{t('chat.model.loadError')}</p>}
      {source === 'local' && models?.map((m) => (
        <button key={m.name} type="button" disabled={!project || busy} onClick={() => void pickModel(m.name)} className="flex items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-hover disabled:hover:bg-transparent">
          <span className="min-w-0 flex-1">
            <span className="block truncate text-sm text-fg">{modelDisplayName(m.name)}</span>
            <span className="block text-xs text-fg-subtle">{[m.loaded ? t('chat.model.loaded') : null, m.sizeGB ? formatSizeGB(m.sizeGB) : null, m.maxContext ? t('chat.model.context', { size: formatCount(Math.round(m.maxContext / 1024), t.locale, 0) }) : null].filter(Boolean).join(' · ') || t('chat.model.installed')}</span>
          </span>
          {!auto && project?.model === m.name && <Check className="mt-0.5 size-4 text-brand" />}
        </button>
      ))}
      {project && source === 'local' && <MachineModelRows rows={otherMachines} project={project} busy={busy} onPick={(m) => void save({ routing: 'manual', model: m }, true)} />}
      {project && offerContext && <ContextChoice project={project} auto={auto} busy={busy} onPick={(v) => void save({ contextProfile: v }, false)} />}
      <div className="my-1 h-px bg-border" />
      <div className="px-2 pt-1 pb-1 text-xs text-fg-subtle">{project ? t('chat.model.effort') : t('chat.model.effortDefault')}</div>
      {EFFORTS.map((e) => (
        <button key={e.id} type="button" disabled={!canEffort} onClick={() => void pickEffort(e.id)} className="flex h-row items-center gap-2 rounded-md px-2 text-left text-sm hover:bg-hover disabled:text-fg-subtle disabled:hover:bg-transparent">
          <span className="flex-1">{t(e.label)} <span className="text-xs text-fg-subtle">· {t(e.hint)}</span></span>
          {effort?.value === e.id && <Check className="size-4 text-brand" />}
        </button>
      ))}
      {effortFailed && <p role="alert" className="px-2 py-1 text-xs text-danger">{t('chat.model.effortLoadError')}</p>}
      {error && <p role="alert" className="px-2 py-1 text-xs text-danger">{error}</p>}
      <div className="my-1 h-px bg-border" />
      <button type="button" onClick={() => { onDone(); go('engine'); }} className="flex h-row items-center rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg">{t('chat.model.moreInEngine')}</button>
    </div>
  );
}

/** C3: one list for model + effort. Popover on desktop, bottom sheet on mobile. */
export function ModelPicker({ project = null, className }: { project?: Project | null; className?: string }) {
  const t = useT();
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  const name = project && project.routing === 'manual' && project.model ? modelDisplayName(project.model) : t('chat.model.auto');
  const effort = project?.reasoningEffort === 'low' ? t('chat.model.effort.low') : project?.reasoningEffort === 'high' ? t('chat.model.effort.high') : '';
  const trigger = (
    <button
      type="button"
      aria-label={effort ? t('chat.model.ariaEffort', { name, effort }) : t('chat.model.aria', { name })}
      className={cn('inline-flex h-8 min-w-0 items-center gap-1 rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg', className)}
    >
      <span className="truncate">{name}</span>
      {effort && <span className="text-fg-subtle">{effort}</span>}
      <ChevronDown className="size-3.5 shrink-0" />
    </button>
  );
  const list = <PickerList project={project} onDone={() => setOpen(false)} />;
  if (isMobile) {
    return (
      <Drawer open={open} onOpenChange={setOpen}>
        <DrawerTrigger asChild>{trigger}</DrawerTrigger>
        <DrawerContent>
          <DrawerTitle>{t('chat.model.title')}</DrawerTitle>
          <DrawerDescription>{t('chat.model.drawerHint')}</DrawerDescription>
          <div className="overflow-y-auto px-2 pb-4">{open && list}</div>
        </DrawerContent>
      </Drawer>
    );
  }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{trigger}</PopoverTrigger>
      <PopoverContent align="end" className="w-80">{open && list}</PopoverContent>
    </Popover>
  );
}
