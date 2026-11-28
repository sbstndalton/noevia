import { useMemo, useState } from 'react';
import { ArrowLeft, Calendar, FileText, Folder, Lock, MoreHorizontal, Pencil, Plus, Search } from 'lucide-react';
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

function Library({ onOpen }: { onOpen: (p: Project) => void }) {
  return (
    <Column width="page" className="flex flex-col gap-6 py-10">
      <h1 className="font-display text-display">Projects</h1>
      {/* Tabs, search, sort and New share one row; no control sits inside the title (#413). */}
      <div className="flex flex-wrap items-center gap-2">
        <label className="flex h-control flex-1 items-center gap-2 rounded-md border border-border px-3 focus-within:border-brand">
          <Search className="size-4 shrink-0 text-fg-subtle" />
          <Input placeholder="Search projects" className="h-auto border-0 px-0" aria-label="Search projects" />
        </label>
        <Button><Plus /> New project</Button>
      </div>
      <div className="grid gap-3 md:grid-cols-2 lg:grid-cols-3">
        {PROJECTS.map((p) => (
          <Card key={p.id} className="cursor-pointer transition-colors duration-instant hover:bg-hover" onClick={() => onOpen(p)}>
            <CardHeader>
              <span className="flex items-center gap-2">
                <span aria-hidden className="size-3 rounded-sm bg-brand" />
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
            <p className="text-xs text-fg-subtle">{p.last}</p>
          </Card>
        ))}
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

function Editor({ file }: { file: VaultFile }) {
  const { props, text } = properties(file.body);
  const [value, setValue] = useState(text);
  return (
    <Column className="flex flex-col gap-4 py-8">
      <h1 className="font-display text-display">{file.title}</h1>
      {props.length > 0 && (
        <dl className="grid grid-cols-3 gap-x-4 gap-y-1 rounded-md border border-border p-3 text-sm">
          {props.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-fg-subtle">{k}</dt>
              <dd className="col-span-2 text-fg-muted">{v}</dd>
            </div>
          ))}
        </dl>
      )}
      <Textarea key={file.path} value={value} onChange={(e) => setValue(e.target.value)} aria-label={`${file.title} contents`} className="font-mono text-sm" />
      <p className="text-xs text-fg-subtle">Plain Markdown in {file.path}. Opens in Logseq or Obsidian too.</p>
    </Column>
  );
}

function Graph({ current }: { current: VaultFile }) {
  const nodes = [current.title, ...current.links];
  const cx = 140; const cy = 90;
  return (
    <svg viewBox="0 0 280 180" role="img" aria-label={`Graph around ${current.title}`} className="w-full rounded-md border border-border bg-bg">
      {nodes.slice(1).map((n, i) => {
        const a = (i / Math.max(1, nodes.length - 1)) * Math.PI * 2;
        const x = cx + Math.cos(a) * 80; const y = cy + Math.sin(a) * 55;
        return (
          <g key={n}>
            <line x1={cx} y1={cy} x2={x} y2={y} className="stroke-border-strong" />
            <circle cx={x} cy={y} r={5} className="fill-fg-subtle" />
            <text x={x} y={y - 9} textAnchor="middle" className="fill-fg-muted text-xs">{n}</text>
          </g>
        );
      })}
      <circle cx={cx} cy={cy} r={7} className="fill-brand" />
      <text x={cx} y={cy + 20} textAnchor="middle" className="fill-fg text-xs">{current.title}</text>
    </svg>
  );
}

function DiffInbox() {
  const [decided, setDecided] = useState<null | 'approved' | 'rejected'>(null);
  return (
    <Card>
      <CardHeader><CardTitle>{VAULT_DIFF.agent} proposes {VAULT_DIFF.lines.filter((l) => l.kind !== 'same').length} changes</CardTitle></CardHeader>
      <span className="font-mono text-xs text-fg-subtle">{VAULT_DIFF.file}</span>
      <pre className="overflow-x-auto rounded-md bg-bg p-2 font-mono text-xs">
        {VAULT_DIFF.lines.map((l, i) => (
          <div key={i} className={cn(l.kind === 'add' && 'text-success', l.kind === 'del' && 'text-danger line-through', l.kind === 'same' && 'text-fg-subtle')}>
            {l.kind === 'add' ? '+ ' : l.kind === 'del' ? '- ' : '  '}{l.text}
          </div>
        ))}
      </pre>
      {decided ? (
        <span className="text-sm text-fg-muted">Change {decided}.</span>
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
      <TabsContent value="graph"><Graph current={file} /></TabsContent>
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
          <Editor key={file.path} file={file} />
        </ScrollArea>
      ) : (
        <ResizablePanelGroup orientation="horizontal" id="noevia-vault">
          <ResizablePanel id="tree" defaultSize="240px" minSize="180px" maxSize="360px">
            <ScrollArea className="size-full bg-surface"><FileTree current={file.path} onPick={setFile} /></ScrollArea>
          </ResizablePanel>
          <ResizableHandle />
          <ResizablePanel id="editor">
            <ScrollArea className="size-full"><Editor key={file.path} file={file} /></ScrollArea>
          </ResizablePanel>
        </ResizablePanelGroup>
      )}
    </SurfaceLayout>
  );
}
