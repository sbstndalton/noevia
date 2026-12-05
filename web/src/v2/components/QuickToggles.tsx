import { Cpu } from 'lucide-react';
import { cn } from '../lib/utils';
import { useShell } from '../shell/shell-context';
import { go } from '../shell/routes';
import { useEngineStats } from '../data/engine-status';
import { useShowUnfinished } from '../lib/unfinished';
import { Tooltip, TooltipContent, TooltipTrigger } from './ui/tooltip';
import '../i18n/chat';
import { useT } from '../i18n';

/**
 * Top-right engine pill (Gemini home, 2026-11-28): a compact pill that reads as floating
 * (raised shadow, full radius) without leaving the topbar's flex row, so there is no overlay or
 * stacking value.
 */
function TogglePill({ label, hint, icon: Icon, on, onChange, compact, plain }: {
  label: string; hint: string; icon: typeof Cpu; on: boolean; onChange: (v: boolean) => void; compact: boolean;
  /** A notice button, not a switch: no pressed state, the label stands alone. */
  plain?: boolean;
}) {
  const t = useT();
  const pill = (
    <button
      type="button"
      aria-pressed={plain ? undefined : on}
      aria-label={plain ? label : on ? t('chat.engine.on', { label }) : t('chat.engine.off', { label })}
      onClick={() => onChange(!on)}
      className={cn(
        'inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full bg-elevated px-2.5 text-xs text-fg-muted shadow-raised transition-colors duration-instant hover:text-fg',
        on && 'text-fg',
        compact && 'px-2',
      )}
    >
      <Icon className="size-3.5" strokeWidth={1.75} />
      {!compact && <span>{label}</span>}
      <span aria-hidden className={cn('size-1.5 rounded-full', plain ? 'bg-danger' : on ? 'bg-success' : 'border border-fg-subtle')} />
    </button>
  );
  return (
    <Tooltip>
      <TooltipTrigger asChild>{pill}</TooltipTrigger>
      <TooltipContent side="bottom">{hint}</TooltipContent>
    </Tooltip>
  );
}

export function QuickToggles() {
  const t = useT();
  const { isMobile } = useShell();
  const stats = useEngineStats();
  const unfinished = useShowUnfinished();
  // One pill: the engine's real state. (A second, browser pill only remembered a choice that nothing used.) In the normal view the engine pill also
  // stays out of the way while the model is up (the Engine page has a rail entry) and shows as a notice when it is down.
  if (!unfinished) {
    if (!stats || stats.up) return null;
    return (
      <div role="group" aria-label={t('chat.engine.offlineGroup')} className="flex items-center gap-1.5">
        <TogglePill label={t('chat.engine.offlineLabel')} hint={t('chat.engine.offlineHint')} icon={Cpu} on={false} onChange={() => go('engine')} compact={isMobile} plain />
      </div>
    );
  }
  return (
    <div role="group" aria-label={t('chat.engine.togglesGroup')} className="flex items-center gap-1.5">
      {/* The engine pill shows the server's real state and opens the Engine page; it cannot start or stop the engine from here. */}
      <TogglePill label={t('chat.engine.label')} hint={stats ? (stats.up ? t('chat.engine.hintUp') : t('chat.engine.hintDown')) : t('chat.engine.hintOpen')} icon={Cpu} on={!!stats?.up} onChange={() => go('engine')} compact={isMobile} />
    </div>
  );
}
