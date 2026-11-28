import { useState, type ReactNode } from 'react';
import {
  Bot, BookOpen, ChevronRight, Cpu, FolderKanban, MessageCircle, PanelLeftClose, PanelLeftOpen,
  Plus, Search, Settings, type LucideIcon,
} from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { ScrollArea } from '../components/ui/scroll-area';
import { Tooltip, TooltipContent, TooltipTrigger } from '../components/ui/tooltip';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '../components/ui/collapsible';
import { NEEDS_YOU, PINNED_PROJECTS, RECENT_CHATS } from '../data/mock';
import { go, type Surface } from './routes';

export const SURFACE_META: Record<Surface, { label: string; icon: LucideIcon }> = {
  chat: { label: 'Chat', icon: MessageCircle },
  agents: { label: 'Agents', icon: Bot },
  projects: { label: 'Projects', icon: FolderKanban },
  diary: { label: 'Diary', icon: BookOpen },
  engine: { label: 'Engine', icon: Cpu },
};

const ORDER: Surface[] = ['chat', 'agents', 'projects', 'diary', 'engine'];

function RailRow({
  icon: Icon, label, active, collapsed, onClick, trailing,
}: { icon: LucideIcon; label: string; active?: boolean; collapsed: boolean; onClick?: () => void; trailing?: ReactNode }) {
  const row = (
    <button
      type="button"
      onClick={onClick}
      aria-current={active ? 'page' : undefined}
      className={cn(
        'group flex h-row w-full items-center gap-2 rounded-md px-2 text-sm text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg',
        active && 'bg-selected font-medium text-fg',
        collapsed && 'justify-center px-0',
      )}
    >
      <Icon className="size-4 shrink-0" strokeWidth={1.75} />
      {!collapsed && <span className="flex-1 truncate text-left">{label}</span>}
      {!collapsed && trailing}
    </button>
  );
  if (!collapsed) return row;
  return (
    <Tooltip>
      <TooltipTrigger asChild>{row}</TooltipTrigger>
      <TooltipContent side="right">{label}</TooltipContent>
    </Tooltip>
  );
}

export function RailNav({ surface, collapsed, onNavigate }: { surface: Surface; collapsed: boolean; onNavigate?: () => void }) {
  const nav = (s: Surface) => { go(s); onNavigate?.(); };
  return (
    <div className="flex flex-col gap-0.5">
      <RailRow icon={Plus} label="New chat" collapsed={collapsed} onClick={() => nav('chat')} />
      {ORDER.map((s) => (
        <RailRow
          key={s}
          icon={SURFACE_META[s].icon}
          label={SURFACE_META[s].label}
          collapsed={collapsed}
          active={surface === s}
          onClick={() => nav(s)}
          trailing={
            s === 'agents' ? <span className="rounded-sm bg-selected px-1.5 text-xs text-fg">{NEEDS_YOU.length}</span>
            : s === 'engine' ? <span aria-label="GPU busy" className="size-1.5 rounded-full bg-success" />
            : null
          }
        />
      ))}
    </div>
  );
}

export function RailLists({ onNavigate }: { onNavigate?: () => void }) {
  const [recentsOpen, setRecentsOpen] = useState(true);
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-0.5">
        <div className="px-2 pb-1 text-xs text-fg-subtle">Pinned</div>
        {PINNED_PROJECTS.map((p) => (
          <div key={p.id} className="flex flex-col">
            <button
              type="button"
              onClick={() => { go('projects'); onNavigate?.(); }}
              className="group flex h-row items-center gap-2 rounded-md px-2 text-sm text-fg hover:bg-hover"
            >
              <span aria-hidden className="size-2 rounded-sm bg-brand" />
              <span className="flex-1 truncate text-left">{p.name}</span>
              <Plus className="size-3.5 text-fg-subtle opacity-0 transition-opacity duration-fast group-hover:opacity-100" />
            </button>
            {p.chats.map((c) => (
              <button key={c} type="button" className="flex h-row items-center rounded-md pr-2 pl-6 text-sm text-fg-muted hover:bg-hover hover:text-fg">
                <span className="truncate">{c}</span>
              </button>
            ))}
          </div>
        ))}
      </div>
      <Collapsible open={recentsOpen} onOpenChange={setRecentsOpen}>
        <CollapsibleTrigger className="flex items-center gap-1 px-2 pb-1 text-xs text-fg-subtle hover:text-fg">
          Recents
          <ChevronRight className={cn('size-3 transition-transform duration-fast', recentsOpen && 'rotate-90')} />
        </CollapsibleTrigger>
        <CollapsibleContent className="flex flex-col gap-0.5">
          {RECENT_CHATS.map((c) => (
            <button
              key={c.id}
              type="button"
              onClick={() => { go('chat'); onNavigate?.(); }}
              className="group flex h-row items-center gap-2 rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg"
            >
              <span className="flex-1 truncate text-left">{c.title}</span>
              <span className="text-xs text-fg-subtle">{c.when}</span>
            </button>
          ))}
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}

export function AccountRow({ collapsed, onSettings }: { collapsed: boolean; onSettings: () => void }) {
  return (
    <div className={cn('flex items-center gap-2', collapsed && 'flex-col')}>
      <span aria-hidden className="flex size-7 shrink-0 items-center justify-center rounded-full bg-selected text-xs font-medium">S</span>
      {!collapsed && <span className="flex-1 truncate text-sm">Sebastian</span>}
      <Button variant="ghost" size="icon-sm" aria-label="Settings" onClick={onSettings}>
        <Settings strokeWidth={1.75} />
      </Button>
    </div>
  );
}

export function Rail({
  surface, collapsed, onToggle, onSettings,
}: { surface: Surface; collapsed: boolean; onToggle: () => void; onSettings: () => void }) {
  return (
    <nav
      aria-label="Main"
      className={cn(
        'flex h-full shrink-0 flex-col border-r border-border bg-surface transition-width duration-sheet ease-snap',
        collapsed ? 'w-rail-collapsed' : 'w-rail',
      )}
    >
      <div className={cn('flex h-topbar shrink-0 items-center gap-2 px-3', collapsed && 'justify-center px-0')}>
        {!collapsed && (
          <>
            <span aria-hidden className="flex size-6 items-center justify-center rounded-md bg-brand text-xs font-heading text-brand-fg">N</span>
            <span className="flex-1 text-sm font-medium">Noevia</span>
            <Button variant="ghost" size="icon-sm" aria-label="Search"><Search strokeWidth={1.75} /></Button>
          </>
        )}
        <Button variant="ghost" size="icon-sm" aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} onClick={onToggle}>
          {collapsed ? <PanelLeftOpen strokeWidth={1.75} /> : <PanelLeftClose strokeWidth={1.75} />}
        </Button>
      </div>
      <div className="px-2 pb-3"><RailNav surface={surface} collapsed={collapsed} /></div>
      <ScrollArea className="flex-1 px-2">
        {!collapsed && <RailLists />}
      </ScrollArea>
      <div className="border-t border-border p-2"><AccountRow collapsed={collapsed} onSettings={onSettings} /></div>
    </nav>
  );
}
