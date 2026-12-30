// Shared per-place side bar rendered inside both desktop NextSide (236 px) and phone HerMenu (whole-screen frosted sheet).
// Head: logo + place name + search field for THIS place (+ 5-place switcher on desktop only; phone has the bar below).
// Body: place-specific list with per-place scroll memory, quiet 180/300 ms movement, and quiet Stop line at the end while running.
// Foot (always the same): Search everything, Settings, his account (one row of 3 small icon+label items on a phone).
import { useContext, useLayoutEffect, useRef, useState } from 'react';
import { OctagonX, Search, Settings, X } from 'lucide-react';
import { useHer } from '../../data/novie-mood';
import { SessionContext } from '../../data/session';
import { useT } from '../../i18n';
import { formatCount } from '../../i18n/format';
import { surfaceLabel } from '../../i18n/labels';
import '../../i18n/common';
import '../../i18n/next';
import '../../i18n/shell';
import { AgentStopSection } from '../../shell/Rail';
import { openSettingsPage } from '../../shell/settings-nav';
import { NextIcon, type NextIconName } from '../icons';
import { NextLogo } from '../NextLogo';
import { MORE_SUB } from '../menu/pages';
import { getSettingsBackHash, getSideScroll, rememberNonSettingsHash, setSideScroll, sidePlaceOf, type SidePlace } from './model';
import { ChatSideBody, CodeSideBody, DiarySideBody, NovieSideBody, SettingsSideBody, TasksSideBody, type SidePlacesProps } from './SidePlaces';
import './side.css';

export interface NextSideBarProps extends SidePlacesProps {
  /** Phone sheet mode: tapping the logo or close button closes the sheet; hides the 5-place switcher; compact 3-item foot row. */
  phone?: boolean;
  onClose?: () => void;
  /** Optional count of tasks needing attention (only when unlocked & known). */
  tasksCount?: number | null;
}

const PLACE_ICON: Record<Exclude<SidePlace, 'settings'>, NextIconName | 'logo'> = {
  diary: 'diary',
  chat: 'chat',
  novie: 'logo',
  tasks: 'tasks',
  code: 'code',
};

const PLACE_HASH: Record<Exclude<SidePlace, 'settings'>, string> = {
  diary: '#/diary',
  chat: '#/chat',
  novie: '#/agents',
  tasks: '#/agents/our-tasks',
  code: '#/code',
};
const hashFor = (id: Exclude<SidePlace, 'settings'>, hers: boolean): string => (id === 'code' && hers ? '#/agents/more/code' : PLACE_HASH[id]);

export function placeHeading(place: SidePlace, t: ReturnType<typeof useT>): string {
  switch (place) {
    case 'diary': return surfaceLabel(t, 'diary');
    case 'chat': return t('next.bar.chat');
    case 'novie': return t('shell.mode.novie');
    case 'tasks': return t('next.bar.tasks');
    case 'code': return surfaceLabel(t, 'code');
    case 'settings': return t('common.settings');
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
}: Omit<NextSideBarProps, 'query'>) {
  const t = useT();
  const her = useHer();
  const session = useContext(SessionContext);
  const place = sidePlaceOf(page, sub, app, hers);
  const heading = placeHeading(place, t);
  const [query, setQuery] = useState('');
  const [entering, setEntering] = useState(false);
  const prevPlace = useRef<SidePlace>(place);
  const scrollRef = useRef<HTMLDivElement>(null);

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
    const target = getSettingsBackHash('#/chat');
    window.location.hash = target;
  };

  const switcherPlaces: Exclude<SidePlace, 'settings'>[] = [
    'diary',
    'chat',
    ...(hers ? ['novie' as const, 'tasks' as const] : []),
    'code',
  ];

  const bodyProps: SidePlacesProps = { hers, locked, page, sub, app, places, apps, query, onGo };
  const userName = session?.user.displayName || session?.user.username || '';
  const searchPlaceholder = t('next.side.searchIn', { place: heading });

  return (
    <div className="nx-side-shell" data-side-place={place} aria-label={heading}>
      <div className="nx-side-head">
        <div className="nx-side-brand-row">
          {phone ? (
            <button type="button" className="nx-brand nx-side-brand" data-side-logo="" aria-label={t('shell.menu.close')} onClick={onClose}>
              <NextLogo size={32} />
              <span className="nx-side-place-name">{heading}</span>
            </button>
          ) : (
            <div className="nx-brand nx-side-brand" data-side-logo="">
              <NextLogo size={32} />
              <span className="nx-side-place-name">{heading}</span>
            </div>
          )}
          {phone && (
            <button type="button" className="nx-side-close" data-menu-close="" aria-label={t('shell.menu.close')} onClick={onClose}>
              <X size={20} strokeWidth={1.8} aria-hidden="true" />
            </button>
          )}
        </div>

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

        {/* Place switcher only on desktop (on a phone the bottom bar already chooses). */}
        {!phone && (
          <div className="nx-side-places" role="navigation" aria-label={t('shell.nav.main')}>
            {switcherPlaces.map((id) => {
              const icon = PLACE_ICON[id];
              const label = placeHeading(id, t);
              const count = id === 'tasks' && !locked && typeof tasksCount === 'number' && tasksCount > 0 ? tasksCount : null;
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
                    <span className="nx-place-logo" aria-hidden="true"><NextLogo size={20} /></span>
                  ) : (
                    <NextIcon name={icon} />
                  )}
                  {count !== null && <em aria-hidden="true">{formatCount(count)}</em>}
                </a>
              );
            })}
          </div>
        )}
      </div>

      <div
        ref={scrollRef}
        className="nx-side-scroll"
        onScroll={(e) => setSideScroll(place, e.currentTarget.scrollTop)}
      >
        <div className="nx-side-body" data-next-lines="" data-entering={entering ? 'true' : undefined}>
          {place === 'diary' && <DiarySideBody page={page} sub={sub} query={query} onGo={onGo} />}
          {place === 'chat' && <ChatSideBody {...bodyProps} />}
          {place === 'novie' && <NovieSideBody {...bodyProps} />}
          {place === 'tasks' && <TasksSideBody locked={locked} query={query} onGo={onGo} />}
          {place === 'code' && <CodeSideBody page={page} sub={sub} query={query} onGo={onGo} />}
          {place === 'settings' && <SettingsSideBody query={query} onBack={handleBack} onGo={onGo} />}

          {/* Quiet Stop line at the end of the list, rendered only while something really runs. */}
          <div className="nx-side-stop-line">
            <AgentStopSection collapsed={false} />
            {!locked && her.running && her.stop && (
              <button
                type="button"
                className="nav-i"
                data-next-line="stopall"
                data-her-stop=""
                onClick={() => { void her.stop?.(); onGo?.(); }}
              >
                <OctagonX className="i" strokeWidth={1.6} aria-hidden="true" />
                <span>{t('next.side.stopEverything')}</span>
              </button>
            )}
          </div>
        </div>
      </div>

      <div className="nx-side-foot" data-side-foot="">
        <a
          href={`#/agents/${MORE_SUB}/search`}
          className="nx-line nx-side-line"
          data-next-line="search"
          aria-current={page === 'agents' && sub[0] === MORE_SUB && sub[1] === 'search' ? 'page' : undefined}
          onClick={onGo}
        >
          <span className="nx-side-lead" aria-hidden="true"><Search size={18} strokeWidth={1.8} /></span>
          <span className="nx-side-label">{t('next.side.searchAll')}</span>
        </a>
        <button
          type="button"
          className="nx-line nx-side-line"
          data-next-line="settings"
          aria-current={place === 'settings' ? 'page' : undefined}
          onClick={() => { openSettingsPage(); onGo?.(); }}
        >
          <span className="nx-side-lead" aria-hidden="true"><Settings size={18} strokeWidth={1.8} /></span>
          <span className="nx-side-label">{t('common.settings')}</span>
        </button>
        {userName && (
          <button
            type="button"
            className="nx-side-account"
            data-next-line="account"
            onClick={() => { openSettingsPage('Account'); onGo?.(); }}
          >
            <span className="nx-side-lead" aria-hidden="true"><span className="nx-side-account-avatar">{userName.slice(0, 1).toLocaleUpperCase()}</span></span>
            <span className="nx-side-account-name">{userName}</span>
          </button>
        )}
      </div>
    </div>
  );
}
