import { useEffect, useState } from 'react';
import { Check, ChevronDown } from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile } from '../lib/use-mobile';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from './ui/drawer';
import { apiFetch, fetchInstalledModels, fetchReasoningSettings, saveProjectConfig } from '../../api';
import { invalidateReasoningSettings } from '../../model-reads';
import { chatGenerationModels } from '../../model-kind';
import { modelDisplayName } from '../../model-display-name';
import type { InstalledModel, Project } from '../../types';
import { useWorkspace } from '../data/workspace';
import { go } from '../shell/routes';

// Phase 2: the real model list (GET /api/models/installed, chat models only) and effort.
// A project chat picks its project's model and effort (POST /api/projects/:id/config, the legacy
// model popup's save). A free chat follows the account's routing default and the deployment's
// effort default (Settings → Engine), so its list says what will answer instead of offering a
// choice the server would ignore.

const EFFORTS = [
  { id: 'default', label: 'Auto', hint: 'The model decides' },
  { id: 'low', label: 'Low', hint: 'Quick answers' },
  { id: 'high', label: 'High', hint: 'Thinks longer' },
] as const;
type Effort = (typeof EFFORTS)[number]['id'];

export function useChatModels() {
  const [models, setModels] = useState<InstalledModel[] | null>(null);
  useEffect(() => {
    let live = true;
    fetchInstalledModels().then((rows) => { if (live) setModels(chatGenerationModels(rows.filter((m) => !m.system && !m.failed && !m.missingFile)) ?? []); }).catch(() => { if (live) setModels([]); });
    return () => { live = false; };
  }, []);
  return models;
}

function PickerList({ project, onDone }: { project: Project | null; onDone: () => void }) {
  const models = useChatModels();
  const { refresh } = useWorkspace();
  const [effort, setEffort] = useState<{ value: Effort; admin: boolean } | null>(null);
  const [error, setError] = useState('');
  useEffect(() => {
    let live = true;
    fetchReasoningSettings(project?.id ?? null).then((s) => {
      if (!live) return;
      const value = (project ? project.reasoningEffort ?? 'default' : s.default) as Effort;
      setEffort({ value: EFFORTS.some((e) => e.id === value) ? value : 'default', admin: s.admin });
    }).catch(() => undefined);
    return () => { live = false; };
  }, [project]);
  const auto = !project || project.routing !== 'manual';

  const pickModel = async (model: string | null) => {
    if (!project) return;
    setError('');
    try {
      await saveProjectConfig(project.id, model ? { routing: 'manual', model } : { routing: 'auto' });
      await refresh();
      onDone();
    } catch (e) { setError(e instanceof Error ? e.message : 'Could not change the model.'); }
  };
  const pickEffort = async (value: Effort) => {
    setError('');
    try {
      if (project) { await saveProjectConfig(project.id, { reasoningEffort: value === 'default' ? null : value }); await refresh(); }
      else {
        const r = await apiFetch('/api/reasoning-settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ default: value }) });
        if (!r.ok) throw new Error('Only an administrator can change the default effort.');
      }
      invalidateReasoningSettings();
      setEffort((e) => (e ? { ...e, value } : e));
      onDone();
    } catch (e) { setError(e instanceof Error ? e.message : 'Could not change the effort.'); }
  };
  const canEffort = !!project || !!effort?.admin;

  return (
    <div className="flex flex-col">
      {!project && <p className="px-2 pt-1 pb-2 text-xs text-fg-subtle">Free chats use your routing default. Choose a model inside a project.</p>}
      <button type="button" disabled={!project} onClick={() => void pickModel(null)} className="flex items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-hover disabled:hover:bg-transparent">
        <span className="flex-1">
          <span className="block text-sm text-fg">Auto</span>
          <span className="block text-xs text-fg-subtle">Fast or Smart, picked per message</span>
        </span>
        {auto && <Check className="mt-0.5 size-4 text-brand" />}
      </button>
      {models === null && <span className="px-2 py-2 text-xs text-fg-subtle">Loading models…</span>}
      {models?.map((m) => (
        <button key={m.name} type="button" disabled={!project} onClick={() => void pickModel(m.name)} className="flex items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-hover disabled:hover:bg-transparent">
          <span className="min-w-0 flex-1">
            <span className="block truncate text-sm text-fg">{modelDisplayName(m.name)}</span>
            <span className="block text-xs text-fg-subtle">{[m.loaded ? 'Loaded' : null, m.sizeGB ? `${m.sizeGB.toFixed(1)} GB` : null, m.maxContext ? `${Math.round(m.maxContext / 1024)}K context` : null].filter(Boolean).join(' · ') || 'Installed'}</span>
          </span>
          {!auto && project?.model === m.name && <Check className="mt-0.5 size-4 text-brand" />}
        </button>
      ))}
      <div className="my-1 h-px bg-border" />
      <div className="px-2 pt-1 pb-1 text-xs text-fg-subtle">Effort{!project ? ' (default for every chat)' : ''}</div>
      {EFFORTS.map((e) => (
        <button key={e.id} type="button" disabled={!canEffort} onClick={() => void pickEffort(e.id)} className="flex h-row items-center gap-2 rounded-md px-2 text-left text-sm hover:bg-hover disabled:text-fg-subtle disabled:hover:bg-transparent">
          <span className="flex-1">{e.label} <span className="text-xs text-fg-subtle">· {e.hint}</span></span>
          {effort?.value === e.id && <Check className="size-4 text-brand" />}
        </button>
      ))}
      {error && <p role="alert" className="px-2 py-1 text-xs text-danger">{error}</p>}
      <div className="my-1 h-px bg-border" />
      <button type="button" onClick={() => { onDone(); go('engine'); }} className="flex h-row items-center rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg">More models in Engine…</button>
    </div>
  );
}

/** C3: one list for model + effort. Popover on desktop, bottom sheet on mobile. */
export function ModelPicker({ project = null, className }: { project?: Project | null; className?: string }) {
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  const name = project && project.routing === 'manual' && project.model ? modelDisplayName(project.model) : 'Auto';
  const effort = project?.reasoningEffort === 'low' ? 'Low' : project?.reasoningEffort === 'high' ? 'High' : '';
  const trigger = (
    <button
      type="button"
      aria-label={`Model ${name}${effort ? `, effort ${effort}` : ''}`}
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
          <DrawerTitle>Model</DrawerTitle>
          <DrawerDescription>Choose a model and effort</DrawerDescription>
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
