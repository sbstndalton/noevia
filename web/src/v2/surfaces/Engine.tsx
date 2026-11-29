import { useContext, useEffect, useState } from 'react';
import { plainError } from '../lib/errors';
import { CheckCircle2, Circle, Download, Loader2, Pause, RotateCcw, X } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
import { go, useSubroute } from '../shell/routes';
import { Card, CardHeader, CardTitle } from '../components/ui/card';
import { Input } from '../components/ui/input';
import { Progress } from '../components/ui/progress';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../components/ui/tabs';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../components/ui/select';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription,
  AlertDialogFooter, AlertDialogHeader, AlertDialogTitle, AlertDialogTrigger,
} from '../components/ui/alert-dialog';
import { StatusDot } from '../components/StatusDot';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { useShell } from '../shell/shell-context';
import { fetchInstalledModels, fetchUsage } from '../../api';
import { fetchMachines, type MachineServiceId, type MachinesView } from '../../components/machines/api';
import type { InstalledModel, UsageSummary } from '../../types';
import { useShowUnfinished } from '../lib/unfinished';
import { SessionContext } from '../data/session';
import { EngineAccessError, cancelDownloadJob, fetchAutotuneStatus, fetchDownloadJobs, type DownloadJob, type TuneStatus } from '../data/engine-api';
import { compactCount, usageGrid } from '../data/usage-grid';
import { useEngineStats } from '../data/engine-status';
import {
  AUTOTUNE_STEPS, CARD_DEFAULTS, DOWNLOADS, ENGINE_MODELS, MACHINES, SEARCH_RESULTS, USAGE_GRID, USAGE_STATS,
} from '../data/mock';

type EngineModel = InstalledModel;
const gb = (v: number | null) => (v == null ? '—' : `${v.toFixed(1)} GB`);
const ctxLabel = (v: number | null) => (v == null ? '—' : v >= 1024 ? `${Math.round(v / 1024)}K` : String(v));

/** The card with sample sampling numbers and overrides that save nothing: only with "Show unfinished features". */
function SampleModelCard({ model }: { model: EngineModel }) {
  const [values, setValues] = useState(() => Object.fromEntries(CARD_DEFAULTS.map((c) => [c.key, c.override])));
  return (
    <div className="flex flex-col gap-4">
      <div>
        <div className="break-words text-lg font-heading">{model.name}</div>
        <div className="text-xs text-fg-subtle">{gb(model.sizeGB)} · {ctxLabel(model.maxContext)} context · {model.loaded ? 'loaded' : 'not loaded'}</div>
      </div>
      <p className="rounded-md border border-border bg-surface px-3 py-2 text-xs text-fg-muted"><strong className="font-medium text-fg">Preview.</strong> The values below are sample numbers and overrides are not saved yet. Change real model settings in the classic Models page.</p>
      <div className="flex flex-col gap-2">
        {CARD_DEFAULTS.map((c) => {
          const overridden = !!values[c.key];
          return (
            <div key={c.key} className="grid grid-cols-5 items-center gap-2 text-sm">
              <span className={cn('col-span-2 flex items-center gap-1.5', overridden ? 'text-fg' : 'text-fg-muted')}>
                <span aria-hidden className={cn('size-1.5 shrink-0 rounded-full', overridden ? 'bg-brand' : 'bg-transparent')} />
                {c.key}
              </span>
              <Input
                aria-label={`${c.key} override`}
                placeholder={c.card}
                value={values[c.key]}
                onChange={(e) => setValues({ ...values, [c.key]: e.target.value })}
                className={cn('col-span-2 h-8 font-mono text-xs tabular-nums', overridden && 'border-brand/50')}
              />
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={`Reset ${c.key} to card default`}
                disabled={!overridden}
                onClick={() => setValues({ ...values, [c.key]: '' })}
              ><RotateCcw /></Button>
            </div>
          );
        })}
      </div>
    </div>
  );
}

function Models({ models, error, onPick, selected }: { models: InstalledModel[] | null; error: string | null; onPick: (m: EngineModel) => void; selected: string | null }) {
  const { setInspectorOpen } = useShell();
  if (error) return <p role="alert" className="rounded-lg border border-danger px-3 py-4 text-sm text-danger">{error}</p>;
  if (!models) return <p className="px-1 py-4 text-sm text-fg-subtle">Loading models…</p>;
  if (models.length === 0) return <p className="px-1 py-4 text-sm text-fg-subtle">No models installed yet. <a href="/models" className="text-brand underline-offset-4 hover:underline">Add one in the classic Models page.</a></p>;
  return (
    <div className="overflow-x-auto rounded-lg border border-border focus-visible:ring-2 focus-visible:ring-ring" tabIndex={0} role="region" aria-label="Installed models">
      <table className="w-full text-sm">
        <thead className="text-left text-xs text-fg-subtle">
          <tr className="border-b border-border">
            {['Name', 'Size', 'Context', 'Roles', 'Status'].map((h) => <th key={h} scope="col" className="whitespace-nowrap px-3 py-2 font-normal">{h}</th>)}
          </tr>
        </thead>
        <tbody>
          {models.map((m) => (
            <tr
              key={m.name}
              tabIndex={0}
              onClick={() => { onPick(m); setInspectorOpen(true); }}
              onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onPick(m); setInspectorOpen(true); } }}
              className={cn('cursor-pointer border-b border-border last:border-b-0 hover:bg-hover', selected === m.name && 'bg-selected')}
            >
              <td className="whitespace-nowrap px-3 py-2">{m.name}</td>
              <td className="whitespace-nowrap px-3 py-2 text-fg-muted">{gb(m.sizeGB)}</td>
              <td className="whitespace-nowrap px-3 py-2 text-fg-muted">{ctxLabel(m.maxContext)}</td>
              <td className="px-3 py-2"><span className="flex flex-wrap gap-1 whitespace-nowrap">{m.labels.map((r) => <Badge key={r} variant="outline">{r}</Badge>)}{m.suggested && <Badge variant="outline">suggested</Badge>}</span></td>
              <td className="whitespace-nowrap px-3 py-2"><span className="flex items-center gap-1.5 text-fg-muted"><StatusDot state={m.failed ? 'disconnected' : m.loaded ? 'running' : 'idle'} />{m.failed ? 'failed' : m.loaded ? 'loaded' : 'ready'}</span></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function SampleDownloads() {
  return (
    <div className="flex flex-col gap-6">
      <Input placeholder="Search Hugging Face or paste a GGUF link" aria-label="Search Hugging Face" />
      <div className="flex flex-col">
        {SEARCH_RESULTS.map((r) => (
          <div key={r.id} className="flex items-center gap-3 border-b border-border py-2 last:border-b-0">
            <span className="flex-1 truncate text-sm">{r.name}</span>
            <span className="text-xs text-fg-subtle">{r.size}</span>
            <Badge variant={r.fit.startsWith('Spills') ? 'warning' : 'success'}>{r.fit}</Badge>
            <Button size="icon-sm" variant="ghost" aria-label={`Download ${r.name}`} disabled title="Sample: downloads are not wired yet"><Download /></Button>
          </div>
        ))}
      </div>
      <div className="flex flex-col gap-3">
        <h2 className="text-sm font-medium">Active</h2>
        {DOWNLOADS.map((d) => (
          <div key={d.id} className="flex flex-col gap-1.5">
            <div className="flex items-center gap-2 text-sm">
              <span className="flex-1 truncate">{d.name}</span>
              <span className="text-xs text-fg-subtle">{d.progress}%</span>
              <Button size="icon-sm" variant="ghost" aria-label="Pause" disabled title="Sample: downloads are not wired yet"><Pause /></Button>
              <Button size="icon-sm" variant="ghost" aria-label="Cancel" disabled title="Sample: downloads are not wired yet"><X /></Button>
            </div>
            <Progress value={d.progress} aria-label={`${d.name} progress`} />
          </div>
        ))}
      </div>
    </div>
  );
}

const AUTOTUNE_CANDIDATES = [
  { id: 'c1', name: 'Cand 1 · split 52/48', prompt: '48K', pp: '612 t/s', tg: '41.2 t/s', status: 'done' as const },
  { id: 'c2', name: 'Cand 2 · split 50/50', prompt: '48K', pp: '590 t/s', tg: '43.0 t/s', status: 'leader' as const },
  { id: 'c3', name: 'Cand 3 · KV RAM spill', prompt: '48K', pp: '—', tg: 'running…', status: 'running' as const },
];

function SampleAutoTune() {
  const [requested, setRequested] = useState(false);
  return (
    <div className="flex flex-col gap-6">
      <div className="grid gap-3 md:grid-cols-3">
        {AUTOTUNE_CANDIDATES.map((c) => (
          <Card key={c.id} className={cn(c.status === 'leader' && 'border-brand/50')}>
            <CardHeader>
              <CardTitle className="text-xs font-medium">{c.name}</CardTitle>
              {c.status === 'leader' ? <Badge variant="success">Leader</Badge>
                : c.status === 'running' ? <Badge variant="outline">Running</Badge>
                : null}
            </CardHeader>
            <div className="flex items-baseline justify-between gap-2 font-mono text-xs tabular-nums">
              <span className="text-fg-subtle">pp {c.pp}</span>
              <span className="text-sm font-medium text-fg">{c.tg}</span>
            </div>
          </Card>
        ))}
      </div>
      <div className="flex flex-col gap-2">
        {AUTOTUNE_STEPS.map((s) => (
          <div key={s.id} className="flex items-center gap-2 text-sm">
            {s.state === 'done' ? <CheckCircle2 className="size-4 shrink-0 text-success" />
              : s.state === 'running' ? <Loader2 className="size-4 shrink-0 animate-spin text-brand" />
              : <Circle className="size-4 shrink-0 text-fg-subtle" />}
            <span className={cn(s.state === 'pending' && 'text-fg-muted')}>{s.label}</span>
          </div>
        ))}
      </div>
      <pre className="h-32 overflow-y-auto rounded-md border border-border bg-surface p-3 font-mono text-xs text-fg-muted">
{`[ae-plan] Qwen3.8 27B Q8_0 · 2× B50 split 52/48
[bench] cand 1  prompt 49152  pp 612 t/s  tg 41.2 t/s
[bench] cand 2  prompt 49152  pp 590 t/s  tg 43.0 t/s
[bench] cand 3  running…`}
      </pre>
      <div className="flex flex-wrap gap-2">
        <AlertDialog>
          <AlertDialogTrigger asChild><Button>Start auto-tune</Button></AlertDialogTrigger>
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>Start an auto-tune run?</AlertDialogTitle>
              <AlertDialogDescription>
                Host MS02, both B50 GPUs. About 25 minutes. Chat on local models is paused while it runs.
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>Cancel</AlertDialogCancel>
              <AlertDialogAction onClick={() => setRequested(true)}>Start run</AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        </AlertDialog>
        <Button variant="ghost" disabled title="Sample: no previous config is stored yet">Revert to last config</Button>
      </div>
      {requested && <p className="text-sm text-fg-muted">Preview only: no run was started. Phase 2 wires this to the auto-tune script.</p>}
    </div>
  );
}

function SampleMachines() {
  return (
    <div className="grid gap-3 md:grid-cols-2">
      {MACHINES.map((m) => (
        <Card key={m.id}>
          <CardHeader><CardTitle>{m.name}</CardTitle><StatusDot state="running" /></CardHeader>
          <span className="text-xs text-fg-subtle">{m.detail}</span>
          {m.gpus.map((g) => (
            <div key={g.id} className="flex flex-col gap-1">
              <span className="flex justify-between text-xs text-fg-muted"><span>{g.id}</span><span>{g.used} / {g.total} GB</span></span>
              <Progress value={(g.used / g.total) * 100} aria-label={`${g.id} memory`} />
            </div>
          ))}
          <div className="flex flex-col gap-1 pt-2">
            {Object.entries(m.parts).map(([part, model]) => (
              <div key={part} className="flex items-center justify-between text-sm">
                <span className="text-fg-muted">{part}</span>
                <Select defaultValue={model}>
                  <SelectTrigger aria-label={`${part} model`}><SelectValue /></SelectTrigger>
                  <SelectContent>
                    {['none', ...ENGINE_MODELS.map((e) => e.name)].map((n) => <SelectItem key={n} value={n}>{n}</SelectItem>)}
                  </SelectContent>
                </Select>
              </div>
            ))}
          </div>
        </Card>
      ))}
    </div>
  );
}

const HEAT = ['bg-selected', 'bg-brand/25', 'bg-brand/50', 'bg-brand/75', 'bg-brand'];

/* ── The real tabs (normal view): the server's own numbers, an honest empty state when there is nothing. ── */

function SampleUsage() {
  return (
    <Card>
      <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
        {USAGE_STATS.map((s) => (
          <div key={s.label}>
            <div className="text-xs text-fg-subtle">{s.label}</div>
            <div className="text-lg font-heading tabular-nums">{s.value}</div>
          </div>
        ))}
      </div>
      <div className="flex flex-col gap-2 border-t border-border pt-4">
        <div className="flex items-center justify-between gap-2 text-xs text-fg-subtle">
          <span>Activity · last 20 weeks</span>
          <span className="flex items-center gap-1">
            <span>Less</span>
            {HEAT.map((cls, i) => <span key={i} aria-hidden className={cn('size-2.5 rounded-sm', cls)} />)}
            <span>More</span>
          </span>
        </div>
        <div className="flex gap-1 overflow-x-auto" role="img" aria-label="Usage over the last 20 weeks">
          {USAGE_GRID[0].map((_, w) => (
            <div key={w} className="flex flex-col gap-1">
              {USAGE_GRID.map((row, d) => <span key={d} className={cn('size-3 rounded-sm', HEAT[row[w]])} />)}
            </div>
          ))}
        </div>
      </div>
    </Card>
  );
}

/** Loads once, then again every `pollMs` while `keepPolling` says so (the tab is only mounted while it is open). */
function usePolled<T>(load: () => Promise<T>, pollMs: number, keepPolling: (v: T) => boolean = () => true): { data: T | null; error: string; reload: () => void } {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState('');
  const [tick, setTick] = useState(0);
  useEffect(() => {
    let live = true;
    let timer = 0;
    let failures = 0;
    const run = () => load().then((v) => {
      if (!live) return;
      failures = 0;
      setData(v); setError('');
      if (keepPolling(v)) timer = window.setTimeout(run, pollMs);
    }).catch((e: unknown) => {
      if (!live) return;
      setError(plainError(e, 'Could not read this right now. Try again in a moment.'));
      // A dropped connection or restart must not freeze the list: keep the last good data and try again a few times.
      failures += 1;
      if (e instanceof EngineAccessError && (e.status === 401 || e.status === 403)) return;
      if (failures <= 5) timer = window.setTimeout(run, Math.min(30_000, 4000 * failures));
    });
    void run();
    return () => { live = false; window.clearTimeout(timer); };
    // `load` is a stable module function; `tick` re-reads after a change.
  }, [tick, pollMs]); // eslint-disable-line react-hooks/exhaustive-deps
  return { data, error, reload: () => setTick((n) => n + 1) };
}

const ClassicModelsLink = ({ children }: { children: string }) => <a href="/models" className="text-sm text-brand underline-offset-4 hover:underline">{children}</a>;

function RealModelCard({ model, readOnly }: { model: EngineModel; readOnly: boolean }) {
  return (
    <div className="flex flex-col gap-3">
      <div>
        <div className="break-words text-lg font-heading">{model.name}</div>
        <div className="text-xs text-fg-subtle">{gb(model.sizeGB)} · {ctxLabel(model.maxContext)} context · {model.failed ? 'failed to load' : model.loaded ? 'loaded' : 'ready'}</div>
      </div>
      {model.labels.length > 0 && <span className="flex flex-wrap gap-1">{model.labels.map((r) => <Badge key={r} variant="outline">{r}</Badge>)}</span>}
      {!readOnly && <ClassicModelsLink>Change this model's settings in the classic Models page</ClassicModelsLink>}
    </div>
  );
}

const JOB_STATUS: Record<string, string> = { queued: 'Queued', done: 'Done', canceled: 'Cancelled', cancelled: 'Cancelled' };

function RealDownloads() {
  const { data: jobs, error, reload } = usePolled(fetchDownloadJobs, 3000, (v) => v.some((j) => j.status === 'queued' || j.status === 'downloading'));
  const [failure, setFailure] = useState('');
  const [cancelling, setCancelling] = useState<string | null>(null);
  if (error && !jobs) return <p role="alert" className="rounded-lg border border-border px-3 py-4 text-sm text-fg-muted">{error}</p>;
  if (!jobs) return <p className="px-1 py-4 text-sm text-fg-subtle">Reading downloads…</p>;
  const running = (j: DownloadJob) => j.status === 'queued' || j.status === 'downloading';
  const shown = [...jobs.filter(running), ...jobs.filter((j) => !running(j)).slice(0, 5)];
  const cancel = (id: string) => { if (cancelling) return; setFailure(''); setCancelling(id); void cancelDownloadJob(id).then(reload).catch((e: unknown) => setFailure(plainError(e, 'Could not cancel.'))).finally(() => setCancelling(null)); };
  return (
    <div className="flex flex-col gap-4">
      <h2 className="text-sm font-medium">Downloads</h2>
      {shown.length === 0 && <p className="text-sm text-fg-subtle">No downloads right now.</p>}
      {failure && <p role="alert" className="text-sm text-danger">{failure}</p>}
      {shown.map((j) => (
        <div key={j.id} className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2 text-sm">
            <span className="flex-1 truncate" title={j.repo}>{j.filename || j.repo}</span>
            <span className="text-xs text-fg-subtle">
              {j.status === 'downloading' ? `${Math.round(j.pct)}%${j.etaH ? ` · ${j.etaH}` : ''}` : j.status === 'error' ? `Failed${j.error ? `: ${plainError(new Error(j.error), 'see the classic Models page')}` : ''}` : JOB_STATUS[j.status] ?? j.status}
            </span>
            {running(j) && <Button size="icon-sm" variant="ghost" disabled={cancelling !== null} aria-label={`Cancel ${j.filename || j.repo}`} onClick={() => cancel(j.id)}><X /></Button>}
          </div>
          {j.status === 'downloading' && <Progress value={j.pct} aria-label={`${j.filename} progress`} />}
        </div>
      ))}
      <ClassicModelsLink>Find and add models in the classic Models page</ClassicModelsLink>
    </div>
  );
}

function RealAutoTune({ model }: { model: string }) {
  const { data, error } = usePolled<TuneStatus>(() => fetchAutotuneStatus(model), 3000, (v) => v.job?.status === 'running');
  if (error && !data) return <p role="alert" className="rounded-lg border border-border px-3 py-4 text-sm text-fg-muted">{error}</p>;
  if (!data) return <p className="px-1 py-4 text-sm text-fg-subtle">Reading auto-tune status…</p>;
  const { history } = data;
  // A tune for another model is not this model's: the same ownership rule the classic Models page uses.
  const job = data.job && (!model || data.job.models.some((m) => m.model === model || m.base === model) || (data.job.models.length === 0 && data.job.model === model)) ? data.job : null;
  const otherRunning = !job && !!data.job && data.job.status === 'running';
  const running = job?.status === 'running';
  return (
    <div className="flex flex-col gap-4">
      <h2 className="text-sm font-medium">Auto-tune{model ? ` · ${model}` : ''}</h2>
      {!job && <p className="text-sm text-fg-subtle">{otherRunning ? 'An auto-tune is running for another model.' : 'No auto-tune is running.'}</p>}
      {job && (
        <>
          <p className="text-sm text-fg-muted">{running ? 'Running' : job.status === 'passed' || job.status === 'done' ? 'Finished' : job.status === 'failed' ? 'Failed' : job.status === 'interrupted' ? 'Interrupted' : job.status === 'cancelled' || job.status === 'canceled' ? 'Cancelled' : 'Unknown'}{job.phase ? ` · ${job.phase}` : ''}</p>
          {job.error && <p role="alert" className="text-sm text-danger">{plainError(new Error(job.error), 'The auto-tune hit a problem. See the classic Models page.')}</p>}
          <div className="flex flex-col gap-2">
            {job.steps.map((st, i) => (
              <div key={`${i}-${st.id}`} className="flex items-center gap-2 text-sm">
                {st.status === 'done' ? <CheckCircle2 className="size-4 shrink-0 text-success" />
                  : st.status === 'running' ? <Loader2 className="size-4 shrink-0 animate-spin text-brand" />
                  : <Circle className="size-4 shrink-0 text-fg-subtle" />}
                <span className={cn(st.status === 'pending' && 'text-fg-muted')}>{st.label}</span>
              </div>
            ))}
          </div>
        </>
      )}
      {history.length > 0 && (
        <div className="flex flex-col gap-1">
          <h3 className="text-xs text-fg-subtle">Earlier tunes</h3>
          {history.slice(0, 3).map((h) => (
            <span key={h.at} className="flex items-center justify-between gap-2 text-sm text-fg-muted">
              <span className="truncate">{h.specLabel || 'Tune'}</span>
              <span className="shrink-0 font-mono text-xs tabular-nums">{h.generation != null ? `${h.generation.toFixed(1)} tok/s` : ''}{h.at ? ` · ${new Date(h.at).toLocaleDateString()}` : ''}</span>
            </span>
          ))}
        </div>
      )}
      <ClassicModelsLink>Start or change a tune in the classic Models page</ClassicModelsLink>
    </div>
  );
}

const SERVICE_LABEL: Record<MachineServiceId, string> = {
  chatFast: 'Fast chat', chatSmart: 'Smart chat', chatCode: 'Code', chatCreative: 'Creative', vision: 'Vision', decision: 'Decisions',
  sensitivity: 'Privacy check', embedding: 'Search index', reranker: 'Reranker', ocr: 'Text from scans', documents: 'Documents',
};

function RealMachines() {
  const { data, error } = usePolled<MachinesView>(() => fetchMachines(), 60_000, () => false);
  if (error) return <p role="alert" className="rounded-lg border border-border px-3 py-4 text-sm text-fg-muted">{error}</p>;
  if (!data) return <p className="px-1 py-4 text-sm text-fg-subtle">Reading machines…</p>;
  if (data.machines.length === 0) return <p className="text-sm text-fg-subtle">No machines are set up.</p>;
  return (
    <div className="flex flex-col gap-3">
      <div className="grid gap-3 md:grid-cols-2">
        {data.machines.map((m) => {
          const here = data.services.filter((sv) => sv.machine === m.id || (m.builtIn && sv.machine === 'local'));
          return (
            <Card key={m.id}>
              <CardHeader><CardTitle>{m.name ?? 'This machine'}</CardTitle></CardHeader>
              {m.address && <span className="text-xs text-fg-subtle">{m.address}</span>}
              <div className="flex flex-col gap-1 pt-1">
                {here.length === 0 && <span className="text-sm text-fg-subtle">Nothing is assigned to it.</span>}
                {here.map((sv) => (
                  <span key={sv.id} className="flex items-center justify-between gap-2 text-sm">
                    <span className="text-fg-muted">{SERVICE_LABEL[sv.id] ?? sv.id}</span>
                    {sv.model && <span className="truncate font-mono text-xs text-fg-subtle">{sv.model}</span>}
                  </span>
                ))}
              </div>
            </Card>
          );
        })}
      </div>
      <ClassicModelsLink>Change what runs where in the classic Models page</ClassicModelsLink>
    </div>
  );
}

function RealUsage() {
  const { data, error } = usePolled<UsageSummary>(() => fetchUsage(), 60_000, () => false);
  if (error) return <p role="alert" className="rounded-lg border border-border px-3 py-4 text-sm text-fg-muted">{error}</p>;
  if (!data) return <p className="px-1 py-4 text-sm text-fg-subtle">Reading your usage…</p>;
  const tiles = [
    { label: 'Replies', value: compactCount(data.allTime.replies) },
    { label: 'Tokens written', value: compactCount(data.allTime.output) },
    { label: 'Active days', value: String(data.activeDays) },
    { label: 'Longest streak', value: `${data.longestStreak} ${data.longestStreak === 1 ? 'day' : 'days'}` },
    { label: 'Last 7 days', value: `${compactCount(data.last7.replies)} replies` },
    { label: 'Last 30 days', value: `${compactCount(data.last30.replies)} replies` },
    ...(data.models[0] ? [{ label: 'Most used model', value: data.models[0].name }] : []),
  ];
  const grid = usageGrid(data.days, 20);
  return (
    <Card>
      <div className="grid grid-cols-2 gap-4 md:grid-cols-4">
        {tiles.map((t) => (
          <div key={t.label} className="min-w-0">
            <div className="text-xs text-fg-subtle">{t.label}</div>
            <div className="truncate text-lg font-heading tabular-nums">{t.value}</div>
          </div>
        ))}
      </div>
      {data.allTime.replies === 0 && <p className="text-sm text-fg-subtle">No replies yet. Your numbers appear here after your first chat.</p>}
      <div className="flex flex-col gap-2 border-t border-border pt-4">
        <div className="flex items-center justify-between gap-2 text-xs text-fg-subtle">
          <span>Activity · last 20 weeks</span>
          <span className="flex items-center gap-1">
            <span>Less</span>
            {HEAT.map((cls, i) => <span key={i} aria-hidden className={cn('size-2.5 rounded-sm', cls)} />)}
            <span>More</span>
          </span>
        </div>
        <div className="flex gap-1 overflow-x-auto" role="img" aria-label="Replies per day over the last 20 weeks">
          {grid[0].map((_, w) => (
            <div key={w} className="flex flex-col gap-1">
              {grid.map((row, d) => <span key={d} className={cn('size-3 rounded-sm', row[w] < 0 ? 'bg-transparent' : HEAT[row[w]])} />)}
            </div>
          ))}
        </div>
      </div>
    </Card>
  );
}

export function Downloads() { return useShowUnfinished() ? <SampleDownloads /> : <RealDownloads />; }
export function AutoTune({ model }: { model: string }) { return useShowUnfinished() ? <SampleAutoTune /> : <RealAutoTune key={model} model={model} />; }
export function Machines() { return useShowUnfinished() ? <SampleMachines /> : <RealMachines />; }
export function Usage() { return useShowUnfinished() ? <SampleUsage /> : <RealUsage />; }
export function ModelCard({ model, readOnly = false }: { model: EngineModel; readOnly?: boolean }) { return useShowUnfinished() ? <SampleModelCard model={model} /> : <RealModelCard model={model} readOnly={readOnly} />; }

/** The live engine strip, from GET /api/stats: up or down, tokens per second, GPU load, VRAM and memory. */
function TelemetryStrip() {
  const stats = useEngineStats(15_000);
  if (!stats) return <p className="rounded-lg border border-border bg-surface p-3 text-sm text-fg-subtle">Reading engine status…</p>;
  const cell = (label: string, value: string, pct: number | null) => (
    <div className="flex flex-col justify-center gap-1.5">
      <span className={cn('flex gap-x-3 text-xs tabular-nums', pct == null ? 'flex-col gap-y-1' : 'justify-between')}><span className="font-medium text-fg">{label}</span><span className="font-mono text-fg-muted">{value.split(' · ').map((v, i) => <span key={i} className="whitespace-nowrap">{i ? ' · ' : ''}{v}</span>)}</span></span>
      {pct != null && <Progress value={Math.min(100, Math.max(0, pct))} aria-label={label} />}
    </div>
  );
  return (
    <div className="grid gap-3 rounded-lg border border-border bg-surface p-3 md:grid-cols-3">
      <div className="flex flex-col justify-center gap-0.5">
        <span className="flex items-center gap-1.5 text-sm font-medium">
          <StatusDot state={stats.up ? 'running' : 'disconnected'} /> {stats.up ? 'Engine up' : 'Engine down'}
          <Badge variant="outline" className="ml-auto font-mono text-xs tabular-nums">{stats.tokensPerSecond != null ? `${stats.tokensPerSecond.toFixed(1)} tok/s` : 'idle'}</Badge>
        </span>
        <span className="text-xs text-fg-subtle">{stats.requestCount != null ? `${stats.requestCount} ${stats.requestCount === 1 ? 'request' : 'requests'}` : 'live from the server'}{stats.timeToFirstToken != null ? ` · first token ${stats.timeToFirstToken.toFixed(1)} s` : ''}</span>
      </div>
      {stats.gpuPercent == null && stats.vramGb == null && stats.memoryGb == null
        ? <p className="flex items-center text-xs text-fg-subtle md:col-span-2">The server reports no GPU or memory readings right now.</p>
        : cell('GPU', stats.gpuPercent != null ? `${Math.round(stats.gpuPercent)}%` : '—', stats.gpuPercent)}
      {!(stats.gpuPercent == null && stats.vramGb == null && stats.memoryGb == null) && cell('Memory', stats.vramGb != null || stats.memoryGb != null ? [stats.vramGb != null ? `VRAM ${stats.vramGb.toFixed(1)} GB` : null, stats.memoryGb != null ? `RAM ${stats.memoryGb.toFixed(1)} GB` : null].filter(Boolean).join(' · ') : '—', null)}
    </div>
  );
}

const ENGINE_TABS = ['models', 'downloads', 'autotune', 'machines', 'usage'];
/** Members see the installed models (read only) and their own usage; the admin tabs stay with administrators. */
export const MEMBER_ENGINE_TABS = ['models', 'usage'];

export function EngineSurface() {
  const [models, setModels] = useState<InstalledModel[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [model, setModel] = useState<EngineModel | null>(null);
  const sub = useSubroute();
  const unfinished = useShowUnfinished();
  // No session around the screen (a test) counts as an administrator; the real app always has one.
  const session = useContext(SessionContext);
  const isAdmin = session ? session.user.role === 'admin' : true;
  const allowedTabs = isAdmin ? ENGINE_TABS : MEMBER_ENGINE_TABS;
  const tab = allowedTabs.includes(sub) ? sub : 'models';
  const setTab = (t: string) => go('engine', t === 'models' ? undefined : t);
  useEffect(() => {
    let live = true;
    fetchInstalledModels().then((rows) => { if (live) { setModels(rows); setModel((cur) => cur ?? rows.find((r) => r.loaded) ?? rows[0] ?? null); } })
      .catch((e: unknown) => { if (live) setError(plainError(e, 'Could not load the model list right now.')); });
    return () => { live = false; };
  }, []);
  return (
    <SurfaceLayout
      title="Engine"
      preview={unfinished && tab !== 'models' ? 'Downloads, auto-tune, machines and usage show sample data here; the Models list and the strip above are live. Use the classic Models page for the real controls.' : undefined}
      inspectorTitle={tab === 'models' && model ? 'Model card' : undefined}
      inspector={tab === 'models' && model ? <ModelCard key={model.name} model={model} readOnly={!isAdmin} /> : undefined}
    >
      <Column width="page" className="flex flex-col gap-6 py-10">
        <h1 className="font-display text-display">{isAdmin ? 'Local engine' : 'Models'}</h1>
        {!isAdmin && <p className="text-sm text-fg-muted">These are the models installed on this server. Only an administrator can add or change them.</p>}
        <TelemetryStrip />
        <Tabs value={tab} onValueChange={setTab}>
          <TabsList className="max-w-full overflow-x-auto">
            <TabsTrigger value="models">Models</TabsTrigger>
            {isAdmin && <TabsTrigger value="downloads">Downloads</TabsTrigger>}
            {isAdmin && <TabsTrigger value="autotune">Auto-tune</TabsTrigger>}
            {isAdmin && <TabsTrigger value="machines">Machines</TabsTrigger>}
            <TabsTrigger value="usage">Usage</TabsTrigger>
          </TabsList>
          <TabsContent value="models"><Models models={models} error={error} onPick={setModel} selected={model?.name ?? null} /></TabsContent>
          {isAdmin && <TabsContent value="downloads"><Downloads /></TabsContent>}
          {isAdmin && <TabsContent value="autotune"><AutoTune model={model?.name ?? ''} /></TabsContent>}
          {isAdmin && <TabsContent value="machines"><Machines /></TabsContent>}
          <TabsContent value="usage"><Usage /></TabsContent>
        </Tabs>
      </Column>
    </SurfaceLayout>
  );
}
