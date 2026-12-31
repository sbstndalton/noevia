// The frame of the next front end, after its concept: the header (the logo, which opens her menu, the page's name and what she is doing), the bar with its four places and the mark that slides
// between them, and the side of a wide screen. What stands in the bar is decided in shell/nav-list.ts (`next`); the header itself is SurfaceLayout's, so every page keeps its own buttons.
import { useContext, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { useOptionalActiveTasks } from '../data/active-tasks';
import { useHer } from '../data/novie-mood';
import { useT, type Translate } from '../i18n';
import { formatCount } from '../i18n/format';
import { surfaceLabel } from '../i18n/labels';
import '../i18n/next';
import '../i18n/shell';
import { TASKS_SUB, type Nav, type NavPlace, type PlaceId } from '../shell/nav-list';
import { useNovieHome } from '../shell/novie-home';
import { useTaskLights } from '../lib/dots/task-lights';
import { useHash, useHashParts, useSurface } from '../shell/routes';
import { workspaceFromHash } from '../data/workspaces';
import { cn } from '../lib/utils';
import { HerLines, type HerLinesProps } from './HerMenu';
import { herState } from './her-state';
import { ChatHeaderContext } from './rooms/ChatSky';
import { MORE_SUB } from './menu/pages';
import { NextIcon, type NextIconName } from './icons';
import { NextLogo } from './NextLogo';
import './frame.css';

export { herState };

const ICON: Partial<Record<PlaceId, NextIconName>> = { agent: 'chat', classic: 'chat', tasks: 'tasks', diary: 'diary', code: 'code', made: 'made', screen: 'screen' };
type OnPick = (place: NavPlace) => void;

function usePlaceName(): (id: PlaceId) => string {
  const t = useT();
  return (id) => (id === 'novie' ? 'Novie' : id === 'tasks' ? t('next.bar.tasks') : id === 'made' ? t('next.bar.made') : id === 'screen' ? t('next.bar.screen') : id === 'diary' || id === 'code' ? surfaceLabel(t, id) : t('next.bar.chat'));
}
/** What stands on a place: its sign, its name, and how many need him. The way back is a sign alone. */
function Face({ place }: { place: NavPlace }) {
  const t = useT(), nameOf = usePlaceName(), { id, count = 0, unknown } = place;
  if (id === 'back') return <NextIcon name="back" />;
  return (
    <>
      {id === 'novie' ? <span className="nx-place-logo" aria-hidden="true"><NextLogo size={27} /></span> : <NextIcon name={ICON[id] ?? 'chat'} />}
      <span>{nameOf(id)}</span>
      {count > 0 && <><span className="sr-only">, {t('rail.waiting', { count: formatCount(count) })}</span><em aria-hidden="true">{formatCount(count)}</em></>}
      {!count && unknown && <><span className="sr-only">, {t('shell.waiting.unknown')}</span><em aria-hidden="true">?</em></>}
    </>
  );
}

/** Where a place stands, from the left, on an account that has Novie: the same in both bars, so what one bar has stays where it was when the other comes. */
const SLOT: Partial<Record<PlaceId, number>> = { diary: 0, back: 0, classic: 1, made: 1, novie: 2, agent: 2, tasks: 3, code: 4, screen: 4 };
/** How long a place takes to turn into the other bar's (frame.css). It can be pressed all the while, and does what it shows. */
const TURNS_MS = 320;

/** The phone's bar: his everyday one, or at one of her places Novie's own. The bar, its places and Tasks stay; a place whose meaning changes turns from the old sign into the new one. The page runs
 *  on behind it (`--nx-bar`, frame.css). Its place is kept, empty, until the server has said whose app it is. */
export function NextBar({ nav, onPick, inert }: { nav: Nav; onPick: OnPick; inert: boolean }) {
  const t = useT(), bar = useRef<HTMLElement>(null), last = useRef(0), inside = useRef(false);
  const there = !!nav.bar, hers = !!nav.hers, places = nav.bar ?? [], isOwn = places.some((p) => p.id === 'back');
  const slotOf = (p: NavPlace, i: number) => (isOwn ? SLOT[p.id] ?? i : i);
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
  const lit = places.findIndex((p) => p.lit), n = isOwn ? 5 : places.length;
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

/** A wide screen has no drawer: the per-place side bar stands at the side (236 px), always. */
export function NextSide({ nav, onPick, lines }: { nav: Nav; onPick: OnPick; lines: HerLinesProps }) {
  const t = useT();
  const allPlaces = [...nav.menu.first, ...(nav.menu.second ?? [])];
  const tasksCount = allPlaces.find((p) => p.id === 'tasks')?.count ?? null;
  const codePlace = allPlaces.find((p) => p.id === 'code');
  const codeCount = codePlace?.count ?? null;
  const codeUnknown = Boolean(codePlace?.unknown);
  const page = useSurface();
  const sub = useHashParts();
  const app = workspaceFromHash(useHash());
  // When Settings is open on desktop (SettingsDialog lies over the page beneath), reflect Settings in the side bar.
  const sidePage = page === 'settings' ? 'settings' : lines.page;
  const sideSub = page === 'settings' ? sub : lines.sub;
  const sideApp = page === 'settings' ? app : lines.app;
  const hasCode = lines.places.code ?? nav.menu.first.some((p) => p.id === 'code');
  void onPick;
  return (
    <aside className="nx-bar nx-side print:hidden" data-next-side="" data-sky-glass="thick" aria-label={t('shell.nav.main')}>
      <HerLines
        {...lines}
        places={{ ...lines.places, code: hasCode }}
        tasksCount={tasksCount}
        codeCount={codeCount}
        codeUnknown={codeUnknown}
        page={sidePage}
        sub={sideSub}
        app={sideApp}
        side
      />
      {tasksCount !== null && <span className="sr-only" data-side-tasks-count={tasksCount} />}
    </aside>
  );
}

/** The logo at the start of a phone's header. */
export function NextMark({ open, onOpen }: { open: boolean; onOpen: () => void }) {
  const t = useT();
  return <button type="button" className="nx-mark-button" data-menu-button="" aria-label={t('next.menu.open')} aria-haspopup="dialog" aria-expanded={open} onClick={onOpen}><NextLogo size={34} /></button>;
}

/** The Diary says that it is private, Code what runs there, Chat never shows Novie's state, and every other page shows what she is doing when known. */
function useSays(): { id: string; text: string } | null {
  const t: Translate = useT(), surface = useSurface(), her = herState(useHer(), useTaskLights()), on = useNovieHome().on, code = useOptionalActiveTasks(), parts = useHashParts();
  const app = workspaceFromHash(useHash());
  if (!app && surface === 'chat') return null;
  if (!app && surface === 'diary') return { id: 'private', text: t('next.her.private') };
  if (!app && (surface === 'code' || (surface === 'agents' && parts[0] === MORE_SUB && parts[1] === 'code'))) {
    if (!code) return null;
    const { tasks, needsYou, error, loaded } = code;
    if (error) return { id: 'unknown', text: t('next.unknown') };
    if (!loaded) return null;
    const runs = tasks.filter((x) => x.status === 'running').length;
    return { id: 'code', text: [runs > 0 && t.plural('next.code.working', runs), needsYou > 0 && t.plural('next.code.needs', needsYou)].filter(Boolean).join(', ') || t('next.code.none') };
  }
  return on && her && her !== 'next.unknown' ? { id: her, text: t(her) } : null;
}

/** `heading`: it is the page's heading for a screen reader too (one-title.ts). */
export function NextName({ title, heading = true }: { title: ReactNode; heading?: boolean }) {
  const says = useSays();
  const chatHeader = useContext(ChatHeaderContext);
  // Her talk's siblings (Tasks, Made) wear "Novie" in the header; the page's own name stands below. Her screen has no heading below, so the header names it ("Her screen", concept line 1225).
  const surface = useSurface(), parts = useHashParts(), app = workspaceFromHash(useHash());
  const isTasks = surface === 'agents' && parts[0] === TASKS_SUB;
  const isMade = !app && surface === 'agents' && parts[0] === MORE_SUB && parts[1] === 'made';
  const isChat = !app && surface === 'chat';
  const hers = isTasks || isMade;
  // Inside a task or a thread the way back says where he is.
  if (title === '') return <div className="nx-name" />;
  return <div className="nx-name">{/* Inside a task the task's own name is the heading; Made has its own visible h1. */}
    {isTasks && !parts[1] ? <h1 className="sr-only">{title}</h1> : null}<div className="nx-word" role={heading && !hers ? 'heading' : undefined} aria-level={heading && !hers ? 1 : undefined}>{hers ? 'Novie' : title}</div>{isChat && chatHeader?.node ? <div className="nx-chat-sub" data-next-chat-sub="">{chatHeader.node}</div> : says && <p data-next-her={says.id}>{says.text}</p>}</div>;
}
