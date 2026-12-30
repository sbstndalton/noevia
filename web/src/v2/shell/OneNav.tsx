// The one navigation: the phone's bar, the wide screen's menu, and the rows both menus end with. What stands in them is decided in nav-list.ts.
import type { MouseEvent, ReactNode } from 'react';
import { ArrowLeft, BookOpen, Bot, Code2, LayoutGrid, ListChecks, MessageCircle, Monitor, Settings, type LucideIcon } from 'lucide-react';
import { NovieSays, NovieSign } from '../components/NovieSign';
import { cn } from '../lib/utils';
import { workspaceHash } from '../data/workspaces';
import { useT } from '../i18n';
import { formatCount } from '../i18n/format';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/common';
import '../i18n/shell';
import { MODE_LABEL, useAgentLabel } from './ModeSwitch';
import { TASKS_SUB, type Nav, type NavPlace, type PlaceId } from './nav-list';
import { useNovieHome } from './novie-home';
import { AgentStopSection, RailList, RailPrimary, RailSearch, type AgentNav, type RailPlace } from './Rail';
import type { RailEntry } from './layout-model';
import { TryNext } from './TryNext';
import type { RailMode } from './rail-mode';
import type { Surface } from './routes';
import '../look.css';
import './one-nav.css';

const ICON: Partial<Record<PlaceId, LucideIcon>> = { agent: Bot, tasks: ListChecks, screen: Monitor, classic: MessageCircle, code: Code2, diary: BookOpen, make: LayoutGrid, settings: Settings };
const HREF: Partial<Record<PlaceId, string>> = { agent: '#/agents', tasks: `#/agents/${TASKS_SUB}`, screen: workspaceHash('novie-computer'), classic: '#/chat', code: '#/code', diary: '#/diary', make: '#/make', settings: '#/settings' };

function usePlaceName(): (id: PlaceId) => string {
  const t = useT();
  const agent = useAgentLabel();
  return (id) => (id === 'agent' ? t(agent) : id === 'classic' ? t(MODE_LABEL.classic) : id === 'tasks' ? t('shell.one.tasks') : id === 'screen' ? t('shell.one.screen') : id === 'make' ? t('shell.make.title') : id === 'settings' ? t('common.settings') : surfaceLabel(t, id));
}
type Pick = (place: NavPlace) => void;

/** Her sign for her own place, a line sign for the others. */
function Sign({ id }: { id: PlaceId }) {
  const hers = useNovieHome().on && id === 'agent';
  const Icon = ICON[id] ?? Bot;
  return hers ? <NovieSign /> : <Icon className="i" strokeWidth={1.6} aria-hidden />;
}
function Says({ id, count }: { id: PlaceId; count?: number }) {
  const t = useT();
  const hers = useNovieHome().on && id === 'agent';
  return <>{hers && <NovieSays />}{!!count && <span className="sr-only">, {t('rail.waiting', { count: formatCount(count) })}</span>}</>;
}

/** The phone's bar, flat as today's: the places, the short line at the current one, and Code a little apart. Empty while nobody knows yet whose bar it is. */
export function OneBar({ nav, codeWaits, onPick, inert }: { nav: Nav; codeWaits: number; onPick: Pick; inert: boolean }) {
  const t = useT();
  const nameOf = usePlaceName();
  if (!nav.bar) return null;
  if (nav.bar.length === 0) return <div className="tabbar h-tabbar one-bar" data-one-bar="kept" aria-hidden="true" />;
  const button = (place: NavPlace, count: number | undefined, className?: string) => (
    <button key={place.id} type="button" data-row="" data-phone-tab={place.id} aria-current={place.lit ? 'page' : undefined} className={cn(className, place.lit && 'cur')} onClick={() => onPick(place)}>
      <Sign id={place.id} />
      <span className="one-word">{nameOf(place.id)}</span>
      <Says id={place.id} count={count} />
      {!!count && <span aria-hidden className="one-badge">{formatCount(count)}</span>}
    </button>
  );
  return (
    <nav data-phone-tabs="" data-one-bar="" aria-label={t('shell.nav.main')} className="tabbar h-tabbar one-bar" inert={inert}>
      {nav.bar.map((place) => button(place, place.count))}
      {nav.round && button(nav.round, codeWaits, 'one-round')}
    </nav>
  );
}

/** A place as a row of a menu. A real link, so a modified click opens it in a tab of its own. */
function PlaceRow({ place, count, back, onPick }: { place: NavPlace; count?: number; back?: boolean; onPick: Pick }) {
  const t = useT();
  const name = usePlaceName()(place.id);
  return (
    <a href={HREF[place.id]} className="nav-i one-row" data-one-place={place.id} aria-current={place.lit ? 'page' : undefined}
      onClick={(e: MouseEvent) => { if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return; e.preventDefault(); onPick(place); }}>
      {back && <><ArrowLeft className="i" strokeWidth={1.6} aria-hidden /><span className="sr-only">{t('common.back')}: </span></>}
      <Sign id={place.id} />
      <span>{name}</span>
      <Says id={place.id} count={count} />
      {!!count && <b aria-hidden className="badge">{formatCount(count)}</b>}
    </a>
  );
}

/** Whether a place stands in the line at the foot: today's Chat and Code, and in Chat itself everything else, because its list can be as long as he has chats. */
const inLine = (nav: Nav, p: NavPlace): boolean => p.id === 'classic' || p.id === 'code' || nav.menu.list === 'chat';
/** What stands under a menu's own list: the Diary with its pages, and whatever else has no place in the bar. */
export function MenuPlaces({ nav, surface, onPick, onNavigate, sheet }: { nav: Nav; surface: Surface | null; onPick: Pick; onNavigate?: () => void; sheet?: boolean }) {
  const own = nav.menu.foot.filter((p) => !inLine(nav, p));
  if (own.length === 0) return null;
  return (
    <div className="one-places" data-one-places="">
      {own.map((p) => <PlaceRow key={p.id} place={p} onPick={onPick} />)}
      {nav.menu.diaryOpen && own.some((p) => p.id === 'diary') && <div className="one-under"><RailList mode="diary" surface={surface} collapsed={false} rail={[]} agentNav={{ recent: 'hide' }} onNavigate={onNavigate} sheet={sheet} /></div>}
    </div>
  );
}
/** The one plain line at the foot, always in view: today's Chat and today's Code. Not the one he is in. */
export function MenuLine({ nav, codeWaits, onPick }: { nav: Nav; codeWaits: number; onPick: Pick }) {
  const line = nav.menu.foot.filter((p) => inLine(nav, p) && !p.lit);
  return line.length > 0 && <div className="one-line" data-one-line="">{line.map((p) => <PlaceRow key={p.id} place={p} count={p.id === 'code' ? codeWaits : undefined} onPick={onPick} />)}</div>;
}

/** The wide screen's one menu, always open: the bar's places first, then the list of where he is, the Diary, and the line at the foot. In Code: Code's own list, and the way back. */
export function OneSide({ nav, surface, codeWaits, rail, agentNav, place, onPick }: {
  nav: Nav; surface: Surface | null; codeWaits: number; rail: RailEntry[]; agentNav: AgentNav; place?: RailPlace; onPick: Pick;
}) {
  const t = useT();
  const { first, list } = nav.menu;
  const mode: RailMode | null = list === 'hers' ? 'agents' : list;
  const inCode = list === 'code';
  const lists: ReactNode = mode && (
    <>
      {/* Her talk is the first row above already. */}
      {list !== 'hers' && <div className="side-top"><RailPrimary mode={mode} collapsed={false} /></div>}
      <RailList mode={mode} surface={surface} collapsed={false} rail={rail} agentNav={agentNav} place={place} sheet={mode === 'agents'} />
    </>
  );
  return (
    <nav aria-label={t('shell.nav.main')} data-one-side={list ?? ''} className="side one-side print:hidden">
      <div className="side-head"><RailSearch /></div>
      <div className="one-first">{first.map((p) => <PlaceRow key={p.id} place={p} back={inCode} count={p.id === 'code' ? codeWaits : p.count} onPick={onPick} />)}</div>
      <div className="side-scroll">
        {lists}
        <MenuPlaces nav={nav} surface={surface} onPick={onPick} />
        <TryNext />
      </div>
      {mode === 'agents' && <div className="side-stop"><AgentStopSection collapsed={false} /></div>}
      <MenuLine nav={nav} codeWaits={codeWaits} onPick={onPick} />
    </nav>
  );
}
