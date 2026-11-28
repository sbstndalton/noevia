import { useMemo, useState } from 'react';
import { ArrowLeft, Calendar, FileText, Folder, Link2, Lock, MoreHorizontal, Pencil, Plus, Search, Server, Sparkles, UtensilsCrossed, type LucideIcon } from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile } from '../lib/use-mobile';
import { Composer } from '../components/Composer';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { Card, CardContent, CardHeader, CardTitle } from '../components/ui/card';
import { Input } from '../components/ui/input';
import { Textarea } from '../components/ui/textarea';
import { ScrollArea } from '../components/ui/scroll-area';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../components/ui/tabs';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '../components/ui/dropdown-menu';
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from '../components/ui/resizable';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { PROJECTS, RECENT_CHATS, ROUTINES, VAULT, VAULT_DIFF, type VaultFile } from '../data/mock';

type Project = (typeof PROJECTS)[number];

const PROJECT_ICON: Record<string, LucideIcon> = {
  homelab: Server,
  noevia: Sparkles,
  kitchen: UtensilsCrossed,
};

function Library({ onOpen }: { onOpen: (p: Project) => void }) {
  const [query, setQuery] = useState('');
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? PROJECTS.filter((p) => p.name.toLowerCase().includes(q) || p.description.toLowerCase().includes(q)) : PROJECTS;
  }, [query]);
  return (
    <Column width="page" className="flex flex-col gap-6 py-10">
      <h1 className="font-display text-display">Projects</h1>
      {/* Tabs, search, sort and New share one row; no control sits inside the title (#413). */}
      <div className="flex flex-wrap items-center gap-2">
        <label className="flex h-control flex-1 items-center gap-2 rounded-md border border-border px-3 focus-within:border-brand">
          <Search className="size-4 shrink-0 text-fg-subtle" />
          <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search projects" className="h-auto border-0 px-0" aria-label="Search projects" />
        </label>
        <Button><Plus /> New project</Button>
      </div>
      <div className="grid gap-3 md:grid-cols-2 lg:grid-cols-3">
        {filtered.map((p) => {
          const Icon = PROJECT_ICON[p.id] ?? Folder;
          return (
            <Card key={p.id} className="cursor-pointer transition-colors duration-instant hover:bg-hover" onClick={() => onOpen(p)}>
              <CardHeader>
                <span className="flex items-center gap-2">
                  <Icon className="size-4 shrink-0 text-brand" strokeWidth={1.75} />
                  <CardTitle>{p.name}</CardTitle>
                </span>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild onClick={(e) => e.stopPropagation()}>
                    <Button variant="ghost" size="icon-sm" aria-label={`${p.name} actions`}><MoreHorizontal /></Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" onClick={(e) => e.stopPropagation()}>
                    <DropdownMenuItem>Pin</DropdownMenuItem>
                    <DropdownMenuItem>Edit project</DropdownMenuItem>
                    <DropdownMenuItem>Archive</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </CardHeader>
              <p className="text-sm text-fg-muted">{p.description}</p>
              <div className="flex items-center justify-between gap-2 pt-1 text-xs text-fg-subtle">
                <span>{p.last}</span>
                {p.id === 'homelab' && <Badge variant="outline">1 diff</Badge>}
              </div>
            </Card>
          );
        })}
        {filtered.length === 0 && (
          <p className="col-span-full py-6 text-center text-sm text-fg-subtle">No projects match “{query}”.</p>
        )}
      </div>
    </Column>
  );
}

function CardStack() {
  return (
    <div className="flex flex-col gap-3">
      <Card>
        <CardHeader><CardTitle>Instructions</CardTitle><Button variant="ghost" size="icon-sm" aria-label="Edit instructions"><Pencil /></Button></CardHeader>
        <p className="text-sm text-fg-muted">Prefer local models. Keep notes in plain Markdown.</p>
      </Card>
      <Card>
        <CardHeader><CardTitle>Memory</CardTitle><Badge variant="outline"><Lock /> Only you</Badge></CardHeader>
        <CardContent>
          {['preferences.md', 'hardware.md'].map((f) => (
            <span key={f} className="flex items-center gap-2 text-sm text-fg-muted"><FileText className="size-4" />{f}</span>
          ))}
        </CardContent>
      </Card>
      <Card>
        <CardHeader><CardTitle>Context</CardTitle><Button variant="ghost" size="icon-sm" aria-label="Add context"><Plus /></Button></CardHeader>
        <span className="flex items-center gap-2 text-sm text-fg-muted"><Folder className="size-4" />vault/</span>
      </Card>
      <Card>
        <CardHeader><CardTitle>Scheduled</CardTitle><Button variant="ghost" size="icon-sm" aria-label="Add schedule"><Plus /></Button></CardHeader>
        {ROUTINES.slice(1, 2).map((r) => (
          <span key={r.id} className="flex items-center gap-2 text-sm text-fg-muted"><Calendar className="size-4" />{r.name} · {r.schedule}</span>
        ))}
      </Card>
    </div>
  );
}

function ProjectHome({ project }: { project: Project }) {
  return (
    <Column width="page" className="grid gap-8 py-10 lg:grid-cols-3">
      <div className="flex flex-col gap-6 lg:col-span-2">
        <div>
          <h1 className="font-display text-display">{project.name}</h1>
          <p className="text-sm text-fg-muted">{project.description}</p>
        </div>
        <Composer placeholder={`Ask about ${project.name}…`} />
        <div className="flex flex-col gap-2">
          <h2 className="text-sm font-medium">Outputs</h2>
          <div className="flex gap-2 overflow-x-auto">
            {['weekly-2026-47.md', 'kv-offload.md', 'network-map.md'].map((o) => (
              <div key={o} className="flex w-40 shrink-0 flex-col gap-1 rounded-lg border border-border p-3 text-sm">
                <FileText className="size-4 text-fg-muted" />{o}
              </div>
            ))}
          </div>
        </div>
        <div className="flex flex-col">
          <h2 className="pb-2 text-sm font-medium">Recents</h2>
          {RECENT_CHATS.filter((c) => c.project === project.name || project.name !== 'HomeLab').slice(0, 4).map((c) => (
            <div key={c.id} className="flex items-center gap-3 border-t border-border py-3">
              <span className="flex-1 truncate text-sm">{c.title}</span>
              <span className="text-xs text-fg-subtle">{c.when}</span>
            </div>
          ))}
        </div>
      </div>
      <CardStack />
    </Column>
  );
}

function properties(body: string) {
  const props: [string, string][] = [];
  const rest: string[] = [];
  for (const line of body.split('\n')) {
    const m = /^([a-z-]+):: (.*)$/.exec(line);
    if (m) props.push([m[1], m[2]]);
    else rest.push(line);
  }
  return { props, text: rest.join('\n').replace(/^\n+/, '') };
}

function FileTree({ current, onPick }: { current: string; onPick: (f: VaultFile) => void }) {
  const groups = useMemo(() => {
    const out: Record<string, VaultFile[]> = {};
    for (const f of VAULT) (out[f.path.split('/')[0]] ??= []).push(f);
    return out;
  }, []);
  return (
    <nav aria-label="Vault files" className="flex flex-col gap-3 p-2">
      {Object.entries(groups).map(([dir, files]) => (
        <div key={dir} className="flex flex-col gap-0.5">
          <span className="flex items-center gap-1.5 px-2 text-xs text-fg-subtle"><Folder className="size-3.5" />{dir}</span>
          {files.map((f) => (
            <button
              key={f.path}
              type="button"
              onClick={() => onPick(f)}
              className={cn('flex h-row items-center gap-2 rounded-md pr-2 pl-5 text-sm text-fg-muted hover:bg-hover hover:text-fg', current === f.path && 'bg-selected text-fg')}
            >
              <FileText className="size-3.5 shrink-0" /><span className="truncate">{f.title}.md</span>
            </button>
          ))}
        </div>
      ))}
    </nav>
  );
}

function Editor({ file, onPick }: { file: VaultFile; onPick: (f: VaultFile) => void }) {
  const { props, text } = properties(file.body);
  const [value, setValue] = useState(text);
  const linkedFiles = file.links.map((title) => VAULT.find((f) => f.title === title)).filter((f): f is VaultFile => !!f);
  return (
    <Column className="flex flex-col gap-4 py-8">
      <h1 className="font-display text-display">{file.title}</h1>
      {props.length > 0 && (
        <dl className="grid grid-cols-3 gap-x-4 gap-y-1 rounded-md border border-border bg-surface p-3 text-sm">
          {props.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="font-mono text-xs text-fg-subtle">{k}</dt>
              <dd className="col-span-2 text-fg-muted">{v}</dd>
            </div>
          ))}
        </dl>
      )}
      <Textarea key={file.path} value={value} onChange={(e) => setValue(e.target.value)} aria-label={`${file.title} contents`} className="min-h-40 font-mono text-sm" />
      {linkedFiles.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5 pt-1">
          <span className="flex items-center gap-1 text-xs text-fg-subtle"><Link2 className="size-3.5" /> Links</span>
          {linkedFiles.map((lf) => (
            <button key={lf.path} type="button" onClick={() => onPick(lf)} className="rounded-full border border-border px-2.5 py-0.5 text-xs text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg">
              [[{lf.title}]]
            </button>
          ))}
        </div>
      )}
      <p className="text-xs text-fg-subtle">Plain Markdown in {file.path}. Opens in Logseq or Obsidian too.</p>
    </Column>
  );
}

function Graph({ current, onPick }: { current: VaultFile; onPick: (f: VaultFile) => void }) {
  const nodes = [current.title, ...current.links];
  const cx = 140; const cy = 90;
  return (
    <div className="flex flex-col gap-2">
      <svg viewBox="0 0 280 180" role="img" aria-label={`Graph around ${current.title}`} className="w-full rounded-md border border-border bg-bg">
        {nodes.slice(1).map((n, i) => {
          const a = (i / Math.max(1, nodes.length - 1)) * Math.PI * 2;
          const x = cx + Math.cos(a) * 80; const y = cy + Math.sin(a) * 55;
          const target = VAULT.find((f) => f.title === n);
          return (
            <g key={n} className={target ? 'cursor-pointer' : undefined} onClick={() => target && onPick(target)}>
              <line x1={cx} y1={cy} x2={x} y2={y} className="stroke-border-strong" />
              <circle cx={x} cy={y} r={5} className="fill-fg-subtle transition-colors duration-instant hover:fill-brand" />
              <text x={x} y={y - 9} textAnchor="middle" className="fill-fg-muted text-xs">{n}</text>
            </g>
          );
        })}
        <circle cx={cx} cy={cy} r={7} className="fill-brand" />
        <text x={cx} y={cy + 20} textAnchor="middle" className="fill-fg text-xs font-medium">{current.title}</text>
      </svg>
      <span className="text-xs text-fg-subtle">Click a linked node to open its page.</span>
    </div>
  );
}

function DiffInbox() {
  const [decided, setDecided] = useState<null | 'approved' | 'rejected'>(null);
  const adds = VAULT_DIFF.lines.filter((l) => l.kind === 'add').length;
  const dels = VAULT_DIFF.lines.filter((l) => l.kind === 'del').length;
  return (
    <Card>
      <CardHeader>
        <CardTitle>{VAULT_DIFF.agent} proposes {adds + dels} changes</CardTitle>
        <span className="flex items-center gap-1 font-mono text-xs tabular-nums">
          <span className="text-success">+{adds}</span>
          <span className="text-danger">−{dels}</span>
        </span>
      </CardHeader>
      <div className="overflow-hidden rounded-md border border-border bg-bg">
        <div className="border-b border-border bg-surface px-2.5 py-1 font-mono text-xs text-fg-subtle">{VAULT_DIFF.file}</div>
        <pre className="overflow-x-auto py-1 font-mono text-xs">
          {VAULT_DIFF.lines.map((l, i) => (
            <div
              key={i}
              className={cn(
                'px-2.5 py-0.5',
                l.kind === 'add' && 'bg-success/10 text-success',
                l.kind === 'del' && 'bg-danger/10 text-danger line-through',
                l.kind === 'same' && 'text-fg-subtle',
              )}
            >
              {l.kind === 'add' ? '+ ' : l.kind === 'del' ? '- ' : '  '}{l.text}
            </div>
          ))}
        </pre>
      </div>
      {decided ? (
        <div className="flex items-center justify-between text-sm">
          <span className="text-fg-muted">Change {decided}.</span>
          <Button size="sm" variant="ghost" onClick={() => setDecided(null)}>Undo</Button>
        </div>
      ) : (
        <div className="flex gap-2">
          <Button size="sm" onClick={() => setDecided('approved')}>Approve</Button>
          <Button size="sm" variant="ghost" onClick={() => setDecided('rejected')}>Reject</Button>
        </div>
      )}
    </Card>
  );
}

function VaultSide({ file, onPick }: { file: VaultFile; onPick: (f: VaultFile) => void }) {
  const backlinks = VAULT.filter((f) => f.path !== file.path && f.links.includes(file.title));
  return (
    <Tabs defaultValue="backlinks">
      <TabsList>
        <TabsTrigger value="backlinks">Backlinks</TabsTrigger>
        <TabsTrigger value="graph">Graph</TabsTrigger>
        <TabsTrigger value="inbox">Inbox <Badge>1</Badge></TabsTrigger>
      </TabsList>
      <TabsContent value="backlinks" className="flex flex-col gap-1">
        {backlinks.length === 0 && <p className="text-sm text-fg-subtle">No pages link here yet.</p>}
        {backlinks.map((b) => (
          <button key={b.path} type="button" onClick={() => onPick(b)} className="flex flex-col rounded-md px-2 py-1.5 text-left hover:bg-hover">
            <span className="text-sm">{b.title}</span>
            <span className="truncate text-xs text-fg-subtle">{b.path}</span>
          </button>
        ))}
      </TabsContent>
      <TabsContent value="graph"><Graph current={file} onPick={onPick} /></TabsContent>
      <TabsContent value="inbox"><DiffInbox /></TabsContent>
    </Tabs>
  );
}

export function ProjectsSurface() {
  const isMobile = useIsMobile();
  const [project, setProject] = useState<Project | null>(null);
  const [view, setView] = useState<'home' | 'vault'>('home');
  const [file, setFile] = useState<VaultFile>(VAULT[0]);

  if (!project) {
    return <SurfaceLayout title="Projects"><Library onOpen={(p) => { setProject(p); setView('home'); }} /></SurfaceLayout>;
  }

  const switcher = (
    <Tabs value={view} onValueChange={(v) => setView(v as 'home' | 'vault')} className="gap-0">
      <TabsList>
        <TabsTrigger value="home">Home</TabsTrigger>
        <TabsTrigger value="vault">Vault</TabsTrigger>
      </TabsList>
    </Tabs>
  );

  const title = (
    <span className="flex items-center gap-1">
      <Button variant="ghost" size="icon-sm" aria-label="All projects" onClick={() => setProject(null)}><ArrowLeft /></Button>
      {project.name}
    </span>
  );

  if (view === 'home') {
    return <SurfaceLayout title={title} actions={switcher}><ProjectHome project={project} /></SurfaceLayout>;
  }

  return (
    <SurfaceLayout
      title={title}
      actions={switcher}
      inspectorTitle="Links and inbox"
      inspector={<VaultSide file={file} onPick={setFile} />}
      bare
    >
      {isMobile ? (
        <ScrollArea className="flex-1">
          <div className="border-b border-border"><FileTree current={file.path} onPick={setFile} /></div>
          <Editor key={file.path} file={file} onPick={setFile} />
        </ScrollArea>
      ) : (
        <ResizablePanelGroup orientation="horizontal" id="noevia-vault">
          <ResizablePanel id="tree" defaultSize="240px" minSize="180px" maxSize="360px">
            <ScrollArea className="size-full bg-surface"><FileTree current={file.path} onPick={setFile} /></ScrollArea>
          </ResizablePanel>
          <ResizableHandle />
          <ResizablePanel id="editor">
            <ScrollArea className="size-full"><Editor key={file.path} file={file} onPick={setFile} /></ScrollArea>
          </ResizablePanel>
        </ResizablePanelGroup>
      )}
    </SurfaceLayout>
  );
}
