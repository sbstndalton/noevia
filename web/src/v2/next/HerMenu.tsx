// Her menu in the next front end, in the owner's order: Search, Her screen, What she made, Her place; then Channels, Earlier, Workspace, You; Stop everything at the end, only
// while something runs. A phone has it in a drawer (HerMenu), a wide screen at its side (HerLines, next/Frame.tsx). Every line is an address, so it opens in a tab of its own too.
import type { ReactNode } from 'react';
import { useAgentChannels } from '../data/agents-channels';
import { useEngineStats } from '../data/engine-status';
import { useHer } from '../data/novie-mood';
import { useTaskLights } from '../lib/dots/task-lights';
import { herState } from './her-state';
import { shortAge, useWorkspace } from '../data/workspace';
import { workspaceHash, type Workspace, type WorkspaceId } from '../data/workspaces';
import { useT } from '../i18n';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';
import { AgentStopSection, RailList, RailPrimary } from '../shell/Rail';
import type { Surface } from '../shell/routes';
import { openSettingsPage } from '../shell/settings-nav';
import type { PhoneMenuState } from '../shell/use-phone-menu';
import { NextIcon, type NextIconName } from './icons';
import { NextLogo } from './NextLogo';
import { MORE_SUB, menuPageOf, type MenuPage } from './menu/pages';
import './frame.css';

export interface HerLinesProps {
  /** Noevia is Novie's: the lines that are hers are there. */
  hers: boolean;
  /** She isn't unlocked here, or nobody knows: nothing of hers is named, only where it is. */
  locked: boolean;
  page: Surface | null;
  /** The address behind the page. */
  sub: readonly string[];
  app: WorkspaceId | null;
  /** What this account has. */
  places: { screen: boolean; place: boolean; projects: boolean; spaces: boolean; assistants: boolean; agents: boolean };
  /** The other apps that answer. */
  apps: readonly Workspace[];
  /** At the side of a wide screen: what stands in the groups above isn't said twice. */
  side?: boolean;
  /** The drawer closes when a line is taken. */
  onGo?: () => void;
}

function Line({ id, icon, to, lit, onGo, small, children }: { id: string; icon?: NextIconName; to: string; lit?: boolean; onGo?: () => void; small?: string; children: ReactNode }) {
  return <a href={to} className="nx-line" data-next-line={id} aria-current={lit ? 'page' : undefined} onClick={onGo}>{icon && <NextIcon name={icon} />}<span>{children}</span>{small && <small>{small}</small>}</a>;
}
const more = (page: MenuPage): string => `#/agents/${MORE_SUB}/${page}`;

/** Asked for only while they may be shown. */
function Channels({ open, onGo }: { open: string | null; onGo?: () => void }) {
  const { channels, allowed } = useAgentChannels();
  if (!allowed) return null;
  return channels.map((c) => <Line key={c.name} id={`channel:${c.name}`} to={`#/agents/channels/${encodeURIComponent(c.name)}`} lit={open === c.name.toLowerCase()} onGo={onGo}>{c.name}</Line>);
}

/** His three newest talks. Whoever wants another finds it in the row below. */
function Latest({ onGo }: { onGo?: () => void }) {
  const { chats } = useWorkspace();
  return chats.filter((c) => !c.archived && c.title).slice(0, 3).map((c) => <Line key={c.id} id={`talk:${c.id}`} to={`#/chat/${encodeURIComponent(c.id)}`} onGo={onGo} small={shortAge(c.updatedAt)}>{c.title}</Line>);
}

export function HerLines({ hers, locked, page, sub, app, places, apps, side, onGo }: HerLinesProps) {
  const t = useT(), { keys } = useHer(), engine = useEngineStats();
  const at = page === 'agents' ? menuPageOf(sub) : null;
  const on = (surface: Surface) => page === surface;
  return (
    <div className="nx-lines" data-next-lines="">
      {/* Today's Code keeps its list here: a wide screen has no other place for it. */}
      {page === 'code' && <div data-next-code-list=""><RailPrimary mode="code" collapsed={false} onNavigate={onGo} /><RailList mode="code" surface={page} collapsed={false} rail={[]} agentNav={{ recent: 'hide' }} onNavigate={onGo} sheet /></div>}
      {hers && (
        <>
          <Line id="search" to={more('search')} lit={at === 'search'} onGo={onGo}>{t('next.menu.search')}</Line>
          {places.screen && !side && <Line id="screen" icon="screen" to={workspaceHash('novie-computer')} lit={app === 'novie-computer'} onGo={onGo}>{t('next.menu.screen')}</Line>}
          {!side && <Line id="made" icon="made" to={more('made')} lit={at === 'made'} onGo={onGo}>{t('next.menu.made')}</Line>}
          {places.place && <Line id="place" to={workspaceHash('novies-place')} lit={app === 'novies-place'} onGo={onGo}>{t('next.menu.place')}</Line>}
          <h2 className="nx-cat">{t('next.menu.channels')}</h2>
          <Line id="our-talk" to="#/agents" lit={page === 'agents' && sub.length === 0} onGo={onGo}>{t('rail.hers.talk')}</Line>
          {!locked && <Channels open={page === 'agents' && sub[0] === 'channels' ? (sub[1] ?? '').toLowerCase() : null} onGo={onGo} />}
          <Line id="channels" to={more('channels')} lit={at === 'channels'} onGo={onGo}>{t('next.menu.newChannel')}</Line>
          <h2 className="nx-cat">{t('next.menu.earlier')}</h2>
          {!locked && <Latest onGo={onGo} />}
          <Line id="earlier" to={more('earlier')} lit={at === 'earlier'} onGo={onGo}>{t('next.menu.earlierTalks')}</Line>
        </>
      )}
      <h2 className="nx-cat">{t('next.menu.workspace')}</h2>
      {places.projects && <Line id="projects" to="#/projects" lit={on('projects')} onGo={onGo}>{surfaceLabel(t, 'projects')}</Line>}
      {places.spaces && <Line id="spaces" to="#/spaces" lit={on('spaces')} onGo={onGo}>{surfaceLabel(t, 'spaces')}</Line>}
      {places.assistants && <Line id="assistants" to="#/assistants" lit={on('assistants')} onGo={onGo}>{surfaceLabel(t, 'assistants')}</Line>}
      {hers && !side && <Line id="model" to="#/chat" lit={on('chat')} onGo={onGo}>{t('next.menu.model')}</Line>}
      <Line id="make" to="#/make" lit={on('make')} onGo={onGo}>{t('shell.make.title')}</Line>
      {!hers && places.agents && <Line id="agents" to="#/agents" lit={on('agents')} onGo={onGo}>{surfaceLabel(t, 'agents')}</Line>}
      {apps.map((w) => <Line key={w.id} id={w.id} to={workspaceHash(w.id)} lit={app === w.id} onGo={onGo}>{w.name}</Line>)}
      <h2 className="nx-cat">{t('next.menu.you')}</h2>
      {hers && <Line id="opens" to={more('opens')} lit={at === 'opens'} onGo={onGo} small={keys ? (keys.news ? t('rail.hers.newKey') : side ? undefined /* there the name would be cut for it */ : t.plural('next.menu.devices', keys.count)) : undefined}>{t('next.menu.opens')}</Line>}
      <Line id="models" to="#/engine" lit={on('engine') || on('ai')} onGo={onGo} small={!engine ? undefined : t(engine.up === false ? 'next.menu.down' : 'next.menu.ready')}>{surfaceLabel(t, 'engine')}</Line>
      <button type="button" className="nx-line" data-next-line="settings" aria-current={on('settings') ? 'page' : undefined} onClick={() => { openSettingsPage(); onGo?.(); }}><span>{t('next.menu.settings')}</span></button>
      {/* The way back: another page of the same address, in the same tab. */}
      <a href="/" className="nx-line" data-next-line="today"><span>{t('next.menu.today')}</span></a>
      <div className="nx-stop"><AgentStopSection collapsed={false} /></div>
      {hers && <MenuFoot />}
    </div>
  );
}

/** Her real state at the foot of the menu (no synthetic capacity bar). */
function MenuFoot() {
  const t = useT(), her = herState(useHer(), useTaskLights());
  if (!her || her === 'next.unknown') return null;
  return <div className="nx-menu-foot" data-next-menu-foot=""><b>{t(her)}</b></div>;
}

/** The phone's drawer, over the page. Finger, focus, Tab and Escape are the shell's (use-phone-menu.ts). */
export function HerMenu({ menu, lines }: { menu: PhoneMenuState; lines: HerLinesProps }) {
  const t = useT();
  return (
    <div className="nx-menu" data-open={menu.open ? 'true' : undefined} data-next-menu="">
      <div ref={menu.shade} className="nx-menu-veil" aria-hidden="true" onClick={() => menu.show(false)} />
      <div ref={menu.panel} className="nx-menu-panel" tabIndex={-1} inert={!menu.open} role={menu.open ? 'dialog' : undefined} aria-modal={menu.open || undefined} aria-label={t('next.menu.name')}>
        <div className="nx-brand"><NextLogo size={32} />Noevia</div>
        {menu.mounted && <HerLines {...lines} />}
        {/* For a keyboard and a screen reader; a finger taps beside it. */}
        <button type="button" className="phone-menu-close" data-menu-close="" onClick={() => menu.show(false)}>{t('shell.menu.close')}</button>
      </div>
    </div>
  );
}
