// Shared per-place side bar rendered inside both desktop NextSide (252 px default, resizable 216–360 px, collapsible 60 px slim rail)
// and phone HerMenu (whole-screen frosted sheet).
// Matches v44 desktop sidebar rhythm paired with the novie-v62 beaded-Saturn NextLogo:
// Head: brand row (NextLogo + Noevia + fold toggle) -> compact Novie | Code mode pill -> calm vertical primary nav -> quiet inline search.
// Body: place-specific list with per-place scroll memory, flat grouped channels, quiet 180/300 ms movement, and quiet Stop line while running.
// Foot: Account chip + Search + Settings utility bar (stacked icon buttons in slim rail; 3-item icon+label row on phone).
import { useContext, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react';
import { PanelLeftClose, PanelLeftOpen, Search, Settings, X } from 'lucide-react';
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
  /** Phone sheet mode: tapping the logo or close button closes the sheet; hides desktop mode pill/rail controls; 3-item foot row. */
  phone?: boolean;
  onClose?: () => void;
  /** Optional count of tasks needing attention (only when unlocked & known). */
  tasksCount?: number | null;
  /** Optional count of Code tasks waiting for approval (never gated on Novie lock). */
  codeCount?: number | null;
  /** True when Code tasks could not be read right now. */
  codeUnknown?: boolean;
}

const PLACE_ICON: Record<Exclude<SidePlace, 'settings' | 'search'>, NextIconName | 'logo'> = {
  diary: 'diary',
  chat: 'chat',
  novie: 'logo',
  tasks: 'tasks',
  code: 'code',
};

const PLACE_HASH: Record<Exclude<SidePlace, 'settings' | 'search'>, string> = {
  diary: '#/diary',
  chat: '#/chat',
  novie: '#/agents',
  tasks: '#/agents/our-tasks',
  code: '#/code',
};
const hashFor = (id: Exclude<SidePlace, 'settings' | 'search'>, hers: boolean): string => (id === 'code' && hers ? '#/agents/more/code' : PLACE_HASH[id]);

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
  hers,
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
  const heading = placeHeading(place, t, hers);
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
    const activeW = slim ? '60px' : `${sideWidth}px`;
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

  const switcherPlaces: Exclude<SidePlace, 'settings' | 'search'>[] = [
    'diary',
    'chat',
    ...(hers ? ['novie' as const, 'tasks' as const] : places.agents ? ['novie' as const] : []),
    ...(places.code !== false ? ['code' as const] : []),
  ];
  const hasCode = switcherPlaces.includes('code');
  const navPlaces = switcherPlaces.filter((id) => id !== 'code');
  const inCode = place === 'code';
  const codeCountVal = typeof codeCount === 'number' && codeCount > 0 ? codeCount : null;
  const codeIsUnknown = codeCountVal === null && Boolean(codeUnknown);
  const codeLabel = placeHeading('code', t, hers);
  const novieModeLabel = hers ? t('shell.mode.novie') : surfaceLabel(t, 'agents');

  const bodyProps: SidePlacesProps = { hers, locked, page, sub, app, places, apps, query, onGo };
  const userName = session?.user.displayName || session?.user.username || '';
  const searchPlaceholder = place === 'diary' ? t('next.side.findDay') : t('next.side.searchIn', { place: heading });
  const brandTitle = phone ? heading : place === 'search' ? heading : 'Noevia';
  const foldLabel = slim ? t('agents.tree.expand') : t('agents.tree.collapse');

  return (
    <div
      ref={shellRef}
      className={slim && !phone ? 'nx-side-shell nx-side-is-slim' : 'nx-side-shell'}
      data-side-place={place}
      data-side-slim={slim && !phone ? 'true' : undefined}
      aria-label={heading}
    >
      <div className="nx-side-head">
        <div className="nx-side-brand-row">
          {phone ? (
            <button type="button" className="nx-brand nx-side-brand" data-side-logo="" aria-label={t('shell.menu.close')} onClick={onClose}>
              <NextLogo size={28} />
              <span className="nx-side-place-name">{brandTitle}</span>
            </button>
          ) : (
            <a href={hashFor('novie', hers)} className="nx-brand nx-side-brand" data-side-logo="" title={brandTitle} onClick={onGo}>
              <NextLogo size={24} />
              {!slim && <span className="nx-side-place-name">{brandTitle}</span>}
            </a>
          )}
          {phone ? (
            <button type="button" className="nx-side-close" data-menu-close="" aria-label={t('shell.menu.close')} onClick={onClose}>
              <X size={20} strokeWidth={1.8} aria-hidden="true" />
            </button>
          ) : (
            <button
              type="button"
              className="nx-side-fold-btn"
              data-side-fold=""
              aria-expanded={!slim}
              aria-label={foldLabel}
              title={foldLabel}
              onClick={toggleSlim}
            >
              {slim ? <PanelLeftOpen size={17} strokeWidth={1.75} aria-hidden="true" /> : <PanelLeftClose size={17} strokeWidth={1.75} aria-hidden="true" />}
            </button>
          )}
        </div>

        {/* Desktop navigation: sleek v44 Novie | Code mode pill + calm vertical primary place rows.
            Phone already has the bottom bar. */}
        {!phone && (
          <div className="nx-side-places" role="navigation" aria-label={t('shell.nav.main')}>
            {hasCode && (
              <div className="nx-side-modes" role="group" aria-label={t('shell.nav.main')}>
                <a
                  href={hashFor('novie', hers)}
                  className="nx-side-mode-btn"
                  data-side-mode="novie"
                  aria-current={!inCode ? 'true' : undefined}
                  aria-label={novieModeLabel}
                  title={novieModeLabel}
                  onClick={onGo}
                >
                  <span className="nx-place-logo" aria-hidden="true"><NextLogo size={16} /></span>
                  {!slim && <span className="nx-side-mode-label">{novieModeLabel}</span>}
                </a>
                <a
                  href={hashFor('code', hers)}
                  className="nx-side-mode-btn"
                  data-side-mode="code"
                  data-next-place="code"
                  aria-current={inCode ? 'page' : undefined}
                  aria-label={codeLabel}
                  title={codeLabel}
                  onClick={onGo}
                >
                  <NextIcon name="code" />
                  {!slim && <span className="nx-side-mode-label">{codeLabel}</span>}
                  {codeCountVal !== null && (
                    <>
                      <span className="sr-only">, {t('rail.waiting', { count: formatCount(codeCountVal) })}</span>
                      <em aria-hidden="true" data-side-wait="code">{formatCount(codeCountVal)}</em>
                    </>
                  )}
                  {codeIsUnknown && (
                    <>
                      <span className="sr-only">, {t('shell.waiting.unknown')}</span>
                      <em aria-hidden="true" data-side-wait="code" data-unknown="true">?</em>
                    </>
                  )}
                </a>
              </div>
            )}

            <div className="nx-side-nav">
              {navPlaces.map((id) => {
                const icon = id === 'novie' && !hers ? 'tasks' : PLACE_ICON[id];
                const label = placeHeading(id, t, hers);
                const count =
                  id === 'tasks' && !locked && typeof tasksCount === 'number' && tasksCount > 0
                    ? tasksCount
                    : null;
                return (
                  <a
                    key={id}
                    href={hashFor(id, hers)}
                    className="nx-side-place-btn"
                    data-next-place={id === 'chat' ? 'classic' : id === 'novie' ? 'agent' : id}
                    aria-label={label}
                    title={label}
                    aria-current={place === id ? 'page' : undefined}
                    onClick={onGo}
                  >
                    {icon === 'logo' ? (
                      <span className="nx-place-logo" aria-hidden="true"><NextLogo size={18} /></span>
                    ) : (
                      <NextIcon name={icon} />
                    )}
                    {!slim && <span className="nx-side-place-label">{label}</span>}
                    {count !== null && (
                      <>
                        <span className="sr-only">, {t('rail.waiting', { count: formatCount(count) })}</span>
                        <em aria-hidden="true" data-side-wait={id}>{formatCount(count)}</em>
                      </>
                    )}
                  </a>
                );
              })}
            </div>
          </div>
        )}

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
            {place === 'novie' && <NovieSideBody {...bodyProps} />}
            {place === 'tasks' && <TasksSideBody locked={locked} query={query} onGo={onGo} />}
            {place === 'code' && <CodeSideBody page={page} sub={sub} query={query} onGo={onGo} />}
            {place === 'settings' && <SettingsSideBody query={query} onBack={handleBack} onGo={onGo} />}
            {place === 'search' && <div data-side-body="search" />}

            {/* Quiet Stop line at the end of the list, rendered only while something really runs. AgentStopSection stops both her answer and tasks, asks first, and reports failures. */}
            <div className="nx-side-stop-line">
              <AgentStopSection collapsed={false} />
            </div>
          </div>
        </div>
      )}

      <div className="nx-side-foot" data-side-foot="">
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
      </div>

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
  );
}
