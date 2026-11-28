import { useState, type ReactNode } from 'react';
import {
  Bot, BookOpen, Clock, Cpu, FolderKanban, ListFilter, MessageCircle, PanelLeftClose, PanelLeftOpen,
  Plus, Search, Server, Settings, Sparkles, SquarePen, Sun, UtensilsCrossed, type LucideIcon,
} from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { ScrollArea } from '../components/ui/scroll-area';
import { Tooltip, TooltipContent, TooltipTrigger } from '../components/ui/tooltip';
import { NEEDS_YOU, PINNED_PROJECTS, RECENT_CHATS } from '../data/mock';
import { go, type Surface } from './routes';
import { NoeviaMark } from '../components/NoeviaMark';
import { visibleRailSections, type RailEntry } from './layout-model';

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

/** Gemini-style compact top actions: start something, see what's scheduled, read today's brief. */
const TOP_ACTIONS: { id: string; label: string; icon: LucideIcon; to: Surface }[] = [
  { id: 'new', label: 'New chat', icon: SquarePen, to: 'chat' },
  { id: 'scheduled', label: 'Scheduled', icon: Clock, to: 'agents' },
  { id: 'brief', label: 'Daily brief', icon: Sun, to: 'diary' },
];

function QuickActions({ collapsed, nav }: { collapsed: boolean; nav: (s: Surface) => void }) {
  return (
    <section aria-label="Quick actions" className="flex flex-col gap-0.5">
      {TOP_ACTIONS.map((a) => (
        <RailRow key={a.id} icon={a.icon} label={a.label} collapsed={collapsed} onClick={() => nav(a.to)} />
      ))}
    </section>
  );
}

function Surfaces({ surface, collapsed, nav }: { surface: Surface; collapsed: boolean; nav: (s: Surface) => void }) {
  return (
    <section aria-label="Surfaces" className="flex flex-col gap-0.5">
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
    </section>
  );
}

const PROJECT_ICON: Record<(typeof PINNED_PROJECTS)[number]['icon'], LucideIcon> = {
  server: Server,
  sparkles: Sparkles,
  utensils: UtensilsCrossed,
};

function SectionLabel({ children, trailing }: { children: ReactNode; trailing?: ReactNode }) {
  return (
    <div className="flex h-7 items-center justify-between pr-1 pl-2 text-xs text-fg-subtle">
      <span>{children}</span>
      {trailing}
    </div>
  );
}

const LIST_ROW = 'group flex h-row w-full min-w-0 items-center gap-2 rounded-md px-2 text-sm transition-colors duration-instant hover:bg-hover hover:text-fg';

function ProjectsList({ nav }: { nav: (s: Surface) => void }) {
  return (
    <section aria-label="Projects" className="flex flex-col gap-0.5">
      <SectionLabel>Projects</SectionLabel>
      <button type="button" onClick={() => nav('projects')} className={cn(LIST_ROW, 'text-fg-muted')}>
        <Plus className="size-4 shrink-0" strokeWidth={1.75} />
        <span className="flex-1 truncate text-left">New project</span>
      </button>
      {PINNED_PROJECTS.map((p) => {
        const Icon = PROJECT_ICON[p.icon];
        return (
          <button key={p.id} type="button" onClick={() => nav('projects')} className={cn(LIST_ROW, 'text-fg')}>
            <Icon className="size-4 shrink-0 text-brand" strokeWidth={1.75} />
            <span className="flex-1 truncate text-left">{p.name}</span>
          </button>
        );
      })}
    </section>
  );
}

function RecentsList({ nav }: { nav: (s: Surface) => void }) {
  const [activeOnly, setActiveOnly] = useState(false);
  const chats = activeOnly ? RECENT_CHATS.filter((c) => c.active) : RECENT_CHATS;
  return (
    <section aria-label="All chats" className="flex flex-col gap-0.5">
      <SectionLabel
        trailing={
          <Tooltip>
            <TooltipTrigger asChild>
              <button
                type="button"
                aria-label={activeOnly ? 'Show all chats' : 'Show only chats with activity'}
                aria-pressed={activeOnly}
                onClick={() => setActiveOnly(!activeOnly)}
                className={cn('flex size-6 items-center justify-center rounded-sm text-fg-subtle hover:bg-hover hover:text-fg', activeOnly && 'bg-selected text-fg')}
              >
                <ListFilter className="size-3.5" strokeWidth={1.75} />
              </button>
            </TooltipTrigger>
            <TooltipContent side="right">{activeOnly ? 'Show all' : 'Only active'}</TooltipContent>
          </Tooltip>
        }
      >
        All
      </SectionLabel>
      {chats.map((c) => (
        <button key={c.id} type="button" onClick={() => nav('chat')} className={cn(LIST_ROW, 'text-fg-muted')}>
          <span className="flex-1 truncate text-left">{c.title}</span>
          {c.active
            ? <span role="img" aria-label="New activity" className="size-1.5 shrink-0 rounded-full bg-brand" />
            : <span className="shrink-0 text-xs text-fg-subtle opacity-0 transition-opacity duration-fast group-hover:opacity-100">{c.when}</span>}
        </button>
      ))}
    </section>
  );
}

/**
 * The rail's four sections in the order and visibility chosen in Settings → Layout. Collapsed rails
 * draw only the icon sections (quick actions, surfaces).
 */
export function RailSections({
  surface, collapsed, rail, onNavigate,
}: { surface: Surface; collapsed: boolean; rail: RailEntry[]; onNavigate?: () => void }) {
  const nav = (s: Surface) => { go(s); onNavigate?.(); };
  const ids = visibleRailSections(rail, collapsed);
  return (
    <div className="flex flex-col gap-3 pb-3">
      {ids.map((id) => {
        switch (id) {
          case 'quick': return <QuickActions key={id} collapsed={collapsed} nav={nav} />;
          case 'surfaces': return <Surfaces key={id} surface={surface} collapsed={collapsed} nav={nav} />;
          case 'projects': return <ProjectsList key={id} nav={nav} />;
          default: return <RecentsList key={id} nav={nav} />;
        }
      })}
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
  surface, collapsed, rail, onToggle, onSettings,
}: { surface: Surface; collapsed: boolean; rail: RailEntry[]; onToggle: () => void; onSettings: () => void }) {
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
            <NoeviaMark className="text-fg" />
            <span className="flex-1 text-base font-medium tracking-tight">Noevia</span>
            <Button variant="ghost" size="icon-sm" aria-label="Search"><Search strokeWidth={1.75} /></Button>
          </>
        )}
        <Button variant="ghost" size="icon-sm" aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} onClick={onToggle}>
          {collapsed ? <PanelLeftOpen strokeWidth={1.75} /> : <PanelLeftClose strokeWidth={1.75} />}
        </Button>
      </div>
      <ScrollArea className="flex-1 px-2">
        <RailSections surface={surface} collapsed={collapsed} rail={rail} />
      </ScrollArea>
      <div className="border-t border-border p-2"><AccountRow collapsed={collapsed} onSettings={onSettings} /></div>
    </nav>
  );
}
