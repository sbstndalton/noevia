import { useState } from 'react';
import { CheckCircle2, Circle, Download, Loader2, Pause, RotateCcw, X } from 'lucide-react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Badge } from '../components/ui/badge';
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
import {
  AUTOTUNE_STEPS, CARD_DEFAULTS, DOWNLOADS, ENGINE_MODELS, MACHINES, SEARCH_RESULTS, USAGE_GRID, USAGE_STATS,
} from '../data/mock';

type EngineModel = (typeof ENGINE_MODELS)[number];

function ModelCard({ model }: { model: EngineModel }) {
  const [values, setValues] = useState(() => Object.fromEntries(CARD_DEFAULTS.map((c) => [c.key, c.override])));
  return (
    <div className="flex flex-col gap-4">
      <div>
        <div className="text-lg font-heading">{model.name}</div>
        <div className="text-xs text-fg-subtle">{model.quant} · {model.size} · {model.ctx} context</div>
      </div>
      <p className="text-sm text-fg-muted">Settings below are read from the Hugging Face model card. Overrides apply on the next load.</p>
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

function Models({ onPick, selected }: { onPick: (m: EngineModel) => void; selected: string }) {
  const { setInspectorOpen } = useShell();
  return (
    <div className="overflow-x-auto rounded-lg border border-border">
      <table className="w-full text-sm">
        <thead className="text-left text-xs text-fg-subtle">
          <tr className="border-b border-border">
            {['Name', 'Quant', 'Size', 'Context', 'Roles', 'Status'].map((h) => <th key={h} className="px-3 py-2 font-normal">{h}</th>)}
          </tr>
        </thead>
        <tbody>
          {ENGINE_MODELS.map((m) => (
            <tr
              key={m.id}
              tabIndex={0}
              onClick={() => { onPick(m); setInspectorOpen(true); }}
              onKeyDown={(e) => { if (e.key === 'Enter') { onPick(m); setInspectorOpen(true); } }}
              className={cn('cursor-pointer border-b border-border last:border-b-0 hover:bg-hover', selected === m.id && 'bg-selected')}
            >
              <td className="px-3 py-2">{m.name}</td>
              <td className="px-3 py-2 text-fg-muted">{m.quant}</td>
              <td className="px-3 py-2 text-fg-muted">{m.size}</td>
              <td className="px-3 py-2 text-fg-muted">{m.ctx}</td>
              <td className="px-3 py-2"><span className="flex gap-1">{m.roles.map((r) => <Badge key={r} variant="outline">{r}</Badge>)}</span></td>
              <td className="px-3 py-2"><span className="flex items-center gap-1.5 text-fg-muted"><StatusDot state={m.status === 'loaded' ? 'running' : 'idle'} />{m.status}</span></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function Downloads() {
  return (
    <div className="flex flex-col gap-6">
      <Input placeholder="Search Hugging Face or paste a GGUF link" aria-label="Search Hugging Face" />
      <div className="flex flex-col">
        {SEARCH_RESULTS.map((r) => (
          <div key={r.id} className="flex items-center gap-3 border-b border-border py-2 last:border-b-0">
            <span className="flex-1 truncate text-sm">{r.name}</span>
            <span className="text-xs text-fg-subtle">{r.size}</span>
            <Badge variant={r.fit.startsWith('Spills') ? 'warning' : 'success'}>{r.fit}</Badge>
            <Button size="icon-sm" variant="ghost" aria-label={`Download ${r.name}`}><Download /></Button>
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
              <Button size="icon-sm" variant="ghost" aria-label="Pause"><Pause /></Button>
              <Button size="icon-sm" variant="ghost" aria-label="Cancel"><X /></Button>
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

function AutoTune() {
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
        <Button variant="ghost">Revert to last config</Button>
      </div>
      {requested && <p className="text-sm text-fg-muted">Preview only: no run was started. Phase 2 wires this to the auto-tune script.</p>}
    </div>
  );
}

function Machines() {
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

function Usage() {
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

/** Compact 2× Arc Pro B50 telemetry strip visible across all Engine tabs. */
function TelemetryStrip() {
  const host = MACHINES[0];
  return (
    <div className="grid gap-3 rounded-lg border border-border bg-surface p-3 md:grid-cols-3">
      <div className="flex flex-col justify-center gap-0.5">
        <span className="flex items-center gap-1.5 text-sm font-medium">
          <StatusDot state="running" /> {host.name}
          <Badge variant="outline" className="ml-auto font-mono text-xs tabular-nums">41.2 tok/s</Badge>
        </span>
        <span className="text-xs text-fg-subtle">{host.detail}</span>
      </div>
      {host.gpus.map((g) => (
        <div key={g.id} className="flex flex-col justify-center gap-1.5">
          <span className="flex justify-between text-xs tabular-nums">
            <span className="font-medium text-fg">{g.id} · Arc Pro B50</span>
            <span className="font-mono text-fg-muted">{g.used} / {g.total} GB</span>
          </span>
          <Progress value={(g.used / g.total) * 100} aria-label={`${g.id} VRAM`} />
        </div>
      ))}
    </div>
  );
}

export function EngineSurface() {
  const [model, setModel] = useState<EngineModel>(ENGINE_MODELS[0]);
  const [tab, setTab] = useState('models');
  return (
    <SurfaceLayout
      title="Engine"
      inspectorTitle={tab === 'models' ? 'Model card' : undefined}
      inspector={tab === 'models' ? <ModelCard key={model.id} model={model} /> : undefined}
    >
      <Column width="page" className="flex flex-col gap-6 py-10">
        <h1 className="font-display text-display">Local engine</h1>
        <TelemetryStrip />
        <Tabs value={tab} onValueChange={setTab}>
          <TabsList className="max-w-full overflow-x-auto">
            <TabsTrigger value="models">Models</TabsTrigger>
            <TabsTrigger value="downloads">Downloads</TabsTrigger>
            <TabsTrigger value="autotune">Auto-tune</TabsTrigger>
            <TabsTrigger value="machines">Machines</TabsTrigger>
            <TabsTrigger value="usage">Usage</TabsTrigger>
          </TabsList>
          <TabsContent value="models"><Models onPick={setModel} selected={model.id} /></TabsContent>
          <TabsContent value="downloads"><Downloads /></TabsContent>
          <TabsContent value="autotune"><AutoTune /></TabsContent>
          <TabsContent value="machines"><Machines /></TabsContent>
          <TabsContent value="usage"><Usage /></TabsContent>
        </Tabs>
      </Column>
    </SurfaceLayout>
  );
}
