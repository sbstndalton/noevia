// Her menu in the next front end, in the owner's order: Search, Her screen, What she made, Her dreams, Her place; then Channels, Earlier, Workspace, You; Stop everything at the end, only
// while something runs. A phone has it in a drawer (HerMenu), a wide screen at its side (HerLines, next/Frame.tsx). Every line is an address, so it opens in a tab of its own too.
import type { ReactNode } from 'react';
import { AppWindow, Boxes, FolderKanban, Hash, History, KeyRound, LayoutGrid, Library, MessageSquare, Monitor, Moon, Package, Plus, Search, Settings, Undo2, Users, Waves, type LucideIcon } from 'lucide-react';
import { NoeviaMark } from '../components/NoeviaMark';
import { useAgentChannels } from '../data/agents-channels';
import { useHer } from '../data/novie-mood';
import { workspaceHash, type Workspace, type WorkspaceId } from '../data/workspaces';
import { useT } from '../i18n';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';
import { AgentStopSection, RailList, RailPrimary } from '../shell/Rail';
import type { Surface } from '../shell/routes';
import { openSettingsPage } from '../shell/settings-nav';
import type { PhoneMenuState } from '../shell/use-phone-menu';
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
  /** The drawer closes when a line is taken. */
  onGo?: () => void;
}

function Line({ id, icon: Icon, to, lit, onGo, small, children }: { id: string; icon: LucideIcon; to: string; lit?: boolean; onGo?: () => void; small?: string; children: ReactNode }) {
  return <a href={to} className="nx-nav-item" data-next-line={id} aria-current={lit ? 'page' : undefined} onClick={onGo}><Icon className="i" strokeWidth={1.8} aria-hidden /><span>{children}</span>{small && <small>{small}</small>}</a>;
}
const more = (page: MenuPage): string => `#/agents/${MORE_SUB}/${page}`;

/** Asked for only while they may be shown. */
function Channels({ open, onGo }: { open: string | null; onGo?: () => void }) {
  const { channels, allowed } = useAgentChannels();
  if (!allowed) return null;
  return channels.map((c) => <Line key={c.name} id={`channel:${c.name}`} icon={Hash} to={`#/agents/channels/${encodeURIComponent(c.name)}`} lit={open === c.name.toLowerCase()} onGo={onGo}>{c.name}</Line>);
}

export function HerLines({ hers, locked, page, sub, app, places, apps, onGo }: HerLinesProps) {
  const t = useT(), { keys } = useHer();
  const at = page === 'agents' ? menuPageOf(sub) : null;
  const on = (surface: Surface) => page === surface;
  return (
    <div className="nx-lines" data-next-lines="">
      {/* Today's Code keeps its list here: a wide screen has no other place for it. */}
      {page === 'code' && sub.length > 0 && <div data-next-code-list=""><RailPrimary mode="code" collapsed={false} onNavigate={onGo} /><RailList mode="code" surface={page} collapsed={false} rail={[]} agentNav={{ recent: 'hide' }} onNavigate={onGo} sheet /></div>}
      {hers && (
        <>
          <Line id="search" icon={Search} to={more('search')} lit={at === 'search'} onGo={onGo}>{t('next.menu.search')}</Line>
          {places.screen && <Line id="screen" icon={Monitor} to={workspaceHash('novie-computer')} lit={app === 'novie-computer'} onGo={onGo}>{t('next.menu.screen')}</Line>}
          <Line id="made" icon={Package} to={more('made')} lit={at === 'made'} onGo={onGo}>{t('next.menu.made')}</Line>
          <Line id="dreams" icon={Moon} to={more('dreams')} lit={at === 'dreams'} onGo={onGo}>{t('next.menu.dreams')}</Line>
          {places.place && <Line id="place" icon={Waves} to={workspaceHash('novies-place')} lit={app === 'novies-place'} onGo={onGo}>{t('next.menu.place')}</Line>}
          <h2 className="nx-menu-cat">{t('next.menu.channels')}</h2>
          {!locked && <Channels open={page === 'agents' && sub[0] === 'channels' ? (sub[1] ?? '').toLowerCase() : null} onGo={onGo} />}
          <Line id="channels" icon={Plus} to={more('channels')} lit={at === 'channels'} onGo={onGo}>{t('next.menu.allChannels')}</Line>
          <h2 className="nx-menu-cat">{t('next.menu.earlier')}</h2>
          <Line id="earlier" icon={History} to={more('earlier')} lit={at === 'earlier'} onGo={onGo}>{t('next.menu.earlierTalks')}</Line>
        </>
      )}
      <h2 className="nx-menu-cat">{t('next.menu.workspace')}</h2>
      {places.projects && <Line id="projects" icon={FolderKanban} to="#/projects" lit={on('projects')} onGo={onGo}>{surfaceLabel(t, 'projects')}</Line>}
      {places.spaces && <Line id="spaces" icon={Library} to="#/spaces" lit={on('spaces')} onGo={onGo}>{surfaceLabel(t, 'spaces')}</Line>}
      {places.assistants && <Line id="assistants" icon={Users} to="#/assistants" lit={on('assistants')} onGo={onGo}>{surfaceLabel(t, 'assistants')}</Line>}
      {hers && <Line id="model" icon={MessageSquare} to="#/chat" lit={on('chat')} onGo={onGo}>{t('next.menu.model')}</Line>}
      <Line id="make" icon={LayoutGrid} to="#/make" lit={on('make')} onGo={onGo}>{t('shell.make.title')}</Line>
      {!hers && places.agents && <Line id="agents" icon={Users} to="#/agents" lit={on('agents')} onGo={onGo}>{surfaceLabel(t, 'agents')}</Line>}
      {apps.map((w) => <Line key={w.id} id={w.id} icon={AppWindow} to={workspaceHash(w.id)} lit={app === w.id} onGo={onGo}>{w.name}</Line>)}
      <h2 className="nx-menu-cat">{t('next.menu.you')}</h2>
      {hers && <Line id="opens" icon={KeyRound} to={more('opens')} lit={at === 'opens'} onGo={onGo} small={keys ? (keys.news ? t('rail.hers.newKey') : String(keys.count)) : undefined}>{t('next.menu.opens')}</Line>}
      <Line id="models" icon={Boxes} to="#/engine" lit={on('engine') || on('ai')} onGo={onGo}>{surfaceLabel(t, 'engine')}</Line>
      <button type="button" className="nx-nav-item" data-next-line="settings" aria-current={on('settings') ? 'page' : undefined} onClick={() => { openSettingsPage(); onGo?.(); }}><Settings className="i" strokeWidth={1.8} aria-hidden /><span>{t('next.menu.settings')}</span></button>
      {/* The way back: another page of the same address, in the same tab. */}
      <a href="/" className="nx-nav-item" data-next-line="today"><Undo2 className="i" strokeWidth={1.8} aria-hidden /><span>{t('next.menu.today')}</span></a>
      <div className="nx-stop"><AgentStopSection collapsed={false} /></div>
    </div>
  );
}

/** The phone's drawer, over the page. Finger, focus, Tab and Escape are the shell's (use-phone-menu.ts). */
export function HerMenu({ menu, lines }: { menu: PhoneMenuState; lines: HerLinesProps }) {
  const t = useT();
  return (
    <div className="nx-menu" data-open={menu.open ? 'true' : undefined} data-next-menu="">
      <div ref={menu.shade} className="nx-menu-veil" aria-hidden="true" onClick={() => menu.show(false)} />
      <div ref={menu.panel} className="nx-menu-panel" tabIndex={-1} inert={!menu.open} role={menu.open ? 'dialog' : undefined} aria-modal={menu.open || undefined} aria-label={t('next.menu.name')}>
        <div className="nx-menu-brand"><NoeviaMark className="nx-logo" />Noevia</div>
        {menu.mounted && <HerLines {...lines} />}
        {/* For a keyboard and a screen reader; a finger taps beside it. */}
        <button type="button" className="phone-menu-close" data-menu-close="" onClick={() => menu.show(false)}>{t('shell.menu.close')}</button>
      </div>
    </div>
  );
}
