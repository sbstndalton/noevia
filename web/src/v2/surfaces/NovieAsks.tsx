// "Novie may ask bigger models": the page behind the row under the accounts (NovieAsksRow.tsx). A switch for each company, off at first, the limits, and the list of what she asked
// and what came back. Everything on it is the server's own word (data/novie-asks.ts); a server that doesn't offer it shows neither the row nor the page.
import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { ChevronDown, ChevronLeft } from 'lucide-react';
import { SecretInput } from '../components/SecretInput';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../components/ui/select';
import { Switch } from '../components/ui/switch';
import { useArmed } from '../components/use-armed';
import { showEnd, showStart, useSeen } from '../components/use-seen';
import {
  changeAsk, deleteAllAsks, deleteAsk, joinAsked, loadAsk, readAsked, readWhole, removeAskKey, saveAskKey, stopAsk, useNovieAsks,
  type Asked, type AskedPage, type AskLimits, type AskProvider, type AskState, type Change, type Way,
} from '../data/novie-asks';
import { useT, type Translate, type V2Key } from '../i18n';
import '../i18n/asks';
import '../i18n/chat';
import '../i18n/common';
import { formatDateTime, formatDay, formatDollars, formatList, formatMonthDay, formatTime, formatTypedAmount } from '../i18n/format';
import { cn } from '../lib/utils';
import { SettingCard } from '../shell/settings-ui';

const money = (cents: number, locale: string) => formatDollars(cents / 100, locale);
const when = (at: number, locale: string) => (new Date(at).toDateString() === new Date().toDateString() ? formatTime(at, locale) : formatDateTime(at, locale));

const Failed = ({ children }: { children: ReactNode }) => <p role="alert" className="text-sm text-danger">{children}</p>;

/** A question in place, before something that can't be taken back or that goes out. Its yes works only once the whole question was in view and the button stood still, as everywhere (use-seen.ts, use-armed.ts). */
function Sure({ id, text, yes, busy, danger, onYes, onNo }: { id: string; text: string; yes: string; busy: boolean; danger?: boolean; onYes: () => void; onNo: () => void }) {
  const t = useT();
  const said = useId();
  const way = useId();
  const box = useRef<HTMLDivElement>(null);
  const start = useRef<HTMLSpanElement>(null);
  const end = useRef<HTMLSpanElement>(null);
  const seen = useSeen(said, end, false, start);
  const leads = seen === 'below' || seen === 'above';
  const armed = useArmed('once', said, onYes);
  useEffect(() => { box.current?.focus({ preventScroll: true }); }, []);
  return (
    <div ref={box} role="group" tabIndex={-1} aria-labelledby={said} data-sure={id} className="flex flex-col gap-3 outline-none">
      <span ref={start} data-request-start="" aria-hidden="true" className="-mb-3 block h-px" />
      <p id={said} className="max-w-prose text-sm text-fg">{text}</p>
      <span ref={end} data-request-end="" aria-hidden="true" className="-mt-3 block h-px" />
      {leads && <Button type="button" size="sm" variant="ghost" id={way} data-question-more="" className="self-start pointer-coarse:min-h-touch"
        onClick={() => { box.current?.focus({ preventScroll: true }); if (seen === 'above') showStart(start.current, end.current); else showEnd(end.current, start.current); }}>{t(seen === 'above' ? 'common.beginsAbove' : 'common.goesOnBelow')}</Button>}
      <span className="flex flex-wrap gap-2">
        <Button type="button" size="sm" variant={danger ? 'secondary' : 'brand'} className={cn('pointer-coarse:min-h-touch', danger && 'text-danger')} {...armed} aria-describedby={leads ? way : undefined} disabled={busy || seen !== 'seen'} data-sure-yes="">{yes}</Button>
        <Button type="button" size="sm" variant="ghost" className="pointer-coarse:min-h-touch" disabled={busy} data-sure-no="" onClick={onNo}>{t('common.cancel')}</Button>
      </span>
    </div>
  );
}

/** What stands in the way of a company being asked, in the page's own words. Empty: nothing does. */
function hindrance(t: Translate, p: AskProvider, limits: AskLimits): string {
  const name = p.name;
  if (p.state === 'ready') return p.way !== 'key' ? '' : limits.monthCents === null ? t('asks.state.noLimit') : p.model ? '' : t('asks.state.noModel');
  if (p.state === 'not_signed_in') return t('asks.state.notSignedIn', { name });
  if (p.state === 'wrong_version') return t('asks.state.wrongVersion', { name });
  if (p.state === 'no_key') return t('asks.state.noKey');
  if (p.state === 'no_limit') return t('asks.state.noLimit');
  if (p.state === 'paused') return p.until ? t('asks.state.pausedUntil', { name, time: when(p.until, t.locale) }) : t('asks.state.paused', { name });
  if (p.state === 'switched_off') {
    const why = p.why === 'refused' ? t('asks.out.refused', { name }) : p.why === 'signed_out' ? t('asks.out.signedOut', { name }) : p.why === 'failures' ? t('asks.out.failures', { name }) : t('asks.out.server');
    return p.at ? `${why} (${when(p.at, t.locale)})` : why;
  }
  return t('asks.state.unavailable');
}
const mayGoOn = (p: AskProvider, limits: AskLimits) => ['ready', 'paused', 'switched_off'].includes(p.state) && (p.way !== 'key' || (p.model !== null && limits.monthCents !== null));

function refusal(t: Translate, code: string): string {
  if (code === 'not_saved') return t('asks.notSaved');
  if (code === 'no_limit') return t('asks.state.noLimit');
  return t('asks.failed');
}

/** The choice "its standard model" in the list of models. No model is called this. */
const STANDARD = '(standard)';
function Pick({ label, value, options, disabled, onPick }: { label: string; value: string; options: [string, string][]; disabled: boolean; onPick: (v: string) => void }) {
  const t = useT();
  return (
    <div className="flex min-h-touch flex-wrap items-center justify-between gap-x-3">
      <span className="text-sm text-fg-muted">{label}</span>
      <Select value={value} disabled={disabled} onValueChange={(v) => { if (v && v !== value) onPick(v); }}>
        <SelectTrigger aria-label={label} className="-mr-2 min-w-0 max-w-full text-left"><SelectValue placeholder={t('asks.choose')} /></SelectTrigger>
        <SelectContent align="end">{options.map(([id, name]) => <SelectItem key={id} value={id}>{name}</SelectItem>)}</SelectContent>
      </Select>
    </div>
  );
}

function KeyPart({ p }: { p: AskProvider }) {
  const t = useT();
  const id = useId();
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [sure, setSure] = useState(false);
  const [failed, setFailed] = useState(false);
  const run = async (what: () => Promise<boolean>) => {
    setBusy(true); setFailed(false);
    const ok = await what();
    setBusy(false); setSure(false); setFailed(!ok);
    if (ok) setKey('');
  };
  return (
    <div data-ask-key={p.hasKey ? 'kept' : 'none'} className="flex flex-col gap-2">
      {p.hasKey ? (sure
        ? <Sure id="key" danger text={t('asks.key.sure', { name: p.name })} yes={t('common.remove')} busy={busy} onYes={() => void run(() => removeAskKey(p.id))} onNo={() => setSure(false)} />
        : (
          <div className="flex min-h-touch items-center justify-between gap-3">
            <span className="text-sm text-fg-muted">{t('asks.key.kept')}</span>
            <Button size="sm" variant="ghost" data-ask-key-remove="" className="-mr-3" aria-label={t('asks.key.removeNamed', { name: p.name })} onClick={() => setSure(true)}>{t('common.remove')}</Button>
          </div>
        )) : (
        <form className="flex flex-col gap-2" onSubmit={(e) => { e.preventDefault(); if (key.trim() && !busy) void run(() => saveAskKey(p.id, key.trim())); }}>
          <label htmlFor={id} className="text-sm text-fg-muted">{t('asks.key.label', { name: p.name })}</label>
          <div className="flex flex-wrap items-center gap-2">
            <div className="min-w-0 flex-1 basis-48"><SecretInput id={id} value={key} disabled={busy} onChange={(e) => setKey(e.target.value)} /></div>
            <Button size="sm" type="submit" variant="secondary" disabled={busy || !key.trim()}>{t(busy ? 'common.saving' : 'common.save')}</Button>
          </div>
        </form>
      )}
      <p className="max-w-prose text-xs text-fg-muted">{t('asks.key.only')} {t('asks.key.also', { name: p.name })}</p>
      {failed && <Failed>{t('asks.failed')}</Failed>}
    </div>
  );
}

function Company({ p, state, onAccounts }: { p: AskProvider; state: AskState; onAccounts: () => void }) {
  const t = useT();
  const { limits, used } = state;
  const [open, setOpen] = useState(false);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const row = useRef<HTMLDivElement>(null);
  const line = useId();
  const more = useId();
  const stands = hindrance(t, p, limits);
  const can = mayGoOn(p, limits);
  useEffect(() => { if (p.on || !can) setAsking(false); }, [p.on, can]);

  const change = async (what: Change) => {
    if (busy) return;
    setBusy(true); setProblem('');
    const code = await changeAsk(what);
    setBusy(false);
    if (code) setProblem(refusal(t, code)); else setAsking(false);
  };
  const toSwitch = () => requestAnimationFrame(() => row.current?.querySelector<HTMLElement>('[role="switch"]')?.focus());

  // The limit holds for all paid keys together, so the amount is said to be that where there is more than one.
  const several = state.providers.filter((x) => x.way === 'key').length > 1;
  const costs = p.way === 'signin' ? t('asks.usesSubscription') : limits.monthCents === null ? t('asks.costs') : t(several ? 'asks.costsAll' : 'asks.costsOf', { used: money(used.monthCents, t.locale), limit: money(limits.monthCents, t.locale) });
  const hasMore = p.ways.length > 1 || p.models.length > 0 || p.way === 'key';
  const chosen = p.models.find((m) => m.id === p.model);
  const models: [string, string][] = p.models.map((m) => [m.id, m.id]);
  if (p.way === 'signin') models.unshift([STANDARD, t('chat.model.standard', { name: p.name })]);
  if (p.model && !chosen) models.push([p.model, p.model]);

  return (
    <div ref={row} data-ask-provider={p.id} data-ask-state={p.state} className="flex flex-col gap-3 px-4 py-3">
      <div className="flex min-h-touch items-center gap-3">
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h3 className="text-sm font-medium text-fg">{p.name}</h3>
          <div id={line} className="flex flex-col gap-0.5">
            <p data-ask-line="" className="text-xs text-fg-muted">{costs}</p>
            {stands && <p data-ask-stands="" className={cn('max-w-prose text-xs', p.on || p.state === 'switched_off' ? 'text-warning' : 'text-fg-muted')}>{stands}</p>}
          </div>
        </div>
        <span className="flex min-h-touch items-center">
          <Switch aria-label={t('asks.switch', { name: p.name })} aria-describedby={line} className="disabled:opacity-50" checked={p.on} disabled={busy || (!p.on && !can)}
            onCheckedChange={(v) => { setProblem(''); if (v) setAsking(true); else void change({ provider: p.id, on: false }); }} />
        </span>
      </div>
      {asking && !p.on && can && (
        <Sure id="on" busy={busy} yes={t('asks.turnOn')}
          text={`${t('asks.goesOut', { name: p.name })} ${p.way === 'signin' ? t('asks.goesOutPlan') : t('asks.goesOutMoney', { limit: money(limits.monthCents ?? 0, t.locale) })}`}
          onYes={() => void change({ provider: p.id, on: true }).then(toSwitch)} onNo={() => { setAsking(false); toSwitch(); }} />
      )}
      {problem && <Failed>{problem}</Failed>}
      {(hasMore || p.state === 'not_signed_in') && (
        <div className="-my-2 flex flex-wrap gap-x-4">
          {hasMore && (
            <button type="button" data-ask-more="" aria-expanded={open} aria-controls={more} aria-label={t('asks.howNamed', { name: p.name })} onClick={() => setOpen(!open)}
              className="-ml-1 flex min-h-8 items-center gap-1 rounded-md px-1 text-sm text-fg-muted outline-none hover:text-fg focus-visible:ring-2 focus-visible:ring-brand phone:min-h-touch">
              {t('asks.how')}<ChevronDown aria-hidden strokeWidth={1.75} className={cn('size-3.5 transition-transform duration-fast', open && 'rotate-180')} />
            </button>
          )}
          {p.state === 'not_signed_in' && (
            <button type="button" data-ask-signin="" onClick={onAccounts} className="-ml-1 min-h-8 rounded-md px-1 text-sm text-fg-muted outline-none hover:text-fg focus-visible:ring-2 focus-visible:ring-brand phone:min-h-touch">{t('asks.toAccounts')}</button>
          )}
        </div>
      )}
      <div id={more} hidden={!open || !hasMore} data-ask-how="" className={cn('flex-col gap-2', open && hasMore && 'flex')}>
        {p.ways.length > 1 && <Pick label={t('asks.way')} value={p.way} disabled={busy} options={p.ways.map((w) => [w, t(w === 'key' ? 'asks.way.key' : 'asks.way.signin')])} onPick={(w) => void change({ provider: p.id, way: w as Way, model: null })} />}
        {p.models.length > 0
          ? <Pick label={t('asks.model')} value={p.model ?? (p.way === 'signin' ? STANDARD : '')} disabled={busy} options={models} onPick={(m) => void change({ provider: p.id, way: p.way, model: m === STANDARD ? null : m })} />
          : p.way === 'signin' && <p className="text-xs text-fg-muted">{t('chat.model.standard', { name: p.name })}</p>}
        {p.way === 'key' && chosen && chosen.inCentsPerM !== null && chosen.outCentsPerM !== null && (
          <p data-ask-price="" className="max-w-prose text-xs text-fg-muted">
            {t('asks.price', { in: money(chosen.inCentsPerM, t.locale), out: money(chosen.outCentsPerM, t.locale) })}
            {/^\d{4}-\d\d-\d\d$/.test(chosen.priceRead) && ` ${t('asks.priceRead', { date: formatDay(new Date(`${chosen.priceRead}T12:00:00`), t.locale) })}`}
          </p>
        )}
        {p.way === 'key' && <KeyPart p={p} />}
      </div>
    </div>
  );
}

/** A number he types: saved when he leaves the box or presses Enter, and only if it is one that can be. */
function Limit({ id, label, hint, value, shown, parse, wrong, unit, onSave }: {
  id: string; label: string; hint: string; value: number | null; shown: string; parse: (typed: string) => number | null | undefined; wrong: string; unit?: string; onSave: (v: number | null) => Promise<string>;
}) {
  const t = useT();
  const [draft, setDraft] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const field = useId();
  const said = useId();
  const commit = async () => {
    if (draft === null || busy) return;
    const next = parse(draft.trim());
    if (next === undefined) { setProblem(wrong); return; }
    if (next === value) { setDraft(null); setProblem(''); return; }
    setBusy(true); setProblem('');
    const failed = await onSave(next);
    setBusy(false); setDraft(null); setProblem(failed);
  };
  return (
    <div data-ask-limit={id} className="flex flex-col gap-1 px-4 py-3">
      <div className="flex min-h-touch items-center gap-3">
        <div className="flex min-w-0 flex-1 flex-col">
          <label htmlFor={field} className="text-sm text-fg">{label}</label>
          <span id={said} data-ask-used="" className="text-xs text-fg-muted">{hint}</span>
        </div>
        <span className="flex shrink-0 items-center gap-1.5 text-sm text-fg-muted">
          {unit}
          <Input id={field} aria-describedby={said} aria-invalid={problem === wrong && !!problem} inputMode={unit ? 'decimal' : 'numeric'} autoComplete="off" readOnly={busy} value={draft ?? shown}
            className="w-20 text-right tabular-nums phone:min-h-touch" onFocus={(e) => e.target.select()} onChange={(e) => { setDraft(e.target.value); setProblem(''); }} onBlur={() => void commit()}
            onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); void commit(); } else if (e.key === 'Escape' && draft !== null) { e.preventDefault(); e.stopPropagation(); setDraft(null); setProblem(''); } }} />
        </span>
      </div>
      {busy && <span role="status" className="sr-only">{t('common.saving')}</span>}
      {problem && <Failed>{problem}</Failed>}
    </div>
  );
}
const whole = (max: number) => (typed: string) => { const n = /^\d{1,3}$/.test(typed) ? Number(typed) : 0; return n >= 1 && n <= max ? n : undefined; };
/** Dollars as he writes them, with a point or a comma; an empty box is no limit. */
export function centsFrom(typed: string): number | null | undefined {
  if (!typed) return null;
  const m = /^(\d{1,6})(?:[.,](\d{1,2}))?$/.exec(typed);
  const cents = m ? Number(m[1]) * 100 + Number((m[2] ?? '').padEnd(2, '0')) : 0;
  return cents > 0 ? cents : undefined;
}
const HOUR_MAX = 20;
const DAY_MAX = 60;

function Limits({ state }: { state: AskState }) {
  const t = useT();
  const { limits, used } = state;
  const [sure, setSure] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const save = async (next: Partial<AskLimits>) => { const code = await changeAsk({ limits: { ...limits, ...next } }); return code ? refusal(t, code) : ''; };
  const count = (n: number, max: number, again: number | null) => (n >= max && again ? t('asks.usedFull', { used: n, limit: max, time: when(again, t.locale) }) : t('asks.used', { used: n, limit: max }));
  const paying = state.providers.filter((p) => p.on && p.way === 'key').map((p) => p.name);
  const spent = [
    limits.monthCents === null ? t('asks.noMoneyLimit') : t('asks.spent', { used: money(used.monthCents, t.locale) }),
    used.reservedCents > 0 ? t('asks.reserved', { most: money(used.reservedCents, t.locale) }) : '',
    limits.monthCents !== null && used.resets.month ? t('asks.monthAgain', { date: formatMonthDay(used.resets.month, t.locale).replace(/ /g, '\u00a0') }) : '',
  ].filter(Boolean).join(' ');
  const amount = limits.monthCents === null ? '' : formatTypedAmount(limits.monthCents / 100, t.locale);
  return (
    <SettingCard title={t('asks.limits')}>
      <Limit id="hour" label={t('asks.perHour')} hint={count(used.hour, limits.hour, used.resets.hour)} value={limits.hour} shown={String(limits.hour)} parse={whole(HOUR_MAX)} wrong={t('asks.range', { max: HOUR_MAX })} onSave={(v) => save({ hour: v ?? limits.hour })} />
      <Limit id="day" label={t('asks.perDay')} hint={count(used.day, limits.day, used.resets.day)} value={limits.day} shown={String(limits.day)} parse={whole(DAY_MAX)} wrong={t('asks.range', { max: DAY_MAX })} onSave={(v) => save({ day: v ?? limits.day })} />
      {state.providers.some((p) => p.ways.includes('key')) && (
        <Limit id="month" label={t('asks.perMonth')} hint={spent} unit="$" value={limits.monthCents} shown={amount} parse={centsFrom} wrong={t('asks.moneyWrong')}
          // Without a limit the server switches every paid key off: said before, where one is on.
          onSave={async (v) => { if (v === null && paying.length > 0) { setSure(true); return ''; } return save({ monthCents: v }); }} />
      )}
      {(sure || problem) && (
        <div className="px-4 py-3">
          {sure && <Sure id="limit" danger busy={busy} text={t('asks.noLimitSure', { names: formatList(paying, t.locale) })} yes={t('asks.noLimitYes')} onNo={() => setSure(false)}
            onYes={() => { setBusy(true); void save({ monthCents: null }).then((p) => { setBusy(false); setSure(false); setProblem(p); }); }} />}
          {problem && <Failed>{problem}</Failed>}
        </div>
      )}
    </SettingCard>
  );
}

function ended(t: Translate, a: Asked, name: string): string {
  switch (a.state) {
    case 'done': return '';
    case 'running': return t('asks.ask.running', { name });
    case 'gave_way': return t('asks.ask.gaveWay');
    case 'paused': return t('asks.ask.paused', { name });
    case 'refused': return t('asks.ask.refused', { name });
    case 'failed': return t('asks.ask.failed');
    case 'too_long': return t('asks.ask.tooLong');
    case 'stopped': return t('asks.ask.stopped');
    default: return t('asks.ask.unknown');
  }
}

function Question({ a, name, onChanged, onGone }: { a: Asked; name: string; onChanged: () => void; onGone: (id: string) => void }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [all, setAll] = useState<Asked | null>(null);
  const [missing, setMissing] = useState(false);
  const [sure, setSure] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  const body = useId();
  const cut = a.questionCut || a.answerCut;
  const running = a.state === 'running';
  const fetchAll = useCallback(async () => { setMissing(false); const w = await readWhole(a.id); if (w) setAll(w); else setMissing(true); }, [a.id]);
  useEffect(() => { if (open && cut && !all) void fetchAll(); }, [open, cut, all, fetchAll]);
  const said = (cut && all) || a;
  const state = ended(t, a, name);
  const facts = [
    a.model || t('chat.model.standard', { name }), when(a.at, t.locale),
    a.seconds !== null && !running ? t('asks.ask.seconds', { count: Math.max(1, Math.round(a.seconds)) }) : '',
    a.way === 'key' && a.cents !== null ? money(a.cents, t.locale) : '',
  ].filter(Boolean).join(' · ');
  const act = async (what: () => Promise<boolean>, then: () => void) => { setBusy(true); setProblem(''); const ok = await what(); setBusy(false); if (ok) then(); else setProblem(t('asks.failed')); };
  return (
    <li data-asked={a.id} data-asked-state={a.state} className="flex flex-col gap-2 px-4 py-1">
      <div className="flex items-center gap-2">
        <button type="button" aria-expanded={open} aria-controls={body} onClick={() => setOpen(!open)} className="flex min-h-touch min-w-0 flex-1 items-center gap-3 rounded-md py-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-brand">
          <span className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span dir="auto" className={cn('line-clamp-2 break-words text-sm text-fg', open && 'sr-only')}>{a.question}</span>
            <span data-asked-facts="" className="text-xs text-fg-muted">{facts}</span>
            {state && <span role={running ? 'status' : undefined} data-asked-ended="" className="text-xs text-fg-muted">{state}</span>}
          </span>
          <ChevronDown aria-hidden strokeWidth={1.75} className={cn('size-4 shrink-0 text-fg-subtle transition-transform duration-fast', open && 'rotate-180')} />
        </button>
        {running && <Button size="sm" variant="secondary" data-asked-stop="" disabled={busy} onClick={() => void act(() => stopAsk(a.id), onChanged)}>{t('asks.stop')}</Button>}
      </div>
      <div id={body} hidden={!open} className={cn('flex-col gap-3 pb-3', open && 'flex')}>
        <div className="flex flex-col gap-1"><h4 className="text-xs text-fg-muted">{t('asks.ask.question')}</h4><p dir="auto" data-asked-question="" className="max-w-prose whitespace-pre-wrap break-words text-sm text-fg">{said.question}</p></div>
        {said.answer && <div className="flex flex-col gap-1"><h4 className="text-xs text-fg-muted">{t('asks.ask.answer')}</h4><p dir="auto" data-asked-answer="" className="max-w-prose whitespace-pre-wrap break-words text-sm text-fg">{said.answer}</p></div>}
        {cut && !all && (missing
          ? <div className="flex flex-wrap items-center gap-2"><Failed>{t('asks.ask.restFailed')}</Failed><Button size="sm" variant="ghost" onClick={() => void fetchAll()}>{t('common.tryAgain')}</Button></div>
          : <p role="status" className="text-xs text-fg-muted">{t('common.loading')}</p>)}
        {sure
          ? <Sure id="one" danger busy={busy} text={t(running ? 'asks.deleteRunning' : 'asks.deleteOne')} yes={t('common.delete')} onNo={() => setSure(false)} onYes={() => void act(() => deleteAsk(a.id), () => onGone(a.id))} />
          : <Button size="sm" variant="ghost" data-asked-delete="" className="-ml-3 self-start" onClick={() => setSure(true)}>{t('common.delete')}</Button>}
      </div>
      {problem && <Failed>{problem}</Failed>}
    </li>
  );
}

/** Why a question was never sent, by the door's code. A code this page doesn't know is not shown. */
const REFUSED: Record<string, V2Key> = {
  ask_off: 'asks.no.off', ask_limit: 'asks.no.limit', ask_diary: 'asks.no.diary', ask_own_turn: 'asks.no.ownTurn', ask_way: 'asks.no.way', ask_diary_account: 'asks.no.account',
  ask_not_ready: 'asks.no.notReady', ask_busy: 'asks.no.busy', ask_money: 'asks.no.money', ask_bad: 'asks.no.bad', ask_unavailable: 'asks.no.unavailable',
};

function AskedList({ state }: { state: AskState }) {
  const t = useT();
  const [page, setPage] = useState<AskedPage | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [sure, setSure] = useState(false);
  const [problem, setProblem] = useState(false);
  const turn = useRef(0);
  const heading = useRef<HTMLHeadingElement>(null);
  const read = useCallback(async () => {
    const mine = ++turn.current;
    const first = await readAsked();
    if (mine !== turn.current) return;
    setFailed(!first);
    if (first) setPage((had) => joinAsked(first, had));
  }, []);
  // Read again when one begins or ends, also one so short that it was never seen running.
  const beat = `${state.running?.id ?? ''} ${state.used.day}`;
  useEffect(() => { void read(); }, [read, beat]);
  useEffect(() => () => { turn.current += 1; }, []);
  const older = async () => {
    if (!page?.next) return;
    setBusy(true); setProblem(false);
    const mine = ++turn.current;
    const more = await readAsked(page.next);
    setBusy(false);
    if (mine !== turn.current) return;
    if (!more) { setProblem(true); return; }
    setPage((had) => { const ids = new Set(had?.asks.map((a) => a.id)); return { asks: [...(had?.asks ?? []), ...more.asks.filter((a) => !ids.has(a.id))], next: more.next }; });
  };
  const changed = () => { void loadAsk(); void read(); };
  const gone = (id: string) => { setPage((had) => had && { ...had, asks: had.asks.filter((a) => a.id !== id) }); heading.current?.focus(); changed(); };
  const nameOf = (id: string) => state.providers.find((p) => p.id === id)?.name ?? id;
  const { count, last, at } = state.refusedToday;
  const why = Object.hasOwn(REFUSED, last) ? t(REFUSED[last]) : '';
  return (
    <section className="flex flex-col gap-2">
      <div className="flex min-h-8 items-center justify-between gap-3">
        <h3 ref={heading} tabIndex={-1} className="text-sm font-medium text-fg outline-none">{t('asks.list')}</h3>
        {page && page.asks.length > 0 && !sure && <Button size="sm" variant="ghost" data-asked-delete-all="" className="-mr-3" onClick={() => setSure(true)}>{t('asks.deleteAll')}</Button>}
      </div>
      {sure && <Sure id="all" danger busy={busy} text={t('asks.deleteAllSure')} yes={t('asks.deleteAll')} onNo={() => setSure(false)}
        onYes={() => { setBusy(true); setProblem(false); void deleteAllAsks().then((ok) => { setBusy(false); setSure(false); setProblem(!ok); if (ok) { setPage({ asks: [], next: null }); heading.current?.focus(); } changed(); }); }} />}
      {count > 0 && (
        <p data-asked-refused="" className="max-w-prose text-sm text-fg-muted">
          {t.plural('asks.refused', count)} {why && (at ? t('asks.refusedLast', { time: formatTime(at, t.locale), why }) : why)}
        </p>
      )}
      {failed && !page && <div className="flex flex-wrap items-center gap-2"><Failed>{t('asks.listFailed')}</Failed><Button size="sm" variant="ghost" onClick={() => void read()}>{t('common.tryAgain')}</Button></div>}
      {!page && !failed && <p role="status" className="text-sm text-fg-muted">{t('common.loading')}</p>}
      {page && page.asks.length === 0 && <p data-asked-none="" className="text-sm text-fg-muted">{t('asks.none')}</p>}
      {page && page.asks.length > 0 && (
        <ul className="flex flex-col divide-y divide-border overflow-hidden rounded-lg bg-surface">
          {page.asks.map((a) => <Question key={a.id} a={a} name={nameOf(a.provider)} onChanged={changed} onGone={gone} />)}
        </ul>
      )}
      {page?.next && <Button size="sm" variant="ghost" data-asked-older="" className="self-start" disabled={busy} onClick={() => void older()}>{t('asks.older')}</Button>}
      {problem && <Failed>{t('asks.failed')}</Failed>}
      {page && page.asks.length > 0 && <p className="max-w-prose text-xs text-fg-muted">{t('asks.kept')}</p>}
    </section>
  );
}

/** How often the server is asked while the page is looked at: often while a question runs. */
export const LOOK = { runningMs: 3000, restMs: 15000 };

/** The page. `back` is drawn where the frame has no Back of its own (a computer). */
export function NovieAsks({ onAccounts, back }: { onAccounts: () => void; back?: string }) {
  const t = useT();
  const { state, stale } = useNovieAsks();
  const running = !!state?.running;
  useEffect(() => {
    const id = window.setInterval(() => { if (!document.hidden) void loadAsk(); }, running ? LOOK.runningMs : LOOK.restMs);
    return () => window.clearInterval(id);
  }, [running]);
  if (!state) return null;
  return (
    <div data-novie-asks="" className="flex flex-col gap-8">
      <div className="flex flex-col gap-3">
        {back && (
          <button type="button" data-novie-asks-back="" onClick={onAccounts} className="-ml-1 flex min-h-8 items-center gap-1 self-start rounded-md px-1 text-sm text-fg-muted outline-none hover:text-fg focus-visible:ring-2 focus-visible:ring-brand phone:min-h-touch">
            <ChevronLeft aria-hidden strokeWidth={1.75} className="size-4" />{back}
          </button>
        )}
        <p className="max-w-prose text-sm text-fg-muted">{t('asks.intro')}</p>
        {stale && <p role="status" data-asks-stale="" className="text-sm text-warning">{t('asks.stale')}</p>}
        <div className="flex flex-col divide-y divide-border overflow-hidden rounded-lg bg-surface">
          {state.providers.map((p) => <Company key={p.id} p={p} state={state} onAccounts={onAccounts} />)}
        </div>
      </div>
      <Limits state={state} />
      <AskedList state={state} />
    </div>
  );
}
