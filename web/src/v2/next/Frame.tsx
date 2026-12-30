// The frame of the next front end: the bar with its four places, the side of a wide screen, and the header's first two things: the logo, which opens her menu, and the page's name with
// what she is doing under it. What stands in the bar is decided in shell/nav-list.ts (`next`); the header itself is still SurfaceLayout's, so every page keeps its own buttons.
import type { ReactNode } from 'react';
import { BookOpen, Code2, ListChecks, MessageCircle, type LucideIcon } from 'lucide-react';
import { NoeviaMark } from '../components/NoeviaMark';
import { useHer, type Her } from '../data/novie-mood';
import { useT, type V2Key } from '../i18n';
import { formatCount } from '../i18n/format';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';
import type { Nav, NavPlace, PlaceId } from '../shell/nav-list';
import { useNovieHome } from '../shell/novie-home';
import { HerLines, type HerLinesProps } from './HerMenu';
import './frame.css';

const ICON: Partial<Record<PlaceId, LucideIcon>> = { agent: MessageCircle, classic: MessageCircle, tasks: ListChecks, diary: BookOpen, code: Code2 };

function Places({ places, codeWaits, onPick }: { places: readonly NavPlace[]; codeWaits: number; onPick: (place: NavPlace) => void }) {
  const t = useT();
  return places.map((place) => {
    const { id, lit } = place, Icon = ICON[id] ?? MessageCircle, count = id === 'code' ? codeWaits : place.count ?? 0;
    return (
      <button key={id} type="button" className="nx-bar-item" data-next-place={id} aria-current={lit ? 'page' : undefined} onClick={() => onPick(place)}>
        <Icon className="i" strokeWidth={1.8} aria-hidden />
        <span>{id === 'tasks' ? t('next.bar.tasks') : id === 'diary' || id === 'code' ? surfaceLabel(t, id) : t('next.bar.chat')}</span>
        {count > 0 && <><span className="sr-only">, {t('rail.waiting', { count: formatCount(count) })}</span><em aria-hidden="true" className="nx-bar-badge">{formatCount(count)}</em></>}
      </button>
    );
  });
}

/** The phone's bar. Its place is kept, empty, until the server has said whose app it is. */
export function NextBar({ nav, codeWaits, onPick, inert }: { nav: Nav; codeWaits: number; onPick: (place: NavPlace) => void; inert: boolean }) {
  const t = useT();
  if (!nav.bar) return null;
  if (nav.bar.length === 0) return <div className="nx-bar" data-next-bar="kept" data-sky-floor="" aria-hidden="true" />;
  return <nav className="nx-bar" data-next-bar="" data-phone-tabs="" data-sky-floor="" aria-label={t('shell.nav.main')} inert={inert}><Places places={nav.bar} codeWaits={codeWaits} onPick={onPick} /></nav>;
}

/** A wide screen has no drawer: the places and her menu stand at the side, always. */
export function NextSide({ nav, codeWaits, onPick, lines }: { nav: Nav; codeWaits: number; onPick: (place: NavPlace) => void; lines: HerLinesProps }) {
  const t = useT();
  return (
    <nav className="nx-bar nx-side print:hidden" data-next-side="" aria-label={t('shell.nav.main')}>
      <div className="nx-menu-brand"><NoeviaMark className="nx-logo" />Noevia</div>
      <Places places={nav.menu.first} codeWaits={codeWaits} onPick={onPick} />
      <HerLines {...lines} />
    </nav>
  );
}

/** The logo at the start of a phone's header. */
export function NextMark({ open, onOpen }: { open: boolean; onOpen: () => void }) {
  const t = useT();
  return <button type="button" className="nx-mark-button" data-menu-button="" aria-label={t('next.menu.open')} aria-haspopup="dialog" aria-expanded={open} onClick={onOpen}><NoeviaMark className="nx-logo" /></button>;
}

/** What she is doing, in a word or two. Null: not asked yet, so nothing is said. */
export const herState = (her: Pick<Her, 'at' | 'asks' | 'working' | 'mood'>): V2Key | null =>
  her.asks ? 'next.her.asks' : her.at === 'checking' ? null : her.at === 'locked' ? 'next.her.locked' : her.at === 'unreachable' ? 'next.her.away'
    : her.working ? 'next.her.working' : her.mood === 'awake' ? 'next.her.awake' : her.mood === 'asleep' ? 'next.her.asleep' : 'next.unknown';

export function NextName({ title }: { title: ReactNode }) {
  const t = useT(), says = herState(useHer()), hers = useNovieHome().on;
  // Inside a task or a thread the way back says where he is.
  if (title === '') return <div className="nx-name" />;
  return <div className="nx-name"><div className="nx-name-page">{title}</div>{hers && says && <p data-next-her={says}>{t(says)}</p>}</div>;
}
