import { useCallback, useEffect, useState } from 'react';
import { fetchAutoRoles, fetchInstalledModels, type AutoRoles } from '../../shared/api';
import type { InstalledModel } from '../../shared/types';
import { useModelsChanged } from '../../shared/models-changed';
import { Switch } from '../components/ui/switch';
import { useT } from '../i18n';
import '../i18n/engine';
import '../i18n/common';
import { plainError } from '../lib/errors';
import { cn } from '../lib/utils';
import { Models } from './Engine';
import type { Notice } from './EngineAdmin';
import { ModelSearch } from './EngineGet';

// S5 Models tab of the AI pane (plan 2026-12-02-single-pane-models-providers §2.3, A1, A3, A4, A5): "On <machine>" (the installed models, as the Engine page
// lists them) and "Available" (the shared one-bar search of EngineGet.tsx: paste a link or search the hub). Administrators only for Available; members see the
// installed list.

const TAB = 'inline-flex h-8 shrink-0 items-center whitespace-nowrap rounded-full px-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring';

export function AiModels({ admin, catalogOn, machine }: { admin: boolean; catalogOn: boolean; machine: string | null }) {
  const t = useT();
  const where = machine ?? t('ai.models.engineMachine');
  const [view, setView] = useState<'installed' | 'available'>('installed');
  const [fitOnly, setFitOnly] = useState(true);
  const [models, setModels] = useState<InstalledModel[] | null>(null);
  const [roles, setRoles] = useState<AutoRoles | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const refresh = useCallback(() => {
    fetchInstalledModels().then((rows) => { setModels(rows); setError(null); }).catch((e: unknown) => setError(plainError(e, t('engine.listFailed'))));
    if (admin) fetchAutoRoles().then((r) => setRoles(r.roles)).catch(() => undefined);
  }, [admin]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { refresh(); }, [refresh]);
  useModelsChanged(refresh);
  const canGet = admin && catalogOn;
  const count = models ? models.filter((m) => !m.missingFile).length : null;
  const shownView = canGet ? view : 'installed';

  return (
    <section data-ai-models aria-labelledby="ai-models-heading" className="flex flex-col gap-4">
      <h2 id="ai-models-heading" className="sr-only">{t('ai.tab.models')}</h2>
      <div className="flex flex-wrap items-center justify-between gap-3">
        {!canGet ? (
          <p data-models-view="installed" className="text-sm font-medium text-fg">
            {count === null ? t('ai.models.installed', { machine: where }) : t('ai.models.installedCount', { machine: where, n: String(count) })}
          </p>
        ) : (
          <span role="group" aria-label={t('ai.tab.models')} className="inline-flex w-fit max-w-full items-center gap-1 overflow-x-auto rounded-full bg-surface p-1">
            <button type="button" data-models-view="installed" aria-pressed={shownView === 'installed'} onClick={() => setView('installed')}
              className={cn(TAB, shownView === 'installed' ? 'bg-selected font-medium text-fg' : 'text-fg-muted hover:text-fg')}>
              {count === null ? t('ai.models.installed', { machine: where }) : t('ai.models.installedCount', { machine: where, n: String(count) })}
            </button>
            <button type="button" data-models-view="available" aria-pressed={shownView === 'available'} onClick={() => setView('available')}
              className={cn(TAB, shownView === 'available' ? 'bg-selected font-medium text-fg' : 'text-fg-muted hover:text-fg')}>
              {t('ai.models.available')}
            </button>
          </span>
        )}
        {shownView === 'available' && (
          <label className="flex items-center gap-2 text-sm text-fg-muted">
            <Switch data-fit-only checked={fitOnly} onCheckedChange={setFitOnly} />
            <span>{t('ai.models.fitOnly', { machine: where })}</span>
          </label>
        )}
      </div>
      {!admin && <p className="text-xs text-fg-subtle">{t('ai.models.memberNote')}</p>}
      {shownView === 'installed' ? (
        <div className="flex flex-col gap-3">
          {admin && notice && <p role={notice.ok ? 'status' : 'alert'} className={cn('text-sm', notice.ok ? 'text-fg-muted' : 'text-danger')}>{notice.text}</p>}
          <Models models={models} error={error} roles={roles} admin={admin} onChanged={refresh} onNotice={setNotice} />
        </div>
      ) : (
        <ModelSearch machine={where} fitOnly={fitOnly} progress="tray" />
      )}
    </section>
  );
}
