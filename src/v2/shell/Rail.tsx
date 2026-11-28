import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Archive, ArchiveRestore, ArrowLeft, Bot, BookOpen, Check, Clock, Cpu, Download, FolderInput, FolderKanban, ListFilter,
  MessageCircle, MoreHorizontal, PanelLeftClose, PanelLeftOpen, Pencil, Pin, PinOff, Plus, Search, Server, Settings,
  Sparkles, SquarePen, Sun, Trash2, UtensilsCrossed, type LucideIcon,
} from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { ScrollArea } from '../components/ui/scroll-area';
import { Tooltip, TooltipContent, TooltipTrigger } from '../components/ui/tooltip';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuSeparator, DropdownMenuTrigger } from '../components/ui/dropdown-menu';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { downloadText, slug } from '../lib/download';
import { NEEDS_YOU_COUNT, PINNED_PROJECTS, RECENT_CHATS, type ChatSummary } from '../data/mock';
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

type Nav = (s: Surface, sub?: string) => void;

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

/**
 * Gemini-style compact top actions: start something, see what's scheduled, read today's brief.
 * The brief is the always-on agent's briefing in Agents → Feed; Diary stays a personal journal and
 * nothing here links to it.
 */
const TOP_ACTIONS: { id: string; label: string; icon: LucideIcon; to: Surface; sub?: string }[] = [
  { id: 'new', label: 'New chat', icon: SquarePen, to: 'chat' },
  { id: 'scheduled', label: 'Scheduled', icon: Clock, to: 'agents', sub: 'tasks' },
  { id: 'brief', label: 'Daily brief', icon: Sun, to: 'agents', sub: 'feed' },
];

function QuickActions({ collapsed, nav }: { collapsed: boolean; nav: Nav }) {
  return (
    <section aria-label="Quick actions" className="flex flex-col gap-0.5">
      {TOP_ACTIONS.map((a) => (
        <RailRow key={a.id} icon={a.icon} label={a.label} collapsed={collapsed} onClick={() => nav(a.to, a.sub)} />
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
            s === 'agents' ? <span className="rounded-sm bg-selected px-1.5 text-xs text-fg">{NEEDS_YOU_COUNT}</span>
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

/** The rail header's Search button asks the chat list to open its filter (it may be in a drawer). */
export const RAIL_SEARCH_EVENT = 'noevia:rail-search';

type ChatRow = ChatSummary & { pinned?: boolean; archived?: boolean };

function ChatRowMenu({
  chat, onPin, onRename, onMove, onExport, onArchive, onDelete,
}: {
  chat: ChatRow; onPin: () => void; onRename: () => void; onMove: (project: string) => void;
  onExport: () => void; onArchive: () => void; onDelete: () => void;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={`${chat.title} actions`}
          className="flex size-6 shrink-0 items-center justify-center rounded-sm text-fg-subtle opacity-0 transition-opacity duration-fast group-hover:opacity-100 hover:bg-hover hover:text-fg focus-visible:opacity-100 data-[state=open]:opacity-100"
        >
          <MoreHorizontal className="size-3.5" strokeWidth={1.75} />
        </button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" side="right">
        <DropdownMenuItem onSelect={onPin}>{chat.pinned ? <PinOff /> : <Pin />} {chat.pinned ? 'Unpin' : 'Pin'}</DropdownMenuItem>
        <DropdownMenuItem onSelect={onRename}><Pencil /> Rename</DropdownMenuItem>
        <DropdownMenuItem onSelect={onExport}><Download /> Export as Markdown</DropdownMenuItem>
        <DropdownMenuSeparator />
        <DropdownMenuLabel>Move to project</DropdownMenuLabel>
        {PINNED_PROJECTS.map((p) => (
          <DropdownMenuItem key={p.id} onSelect={() => onMove(p.name)}>
            <FolderInput /> {p.name}{chat.project === p.name && <Check className="ml-auto text-brand" />}
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={onArchive}>{chat.archived ? <ArchiveRestore /> : <Archive />} {chat.archived ? 'Unarchive' : 'Archive'}</DropdownMenuItem>
        <DropdownMenuItem onSelect={onDelete} className="text-danger"><Trash2 /> Delete</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function RecentsList({ nav }: { nav: (s: Surface) => void }) {
  const [activeOnly, setActiveOnly] = useState(false);
  const [showArchived, setShowArchived] = useState(false);
  const [rows, setRows] = useState<ChatRow[]>(RECENT_CHATS);
  const [query, setQuery] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<ChatRow | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const open = () => { setQuery((q) => q ?? ''); window.setTimeout(() => searchRef.current?.focus(), 0); };
    window.addEventListener(RAIL_SEARCH_EVENT, open);
    return () => window.removeEventListener(RAIL_SEARCH_EVENT, open);
  }, []);

  const patch = (id: string, p: Partial<ChatRow>) => setRows((rs) => rs.map((r) => (r.id === id ? { ...r, ...p } : r)));
  const q = query?.trim().toLowerCase() ?? '';
  const visible = rows
    .filter((c) => !!c.archived === showArchived)
    .filter((c) => !activeOnly || c.active)
    .filter((c) => !q || c.title.toLowerCase().includes(q) || c.project?.toLowerCase().includes(q));
  const pinned = visible.filter((c) => c.pinned);
  const rest = visible.filter((c) => !c.pinned);
  const archivedCount = rows.filter((c) => c.archived).length;

  const row = (c: ChatRow) => (
    <div key={c.id} className={cn(LIST_ROW, 'pr-1 text-fg-muted')}>
      {renaming === c.id ? (
        <input
          autoFocus
          defaultValue={c.title}
          aria-label="Chat name"
          className="h-6 min-w-0 flex-1 rounded-sm border border-border-strong bg-bg px-1.5 text-sm text-fg outline-none"
          onBlur={(e) => { patch(c.id, { title: e.currentTarget.value.trim() || c.title }); setRenaming(null); }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.currentTarget.blur();
            if (e.key === 'Escape') setRenaming(null);
          }}
        />
      ) : (
        <button type="button" onClick={() => nav('chat')} className="flex h-full min-w-0 flex-1 items-center gap-2 text-left">
          {c.pinned && <Pin className="size-3 shrink-0 text-fg-subtle" strokeWidth={1.75} aria-label="Pinned" />}
          <span className="flex-1 truncate">{c.title}</span>
          {c.active
            ? <span role="img" aria-label="New activity" className="size-1.5 shrink-0 rounded-full bg-brand" />
            : <span className="shrink-0 text-xs text-fg-subtle group-hover:hidden">{c.when}</span>}
        </button>
      )}
      <ChatRowMenu
        chat={c}
        onPin={() => patch(c.id, { pinned: !c.pinned })}
        onRename={() => setRenaming(c.id)}
        onMove={(project) => patch(c.id, { project })}
        onExport={() => downloadText(`${slug(c.title)}.md`, `# ${c.title}\n\n_Exported from Noevia${c.project ? ` · ${c.project}` : ''}_\n`)}
        onArchive={() => patch(c.id, { archived: !c.archived, pinned: false })}
        onDelete={() => setConfirmDelete(c)}
      />
    </div>
  );

  return (
    <section aria-label="All chats" className="flex flex-col gap-0.5">
      <SectionLabel
        trailing={
          <span className="flex items-center gap-0.5">
            <Tooltip>
              <TooltipTrigger asChild>
                <button
                  type="button"
                  aria-label="Search chats"
                  aria-pressed={query !== null}
                  onClick={() => { setQuery(query === null ? '' : null); window.setTimeout(() => searchRef.current?.focus(), 0); }}
                  className={cn('flex size-6 items-center justify-center rounded-sm text-fg-subtle hover:bg-hover hover:text-fg', query !== null && 'bg-selected text-fg')}
                >
                  <Search className="size-3.5" strokeWidth={1.75} />
                </button>
              </TooltipTrigger>
              <TooltipContent side="right">Search chats</TooltipContent>
            </Tooltip>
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
          </span>
        }
      >
        {showArchived ? 'Archived' : 'All'}
      </SectionLabel>
      {query !== null && (
        <label className="mx-1 mb-1 flex h-8 items-center gap-2 rounded-md border border-border bg-bg px-2 focus-within:border-brand">
          <Search className="size-3.5 shrink-0 text-fg-subtle" strokeWidth={1.75} />
          <input
            ref={searchRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => { if (e.key === 'Escape') setQuery(null); }}
            placeholder="Search chats"
            aria-label="Search chats by title or project"
            className="min-w-0 flex-1 bg-transparent text-sm text-fg outline-none placeholder:text-fg-subtle"
          />
        </label>
      )}
      {pinned.length > 0 && <span className="px-2 pt-1 text-xs text-fg-subtle">Pinned</span>}
      {pinned.map(row)}
      {pinned.length > 0 && rest.length > 0 && <span className="px-2 pt-1 text-xs text-fg-subtle">Recent</span>}
      {rest.map(row)}
      {visible.length === 0 && (
        <span className="px-2 py-1.5 text-xs text-fg-subtle">{q ? `No chats match “${query}”` : showArchived ? 'Nothing archived' : 'No chats yet'}</span>
      )}
      <button type="button" onClick={() => setShowArchived(!showArchived)} className={cn(LIST_ROW, 'text-xs text-fg-subtle')}>
        {showArchived ? <ArrowLeft className="size-3.5" strokeWidth={1.75} /> : <Archive className="size-3.5" strokeWidth={1.75} />}
        <span className="flex-1 truncate text-left">{showArchived ? 'Back to chats' : `Archived chats${archivedCount ? ` · ${archivedCount}` : ''}`}</span>
      </button>
      <AlertDialog open={confirmDelete !== null} onOpenChange={(o) => { if (!o) setConfirmDelete(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete “{confirmDelete?.title}”?</AlertDialogTitle>
            <AlertDialogDescription>The chat and its replies are removed. Archive it instead to keep it out of the list.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => { const id = confirmDelete?.id; setRows((rs) => rs.filter((r) => r.id !== id)); setConfirmDelete(null); }}>Delete</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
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
  const nav: Nav = (s, sub) => { go(s, sub); onNavigate?.(); };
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
            <Button variant="ghost" size="icon-sm" aria-label="Search chats" onClick={() => window.dispatchEvent(new Event(RAIL_SEARCH_EVENT))}><Search strokeWidth={1.75} /></Button>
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
