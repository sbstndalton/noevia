import { Card, CardHeader, CardTitle } from '../components/ui/card';
import { cn } from '../lib/utils';
import { formatBinaryBytes } from '../../shared/number-format';
import {
  hasMemoryLine, isWorking, machineState, memoryFigure, READOUT_ORDER,
  type DeviceKind, type DeviceMachine, type DeviceReading, type Held, type ReadoutId,
} from '../data/engine-devices-parse';
import { Flow, Unknown } from './EngineNow';
import { activeLocale, useT } from '../i18n';
import { formatCount, formatPct } from '../i18n/format';
import '../i18n/engine';

// The device readings of the Engine page's Live section (GET /api/engine/devices). Everything here only reads. A number the server did not measure says
// "Not measured" and is never drawn as zero; a machine the server has no reader for says so in one sentence; memory a graphics device shares with the
// computer's RAM says "Uses RAM" and is never added to the RAM figure. No live region lives here: a reading that changes is not announced by itself.

const KIND_KEY = {
  igpu: 'engine.dev.kind.igpu', gpu: 'engine.dev.kind.gpu', ram: 'engine.dev.kind.ram', cpu: 'engine.dev.kind.cpu', ssd: 'engine.dev.kind.ssd', other: 'engine.dev.kind.generic',
} as const satisfies Record<DeviceKind, string>;
const READOUT_KEY = {
  util: 'engine.dev.util', temp: 'engine.dev.temp', power: 'engine.dev.power', clock: 'engine.dev.clock',
} as const satisfies Record<ReadoutId, string>;
/** A stale reading's bar fill: the same tone but a thin line instead of the full-height bar, so frozen figures never look live. It is muted by shape, not by
 *  fading the tone (a faded tone fell under 3:1 against the track: tests/client/v2-engine-seg-contrast.test.cjs). */
const FILL_FULL = 'h-full';
const FILL_STALE = 'h-1';
/** A processor and the RAM are named by what they are (the server's name for them is a bare "CPU" or "RAM"); other devices keep the server's own name. */
const NAMED_BY_KIND: readonly DeviceKind[] = ['ram', 'cpu'];

function NotMeasured() {
  const t = useT();
  return <span title={t('engine.live.notMeasuredTip')} className="text-fg-muted">{t('engine.live.notMeasured')}</span>;
}

/** A bar that fills to `pct` (0 to 100). It is a meter with its numbers in words, so the drawing is never the only way to read it. */
export function Meter({ label, pct, valueText, stale }: { label: string; pct: number; valueText: string; /** The reading is old: the fill is drawn muted (the numbers beside it stay in full strength). */ stale: boolean }) {
  return (
    <div role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)} aria-valuetext={valueText} data-meter {...(stale ? { 'data-stale': 'true' } : {})} className="flex h-2.5 w-full items-center overflow-hidden rounded-full bg-seg-track">
      <span className={cn('block rounded-full bg-seg-model', stale ? FILL_STALE : FILL_FULL)} style={{ width: `${pct}%` }} />
    </div>
  );
}

function Memory({ d, title, stale }: { d: DeviceReading; title: string; stale: boolean }) {
  const t = useT();
  const locale = activeLocale();
  const total = d.memTotalBytes, used = d.memUsedBytes;
  // The bar is capped at full; the words never are: they carry the real ratio, or say plainly that the figures disagree (more used than there is).
  const fig = memoryFigure(used, total);
  const bytes = (n: number) => formatBinaryBytes(n, locale);
  const usedText = used != null && total != null && fig
    ? fig.disagree
      ? t('engine.dev.memDisagree', { used: bytes(used), total: bytes(total) })
      : t('engine.dev.memText', { used: bytes(used), total: bytes(total), pct: formatPct(fig.ratioPct, locale, fig.ratioPct > 0 && fig.ratioPct < 10 ? 1 : 0) })
    : null;
  return (
    <div data-row="memory" className="flex w-full flex-col gap-1">
      <dt className="text-xs text-fg-muted">{t('engine.dev.mem')}</dt>
      <dd className="flex flex-col gap-1.5">
        {fig && usedText && <Meter label={t('engine.dev.memAria', { device: title })} pct={fig.barPct} valueText={usedText} stale={stale} />}
        <span className="text-sm tabular-nums text-fg">
          {usedText ?? (total != null ? t('engine.dev.memTotalOnly', { total: bytes(total) }) : used != null ? t('engine.dev.memUsedOnly', { used: bytes(used) }) : <NotMeasured />)}
        </span>
        {d.usesRam && (
          <span data-uses-ram className="text-xs text-fg-muted"><span className="font-medium">{t('engine.dev.usesRam')}</span> {t('engine.dev.usesRamNote')}</span>
        )}
      </dd>
    </div>
  );
}

function readoutText(id: ReadoutId, value: number, d: DeviceReading, t: ReturnType<typeof useT>): string {
  const locale = activeLocale();
  switch (id) {
    case 'util': return formatPct(value, locale, Number.isInteger(value) ? 0 : 1);
    case 'temp': return t('engine.dev.unit.c', { n: formatCount(value, locale, 1) });
    case 'power': {
      const watts = t('engine.dev.unit.w', { n: formatCount(value, locale, 1) });
      return d.powerScope === 'package' ? t('engine.dev.powerPackage', { value: watts }) : watts;
    }
    case 'clock': return t('engine.dev.unit.mhz', { n: formatCount(value, locale, 0) });
  }
}

function DeviceView({ d, stale, held, live }: { d: DeviceReading; stale: boolean; held: readonly Held[]; live: boolean }) {
  const t = useT();
  const kind = t(KIND_KEY[d.kind]);
  const byKind = NAMED_BY_KIND.includes(d.kind);
  const title = byKind ? kind : d.name ?? kind;
  // Only the gauges the server named are drawn: a member's reduced answer names none.
  // RAM has no load, temperature, power or clock of its own: the server's empty fields there are not four missing readings.
  const named = READOUT_ORDER.filter((id) => id in d.readouts && !(d.kind === 'ram' && d.readouts[id] == null));
  // A device with nothing to show (a member's processor: no memory, no gauges) is left out rather than drawn as a bare heading.
  if (!hasMemoryLine(d) && named.length === 0 && held.length === 0) return null;
  const working = live && held.some((h) => isWorking(h.state));
  return (
    <li data-device={d.id} data-kind={d.kind} {...(working ? { 'data-working': 'true' } : {})} className="flex min-w-0 flex-col gap-2">
      <div className="flex min-w-0 items-baseline justify-between gap-2">
        <span className="truncate text-sm font-medium text-fg" title={title}>{title}</span>
        {!byKind && d.name && <span className="shrink-0 text-xs text-fg-muted">{kind}</span>}
      </div>
      {held.length > 0 && (
        <ul aria-label={t('engine.now.onDevice', { device: title })} className="flex flex-col gap-0.5 text-xs text-fg-muted">
          {held.map((h) => (
            <li key={h.model} data-held={h.model} className="flex min-w-0 flex-wrap justify-between gap-x-2">
              <span className={cn('truncate', live && isWorking(h.state) && 'font-medium text-fg')} title={h.model}>{h.model}</span>
              {h.state === 'unknown' && <span data-held-unknown className="mr-auto shrink-0"><Unknown /> {t('engine.now.activityUnknown')}</span>}
              <span className="shrink-0 tabular-nums">{h.bytes != null ? formatBinaryBytes(h.bytes, activeLocale()) : <NotMeasured />}</span>
            </li>
          ))}
        </ul>
      )}
      {working && <Flow />}
      <dl className="flex flex-wrap gap-x-5 gap-y-2">
        {hasMemoryLine(d) && <Memory d={d} title={title} stale={stale} />}
        {named.map((id) => {
          const value = d.readouts[id];
          return (
            <div key={id} data-readout={id} className={cn('flex min-w-0 flex-col gap-0.5', id === 'util' && value != null && 'min-w-28')}>
              <dt className="text-xs text-fg-muted">{t(READOUT_KEY[id])}</dt>
              <dd className="text-sm tabular-nums text-fg">
                {value == null ? <NotMeasured /> : readoutText(id, value, d, t)}
                {/* How busy the device is, as a bar: only from a measured percentage. */}
                {id === 'util' && value != null && (
                  <div data-busy-bar className="mt-1">
                    <Meter label={t('engine.now.busyAria', { device: title })} pct={value} valueText={readoutText(id, value, d, t)} stale={stale} />
                  </div>
                )}
              </dd>
            </div>
          );
        })}
      </dl>
    </li>
  );
}

/** The devices part of a machine's card. `machine` is what the server said about that machine's devices. */
export function DeviceSection({ machine, name, stale = false, held, live = false }: { machine: DeviceMachine; name: string; /** The reading is older than the stale limit: bars are muted. */ stale?: boolean; /** What each device holds (by device id), when the server says. */ held?: ReadonlyMap<string, Held[]>; /** The reading is current: only then may anything move. */ live?: boolean }) {
  const t = useT();
  const state = machineState(machine);
  return (
    <section data-devices={state} {...(stale ? { 'data-stale': 'true' } : {})} aria-label={t('engine.dev.regionAria', { machine: name })} className="flex flex-col gap-1.5">
      <h3 className="text-xs font-medium text-fg-muted">{t('engine.dev.title')}</h3>
      {state === 'devices'
        ? <ul className="flex flex-col gap-4">{machine.devices.map((d) => <DeviceView key={d.id} d={d} stale={stale} held={held?.get(d.id) ?? []} live={live} />)}</ul>
        : state === 'noReadings'
          ? <div className="flex flex-col gap-0.5"><p data-no-readings className="text-sm text-fg-muted">{t('engine.dev.none')}</p><p className="text-xs text-fg-muted">{t('engine.dev.noneWhy')}</p></div>
          : machine.reason !== 'unsupportedDriver' && <p className="text-sm text-fg-muted">{t('engine.dev.empty')}</p>}
      {/* The reader left a graphics card out because it cannot read that card's driver: said, so the list does not pass for the whole machine. */}
      {machine.reason === 'unsupportedDriver' && <p data-unsupported-driver className="text-xs text-fg-muted">{t('engine.dev.unsupportedDriver')}</p>}
    </section>
  );
}

/** The card for the computer this app runs on: its own readings, named from the server host when known or "This server" on older servers, with a line saying chat models may run elsewhere. */
export function ServerCard({ machine, stale = false, hostName = null, held, live = false }: { machine: DeviceMachine; stale?: boolean; hostName?: string | null; held?: ReadonlyMap<string, Held[]>; live?: boolean }) {
  const t = useT();
  const name = hostName?.trim() || t('engine.dev.thisServer');
  return (
    <Card data-device-card="server">
      <CardHeader><CardTitle>{name}</CardTitle></CardHeader>
      <p className="text-xs text-fg-muted">{t('engine.dev.serverNote')}</p>
      <DeviceSection machine={machine} name={name} stale={stale} held={held} live={live} />
    </Card>
  );
}
