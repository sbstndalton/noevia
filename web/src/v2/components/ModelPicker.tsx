import { useState } from 'react';
import { Check, ChevronDown, TriangleAlert } from 'lucide-react';
import { cn } from '../lib/utils';
import { usePref } from '../lib/persist';
import { useIsMobile } from '../lib/use-mobile';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from './ui/drawer';
import { EFFORTS, ENGINE_DEFAULT_MODEL, MODELS, type Effort } from '../data/mock';

/** Last-used model, per device for Phase 1; a first-time user gets the Engine default (§4.1). */
export function useLastModel() {
  const [model, setModel] = usePref<string>('lastModel', ENGINE_DEFAULT_MODEL);
  const [effort, setEffort] = usePref<Effort>('lastEffort', 'Medium');
  return { model, setModel, effort, setEffort };
}

function PickerList({
  model, effort, onModel, onEffort,
}: { model: string; effort: Effort; onModel: (id: string) => void; onEffort: (e: Effort) => void }) {
  return (
    <div className="flex flex-col">
      {MODELS.map((m) => (
        <button
          key={m.id}
          type="button"
          onClick={() => onModel(m.id)}
          className="flex items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-hover"
        >
          <span className="flex-1">
            <span className="block text-sm text-fg">{m.name}</span>
            <span className="block text-xs text-fg-subtle">{m.description}</span>
          </span>
          {model === m.id && <Check className="mt-0.5 size-4 text-brand" />}
        </button>
      ))}
      <div className="my-1 h-px bg-border" />
      <div className="px-2 pt-1 pb-1 text-xs text-fg-subtle">Effort</div>
      {EFFORTS.map((e) => (
        <button
          key={e.id}
          type="button"
          onClick={() => onEffort(e.id)}
          className="flex h-row items-center gap-2 rounded-md px-2 text-left text-sm hover:bg-hover"
        >
          <span className="flex-1">{e.id} <span className="text-xs text-fg-subtle">· {e.hint}</span></span>
          {e.id === 'Max' && <TriangleAlert className="size-3.5 text-warning" aria-label="Uses more of the GPU queue" />}
          {effort === e.id && <Check className="size-4 text-brand" />}
        </button>
      ))}
      <div className="my-1 h-px bg-border" />
      <button type="button" className="flex h-row items-center rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg">More models in Engine…</button>
    </div>
  );
}

/** C3: one list for model + effort. Popover on desktop, bottom sheet on mobile. */
export function ModelPicker({ className }: { className?: string }) {
  const isMobile = useIsMobile();
  const { model, setModel, effort, setEffort } = useLastModel();
  const [open, setOpen] = useState(false);
  const name = MODELS.find((m) => m.id === model)?.name ?? model;
  const trigger = (
    <button
      type="button"
      aria-label={`Model ${name}, effort ${effort}`}
      className={cn('inline-flex h-8 items-center gap-1 rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg', className)}
    >
      {name}
      <span className="text-fg-subtle">{effort}</span>
      <ChevronDown className="size-3.5" />
    </button>
  );
  const list = (
    <PickerList
      model={model}
      effort={effort}
      onModel={(id) => { setModel(id); setOpen(false); }}
      onEffort={(e) => { setEffort(e); setOpen(false); }}
    />
  );
  if (isMobile) {
    return (
      <Drawer open={open} onOpenChange={setOpen}>
        <DrawerTrigger asChild>{trigger}</DrawerTrigger>
        <DrawerContent>
          <DrawerTitle>Model</DrawerTitle>
          <DrawerDescription>Choose a model and effort</DrawerDescription>
          <div className="overflow-y-auto px-2 pb-4">{list}</div>
        </DrawerContent>
      </Drawer>
    );
  }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{trigger}</PopoverTrigger>
      <PopoverContent align="end" className="w-80">{list}</PopoverContent>
    </Popover>
  );
}
