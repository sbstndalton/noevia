import { ChevronRight } from 'lucide-react';
import { useNovieAsks } from '../data/novie-asks';
import { useT } from '../i18n';
import '../i18n/asks';
import '../i18n/common';
import { formatList } from '../i18n/format';
import { NOVIE_ASKS } from '../lib/settings-search';

/** The one row on Accounts & AI, under the accounts. It opens the page (NovieAsks.tsx) at an address of its own; without the server's yes there is no row. */
export function NovieAsksRow({ at }: { at: 'accounts-ai' | 'providers' }) {
  const t = useT();
  const { state } = useNovieAsks();
  if (!state) return null;
  const on = state.providers.filter((p) => p.on).map((p) => p.name);
  return (
    <button type="button" data-novie-asks-row="" onClick={() => { window.location.replace(`#/settings/${at}#${NOVIE_ASKS}`); }}
      className="flex min-h-touch w-full items-center gap-3 rounded-xl bg-surface px-4 py-3 text-left outline-none hover:bg-hover focus-visible:ring-2 focus-visible:ring-brand">
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="text-sm font-medium text-fg">{t('asks.title')}</span>
        <span data-novie-asks-value="" className="text-xs text-fg-muted">{on.length > 0 ? formatList(on, t.locale) : t('common.off')}</span>
      </span>
      <ChevronRight aria-hidden strokeWidth={1.75} className="size-4 shrink-0 text-fg-subtle" />
    </button>
  );
}
