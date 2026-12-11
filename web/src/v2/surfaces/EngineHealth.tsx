import { useMemo, type ReactNode } from 'react';
import { fetchInstalledModels } from '../../shared/api';
import { isResident } from '../../shared/model-residency';
import { formatBinaryUnit } from '../../shared/number-format';
import { fetchBudget } from '../data/engine-admin';
import { fetchDevices } from '../data/engine-devices';
import { memoryFigure, type DeviceReading } from '../data/engine-devices-parse';
import { autoBudget, engineGpus, engineMachine, engineRam } from '../data/engine-health';
import { useFeature } from '../data/features';
import { LIVE_INTERVALS } from '../data/engine-live-intervals';
import { usePolled } from '../data/poll';
import { activeLocale, useT } from '../i18n';
import { formatCount, formatPct } from '../i18n/format';
import '../i18n/engine';
import { Meter } from './EngineDevices';

// The engine's health inside the Noevia engine's Status block on the AI page (plan 2026-12-02 §2.3, §2.4, A6, S4): one row per graphics card (memory bar,
// power, busy), the cards that run models marked apart from the others, RAM, the loaded models and the automatic memory budget. It only reads, at the Engine
// Live pace (a hidden tab asks nothing: usePolled). A figure the server did not measure says "Not measured yet", never a dash or a zero. Members see the same
// health (the server sends them its reduced device fields); no address is ever drawn here, and the machine is always named by the server, never "This machine".

const keepTrying = { keepRetrying: true } as const;

function NotYet() {
  const t = useT();
  return <span data-not-measured className="text-fg-muted">{t('ai.engine.notMeasured')}</span>;
}

/** One memory line: a bar with the used and total figures in words, or "Not measured yet" when either figure is missing. */
function MemoryLine({ d, label }: { d: DeviceReading; label: string }) {
  const t = useT();
  const locale = activeLocale();
  const fig = memoryFigure(d.memUsedBytes, d.memTotalBytes);
  if (!fig || d.memUsedBytes == null || d.memTotalBytes == null) {
    // A graphics card whose power or busy figure is read but never its memory: the driver does not report it (the Intel `xe` driver has no
    // memory-in-use file), so "Not measured yet" would promise a figure that never comes.
    const read = d.kind !== 'ram' && d.kind !== 'cpu' && Object.values(d.readouts).some((v) => v != null);
    return <span className="text-xs">{read ? <span data-mem-not-reported className="text-fg-muted">{t('ai.engine.memNotReported')}</span> : <NotYet />}</span>;
  }
  // One unit for every line (a small card in MiB under a big one in GiB reads as a different scale).
  const gib = (bytes: number) => formatBinaryUnit(bytes / 2 ** 30, 'GiB', locale, { max: 1 });
  const used = gib(d.memUsedBytes), total = gib(d.memTotalBytes);
  const text = fig.disagree ? t('engine.dev.memDisagree', { used, total }) : t('ai.engine.memUsed', { used, total });
  return (
    <span className="flex min-w-0 items-center gap-2">
      <span className="w-24 shrink-0 sm:w-32"><Meter label={label} pct={fig.barPct} valueText={text} stale={false} /></span>
      <span className="text-xs tabular-nums text-fg">{text}</span>
    </span>
  );
}

/** A gauge the server named: its figure, or "Not measured yet" when it sent null. A gauge it left out (a member's reduced answer) is not drawn. */
function Gauge({ d, id, label, format }: { d: DeviceReading; id: 'power' | 'util' | 'temp'; label: string; format: (n: number) => string }) {
  if (!(id in d.readouts)) return null;
  const v = d.readouts[id];
  return (
    <span data-gauge={id} className="text-xs text-fg-muted">
      {label} <span className="tabular-nums text-fg">{v == null ? <NotYet /> : format(v)}</span>
    </span>
  );
}

function GpuRow({ d, role }: { d: DeviceReading; /** What the server says the card is for; null when it does not say. */ role: 'inference' | 'other' | null }) {
  const t = useT();
  const locale = activeLocale();
  const name = d.name ?? t(d.kind === 'igpu' ? 'engine.dev.kind.igpu' : 'engine.dev.kind.gpu');
  return (
    <li data-engine-gpu={d.id} data-gpu-role={role ?? undefined} className="flex min-w-0 flex-col gap-1">
      <span className="truncate text-xs font-medium text-fg" title={name}>{name}</span>
      <MemoryLine d={d} label={t('engine.dev.memAria', { device: name })} />
      <span className="flex flex-wrap gap-x-4 gap-y-0.5">
        <Gauge d={d} id="power" label={t('engine.dev.power')} format={(n) => t('engine.dev.unit.w', { n: formatCount(n, locale, 0) })} />
        <Gauge d={d} id="util" label={t('engine.dev.util')} format={(n) => formatPct(n, locale, 0)} />
        <Gauge d={d} id="temp" label={t('engine.dev.temp')} format={(n) => t('engine.dev.unit.c', { n: formatCount(n, locale, 0) })} />
      </span>
    </li>
  );
}

function Part({ title, children, part }: { title: string; children: ReactNode; part: string }) {
  return (
    <div data-engine-part={part} className="flex min-w-0 flex-col gap-1.5">
      <h5 className="text-xs font-medium text-fg-subtle">{title}</h5>
      {children}
    </div>
  );
}

/** The engine's health. `machineId` is the provider's machine; `machineName` the registry's name for it (administrators only), else the devices answer's own. */
export function EngineHealth({ machineId, machineName, admin }: { machineId: string | null; machineName: string | null; admin: boolean }) {
  const t = useT();
  const on = useFeature('engineView').on;
  // A 404 (the route is not on this server yet) is read once and then left alone; other failures keep the last reading and retry, slowing down.
  const devices = usePolled(fetchDevices, LIVE_INTERVALS.devices ?? 10_000, (a) => a.available, { ...keepTrying, enabled: on });
  const models = usePolled(fetchInstalledModels, LIVE_INTERVALS.machines, () => true, { ...keepTrying, enabled: on });
  // The budget is an administrator's setting (a member is refused): read once, only for an administrator.
  const budget = usePolled(fetchBudget, LIVE_INTERVALS.slow, () => false, { enabled: on && admin });

  const reading = devices.data?.available ? devices.data.reading : null;
  const machine = useMemo(() => engineMachine(reading, machineId), [reading, machineId]);
  const auto = useMemo(() => autoBudget(budget.data), [budget.data]);
  if (!on || !devices.data) return null;

  const name = machineName?.trim() || machine?.name?.trim() || null;
  const gpus = machine ? engineGpus(machine) : null;
  const ram = machine ? engineRam(machine) : null;
  const loaded = models.data ? models.data.filter(isResident).map((m) => m.name) : null;
  const gib = (n: number) => formatBinaryUnit(n, 'GiB', activeLocale(), { max: 1 });

  return (
    <section data-engine-health aria-label={name ? t('ai.engine.regionAria', { machine: name }) : t('ai.engine.regionAriaPlain')} className="mt-1 flex flex-col gap-3 rounded-md bg-field p-3">
      {name && <p data-engine-machine className="text-xs text-fg-muted">{t('ai.engine.on', { machine: name })}</p>}
      {devices.error && reading && <p className="text-xs text-fg-muted">{t('engine.dev.stale')}</p>}
      {/* A6: the cards that run models apart from the others, when the server says which is which; one plain list when it does not. */}
      <Part part="gpus" title={t(gpus?.marked ? 'ai.engine.gpusModels' : 'ai.engine.gpus')}>
        {gpus && gpus.inference.length > 0
          ? <ul className="flex flex-col gap-3">{gpus.inference.map((d) => <GpuRow key={d.id} d={d} role={gpus.marked ? 'inference' : null} />)}</ul>
          : <span className="text-xs"><NotYet /></span>}
      </Part>
      {gpus && gpus.other.length > 0 && (
        <Part part="other-gpus" title={t('ai.engine.gpusOther')}>
          <ul className="flex flex-col gap-3">{gpus.other.map((d) => <GpuRow key={d.id} d={d} role="other" />)}</ul>
        </Part>
      )}
      <Part part="ram" title={t('ai.engine.ram')}>
        {ram ? <MemoryLine d={ram} label={t('engine.dev.memAria', { device: t('ai.engine.ram') })} /> : <span className="text-xs"><NotYet /></span>}
      </Part>
      {loaded && (
        <Part part="loaded" title={t('ai.engine.loaded')}>
          {loaded.length > 0
            ? <ul className="flex flex-wrap gap-1.5">{loaded.map((m) => <li key={m}><code className="rounded bg-surface px-1.5 py-0.5 text-xs text-fg">{m}</code></li>)}</ul>
            : <span className="text-xs text-fg-muted">{t('ai.engine.noneLoaded')}</span>}
        </Part>
      )}
      {auto && (
        <p data-engine-budget title={t('ai.engine.budgetTip')} className="text-xs text-fg">
          {t('ai.engine.budget', { total: gib(auto.gib), vram: gib(auto.vramGib), ram: gib(auto.ramGib) })}
        </p>
      )}
    </section>
  );
}
