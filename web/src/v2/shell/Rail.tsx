import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Archive, ArchiveRestore, ArrowLeft, Bot, BookOpen, Clock, LogOut, Cpu, Download, FolderInput, FolderKanban, ListFilter,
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
import { useActiveTasks } from '../data/active-tasks';
import { useEngineStats } from '../data/engine-status';
import { useSession } from '../data/session';
import { shortAge, useWorkspace, type ChatRow } from '../data/workspace';
import { searchChatText } from '../../api';
import { downloadChatExport } from '../../chat-export';
import { archivePatch, restorePatch } from '../../chat-archive';
import { chatMoveTargets } from '../../chat-move';
import { switchUi } from '../../ui-choice';
import { go, useSubroute, useSurface, type Surface } from './routes';
import { NoeviaMark } from '../components/NoeviaMark';
import { visibleRailSections, type RailEntry } from './layout-model';
import { quickActionVisible, surfaceVisible, type QuickActionId } from '../lib/unfinished-model';
import { useNavFacts } from './nav-facts';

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
      aria-label={collapsed ? label : undefined}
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
const TOP_ACTIONS: { id: QuickActionId; label: string; icon: LucideIcon; to: Surface; sub?: string }[] = [
  { id: 'new', label: 'New chat', icon: SquarePen, to: 'chat' },
  { id: 'scheduled', label: 'Scheduled', icon: Clock, to: 'agents', sub: 'tasks' },
  { id: 'brief', label: 'Daily brief', icon: Sun, to: 'agents', sub: 'feed' },
];

function QuickActions({ collapsed, nav }: { collapsed: boolean; nav: Nav }) {
  const facts = useNavFacts();
  return (
    <section aria-label="Quick actions" className="flex flex-col gap-0.5">
      {TOP_ACTIONS.filter((a) => quickActionVisible(a.id, facts)).map((a) => (
        <RailRow key={a.id} icon={a.icon} label={a.label} collapsed={collapsed} onClick={() => nav(a.to, a.sub)} />
      ))}
    </section>
  );
}

function Surfaces({ surface, collapsed, nav, hideProjects, hideChat }: { surface: Surface; collapsed: boolean; nav: Nav; hideProjects: boolean; hideChat: boolean }) {
  const { needsYou } = useActiveTasks();
  const stats = useEngineStats();
  const busy = !!stats?.up && (stats.gpuPercent ?? 0) >= 20;
  const facts = useNavFacts();
  return (
    <section aria-label="Surfaces" className="flex flex-col gap-0.5">
      {ORDER.filter((s) => !(hideProjects && s === 'projects') && !(hideChat && s === 'chat') && surfaceVisible(s, facts)).map((s) => (
        <RailRow
          key={s}
          icon={SURFACE_META[s].icon}
          label={SURFACE_META[s].label}
          collapsed={collapsed}
          active={surface === s}
          onClick={() => nav(s)}
          trailing={
            s === 'agents' ? needsYou > 0 ? <span aria-label={`${needsYou} waiting for you`} className="rounded-sm bg-selected px-1.5 text-xs text-fg">{needsYou}</span> : null
            : s === 'engine' ? (stats ? <span aria-label={stats.up === false ? 'Engine down' : busy ? 'GPU busy' : 'Engine idle'} className={cn('size-1.5 rounded-full', stats.up === false ? 'bg-danger' : busy ? 'bg-success' : 'border border-fg-subtle')} /> : null)
            : null
          }
        />
      ))}
    </section>
  );
}

const PROJECT_ICON: Record<string, LucideIcon> = { server: Server, sparkles: Sparkles, utensils: UtensilsCrossed };

function SectionLabel({ children, trailing }: { children: ReactNode; trailing?: ReactNode }) {
  return (
    <div className="flex h-7 items-center justify-between pr-1 pl-2 text-xs text-fg-subtle">
      <span>{children}</span>
      {trailing}
    </div>
  );
}

const LIST_ROW = 'group flex h-row w-full min-w-0 items-center gap-2 rounded-md px-2 text-sm transition-colors duration-instant hover:bg-hover hover:text-fg';

/** The one Projects entry in the rail: its heading opens the Projects surface, the rows are the person's projects. */
function ProjectsList({ nav, active }: { nav: Nav; active: boolean }) {
  const { projects } = useWorkspace();
  const shown = projects.filter((p) => !p.archived).sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned)).slice(0, 8);
  return (
    <section aria-label="Projects" className="flex flex-col gap-0.5">
      <div className="flex items-center gap-0.5">
        <button type="button" onClick={() => nav('projects')} aria-current={active ? 'page' : undefined} className={cn(LIST_ROW, 'flex-1 text-fg-muted', active && 'bg-selected font-medium text-fg')}>
          <FolderKanban className="size-4 shrink-0" strokeWidth={1.75} />
          <span className="flex-1 truncate text-left">Projects</span>
        </button>
        <Button variant="ghost" size="icon-sm" aria-label="New project" onClick={() => go('projects', 'new')}><Plus strokeWidth={1.75} /></Button>
      </div>
      {shown.map((p) => {
        const Icon = PROJECT_ICON[p.icon ?? ''] ?? FolderKanban;
        return (
          <button key={p.id} type="button" onClick={() => nav('projects', p.id)} className={cn(LIST_ROW, 'pl-4 text-fg')}>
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

function ChatRowMenu({
  chat, onPin, onRename, onMove, onExport, onArchive, onDelete,
}: {
  chat: ChatRow; onPin: () => void; onRename: () => void; onMove: (projectId: string | null) => void;
  onExport: () => void; onArchive: () => void; onDelete: () => void;
}) {
  const { projects } = useWorkspace();
  const targets = chatMoveTargets(projects, chat);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <button
          type="button"
          aria-label={`${chat.title} actions`}
          title="More actions"
          className="flex size-6 shrink-0 items-center justify-center rounded-sm text-fg-subtle opacity-0 transition-opacity duration-fast group-hover:opacity-100 hover:bg-hover hover:text-fg focus-visible:opacity-100 data-[state=open]:opacity-100 [@media(hover:none)]:opacity-100 max-md:opacity-100"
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
        {targets.map((p) => (
          <DropdownMenuItem key={p.id} onSelect={() => onMove(p.id)}>
            <FolderInput /> {p.name}
          </DropdownMenuItem>
        ))}
        {chat.projectId && <DropdownMenuItem onSelect={() => onMove(null)}><ArrowLeft /> Remove from project</DropdownMenuItem>}
        {targets.length === 0 && !chat.projectId && <DropdownMenuItem disabled>No projects yet</DropdownMenuItem>}
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={onArchive}>{chat.archived ? <ArchiveRestore /> : <Archive />} {chat.archived ? 'Unarchive' : 'Archive'}</DropdownMenuItem>
        <DropdownMenuItem onSelect={onDelete} className="text-danger"><Trash2 /> Delete</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function RecentsList({ onOpen }: { onOpen: (id: string) => void }) {
  const { chats: rows, projects, loaded, error, patchChat, deleteChat, moveChat } = useWorkspace();
  const surface = useSurface();
  const openId = useSubroute();
  const [activeOnly, setActiveOnly] = useState(false);
  const [showArchived, setShowArchived] = useState(false);
  const [query, setQuery] = useState<string | null>(null);
  const [textHits, setTextHits] = useState<Set<string>>(new Set());
  const [renaming, setRenaming] = useState<string | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<ChatRow | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const focusSearch = useRef(false);

  useEffect(() => {
    const open = () => { focusSearch.current = true; setQuery((q) => q ?? ''); if (searchRef.current) { searchRef.current.focus(); focusSearch.current = false; } };
    window.addEventListener(RAIL_SEARCH_EVENT, open);
    return () => window.removeEventListener(RAIL_SEARCH_EVENT, open);
  }, []);
  // The field mounts on the render after the event: focus it then, not on a timer that can fire first.
  useEffect(() => { if (query !== null && focusSearch.current) { searchRef.current?.focus(); focusSearch.current = false; } }, [query]);

  const patch = (c: ChatRow, p: Partial<ChatRow>) => { void patchChat(c, p).catch(() => undefined); };
  const q = query?.trim().toLowerCase() ?? '';
  // #1450 parity: titles match here, message text on the server (debounced).
  useEffect(() => {
    if (q.length < 2) { setTextHits(new Set()); return; }
    let live = true;
    const id = window.setTimeout(() => { searchChatText(q).then((r) => { if (live) setTextHits(new Set(r.chats)); }).catch(() => undefined); }, 250);
    return () => { live = false; window.clearTimeout(id); };
  }, [q]);
  const projectName = (c: ChatRow) => projects.find((p) => p.id === c.projectId)?.name;
  // "Active" = touched in the last day (the server keeps no unread state yet).
  const isActive = (c: ChatRow) => Date.now() - (c.updatedAt || 0) < 86400000;
  const visible = rows
    .filter((c) => !!c.archived === showArchived)
    .filter((c) => !activeOnly || isActive(c))
    .filter((c) => !q || c.title.toLowerCase().includes(q) || projectName(c)?.toLowerCase().includes(q) || textHits.has(c.id));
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
          onBlur={(e) => { const title = e.currentTarget.value.trim(); if (title && title !== c.title) patch(c, { title }); setRenaming(null); }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.currentTarget.blur();
            if (e.key === 'Escape') setRenaming(null);
          }}
        />
      ) : (
        <button type="button" onClick={() => onOpen(c.id)} aria-current={surface === 'chat' && openId === c.id ? 'page' : undefined} className="flex h-full min-w-0 flex-1 items-center gap-2 text-left">
          {c.pinned && <Pin className="size-3 shrink-0 text-fg-subtle" strokeWidth={1.75} aria-label="Pinned" />}
          <span className={cn('flex-1 truncate', surface === 'chat' && openId === c.id && 'font-medium text-fg')}>{c.title || 'Untitled chat'}</span>
          <span className="shrink-0 text-xs text-fg-subtle group-hover:hidden">{shortAge(c.updatedAt)}</span>
        </button>
      )}
      <ChatRowMenu
        chat={c}
        onPin={() => patch(c, { pinned: !c.pinned })}
        onRename={() => setRenaming(c.id)}
        onMove={(projectId) => { void moveChat(c, projectId).catch(() => undefined); }}
        onExport={() => { void downloadChatExport(c.id).catch((e) => window.alert(e instanceof Error ? e.message : 'Export failed')); }}
        onArchive={() => patch(c, c.archived ? restorePatch() : archivePatch())}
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
            onKeyDown={(e) => { if (e.key === 'Escape') { setQuery(null); requestAnimationFrame(() => document.querySelector<HTMLElement>('[data-rail-search]')?.focus()); } }}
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
      {error && <span role="alert" className="px-2 py-1.5 text-xs text-danger">{error}</span>}
      {visible.length === 0 && (
        <span className="px-2 py-1.5 text-xs text-fg-subtle">{!loaded ? 'Loading chats…' : q ? `No chats match “${query}”` : showArchived ? 'Nothing archived' : 'No chats yet'}</span>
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
            <AlertDialogAction onClick={() => { const c = confirmDelete; setConfirmDelete(null); if (c) { void deleteChat(c).catch(() => undefined); if (openId === c.id) go('chat'); } }}>Delete</AlertDialogAction>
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
  const projectsShown = ids.includes('projects');
  // "New chat" and the "Chat" row went to the same place: the row stays only when Quick actions is switched off.
  const newChatShown = ids.includes('quick');
  return (
    <div className="flex flex-col gap-3 pb-3">
      {ids.map((id) => {
        switch (id) {
          case 'quick': return <QuickActions key={id} collapsed={collapsed} nav={nav} />;
          case 'surfaces': return <Surfaces key={id} surface={surface} collapsed={collapsed} nav={nav} hideProjects={projectsShown} hideChat={newChatShown} />;
          case 'projects': return <ProjectsList key={id} nav={nav} active={surface === 'projects'} />;
          default: return <RecentsList key={id} onOpen={(chatId) => nav('chat', chatId)} />;
        }
      })}
    </div>
  );
}

export function AccountRow({ collapsed, onSettings }: { collapsed: boolean; onSettings: () => void }) {
  const { user, signOut } = useSession();
  const name = user.displayName || user.username;
  return (
    <div className={cn('flex items-center gap-2', collapsed && 'flex-col')}>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button type="button" aria-label={`Account: ${name}`} className="flex min-w-0 flex-1 items-center gap-2 rounded-md text-left hover:bg-hover">
            <span aria-hidden className="flex size-7 shrink-0 items-center justify-center rounded-full bg-selected text-xs font-medium">{name.slice(0, 1).toUpperCase()}</span>
            {!collapsed && <span className="flex-1 truncate text-sm">{name}</span>}
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" side="top">
          <DropdownMenuLabel>{user.username}{user.role === 'admin' ? ' · admin' : ''}</DropdownMenuLabel>
          <DropdownMenuItem onSelect={onSettings}><Settings /> Settings</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => switchUi('classic')}><ArrowLeft /> Switch to the classic interface</DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem onSelect={() => void signOut()}><LogOut /> Sign out</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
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
        'flex h-full shrink-0 flex-col border-r border-border bg-surface print:hidden transition-width duration-sheet ease-snap',
        collapsed ? 'w-rail-collapsed' : 'w-rail',
      )}
    >
      <div className={cn('flex h-topbar shrink-0 items-center gap-2 px-3', collapsed && 'justify-center px-0')}>
        {!collapsed && (
          <>
            <NoeviaMark className="text-fg" />
            <span className="flex-1 text-base font-medium tracking-tight">Noevia</span>
            <Button variant="ghost" size="icon-sm" aria-label="Search chats" data-rail-search title="Search chats (⌘K)" onClick={() => window.dispatchEvent(new Event(RAIL_SEARCH_EVENT))}><Search strokeWidth={1.75} /></Button>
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
