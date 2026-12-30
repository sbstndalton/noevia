// What she is doing (data/novie-log.ts, the server's novie_tab/log.rs): how many run, one line for each, and the log by day. On a computer beside the talk; on a phone in its place, from
// the bar down to the message box, which stays free. Her question always comes first. Every word of hers is plain text; a line without words shows only its kind.
import { memo, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode, type RefObject } from 'react';
import { ArrowUp, ListTree, X } from 'lucide-react';
import { countOf, LOG_KINDS, runsNow, useNovieLog, type LogEntry, type NovieLog as LogStore, type NovieLogState } from '../data/novie-log';
import { useDevicesStream } from '../data/engine-devices-stream';
import { memoryFigure, type DeviceReading, type ModelActivity } from '../data/engine-devices-parse';
import { formatBinaryBytes } from '../../shared/number-format';
import { useHeldPlace } from '../lib/held-place';
import { activeLocale, useT } from '../i18n';
import { formatDay, formatFixed, formatLongDay, formatPct, formatTime } from '../i18n/format';
import { showDirectionControls } from '../../shared/visible-controls';
import { Flow } from './EngineNow';
import type { Behind } from './NovieView';
import '../i18n/common';
import '../i18n/engine';
import '../i18n/novie';
import './novie-log.css';

type T = ReturnType<typeof useT>;

/** Where the log stands now. `over`: in the talk's place. `rests`: on a phone something asks him first, so the log is closed and its button waits. */
export interface LogPlace { state: NovieLogState; over: boolean; rests: Behind }
export function useLogPlace(log: LogStore, side: boolean, asks: Behind): LogPlace {
  const state = useNovieLog(log), rests = side ? null : asks, over = state.open && !side && !rests, shown = state.open && !rests;
  useEffect(() => { if (state.open && rests) log.shut(); }, [log, state.open, rests]);
  const was = useRef(false);
  useLayoutEffect(() => {
    if (shown === was.current) return;
    was.current = shown;
    // What had the focus went with the log: it goes to what closed it, or back to the button. Somebody who writes in the box stays there.
    const at = document.activeElement, button = document.querySelector<HTMLElement>('[data-novie-log-button]');
    if (shown || (at && at !== document.body && !(rests && at === button))) return;
    ((rests && document.querySelector<HTMLElement>(rests === 'question' ? '[data-novie-ask]' : '[data-novie-new-device]')) ?? button)?.focus({ preventScroll: true });
  }, [shown, rests]);
  return { state, over, rests };
}

function runningWords(state: NovieLogState, t: T): string {
  const { running } = state;
  if (!running) return '';
  const count = countOf(running), kinds = LOG_KINDS.filter((k) => running[k] > 0).map((k) => (k === 'private' ? t('novie.log.n.private') : t.plural(`novie.log.n.${k}`, running[k])));
  return count ? t('novie.log.now', { running: t.plural('novie.log.running', count), kinds: kinds.join(', ') }) : '';
}

/** At the top right of her page. Where the log lies in the talk's place, the same button is the cross that closes it. */
export function NovieLogButton({ log, place: { state, over, rests } }: { log: LogStore; place: LogPlace }) {
  const t = useT();
  if (!state.able) return null;
  const count = state.running && !state.lost ? countOf(state.running) : 0, title = t('novie.log.title');
  const name = over ? t('common.close') : rests ? t(rests === 'question' ? 'novie.log.answerFirst' : 'novie.new.title') : count ? t('novie.log.button', { title, running: t.plural('novie.log.running', count) }) : title;
  return (
    <button type="button" className="nt-log-button" data-novie-log-button="" aria-expanded={state.open && !rests} aria-disabled={rests ? true : undefined} aria-label={name} title={name} onClick={() => { if (over) log.shut(); else if (!rests) log.show(); }}>
      {over ? <X aria-hidden className="size-5" /> : <ListTree aria-hidden className="size-5" />}
      {!over && count > 0 && <span aria-hidden data-novie-log-count="">{count}</span>}
    </button>
  );
}

function length(seconds: number, t: T): string {
  if (seconds < 60) return t('novie.log.s', { s: String(seconds) });
  const minutes = Math.floor(seconds / 60), h = Math.floor(minutes / 60), m = minutes % 60;
  return !h ? t('novie.log.m', { m: String(m) }) : m ? t('novie.log.hm', { h: String(h), m: String(m) }) : t('novie.log.h', { h: String(h) });
}

/** `now`: only while it runs, and somebody knows that. */
const Row = memo(function Row({ row, now }: { row: LogEntry; now?: number }) {
  const t = useT(), at = new Date(row.at), kind = t(`novie.log.kind.${row.kind}`);
  const since = now === undefined ? 0 : Math.floor((now - at.getTime()) / 1000);
  return (
    <li className="nt-log-row" data-line={row.entry} data-novie-log-row={row.kind} data-runs={now === undefined ? undefined : ''}>
      <time dateTime={row.at} title={`${formatLongDay(at, true)}, ${formatTime(at)}`}>{formatTime(at)}</time>
      <p>
        {now !== undefined && <i aria-hidden />}
        <b>{row.line ? t('novie.log.colon', { kind }) : kind}</b>
        {row.line && <> <bdi>{showDirectionControls(row.line)}</bdi></>}
        <small>
          {now !== undefined ? (since < 60 ? t('novie.log.begun') : t('novie.log.for', { length: length(since, t) })) : row.seconds !== undefined && length(row.seconds, t)}
          {row.end && <>{row.seconds !== undefined && ' · '}<span data-novie-log-end={row.end}>{t(`novie.log.${row.end}`)}</span></>}
        </small>
      </p>
    </li>
  );
});

function dayOf(at: Date, now: number): string {
  const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(), today = new Date(now), ago = Math.round((midnight(today) - midnight(at)) / 86_400_000);
  const day = ago === 0 || ago === 1 ? new Intl.RelativeTimeFormat(activeLocale(), { numeric: 'auto' }).format(-ago, 'day') : formatLongDay(at, at.getFullYear() !== today.getFullYear());
  return `${day[0]!.toLocaleUpperCase(activeLocale())}${day.slice(1)}`;
}
/** The rows that don't run, under the day on which they began. */
function byDay(rows: readonly LogEntry[], now: number): { day: string; rows: LogEntry[] }[] {
  const days: { day: string; key: string; rows: LogEntry[] }[] = [];
  for (const row of rows) {
    const at = new Date(row.at), key = `${at.getFullYear()} ${formatDay(at)}`, last = days.at(-1);
    if (last?.key === key) last.rows.push(row); else days.push({ day: dayOf(at, now), key, rows: [row] });
  }
  return days;
}

/** The same words for a screen reader, but said again only after a while. */
const SAID_MS = 30_000;
function useSaid(words: string): string {
  const [said, say] = useState(words), at = useRef(0);
  useEffect(() => {
    if (words === said) return undefined;
    const timer = window.setTimeout(() => { at.current = Date.now(); say(words); }, Math.max(0, at.current + SAID_MS - Date.now()));
    return () => window.clearTimeout(timer);
  }, [words, said]);
  return said;
}

/** `clock`: the server's time. `top`: what must not wait behind the log, where that lies over the talk. */
export function NovieLogPane({ log, state, side, asleep, clock, top }: { log: LogStore; state: NovieLogState; side: boolean; asleep: boolean; clock: () => number; top?: ReactNode }) {
  const t = useT(), titleId = useId();
  const title = useRef<HTMLHeadingElement>(null), pane = useRef<HTMLElement>(null), list = useRef<HTMLDivElement>(null);
  useEffect(() => { title.current?.focus({ preventScroll: true }); }, []);
  // On a low view the whole of it scrolls, the engine with it.
  const scroller = useMemo((): RefObject<HTMLElement | null> => ({ get current() { return list.current && getComputedStyle(list.current).overflowY === 'visible' ? pane.current : list.current; } }), []);
  const { remember, keep } = useHeldPlace(scroller);
  const [now, setNow] = useState(clock);
  useEffect(() => { const timer = window.setInterval(() => setNow(clock()), 60_000); return () => window.clearInterval(timer); }, [clock]);
  useEffect(() => { setNow(clock()); }, [clock, state.seenAt]);

  const { rows, running, lost } = state;
  const runs = useMemo(() => runsNow(rows, running), [rows, running]);
  const active = rows.filter((r) => runs.has(r.entry)), days = useMemo(() => byDay(rows.filter((r) => !runs.has(r.entry)), now), [rows, runs, now]);

  // Untouched and at the top, what is new just comes. While he reads, it is counted instead, and what he reads stays where it is.
  const finger = useRef(false), known = useRef<Set<string> | null>(null);
  const reads = useCallback(() => { const el = scroller.current; return !!el && (el.scrollTop > 4 || finger.current || (el.contains(document.activeElement) && !!list.current?.contains(document.activeElement))); }, [scroller]);
  const [fresh, setFresh] = useState(0);
  const look = useCallback(() => {
    if (!reads() || !known.current) { known.current = new Set(rows.map((r) => r.entry)); setFresh(0); return; }
    const first = rows.findIndex((r) => known.current!.has(r.entry));
    setFresh(first === -1 ? rows.length : first);
  }, [reads, rows]);
  // The head grows by "2 new", or by a longer line: what he reads doesn't go down with the list.
  const edge = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = scroller.current, own = el === list.current, begins = own && el ? el.getBoundingClientRect().top : null, was = edge.current;
    edge.current = begins;
    if (!reads()) { remember(); return; }
    keep();
    if (el && begins !== null && was !== null && begins !== was) { el.scrollTop += begins - was; remember(); }
  });
  useLayoutEffect(look, [look]);
  useEffect(() => {
    const up = () => { if (finger.current) { finger.current = false; look(); } };
    for (const e of ['pointerup', 'pointercancel']) window.addEventListener(e, up);
    return () => { for (const e of ['pointerup', 'pointercancel']) window.removeEventListener(e, up); };
  }, [look]);
  const scrolled = () => { remember(); look(); };
  const toNew = () => { if (scroller.current) scroller.current.scrollTop = 0; title.current?.focus({ preventScroll: true }); known.current = null; look(); remember(); };

  /** As many signs as the longest time of day in his language: "22:58", "10:58 PM". */
  const signs = formatTime(new Date(2026, 0, 1, 22, 58)).length;
  const line = lost ? '' : runningWords(state, t) || (state.seenAt === null ? '' : asleep ? t('novie.log.asleep') : t('novie.log.nothing')), said = useSaid(line);
  const out = lost ? [t('novie.log.lost'), state.seenAt !== null && t('novie.log.seen', { time: formatTime(new Date(state.seenAt)) })].filter(Boolean).join(' ') : '';
  const older = async () => { await log.loadOlder(); if (!document.activeElement || document.activeElement === document.body) list.current?.focus({ preventScroll: true }); };
  return (
    <section ref={pane} className="nt-log" style={{ '--nt-time': `${signs}ch` } as CSSProperties} data-novie-log={side ? 'side' : 'over'} aria-labelledby={titleId} onScroll={(e) => { if (e.target === pane.current) scrolled(); }} onKeyDown={(e: KeyboardEvent) => { if (e.key === 'Escape' && !e.defaultPrevented) { e.preventDefault(); log.shut(); } }}>
      {top}
      <header className="nt-log-head">
        <div>
          <h2 ref={title} id={titleId} tabIndex={-1}>{t('novie.log.title')}</h2>
          {line && <p data-novie-log-line="">{line}</p>}
          {out && <p role="alert" data-novie-log-lost="">{out}</p>}
        </div>
        <p role="status" className="sr-only">{said}</p>
        {fresh > 0 && <button type="button" className="nt-log-new" data-novie-log-new={fresh} onClick={toNew}><ArrowUp aria-hidden className="size-4" /> {t.plural('novie.log.new', fresh)}</button>}
        {side && <button type="button" className="nt-log-button" data-novie-log-close="" aria-label={t('common.close')} title={t('common.close')} onClick={() => log.shut()}><X aria-hidden className="size-5" /></button>}
      </header>
      <div ref={list} className="nt-log-list" tabIndex={0} role="group" aria-labelledby={titleId} onScroll={scrolled} onPointerDown={() => { finger.current = true; }}>
        {active.length > 0 && <ol className="nt-log-now" data-novie-log-now="">{active.map((r) => <Row key={r.entry} row={r} now={lost ? undefined : now} />)}</ol>}
        {days.map((d) => <section key={d.rows.at(-1)!.entry} className="nt-log-day"><h3>{d.day}</h3><ol>{d.rows.map((r) => <Row key={r.entry} row={r} />)}</ol></section>)}
        {!rows.length && !lost && <p className="nt-log-note">{t(state.seenAt === null ? 'novie.log.loading' : 'novie.log.empty')}</p>}
        {state.older && <button type="button" className="nt-log-older" data-novie-log-older="" aria-disabled={state.loadingOlder} onClick={() => { if (!state.loadingOlder) void older(); }}>{t('novie.log.older')}</button>}
        {state.full && <p className="nt-log-note" data-novie-log-full="">{t('novie.log.full')}</p>}
      </div>
      <EngineSmall />
    </section>
  );
}

const STATE_KEY = { idle: 'engine.now.idle', busy: 'engine.now.busy', loading: 'engine.now.loading', unknown: 'engine.live.notMeasured' } as const satisfies Record<ModelActivity['state'], string>;
const BUSY_FIRST = { busy: 0, loading: 1, idle: 2, unknown: 3 } as const;
/** The same reading as on the Engine page, asked for only while this is here. It says whether the engine is busy, never that it is busy for her. */
function EngineSmall() {
  const t = useT(), titleId = useId();
  const { available, reading, live } = useDevicesStream(true);
  if (!available || !reading) return null;
  const models = [...(reading.activity ?? [])].sort((a, b) => BUSY_FIRST[a.state] - BUSY_FIRST[b.state]).slice(0, 2);
  // Memory that is part of the computer's own is no card's.
  const cards = reading.machines.flatMap((m) => m.devices).filter((d) => d.inference === true && !d.usesRam);
  return (
    <section className="nt-log-engine" data-novie-log-engine="" aria-labelledby={titleId}>
      <header><h3 id={titleId}>{t('novie.log.engine')}</h3><a href="#/engine">{t('novie.log.enginePage')}</a></header>
      {models.map((a) => {
        const speed = live && a.tokensPerSecond !== null ? t('engine.now.finished', { speed: t('engine.tune.tokS', { n: formatFixed(a.tokensPerSecond, 1) }) }) : null;
        return (
          <div key={`${a.machineId ?? ''}:${a.model}`} data-novie-log-model={a.state}>
            <p><bdi>{a.model}</bdi><span>{[t(STATE_KEY[a.state]), speed].filter(Boolean).join(' · ')}</span></p>
            {live && a.state === 'busy' && <Flow />}
          </div>
        );
      })}
      {!live && <p className="nt-log-note">{t('engine.now.old')}</p>}
      {cards.length > 0 && <CardMemory cards={cards} />}
      <p className="nt-log-note">{t('novie.log.engineAll')}</p>
    </section>
  );
}

/** Of all the cards that run models, together. One that wasn't measured makes the sum unknown, never smaller. */
function CardMemory({ cards }: { cards: DeviceReading[] }) {
  const t = useT(), locale = activeLocale(), bytes = (n: number) => formatBinaryBytes(n, locale);
  const sum = (of: (d: DeviceReading) => number | null) => cards.reduce<number | null>((all, d) => { const n = of(d); return all === null || n === null ? null : all + n; }, 0);
  const total = sum((d) => d.memTotalBytes), used = sum((d) => d.memUsedBytes), fig = memoryFigure(used, total);
  const words: ReactNode = used !== null && total !== null && fig && !fig.disagree ? t('engine.dev.memText', { used: bytes(used), total: bytes(total), pct: formatPct(fig.ratioPct, locale) })
    : total !== null ? t('engine.dev.memTotalOnly', { total: bytes(total) }) : t('engine.live.notMeasured');
  const known = typeof words === 'string' && used !== null && total !== null && !!fig && !fig.disagree;
  return (
    <div data-novie-log-memory={known ? 'known' : 'unknown'}>
      <p><span>{t('novie.log.memory')}</span><span>{words}</span></p>
      {known && <i aria-hidden className="nt-log-bar"><i style={{ width: `${fig.barPct}%` }} /></i>}
    </div>
  );
}
