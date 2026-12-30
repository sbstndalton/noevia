// The frame of the next front end, after its concept: the header (the logo, which opens her menu, the page's name and what she is doing), the bar with its four places and the mark that slides
// between them, and the side of a wide screen. What stands in the bar is decided in shell/nav-list.ts (`next`); the header itself is SurfaceLayout's, so every page keeps its own buttons.
import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { NoeviaMark } from '../components/NoeviaMark';
import { useActiveTasks } from '../data/active-tasks';
import { useHer, type Her } from '../data/novie-mood';
import { useT, type Translate, type V2Key } from '../i18n';
import { formatCount } from '../i18n/format';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';
import type { Nav, NavPlace, PlaceId } from '../shell/nav-list';
import { useNovieHome } from '../shell/novie-home';
import { useSurface } from '../shell/routes';
import { HerLines, type HerLinesProps } from './HerMenu';
import { NextIcon, type NextIconName } from './icons';
import './frame.css';

const ICON: Partial<Record<PlaceId, NextIconName>> = { agent: 'chat', classic: 'chat', tasks: 'tasks', diary: 'diary', code: 'code', made: 'made', screen: 'screen' };
type OnPick = (place: NavPlace) => void;

function usePlaceName(): (id: PlaceId) => string {
  const t = useT();
  return (id) => (id === 'novie' ? 'Novie' : id === 'tasks' ? t('next.bar.tasks') : id === 'made' ? t('next.bar.made') : id === 'screen' ? t('shell.one.screen') : id === 'diary' || id === 'code' ? surfaceLabel(t, id) : t('next.bar.chat'));
}
function Places({ places, onPick }: { places: readonly NavPlace[]; onPick: OnPick }) {
  const t = useT(), nameOf = usePlaceName();
  return places.map((place) => {
    const { id, lit, count = 0 } = place;
    if (id === 'back') return <button key={id} type="button" className="nx-place nx-back" data-next-place={id} aria-label={t('next.bar.back')} onClick={() => onPick(place)}><NextIcon name="back" /></button>;
    return (
      <button key={id} type="button" className="nx-place" data-next-place={id} aria-current={lit ? 'page' : undefined} onClick={() => onPick(place)}>
        {id === 'novie' ? <span className="nx-place-logo" aria-hidden="true"><NoeviaMark /></span> : <NextIcon name={ICON[id] ?? 'chat'} />}
        <span>{nameOf(id)}</span>
        {count > 0 && <><span className="sr-only">, {t('rail.waiting', { count: formatCount(count) })}</span><em aria-hidden="true">{formatCount(count)}</em></>}
      </button>
    );
  });
}

/** The phone's bar: his everyday one, or at one of her places Novie's own. It changes in its place: hers comes in from the right, his from the left. The page runs on behind it (`--nx-bar`, frame.css). Its place is kept, empty, until the server has said whose app it is. */
export function NextBar({ nav, onPick, inert }: { nav: Nav; onPick: OnPick; inert: boolean }) {
  const bar = useRef<HTMLElement>(null), last = useRef(0), inside = useRef(false), there = !!nav.bar, hers = !!nav.hers;
  // Which way the last change of the bar went. None on the first look at it.
  const [was, setWas] = useState<{ hers: boolean; swap?: 'in' | 'out' }>({ hers });
  if (there && nav.bar!.length > 0 && was.hers !== hers) setWas({ hers, swap: hers ? 'in' : 'out' });
  const swap = was.swap;
  // How much of the page's end it covers, its own room above and below included: larger letters make it higher.
  useLayoutEffect(() => {
    const el = bar.current, around = el?.parentElement;
    if (!el || !around) return undefined;
    const say = () => { const c = getComputedStyle(el); around.style.setProperty('--nx-bar', `${Math.round(el.offsetHeight + parseFloat(c.marginTop) + parseFloat(c.marginBottom))}px`); };
    say();
    const watch = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(say);
    watch?.observe(el);
    return () => { watch?.disconnect(); around.style.removeProperty('--nx-bar'); };
  }, [there]);
  // The button he pressed is gone with its bar: the focus goes to the place he is at, or back on her sign.
  const known = useRef(hers);
  useLayoutEffect(() => {
    if (known.current === hers) return;
    known.current = hers;
    if (inside.current && (!document.activeElement || document.activeElement === document.body)) bar.current?.querySelector<HTMLElement>(hers ? '[aria-current]' : '[data-next-place="novie"]')?.focus({ preventScroll: true });
  }, [hers]);
  if (!nav.bar) return null;
  const own = nav.bar.filter((p) => p.id !== 'back'), at = own.findIndex((p) => p.lit);
  // On a page that is none of its places the mark goes out where it was, and comes back from there.
  if (at >= 0) last.current = at;
  const style = { '--n': own.length || 4, '--at': Math.min(last.current, Math.max(0, own.length - 1)) } as CSSProperties;
  if (nav.bar.length === 0) return <div ref={bar as never} className="nx-bar" data-next-bar="kept" data-sky-floor="" data-sky-glass="thick" aria-hidden="true" />;
  return (
    <nav ref={bar} className="nx-bar" data-next-bar="" data-hers={nav.hers ? '' : undefined} data-swap={swap} data-phone-tabs="" data-sky-floor="" data-sky-glass="thick" data-away={at < 0 ? '' : undefined} style={style}
      aria-label={nav.hers ? 'Novie' : 'Noevia'} inert={inert} onFocus={() => { inside.current = true; }} onBlur={(e) => { if (e.relatedTarget) inside.current = false; }}>
      <Places places={nav.bar} onPick={onPick} />
    </nav>
  );
}

/** A wide screen has no drawer: the places and her menu stand at the side, always. */
export function NextSide({ nav, onPick, lines }: { nav: Nav; onPick: OnPick; lines: HerLinesProps }) {
  const t = useT();
  return (
    <nav className="nx-bar nx-side print:hidden" data-next-side="" data-sky-glass="thick" aria-label={t('shell.nav.main')}>
      <div className="nx-brand"><NoeviaMark className="nx-logo" />Noevia</div>
      <Places places={nav.menu.first} onPick={onPick} />
      {!!nav.menu.second?.length && <><h2 className="nx-cat">Novie</h2><Places places={nav.menu.second} onPick={onPick} /></>}
      <HerLines {...lines} side />
    </nav>
  );
}

/** The logo at the start of a phone's header. */
export function NextMark({ open, onOpen }: { open: boolean; onOpen: () => void }) {
  const t = useT();
  return <button type="button" className="nx-mark-button" data-menu-button="" aria-label={t('next.menu.open')} aria-haspopup="dialog" aria-expanded={open} onClick={onOpen}><NoeviaMark className="nx-logo" /></button>;
}

const STEPS = new Set(['planning', 'memory', 'reading', 'looking', 'listening', 'searching', 'browsing', 'writing', 'drawing', 'terminal', 'screen', 'helping', 'asking', 'tool', 'thinking']);
/** What she is doing, in a word or two. Null: not asked yet, so nothing is said. */
export const herState = (her: Pick<Her, 'at' | 'asks' | 'working' | 'mood' | 'step'>): V2Key | null =>
  her.asks ? 'next.her.asks' : her.at === 'checking' ? null : her.at === 'locked' ? 'next.her.locked' : her.at === 'unreachable' ? 'next.her.away'
    : her.step && STEPS.has(her.step) ? `next.step.${her.step}` as V2Key
    : her.working ? 'next.her.working' : her.mood === 'awake' ? 'next.her.awake' : her.mood === 'asleep' ? 'next.her.asleep' : 'next.unknown';

/** The Diary says that it is private, Code what runs there; everywhere else it is what she is doing. */
function useSays(): { id: string; text: string } | null {
  const t: Translate = useT(), surface = useSurface(), her = herState(useHer()), hers = useNovieHome().on, { tasks, needsYou, error, loaded } = useActiveTasks();
  if (surface === 'diary') return { id: 'private', text: t('next.her.private') };
  if (surface === 'code') {
    if (error) return { id: 'unknown', text: t('next.unknown') };
    if (!loaded) return null;
    const runs = tasks.filter((x) => x.status === 'running').length;
    return { id: 'code', text: [runs > 0 && t.plural('next.code.working', runs), needsYou > 0 && t.plural('next.code.needs', needsYou)].filter(Boolean).join(', ') || t('next.code.none') };
  }
  return hers && her ? { id: her, text: t(her) } : null;
}

export function NextName({ title }: { title: ReactNode }) {
  const says = useSays();
  // Inside a task or a thread the way back says where he is.
  if (title === '') return <div className="nx-name" />;
  return <div className="nx-name"><div className="nx-word">{title}</div>{says && <p data-next-her={says.id}>{says.text}</p>}</div>;
}
