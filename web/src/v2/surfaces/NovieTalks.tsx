// His talks with Novie (data/novie-talks.ts): on a phone behind one button in the head of her page, on a computer in the side list under "Our talk". A new one says before the press
// what it is: she keeps her memory, only the talk starts fresh, and the one before stays in the list.
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { MessagesSquare, SquarePen, X } from 'lucide-react';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from '../components/ui/drawer';
import { useActiveTalks, useTalks, type NovieTalks, type StayWhy, type TalkRow, type TalksState } from '../data/novie-talks';
import { ShortenTalk } from './NovieRedo';
import { BehindLine } from './NovieView';
import { activeLocale, useT } from '../i18n';
import { formatDay, formatTime } from '../i18n/format';
import '../i18n/common';
import '../i18n/novie';
import './novie-talks.css';

const WHY = { shortens: 'novie.short.going', answers: 'novie.talks.answers', asks: 'novie.talks.asks', speaks: 'novie.talks.speaks', gone: 'novie.talks.gone', failed: 'novie.talks.failed', same: 'novie.talks.same' } as const satisfies Record<StayWhy, string>;
/** So many stand in the side list until he asks for all. */
const FIRST = 6;
type T = ReturnType<typeof useT>;

/** Today the time, yesterday in words, before that the day. */
function dayOf(iso: string): string {
  const at = new Date(iso), midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(), ago = Math.round((midnight(new Date()) - midnight(at)) / 86_400_000);
  if (ago <= 0) return formatTime(at);
  if (ago > 1) return formatDay(at);
  const day = new Intl.RelativeTimeFormat(activeLocale(), { numeric: 'auto' }).format(-1, 'day');
  return `${day[0]!.toLocaleUpperCase(activeLocale())}${day.slice(1)}`;
}
/** Its name: his first words there, or its day when there are none. */
const nameOf = (row: TalkRow, t: T): string => row.words ?? (row.words === null ? t('novie.talks.of', { day: formatDay(new Date(row.began ?? row.last)) }) : t('common.loading'));

/** Asks what these rows are called, once they are in sight. */
function useNames(talks: NovieTalks, rows: readonly TalkRow[], on: boolean): void {
  const missing = on ? rows.filter((r) => r.words === undefined).map((r) => r.chat).join() : '';
  useEffect(() => { if (missing) talks.name(missing.split(',')); }, [talks, missing]);
}

function Row({ row, going, open }: { row: TalkRow; going: boolean; open: () => void }) {
  const t = useT();
  return (
    <button type="button" className="nt-talk" data-novie-talk={row.chat} data-new={row.news ? '' : undefined} aria-busy={going || undefined} onClick={open}>
      <span className="nt-talk-name" dir="auto">{nameOf(row, t)}</span>
      <span className="nt-talk-day">
        <time dateTime={row.last}>{going ? t('novie.talks.going') : dayOf(row.last)}</time>
        {row.draft && <span data-novie-talk-draft="">{t('novie.talks.draft')}</span>}
        {row.news && <span data-novie-talk-new="" className="nt-talk-new">{t('novie.talks.new')}</span>}
      </span>
    </button>
  );
}
/** Why a press came to nothing, in the place where he pressed. Nothing was stopped or lost for it. */
function Says({ state }: { state: TalksState }) {
  const t = useT();
  return <p role="status" className="nt-talks-why" data-novie-talks-why={state.why ?? undefined}>{state.why ? t(WHY[state.why]) : ''}</p>;
}

/** The phone: one button in the head of her page. */
export function TalksButton({ talks }: { talks: NovieTalks }) {
  const t = useT();
  const state = useTalks(talks);
  const [open, setOpen] = useState(false);
  const { can, rows, more, going } = state, news = rows.some((r) => r.news);
  useNames(talks, rows, open);
  if (!can) return null;
  const change = (on: boolean) => { setOpen(on); talks.read(); if (on) void talks.look(); };
  const go = async (chat: string | null) => { if (await talks.go(chat)) setOpen(false); };
  return (
    <Drawer open={open} onOpenChange={change}>
      <DrawerTrigger asChild>
        <button type="button" className="icon-btn nt-talks-open" data-novie-talks-open="" data-new={news ? '' : undefined} aria-label={t(news ? 'novie.talks.titleNew' : 'novie.talks.title')}><MessagesSquare aria-hidden className="i" strokeWidth={1.75} /></button>
      </DrawerTrigger>
      <DrawerContent className="nt-talks-sheet" data-novie-talks="">
        <div className="nt-talks-head">
          <DrawerTitle className="p-0">{t('novie.talks.title')}</DrawerTitle>
          <button type="button" className="icon-btn" aria-label={t('common.close')} onClick={() => change(false)}><X aria-hidden className="i" /></button>
        </div>
        <BehindLine close={() => change(false)} />
        <div className="nt-talks-body">
          <button type="button" className="nt-talks-begin" data-novie-talk-begin="" aria-describedby="nt-talks-keeps" aria-busy={going === 'new' || undefined} onClick={() => void go(null)}>
            <SquarePen aria-hidden className="size-5" strokeWidth={1.75} /> {t('novie.talks.begin')}
          </button>
          <DrawerDescription id="nt-talks-keeps" className="not-sr-only nt-talks-keeps">{t('novie.talks.keeps')}</DrawerDescription>
          <Says state={state} />
          {talks.short && <ShortenTalk short={talks.short} begun={() => setOpen(false)} />}
          {rows.length > 0 && (
            <div className="nt-talks-list" role="group" aria-label={t('novie.talks.others')}>
              <p aria-hidden className="nt-talks-label">{t('novie.talks.others')}</p>
              {rows.map((r) => <Row key={r.chat} row={r} going={going === r.chat} open={() => void go(r.chat)} />)}
              {more && <p className="nt-talks-keeps">{t('novie.talks.more')}</p>}
            </div>
          )}
        </div>
      </DrawerContent>
    </Drawer>
  );
}

/** A computer: under "Our talk" in the side list. */
export function TalksRail({ onNavigate }: { onNavigate: () => void }) {
  const { talks, state } = useActiveTalks();
  return talks && state.can ? <RailRows talks={talks} state={state} onNavigate={onNavigate} /> : null;
}
function RailRows({ talks, state, onNavigate }: { talks: NovieTalks; state: TalksState; onNavigate: () => void }) {
  const t = useT(), keeps = useId();
  const [all, setAll] = useState(false);
  const { rows, more, going } = state, shown = all ? rows : rows.slice(0, FIRST), hidden = rows.length - shown.length;
  useNames(talks, shown, true);
  const go = (chat: string | null) => { onNavigate(); void talks.go(chat); };
  return (
    <div className="nt-talks-rail" role="group" aria-label={t('novie.talks.title')} data-novie-talks-rail="">
      <button type="button" className="nav-i" data-novie-talk-begin="" title={t('novie.talks.keeps')} aria-describedby={keeps} aria-busy={going === 'new' || undefined} onClick={() => go(null)}>
        <SquarePen aria-hidden className="i" strokeWidth={1.6} /><span>{t('novie.talks.begin')}</span>
      </button>
      <span id={keeps} hidden>{t('novie.talks.keeps')}</span>
      <Says state={state} />
      {talks.short && <ShortenTalk short={talks.short} rail />}
      {rows.length > 0 && <p className="nt-talks-label">{t('novie.talks.others')}</p>}
      {shown.map((r) => <Row key={r.chat} row={r} going={going === r.chat} open={() => go(r.chat)} />)}
      {hidden > 0 && <button type="button" className="nt-talks-all" data-novie-talks-all="" onClick={() => setAll(true)}>{t('novie.talks.all', { count: rows.length })}</button>}
      {all && more && <p className="nt-talks-keeps">{t('novie.talks.more')}</p>}
    </div>
  );
}

/** Nothing has been said here yet: with other talks it says what a new one is, and otherwise what this page is. */
export function FreshTalk({ talks }: { talks: NovieTalks }) {
  const t = useT(), fresh = useTalks(talks).rows.length > 0;
  return <p className="text-prose text-fg" data-novie-fresh={fresh ? '' : undefined}>{t(fresh ? 'novie.talks.fresh' : 'novie.hello.body')}</p>;
}
/** Another device of his opened this one while he was in another here. */
export function TalkMoved({ talks, moved, moving }: { talks: NovieTalks; moved: { from: string; unsent: boolean; went?: true } | null; moving: boolean }) {
  const t = useT(), { now } = useTalks(talks), name = moved && now ? talks.wordsOf(now) : null;
  const says = moving ? t('novie.talks.going') : moved ? [name ? t('novie.talks.movedTo', { name }) : t('novie.talks.moved'), moved.went && t('novie.talks.went'), moved.unsent && t('novie.talks.unsent')].filter(Boolean).join(' ') : '';
  return (
    <div className="nt-talks-moved" data-novie-talk-moved={moving ? 'going' : moved ? 'moved' : undefined}>
      <p role="status">{says}</p>
      {!moving && moved && <button type="button" data-novie-talk-back="" onClick={() => void talks.go(moved.from)}>{t('novie.talks.back')}</button>}
    </div>
  );
}

/** Back in a talk, he stands where he was: on the same line, as far from the top. At its end he is at its end. */
export function useTalkPlace(scroll: RefObject<HTMLElement | null>, talks: NovieTalks, talk: string | null, lines: readonly unknown[], placed: (el: HTMLElement) => void): void {
  const back = useRef(talk !== null && talks.returned === talk ? talks.places.get(talk) : undefined);
  const find = useCallback((line: string) => [...(scroll.current?.querySelectorAll<HTMLElement>('[data-line]') ?? [])].find((n) => n.dataset.line === line), [scroll]);
  useLayoutEffect(() => {
    const el = scroll.current, was = back.current;
    if (!el || !was || !lines.length) return;
    back.current = undefined;
    talks.returned = null;
    const node = find(was.line);
    if (!node) return;
    el.scrollTop += node.getBoundingClientRect().top - el.getBoundingClientRect().top - was.at;
    placed(el);
  });
  useEffect(() => {
    const el = scroll.current;
    if (!el || !talk) return undefined;
    const note = () => {
      if (back.current) return;
      const top = el.getBoundingClientRect().top;
      const line = el.scrollHeight - el.scrollTop - el.clientHeight < 48 ? undefined : [...el.querySelectorAll<HTMLElement>('[data-line]')].find((n) => n.getBoundingClientRect().bottom > top);
      if (line?.dataset.line) talks.places.set(talk, { line: line.dataset.line, at: line.getBoundingClientRect().top - top }); else talks.places.delete(talk);
    };
    el.addEventListener('scroll', note, { passive: true });
    return () => el.removeEventListener('scroll', note);
  }, [scroll, talks, talk]);
}
