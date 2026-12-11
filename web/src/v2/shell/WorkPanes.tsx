// Settings > Scheduled tasks, Browser, Projects, Sharing and access, Maintenance. Each shows what Noevia really has: the agent limits (GET/PUT
// /api/agents/settings), the server's isolated-browser switch (read only), the person's projects, and link rows that open the page that already
// holds Members, Web address, Devices, Backups, Storage, Your data and Engine health. No secret value is read or shown anywhere here.
import { useEffect, useState } from 'react';
import { fetchAgentsSettings, putAgentsSettings } from '../data/agents-api';
import type { ParsedSettings } from '../data/agents-parse';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Switch } from '../components/ui/switch';
import { useFeature } from '../data/features';
import { useSession } from '../data/session';
import { useWorkspace } from '../data/workspace';
import { useT } from '../i18n';
import { formatCount } from '../i18n/format';
import '../i18n/common';
import '../i18n/settings';
import '../i18n/shell';
import { Row, Section } from './settings-ui';

export function ScheduledTasksPane() {
  const t = useT();
  const [s, setS] = useState<ParsedSettings | null | undefined>(undefined);
  const [cap, setCap] = useState('');
  const [line, setLine] = useState('');
  useEffect(() => {
    let live = true;
    void fetchAgentsSettings().then((v) => { if (live) { setS(v); setCap(v?.dailyTokenCap != null ? String(v.dailyTokenCap) : ''); } }).catch(() => { if (live) setS(null); });
    return () => { live = false; };
  }, []);
  const save = async (patch: { paused?: boolean; dailyTokenCap?: number }) => {
    setLine('');
    try { const next = await putAgentsSettings(patch); setS(next); setCap(next.dailyTokenCap != null ? String(next.dailyTokenCap) : ''); setLine(t('settings.sched.saved')); } catch { setLine(t('settings.sched.saveFailed')); }
  };
  if (s === undefined) return <div data-sched-pane="" />;
  if (s === null) return <p data-sched-pane="" role="status" className="text-sm text-fg-muted">{t('settings.sched.unavailable')}</p>;
  const num = (n: number | null) => (n == null ? t('settings.sched.none') : formatCount(n, t.locale, 0));
  const capNumber = Number(cap);
  const capOk = cap.trim() !== '' && Number.isFinite(capNumber) && capNumber >= 0 && capNumber !== s.dailyTokenCap;
  return (
    <div data-sched-pane="" className="flex flex-col gap-6">
      <p className="text-sm text-fg-muted">{t('settings.sched.hint')}</p>
      {line && <p role="status" className="text-sm text-fg-muted">{line}</p>}
      <Section title={t('settingsPage.scheduledTasks')}>
        <Row label={t('settings.sched.paused')} hint={t('settings.sched.pausedHint')} isDefault={!s.paused} onReset={() => void save({ paused: false })}>
          <Switch aria-label={t('settings.sched.paused')} checked={s.paused} onCheckedChange={(v) => void save({ paused: v })} />
        </Row>
        <Row label={t('settings.sched.cap')} hint={t('settings.sched.capHint')}>
          <Input type="number" min={0} aria-label={t('settings.sched.cap')} value={cap} onChange={(e) => setCap(e.target.value)} className="w-32" />
          <Button size="sm" variant="outline" disabled={!capOk} onClick={() => void save({ dailyTokenCap: Math.round(capNumber) })}>{t('settings.sched.save')}</Button>
        </Row>
        <Row label={t('settings.sched.used')}><span data-sched-used="" className="text-sm text-fg-muted">{num(s.usedToday)}</span></Row>
      </Section>
      <Section title={t('settings.sched.fixedHint')}>
        <Row label={t('settings.sched.runCap')}><span className="text-sm text-fg-muted">{num(s.runTokenCap)}</span></Row>
        <Row label={t('settings.sched.maxRun')}><span className="text-sm text-fg-muted">{num(s.maxRunSecs)}</span></Row>
        <Row label={t('settings.sched.fullAuto')}><span className="text-sm text-fg-muted">{t(s.fullAuto ? 'settings.state.on' : 'settings.state.off')}</span></Row>
      </Section>
    </div>
  );
}

export function BrowserPane() {
  const t = useT();
  const f = useFeature('browserExecutor');
  return (
    <div data-browser-pane="" className="flex flex-col gap-6">
      <p className="text-sm text-fg-muted">{t('settings.browser.hint')}</p>
      <Section title={t('settings.browser.status')} hint={t('settings.browser.statusHint')}>
        <Row label={t('settings.browser.status')}><span data-browser-state={f.known ? (f.on ? 'on' : 'off') : 'unknown'} className="text-sm text-fg-muted">{f.known ? t(f.on ? 'settings.state.on' : 'settings.state.off') : t('settings.env.unknown')}</span></Row>
      </Section>
    </div>
  );
}

export function ProjectsPane({ onOpenPage }: { onOpenPage: (page: string) => void }) {
  const t = useT();
  const { projects, loaded } = useWorkspace();
  const open = () => { window.location.hash = '#/projects'; };
  void onOpenPage;
  return (
    <div data-projects-pane="" className="flex flex-col gap-4">
      <p className="text-sm text-fg-muted">{t('settings.projects.hint')}</p>
      <div className="flex"><Button size="sm" variant="outline" onClick={open}>{t('settings.open')} {t('settingsPage.projects')}</Button></div>
      {loaded && projects.length === 0 && <p data-projects-empty="" className="text-sm text-fg-muted">{t('settings.projects.empty')}</p>}
      <ul className="flex flex-col gap-1">
        {projects.map((p) => (
          <li key={p.id} data-project-row={p.id} className="flex items-center gap-3 rounded-lg bg-surface px-3 py-2">
            <span className="min-w-0 flex-1 truncate text-sm text-fg">{p.name}</span>
            <span className="shrink-0 text-xs text-fg-subtle">{[p.pinned ? t('settings.projects.pinned') : null, p.archived ? t('settings.projects.archived') : null, t('settings.projects.chats', { count: (p.chats || []).length })].filter(Boolean).join(' · ')}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function LinkRows({ rows, onOpenPage }: { rows: { page: string; label: string; hint: string; admin?: boolean }[]; onOpenPage: (page: string) => void }) {
  const t = useT();
  const isAdmin = useSession().user.role === 'admin';
  return (
    <div className="flex flex-col gap-1.5">
      {rows.filter((r) => isAdmin || !r.admin).map((r) => (
        <Row key={r.page} label={r.label} hint={r.hint}>
          <Button size="sm" variant="outline" data-open-page={r.page} onClick={() => onOpenPage(r.page)}>{t('settings.open')}</Button>
        </Row>
      ))}
    </div>
  );
}

export function SharingPane({ onOpenPage }: { onOpenPage: (page: string) => void }) {
  const t = useT();
  return (
    <div data-sharing-pane="" className="flex flex-col gap-4">
      <p className="text-sm text-fg-muted">{t('settings.share.hint')}</p>
      <LinkRows onOpenPage={onOpenPage} rows={[
        { page: 'Members', label: t('settings.share.members'), hint: t('settings.share.membersHint'), admin: true },
        { page: 'Web address', label: t('settings.share.web'), hint: t('settings.share.webHint'), admin: true },
        { page: 'Devices', label: t('settings.share.devices'), hint: t('settings.share.devicesHint') },
        { page: 'Account', label: t('settings.share.browsers'), hint: t('settings.share.browsersHint') },
      ]} />
    </div>
  );
}

export function MaintenancePane({ onOpenPage }: { onOpenPage: (page: string) => void }) {
  const t = useT();
  return (
    <div data-maintenance-pane="" className="flex flex-col gap-4">
      <p className="text-sm text-fg-muted">{t('settings.maint.hint')}</p>
      <LinkRows onOpenPage={onOpenPage} rows={[
        { page: 'Backups', label: t('settings.maint.backups'), hint: t('settings.maint.backupsHint'), admin: true },
        { page: 'Integrations', label: t('settings.maint.storage'), hint: t('settings.maint.storageHint') },
        { page: 'Your data', label: t('settings.maint.data'), hint: t('settings.maint.dataHint') },
        { page: 'Engine', label: t('settings.maint.health'), hint: t('settings.maint.healthHint') },
      ]} />
    </div>
  );
}
