import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import {
  Archive, ArrowLeft, ArrowUpRight, BarChart3, Braces, Columns3, Coffee, LayoutList, Minus, ScrollText, Waves, Calendar, Camera, Check, ChevronRight, Copy, Download, FileText, FolderOpen, Globe, Hand,
  KeyRound, Lock, Mail, Monitor, MoreHorizontal, Palette, Plug, Plus, RotateCw, Search, Server, Shield, ShieldCheck, ShieldOff,
  Sun, Terminal, TriangleAlert, Wrench, type LucideIcon,
} from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile } from '../lib/use-mobile';
import { Composer } from '../components/Composer';
import { StatusDot } from '../components/StatusDot';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Card, CardHeader, CardTitle } from '../components/ui/card';
import { Switch } from '../components/ui/switch';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../components/ui/select';
import { RadioGroup, RadioGroupItem } from '../components/ui/radio-group';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../components/ui/tabs';
import { Popover, PopoverContent, PopoverTrigger } from '../components/ui/popover';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from '../components/ui/drawer';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '../components/ui/collapsible';
import { Input } from '../components/ui/input';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '../components/ui/dropdown-menu';
import { NoeviaMark } from '../components/NoeviaMark';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { go, useSubroute } from '../shell/routes';
import { useShell } from '../shell/shell-context';
import { AGENT_MODES, type AgentMode } from '../shell/layout-model';
import { Progress } from '../components/ui/progress';
import { downloadText, slug } from '../lib/download';
import { useActiveTasks } from '../data/active-tasks';
import { cancelTask, decideTask, fetchTask, isUnreadableTask, type CodeApproval } from '../../components/code/api';
import { shortAge } from '../data/workspace';
import { fetchPermittedTools, ToolsPreparingError } from '../../api';
import type { PermittedBox } from '../../tool-catalogue';
import {
  ACCESS, AGENTS, AWAY, CHANNELS, FEED, RUN_FLOW, TOOL_LOG, WORKSPACE, HARNESSES, MODELS, OUTPUTS, PROJECTS, PROVIDERS, ROUTINES, RUN_TREE, SUGGESTED_CONNECTORS, TASKS,
  type AccessGroup, type AgentOutput, type FlowStepState, type WorkspaceFile, type AgentTask, type FeedItem, type OutputKind, type RunNode, type TaskLink, type TaskState,
} from '../data/mock';

type Approval = 'manual' | 'auto' | 'skip';
const APPROVALS: { id: Approval; label: string; hint: string; icon: typeof Shield }[] = [
  { id: 'manual', label: 'Manually approve', hint: 'Ask before every tool call', icon: Shield },
  { id: 'auto', label: 'Automatically approve', hint: 'Safe tools run; writes still ask', icon: ShieldCheck },
  { id: 'skip', label: 'Skip all approvals', hint: 'Only for sandboxed projects', icon: ShieldOff },
];

/** G6 chip that opens the C7 approval-mode list (Popover desktop, bottom sheet mobile). */
function ApprovalChip({ value, onChange }: { value: Approval; onChange: (a: Approval) => void }) {
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  const current = APPROVALS.find((a) => a.id === value)!;
  const trigger = (
    <button type="button" className="inline-flex h-8 items-center gap-1 rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg">
      <current.icon className="size-4" strokeWidth={1.75} />
      {value === 'manual' ? 'Ask first' : value === 'auto' ? 'Approve for me' : 'No approvals'}
    </button>
  );
  const list = (
    <div className="flex flex-col">
      {APPROVALS.map((a) => (
        <button key={a.id} type="button" onClick={() => { onChange(a.id); setOpen(false); }} className="flex items-start gap-3 rounded-md px-2 py-2 text-left hover:bg-hover">
          <a.icon className="mt-0.5 size-4 text-fg-muted" strokeWidth={1.75} />
          <span className="flex-1">
            <span className="block text-sm">{a.label}</span>
            <span className="block text-xs text-fg-subtle">{a.hint}</span>
          </span>
          {value === a.id && <Check className="size-4 text-brand" />}
        </button>
      ))}
    </div>
  );
  if (isMobile) {
    return (
      <Drawer open={open} onOpenChange={setOpen}>
        <DrawerTrigger asChild>{trigger}</DrawerTrigger>
        <DrawerContent>
          <DrawerTitle>Approvals</DrawerTitle>
          <DrawerDescription>Choose how this agent asks for permission</DrawerDescription>
          <div className="px-2 pb-4">{list}</div>
        </DrawerContent>
      </Drawer>
    );
  }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>{trigger}</PopoverTrigger>
      <PopoverContent align="start" className="w-80">{list}</PopoverContent>
    </Popover>
  );
}

/** §4.2: inline first-message multi-harness chooser, inside the composer area (not a modal). */
function HarnessChooser({
  task, value, onChange, onStart, onCancel,
}: { task: string; value: string; onChange: (v: string) => void; onStart: () => void; onCancel: () => void }) {
  const [localModel, setLocalModel] = useState(MODELS[0].id);
  const local = HARNESSES.filter((h) => h.group === 'local');
  const subs = PROVIDERS.filter((p) => p.id !== 'local-b50');
  // The chooser grows the composer upward; on small screens that pushes it above the fold, so
  // bring it into view when it first appears.
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.scrollIntoView({ block: 'nearest' }); }, []);
  return (
    <div ref={ref} className="flex scroll-my-4 flex-col gap-3 rounded-md border border-border p-3" role="group" aria-label="Run this with">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 flex-1">
          <span className="block text-sm font-medium">Run this with…</span>
          <span className="block truncate text-xs text-fg-subtle">“{task}”</span>
        </div>
        <label className="flex shrink-0 items-center gap-2 text-xs text-fg-muted">
          <Switch aria-label="Remember for this project" /> remember for this project
        </label>
      </div>
      <RadioGroup value={value} onValueChange={onChange} className="grid gap-3 md:grid-cols-2">
        <div className="flex flex-col gap-1 rounded-md bg-surface p-2">
          <span className="px-1.5 text-xs text-fg-subtle">Local</span>
          {local.map((h) => (
            <label key={h.id} className={cn('flex cursor-pointer items-center gap-2 rounded-md px-1.5 py-1.5 transition-colors duration-instant hover:bg-hover', value === h.id && 'bg-selected')}>
              <RadioGroupItem value={h.id} aria-label={h.name} />
              <span className="min-w-0 flex-1 text-sm">{h.name} <span className="text-xs text-fg-subtle">· {h.hint}</span></span>
            </label>
          ))}
          <div className="mt-1 flex items-center gap-2 border-t border-border px-1.5 pt-2 text-xs text-fg-muted">
            <span>Model</span>
            <Select value={localModel} onValueChange={setLocalModel}>
              <SelectTrigger aria-label="Local model" className="h-6 px-1.5 text-xs"><SelectValue /></SelectTrigger>
              <SelectContent>
                {MODELS.map((m) => <SelectItem key={m.id} value={m.id}>{m.name}</SelectItem>)}
              </SelectContent>
            </Select>
          </div>
        </div>
        <div className="flex flex-col gap-1 rounded-md bg-surface p-2">
          <span className="px-1.5 text-xs text-fg-subtle">Your subscriptions</span>
          {subs.map((p) => (
            <label key={p.id} className={cn('flex items-center gap-2 rounded-md px-1.5 py-1.5 transition-colors duration-instant', p.state === 'connected' ? 'cursor-pointer hover:bg-hover' : 'opacity-70', value === p.id && 'bg-selected')}>
              <RadioGroupItem value={p.id} aria-label={p.name} disabled={p.state !== 'connected'} />
              <span className="min-w-0 flex-1 truncate text-sm">{p.name}</span>
              <StatusDot state={p.state} />
              <span className="shrink-0 text-xs text-fg-subtle">{p.state === 'connected' ? 'connected' : 'connect…'}</span>
            </label>
          ))}
          <span className="mt-auto border-t border-border px-1.5 pt-2 text-xs text-fg-subtle">uses your plan · no API key stored</span>
        </div>
      </RadioGroup>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" size="sm" onClick={onCancel}>Cancel</Button>
        <Button size="sm" onClick={onStart}>Start ↵</Button>
      </div>
    </div>
  );
}

function TreeNode({ node, depth = 0, selected, onSelect }: { node: RunNode; depth?: number; selected: string; onSelect: (id: string) => void }) {
  const [open, setOpen] = useState(true);
  const hasKids = !!node.children?.length;
  const [who, ...rest] = node.label.split(' · ');
  const taskText = rest.join(' · ');
  const isSelected = selected === node.id;
  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      <div className={cn('flex items-start gap-1.5 rounded-md px-1.5 py-1.5 transition-colors duration-instant hover:bg-hover', depth > 0 && 'border-l border-border pl-2.5', isSelected && 'bg-selected')}>
        {hasKids ? (
          <CollapsibleTrigger aria-label={open ? 'Collapse' : 'Expand'} className="mt-1 shrink-0 text-fg-subtle hover:text-fg">
            <ChevronRight className={cn('size-3.5 transition-transform duration-fast', open && 'rotate-90')} />
          </CollapsibleTrigger>
        ) : <span className="w-3.5 shrink-0" />}
        <button type="button" onClick={() => onSelect(node.id)} className="flex min-w-0 flex-1 flex-col gap-0.5 text-left">
          <span className="flex items-center gap-1.5 text-sm">
            <StatusDot state={node.status} />
            <span className="font-medium text-fg">{who}</span>
            <span className="ml-auto shrink-0 font-mono text-xs text-fg-subtle tabular-nums">{node.elapsed}</span>
          </span>
          {taskText && <span className="line-clamp-2 pl-3.5 text-xs text-fg-muted">{taskText}</span>}
          <span className="pl-3.5 text-xs text-fg-subtle tabular-nums">{node.tools} {node.tools === 1 ? 'tool' : 'tools'}</span>
        </button>
      </div>
      {hasKids && (
        <CollapsibleContent className="ml-3 flex flex-col gap-0.5 pt-0.5">
          {node.children!.map((c) => <TreeNode key={c.id} node={c} depth={depth + 1} selected={selected} onSelect={onSelect} />)}
        </CollapsibleContent>
      )}
    </Collapsible>
  );
}

/** Right-inspector Remote Browser / Desktop Container panel. */
function RemoteDesktop() {
  const [control, setControl] = useState(false);
  const [snapshotNote, setSnapshotNote] = useState<string | null>(null);
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2 text-sm">
        <Monitor className="size-4 text-fg-muted" strokeWidth={1.75} />
        <span className="flex-1 font-medium">Desktop container</span>
        <Badge variant={control ? 'warning' : 'outline'}>{control ? 'You have control' : 'Agent driving'}</Badge>
      </div>
      <div className={cn('flex aspect-video flex-col overflow-hidden rounded-md border bg-bg transition-colors duration-fast', control ? 'border-warning' : 'border-border')}>
        <div className="flex h-8 shrink-0 items-center gap-1.5 border-b border-border bg-surface px-2 text-xs text-fg-subtle">
          <StatusDot state={control ? 'waiting' : 'running'} />
          <Globe className="size-3 shrink-0" />
          <span className="min-w-0 flex-1 truncate font-mono">searx.local/search?q=llama.cpp+--fit</span>
          <Button variant="ghost" size="icon-sm" aria-label="Reload page" className="size-6">
            <RotateCw className="size-3" />
          </Button>
        </div>
        <div className="flex flex-1 flex-col items-center justify-center gap-1.5 p-4 text-center">
          <span className="text-xs text-fg-muted">{control ? 'Pointer and keyboard input forwarded to container' : 'Live view of the sandboxed browser appears here in Phase 3.'}</span>
          <span className="font-mono text-xs text-fg-subtle">1280×720 · Chromium sandbox</span>
        </div>
      </div>
      <div className="flex items-center justify-between gap-2 rounded-md border border-border bg-bg px-3 py-2">
        <label className="flex flex-1 cursor-pointer items-center justify-between gap-3 text-sm">
          <span className="flex items-center gap-2"><Hand className="size-4 text-fg-muted" strokeWidth={1.75} /> {control ? 'You have control' : 'Take control'}</span>
          <Switch checked={control} onCheckedChange={setControl} aria-label="You have control" />
        </label>
      </div>
      <div className="flex items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          className="flex-1"
          onClick={() => {
            setSnapshotNote('Captured viewport snapshot');
            window.setTimeout(() => setSnapshotNote(null), 2000);
          }}
        >
          <Camera /> Snapshot
        </Button>
      </div>
      {snapshotNote && <p className="text-xs text-fg-muted">{snapshotNote}</p>}
      <div className="flex items-center gap-2 rounded-md bg-bg px-3 py-2 text-xs text-fg-muted">
        <Search className="size-3.5 shrink-0" />
        <span className="min-w-0 flex-1 truncate">Search: SearXNG, self-hosted</span>
        <StatusDot state="connected" />
        <span className="shrink-0">no API key</span>
      </div>
    </div>
  );
}

function formatInlineCode(text: string) {
  const parts = text.split(/(`[^`]+`)/g);
  return parts.map((part, i) =>
    part.startsWith('`') && part.endsWith('`')
      ? <code key={i} className="rounded-sm bg-surface px-1.5 py-0.5 font-mono text-xs text-fg">{part.slice(1, -1)}</code>
      : <span key={i}>{part}</span>,
  );
}

function RunView({ harness, task }: { harness: string; task: string }) {
  const [started, setStarted] = useState(false);
  const label = HARNESSES.find((h) => h.id === harness)?.name ?? PROVIDERS.find((p) => p.id === harness)?.name ?? harness;
  return (
    <div className="flex flex-col gap-4">
      <div className="ml-auto max-w-4/5 animate-message-in rounded-lg bg-elevated px-4 py-2">{task}</div>
      <Card>
        <CardHeader><CardTitle>Plan</CardTitle><Badge variant="outline">{label}</Badge></CardHeader>
        <ol className="flex list-decimal flex-col gap-1 pl-5 text-sm text-fg-muted">
          <li>Read this week's changed notes in the HomeLab vault</li>
          <li>Search the web with SearXNG for anything referenced but missing</li>
          <li>Draft a summary page and stage it for your approval</li>
        </ol>
        {!started && (
          <div className="flex gap-2">
            <Button size="sm" variant="ghost">Edit plan</Button>
            <Button size="sm" onClick={() => setStarted(true)}>Start</Button>
          </div>
        )}
      </Card>
      {started && <FlowGate />}
      {started && (
        <Card className="border-warning">
          <CardHeader><CardTitle>Researcher wants to write a file</CardTitle><StatusDot state="waiting" /></CardHeader>
          <pre className="overflow-x-auto rounded-md bg-bg p-2 font-mono text-xs text-fg-muted">{`write_file\n  path: HomeLab/pages/weekly-2026-48.md\n  bytes: 1,284`}</pre>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" disabled title="Sample: no agent is connected yet">Approve once</Button>
            <Button size="sm" variant="secondary" disabled title="Sample: no agent is connected yet">Always for this run</Button>
            <Button size="sm" variant="ghost" disabled title="Sample: no agent is connected yet">Deny</Button>
          </div>
        </Card>
      )}
    </div>
  );
}

// ── Agents hub: Feed · Tasks · Outputs · Access (2026-11-28) ────────────────────────────────

export const AGENT_TABS = ['feed', 'tasks', 'outputs', 'access'] as const;
type AgentTab = (typeof AGENT_TABS)[number];
type InspectorTab = 'run' | 'desktop' | 'output';

const TASK_LABEL: Record<TaskState, string> = { running: 'Running', 'needs-input': 'Needs input', queued: 'Queued', done: 'Done' };

/** Task status mark: green dot running, amber half-dot needs input, hollow ring queued, check done. */
function TaskDot({ state }: { state: TaskState }) {
  const label = TASK_LABEL[state];
  if (state === 'done') return <Check role="img" aria-label={label} className="size-3 shrink-0 text-fg-subtle" strokeWidth={2.25} />;
  if (state === 'needs-input') {
    return (
      <span role="img" aria-label={label} className="relative inline-block size-2 shrink-0 overflow-hidden rounded-full border border-warning">
        <span className="absolute inset-y-0 left-0 w-1/2 bg-warning" />
      </span>
    );
  }
  if (state === 'queued') return <span role="img" aria-label={label} className="inline-block size-2 shrink-0 rounded-full border border-fg-subtle" />;
  return <StatusDot state="running" />;
}

function TaskChip({ link, onOpen }: { link: TaskLink; onOpen: (id: string) => void }) {
  return (
    <button
      type="button"
      onClick={() => onOpen(link.id)}
      className="inline-flex h-7 max-w-full items-center gap-1.5 rounded-full border border-border bg-bg px-2.5 text-xs text-fg-muted transition-colors duration-instant hover:border-border-strong hover:text-fg"
    >
      <TaskDot state={link.state} />
      <span className="truncate">{link.title}</span>
      <span className="shrink-0 text-fg-subtle">· {TASK_LABEL[link.state]}</span>
    </button>
  );
}

function ChannelTag({ channel }: { channel: string }) {
  return <span className="shrink-0 font-mono text-xs text-fg-subtle">#{channel}</span>;
}

const FEED_ICON: Record<FeedItem['kind'], LucideIcon> = { briefing: Sun, alert: Mail, update: Server, approval: ShieldCheck };

function FeedCardShell({ item, children, tone }: { item: FeedItem; children: ReactNode; tone?: 'warning' }) {
  const Icon = FEED_ICON[item.kind];
  return (
    <article className={cn('flex animate-message-in flex-col gap-2.5 rounded-lg border bg-surface p-4', tone === 'warning' ? 'border-warning' : 'border-border')}>
      <header className="flex items-center gap-2">
        <Icon className={cn('size-4 shrink-0', item.kind === 'briefing' ? 'text-brand' : 'text-fg-muted')} strokeWidth={1.75} />
        <h3 className="min-w-0 flex-1 truncate text-sm font-medium">{item.title}</h3>
        <Badge variant="outline">Sample</Badge>
        <ChannelTag channel={item.channel} />
        <span className="shrink-0 font-mono text-xs text-fg-subtle tabular-nums">{item.when}</span>
      </header>
      {children}
    </article>
  );
}

/** AG-UI style inline action card: Approve / Deny / Open in Remote Browser, with Undo. */
function ApprovalCard({ item, onBrowser }: { item: Extract<FeedItem, { kind: 'approval' }>; onBrowser: () => void }) {
  const [decided, setDecided] = useState<'approved' | 'denied' | null>(null);
  return (
    <FeedCardShell item={item} tone={decided ? undefined : 'warning'}>
      <p className="text-sm text-fg-muted"><span className="font-medium text-fg">{item.agent}</span> wants to {formatInlineCode(`\`${item.action}\``)}</p>
      <p className="text-xs text-fg-subtle">{item.detail}</p>
      {item.diff && <DiffBlock diff={item.diff} />}
      {decided ? (
        <div className="flex items-center gap-2 text-xs text-fg-muted">
          <Badge variant={decided === 'approved' ? 'success' : 'outline'}>{decided === 'approved' ? 'Approved' : 'Denied'}</Badge>
          <Button size="sm" variant="ghost" onClick={() => setDecided(null)}>Undo</Button>
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          {/* A sample card: nothing is connected, so it cannot be answered (it must never say "Approved"). */}
          <Button size="sm" disabled title="Sample card: no agent is connected yet" onClick={() => setDecided('approved')}>Approve</Button>
          <Button size="sm" variant="ghost" disabled title="Sample card: no agent is connected yet" onClick={() => setDecided('denied')}>Deny</Button>
          {item.browser && <Button size="sm" variant="outline" className="ml-auto" onClick={onBrowser}><Monitor /> Open in Remote Browser</Button>}
        </div>
      )}
    </FeedCardShell>
  );
}

function FeedCard({ item, onTask, onBrowser }: { item: FeedItem; onTask: (id: string) => void; onBrowser: () => void }) {
  if (item.kind === 'approval') return <ApprovalCard item={item} onBrowser={onBrowser} />;
  return (
    <FeedCardShell item={item}>
      {item.kind === 'briefing' ? (
        <ul className="flex list-disc flex-col gap-1 pl-5 text-sm text-fg-muted">
          {item.points.map((p) => <li key={p}>{p}</li>)}
        </ul>
      ) : (
        <p className="text-sm text-fg-muted">
          {item.kind === 'alert' && <span className="mr-1.5 inline-flex items-center gap-1 text-xs text-warning"><TriangleAlert className="size-3" /> {item.source}</span>}
          {item.body}
        </p>
      )}
      {item.links.length > 0 && (
        <div className="flex flex-wrap gap-1.5">{item.links.map((l) => <TaskChip key={l.id + item.id} link={l} onOpen={onTask} />)}</div>
      )}
    </FeedCardShell>
  );
}

function ChannelPills({ channels, value, onChange, onAdd }: { channels: string[]; value: string; onChange: (c: string) => void; onAdd: (c: string) => void }) {
  const [adding, setAdding] = useState(false);
  const pill = (id: string, label: string) => (
    <button
      key={id}
      type="button"
      role="radio"
      aria-checked={value === id}
      onClick={() => onChange(id)}
      className={cn(
        'inline-flex h-7 shrink-0 items-center rounded-full border px-3 text-xs transition-colors duration-instant',
        value === id ? 'border-transparent bg-selected font-medium text-fg' : 'border-border text-fg-muted hover:border-border-strong hover:text-fg',
      )}
    >
      {label}
    </button>
  );
  return (
    <div role="radiogroup" aria-label="Channel" className="flex flex-wrap items-center gap-1.5">
      {pill('all', 'Everything')}
      {channels.map((c) => pill(c, c))}
      {adding ? (
        <input
          autoFocus
          aria-label="New channel name"
          placeholder="channel-name"
          className="h-7 w-36 rounded-full border border-border-strong bg-bg px-3 font-mono text-xs text-fg outline-none"
          onBlur={() => setAdding(false)}
          onKeyDown={(e) => {
            if (e.key === 'Escape') setAdding(false);
            if (e.key === 'Enter') {
              const name = slug(e.currentTarget.value);
              if (e.currentTarget.value.trim()) onAdd(name);
              setAdding(false);
            }
          }}
        />
      ) : (
        <button type="button" onClick={() => setAdding(true)} className="inline-flex h-7 shrink-0 items-center gap-1 rounded-full px-2.5 text-xs text-fg-subtle hover:bg-hover hover:text-fg">
          <Plus className="size-3.5" /> New channel
        </button>
      )}
    </div>
  );
}

function FeedTab({
  channels, onAddChannel, onTask, onBrowser,
}: { channels: string[]; onAddChannel: (c: string) => void; onTask: (id: string) => void; onBrowser: () => void }) {
  const [channel, setChannel] = useState('all');
  const [approval, setApproval] = useState<Approval>('manual');
  const [project, setProject] = useState(PROJECTS[0].name);
  const [pending, setPending] = useState<string | null>(null);
  const [harness, setHarness] = useState('noevia');
  const [run, setRun] = useState<{ harness: string; task: string } | null>(null);
  const [away, setAway] = useState(true);
  const needsRef = useRef<HTMLDivElement>(null);
  const items = channel === 'all' ? FEED : FEED.filter((f) => f.channel === channel);
  // Opens with what matters: approvals first, then everything else newest first.
  const needs = items.filter((f) => f.kind === 'approval');
  const rest = items.filter((f) => f.kind !== 'approval');

  return (
    <div className="flex flex-col gap-4">
      {away && <AwaySummary onDismiss={() => setAway(false)} onNeedsYou={() => { setAway(false); setChannel('all'); window.setTimeout(() => needsRef.current?.scrollIntoView({ block: 'start', behavior: 'smooth' }), 0); }} />}
      <ChannelPills channels={channels} value={channel} onChange={setChannel} onAdd={(c) => { onAddChannel(c); setChannel(c); }} />
      {needs.length > 0 && (
        <div ref={needsRef} className="flex scroll-mt-4 flex-col gap-3" aria-label="Needs you" role="feed">
          <h2 className="flex items-center gap-1.5 text-xs font-medium text-warning"><TaskDot state="needs-input" /> Needs you · {needs.length}</h2>
          {needs.map((f) => <FeedCard key={f.id} item={f} onTask={onTask} onBrowser={onBrowser} />)}
        </div>
      )}
      <div className="flex flex-col gap-3" aria-label="Proactive updates" role="feed">
        {rest.length > 0 && <h2 className="text-xs font-medium text-fg-subtle">Updates</h2>}
        {rest.map((f) => <FeedCard key={f.id} item={f} onTask={onTask} onBrowser={onBrowser} />)}
        {items.length === 0 && (
          <p className="rounded-lg border border-dashed border-border px-4 py-6 text-center text-sm text-fg-subtle">
            Nothing in #{channel} yet. The always-on agent files updates here as it works.
          </p>
        )}
      </div>
      {run && (
        <div className="flex flex-col gap-2 pt-2">
          <div className="flex items-center gap-2 text-xs text-fg-subtle">
            <span className="flex-1">New task</span>
            <Button size="sm" variant="ghost" onClick={() => setRun(null)}>Close</Button>
          </div>
          <RunView {...run} />
        </div>
      )}
      <Composer
        className="pt-2"
        placeholder={run ? 'Message the agent…' : 'Ask the always-on agent, or describe a new task…'}
        showModel={false}
        topBar={
          <>
            <span>Project</span>
            <Select value={project} onValueChange={setProject}>
              <SelectTrigger aria-label="Choose project" className="h-6 px-1 text-xs"><SelectValue /></SelectTrigger>
              <SelectContent>
                {PROJECTS.map((p) => <SelectItem key={p.id} value={p.name}>{p.name}</SelectItem>)}
              </SelectContent>
            </Select>
            <span className="ml-auto">{channel === 'all' ? 'Everything' : `#${channel}`}</span>
          </>
        }
        chips={<ApprovalChip value={approval} onChange={setApproval} />}
        inline={pending !== null && !run ? (
          <HarnessChooser
            task={pending}
            value={harness}
            onChange={setHarness}
            onCancel={() => setPending(null)}
            onStart={() => { setRun({ harness, task: pending }); setPending(null); }}
          />
        ) : undefined}
        onSend={(t) => (run ? undefined : setPending(t))}
      />
    </div>
  );
}

const TASK_FILTERS = [
  { id: 'today', label: 'Today' },
  { id: 'all', label: 'All' },
  { id: 'resolved', label: 'Resolved' },
  { id: 'archived', label: 'Archived' },
] as const;
type TaskFilter = (typeof TASK_FILTERS)[number]['id'];

function Segmented<T extends string>({ label, options, value, onChange }: { label: string; options: readonly { id: T; label: string }[]; value: T; onChange: (v: T) => void }) {
  return (
    <div role="radiogroup" aria-label={label} className="inline-flex rounded-md bg-surface p-0.5 text-sm">
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="radio"
          aria-checked={value === o.id}
          onClick={() => onChange(o.id)}
          className={cn('h-7 rounded-sm px-3 text-fg-muted transition-colors duration-instant hover:text-fg', value === o.id && 'bg-selected font-medium text-fg')}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

const LIVE_STATUS: Record<string, string> = { queued: 'Queued', running: 'Running', waiting_approval: 'Waiting for your decision' };

/** The step a code task is waiting on, read from the task itself, with the same three answers the classic Code view gives. */
function CodeApprovalCard({ task, onDone }: { task: { id: string; projectId: string }; onDone: () => void }) {
  const [approval, setApproval] = useState<CodeApproval | null | undefined>(undefined);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    fetchTask(task.projectId, task.id).then((t) => { if (live) setApproval(isUnreadableTask(t) ? null : t.approval); }).catch((e: unknown) => { if (live) { setApproval(null); setError(e instanceof Error ? e.message : 'Could not read the task.'); } });
    return () => { live = false; };
  }, [task.id, task.projectId]);
  const decide = async (decision: 'approve' | 'approve_all' | 'deny') => {
    if (!approval) return;
    setBusy(true); setError(null);
    try { await decideTask(task.projectId, task.id, approval.id, decision); onDone(); }
    catch (e) { setError((e as { status?: number }).status === 409 ? 'That request is already answered. Refreshing.' : e instanceof Error ? e.message : 'Could not send your answer.'); onDone(); }
    finally { setBusy(false); }
  };
  if (approval === undefined) return <p className="pb-2 text-xs text-fg-subtle">Loading the request…</p>;
  if (!approval) return <p role={error ? 'alert' : undefined} className="pb-2 text-xs text-fg-muted">{error || 'This task is not waiting on a request any more.'}</p>;
  return (
    <div className="mb-2 flex flex-col gap-2 rounded-md border border-warning p-3 text-sm">
      <span className="font-medium">{approval.title}</span>
      {approval.command && <code className="break-words rounded-sm bg-surface px-2 py-1 font-mono text-xs">{approval.command}</code>}
      {approval.paths.length > 0 && <span className="break-words font-mono text-xs text-fg-muted">{approval.paths.join(', ')}</span>}
      {approval.reason && <span className="text-xs text-fg-muted">{approval.reason}</span>}
      {approval.diff && (
        <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-words rounded-sm bg-surface p-2 font-mono text-xs">{`${approval.diff.path}\n${approval.diff.newText ?? '(file removed)'}`}</pre>
      )}
      {error && <p role="alert" className="text-xs text-danger">{error}</p>}
      <span className="flex flex-wrap gap-2">
        <Button size="sm" variant="brand" disabled={busy} onClick={() => void decide('approve')}>Approve</Button>
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => void decide('approve_all')}>Allow for this task</Button>
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void decide('deny')}>Deny</Button>
      </span>
    </div>
  );
}

/** The real thing: code tasks the server is running now (GET /api/code/active), with their approval cards and Cancel. */
function LiveCodeTasks() {
  const { tasks, error, restricted, loaded, refresh } = useActiveTasks();
  const [busy, setBusy] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const cancel = async (t: { id: string; projectId: string }) => {
    setBusy(t.id); setFailure(null);
    try { await cancelTask(t.projectId, t.id); await refresh(); } catch (e) { setFailure(e instanceof Error ? e.message : 'Could not cancel the task.'); } finally { setBusy(null); }
  };
  return (
    <section aria-label="Live code tasks" className="flex flex-col gap-2 rounded-lg border border-border p-3">
      <h2 className="flex items-center gap-2 text-sm font-medium">Live code tasks <Badge variant="success">Live</Badge><span className="ml-auto text-xs font-normal text-fg-subtle">{tasks.length} active</span></h2>
      {error && <p role="alert" className="text-sm text-danger">{error}</p>}
      {failure && <p role="alert" className="text-sm text-danger">{failure}</p>}
      {restricted && <p className="text-sm text-fg-subtle">Code tasks are shown to administrators only. Nothing to show for this account.</p>}
      {loaded && !error && !restricted && tasks.length === 0 && <p className="text-sm text-fg-subtle">No code tasks are running.</p>}
      <ul className="flex flex-col">
        {tasks.map((t) => (
          <li key={t.id} className="flex flex-col border-t border-border py-2 first:border-t-0">
            <span className="flex items-center gap-3 pb-1">
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate text-sm">{t.title || 'Code task'}</span>
                <span className={cn('text-xs text-fg-subtle', t.status === 'waiting_approval' && 'text-warning')}>
                  {LIVE_STATUS[t.status] ?? t.status}{t.approvalAction ? ` · ${t.approvalAction}` : ''} · {t.projectName}{t.stage ? ` · ${t.stage}` : ''} · {shortAge(t.updatedAt)}
                </span>
              </span>
              <Button size="sm" variant="ghost" disabled={busy === t.id} onClick={() => void cancel(t)}>Cancel</Button>
            </span>
            {t.status === 'waiting_approval' && <CodeApprovalCard task={t} onDone={() => void refresh()} />}
          </li>
        ))}
      </ul>
    </section>
  );
}

function TasksTab({ channels, focus, onOpenRun }: { channels: string[]; focus: string | null; onOpenRun: () => void }) {
  const [filter, setFilter] = useState<TaskFilter>('today');
  const [tasks, setTasks] = useState<AgentTask[]>(TASKS);
  const [draft, setDraft] = useState('');
  const [channel, setChannel] = useState<string>(channels[0]);
  const focusRef = useRef<HTMLLIElement>(null);
  useEffect(() => { if (focus) { setFilter('all'); window.setTimeout(() => focusRef.current?.scrollIntoView({ block: 'nearest' }), 0); } }, [focus]);

  const patch = (id: string, p: Partial<AgentTask>) => setTasks((ts) => ts.map((t) => (t.id === id ? { ...t, ...p } : t)));
  const shown = tasks.filter((t) => {
    if (filter === 'archived') return t.archived;
    if (t.archived) return false;
    if (filter === 'resolved') return t.state === 'done';
    if (filter === 'today') return t.bucket === 'today';
    return true;
  });
  const counts = useMemo(() => ({
    running: tasks.filter((t) => !t.archived && t.state === 'running').length,
    input: tasks.filter((t) => !t.archived && t.state === 'needs-input').length,
  }), [tasks]);

  const add = () => {
    const title = draft.trim();
    if (!title) return;
    setTasks((ts) => [{ id: `t${Date.now()}`, title, channel, state: 'queued', elapsed: 'queued', bucket: 'today' }, ...ts]);
    setDraft('');
    setFilter('today');
  };

  return (
    <div className="flex flex-col gap-4">
      <LiveCodeTasks />
      <h2 className="text-sm font-medium">Sample tasks <Badge variant="outline">Preview</Badge></h2>
      <div className="flex flex-wrap items-center gap-3">
        <Segmented label="Show tasks" options={TASK_FILTERS} value={filter} onChange={setFilter} />
        <span className="ml-auto flex items-center gap-3 text-xs text-fg-subtle">
          <span className="flex items-center gap-1.5"><TaskDot state="running" /> {counts.running} running</span>
          <span className="flex items-center gap-1.5"><TaskDot state="needs-input" /> {counts.input} need input</span>
        </span>
      </div>
      <ul aria-label="Tasks" className="flex flex-col rounded-lg border border-border">
        {shown.map((t) => (
          <li
            key={t.id}
            ref={focus === t.id ? focusRef : undefined}
            className={cn('group flex items-center gap-3 border-b border-border px-3 py-2.5 last:border-b-0', focus === t.id && 'bg-selected')}
          >
            <TaskDot state={t.state} />
            <button type="button" onClick={onOpenRun} className="flex min-w-0 flex-1 flex-col text-left">
              <span className="truncate text-sm text-fg">{t.title}</span>
              <span className="flex items-center gap-2 text-xs text-fg-subtle">
                <span className={cn(t.state === 'needs-input' && 'text-warning')}>{TASK_LABEL[t.state]}</span>
                <ChannelTag channel={t.channel} />
              </span>
            </button>
            <span className="shrink-0 font-mono text-xs text-fg-subtle tabular-nums">{t.elapsed}</span>
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon-sm" aria-label={`${t.title} actions`}><MoreHorizontal /></Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onSelect={onOpenRun}><ArrowUpRight /> Open run</DropdownMenuItem>
                {t.state !== 'done' && <DropdownMenuItem onSelect={() => patch(t.id, { state: 'done' })}><Check /> Mark resolved</DropdownMenuItem>}
                <DropdownMenuItem onSelect={() => patch(t.id, { archived: !t.archived })}><Archive /> {t.archived ? 'Unarchive' : 'Archive'}</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </li>
        ))}
        {shown.length === 0 && <li className="px-3 py-6 text-center text-sm text-fg-subtle">No tasks here.</li>}
      </ul>
      <form
        className="flex items-center gap-2 rounded-lg bg-elevated px-3 py-2 shadow-raised focus-within:ring-1 focus-within:ring-border-strong"
        onSubmit={(e) => { e.preventDefault(); add(); }}
      >
        <Plus className="size-4 shrink-0 text-fg-subtle" strokeWidth={1.75} />
        <input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          placeholder="Add a task..."
          aria-label="Add a task"
          className="min-w-0 flex-1 bg-transparent text-sm text-fg outline-none placeholder:text-fg-subtle"
        />
        <Select value={channel} onValueChange={setChannel}>
          <SelectTrigger aria-label="Task channel" className="h-7 px-2 font-mono text-xs"><SelectValue /></SelectTrigger>
          <SelectContent>{channels.map((c) => <SelectItem key={c} value={c}>#{c}</SelectItem>)}</SelectContent>
        </Select>
        <Button size="sm" type="submit" disabled={!draft.trim()}>Add</Button>
      </form>
      <Collapsible>
        <CollapsibleTrigger className="group/rt flex w-full items-center gap-1.5 text-sm text-fg-muted hover:text-fg">
          <ChevronRight className="size-3.5 transition-transform duration-fast group-data-[state=open]/rt:rotate-90" />
          Scheduled routines <span className="text-xs text-fg-subtle">· {ROUTINES.length}</span>
          <span className="ml-auto text-xs text-fg-subtle">{AGENTS.length} agents</span>
        </CollapsibleTrigger>
        <CollapsibleContent className="flex flex-col pt-2">
          {ROUTINES.map((r) => (
            <div key={r.id} className="flex items-center gap-3 border-b border-border py-2.5 last:border-b-0">
              <span className="flex-1">
                <span className="block text-sm font-medium">{r.name}</span>
                <span className="block text-xs text-fg-subtle">{r.schedule} · to {r.target === 'Chat' ? 'Agents feed' : r.target}</span>
              </span>
              <Switch defaultChecked={r.on} aria-label={`${r.name} on`} />
            </div>
          ))}
          <div className="flex flex-col pt-2">
            {AGENTS.map((a) => (
              <div key={a.id} className="flex items-center gap-3 rounded-md px-1 py-1.5">
                <span aria-hidden className="flex size-7 items-center justify-center rounded-full bg-selected text-xs font-medium">{a.name[0]}</span>
                <span className="flex-1">
                  <span className="block text-sm">{a.name}</span>
                  <span className="block text-xs text-fg-subtle">{a.role}</span>
                </span>
                <StatusDot state={a.status} />
                <span className="w-28 text-right text-xs text-fg-subtle">{a.last}</span>
              </div>
            ))}
          </div>
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}

const OUTPUT_ICON: Record<OutputKind, LucideIcon> = { page: FileText, design: Palette, report: BarChart3, script: Terminal };
const OUTPUT_FILTERS = [
  { id: 'all', label: 'All' }, { id: 'page', label: 'Pages' }, { id: 'design', label: 'Designs' },
  { id: 'report', label: 'Reports' }, { id: 'script', label: 'Scripts' },
] as const;

function OutputsTab({ onOpen, selected }: { onOpen: (o: AgentOutput) => void; selected: string | null }) {
  const [kind, setKind] = useState<(typeof OUTPUT_FILTERS)[number]['id']>('all');
  const shown = kind === 'all' ? OUTPUTS : OUTPUTS.filter((o) => o.kind === kind);
  return (
    <div className="flex flex-col gap-4">
      <Segmented label="Output type" options={OUTPUT_FILTERS} value={kind} onChange={setKind} />
      <div className="grid gap-3 sm:grid-cols-2">
        {shown.map((o) => {
          const Icon = OUTPUT_ICON[o.kind];
          return (
            <button
              key={o.id}
              type="button"
              onClick={() => onOpen(o)}
              aria-pressed={selected === o.id}
              className={cn(
                'flex flex-col gap-2 rounded-lg border bg-surface p-3 text-left transition-colors duration-instant hover:border-border-strong',
                selected === o.id ? 'border-brand' : 'border-border',
              )}
            >
              <span className="flex items-center gap-2">
                <span className="flex size-7 shrink-0 items-center justify-center rounded-md bg-selected"><Icon className="size-4 text-brand" strokeWidth={1.75} /></span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-sm font-medium text-fg">{o.title}</span>
                  <span className="block text-xs text-fg-subtle capitalize">{o.kind} · {o.agent}</span>
                </span>
              </span>
              <span className="line-clamp-2 font-mono text-xs text-fg-muted">{o.preview}</span>
              <span className="flex items-center gap-2 text-xs text-fg-subtle">
                <ChannelTag channel={o.channel} />
                <span className="ml-auto tabular-nums">{o.when}</span>
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

const ACCESS_ICON: Record<AccessGroup['icon'], LucideIcon> = { files: FolderOpen, mail: Mail, calendar: Calendar, server: Server, vault: KeyRound, browser: Globe };

const PERMISSION_LABEL: Record<string, string> = { allowed: 'Allowed', 'needs-approval': 'Asks first', unavailable: 'Unavailable' };

/** The real access list: the tool boxes this account may use and how each tool is gated (GET /api/toolboxes/permitted). Read-only; the server decides. */
function LiveTools() {
  const [boxes, setBoxes] = useState<PermittedBox[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    let timer = 0;
    const load = () => fetchPermittedTools(null, 'chat').then((r) => { if (live) { setBoxes(r.boxes); setError(null); } }).catch((e: unknown) => {
      if (!live) return;
      if (e instanceof ToolsPreparingError) { timer = window.setTimeout(load, Math.max(1000, e.retryAfterMs)); return; }
      setError(e instanceof Error ? e.message : 'Could not read the tool list.');
    });
    void load();
    return () => { live = false; window.clearTimeout(timer); };
  }, []);
  return (
    <section aria-label="Tools this account can use" className="flex flex-col gap-1 rounded-lg border border-border bg-surface p-3">
      <header className="flex items-center gap-2 pb-1">
        <Wrench className="size-4 shrink-0 text-fg-muted" strokeWidth={1.75} />
        <h3 className="flex-1 text-sm font-medium">Tools this account can use</h3>
        <Badge variant="success">Live</Badge>
      </header>
      {error && <p role="alert" className="text-sm text-danger">{error}</p>}
      {!error && !boxes && <p className="text-sm text-fg-subtle">Reading the tool list…</p>}
      {boxes?.length === 0 && <p className="text-sm text-fg-subtle">No tools are set up yet.</p>}
      {boxes?.map((b) => (
        <Collapsible key={b.id}>
          <CollapsibleTrigger className="group/box flex w-full items-center gap-2 rounded-md px-1 py-1.5 text-left hover:bg-hover">
            <ChevronRight className="size-3.5 shrink-0 text-fg-subtle transition-transform duration-fast group-data-[state=open]/box:rotate-90" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm">{b.label}</span>
              <span className="block truncate text-xs text-fg-subtle">{b.state === 'available' ? b.description : b.reason || 'Unavailable'}</span>
            </span>
            <Badge variant={b.state === 'available' ? 'outline' : 'warning'}>{b.state === 'available' ? `${b.tools.length} ${b.tools.length === 1 ? 'tool' : 'tools'}` : 'Unavailable'}</Badge>
          </CollapsibleTrigger>
          <CollapsibleContent className="flex flex-col gap-0.5 pb-1 pl-6">
            {b.tools.length === 0 && <span className="text-xs text-fg-subtle">No individual tools listed.</span>}
            {b.tools.map((t) => (
              <span key={t.name} className="flex items-center gap-2 text-xs">
                <span className="min-w-0 flex-1 truncate font-mono text-fg-muted">{t.name}</span>
                <span className={cn('shrink-0', t.permission === 'needs-approval' ? 'text-warning' : 'text-fg-subtle')}>{PERMISSION_LABEL[t.permission] ?? t.permission}{t.write ? ' · writes' : ''}</span>
              </span>
            ))}
          </CollapsibleContent>
        </Collapsible>
      ))}
    </section>
  );
}

function AccessTab() {
  const [connected, setConnected] = useState<Record<string, boolean>>({});
  const [mcpUrl, setMcpUrl] = useState('');
  return (
    <div className="flex flex-col gap-4">
      <LiveTools />
      <h2 className="pt-2 text-sm font-medium">Sample access rules <Badge variant="outline">Preview</Badge></h2>
      <p className="text-sm text-fg-muted">What an always-on agent could be given. These switches are samples and change nothing yet.</p>
      {ACCESS.map((g) => {
        const Icon = ACCESS_ICON[g.icon];
        return (
          <section key={g.id} aria-label={g.title} className={cn('flex flex-col gap-1 rounded-lg border bg-surface p-3', g.icon === 'vault' ? 'border-brand' : 'border-border')}>
            <header className="flex items-center gap-2 pb-1">
              <Icon className="size-4 shrink-0 text-fg-muted" strokeWidth={1.75} />
              <h3 className="flex-1 text-sm font-medium">{g.title}</h3>
              {g.icon === 'vault' && <Badge variant="outline"><Lock /> Never in model context</Badge>}
            </header>
            {g.note && <p className="pb-1 text-xs text-fg-subtle">{g.note}</p>}
            {g.items.map((i) => (
              <label key={i.id} className="flex cursor-pointer items-center gap-3 rounded-md px-1 py-1.5 hover:bg-hover">
                <span className="min-w-0 flex-1">
                  <span className="block text-sm">{i.name}</span>
                  <span className="block text-xs text-fg-subtle">{i.scope}</span>
                </span>
                <Switch defaultChecked={i.on} aria-label={`${i.name} access`} />
              </label>
            ))}
          </section>
        );
      })}
      <section aria-label="Subscriptions" className="flex flex-col gap-1 rounded-lg border border-border bg-surface p-3">
        <header className="flex items-center gap-2 pb-1">
          <Shield className="size-4 shrink-0 text-fg-muted" strokeWidth={1.75} />
          <h3 className="flex-1 text-sm font-medium">Subscriptions & harnesses</h3>
        </header>
        {PROVIDERS.map((p) => (
          <div key={p.id} className="flex items-center gap-3 px-1 py-1.5">
            <StatusDot state={p.state} />
            <span className="min-w-0 flex-1">
              <span className="block text-sm">{p.name}</span>
              <span className="block text-xs text-fg-subtle">{p.note}</span>
            </span>
            {p.state === 'disconnected' && <Button size="sm" variant="outline">Connect</Button>}
          </div>
        ))}
      </section>
      <section aria-label="Suggested connectors" className="flex flex-col gap-1">
        <h3 className="flex items-center gap-2 px-1 pb-1 text-sm font-medium"><Plug className="size-4 text-fg-muted" strokeWidth={1.75} /> Suggested connectors (MCP)</h3>
        {SUGGESTED_CONNECTORS.map((c) => (
          <div key={c.id} className="flex items-center gap-3 rounded-md border border-border px-3 py-2">
            <span className="min-w-0 flex-1">
              <span className="block text-sm">{c.name}</span>
              <span className="block text-xs text-fg-subtle">{c.hint}</span>
            </span>
            {connected[c.id] ? (
              <Badge variant="success"><Check /> Connected</Badge>
            ) : (
              <Button size="sm" variant="outline" onClick={() => setConnected((s) => ({ ...s, [c.id]: true }))}>Connect</Button>
            )}
          </div>
        ))}
        <form className="flex items-center gap-2 pt-1" onSubmit={(e) => { e.preventDefault(); setMcpUrl(''); }}>
          <Input value={mcpUrl} onChange={(e) => setMcpUrl(e.target.value)} placeholder="Add an MCP server by URL" aria-label="MCP server URL" className="flex-1" />
          <Button size="sm" variant="secondary" type="submit" disabled={!mcpUrl.trim()}>Add</Button>
        </form>
      </section>
    </div>
  );
}

function OutputPreview({ output }: { output: AgentOutput }) {
  const [copied, setCopied] = useState(false);
  const Icon = OUTPUT_ICON[output.kind];
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2">
        <Icon className="size-4 text-brand" strokeWidth={1.75} />
        <span className="min-w-0 flex-1 truncate text-sm font-medium">{output.title}</span>
      </div>
      <span className="text-xs text-fg-subtle">{output.agent} · {output.when} · #{output.channel}</span>
      <pre className="overflow-x-auto rounded-md border border-border bg-bg p-3 font-mono text-xs whitespace-pre-wrap text-fg-muted">{output.preview}</pre>
      <div className="flex gap-2">
        <Button
          size="sm"
          variant="outline"
          className="flex-1"
          onClick={() => { navigator.clipboard?.writeText(output.preview).catch(() => {}); setCopied(true); window.setTimeout(() => setCopied(false), 1500); }}
        >
          {copied ? <Check className="text-success" /> : <Copy />} {copied ? 'Copied' : 'Copy'}
        </Button>
        <Button size="sm" variant="outline" className="flex-1" onClick={() => downloadText(output.title.includes('.') ? output.title : `${slug(output.title)}.md`, output.preview)}>
          <Download /> Download
        </Button>
      </div>
    </div>
  );
}

function Inspector({ tab, onTab, output }: { tab: InspectorTab; onTab: (t: InspectorTab) => void; output: AgentOutput | null }) {
  const [selected, setSelected] = useState(RUN_TREE.id);
  return (
    <Tabs value={tab} onValueChange={(v) => onTab(v as InspectorTab)}>
      <TabsList>
        <TabsTrigger value="run">Run tree</TabsTrigger>
        <TabsTrigger value="desktop">Remote browser</TabsTrigger>
        {output && <TabsTrigger value="output">Output</TabsTrigger>}
      </TabsList>
      <TabsContent value="run" className="flex flex-col gap-1">
        <TreeNode node={RUN_TREE} selected={selected} onSelect={setSelected} />
      </TabsContent>
      <TabsContent value="desktop"><RemoteDesktop /></TabsContent>
      {output && <TabsContent value="output"><OutputPreview output={output} /></TabsContent>}
    </Tabs>
  );
}

/** AG-UI style inline diff: the exact lines an agent wants to change, before you approve. */
function DiffBlock({ diff }: { diff: { file: string; lines: { kind: 'same' | 'add' | 'del'; text: string }[] } }) {
  const add = diff.lines.filter((l) => l.kind === 'add').length;
  const del = diff.lines.filter((l) => l.kind === 'del').length;
  return (
    <figure className="overflow-hidden rounded-md border border-border bg-bg">
      <figcaption className="flex items-center gap-2 border-b border-border px-2.5 py-1.5 font-mono text-xs text-fg-subtle">
        <FileText className="size-3.5 shrink-0" />
        <span className="min-w-0 flex-1 truncate">{diff.file}</span>
        <span className="text-success">+{add}</span><span className="text-danger">−{del}</span>
      </figcaption>
      <pre className="overflow-x-auto py-1 font-mono text-xs">
        {diff.lines.map((l, i) => (
          <div key={i} className={cn('px-2.5', l.kind === 'add' && 'bg-selected text-success', l.kind === 'del' && 'text-danger line-through decoration-danger', l.kind === 'same' && 'text-fg-subtle')}>
            {l.kind === 'add' ? '+ ' : l.kind === 'del' ? '− ' : '  '}{l.text}
          </div>
        ))}
      </pre>
    </figure>
  );
}

const FLOW_TONE: Record<FlowStepState, string> = {
  done: 'border-border text-fg-muted',
  running: 'border-success text-fg',
  gate: 'border-warning text-fg',
  pending: 'border-dashed border-border text-fg-subtle',
};

/** n8n-style flow with an approval gate: the run stops at the gate until you let it through. */
function FlowGate() {
  const [open, setOpen] = useState(false);
  const steps = RUN_FLOW.map((st) => {
    if (!open) return st;
    if (st.state === 'gate') return { ...st, state: 'done' as const, detail: 'approved by you' };
    if (st.state === 'pending') return { ...st, state: 'running' as const };
    return st;
  });
  const done = steps.filter((st) => st.state === 'done').length;
  return (
    <Card>
      <CardHeader><CardTitle>Run flow</CardTitle><span className="text-xs text-fg-subtle tabular-nums">{done}/{steps.length} steps</span></CardHeader>
      <Progress value={(done / steps.length) * 100} aria-label="Run progress" />
      <ol aria-label="Run steps" className="flex flex-wrap items-center gap-1.5">
        {steps.map((st, i) => (
          <li key={st.id} className="flex items-center gap-1.5">
            <span className={cn('flex flex-col rounded-md border px-2 py-1', FLOW_TONE[st.state])}>
              <span className="flex items-center gap-1.5 text-xs font-medium">
                {st.state === 'gate' ? <Lock className="size-3 text-warning" /> : st.state === 'done' ? <Check className="size-3 text-fg-subtle" /> : st.state === 'running' ? <StatusDot state="running" className="motion-safe:animate-pulse" /> : <Minus className="size-3" />}
                {st.label}
              </span>
              <span className="text-xs text-fg-subtle">{st.detail}</span>
            </span>
            {i < steps.length - 1 && <ChevronRight aria-hidden className="size-3 shrink-0 text-fg-subtle" />}
          </li>
        ))}
      </ol>
      {!open && (
        <div className="flex flex-wrap items-center gap-2 text-xs text-fg-muted">
          <span className="flex-1">The run pauses at the gate. Nothing is written until you let it through.</span>
          <Button size="sm" variant="secondary" onClick={() => setOpen(true)}>Open the gate</Button>
        </div>
      )}
    </Card>
  );
}

/** "While you were away": the first thing the hub shows after you have been gone a while. */
function AwaySummary({ onNeedsYou, onDismiss }: { onNeedsYou: () => void; onDismiss: () => void }) {
  return (
    <section aria-label="While you were away" className="flex animate-message-in flex-col gap-3 rounded-lg border border-brand bg-surface p-4">
      <header className="flex items-center gap-2">
        <Coffee className="size-4 shrink-0 text-brand" strokeWidth={1.75} />
        <h2 className="flex-1 text-sm font-medium">While you were away <span className="font-normal text-fg-subtle">· since {AWAY.since}</span> <Badge variant="outline">Sample</Badge></h2>
        <Button size="sm" variant="ghost" onClick={onDismiss}>Caught up</Button>
      </header>
      <dl className="grid grid-cols-3 gap-2">
        {AWAY.stats.map((st) => (
          <div key={st.id} className="rounded-md bg-bg px-3 py-2">
            <dt className="text-xs text-fg-subtle">{st.label}</dt>
            <dd className={cn('font-display text-xl tabular-nums', st.id === 'needs' && 'text-warning')}>{st.value}</dd>
          </div>
        ))}
      </dl>
      <ul className="flex list-disc flex-col gap-1 pl-5 text-sm text-fg-muted">
        {AWAY.lines.map((l) => <li key={l}>{l}</li>)}
      </ul>
      <Button size="sm" variant="outline" className="self-start" onClick={onNeedsYou}>Show what needs you</Button>
    </section>
  );
}

const MODE_ICON: Record<AgentMode, LucideIcon> = { briefing: LayoutList, stream: Waves, console: Columns3 };

/** Agent Workspace Mode switcher in the Agents header (same setting as Settings → Layout). */
function AgentModeMenu() {
  const { layout, setLayout } = useShell();
  const Icon = MODE_ICON[layout.agentMode];
  const current = AGENT_MODES.find((m) => m.id === layout.agentMode)!;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="sm" aria-label={`Agent workspace mode: ${current.label}`}><Icon /> <span className="hidden sm:inline">{current.label}</span></Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-72">
        {AGENT_MODES.map((m) => {
          const MIcon = MODE_ICON[m.id];
          return (
            <DropdownMenuItem key={m.id} onSelect={() => setLayout({ ...layout, agentMode: m.id })} className="items-start">
              <MIcon className="mt-0.5" />
              <span className="flex-1">
                <span className="block text-sm">{m.label}</span>
                <span className="block text-xs text-fg-subtle">{m.hint}</span>
              </span>
              {layout.agentMode === m.id && <Check className="text-brand" />}
            </DropdownMenuItem>
          );
        })}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Minimal Stream: quiet background status dots (one per live task); open them for detail. */
function BackgroundDots({ onTask }: { onTask: (id: string) => void }) {
  const live = TASKS.filter((t) => !t.archived && t.state !== 'done');
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button type="button" aria-label={`${live.length} background tasks`} className="inline-flex h-7 items-center gap-1 rounded-full px-2 hover:bg-hover">
          {live.map((t) => (
            <span key={t.id} className={cn(t.state === 'running' && 'motion-safe:animate-pulse')}><TaskDot state={t.state} /></span>
          ))}
        </button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-80">
        <p className="pb-1 text-xs text-fg-subtle">Working in the background</p>
        {live.map((t) => (
          <button key={t.id} type="button" onClick={() => onTask(t.id)} className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-hover">
            <TaskDot state={t.state} />
            <span className="min-w-0 flex-1 truncate text-sm">{t.title}</span>
            <span className="shrink-0 font-mono text-xs text-fg-subtle tabular-nums">{t.elapsed}</span>
          </button>
        ))}
      </PopoverContent>
    </Popover>
  );
}

/** One feed item as a quiet stream message (no card chrome); approvals keep their inline card. */
function StreamItem({ item, onTask, onBrowser }: { item: FeedItem; onTask: (id: string) => void; onBrowser: () => void }) {
  if (item.kind === 'approval') return <ApprovalCard item={item} onBrowser={onBrowser} />;
  return (
    <article className="flex animate-message-in flex-col gap-1.5">
      <header className="flex items-center gap-2 text-xs text-fg-subtle">
        <span className="font-medium text-fg-muted">{item.title}</span>
        <ChannelTag channel={item.channel} />
        <span className="ml-auto font-mono tabular-nums">{item.when}</span>
      </header>
      {item.kind === 'briefing' ? (
        <ul className="flex list-disc flex-col gap-0.5 pl-5 text-sm text-fg">{item.points.map((p) => <li key={p}>{p}</li>)}</ul>
      ) : (
        <p className="text-sm text-fg">{item.body}</p>
      )}
      {item.links.length > 0 && <div className="flex flex-wrap gap-1.5">{item.links.map((l) => <TaskChip key={l.id + item.id} link={l} onOpen={onTask} />)}</div>}
    </article>
  );
}

function StreamView({ onTask, onBrowser }: { onTask: (id: string) => void; onBrowser: () => void }) {
  const [pending, setPending] = useState<string | null>(null);
  const [harness, setHarness] = useState('noevia');
  const [run, setRun] = useState<{ harness: string; task: string } | null>(null);
  return (
    <div className="flex flex-col gap-6">
      <div role="feed" aria-label="Agent stream" className="flex flex-col gap-6">
        {FEED.map((f) => <StreamItem key={f.id} item={f} onTask={onTask} onBrowser={onBrowser} />)}
      </div>
      {run && <RunView {...run} />}
      <Composer
        placeholder="Message the always-on agent…"
        showModel={false}
        inline={pending !== null && !run ? (
          <HarnessChooser task={pending} value={harness} onChange={setHarness} onCancel={() => setPending(null)} onStart={() => { setRun({ harness, task: pending }); setPending(null); }} />
        ) : undefined}
        onSend={(t) => (run ? undefined : setPending(t))}
      />
    </div>
  );
}

const FILE_ICON: Record<WorkspaceFile['kind'], LucideIcon> = { md: FileText, sh: Terminal, json: Braces, log: ScrollText };

function Pane({ title, aside, className, children }: { title: string; aside?: ReactNode; className?: string; children: ReactNode }) {
  return (
    <section aria-label={title} className={cn('flex min-h-0 min-w-0 flex-col', className)}>
      <header className="flex h-10 shrink-0 items-center gap-2 border-b border-border px-3 text-xs font-medium text-fg-muted">
        <span className="flex-1">{title}</span>{aside}
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-2">{children}</div>
    </section>
  );
}

/** Operator Console: sessions · live subagent run tree · workspace files with previews. */
function ConsoleView({ focus }: { focus: string | null }) {
  const isMobile = useIsMobile();
  const [session, setSession] = useState(focus ?? 't2');
  const [node, setNode] = useState(RUN_TREE.id);
  const [file, setFile] = useState(WORKSPACE[0].path);
  const [pane, setPane] = useState<'sessions' | 'run' | 'files'>('run');
  useEffect(() => { if (focus) setSession(focus); }, [focus]);
  const current = WORKSPACE.find((f) => f.path === file) ?? WORKSPACE[0];
  const sess = TASKS.find((t) => t.id === session);
  const show = (p: typeof pane) => !isMobile || pane === p;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {isMobile && (
        <div className="border-b border-border p-2">
          <Segmented label="Console pane" options={[{ id: 'sessions', label: 'Sessions' }, { id: 'run', label: 'Run' }, { id: 'files', label: 'Files' }] as const} value={pane} onChange={setPane} />
        </div>
      )}
      <div className="flex min-h-0 flex-1">
        {show('sessions') && (
          <Pane title="Sessions" aside={<span className="tabular-nums text-fg-subtle">{TASKS.filter((t) => !t.archived).length}</span>} className={cn(isMobile ? 'flex-1' : 'w-64 shrink-0 border-r border-border')}>
            <ul className="flex flex-col gap-0.5">
              {TASKS.filter((t) => !t.archived).map((t) => (
                <li key={t.id}>
                  <button type="button" aria-pressed={session === t.id} onClick={() => { setSession(t.id); if (isMobile) setPane('run'); }} className={cn('flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-hover', session === t.id && 'bg-selected')}>
                    <TaskDot state={t.state} />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm">{t.title}</span>
                      <span className="block text-xs text-fg-subtle">#{t.channel}</span>
                    </span>
                    <span className="shrink-0 font-mono text-xs text-fg-subtle tabular-nums">{t.elapsed}</span>
                  </button>
                </li>
              ))}
            </ul>
          </Pane>
        )}
        {show('run') && (
          <Pane title={sess ? sess.title : 'Run'} aside={sess && <span className="flex items-center gap-1.5"><TaskDot state={sess.state} /> {TASK_LABEL[sess.state]}</span>} className="flex-1">
            <div className="flex flex-col gap-4 p-1">
              <TreeNode node={RUN_TREE} selected={node} onSelect={setNode} />
              <div className="flex flex-col gap-1">
                <h3 className="px-1 text-xs font-medium text-fg-muted">Live tool calls</h3>
                <ol aria-label="Tool calls" className="flex flex-col rounded-md border border-border bg-bg font-mono text-xs">
                  {TOOL_LOG.map((l) => (
                    <li key={l.id} className="flex items-center gap-2 border-b border-border px-2 py-1.5 last:border-b-0">
                      <span className="shrink-0 text-fg-subtle tabular-nums">{l.at}</span>
                      <span className="shrink-0 text-fg">{l.tool}</span>
                      <span className="min-w-0 flex-1 truncate text-fg-muted">{l.arg}</span>
                      {l.ok ? <Check className="size-3 shrink-0 text-fg-subtle" /> : <StatusDot state="waiting" />}
                    </li>
                  ))}
                </ol>
              </div>
              <FlowGate />
            </div>
          </Pane>
        )}
        {show('files') && (
          <Pane title="Workspace" className={cn(isMobile ? 'flex-1' : 'w-80 shrink-0 border-l border-border')}>
            <ul aria-label="Workspace files" className="flex flex-col gap-0.5 pb-2">
              {WORKSPACE.map((f) => {
                const Icon = FILE_ICON[f.kind];
                const [dir, name] = [f.path.slice(0, f.path.lastIndexOf('/')), f.path.slice(f.path.lastIndexOf('/') + 1)];
                return (
                  <li key={f.path}>
                    <button type="button" aria-pressed={file === f.path} onClick={() => setFile(f.path)} className={cn('flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-hover', file === f.path && 'bg-selected')}>
                      <Icon className="size-4 shrink-0 text-fg-muted" strokeWidth={1.75} />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-sm">{name}</span>
                        <span className="block truncate font-mono text-xs text-fg-subtle">{dir}</span>
                      </span>
                      <span className="shrink-0 text-xs text-fg-subtle tabular-nums">{f.size}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
            <div className="flex flex-col gap-2 border-t border-border pt-2">
              <span className="truncate px-1 font-mono text-xs text-fg-subtle">{current.path}</span>
              <pre aria-label="File preview" className="overflow-x-auto rounded-md border border-border bg-bg p-3 font-mono text-xs whitespace-pre-wrap text-fg-muted">{current.preview}</pre>
              <Button size="sm" variant="outline" onClick={() => downloadText(current.path.split('/').pop()!, current.preview)}><Download /> Download</Button>
            </div>
          </Pane>
        )}
      </div>
    </div>
  );
}

export function AgentsSurface() {
  const sub = useSubroute();
  const tab: AgentTab = (AGENT_TABS as readonly string[]).includes(sub) ? (sub as AgentTab) : 'feed';
  const { setInspectorOpen, layout } = useShell();
  const mode = layout.agentMode;
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>('run');
  const [output, setOutput] = useState<AgentOutput | null>(null);
  const [channels, setChannels] = useState<string[]>([...CHANNELS]);
  const [focusTask, setFocusTask] = useState<string | null>(null);

  const openInspector = (t: InspectorTab) => { setInspectorTab(t); setInspectorOpen(true); };
  // The header counts the real code tasks only; the rest of the page is sample data.
  const live = useActiveTasks();
  const needsYou = live.needsYou;
  const running = live.tasks.filter((t) => t.status === 'running').length;
  const onTask = (id: string) => { setFocusTask(id); go('agents', 'tasks'); };
  const inspector = <Inspector tab={inspectorTab} onTab={setInspectorTab} output={output} />;

  const header = (
    <header className="flex items-center gap-3">
      <NoeviaMark className="size-7 text-fg" />
      <div className="min-w-0 flex-1">
        <h1 className="font-display text-display leading-none">Agents</h1>
        <p className="mt-1 flex items-center gap-1.5 text-xs text-fg-subtle">
          <StatusDot state={running > 0 ? 'running' : 'idle'} /> {live.restricted ? 'Live code tasks are shown to administrators' : `${running} code ${running === 1 ? 'task' : 'tasks'} running · ${needsYou} ${needsYou === 1 ? 'needs' : 'need'} you`}
        </p>
      </div>
    </header>
  );

  const tabBody = (t: AgentTab) => (
    <>
      {t === 'feed' && (
        <FeedTab channels={channels} onAddChannel={(c) => setChannels((cs) => (cs.includes(c) ? cs : [...cs, c]))} onTask={onTask} onBrowser={() => openInspector('desktop')} />
      )}
      {t === 'tasks' && <TasksTab channels={channels} focus={focusTask} onOpenRun={() => openInspector('run')} />}
      {t === 'outputs' && <OutputsTab selected={output?.id ?? null} onOpen={(o) => { setOutput(o); openInspector('output'); }} />}
      {t === 'access' && <AccessTab />}
    </>
  );

  // Minimal Stream and Operator Console: Tasks, Outputs and Access stay one click away in the
  // header menu, and open as a page with a way back; Daily brief (agents/feed) lands on the stream.
  const pageLinks = (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon-sm" aria-label="Tasks, outputs and access"><MoreHorizontal /></Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuItem onSelect={() => go('agents', 'tasks')}><LayoutList /> Tasks</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => go('agents', 'outputs')}><FileText /> Outputs</DropdownMenuItem>
        <DropdownMenuItem onSelect={() => go('agents', 'access')}><KeyRound /> Access & connectors</DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
  const subPage = mode !== 'briefing' && tab !== 'feed' && (
    <Column width="composer" className="flex flex-col gap-4 py-6">
      <Button variant="ghost" size="sm" className="self-start" onClick={() => go('agents', 'feed')}>
        <ArrowLeft /> Back to {mode === 'stream' ? 'stream' : 'console'}
      </Button>
      <h2 className="font-display text-xl capitalize">{tab === 'access' ? 'Access & connectors' : tab}</h2>
      {tabBody(tab)}
    </Column>
  );

  if (mode === 'stream') {
    return (
      <SurfaceLayout title="Agents" preview="Sample data: the server has no agent runner, scheduler, daily brief or notifications yet, so Approve/Deny here do nothing real. Live code tasks are under Tasks." actions={<><BackgroundDots onTask={onTask} />{pageLinks}<AgentModeMenu /></>} inspectorTitle="Run" inspector={inspector}>
        {subPage || (
          <Column width="prose" className="flex flex-col gap-6 py-8">
            <StreamView onTask={onTask} onBrowser={() => openInspector('desktop')} />
          </Column>
        )}
      </SurfaceLayout>
    );
  }

  if (mode === 'console') {
    return (
      <SurfaceLayout title="Agents · Operator Console" preview="Sample data: the server has no agent runner, scheduler, daily brief or notifications yet, so Approve/Deny here do nothing real. Live code tasks are under Tasks." actions={<>{pageLinks}<AgentModeMenu /></>} bare={!subPage} inspectorTitle="Run" inspector={subPage ? inspector : undefined}>
        {subPage || <ConsoleView focus={focusTask} />}
      </SurfaceLayout>
    );
  }

  return (
    <SurfaceLayout title="Agents" preview="Sample data: the server has no agent runner, scheduler, daily brief or notifications yet, so Approve/Deny here do nothing real. Live code tasks are under Tasks." actions={<AgentModeMenu />} inspectorTitle="Run" inspector={inspector}>
      <Column width="composer" className="flex flex-col gap-6 py-8">
        {header}
        <Tabs value={tab} onValueChange={(v) => go('agents', v)}>
          <TabsList>
            <TabsTrigger value="feed">Feed {needsYou > 0 && <Badge>{needsYou}</Badge>}</TabsTrigger>
            <TabsTrigger value="tasks">Tasks</TabsTrigger>
            <TabsTrigger value="outputs">Outputs</TabsTrigger>
            <TabsTrigger value="access">Access</TabsTrigger>
          </TabsList>
          <TabsContent value="feed">{tabBody('feed')}</TabsContent>
          <TabsContent value="tasks">{tabBody('tasks')}</TabsContent>
          <TabsContent value="outputs">{tabBody('outputs')}</TabsContent>
          <TabsContent value="access">{tabBody('access')}</TabsContent>
        </Tabs>
      </Column>
    </SurfaceLayout>
  );
}
