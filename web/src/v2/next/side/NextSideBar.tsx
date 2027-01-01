// Desktop v66 rail and collapsible place list. The phone keeps its full-screen sheet.
import { useContext, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react';
import { PanelLeftClose, PanelLeftOpen, Search, Settings, X } from 'lucide-react';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '../../components/ui/tooltip';
import type { Nav, NavPlace } from '../../shell/nav-list';
import { useTaskRuns } from '../tasks/task-runs';
import { safeLocal } from '../../../shared/safe-storage';
import { SessionContext } from '../../data/session';
import { useT } from '../../i18n';
import { formatCount } from '../../i18n/format';
import { surfaceLabel } from '../../i18n/labels';
import '../../i18n/agents';
import '../../i18n/common';
import '../../i18n/next';
import '../../i18n/shell';
import { AgentStopSection } from '../../shell/Rail';
import { closeSettingsPage, openSettingsPage } from '../../shell/settings-nav';
import { NextIcon, type NextIconName } from '../icons';
import { NextLogo } from '../NextLogo';
import { MORE_SUB } from '../menu/pages';
import {
  SIDE_SLIM_KEY,
  SIDE_SLIM_WIDTH,
  SIDE_WIDTH_DEFAULT,
  SIDE_WIDTH_KEY,
  SIDE_WIDTH_MAX,
  SIDE_WIDTH_MIN,
  clampSideWidth,
  getSideScroll,
  rememberNonSettingsHash,
  setSideScroll,
  sidePlaceOf,
  type SidePlace,
} from './model';
import { ChatSideBody, CodeSideBody, DiarySideBody, NovieSideBody, SettingsSideBody, TasksSideBody, type SidePlacesProps } from './SidePlaces';
import './side.css';

export interface NextSideBarProps extends SidePlacesProps {
  /** Phone sheet mode: tapping the logo or close button closes the sheet; hides desktop mode chooser/rail controls; 3-item foot row. */
  phone?: boolean;
  nav?: Nav;
  onPick?: (place: NavPlace) => void;
  onClose?: () => void;
  /** Optional count of tasks needing attention (only when unlocked & known). */
  tasksCount?: number | null;
  /** Optional count of Code tasks waiting for approval (never gated on Novie lock). */
  codeCount?: number | null;
  /** True when Code tasks could not be read right now. */
  codeUnknown?: boolean;
}

const PLACE_ICON: Partial<Record<NavPlace['id'], NextIconName>> = {
  diary: 'diary', classic: 'chat', agent: 'chat', tasks: 'tasks', code: 'code', back: 'back', made: 'made', screen: 'screen',
};

function readStoredSlim(): boolean {
  return safeLocal.get(SIDE_SLIM_KEY) === '1';
}

function readStoredWidth(): number {
  const raw = safeLocal.get(SIDE_WIDTH_KEY);
  return raw ? clampSideWidth(Number(raw)) : SIDE_WIDTH_DEFAULT;
}

export function placeHeading(place: SidePlace, t: ReturnType<typeof useT>, hers = true): string {
  switch (place) {
    case 'diary': return surfaceLabel(t, 'diary');
    case 'chat': return t('next.bar.chat');
    case 'novie': return hers ? t('shell.mode.novie') : surfaceLabel(t, 'agents');
    case 'tasks': return t('next.bar.tasks');
    case 'code': return surfaceLabel(t, 'code');
    case 'settings': return t('common.settings');
    case 'search': return t('next.menu.search');
  }
}

export function NextSideBar({
  nav, onPick, hers,
  locked,
  page,
  sub,
  app,
  places,
  apps,
  phone,
  onClose,
  onGo,
  tasksCount,
  codeCount,
  codeUnknown,
}: Omit<NextSideBarProps, 'query'>) {
  const t = useT();
  const session = useContext(SessionContext);
  const place = sidePlaceOf(page, sub, app, hers);
  const inside = !!nav?.hers && page !== 'settings';
  const make = inside && sub[0] === MORE_SUB && sub[1] === 'made';
  const heading = make ? t('next.bar.made') : app === 'novie-computer' ? t('next.bar.screen') : placeHeading(place, t, hers);
  const { runs } = useTaskRuns();
  const [query, setQuery] = useState('');
  const [entering, setEntering] = useState(false);
  const [slim, setSlim] = useState<boolean>(() => (!phone ? readStoredSlim() : false));
  const [sideWidth, setSideWidth] = useState<number>(() => (!phone ? readStoredWidth() : SIDE_WIDTH_DEFAULT));
  const prevPlace = useRef<SidePlace>(place);
  const scrollRef = useRef<HTMLDivElement>(null);
  const shellRef = useRef<HTMLDivElement>(null);

  // Sync desktop slim rail class, custom width, and --nx-side-active-w (consumed by Settings modal inset in tokens.css).
  useLayoutEffect(() => {
    if (phone) {
      document.documentElement.style.removeProperty('--nx-side-active-w');
      return undefined;
    }
    const aside = shellRef.current?.closest<HTMLElement>('[data-next-side]');
    if (!aside) return undefined;
    aside.classList.toggle('nx-side-slim', slim);
    const activeW = slim ? `${SIDE_SLIM_WIDTH}px` : `${sideWidth}px`;
    document.documentElement.style.setProperty('--nx-side-active-w', activeW);
    if (slim) {
      aside.dataset.sideSlim = 'true';
      aside.style.removeProperty('--nx-side-w');
    } else {
      delete aside.dataset.sideSlim;
      aside.style.setProperty('--nx-side-w', `${sideWidth}px`);
    }
    return () => {
      document.documentElement.style.removeProperty('--nx-side-active-w');
    };
  }, [phone, slim, sideWidth]);

  useEffect(() => {
    if (phone) return;
    safeLocal.set(SIDE_SLIM_KEY, slim ? '1' : '0');
  }, [phone, slim]);

  // Remember last non-Settings hash so Settings -> Back returns where he came from.
  if (place !== 'settings' && typeof window !== 'undefined') {
    rememberNonSettingsHash(window.location.hash);
  }

  // Restore scroll position per place and run quiet entering transition when place changes.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (prevPlace.current !== place) {
      setQuery('');
      prevPlace.current = place;
      setEntering(true);
      if (el) el.scrollTop = getSideScroll(place);
      const id = window.setTimeout(() => setEntering(false), 320);
      return () => window.clearTimeout(id);
    }
    if (el) el.scrollTop = getSideScroll(place);
    return undefined;
  }, [place]);

  const handleBack = () => {
    closeSettingsPage();
  };

  const toggleSlim = () => setSlim((v) => !v);

  const commitWidth = (next: number) => {
    const clamped = clampSideWidth(next);
    setSideWidth(clamped);
    safeLocal.set(SIDE_WIDTH_KEY, String(clamped));
  };

  const onResizerPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (phone || slim) return;
    e.preventDefault();
    const handle = e.currentTarget;
    const aside = shellRef.current?.closest<HTMLElement>('[data-next-side]');
    if (!aside) return;
    const startX = e.clientX;
    const startW = aside.getBoundingClientRect().width;
    let latest = startW;
    handle.setPointerCapture(e.pointerId);
    const onMove = (ev: PointerEvent) => {
      latest = clampSideWidth(startW + (ev.clientX - startX));
      const w = `${latest}px`;
      aside.style.setProperty('--nx-side-w', w);
      document.documentElement.style.setProperty('--nx-side-active-w', w);
    };
    const onUp = () => {
      handle.removeEventListener('pointermove', onMove);
      commitWidth(latest);
    };
    handle.addEventListener('pointermove', onMove);
    handle.addEventListener('pointerup', onUp, { once: true });
    handle.addEventListener('pointercancel', onUp, { once: true });
  };

  const onResizerKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'ArrowLeft') { e.preventDefault(); commitWidth(sideWidth - 12); }
    else if (e.key === 'ArrowRight') { e.preventDefault(); commitWidth(sideWidth + 12); }
    else if (e.key === 'Home') { e.preventDefault(); commitWidth(SIDE_WIDTH_MIN); }
    else if (e.key === 'End') { e.preventDefault(); commitWidth(SIDE_WIDTH_MAX); }
  };

  const everyday: NavPlace[] = [...(nav?.menu.first ?? [])];
  if (hers || places.agents) everyday.splice(everyday.findIndex((p) => p.id === 'classic') + 1, 0, { id: hers ? 'novie' : 'agent', lit: !hers && place === 'novie' });
  const main: NavPlace[] = inside ? [{ id: 'back', lit: false }, ...(nav?.menu.second ?? [])] : everyday.filter((p) => p.id !== 'settings');
  const settings = everyday.find((p) => p.id === 'settings');
  const needs = locked ? 0 : (tasksCount ?? 0) + runs.filter((r) => r.state === 'needs-input').length;
  const codeCountVal = typeof codeCount === 'number' && codeCount > 0 ? codeCount : null;
  const codeIsUnknown = codeCountVal === null && Boolean(codeUnknown);
  const bodyProps: SidePlacesProps = { hers, locked, page, sub, app, places, apps, query, onGo };
  const userName = session?.user.displayName || session?.user.username || '';
  const searchPlaceholder = place === 'diary' ? t('next.side.findDay') : t('next.side.searchIn', { place: heading });
  const brandTitle = heading;
  const foldLabel = slim ? t('agents.tree.expand') : t('agents.tree.collapse');
  const hideLockedStop = locked && (inside || place === 'novie' || place === 'tasks' || place === 'diary');

  const fold = (
    <Tooltip>
      <TooltipTrigger asChild>
        <button type="button" className={slim ? 'nx-side-fold-btn vrail-expand' : 'nx-side-fold-btn'}
          data-side-fold="" aria-expanded={!slim} aria-label={foldLabel} title={foldLabel} onClick={toggleSlim}>
          {slim ? <PanelLeftOpen size={17} aria-hidden="true" /> : <PanelLeftClose size={17} aria-hidden="true" />}
        </button>
      </TooltipTrigger>
      <TooltipContent side="right" sideOffset={10} className="nx-vrail-tooltip">
        {foldLabel}
      </TooltipContent>
    </Tooltip>
  );
  const railButton = (item: NavPlace) => {
    const { id, lit } = item;
    const label = id === 'back' ? t('common.back') : id === 'agent' ? (hers ? t('next.bar.thread') : surfaceLabel(t, 'agents'))
      : id === 'made' ? t('next.bar.made') : id === 'screen' ? t('next.bar.screen')
      : placeHeading(id === 'classic' ? 'chat' : id as SidePlace, t, hers);
    return (
      <Tooltip key={id}>
        <TooltipTrigger asChild>
          <button type="button" className={id === 'back' ? 'vrail-btn is-back' : 'vrail-btn'}
            data-next-place={id} aria-label={label} title={label} aria-current={lit ? 'page' : undefined} onClick={() => onPick?.(item)}>
            <span className="vin">
              <span className={id === 'back' ? 'v-disc' : 'v-ico'} aria-hidden="true">
                {id === 'novie' ? <NextLogo size={24} /> : id === 'settings' ? <Settings size={19} /> : <NextIcon name={PLACE_ICON[id] ?? 'chat'} />}
              </span>
              <span className="v-lbl">{label}</span>
              {id === 'screen' && hers && !locked && <span className="nx-side-live-dot" aria-hidden="true" />}
              {id === 'tasks' && needs > 0 && <em data-side-wait="tasks">{formatCount(needs)}</em>}
              {id === 'code' && codeCountVal !== null && <em data-side-wait="code">{formatCount(codeCountVal)}</em>}
              {id === 'code' && codeIsUnknown && <em data-side-wait="code" data-unknown="true">?</em>}
            </span>
          </button>
        </TooltipTrigger>
        <TooltipContent side="right" sideOffset={10} className="nx-vrail-tooltip">
          {label}
        </TooltipContent>
      </Tooltip>
    );
  };

  return (
    <TooltipProvider delayDuration={180} skipDelayDuration={120}>
    <div
      ref={shellRef}
      className={slim && !phone ? 'nx-side-shell nx-side-is-slim rail-slim' : 'nx-side-shell'}
      data-side-place={place}
      data-side-slim={slim && !phone ? 'true' : undefined}
      aria-label={heading}
    >
      {!phone && <nav className="vrail" aria-label={t('shell.nav.main')} data-inside={inside || undefined}>
        <div key={String(inside)} className="vrail-main">{main.map(railButton)}</div>
        <div className="vrail-foot">{slim && fold}{inside && hers && <span className="vrail-logo" aria-hidden="true"><NextLogo size={24} /></span>}{!inside && settings && railButton(settings)}</div>
      </nav>}
      {!slim && <div className="vlist">
      <div className="nx-side-head">
        <div className="nx-side-brand-row">
          {phone ? (
            <button type="button" className="nx-brand nx-side-brand" data-side-logo="" aria-label={t('shell.menu.close')} onClick={onClose}>
              <NextLogo size={28} />
              <span className="nx-side-place-name">{brandTitle}</span>
            </button>
          ) : (
            <strong className="nx-side-place-name">{heading}</strong>
          )}
          {phone ? (
            <button type="button" className="nx-side-close" data-menu-close="" aria-label={t('shell.menu.close')} onClick={onClose}>
              <X size={20} strokeWidth={1.8} aria-hidden="true" />
            </button>
          ) : fold}
        </div>

        {!slim && place !== 'search' && place !== 'code' && (
          <label className="nx-side-search" data-side-search="">
            <Search aria-hidden="true" strokeWidth={1.8} />
            <input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={searchPlaceholder}
              aria-label={searchPlaceholder}
            />
          </label>
        )}
      </div>

      {!slim && (
        <div
          ref={scrollRef}
          className="nx-side-scroll"
          onScroll={(e) => setSideScroll(place, e.currentTarget.scrollTop)}
        >
          <div className="nx-side-body" data-next-lines="" data-entering={entering ? 'true' : undefined}>
            {place === 'diary' && <DiarySideBody locked={hers && locked} page={page} sub={sub} query={query} onGo={onGo} />}
            {place === 'chat' && <ChatSideBody {...bodyProps} />}
            {place === 'novie' && <NovieSideBody {...bodyProps} tasksCount={tasksCount} desktop={!phone} />}
            {place === 'tasks' && <TasksSideBody desktop={!phone} locked={locked} query={query} onGo={onGo} />}
            {place === 'code' && <CodeSideBody page={page} sub={sub} query={query} onGo={onGo} />}
            {place === 'settings' && <SettingsSideBody query={query} onBack={handleBack} onGo={onGo} />}
            {place === 'search' && <div data-side-body="search" />}

            {/* Quiet Stop line at the end of the list, rendered only while something really runs and not in Novie's or Diary's locked sidebar wall. AgentStopSection stops both her answer and tasks, asks first, and reports failures. */}
            {!hideLockedStop && (
              <div className="nx-side-stop-line">
                <AgentStopSection collapsed={false} />
              </div>
            )}
          </div>
        </div>
      )}

      {phone && <div className="nx-side-foot" data-side-foot="">
        {userName && (
          <button
            type="button"
            className="nx-side-account"
            data-next-line="account"
            title={userName}
            aria-label={userName}
            onClick={() => { openSettingsPage('Account'); onGo?.(); }}
          >
            <span className="nx-side-lead" aria-hidden="true"><span className="nx-side-account-avatar">{userName.slice(0, 1).toLocaleUpperCase()}</span></span>
            {!slim && <span className="nx-side-account-name">{userName}</span>}
          </button>
        )}
        <div className="nx-side-foot-utils">
          <a
            href={`#/agents/${MORE_SUB}/search`}
            className="nx-line nx-side-line nx-side-util-btn"
            data-next-line="search"
            aria-label={t('next.side.searchAll')}
            title={t('next.side.searchAll')}
            aria-current={page === 'agents' && sub[0] === MORE_SUB && sub[1] === 'search' ? 'page' : undefined}
            onClick={onGo}
          >
            <span className="nx-side-lead" aria-hidden="true"><Search size={18} strokeWidth={1.8} /></span>
            <span className="nx-side-label nx-side-util-label">{t('next.side.searchAll')}</span>
          </a>
          <button
            type="button"
            className="nx-line nx-side-line nx-side-util-btn"
            data-next-line="settings"
            aria-label={t('common.settings')}
            title={t('common.settings')}
            aria-current={place === 'settings' ? 'page' : undefined}
            onClick={() => { openSettingsPage(); onGo?.(); }}
          >
            <span className="nx-side-lead" aria-hidden="true"><Settings size={18} strokeWidth={1.8} /></span>
            <span className="nx-side-label nx-side-util-label">{t('common.settings')}</span>
          </button>
        </div>
      </div>}
      </div>}

      {!phone && !slim && (
        <div
          className="nx-side-resizer"
          data-side-resizer=""
          role="separator"
          aria-orientation="vertical"
          aria-label={t('agents.tree.expand')}
          aria-valuemin={SIDE_WIDTH_MIN}
          aria-valuemax={SIDE_WIDTH_MAX}
          aria-valuenow={sideWidth}
          tabIndex={0}
          onPointerDown={onResizerPointerDown}
          onDoubleClick={() => commitWidth(SIDE_WIDTH_DEFAULT)}
          onKeyDown={onResizerKeyDown}
        />
      )}
    </div>
    </TooltipProvider>
  );
}
