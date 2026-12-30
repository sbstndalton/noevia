// The frame of the next front end, after its concept: the header (the logo, which opens her menu, the page's name and what she is doing), the bar with its four places and the mark that slides
// between them, and the side of a wide screen. What stands in the bar is decided in shell/nav-list.ts (`next`); the header itself is SurfaceLayout's, so every page keeps its own buttons.
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { useOptionalActiveTasks } from '../data/active-tasks';
import { useHer, type Her } from '../data/novie-mood';
import { useT, type Translate, type V2Key } from '../i18n';
import { formatCount } from '../i18n/format';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';
import { isHers, TASKS_SUB, type Nav, type NavPlace, type PlaceId } from '../shell/nav-list';
import { useNovieHome } from '../shell/novie-home';
import { useTaskLights, type TaskLightsSnapshot } from '../lib/dots/task-lights';
import { useHash, useHashParts, useSurface } from '../shell/routes';
import { workspaceFromHash } from '../data/workspaces';
import { cn } from '../lib/utils';
import { HerLines, type HerLinesProps } from './HerMenu';
import { MORE_SUB } from './menu/pages';
import { NextIcon, type NextIconName } from './icons';
import { NextLogo } from './NextLogo';
import './frame.css';

const ICON: Partial<Record<PlaceId, NextIconName>> = { agent: 'chat', classic: 'chat', tasks: 'tasks', diary: 'diary', code: 'code', made: 'made', screen: 'screen' };
type OnPick = (place: NavPlace) => void;

function usePlaceName(): (id: PlaceId) => string {
  const t = useT();
  return (id) => (id === 'novie' ? 'Novie' : id === 'tasks' ? t('next.bar.tasks') : id === 'made' ? t('next.bar.made') : id === 'screen' ? t('next.bar.screen') : id === 'diary' || id === 'code' ? surfaceLabel(t, id) : t('next.bar.chat'));
}
/** What stands on a place: its sign, its name, and how many need him. The way back is a sign alone. */
function Face({ place }: { place: NavPlace }) {
  const t = useT(), nameOf = usePlaceName(), { id, count = 0 } = place;
  if (id === 'back') return <NextIcon name="back" />;
  return (
    <>
      {id === 'novie' ? <span className="nx-place-logo" aria-hidden="true"><NextLogo size={27} /></span> : <NextIcon name={ICON[id] ?? 'chat'} />}
      <span>{nameOf(id)}</span>
      {count > 0 && <><span className="sr-only">, {t('rail.waiting', { count: formatCount(count) })}</span><em aria-hidden="true">{formatCount(count)}</em></>}
    </>
  );
}
function Places({ places, onPick }: { places: readonly NavPlace[]; onPick: OnPick }) {
  return places.map((place) => <button key={place.id} type="button" className="nx-place" data-next-place={place.id} aria-current={place.lit ? 'page' : undefined} onClick={() => onPick(place)}><Face place={place} /></button>);
}

/** Where a place stands, from the left, on an account that has Novie: the same in both bars, so what one bar has stays where it was when the other comes. */
const SLOT: Partial<Record<PlaceId, number>> = { diary: 0, back: 0, classic: 1, made: 1, novie: 2, agent: 2, tasks: 3, code: 4, screen: 4 };
/** How long a place takes to turn into the other bar's (frame.css). It can be pressed all the while, and does what it shows. */
const TURNS_MS = 320;

/** The phone's bar: his everyday one, or at one of her places Novie's own. The bar, its places and Tasks stay; a place whose meaning changes turns from the old sign into the new one. The page runs
 *  on behind it (`--nx-bar`, frame.css). Its place is kept, empty, until the server has said whose app it is. */
export function NextBar({ nav, onPick, inert }: { nav: Nav; onPick: OnPick; inert: boolean }) {
  const t = useT(), bar = useRef<HTMLElement>(null), last = useRef(0), inside = useRef(false);
  const there = !!nav.bar, hers = !!nav.hers, places = nav.bar ?? [], five = places.some((p) => p.id === 'novie' || p.id === 'back');
  const slotOf = (p: NavPlace, i: number) => (five ? SLOT[p.id] ?? i : i);
  // What stood there before the last change, for as long as it takes to go. None at the first look.
  const [was, setWas] = useState<{ hers: boolean; places: NavPlace[]; old: NavPlace[] }>({ hers, places, old: [] });
  if (places.length > 0 && (was.hers !== hers || was.places.length === 0)) setWas({ hers, places, old: was.places });
  else if (was.places !== places && was.hers === hers) was.places = places;
  const { old } = was;
  useEffect(() => {
    if (!old.length) return undefined;
    const gone = window.setTimeout(() => setWas((x) => (x.old === old ? { ...x, old: [] } : x)), TURNS_MS);
    return () => window.clearTimeout(gone);
  }, [old]);
  // How much of the page's end it covers, its own room above and below included: larger letters make it higher.
  useLayoutEffect(() => {
    const el = bar.current, around = el?.parentElement;
    if (!el || !around) return undefined;
    // The one that keeps the place and the real one are two elements; one that has left the page has no measure.
    const say = () => { if (!el.isConnected) return; const c = getComputedStyle(el), px = (v: string) => parseFloat(v) || 0; around.style.setProperty('--nx-bar', `${Math.round(el.offsetHeight + px(c.marginTop) + px(c.marginBottom))}px`); };
    say();
    const watch = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(say);
    watch?.observe(el);
    return () => { watch?.disconnect(); around.style.removeProperty('--nx-bar'); };
  }, [there, places.length === 0]); // the empty one that keeps the place is another element: gone from the page it has no measures, and would say NaN
  // The places stay, so the focus does; only the way back has turned into the Diary, which he didn't ask for: then it goes to where he is.
  const known = useRef(hers);
  useLayoutEffect(() => {
    if (known.current === hers) return;
    known.current = hers;
    if (!hers && inside.current) (bar.current?.querySelector<HTMLElement>('[aria-current]') ?? bar.current?.querySelector<HTMLElement>('[data-next-place="novie"]'))?.focus({ preventScroll: true });
  }, [hers]);
  if (!nav.bar) return null;
  if (places.length === 0) return <div ref={bar as never} className="nx-bar" data-next-bar="kept" data-sky-floor="" data-sky-glass="thick" aria-hidden="true" />;
  const lit = places.findIndex((p) => p.lit), n = five ? 5 : places.length;
  // On a page that is none of its places the mark goes out where it was, and comes back from there.
  if (lit >= 0) last.current = slotOf(places[lit], lit);
  return (
    <nav ref={bar} className="nx-bar" data-next-bar="" data-hers={hers ? '' : undefined} data-phone-tabs="" data-sky-floor="" data-sky-glass="thick" data-away={lit < 0 ? '' : undefined} style={{ '--n': n, '--at': last.current } as CSSProperties}
      aria-label={hers ? 'Novie' : 'Noevia'} inert={inert} onFocus={() => { inside.current = true; }} onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) inside.current = false; }}>
      {places.map((place, i) => {
        const slot = slotOf(place, i), before = old.find((p, k) => slotOf(p, k) === slot && p.id !== place.id);
        return (
          <button key={slot} type="button" className={cn('nx-place', place.id === 'back' && 'nx-back')} style={{ gridColumn: slot + 1 }} data-next-place={place.id} aria-current={place.lit ? 'page' : undefined} aria-label={place.id === 'back' ? t('next.bar.back') : undefined}
            onClick={() => onPick(place)}>
            <span key={place.id} className="nx-face" data-turns={before ? 'in' : undefined}><Face place={place} /></span>
            {before && <span className="nx-face" data-turns="out" aria-hidden="true"><Face place={before} /></span>}
          </button>
        );
      })}
    </nav>
  );
}

/** A wide screen has no drawer: the places and her menu stand at the side, always. */
export function NextSide({ nav, onPick, lines }: { nav: Nav; onPick: OnPick; lines: HerLinesProps }) {
  const t = useT();
  return (
    <nav className="nx-bar nx-side print:hidden" data-next-side="" data-sky-glass="thick" aria-label={t('shell.nav.main')}>
      <div className="nx-brand"><NextLogo size={32} />Noevia</div>
      <Places places={nav.menu.first} onPick={onPick} />
      {!!nav.menu.second?.length && <><h2 className="nx-cat">Novie</h2><Places places={nav.menu.second} onPick={onPick} /></>}
      <HerLines {...lines} side />
    </nav>
  );
}

/** The logo at the start of a phone's header. */
export function NextMark({ open, onOpen }: { open: boolean; onOpen: () => void }) {
  const t = useT();
  return <button type="button" className="nx-mark-button" data-menu-button="" aria-label={t('next.menu.open')} aria-haspopup="dialog" aria-expanded={open} onClick={onOpen}><NextLogo size={34} /></button>;
}

const STEPS = new Set(['planning', 'memory', 'reading', 'looking', 'listening', 'searching', 'browsing', 'writing', 'drawing', 'terminal', 'screen', 'helping', 'asking', 'tool', 'thinking']);
/** What she is doing, in a word or two. Null: not asked yet, so nothing is said. `lights`: his tasks as the picture behind the talk knows them (lib/dots/steps.ts), by the same rule: "Here" would say that there
 *  is nothing for him while she works at one of them. */
export const herState = (her: Pick<Her, 'at' | 'asks' | 'working' | 'mood' | 'step'>, lights?: TaskLightsSnapshot): V2Key | null =>
  her.asks ? 'next.her.asks' : her.at === 'checking' ? null : her.at === 'locked' ? 'next.her.locked' : her.at === 'unreachable' ? 'next.her.away'
    : her.step && STEPS.has(her.step) ? `next.step.${her.step}` as V2Key
    : her.working ? 'next.her.working' : her.mood === 'awake' && lights?.tasks.some((k) => k.state === 'working') ? (lights.known ? 'next.her.onTask' : 'next.unknown') : her.mood === 'awake' ? 'next.her.awake' : her.mood === 'asleep' ? 'next.her.asleep' : 'next.unknown';

/** The Diary says that it is private, Code what runs there, and her own places what she is doing. Under any other name (Settings, a channel, Earlier) "Here" would read as if she were there: nothing stands there. */
function useSays(): { id: string; text: string } | null {
  const t: Translate = useT(), surface = useSurface(), her = herState(useHer(), useTaskLights()), on = useNovieHome().on, code = useOptionalActiveTasks(), parts = useHashParts();
  // Her screen and her place are apps: the address alone says so, and `surface` is then the page before.
  const app = workspaceFromHash(useHash()), hers = on && (app ? isHers(null, [], app) : surface === 'agents' && parts[0] !== 'channels' && isHers(surface, parts, null));
  if (app) return hers && her ? { id: her, text: t(her) } : null;
  if (surface === 'diary') return { id: 'private', text: t('next.her.private') };
  if (surface === 'code' || (surface === 'agents' && parts[0] === MORE_SUB && parts[1] === 'code')) {
    if (!code) return null;
    const { tasks, needsYou, error, loaded } = code;
    if (error) return { id: 'unknown', text: t('next.unknown') };
    if (!loaded) return null;
    const runs = tasks.filter((x) => x.status === 'running').length;
    return { id: 'code', text: [runs > 0 && t.plural('next.code.working', runs), needsYou > 0 && t.plural('next.code.needs', needsYou)].filter(Boolean).join(', ') || t('next.code.none') };
  }
  return hers && her ? { id: her, text: t(her) } : null;
}

/** `heading`: it is the page's heading for a screen reader too (one-title.ts). */
export function NextName({ title, heading = true }: { title: ReactNode; heading?: boolean }) {
  const says = useSays();
  // Her tasks are hers as the talk is: the header there is hers, and the page's own title says something. A screen reader hears where he is.
  const parts = useHashParts(), hers = useSurface() === 'agents' && parts[0] === TASKS_SUB;
  // Inside a task or a thread the way back says where he is.
  if (title === '') return <div className="nx-name" />;
  return <div className="nx-name">{/* Inside a task the task's own name is the heading. */}
    {hers && !parts[1] && <h1 className="sr-only">{title}</h1>}<div className="nx-word" role={heading && !hers ? 'heading' : undefined} aria-level={heading && !hers ? 1 : undefined}>{hers ? 'Novie' : title}</div>{says && <p data-next-her={says.id}>{says.text}</p>}</div>;
}
