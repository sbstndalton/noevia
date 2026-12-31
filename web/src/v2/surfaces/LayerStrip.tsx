import { useEffect, useId, useMemo, useState } from 'react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import {
  deviceShares, flowSteps, layerDevices, layerRuns, stripMode,
  type DeviceShare, type LayerRun, type LayersSource, type PlacementSource, type StripMode,
} from '../data/engine-placement-parse';
import { activeLocale, useT } from '../i18n';
import { formatCount, formatPct } from '../i18n/format';
import '../i18n/engine';

// The layer strip of the Engine page's Live section (W7 of the Engine view plan): one cell per layer, toned by the device that holds it, with an
// opt-in token flow. It is drawn only from a trustworthy per-layer list (see engine-placement-parse.ts) and never from a guess. Noevia's own design:
// tone, never an outline; no shadow, no blur.
//
// How devices are told apart. Each device has a tone (tokens.css --seg-model, --seg-kv, --seg-dev-3 to --seg-dev-6; each is 3:1 from the card and from
// the track) AND a mark cut into its cells (none, dot, bar across, bar along, corner notch, base line), so colour is never the only cue. A text list
// of the same facts follows the drawing, and the words of the legend name each device with its share.
//
// The token flow is an illustration of the layer order, not a reading, and its words say so (live activity is EngineNow.tsx). It never starts by itself. "Show token flow" steps a single dot through the layers in order (about three seconds, transform and
// opacity only), each stretch of layers on one device lighting up as the dot passes, and then stops. Pressing the button again, or Escape, stops it.
// With reduced motion (the system setting or Settings > Appearance) nothing moves and there is no button: the order is shown as numbers instead.

/** The tone class of each device, first device first. Written out in full so Tailwind finds every one. */
const TONE = ['bg-seg-model', 'bg-seg-kv', 'bg-seg-dev-3', 'bg-seg-dev-4', 'bg-seg-dev-5', 'bg-seg-dev-6'] as const;
/** The mark cut into a device's cells, in the colour of the card the strip sits on (opaque, so it reads as a notch: 3:1 from the tone, as the tone is from the card). */
const MARK: readonly (string | null)[] = [
  null,
  'absolute inset-0 m-auto size-1 rounded-full bg-surface',
  'absolute inset-0 m-auto h-0.5 w-full bg-surface',
  'absolute inset-0 m-auto h-full w-0.5 bg-surface',
  'absolute left-0 top-0 size-1.5 bg-surface',
  'absolute inset-x-0 bottom-0 h-1 bg-surface',
];
/** How long a whole token flow takes (ms), and the bounds of one step. */
export const FLOW_MS = 3000;
const STEP_MIN_MS = 40;
const STEP_MAX_MS = 250;
/** One cell is never narrower than this many px: a long list scrolls inside its card instead of squeezing. */
const CELL_MIN_PX = 8;
const RUN_MIN_PX = 6;

/** True while the person asks for less motion: the system setting, or Settings > Appearance > Motion (the root's `data-motion="reduce"`). */
export function useReducedMotion(): boolean {
  const read = (): boolean => {
    if (typeof window === 'undefined') return false;
    const system = typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-reduced-motion: reduce)').matches === true : false;
    return system || document.documentElement.dataset.motion === 'reduce';
  };
  const [reduced, setReduced] = useState(read);
  useEffect(() => {
    const mq = typeof window.matchMedia === 'function' ? window.matchMedia('(prefers-reduced-motion: reduce)') : null;
    const sync = () => setReduced(read());
    mq?.addEventListener?.('change', sync);
    const watcher = typeof MutationObserver === 'function' ? new MutationObserver(sync) : null;
    watcher?.observe(document.documentElement, { attributes: true, attributeFilter: ['data-motion'] });
    sync();
    return () => { mq?.removeEventListener?.('change', sync); watcher?.disconnect(); };
  }, []);
  return reduced;
}

type Phase = 'idle' | 'playing' | 'done';

/** The token flow: the step the dot is on, and the controls. One interval for the whole flow, cleared when it ends, is stopped or the strip goes away. */
function useTokenFlow(total: number, enabled: boolean) {
  const { steps, stride } = useMemo(() => flowSteps(total), [total]);
  const [phase, setPhase] = useState<Phase>('idle');
  const [step, setStep] = useState(0);
  const stop = () => { setPhase('idle'); setStep(0); };
  useEffect(() => {
    if (phase !== 'playing') return undefined;
    const every = Math.min(STEP_MAX_MS, Math.max(STEP_MIN_MS, FLOW_MS / Math.max(1, steps)));
    let at = 0;
    const id = window.setInterval(() => {
      at += 1;
      if (at >= steps) { window.clearInterval(id); setPhase('done'); return; }
      setStep(at);
    }, every);
    return () => window.clearInterval(id);
  }, [phase, steps]);
  // Reduced motion arriving while the dot runs ends the flow at once; a changed list starts over.
  useEffect(() => { if (!enabled || total === 0) stop(); }, [enabled, total]);
  const toggle = () => { if (phase === 'playing') stop(); else { setStep(0); setPhase('playing'); } };
  /** The layer (0-based) the dot is on, only while it runs. */
  const layer = phase === 'playing' ? Math.min(total - 1, step * stride) : null;
  return { phase, layer, toggle, stop };
}

interface DeviceInfo { id: string; index: number; name: string; share: DeviceShare }

function Swatch({ index, className }: { index: number; className?: string }) {
  const mark = MARK[index];
  return <span aria-hidden data-swatch={index} className={cn('relative block size-3 shrink-0 overflow-hidden rounded-sm', TONE[index], className)}>{mark && <span className={mark} />}</span>;
}

/** One device's cell or run: the tone, its mark, and a light veil that comes up while the token passes (opacity only). `lit` 0 none, 1 the stretch the dot is in, 2 the cell under the dot. */
function Block({ index, lit, grow, minPx, data }: { index: number; lit: 0 | 1 | 2; grow: number; minPx: number; data: Record<string, string> }) {
  const mark = MARK[index];
  return (
    <span {...data} data-lit={lit} data-tone={index} className="block h-6 basis-0 px-px" style={{ flexGrow: grow, minWidth: `${minPx}px` }}>
      <span className={cn('relative block h-full overflow-hidden rounded-sm', TONE[index])}>
        {mark && <span className={mark} />}
        <span className={cn('absolute inset-0 bg-fg transition-opacity duration-fast ease-snap', lit === 2 ? 'opacity-60' : lit === 1 ? 'opacity-25' : 'opacity-0')} />
      </span>
    </span>
  );
}

function sourceLabel(source: PlacementSource, t: ReturnType<typeof useT>): string | null {
  return source === 'measured' ? t('engine.layers.source.measured') : source === 'estimated' ? t('engine.layers.source.estimated') : null;
}

/** The layer strip of one model. `layers` is the device of each layer in order (a trustworthy list: see parseLayers). `names` gives the server's own name for
 *  a device id (a device it did not name shows its id). The caller shows nothing at all when it has no list. */
export function LayerStrip({ model, layers, names, source, layersSource }: { model: string; layers: readonly string[]; names: Readonly<Record<string, string>>; source: PlacementSource; layersSource: LayersSource }) {
  const t = useT();
  const locale = activeLocale();
  const reduced = useReducedMotion();
  const mode: StripMode | null = stripMode(layers);
  const flow = useTokenFlow(layers.length, !reduced && mode !== 'text');
  const listId = useId();

  const devices = useMemo<DeviceInfo[]>(() => {
    const share = new Map(deviceShares(layers).map((s) => [s.device, s] as const));
    return layerDevices(layers).map((id, index) => ({ id, index, name: names[id] ?? id, share: share.get(id) as DeviceShare }));
  }, [layers, names]);
  const toneOf = useMemo(() => new Map(devices.map((d) => [d.id, d.index] as const)), [devices]);
  const runs = useMemo(() => layerRuns(layers), [layers]);
  if (mode == null) return null;

  const n = (v: number) => formatCount(v, locale, 0);
  const total = layers.length;
  const nameOf = (id: string) => names[id] ?? id;
  const count = t.plural('engine.layers.count', total, { count: n(total) });
  const deviceCount = t.plural('engine.layers.devices', devices.length, { count: n(devices.length) });
  const pct = (v: number) => formatPct(v, locale, v > 0 && v < 10 && !Number.isInteger(v) ? 1 : 0);
  const label = sourceLabel(source, t);
  const runText = (r: LayerRun) => (r.from === r.to ? t('engine.layers.runOne', { n: n(r.from), device: nameOf(r.device) }) : t('engine.layers.run', { from: n(r.from), to: n(r.to), device: nameOf(r.device) }));
  const playing = flow.phase === 'playing';
  const active = flow.layer;
  const dotAt = active ?? (flow.phase === 'done' ? total - 1 : 0);
  const activeRunIndex = active == null ? -1 : runs.findIndex((r) => active + 1 >= r.from && active + 1 <= r.to);

  // The text list of the same facts (always present: the drawing is never the only way to read it). With more devices than the strip can tell apart it is all there is, so it is shown.
  const textList = (
    <ul id={listId} data-layers-text aria-label={t('engine.layers.listLabel', { model })} className={cn('flex flex-col gap-0.5', mode === 'text' ? 'text-xs text-fg-muted' : 'sr-only')}>
      {runs.map((r, i) => <li key={`${r.from}-${i}`}>{runText(r)}</li>)}
    </ul>
  );

  // The drawn cells: a cell per layer, or a block per run for a long model. Both are as wide as their layers, so the dot's position is the layer's.
  const cells = mode === 'cells'
    ? layers.map((id, i) => <Block key={i} index={toneOf.get(id) as number} lit={active == null ? 0 : i === active ? 2 : i + 1 >= (runs[activeRunIndex]?.from ?? 0) && i + 1 <= (runs[activeRunIndex]?.to ?? -1) ? 1 : 0} grow={1} minPx={CELL_MIN_PX} data={{ 'data-layer-cell': String(i + 1), 'data-device': id }} />)
    : runs.map((r, i) => <Block key={i} index={toneOf.get(r.device) as number} lit={i === activeRunIndex ? 2 : 0} grow={r.count} minPx={RUN_MIN_PX} data={{ 'data-layer-run': `${r.from}-${r.to}`, 'data-device': r.device }} />);
  const minWidth = mode === 'cells' ? total * CELL_MIN_PX : runs.length * RUN_MIN_PX * 4;

  return (
    <div data-layer-strip data-mode={mode} data-source={source} data-flow={flow.phase} onKeyDown={(e) => { if (e.key === 'Escape' && playing) { e.stopPropagation(); flow.stop(); } }} className="flex flex-col gap-2">
      <p data-layers-summary className="flex flex-wrap gap-x-2 text-xs text-fg-muted">
        <span>{t('engine.layers.summary', { layers: count, devices: deviceCount })}</span>
        {label && <span data-layers-source={source} className="font-medium text-fg">{label}</span>}
        {layersSource === 'derived' && <span data-layers-derived>{t('engine.layers.derived')}</span>}
      </p>
      {mode !== 'text' && (
        <div role="region" aria-label={t('engine.layers.region', { model })} tabIndex={0} className="overflow-x-auto rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring">
          <div className="flex flex-col gap-1" style={{ minWidth: `${minWidth}px` }}>
            {!reduced && (
              <div aria-hidden data-flow-rail className="relative h-2">
                <span data-flow-dot className="absolute inset-y-0 left-0 flex justify-center transition-transform duration-fast ease-snap" style={{ width: `${100 / total}%`, transform: `translateX(${dotAt * 100}%)` }}>
                  <span className={cn('block size-2 shrink-0 rounded-full bg-fg transition-opacity duration-fast ease-snap', playing ? 'opacity-100' : 'opacity-0')} />
                </span>
              </div>
            )}
            <div role="img" aria-label={t('engine.layers.stripAria', { layers: count, devices: deviceCount })} aria-describedby={listId} className="flex">{cells}</div>
            {reduced && (
              <div aria-hidden data-layer-ticks className="flex text-xs tabular-nums text-fg-muted">
                {runs.map((r, i) => (
                  <span key={i} data-tick={r.from} className="flex basis-0 justify-between gap-1 overflow-hidden whitespace-nowrap" style={{ flexGrow: r.count, minWidth: `${mode === 'cells' ? r.count * CELL_MIN_PX : RUN_MIN_PX}px` }}>
                    <span>{n(r.from)}</span>
                    {i === runs.length - 1 && r.to !== r.from && <span data-tick={total}>{n(total)}</span>}
                  </span>
                ))}
              </div>
            )}
          </div>
        </div>
      )}
      {mode === 'text' && <p data-layers-too-many className="text-xs text-fg-muted">{t('engine.layers.tooMany')}</p>}
      <ul data-layers-legend aria-label={t('engine.layers.legendLabel')} className="flex flex-col gap-1 text-xs text-fg-muted sm:flex-row sm:flex-wrap sm:gap-x-4">
        {devices.map((d) => (
          <li key={d.id} data-legend-device={d.id} className="flex items-center gap-1.5">
            {mode !== 'text' && <Swatch index={d.index} />}
            <span>{t('engine.layers.legend', { device: d.name, n: n(d.share.count), total: n(total), pct: pct(d.share.pct) })}</span>
          </li>
        ))}
      </ul>
      {textList}
      {mode !== 'text' && (reduced
        ? <p data-flow-reduced className="text-xs text-fg-muted">{t('engine.layers.reduced', { last: n(total) })}</p>
        : <div className="flex flex-wrap items-center gap-2">
            <Button type="button" variant="secondary" size="sm" data-flow-play onClick={flow.toggle}>{playing ? t('engine.layers.stop') : t('engine.layers.play')}</Button>
            <span data-flow-illustration className="text-xs text-fg-muted">{t('engine.layers.illustration')}</span>
            <span role="status" aria-live="polite" data-flow-status className="sr-only">{flow.phase === 'done' ? t('engine.layers.flowDone') : ''}</span>
          </div>)}
    </div>
  );
}

/** A model row's expandable "Layers": the strip is drawn only while it is open (closed, nothing of it exists on the page, so nothing animates or is announced). */
export function ModelLayers({ model, layers, names, source, layersSource }: { model: string; layers: readonly string[]; names: Readonly<Record<string, string>>; source: PlacementSource; layersSource: LayersSource }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const id = useId();
  return (
    <div data-model-layers className="flex flex-col gap-2">
      <Button type="button" variant="ghost" size="sm" aria-expanded={open} aria-controls={id} aria-label={t('engine.layers.toggleAria', { model })} onClick={() => setOpen((v) => !v)} className="h-line-8 self-start px-2 text-xs">{t('engine.layers.title')}</Button>
      <div id={id} hidden={!open}>{open && <LayerStrip model={model} layers={layers} names={names} source={source} layersSource={layersSource} />}</div>
    </div>
  );
}
