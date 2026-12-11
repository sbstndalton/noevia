import { useId, useState, type ReactNode } from 'react';
import { ChevronRight } from 'lucide-react';
import { cn } from '../lib/utils';
import { groupModels, matchesQuery, paramsHint, type ModelBadge, type ModelTier, type TieredModel } from '../lib/model-tiers';
import type { InstalledModel } from '../../shared/types';
import '../i18n/chat';
import { useT, type V2Key } from '../i18n';

// The grouped rows of the model picker: a heading per capability tier, rows best-first inside it, capability badges on each row, and System & Draft
// collapsed at the bottom. The grouping rules live in ../lib/model-tiers.ts; this file only draws them.

export const TIER_LABEL = {
  frontier: 'chat.model.tier.frontier',
  flagship: 'chat.model.tier.flagship',
  balanced: 'chat.model.tier.balanced',
  swift: 'chat.model.tier.swift',
  system: 'chat.model.tier.system',
} as const satisfies Record<ModelTier, V2Key>;

const BADGE_LABEL = {
  vision: 'chat.model.badge.vision',
  tools: 'chat.model.badge.tools',
  reasoning: 'chat.model.badge.reasoning',
  loopedDepth: 'chat.model.badge.loopedDepth',
  multiAgent: 'chat.model.badge.multiAgent',
} as const satisfies Record<ModelBadge, V2Key>;

/** The search box appears once the list is long enough to need it. */
export const MODEL_SEARCH_MIN = 8;

/** "35B · 3B active", "27B", or null when the id says nothing about its size. */
export function useParamsText(): (id: string) => string | null {
  const t = useT();
  return (id) => {
    const p = paramsHint(id);
    return p ? (p.active ? t('chat.model.paramsActive', { total: p.total, active: p.active }) : p.total) : null;
  };
}

/** The row's capability badges: Vision, Tools, Reasoning, Looped Depth, Multi-Agent, in that order, only the ones that apply. */
export function ModelBadges({ item }: { item: TieredModel }) {
  const t = useT();
  if (!item.badges.length) return null;
  return (
    <span className="mt-1 flex flex-wrap gap-1">
      {item.badges.map((b) => (
        <span key={b} data-badge={b} className={cn('rounded-sm px-1.5 text-xs', b === 'loopedDepth' ? 'bg-selected text-fg' : 'bg-hover text-fg-muted')}>{t(BADGE_LABEL[b])}</span>
      ))}
    </span>
  );
}

/** The model search box (a long list only). Down arrow moves into the list. */
export function ModelSearch({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const t = useT();
  return (
    <input
      type="search"
      value={value}
      onChange={(e) => onChange(e.target.value)}
      onKeyDown={(e) => {
        if (e.key !== 'ArrowDown') return;
        const first = e.currentTarget.parentElement?.querySelector<HTMLElement>('[role="menuitemradio"], [role="menuitem"], button:not([disabled])');
        if (first) { e.preventDefault(); first.focus(); }
      }}
      aria-label={t('chat.model.search')}
      placeholder={t('chat.model.search')}
      className="mx-2 mb-1 h-control rounded-md bg-field px-3 text-sm text-fg outline-none placeholder:text-fg-subtle focus-visible:ring-2 focus-visible:ring-ring phone:min-h-touch"
    />
  );
}

/** Models grouped by tier. `renderRow` draws one row; `selected` is the model the chat holds (System & Draft opens when it is in there). */
export function TierGroups({ models, nameOf, query = '', selected = null, renderRow }: { models: readonly InstalledModel[]; nameOf: (id: string) => string; query?: string; selected?: string | null; renderRow: (item: TieredModel) => ReactNode }) {
  const t = useT();
  const systemId = useId();
  const [systemOpen, setSystemOpen] = useState<boolean | null>(null);
  const shown = models.filter((m) => matchesQuery(m, nameOf(m.name), query));
  const groups = groupModels(shown);
  if (!groups.length) return query.trim() ? <p role="status" className="px-2 py-2 text-xs text-fg-muted">{t('chat.model.noMatch')}</p> : null;
  const headings = groups.length > 1;
  return (
    <>
      {groups.map((g) => {
        const label = t(TIER_LABEL[g.tier]);
        if (g.tier === 'system') {
          const open = systemOpen ?? (query.trim() !== '' || (selected !== null && g.rows.some((r) => r.model.name === selected)));
          return (
            <div key={g.tier} data-tier={g.tier} className="flex flex-col">
              <button type="button" role="menuitem" tabIndex={-1} aria-expanded={open} aria-controls={systemId} onClick={() => setSystemOpen(!open)} className="flex min-h-11 w-full items-center gap-1.5 rounded-md px-2 text-left text-xs font-medium text-fg-muted hover:bg-hover hover:text-fg focus-visible:bg-hover">
                <ChevronRight aria-hidden className={cn('size-3.5 transition-transform duration-instant', open && 'rotate-90')} />
                <span>{label} · {g.rows.length}</span>
              </button>
              <div id={systemId} hidden={!open} className="flex flex-col">{open && g.rows.map(renderRow)}</div>
            </div>
          );
        }
        return (
          <div key={g.tier} data-tier={g.tier} className="flex flex-col">
            {headings && <p className="px-2 pt-2 pb-0.5 text-xs font-medium text-fg-muted">{label}</p>}
            {g.rows.map(renderRow)}
          </div>
        );
      })}
    </>
  );
}
