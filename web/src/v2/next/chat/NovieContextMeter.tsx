// UI-B11: Honest, calm context & split-brain telemetry pill for /next Novie Main Thread header.
// Reuses useSideContext() (real /api/engine/brain-mode + /api/engine/devices readings only, never fabricated numbers).
// Strictly hidden (renders NOTHING, ZERO fetches!) when locked, checking, unreachable, sleeping,
// in a private round, stopped, non-admin, or when Engine view is off.
import { useContext, useSyncExternalStore } from 'react';
import { useFeature } from '../../data/features';
import { useNovieLog } from '../../data/novie-log';
import { herIsHeld, useHer } from '../../data/novie-mood';
import { novieTabOf } from '../../data/novie-tab';
import { SessionContext } from '../../data/session';
import { useT } from '../../i18n';
import '../../i18n/engine';
import { formatPct } from '../../i18n/format';
import '../../i18n/next';
import { useNovieHome } from '../../shell/novie-home';
import { useSideContext } from '../side/context';
import './novie-context-meter.css';

function NovieContextMeterReading() {
  const t = useT();
  const reading = useSideContext();
  if (!reading) return null;
  const modeLabel = t(reading.mode === 'split' ? 'next.context.split' : 'next.context.single');
  return (
    <div
      className="nv-ctx-meter"
      data-novie-context-meter=""
      data-context-mode={reading.mode}
      aria-label={modeLabel}
    >
      <span className="nv-ctx-mode">
        <i aria-hidden="true" />
        {reading.mode === 'split' && <i aria-hidden="true" />}
        <span>{modeLabel}</span>
      </span>
      {reading.slots.map(({ id, percent }) => {
        const slotLabel = reading.mode === 'split' || reading.slots.length > 1
          ? t('engine.slots.name', { n: String(id + 1) })
          : t('engine.slots.context');
        return (
          <span
            key={id}
            className="nv-ctx-slot"
            role="meter"
            aria-label={slotLabel}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={percent}
          >
            <span>{slotLabel}</span>
            <b>{t('next.context.full', { value: formatPct(percent) })}</b>
          </span>
        );
      })}
    </div>
  );
}

function HeldTabGate({ userId }: { userId: string }) {
  const tab = novieTabOf(userId);
  const state = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  const log = useNovieLog(tab.log);
  const doing = tab.doing();
  if (state.at === 'locked' || state.at === 'unreachable') return null;
  if (state.at === 'open') {
    if (state.mood === 'asleep' || state.mood === 'away' || state.live?.asleepUntil) return null;
    if (state.live?.stopping) return null;
    if (doing?.kind === 'own' || doing?.kind === 'night') return null;
    if (log && !log.lost && log.rows[0]?.end === 'stopped') return null;
  }
  return <NovieContextMeterReading />;
}

export function NovieContextMeter() {
  const novieOn = useNovieHome().on;
  const her = useHer();
  const session = useContext(SessionContext);
  const engineOn = useFeature('engineView').on;
  if (!novieOn || !engineOn || session?.user.role !== 'admin') return null;
  if (her.at !== 'open' || her.mood !== 'awake' || her.asleepOver) return null;
  const userId = session.user.id;
  if (userId && herIsHeld()) return <HeldTabGate userId={userId} />;
  return null;
}
