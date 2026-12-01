import { useId, useMemo, useRef, useState } from 'react';
import { Check, CircleDashed, Loader2, X } from 'lucide-react';
import { Badge } from '../components/ui/badge';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { cn } from '../lib/utils';
import { LIMITS, validateSpec, type ChartNode, type ChecklistNode, type ChoicesNode, type ConfirmNode, type DiagramNode, type FormNode, type KeyValueNode, type TableNode, type UiEvent, type UiNode, type UiSpec } from './schema';
import { t } from '../i18n';
import { formatCount } from '../i18n/format';
import { chartRange, dict, finiteOr, scaleY, withKey, type Dict } from './safe';
import '../i18n/chat';

// Renders a validated generative-UI spec with the v2 design tokens. Everything is plain React text (no HTML,
// no links, no images). Interactive components lock after the first answer and ignore a second one.

export type { UiEvent };
type Emit = (event: UiEvent['event'], value: Record<string, unknown>, nodeId: string) => void;
const card = 'rounded-lg bg-surface p-3 sm:p-4';
const heading = 'mb-2 text-sm font-medium text-fg';

function Choices({ n, done, emit }: { n: ChoicesNode; done?: Record<string, unknown>; emit: Emit }) {
  const [picked, setPicked] = useState<string[]>([]);
  const locked = !!done;
  const chosen = (done?.selected as string[] | undefined) ?? picked;
  const label = (i: string) => n.options.find((o) => o.id === i)?.label ?? i;
  const toggle = (i: string) => setPicked((p) => (p.includes(i) ? p.filter((x) => x !== i) : [...p, i]));
  return (
    <fieldset className="flex min-w-0 flex-col gap-2" disabled={false}>
      {n.prompt && <legend className={heading}>{n.prompt}</legend>}
      <div className="flex flex-col gap-2">
        {n.options.map((o) => {
          const on = chosen.includes(o.id);
          const base = cn('flex min-h-11 w-full items-start gap-3 rounded-md px-3 py-2 text-left text-sm outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring bg-field', on ? 'bg-selected ring-2 ring-brand' : 'bg-elevated', locked ? 'cursor-default opacity-80' : 'hover:bg-hover');
          const text = <span className="min-w-0 flex-1"><span className="block break-words text-fg">{o.label}</span>{o.description && <span className="block break-words text-xs text-fg-muted">{o.description}</span>}</span>;
          return n.mode === 'single' ? (
            <button key={o.id} type="button" className={base} aria-pressed={on} disabled={locked} onClick={() => emit('choice', { selected: [o.id], labels: [o.label] }, n.id)}>
              <span aria-hidden className={cn('mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full bg-field', on ? 'bg-brand text-brand-fg ring-2 ring-brand' : '')}>{on && <Check className="size-3" />}</span>{text}
            </button>
          ) : (
            <label key={o.id} className={cn(base, 'cursor-pointer', locked && 'cursor-default')}>
              <input type="checkbox" className="mt-0.5 size-4 shrink-0 accent-brand" checked={on} disabled={locked} onChange={() => toggle(o.id)} />{text}
            </label>
          );
        })}
      </div>
      {n.mode === 'multi' && !locked && <Button size="lg" className="self-start" disabled={picked.length === 0} onClick={() => emit('choice', { selected: picked, labels: picked.map(label) }, n.id)}>{n.submitLabel || t('chat.genui.confirm')}</Button>}
      {locked && <p role="status" className="text-xs text-fg-muted">{t('chat.genui.youChose', { choices: (done?.labels as string[] | undefined)?.join(', ') ?? '' })}</p>}
    </fieldset>
  );
}

function Form({ n, done, emit }: { n: FormNode; done?: Record<string, unknown>; emit: Emit }) {
  const uid = useId();
  const [vals, setVals] = useState<Dict<string | boolean>>(() => dict(n.fields.map((f) => [f.id, f.kind === 'checkbox' ? false : ''] as const)));
  const [errs, setErrs] = useState<Dict<string>>(() => dict());
  const locked = !!done;
  const shown = (done?.values as Record<string, string | boolean | number> | undefined) ?? vals;
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const out = dict<string | number | boolean>(); const bad = dict<string>();
    for (const f of n.fields) {
      const v = vals[f.id];
      if (f.kind === 'checkbox') { out[f.id] = v === true; if (f.required && v !== true) bad[f.id] = t('chat.genui.required'); continue; }
      const s = String(v).trim();
      if (!s) { if (f.required) bad[f.id] = t('chat.genui.required'); continue; }
      if (f.kind === 'number') {
        const x = Number(s);
        if (!Number.isFinite(x)) bad[f.id] = t('chat.genui.enterNumber'); else if (f.min !== undefined && x < f.min) bad[f.id] = t('chat.genui.atLeast', { n: f.min }); else if (f.max !== undefined && x > f.max) bad[f.id] = t('chat.genui.atMost', { n: f.max }); else out[f.id] = x;
      } else out[f.id] = s;
    }
    setErrs(bad);
    if (Object.keys(bad).length === 0) emit('submit', { values: out }, n.id);
  };
  return (
    <form className="flex flex-col gap-3" onSubmit={submit} noValidate aria-label={n.title || t('chat.genui.form')}>
      {n.title && <h3 className={heading}>{n.title}</h3>}
      {n.fields.map((f) => {
        const fid = `${uid}-${f.id}`; const err = errs[f.id];
        const common = { id: fid, disabled: locked, 'aria-invalid': err ? true : undefined, 'aria-describedby': err ? `${fid}-err` : undefined, 'aria-required': f.required || undefined } as const;
        return (
          <div key={f.id} className="flex flex-col gap-1">
            {f.kind === 'checkbox' ? (
              <label className="flex min-h-11 items-center gap-3 text-sm text-fg"><input type="checkbox" className="size-4 accent-brand" {...common} checked={shown[f.id] === true} onChange={(e) => setVals((v) => withKey<string | boolean>(v, f.id, e.target.checked))} />{f.label}{f.required && <span aria-hidden className="text-fg-subtle">*</span>}</label>
            ) : (
              <>
                <label htmlFor={fid} className="text-sm text-fg-muted">{f.label}{f.required && <span aria-hidden> *</span>}</label>
                {f.kind === 'select' ? (
                  <select {...common} className="h-11 w-full rounded-md bg-field px-3 text-sm text-fg outline-none focus-visible:ring-2 focus-visible:ring-brand" value={String(shown[f.id] ?? '')} onChange={(e) => setVals((v) => withKey<string | boolean>(v, f.id, e.target.value))}>
                    <option value="">{t('chat.genui.select')}</option>
                    {f.options!.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
                  </select>
                ) : f.kind === 'longtext' ? (
                  <textarea {...common} rows={4} autoComplete="off" maxLength={f.maxLength ?? LIMITS.longtextLength} placeholder={f.placeholder} className="min-h-24 w-full rounded-md bg-field px-3 py-2 text-sm text-fg outline-none placeholder:text-fg-subtle focus-visible:ring-2 focus-visible:ring-brand" value={String(shown[f.id] ?? '')} onChange={(e) => setVals((v) => withKey<string | boolean>(v, f.id, e.target.value))} />
                ) : (
                  <Input {...common} className="h-11" type={f.kind === 'date' ? 'date' : 'text'} autoComplete="off" maxLength={f.kind === 'text' ? (f.maxLength ?? LIMITS.textLength) : undefined} placeholder={f.placeholder} inputMode={f.kind === 'number' ? 'decimal' : undefined} value={String(shown[f.id] ?? '')} onChange={(e) => setVals((v) => withKey<string | boolean>(v, f.id, e.target.value))} />
                )}
              </>
            )}
            {err && <p id={`${fid}-err`} role="alert" className="text-xs text-danger">{err}</p>}
          </div>
        );
      })}
      {!locked && <Button size="lg" type="submit" className="self-start">{n.submitLabel || t('chat.genui.submit')}</Button>}
      {locked && <p role="status" className="text-xs text-fg-muted">{t('chat.genui.submitted')}</p>}
    </form>
  );
}

function Checklist({ n, emit }: { n: ChecklistNode; emit: Emit }) {
  const [on, setOn] = useState<Dict<boolean>>(() => dict(n.items.map((i) => [i.id, i.checked === true] as const)));
  return (
    <fieldset className="flex flex-col">
      {n.title && <legend className={heading}>{n.title}</legend>}
      {n.items.map((i) => (
        <label key={i.id} className="flex min-h-11 cursor-pointer items-center gap-3 text-sm text-fg">
          <input type="checkbox" className="size-4 shrink-0 accent-brand" checked={on[i.id]} onChange={(e) => { setOn((p) => withKey(p, i.id, e.target.checked)); emit('toggle', { item: i.id, checked: e.target.checked }, n.id); }} />
          <span className={cn('break-words', on[i.id] && 'text-fg-muted line-through')}>{i.label}</span>
        </label>
      ))}
    </fieldset>
  );
}

const alignClass = { left: 'text-left', right: 'text-right', center: 'text-center' } as const;
function Table({ n }: { n: TableNode }) {
  return (
    <div className="max-w-full overflow-x-auto rounded-md bg-field" tabIndex={0} role="region" aria-label={n.title || t('chat.genui.table')}>
      <table className="w-full border-collapse text-left text-sm">
        {n.title && <caption className="px-3 py-2 text-left text-sm font-medium text-fg">{n.title}</caption>}
        <thead className="bg-elevated text-fg-muted"><tr>{n.columns.map((c) => <th key={c.id} scope="col" className={cn('whitespace-nowrap px-3 py-2 font-medium', alignClass[c.align ?? 'left'])}>{c.label}</th>)}</tr></thead>
        <tbody>{n.rows.map((r, i) => <tr key={i} className="border-t border-border">{r.map((c, j) => <td key={j} className={cn('px-3 py-2 align-top text-fg', alignClass[n.columns[j].align ?? 'left'])}>{c}</td>)}</tr>)}</tbody>
      </table>
    </div>
  );
}

const fmt = (v: number) => (Math.abs(v) >= 1000 ? formatCount(v, undefined, 1) : String(Math.round(v * 100) / 100));
function Chart({ n }: { n: ChartNode }) {
  const W = 480, H = 240, L = 52, B = 56, T = 12, R = 12;
  const vals = n.points.map((p) => finiteOr(p.value)); // the validator already refuses NaN, infinities and |value| > 1e15; this keeps the drawing finite whatever arrives
  const { lo, hi } = chartRange(vals);
  const y = (v: number) => scaleY(v, lo, hi, T, H - T - B);
  const step = (W - L - R) / n.points.length;
  const x = (i: number) => L + step * (i + 0.5);
  const every = Math.ceil(n.points.length / 8);
  const ticks = [lo, lo + (hi - lo) / 2, hi];
  const summary = n.summary || t(n.kind === 'bar' ? 'chat.genui.barSummary' : 'chat.genui.lineSummary', { y: n.yLabel, x: n.xLabel, count: n.points.length, min: fmt(Math.min(...vals)), max: fmt(Math.max(...vals)) });
  return (
    <figure className="m-0 flex flex-col gap-2">
      {n.title && <figcaption className={cn(heading, 'mb-0')}>{n.title}</figcaption>}
      <div className="max-w-full overflow-x-auto" tabIndex={0} role="group" aria-label={t('chat.genui.scrolls', { title: n.title || t('chat.genui.chart') })}>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={summary} className="h-auto w-full min-w-chart max-w-xl text-fg-muted">
        {ticks.map((t) => <g key={t}><line x1={L} x2={W - R} y1={y(t)} y2={y(t)} stroke="var(--border)" /><text x={L - 6} y={y(t) + 4} textAnchor="end" fontSize="12" fill="currentColor">{fmt(t)}</text></g>)}
        <line x1={L} x2={L} y1={T} y2={H - B} stroke="var(--border-strong)" /><line x1={L} x2={W - R} y1={y(Math.max(lo, 0))} y2={y(Math.max(lo, 0))} stroke="var(--border-strong)" />
        {n.kind === 'bar' ? n.points.map((p, i) => <rect key={i} x={x(i) - Math.max(2, step * 0.3)} width={Math.max(4, step * 0.6)} y={Math.min(y(p.value), y(0))} height={Math.max(1, Math.abs(y(p.value) - y(0)))} rx="2" fill="var(--accent)" />)
          : <><polyline fill="none" stroke="var(--accent)" strokeWidth="2" points={n.points.map((p, i) => `${x(i)},${y(p.value)}`).join(' ')} />{n.points.map((p, i) => <circle key={i} cx={x(i)} cy={y(p.value)} r="3" fill="var(--accent)" />)}</>}
        {n.points.map((p, i) => i % every === 0 && <text key={i} x={x(i)} y={H - B + 14} textAnchor="middle" fontSize="12" fill="currentColor">{p.label.length > 10 ? `${p.label.slice(0, 9)}…` : p.label}</text>)}
        <text x={(L + W - R) / 2} y={H - 8} textAnchor="middle" fontSize="12" fill="currentColor">{n.xLabel}</text>
        <text transform={`translate(12 ${(T + H - B) / 2}) rotate(-90)`} textAnchor="middle" fontSize="12" fill="currentColor">{n.yLabel}</text>
      </svg>
      </div>
      <p className="text-xs text-fg-muted">{summary}</p>
    </figure>
  );
}

function Diagram({ n }: { n: DiagramNode }) {
  const layout = useMemo(() => {
    const depth = new Map(n.nodes.map((v) => [v.id, 0]));
    for (let pass = 0; pass < n.nodes.length; pass++) for (const e of n.edges) if (e.from !== e.to && (depth.get(e.to) ?? 0) <= (depth.get(e.from) ?? 0) && (depth.get(e.from) ?? 0) < n.nodes.length - 1) depth.set(e.to, (depth.get(e.from) ?? 0) + 1);
    const layers: string[][] = [];
    for (const v of n.nodes) (layers[depth.get(v.id)!] ||= []).push(v.id);
    const rows: string[][] = [];
    for (const l of layers) if (l) for (let i = 0; i < l.length; i += 3) rows.push(l.slice(i, i + 3));
    const pos = new Map<string, { x: number; y: number }>();
    rows.forEach((r, ri) => r.forEach((id, ci) => pos.set(id, { x: 250 + (ci - (r.length - 1) / 2) * 160, y: 30 + ri * 80 })));
    return { pos, h: Math.max(1, rows.length - 1) * 80 + 60 };
  }, [n]);
  const lines = (s: string) => { const w = s.split(/\s+/); const out: string[] = ['']; for (const x of w) { if ((out[out.length - 1] + ' ' + x).trim().length > 18 && out[out.length - 1]) out.push(x); else out[out.length - 1] = (out[out.length - 1] + ' ' + x).trim(); } return out.slice(0, 2).map((l, i, a) => (i === 1 && out.length > 2 ? `${l.slice(0, 16)}…` : l.length > 20 ? `${l.slice(0, 19)}…` : l) && a[i].length > 20 ? `${a[i].slice(0, 19)}…` : a[i]); };
  const summary = n.summary || t('chat.genui.flowSummary', { count: n.nodes.length, list: n.nodes.map((v) => v.label).join(', ') });
  const mid = useId();
  return (
    <figure className="m-0 flex flex-col gap-2">
      {n.title && <figcaption className={cn(heading, 'mb-0')}>{n.title}</figcaption>}
      <div className="max-w-full overflow-x-auto" tabIndex={0} role="group" aria-label={t('chat.genui.scrolls', { title: n.title || t('chat.genui.diagram') })}>
      <svg viewBox={`0 0 500 ${layout.h}`} role="img" aria-label={summary} className="h-auto w-full min-w-diagram max-w-xl text-fg">
        <defs><marker id={mid} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0L10 5L0 10z" fill="var(--border-strong)" /></marker></defs>
        {n.edges.map((e, i) => { const a = layout.pos.get(e.from)!, b = layout.pos.get(e.to)!; if (e.from === e.to) return null; const down = b.y > a.y; const sx = a.x, sy = down ? a.y + 22 : b.y > a.y - 1 ? a.y : a.y - 22; const ex = b.x, ey = down ? b.y - 22 : b.y + 22; const same = b.y === a.y; return <g key={i}><path d={same ? `M${a.x + (b.x > a.x ? 70 : -70)} ${a.y}L${b.x + (b.x > a.x ? -70 : 70)} ${b.y}` : `M${sx} ${sy}L${ex} ${ey}`} stroke="var(--border-strong)" strokeWidth="1.5" fill="none" markerEnd={`url(#${mid})`} />{e.label && <text x={(sx + ex) / 2 + 4} y={(sy + ey) / 2 - 4} fontSize="12" fill="var(--text-muted)">{e.label.slice(0, 18)}</text>}</g>; })}
        {n.nodes.map((v) => { const p = layout.pos.get(v.id)!; const ls = lines(v.label); return <g key={v.id}><rect x={p.x - 70} y={p.y - 22} width="140" height="44" rx="8" fill="var(--elevated)" stroke="var(--border-strong)" />{ls.map((l, i) => <text key={i} x={p.x} y={p.y + 4 + (i - (ls.length - 1) / 2) * 14} textAnchor="middle" fontSize="12" fill="currentColor">{l}</text>)}</g>; })}
      </svg>
      </div>
      <p className="text-xs text-fg-muted">{summary}</p>
    </figure>
  );
}

function Code({ title, text, diff }: { title?: string; text: string; diff?: boolean }) {
  return (
    <figure className="m-0 min-w-0">
      {title && <figcaption className={heading}>{title}</figcaption>}
      <pre tabIndex={0} aria-label={title || (diff ? t('chat.genui.diff') : t('chat.genui.code'))} className="max-w-full overflow-x-auto rounded-md bg-elevated p-3 font-mono text-xs leading-relaxed text-fg">
        {diff ? text.split('\n').map((l, i) => <div key={i} className={cn('whitespace-pre', l.startsWith('+') && 'bg-success/15 text-success', l.startsWith('-') && 'bg-danger/15 text-danger')}>{l || ' '}</div>) : <code>{text}</code>}
      </pre>
    </figure>
  );
}

// A question in the chat. It is NOT a tool approval: neutral tone, two plain buttons, a fixed header and footer the
// model cannot change, and no link to /api/tool-approvals. Answering grants nothing (plan §6).
function Confirm({ n, done, emit }: { n: ConfirmNode; done?: Record<string, unknown>; emit: Emit }) {
  const qid = useId();
  const answer = done?.answer as 'yes' | 'no' | undefined;
  const yes = n.yesLabel || t('chat.genui.yes');
  const no = n.noLabel || t('chat.genui.no');
  return (
    <section data-testid="genui-confirm" aria-labelledby={qid} className="flex flex-col gap-3 rounded-md bg-elevated p-3">
      <p className="m-0 text-xs font-medium text-fg-muted">{t('chat.genui.confirmHeader')}</p>
      <p id={qid} className="m-0 break-words text-sm font-medium text-fg">{n.question}</p>
      {n.rows && <Pairs rows={n.rows} />}
      {answer ? <p role="status" className="m-0 text-sm text-fg-muted">{t('chat.genui.answered', { answer: answer === 'yes' ? yes : no })}</p> : (
        <div className="flex flex-wrap gap-2">
          <Button size="lg" variant="secondary" onClick={() => emit('confirm', { answer: 'yes' }, n.id)}>{yes}</Button>
          <Button size="lg" variant="secondary" onClick={() => emit('confirm', { answer: 'no' }, n.id)}>{no}</Button>
        </div>
      )}
      <p className="m-0 text-xs text-fg-muted">{t('chat.genui.confirmFooter')}</p>
    </section>
  );
}

function Pairs({ rows }: { rows: { key: string; value: string }[] }) {
  return (
    <dl className="m-0 grid grid-cols-label-value gap-x-4 gap-y-1 text-sm">
      {rows.map((r, i) => <div key={i} className="contents"><dt className="break-words text-fg-muted">{r.key}</dt><dd className="m-0 break-words text-fg">{r.value}</dd></div>)}
    </dl>
  );
}

function KeyValue({ n }: { n: KeyValueNode }) {
  return (
    <div>
      {n.title && <h3 className={heading}>{n.title}</h3>}
      <Pairs rows={n.rows} />
    </div>
  );
}

function Progress({ n }: { n: Extract<UiNode, { type: 'progress' }> }) {
  const doneN = n.steps.filter((s) => s.state === 'done').length;
  return (
    <div>
      {n.title && <h3 className={heading}>{n.title}</h3>}
      <p className="sr-only">{t('chat.genui.stepsDone', { done: doneN, total: n.steps.length })}</p>
      <ol className="m-0 flex list-none flex-col gap-2 p-0">
        {n.steps.map((s, i) => (
          <li key={i} className="flex items-start gap-2 text-sm" aria-current={s.state === 'active' ? 'step' : undefined}>
            <span aria-hidden className="mt-0.5">{s.state === 'done' ? <Check className="size-4 text-success" /> : s.state === 'failed' ? <X className="size-4 text-danger" /> : s.state === 'active' ? <Loader2 className="size-4 animate-spin text-brand" /> : <CircleDashed className="size-4 text-fg-subtle" />}</span>
            <span className={cn('break-words', s.state === 'pending' ? 'text-fg-subtle' : 'text-fg')}>{s.label}<span className="sr-only"> ({t(({ done: 'chat.genui.stDone', active: 'chat.genui.stActive', failed: 'chat.genui.stFailed', pending: 'chat.genui.stPending' } as const)[s.state])})</span></span>
          </li>
        ))}
      </ol>
    </div>
  );
}

function Node({ n, done, emit }: { n: UiNode; done: Dict<Record<string, unknown>>; emit: Emit }) {
  switch (n.type) {
    case 'choices': return <Choices n={n} done={done[n.id]} emit={emit} />;
    case 'form': return <Form n={n} done={done[n.id]} emit={emit} />;
    case 'checklist': return <Checklist n={n} emit={emit} />;
    case 'table': return <Table n={n} />;
    case 'chart': return <Chart n={n} />;
    case 'diagram': return <Diagram n={n} />;
    case 'code': return <Code title={n.title} text={n.text} />;
    case 'diff': return <Code title={n.title} text={n.text} diff />;
    case 'confirm': return <Confirm n={n} done={done[n.id]} emit={emit} />;
    case 'keyvalue': return <KeyValue n={n} />;
    case 'progress': return <Progress n={n} />;
    case 'explainer': return (
      <div className="flex flex-col gap-2">
        <h3 className={cn(heading, 'mb-0')}>{n.heading}</h3>
        {n.blocks.map((b, i) => <p key={i} className="m-0 break-words text-sm text-fg">{b}</p>)}
        {n.tryIt && <div className="mt-1"><Choices n={n.tryIt} done={done[n.tryIt.id]} emit={emit} /></div>}
      </div>
    );
  }
}

export interface GenUiProps { uiId: string; spec: unknown; fallback?: string; onEvent?: (e: UiEvent) => void; preview?: boolean }

/** A `ui` message part. An invalid spec renders the plain-text fallback instead (never throws). */
export function GenUi({ uiId, spec, fallback, onEvent, preview = true }: GenUiProps) {
  // The preview also draws the experimental types (the server will not send them), so it validates with them on.
  const result = useMemo(() => validateSpec(spec, { experimental: true }), [spec]);
  const [done, setDone] = useState<Dict<Record<string, unknown>>>(() => dict());
  const seen = useRef(new Set<string>());
  if (!result.ok) {
    return fallback ? <div data-genui="fallback" className="whitespace-pre-wrap break-words text-sm text-fg-muted">{fallback}</div> : null;
  }
  const emit: Emit = (event, value, nodeId) => {
    if (event !== 'toggle') {
      if (seen.current.has(nodeId)) return; // a replayed or second click is ignored
      seen.current.add(nodeId);
      setDone((d) => withKey(d, nodeId, value));
    }
    onEvent?.({ uiId, event, value: { nodeId, ...value } });
  };
  const s: UiSpec = result.spec;
  return (
    <div data-genui={uiId} className={cn(card, 'flex min-w-0 max-w-full flex-col gap-4')}>
      {preview && <div><Badge variant="outline" title={t('chat.genui.previewTitle')}>{t('chat.genui.preview')}</Badge></div>}
      {s.nodes.map((n, i) => <Node key={i} n={n} done={done} emit={emit} />)}
    </div>
  );
}
