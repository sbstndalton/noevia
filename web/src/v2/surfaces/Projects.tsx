import { useMemo, useState } from 'react';
import { plainError } from '../lib/errors';
import { ArrowLeft, FileText, Folder, Link2, Lock, MoreHorizontal, Plus, Search, Server, Sparkles, UtensilsCrossed, type LucideIcon } from 'lucide-react';
import { cn } from '../lib/utils';
import { useIsMobile } from '../lib/use-mobile';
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
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../components/ui/dialog';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { VAULT, VAULT_DIFF, type VaultFile } from '../data/mock';
import { go, useSubroute } from '../shell/routes';
import { Composer } from '../components/Composer';
import { uid } from '../data/use-chat';
import { queueProjectChat } from '../data/new-chat';
import { shortAge, useWorkspace } from '../data/workspace';
import { useShowUnfinished } from '../lib/unfinished';
import { createProject, deleteProject } from '../../api';
import type { Project } from '../../types';

const PROJECT_ICON: Record<string, LucideIcon> = {
  server: Server,
  sparkles: Sparkles,
  utensils: UtensilsCrossed,
};

function NewProjectDialog({ open, onOpenChange, onCreated }: { open: boolean; onOpenChange: (o: boolean) => void; onCreated: (p: Project) => void }) {
  const { refresh } = useWorkspace();
  const [name, setName] = useState('');
  const [goal, setGoal] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    if (!name.trim() || busy) return;
    setBusy(true); setError(null);
    try {
      const p = await createProject({ name: name.trim(), goal: goal.trim() || undefined });
      await refresh();
      setName(''); setGoal('');
      onOpenChange(false);
      onCreated(p);
    } catch (e) {
      setError(plainError(e, 'Could not create the project.'));
    } finally { setBusy(false); }
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader><DialogTitle>New project</DialogTitle><DialogDescription>A project groups chats, instructions and files.</DialogDescription></DialogHeader>
        <form className="flex flex-col gap-3" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
          <label className="flex flex-col gap-1 text-sm">Name<Input value={name} onChange={(e) => setName(e.target.value)} autoFocus maxLength={80} aria-label="Project name" /></label>
          <label className="flex flex-col gap-1 text-sm">What is it for? <span className="text-xs text-fg-subtle">optional</span><Textarea value={goal} onChange={(e) => setGoal(e.target.value)} rows={3} aria-label="Project goal" className="min-h-20 rounded-md border border-border px-3 py-2 text-sm focus-visible:border-brand" /></label>
          {error && <p role="alert" className="text-sm text-danger">{error}</p>}
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={() => onOpenChange(false)}>Cancel</Button>
            <Button type="submit" variant="brand" disabled={!name.trim() || busy}>{busy ? 'Creating…' : 'Create project'}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Library({ onOpen, onNew }: { onOpen: (p: Project) => void; onNew: () => void }) {
  const { projects, loaded, error, refresh } = useWorkspace();
  const [query, setQuery] = useState('');
  const [doomed, setDoomed] = useState<Project | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const live = useMemo(() => projects.filter((p) => !p.archived).sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned)), [projects]);
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return q ? live.filter((p) => p.name.toLowerCase().includes(q) || (p.goal || '').toLowerCase().includes(q)) : live;
  }, [query, live]);
  const remove = async () => {
    if (!doomed) return;
    try { await deleteProject(doomed.id); setDoomed(null); await refresh(); } catch (e) { setFailure(plainError(e, 'Could not delete the project.')); setDoomed(null); }
  };
  return (
    <Column width="page" className="flex flex-col gap-6 py-10">
      <h1 className="font-display text-display">Projects</h1>
      {/* Tabs, search, sort and New share one row; no control sits inside the title (#413). */}
      <div className="flex flex-wrap items-center gap-2">
        <label className="flex h-control flex-1 items-center gap-2 rounded-md border border-border px-3 focus-within:border-brand">
          <Search className="size-4 shrink-0 text-fg-subtle" />
          <Input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Search projects" className="h-auto border-0 px-0" aria-label="Search projects" />
        </label>
        <Button onClick={onNew}><Plus /> New project</Button>
      </div>
      {(error || failure) && <p role="alert" className="text-sm text-danger">{failure || error}</p>}
      <div className="grid gap-3 md:grid-cols-2 lg:grid-cols-3">
        {filtered.map((p) => {
          const Icon = PROJECT_ICON[p.icon ?? ''] ?? Folder;
          const last = Math.max(0, ...(p.chats || []).map((c) => c.updatedAt || 0));
          return (
            <Card key={p.id} className="cursor-pointer transition-colors duration-instant hover:bg-hover" onClick={() => onOpen(p)}>
              <CardHeader>
                <span className="flex min-w-0 items-center gap-2">
                  <Icon className="size-4 shrink-0 text-brand" strokeWidth={1.75} />
                  <CardTitle className="truncate">{p.name}</CardTitle>
                </span>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild onClick={(e) => e.stopPropagation()}>
                    <Button variant="ghost" size="icon-sm" aria-label={`${p.name} actions`}><MoreHorizontal /></Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" onClick={(e) => e.stopPropagation()}>
                    <DropdownMenuItem onSelect={() => onOpen(p)}>Open</DropdownMenuItem>
                    <DropdownMenuItem onSelect={() => setDoomed(p)}>Delete project…</DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </CardHeader>
              <p className="line-clamp-2 break-words text-sm text-fg-muted">{p.goal || 'No description yet.'}</p>
              <div className="flex items-center justify-between gap-2 pt-1 text-xs text-fg-subtle">
                <span>{(p.chats || []).length} {(p.chats || []).length === 1 ? 'chat' : 'chats'} · {(p.files || []).length} {(p.files || []).length === 1 ? 'file' : 'files'}</span>
                <span>{last ? shortAge(last) : ''}</span>
              </div>
            </Card>
          );
        })}
        {loaded && live.length === 0 && !query && <p className="col-span-full py-6 text-center text-sm text-fg-subtle">No projects yet. Create one to group chats, instructions and files.</p>}
        {filtered.length === 0 && query && (
          <p className="col-span-full py-6 text-center text-sm text-fg-subtle">No projects match “{query}”.</p>
        )}
      </div>
      <AlertDialog open={!!doomed} onOpenChange={(o) => { if (!o) setDoomed(null); }}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete “{doomed?.name}”?</AlertDialogTitle>
            <AlertDialogDescription>This removes the project, its chats and its files from Noevia. It cannot be undone.</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => void remove()}>Delete project</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Column>
  );
}

function CardStack({ project }: { project: Project }) {
  return (
    <div className="flex flex-col gap-3">
      <Card>
        <CardHeader><CardTitle>Instructions</CardTitle></CardHeader>
        <p className="whitespace-pre-wrap break-words text-sm text-fg-muted">{project.instructions?.trim() || 'No instructions yet. Add them in the classic project page.'}</p>
      </Card>
      <Card>
        <CardHeader><CardTitle>Memory</CardTitle><Badge variant="outline"><Lock /> Only you</Badge></CardHeader>
        <CardContent>
          {(project.memories || []).length === 0 && <span className="text-sm text-fg-subtle">Nothing remembered yet.</span>}
          {(project.memories || []).map((m, i) => (
            <span key={i} className="flex items-start gap-2 text-sm text-fg-muted"><FileText className="mt-0.5 size-4 shrink-0" /><span className="break-words">{m}</span></span>
          ))}
        </CardContent>
      </Card>
      <Card>
        <CardHeader><CardTitle>Context</CardTitle></CardHeader>
        {(project.files || []).length === 0 && <span className="text-sm text-fg-subtle">No files or sources yet.</span>}
        {(project.files || []).map((f) => (
          <span key={f.name} className="flex items-center gap-2 text-sm text-fg-muted"><Folder className="size-4 shrink-0" /><span className="truncate">{f.name}</span></span>
        ))}
      </Card>
    </div>
  );
}

function ProjectHome({ project }: { project: Project }) {
  const chats = [...(project.chats || [])].sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0)).slice(0, 8);
  return (
    <Column width="page" className="grid grid-cols-1 gap-8 py-10 lg:grid-cols-3">
      <div className="flex min-w-0 flex-col gap-6 lg:col-span-2">
        <div>
          <h1 className="break-words font-display text-display">{project.name}</h1>
          <p className="break-words text-sm text-fg-muted">{project.goal || 'No description yet.'}</p>
        </div>
        <Composer placeholder={`Ask about ${project.name}…`} project={project} onSend={(text) => { const id = uid(); queueProjectChat({ chatId: id, projectId: project.id, text }); go('chat', id); }} />
        <div className="flex flex-col">
          <h2 className="pb-2 text-sm font-medium">Chats</h2>
          {chats.length === 0 && <p className="border-t border-border py-3 text-sm text-fg-subtle">No chats in this project yet. Ask something above to start one.</p>}
          {chats.map((c) => (
            <button key={c.id} type="button" onClick={() => go('chat', c.id)} className="flex items-center gap-3 border-t border-border py-3 text-left hover:bg-hover">
              <span className="flex-1 truncate text-sm">{c.title || 'Untitled chat'}</span>
              <span className="text-xs text-fg-subtle">{shortAge(c.updatedAt || 0)}</span>
            </button>
          ))}
        </div>
      </div>
      <CardStack project={project} />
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
            <button key={lf.path} type="button" onClick={() => onPick(lf)} className="min-h-8 rounded-full border border-border px-2.5 py-0.5 text-xs text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg">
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
  const sub = useSubroute();
  const { projects } = useWorkspace();
  const unfinished = useShowUnfinished();
  const [pickedView, setView] = useState<'home' | 'vault'>('home');
  // The Vault (sample notes, an editor that keeps nothing, a made-up proposed change) is an unfinished feature.
  const view = unfinished ? pickedView : 'home';
  const [file, setFile] = useState<VaultFile>(VAULT[0]);
  const project = sub && sub !== 'new' ? projects.find((p) => p.id === sub) ?? null : null;
  const dialog = <NewProjectDialog open={sub === 'new'} onOpenChange={(o) => { if (!o) go('projects'); }} onCreated={(p) => go('projects', p.id)} />;

  if (!project) {
    return <SurfaceLayout title="Projects"><Library onOpen={(p) => { setView('home'); go('projects', p.id); }} onNew={() => go('projects', 'new')} />{dialog}</SurfaceLayout>;
  }

  const switcher = !unfinished ? null : (
    <Tabs value={view} onValueChange={(v) => setView(v as 'home' | 'vault')} className="gap-0">
      <TabsList>
        <TabsTrigger value="home">Home</TabsTrigger>
        <TabsTrigger value="vault">Vault</TabsTrigger>
      </TabsList>
    </Tabs>
  );

  const title = (
    <span className="flex items-center gap-1">
      <Button variant="ghost" size="icon-sm" aria-label="All projects" onClick={() => go('projects')}><ArrowLeft /></Button>
      {project.name}
    </span>
  );

  if (view === 'home') {
    // On a phone the Home / Vault switch sits under the bar, so the project name is not squeezed to a few letters.
    return <SurfaceLayout title={title} actions={isMobile || !switcher ? undefined : switcher}>{isMobile && switcher && <div className="px-4 pt-3">{switcher}</div>}<ProjectHome project={project} />{dialog}</SurfaceLayout>;
  }

  return (
    <SurfaceLayout
      title={title}
      actions={isMobile || !switcher ? undefined : switcher}
      preview="The Vault shows sample notes and a sample proposed change. Your project's real files are listed under Context on the Home tab."
      inspectorTitle="Links and inbox"
      inspector={<VaultSide file={file} onPick={setFile} />}
      bare
    >
      {isMobile && switcher && <div className="shrink-0 border-b border-border px-4 py-2">{switcher}</div>}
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
