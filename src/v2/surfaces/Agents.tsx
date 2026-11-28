import { useEffect, useRef, useState } from 'react';
import { Check, ChevronDown, ChevronRight, Globe, Hand, Monitor, Plus, Search, Shield, ShieldCheck, ShieldOff } from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile } from '../lib/use-mobile';
import { Composer } from '../components/Composer';
import { StatusDot } from '../components/StatusDot';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '../components/ui/card';
import { Switch } from '../components/ui/switch';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../components/ui/select';
import { RadioGroup, RadioGroupItem } from '../components/ui/radio-group';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../components/ui/tabs';
import { Popover, PopoverContent, PopoverTrigger } from '../components/ui/popover';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from '../components/ui/drawer';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '../components/ui/collapsible';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { AGENTS, HARNESSES, MODELS, NEEDS_YOU, PROJECTS, PROVIDERS, ROUTINES, RUN_TREE, type RunNode } from '../data/mock';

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
function HarnessChooser({ value, onChange, onStart, onCancel }: { value: string; onChange: (v: string) => void; onStart: () => void; onCancel: () => void }) {
  const local = HARNESSES.filter((h) => h.group === 'local');
  const subs = PROVIDERS.filter((p) => p.id !== 'local-b50');
  // The chooser grows the composer upward; on small screens that pushes it above the fold, so
  // bring it into view when it first appears.
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.scrollIntoView({ block: 'nearest' }); }, []);
  return (
    <div ref={ref} className="flex scroll-my-4 flex-col gap-3 rounded-md border border-border p-3" role="group" aria-label="Run this with">
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm font-medium">Run this with…</span>
        <label className="flex items-center gap-2 text-xs text-fg-muted">
          <Switch aria-label="Remember for this project" /> remember for this project
        </label>
      </div>
      <RadioGroup value={value} onValueChange={onChange} className="grid gap-3 md:grid-cols-2">
        <div className="flex flex-col gap-1 rounded-md bg-surface p-2">
          <span className="px-1 text-xs text-fg-subtle">Local</span>
          {local.map((h) => (
            <label key={h.id} className="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1 hover:bg-hover">
              <RadioGroupItem value={h.id} aria-label={h.name} />
              <span className="flex-1 text-sm">{h.name} <span className="text-xs text-fg-subtle">· {h.hint}</span></span>
            </label>
          ))}
          <span className="px-1 pt-1 text-xs text-fg-muted">model: {MODELS[0].name} <ChevronDown className="inline size-3" /></span>
        </div>
        <div className="flex flex-col gap-1 rounded-md bg-surface p-2">
          <span className="px-1 text-xs text-fg-subtle">Your subscriptions</span>
          {subs.map((p) => (
            <label key={p.id} className={cn('flex items-center gap-2 rounded-md px-1 py-1', p.state === 'connected' ? 'cursor-pointer hover:bg-hover' : 'opacity-70')}>
              <RadioGroupItem value={p.id} aria-label={p.name} disabled={p.state !== 'connected'} />
              <span className="flex-1 text-sm">{p.name}</span>
              <StatusDot state={p.state} />
              <span className="text-xs text-fg-subtle">{p.state === 'connected' ? 'connected' : 'connect…'}</span>
            </label>
          ))}
          <span className="px-1 pt-1 text-xs text-fg-subtle">uses your plan · no API key stored</span>
        </div>
      </RadioGroup>
      <div className="flex justify-end gap-2">
        <Button variant="ghost" size="sm" onClick={onCancel}>Cancel</Button>
        <Button size="sm" onClick={onStart}>Start ↵</Button>
      </div>
    </div>
  );
}

function TreeNode({ node, depth = 0 }: { node: RunNode; depth?: number }) {
  const [open, setOpen] = useState(true);
  const hasKids = !!node.children?.length;
  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      <div className={cn('flex items-center gap-2 rounded-md py-1 text-sm', depth > 0 && 'border-l border-border pl-3')}>
        {hasKids ? (
          <CollapsibleTrigger aria-label={open ? 'Collapse' : 'Expand'} className="text-fg-subtle hover:text-fg">
            <ChevronRight className={cn('size-3.5 transition-transform duration-fast', open && 'rotate-90')} />
          </CollapsibleTrigger>
        ) : <span className="w-3.5" />}
        <StatusDot state={node.status} />
        <span className="flex-1 truncate">{node.label}</span>
        <span className="text-xs text-fg-subtle">{node.tools} tools · {node.elapsed}</span>
      </div>
      {hasKids && (
        <CollapsibleContent className="ml-4 flex flex-col">
          {node.children!.map((c) => <TreeNode key={c.id} node={c} depth={depth + 1} />)}
        </CollapsibleContent>
      )}
    </Collapsible>
  );
}

/** Right-inspector Remote Browser / Desktop Container panel. */
function RemoteDesktop() {
  const [control, setControl] = useState(false);
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2 text-sm">
        <Monitor className="size-4 text-fg-muted" strokeWidth={1.75} />
        <span className="flex-1">Desktop container</span>
        <Badge variant={control ? 'warning' : 'outline'}>{control ? 'You have control' : 'Agent driving'}</Badge>
      </div>
      <div className="flex aspect-video flex-col overflow-hidden rounded-md border border-border bg-bg">
        <div className="flex h-7 shrink-0 items-center gap-2 border-b border-border px-2 text-xs text-fg-subtle">
          <Globe className="size-3.5" /> searx.local/search?q=llama.cpp+--fit
        </div>
        <div className="flex flex-1 items-center justify-center p-4 text-center text-xs text-fg-subtle">
          Live view of the sandboxed browser appears here in Phase 3.
        </div>
      </div>
      <label className="flex items-center justify-between gap-3 text-sm">
        <span className="flex items-center gap-2"><Hand className="size-4 text-fg-muted" strokeWidth={1.75} /> Take control</span>
        <Switch checked={control} onCheckedChange={setControl} aria-label="Take control" />
      </label>
      <div className="flex items-center gap-2 rounded-md bg-bg px-3 py-2 text-xs text-fg-muted">
        <Search className="size-3.5" />
        <span className="flex-1">Search: SearXNG, self-hosted</span>
        <StatusDot state="connected" />
        <span>no API key</span>
      </div>
    </div>
  );
}

function Inspector() {
  return (
    <Tabs defaultValue="run">
      <TabsList>
        <TabsTrigger value="run">Run tree</TabsTrigger>
        <TabsTrigger value="desktop">Remote browser</TabsTrigger>
      </TabsList>
      <TabsContent value="run" className="flex flex-col gap-1"><TreeNode node={RUN_TREE} /></TabsContent>
      <TabsContent value="desktop"><RemoteDesktop /></TabsContent>
    </Tabs>
  );
}

function Home() {
  return (
    <Tabs defaultValue="roster">
      <TabsList>
        <TabsTrigger value="roster">Roster</TabsTrigger>
        <TabsTrigger value="routines">Routines</TabsTrigger>
        <TabsTrigger value="providers">Providers</TabsTrigger>
      </TabsList>
      <TabsContent value="roster" className="flex flex-col gap-4">
        <Card>
          <CardHeader><CardTitle>Needs you</CardTitle><Badge>{NEEDS_YOU.length}</Badge></CardHeader>
          <CardContent>
            {NEEDS_YOU.map((n) => (
              <div key={n.id} className="flex items-start gap-3 border-t border-border pt-2 first:border-t-0 first:pt-0 md:items-center">
                <span className="flex-1 text-sm"><span className="font-medium">{n.agent}</span> <span className="text-fg-muted">{n.what}</span></span>
                <div className="flex shrink-0 gap-1">
                  <Button size="sm" variant="secondary">Review</Button>
                </div>
              </div>
            ))}
          </CardContent>
        </Card>
        <div className="flex flex-col">
          {AGENTS.map((a) => (
            <button key={a.id} type="button" className="flex items-center gap-3 rounded-md px-2 py-2 text-left hover:bg-hover">
              <span aria-hidden className="flex size-8 items-center justify-center rounded-full bg-selected text-sm font-medium">{a.name[0]}</span>
              <span className="flex-1">
                <span className="block text-sm font-medium">{a.name}</span>
                <span className="block text-xs text-fg-subtle">{a.role}</span>
              </span>
              <StatusDot state={a.status} />
              <span className="w-28 text-right text-xs text-fg-subtle">{a.last}</span>
            </button>
          ))}
          <Button variant="ghost" className="justify-start"><Plus /> New agent</Button>
        </div>
      </TabsContent>
      <TabsContent value="routines" className="flex flex-col">
        {ROUTINES.map((r) => (
          <div key={r.id} className="flex items-center gap-3 border-b border-border py-3 last:border-b-0">
            <span className="flex-1">
              <span className="block text-sm font-medium">{r.name}</span>
              <span className="block text-xs text-fg-subtle">{r.schedule} · to {r.target}</span>
            </span>
            <Switch defaultChecked={r.on} aria-label={`${r.name} on`} />
          </div>
        ))}
      </TabsContent>
      <TabsContent value="providers" className="grid gap-3 md:grid-cols-2">
        {PROVIDERS.map((p) => (
          <Card key={p.id}>
            <CardHeader><CardTitle>{p.name}</CardTitle><StatusDot state={p.state} /></CardHeader>
            <CardDescription>{p.note}</CardDescription>
            {p.state === 'disconnected' && <Button size="sm" variant="outline" className="w-fit">Connect</Button>}
          </Card>
        ))}
      </TabsContent>
    </Tabs>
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
      {started && (
        <Card className="border-warning">
          <CardHeader><CardTitle>Researcher wants to write a file</CardTitle><StatusDot state="waiting" /></CardHeader>
          <pre className="overflow-x-auto rounded-md bg-bg p-2 font-mono text-xs text-fg-muted">{`write_file\n  path: HomeLab/pages/weekly-2026-48.md\n  bytes: 1,284`}</pre>
          <div className="flex flex-wrap gap-2">
            <Button size="sm">Approve once</Button>
            <Button size="sm" variant="secondary">Always for this run</Button>
            <Button size="sm" variant="ghost">Deny</Button>
          </div>
        </Card>
      )}
    </div>
  );
}

export function AgentsSurface() {
  const [approval, setApproval] = useState<Approval>('manual');
  const [project, setProject] = useState(PROJECTS[0].name);
  const [pending, setPending] = useState<string | null>(null);
  const [harness, setHarness] = useState('noevia');
  const [run, setRun] = useState<{ harness: string; task: string } | null>(null);

  const chip = run && (HARNESSES.find((h) => h.id === run.harness)?.name ?? PROVIDERS.find((p) => p.id === run.harness)?.name);

  return (
    <SurfaceLayout
      title={run ? <span className="flex items-center gap-2">Agent run <Badge variant="outline">{chip}</Badge></span> : 'Agents'}
      actions={run ? <Button size="sm" variant="ghost" onClick={() => setRun(null)}>All agents</Button> : null}
      inspectorTitle="Run"
      inspector={<Inspector />}
    >
      <Column width="composer" className="flex flex-col gap-8 py-10">
        {run ? <RunView {...run} /> : <h1 className="font-display text-display">What should we run?</h1>}
        <Composer
          placeholder={run ? 'Message the agent…' : 'Describe a task for an agent…'}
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
            </>
          }
          chips={<ApprovalChip value={approval} onChange={setApproval} />}
          inline={pending !== null && !run ? (
            <HarnessChooser
              value={harness}
              onChange={setHarness}
              onCancel={() => setPending(null)}
              onStart={() => { setRun({ harness, task: pending }); setPending(null); }}
            />
          ) : undefined}
          onSend={(t) => (run ? undefined : setPending(t))}
        />
        {!run && <Home />}
      </Column>
    </SurfaceLayout>
  );
}
